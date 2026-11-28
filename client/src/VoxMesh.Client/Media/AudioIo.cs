using System.Runtime.InteropServices;
using NAudio.CoreAudioApi;
using NAudio.Wave;

namespace VoxMesh.Client.Media;

/// <summary>把 Windows 多媒体定时器精度提到 1ms，保证 20ms 出帧节拍不被 15.6ms 量化拖慢。</summary>
public static class TimerResolution
{
    [DllImport("winmm.dll", EntryPoint = "timeBeginPeriod")]
    private static extern uint TimeBeginPeriod(uint period);

    [DllImport("winmm.dll", EntryPoint = "timeEndPeriod")]
    private static extern uint TimeEndPeriod(uint period);

    private static int _refs;

    public static void Acquire()
    {
        if (Interlocked.Increment(ref _refs) == 1)
        {
            TimeBeginPeriod(1);
        }
    }

    public static void Release()
    {
        if (Interlocked.Decrement(ref _refs) == 0)
        {
            TimeEndPeriod(1);
        }
    }
}

/// <summary>麦克风采集：48kHz / 16bit / 单声道，每次回调拼满 20ms 帧再交给编码线程。</summary>
public sealed class AudioCapture : IDisposable
{
    private readonly Action<short[]> _onFrame;
    private readonly List<short> _pending = new(4096);
    private WaveIn? _wave;

    public AudioCapture(Action<short[]> onFrame)
    {
        _onFrame = onFrame;
    }

    public string? LastError { get; private set; }

    public bool Start(int deviceNumber = -1)
    {
        try
        {
            _wave = new WaveIn
            {
                WaveFormat = new WaveFormat(OpusEncoder.SampleRate, 16, 1),
                BufferMilliseconds = 20,
                NumberOfBuffers = 3,
            };
            if (deviceNumber >= 0)
            {
                _wave.DeviceNumber = deviceNumber;
            }
            _wave.DataAvailable += OnDataAvailable;
            _wave.StartRecording();
            return true;
        }
        catch (Exception ex)
        {
            LastError = ex.Message;
            _wave?.Dispose();
            _wave = null;
            return false;
        }
    }

    private void OnDataAvailable(object? sender, WaveInEventArgs e)
    {
        var frames = new List<short[]>(2);
        lock (_pending)
        {
            for (int i = 0; i + 1 < e.BytesRecorded; i += 2)
            {
                _pending.Add(BitConverter.ToInt16(e.Buffer, i));
            }
            while (_pending.Count >= OpusEncoder.FrameSamples)
            {
                var frame = new short[OpusEncoder.FrameSamples];
                _pending.CopyTo(0, frame, 0, frame.Length);
                _pending.RemoveRange(0, frame.Length);
                frames.Add(frame);
            }
            // 设备偶发堆积时丢弃旧数据，保持低延迟
            if (_pending.Count > OpusEncoder.FrameSamples * 10)
            {
                _pending.RemoveRange(0, _pending.Count - OpusEncoder.FrameSamples * 2);
            }
        }

        foreach (var frame in frames)
        {
            try
            {
                _onFrame(frame);
            }
            catch
            {
                // 单帧处理失败不影响采集
            }
        }
    }

    public void Stop()
    {
        try
        {
            _wave?.StopRecording();
        }
        catch
        {
            // 设备已移除时忽略
        }
    }

    public void Dispose()
    {
        var wave = _wave;
        _wave = null;
        if (wave is null)
        {
            return;
        }
        try
        {
            wave.DataAvailable -= OnDataAvailable;
            wave.Dispose();
        }
        catch
        {
            // 忽略释放异常
        }
    }
}

/// <summary>
/// 扬声器播放：事件驱动 WASAPI（共享模式）出帧，所有 peer 在混音线程合成后写入。
/// 回退到事件回调 WaveOut（不使用窗口定时器），避免 15.6ms 定时器量化造成成批/卡顿。
/// </summary>
public sealed class AudioPlayback : IDisposable
{
    private BufferedWaveProvider? _buffer;
    private IWavePlayer? _output;
    private MMDeviceEnumerator? _enumerator;
    private MMDevice? _device;
    private long _starved;
    private long _writes;

    public string? LastError { get; private set; }

    /// <summary>实际使用的播放后端，供诊断日志记录。</summary>
    public string BackendName { get; private set; } = "";

    /// <summary>当前播放缓冲时长，用于延迟分段报告。</summary>
    public double BufferedDurationMs => _buffer?.BufferedDuration.TotalMilliseconds ?? 0;

    /// <summary>缓冲见底次数（启动 0.5 秒后才计），直接对应“一卡一卡”。</summary>
    public long StarvedEvents => Interlocked.Read(ref _starved);

    public bool Start(string? deviceId = null)
    {
        try
        {
            _buffer = new BufferedWaveProvider(
                new WaveFormat(OpusEncoder.SampleRate, 16, 1),
                TimeSpan.FromMilliseconds(200))
            {
                DiscardOnBufferOverflow = true,
                ReadFully = true,
            };
            try
            {
                _enumerator = new MMDeviceEnumerator();
                _device = ResolveDevice(_enumerator, deviceId)
                          ?? _enumerator.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia);
                _output = new WasapiOut(_device, AudioClientShareMode.Shared, true, 60);
                BackendName = "WASAPI 共享/事件驱动/60ms";
            }
            catch
            {
                _output = new WaveOutEvent();
                BackendName = "WaveOutEvent/60ms";
            }
            _output.Init(_buffer);
            _output.Play();
            // 预填 80ms 静音：WASAPI 每次抓取约 60ms，若缓冲低于一个抓取周期会周期性插静音（听感就是一卡一卡）
            var silence = new byte[OpusEncoder.SampleRate * 2 * 80 / 1000];
            _buffer.AddSamples(silence, 0, silence.Length);
            return true;
        }
        catch (Exception ex)
        {
            LastError = ex.Message;
            Dispose();
            return false;
        }
    }

    /// <summary>按 endpoint ID 取已启用的播放设备；设备已拔出或无效时返回 null，回退系统默认。</summary>
    private static MMDevice? ResolveDevice(MMDeviceEnumerator enumerator, string? deviceId)
    {
        if (string.IsNullOrEmpty(deviceId))
        {
            return null;
        }
        try
        {
            var device = enumerator.GetDevice(deviceId);
            if (device.State == DeviceState.Active)
            {
                return device;
            }
            device.Dispose();
        }
        catch
        {
            // 设备不存在时回退默认设备
        }
        return null;
    }

    public void Write(short[] samples, int count)
    {
        var buffer = _buffer;
        if (buffer is null || count <= 0)
        {
            return;
        }
        // 启动初期缓冲必然为空，忽略前 25 帧（约 0.5 秒）
        if (Interlocked.Increment(ref _writes) > 25 && buffer.BufferedDuration.TotalMilliseconds < 2)
        {
            Interlocked.Increment(ref _starved);
        }
        var bytes = new byte[count * 2];
        Buffer.BlockCopy(samples, 0, bytes, 0, bytes.Length);
        try
        {
            buffer.AddSamples(bytes, 0, bytes.Length);
        }
        catch
        {
            // 输出设备异常时丢弃，不影响接收
        }
    }

    public void Dispose()
    {
        var output = _output;
        _output = null;
        _buffer = null;
        if (output is not null)
        {
            try
            {
                output.Stop();
                output.Dispose();
            }
            catch
            {
                // 忽略释放异常
            }
        }
        try
        {
            _device?.Dispose();
            _enumerator?.Dispose();
        }
        catch
        {
            // 忽略释放异常
        }
        _device = null;
        _enumerator = null;
    }
}
