using System.Collections.Concurrent;
using System.Diagnostics;
using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using VoxMesh.Client.Models;

namespace VoxMesh.Client.Media;

public sealed class MediaStats
{
    public bool Running { get; init; }
    public int Peers { get; init; }
    public int PeersWithAudio { get; init; }
    public int LocalPort { get; init; }
    public long PacketsSent { get; init; }
    public long PacketsReceived { get; init; }
    public long FramesDecoded { get; init; }
    public long FramesConcealed { get; init; }
    public bool TurnReady { get; init; }
    public string TurnTransport { get; init; } = "";
    public string TurnRelay { get; init; } = "";
    public bool Speaking { get; init; }
    public int BitrateKbps { get; init; }
    public double LossPercent { get; init; }
    public double RttMs { get; init; }
    public double JitterMs { get; init; }
    public string RelayInfo { get; init; } = "";
    /// <summary>测试注入丢包时，被本地主动丢弃的音频包数量。</summary>
    public long SimulatedDropped { get; init; }

    /// <summary>接收端抖动缓冲欠载次数。</summary>
    public long Underruns { get; init; }
    /// <summary>采集到发送的节拍抖动（相对 20ms 的平均偏差）。</summary>
    public double PacingJitterMs { get; init; }
    /// <summary>混音/播放写出节拍抖动（相对 20ms），验证播放端匀速出帧。</summary>
    public double PlaybackPacingJitterMs { get; init; }
    /// <summary>当前抖动缓冲深度（毫秒）。</summary>
    public double JitterDepthMs { get; init; }
    /// <summary>当前抖动缓冲目标深度（毫秒）。</summary>
    public double JitterTargetMs { get; init; }
    /// <summary>NACK 请求数（按缺失包去重）。</summary>
    public long NackRequested { get; init; }
    /// <summary>NACK 命中（请求后补到的包）。</summary>
    public long NackHit { get; init; }
    /// <summary>NACK 命中率（0~100）。</summary>
    public double NackHitRate { get; init; }
    /// <summary>采集入队帧数 / 发送线程处理帧数（诊断节拍）。</summary>
    public long CaptureFrames { get; init; }
    public long SendFrames { get; init; }
    public long SendHeartbeat { get; init; }
    public long QueueDepth { get; init; }

    /// <summary>编码采样率与实际带宽/模式（来自 Opus TOC）。</summary>
    public int SampleRateHz { get; init; }
    public double ActualKbps { get; init; }
    public string CodecMode { get; init; } = "";
    /// <summary>PLC 原因拆分：缺包（NACK 未及时补到）与欠载。</summary>
    public long PlcGap { get; init; }
    public long PlcUnderrun { get; init; }
    /// <summary>播放缓冲见底次数（事件驱动播放的实际卡顿指标）。</summary>
    public long PlaybackStarved { get; init; }
    /// <summary>播放后端（WASAPI 事件驱动 / WaveOutEvent）。</summary>
    public string PlaybackBackend { get; init; } = "";
    /// <summary>因序号已过或重复而丢弃的重传/重复包数量。</summary>
    public long DuplicateDropped { get; init; }

    /// <summary>当前处于高保真档（96kbps）的接收端数量。</summary>
    public int HighTierPeers { get; init; }
    /// <summary>当前自动降为标准档（32kbps）的接收端数量。</summary>
    public int StandardTierPeers { get; init; }

    // 延迟分段统计（毫秒）
    public double EncodeMs { get; init; }
    public double TransitMs { get; init; }
    public double JitterWaitMs { get; init; }
    public double DecodeMs { get; init; }
    public double PlaybackBufferMs { get; init; }
}

/// <summary>单个 peer 当前媒体连接方式与上下行实际码率，供界面展示。</summary>
public sealed class PeerMediaInfo
{
    public string PeerId { get; init; } = "";
    public string Mode { get; init; } = "";
    public bool Direct { get; init; }
    /// <summary>该对端发给我方的实际码率（kbps）。</summary>
    public double RecvKbps { get; init; }
    /// <summary>我方发给该对端的实际码率（kbps）。</summary>
    public double SendKbps { get; init; }
    /// <summary>当前是否使用高保真档（96kbps）；弱网时自动降为标准档（32kbps）。</summary>
    public bool HighTier { get; init; }
}

/// <summary>
/// UDP 媒体层：单 socket 多路复用；一次 Opus 编码按 peer 分发，每个 peer 独立解抖动、解码与 PLC。
/// 支持动态码率/FEC、NACK 重传、按方向 TURN/对等中转（只转发原始 Opus，不解码）。
/// </summary>
public sealed class MediaSession : IDisposable
{
    private const byte TypeAudio = 0;
    private const byte TypeNack = 1;
    private const byte TypePing = 2;
    private const byte TypePong = 3;
    private const byte TypeRelayAudio = 4;
    private const byte TypeRelaySend = 5;

    private const int AudioHeader = 9;
    private const int MaxJitterPackets = 50;
    private const int HighFidelityMemberLimit = 8;

    private readonly object _gate = new();
    private readonly Dictionary<string, PeerState> _peers = new();
    private readonly Dictionary<string, string> _endpointToPeer = new();
    private readonly Dictionary<uint, byte[]> _recent = new();
    private readonly Dictionary<string, RelayBinding> _bindings = new();
    private readonly Dictionary<string, string> _duties = new();
    private readonly Denoiser _denoiser = new();
    private readonly List<IPEndPoint> _localCandidates = new();
    private readonly BitrateController _bitrate = new();

    private CancellationTokenSource? _cts;
    private Socket? _socket;
    private OpusEncoder? _encoder;
    /// <summary>高保真档编码器（96kbps）；与标准档同时编码，按接收端网络独立选择。</summary>
    private OpusEncoder? _encoderHigh;
    private readonly object _encoderGate = new();
    private AudioCapture? _capture;
    private AudioPlayback? _playback;
    /// <summary>已选择的麦克风设备（WaveIn 序号，空为系统默认）与扬声器 endpoint ID。</summary>
    private string _captureDeviceId = "";
    private string _playbackDeviceId = "";
    /// <summary>本端停止接收播放（不写入声卡），不影响其他客户端。</summary>
    private volatile bool _playbackMuted;
    private TurnAllocation? _turn;
    private Action<string, object>? _signal;
    private string _selfId = "";
    private int _localPort;
    private uint _seq;
    private bool _running;
    private bool _simulate;
    private bool _muted;
    private bool _speaking;
    private long _packetsSent;
    private long _packetsReceived;
    private long _framesDecoded;
    private long _framesConcealed;
    private long _lastLevelTicks;
    private long _nackWindowStart;
    private int _nackWindowCount;
    private long _lastPing;
    private double _uplinkLoss;
    private long _badUpSince;
    private long _badDownSince;
    private long _relayCooldownUntil;
    private string? _relayPeerId;
    private bool _relayUp;
    private bool _relayDown;
    private Thread? _receiveThread;
    private Thread? _mixThread;
    private Thread? _toneThread;
    private Thread? _sourceThread;
    private volatile int _simulatedTxLossPercent;
    private long _simulatedDropped;
    private long _encodeTicks;
    private long _encodeCount;
    private long _transitMsTotal;
    private long _transitCount;
    private readonly ConcurrentQueue<short[]> _captureQueue = new();
    private readonly AutoResetEvent _captureSignal = new(false);
    private Thread? _sendThread;
    private long _pacingJitterUs;
    private long _mixJitterUs;
    private long _lastMixTick;
    private long _captureFrames;
    private long _sendFrames;
    private long _sendHeartbeat;
    private long _actualKbpsX100;
    private string _codecMode = "";
    private volatile int _simulatedRxJitterMs;

    public event Action<string>? Info;
    public event Action<string>? Error;
    public event Action<bool>? LocalSpeaking;
    public event Action<float>? LocalLevel;

    public bool IsRunning => _running;
    public bool IsMuted => _muted;

    /// <summary>DRED 开关（默认关闭）。Concentus 无原生 DRED，这里用弱网冗余包近似。</summary>
    public bool DredEnabled { get; set; }

    /// <summary>采集侧降噪开关与强度（1 轻度 / 2 标准 / 3 强力）。</summary>
    public bool NoiseSuppressionEnabled
    {
        get => _denoiser.Enabled;
        set => _denoiser.Enabled = value;
    }

    public int NoiseSuppressionLevel
    {
        get => _denoiser.Level;
        set => _denoiser.Level = value;
    }

    /// <summary>高保真模式（默认开启）：同时编码 96kbps 与 32kbps 两档，按每个接收端网络独立选择。</summary>
    public bool HighFidelity { get; set; } = true;

    public void SetNoiseSuppression(bool enabled, int level)
    {
        _denoiser.Enabled = enabled;
        _denoiser.Level = level;
    }

    public void SetHighFidelity(bool enabled)
    {
        HighFidelity = enabled;
        if (_encoder is null)
        {
            return;
        }
        lock (_encoderGate)
        {
            // 标准档固定从 32kbps 起步；关闭高保真后由自适应控制器继续降/升档
            _bitrate.Reset(_encoder);
        }
    }

    /// <summary>切换麦克风设备（空为系统默认）；通话中立即重启采集。</summary>
    public void SetCaptureDevice(string deviceId)
    {
        _captureDeviceId = deviceId ?? "";
        if (!_running || _simulate || PcmSource is not null || !CaptureAudio)
        {
            return;
        }
        try
        {
            _capture?.Dispose();
        }
        catch
        {
            // 忽略旧设备释放异常
        }
        _capture = new AudioCapture(EnqueueFrame);
        if (!_capture.Start(CaptureDeviceIndex()))
        {
            Error?.Invoke("麦克风启动失败：" + (_capture.LastError ?? "未知错误") + "，仅接收");
        }
    }

    /// <summary>切换扬声器设备（空为系统默认）；通话中立即重启播放。</summary>
    public void SetPlaybackDevice(string deviceId)
    {
        _playbackDeviceId = deviceId ?? "";
        if (!_running || _simulate || !PlayAudio)
        {
            return;
        }
        try
        {
            _playback?.Dispose();
        }
        catch
        {
            // 忽略旧设备释放异常
        }
        _playback = new AudioPlayback();
        if (!_playback.Start(_playbackDeviceId))
        {
            Error?.Invoke("播放设备启动失败：" + (_playback.LastError ?? "未知错误"));
        }
    }

    private int CaptureDeviceIndex() =>
        int.TryParse(_captureDeviceId, out var index) && index >= 0 ? index : -1;

    /// <summary>本端停止/恢复接收播放。</summary>
    public void SetPlaybackMuted(bool muted) => _playbackMuted = muted;

    /// <summary>仅本端静音某个 peer 的声音。</summary>
    public void SetPeerMuted(string peerId, bool muted)
    {
        lock (_gate)
        {
            if (_peers.TryGetValue(peerId, out var peer))
            {
                peer.LocallyMuted = muted;
            }
        }
    }

    /// <summary>满员自检时可关闭解码，模拟单个客户端的真实负载。</summary>
    public bool DecodeAudio { get; set; } = true;

    /// <summary>是否打开扬声器播放（测试链路可关闭，避免本机重复出声）。</summary>
    public bool PlayAudio { get; set; } = true;

    /// <summary>是否打开麦克风采集（测试链路可关闭）。</summary>
    public bool CaptureAudio { get; set; } = true;

    /// <summary>测试用 PCM 源：每 20ms 拉取一帧，返回 null 表示音源结束。</summary>
    public Func<short[]?>? PcmSource { get; set; }

    /// <summary>测试用：按百分比在发送端丢弃音频包，用于验证 NACK/PLC/码率降档。</summary>
    public int SimulatedTxLossPercent
    {
        get => _simulatedTxLossPercent;
        set => _simulatedTxLossPercent = Math.Clamp(value, 0, 90);
    }

    /// <summary>测试用：关闭 NACK 重传，模拟重传不可用的最坏情况以验证 PLC。</summary>
    public bool NackEnabled { get; set; } = true;

    /// <summary>测试用：每个音频包额外重复发送的次数，用于验证接收端去重。</summary>
    public int SimulatedDuplicateCount
    {
        get => _simulatedDuplicates;
        set => _simulatedDuplicates = Math.Clamp(value, 0, 3);
    }

    private int _simulatedDuplicates;
    private bool _timerAcquired;
    private AudioDiagnosticsWriter? _diag;

    /// <summary>抖动缓冲自适应；关闭时退回固定最小缓冲（用于前后对比）。</summary>
    public bool AdaptiveJitter { get; set; } = true;

    /// <summary>弱网自动切中继；合成链路测试关闭，避免注入丢包触发中转导致单链路静音。</summary>
    public bool AutoRelay { get; set; } = true;

    /// <summary>测试用：接收端随机延迟 0~N ms，模拟网络抖动。</summary>
    public int SimulatedRxJitterMs
    {
        get => _simulatedRxJitterMs;
        set => _simulatedRxJitterMs = Math.Clamp(value, 0, 200);
    }

    public long SimulatedDropped => Interlocked.Read(ref _simulatedDropped);

    public MediaStats Stats
    {
        get
        {
            lock (_gate)
            {
                var played = _peers.Values.Where(p => p.Received > 0).ToList();
                double loss = _peers.Count == 0 ? 0 : _peers.Values.Average(p => p.LossRate);
                double rtt = played.Count == 0 ? 0 : played.Average(p => p.RttMs);
                double jitter = played.Count == 0 ? 0 : played.Average(p => p.JitterMs);
                long waitCount = _peers.Values.Sum(p => p.WaitCount);
                long waitMs = _peers.Values.Sum(p => p.WaitMsTotal);
                long decodeCount = _peers.Values.Sum(p => p.DecodeCount);
                long decodeMs = _peers.Values.Sum(p => p.DecodeMsTotal);
                long underruns = _peers.Values.Sum(p => p.Underruns);
                long nackRequested = _peers.Values.Sum(p => p.NackRequests);
                long nackHit = _peers.Values.Sum(p => p.NackHit);
                long plcGap = _peers.Values.Sum(p => p.PlcGap);
                long plcUnderrun = _peers.Values.Sum(p => p.PlcUnderrun);
                long dupDropped = _peers.Values.Sum(p => p.DuplicateDropped);
                double targetMs = played.Count == 0 ? 0 : played.Average(p => p.TargetPackets) * 20;
                double depthMs = played.Count == 0 ? 0 : played.Average(p => p.BufferedCount) * 20;
                int highTier = HighFidelity ? _peers.Values.Count(p => p.HighTier) : 0;
                int standardTier = HighFidelity ? _peers.Values.Count(p => !p.HighTier) : 0;
                return new MediaStats
                {
                    Underruns = underruns,
                    PacingJitterMs = Round1(Interlocked.Read(ref _pacingJitterUs) / 1000.0),
                    PlaybackPacingJitterMs = Round1(Interlocked.Read(ref _mixJitterUs) / 1000.0),
                    JitterDepthMs = Round1(depthMs),
                    JitterTargetMs = Round1(targetMs),
                    NackRequested = nackRequested,
                    NackHit = nackHit,
                    NackHitRate = nackRequested == 0 ? 0 : Math.Round(nackHit * 100.0 / nackRequested, 1),
                    CaptureFrames = Interlocked.Read(ref _captureFrames),
                    SendFrames = Interlocked.Read(ref _sendFrames),
                    SendHeartbeat = Interlocked.Read(ref _sendHeartbeat),
                    QueueDepth = _captureQueue.Count,
                    SampleRateHz = OpusEncoder.SampleRate,
                    ActualKbps = Math.Round(Interlocked.Read(ref _actualKbpsX100) / 100.0, 1),
                    CodecMode = _codecMode,
                    PlcGap = plcGap,
                    PlcUnderrun = plcUnderrun,
                    PlaybackStarved = _playback?.StarvedEvents ?? 0,
                    PlaybackBackend = _playback?.BackendName ?? "",
                    DuplicateDropped = dupDropped,
                    EncodeMs = Round1(_encodeCount == 0 ? 0 : _encodeTicks * 1000.0 / Stopwatch.Frequency / _encodeCount),
                    TransitMs = Round1(_transitCount == 0 ? 0 : (double)_transitMsTotal / _transitCount),
                    JitterWaitMs = Round1(waitCount == 0 ? 0 : (double)waitMs / waitCount),
                    DecodeMs = Round1(decodeCount == 0 ? 0 : (double)decodeMs / decodeCount),
                    PlaybackBufferMs = Round1(_playback?.BufferedDurationMs ?? 0),
                    Running = _running,
                    Peers = _peers.Count,
                    PeersWithAudio = played.Count,
                    LocalPort = _localPort,
                    PacketsSent = Interlocked.Read(ref _packetsSent),
                    PacketsReceived = Interlocked.Read(ref _packetsReceived),
                    FramesDecoded = Interlocked.Read(ref _framesDecoded),
                    FramesConcealed = Interlocked.Read(ref _framesConcealed),
                    TurnReady = _turn is not null,
                    TurnTransport = _turn?.TransportName ?? "",
                    TurnRelay = _turn?.RelayEndPoint.ToString() ?? "",
                    Speaking = _speaking,
                    BitrateKbps = HighFidelity ? 96 : _bitrate.CurrentKbps,
                    HighTierPeers = highTier,
                    StandardTierPeers = standardTier,
                    LossPercent = Math.Round(loss * 100, 1),
                    RttMs = Math.Round(rtt, 0),
                    JitterMs = Math.Round(jitter, 1),
                    RelayInfo = RelayInfo(),
                    SimulatedDropped = SimulatedDropped,
                };
            }
        }
    }

    /// <summary>各 peer 当前连接方式：直连 / 中继 UDP / 中继 TCP。</summary>
    public IReadOnlyList<PeerMediaInfo> PeersInfo
    {
        get
        {
            var list = new List<PeerMediaInfo>();
            string turnTransport = _turn?.TransportName ?? "";
            lock (_gate)
            {
                foreach (var peer in _peers.Values)
                {
                    string mode;
                    bool direct;
                    if (!peer.SeqInit && peer.Received == 0)
                    {
                        mode = "等待连接";
                        direct = false;
                    }
                    else if (peer.ViaTurn)
                    {
                        mode = "中继 " + (turnTransport.Equals("tcp", StringComparison.OrdinalIgnoreCase) ? "TCP" : "UDP");
                        direct = false;
                    }
                    else if (peer.LastRecvType == "relay")
                    {
                        mode = "中继 UDP";
                        direct = false;
                    }
                    else
                    {
                        mode = "直连";
                        direct = true;
                    }
                    list.Add(new PeerMediaInfo
                    {
                        PeerId = peer.Id,
                        Mode = mode,
                        Direct = direct,
                        RecvKbps = Math.Round(peer.RecvKbps, 1),
                        SendKbps = Math.Round(peer.SendKbps, 1),
                        HighTier = peer.HighTier,
                    });
                }
            }
            return list;
        }
    }

    private static double Round1(double value) => Math.Round(value, 1);

    private string RelayInfo()
    {
        if (_relayPeerId is null)
        {
            return "";
        }
        var dir = _relayUp && _relayDown ? "双向" : _relayUp ? "上行" : "下行";
        return $"{dir}经 {_relayPeerId}";
    }

    public bool Start(string selfId, IEnumerable<string> peerIds, IReadOnlyList<IceServerDto>? iceServers,
        Action<string, object> signal, bool simulateAudio)
    {
        Stop();
        _selfId = selfId;
        _signal = signal;
        _simulate = simulateAudio;
        _muted = false;
        _speaking = false;
        _seq = 0;
        _relayPeerId = null;
        _relayUp = false;
        _relayDown = false;
        _relayCooldownUntil = 0;
        _badUpSince = 0;
        _badDownSince = 0;
        _uplinkLoss = 0;
        _cts = new CancellationTokenSource();
        _nackWindowStart = Environment.TickCount64;
        _nackWindowCount = 0;

        if (!OpenSocket())
        {
            return false;
        }

        try
        {
            _encoder = new OpusEncoder(32000);
            _bitrate.Apply(_encoder);
            // 标准档编码器始终维持 32k；高保真档按接收端选择，不在标准编码器上叠加动态码率
            _bitrate.SetHighFidelity(_encoder, false);
            if (HighFidelity)
            {
                _encoderHigh = new OpusEncoder(96000);
            }
        }
        catch (Exception ex)
        {
            Error?.Invoke("Opus 初始化失败：" + ex.Message);
            Stop();
            return false;
        }

        _localCandidates.Clear();
        _localCandidates.AddRange(CollectLocalCandidates());
        _denoiser.Reset();
        _running = true;

        // 20ms 出帧依赖 1ms 定时器精度；同时降低 GC 停顿对音频线程的影响
        if (!_timerAcquired)
        {
            TimerResolution.Acquire();
            _timerAcquired = true;
        }
        try
        {
            System.Runtime.GCSettings.LatencyMode = System.Runtime.GCLatencyMode.SustainedLowLatency;
        }
        catch
        {
            // 运行时不支持时保持默认
        }

        if (_simulate)
        {
            _toneThread = new Thread(ToneLoop) { IsBackground = true, Name = "ovo-tone" };
            _toneThread.Priority = ThreadPriority.AboveNormal;
            _toneThread.Start();
        }
        else
        {
            if (PlayAudio)
            {
                _playback = new AudioPlayback();
                if (!_playback.Start(_playbackDeviceId))
                {
                    Error?.Invoke("播放设备启动失败：" + (_playback.LastError ?? "未知错误"));
                }
            }
            if (PcmSource is not null)
            {
                _sourceThread = new Thread(SourceLoop) { IsBackground = true, Name = "ovo-src" };
                _sourceThread.Priority = ThreadPriority.AboveNormal;
                _sourceThread.Start();
            }
            else if (CaptureAudio)
            {
                _capture = new AudioCapture(EnqueueFrame);
                if (!_capture.Start(CaptureDeviceIndex()))
                {
                    Error?.Invoke("麦克风启动失败：" + (_capture.LastError ?? "未知错误") + "，仅接收");
                }
            }
        }

        _sendThread = new Thread(SendLoop) { IsBackground = true, Name = "ovo-send" };
        _sendThread.Priority = ThreadPriority.AboveNormal;
        _sendThread.Start();
        _receiveThread = new Thread(ReceiveLoop) { IsBackground = true, Name = "ovo-udp-rx" };
        _receiveThread.Priority = ThreadPriority.AboveNormal;
        _receiveThread.Start();
        _mixThread = new Thread(MixLoop) { IsBackground = true, Name = "ovo-mix" };
        _mixThread.Priority = ThreadPriority.Highest;
        _mixThread.Start();

        foreach (var id in peerIds)
        {
            AddPeer(id);
        }

        if (iceServers is not null)
        {
            _ = Task.Run(() => TurnLoopAsync(iceServers, _cts.Token));
        }
        _ = Task.Run(() => PolicyLoopAsync(_cts.Token));

        _diag = new AudioDiagnosticsWriter(
            _selfId,
            () => Stats,
            $"播放后端: {(_playback?.BackendName ?? "未启用")}",
            $"采集: {(PcmSource is not null ? "测试音源" : CaptureAudio ? "WaveIn 48kHz/16bit/单声道 20ms" : "关闭")}",
            "定时器精度: timeBeginPeriod(1)",
            "GC: SustainedLowLatency");

        var mode = HighFidelity ? "高保真" : "标准";
        Info?.Invoke(simulateAudio
            ? $"媒体层已启动（模拟音频）· UDP {_localPort} · {mode} {_bitrate.CurrentKbps}kbps"
            : $"Opus 48kHz · 降噪{(_denoiser.Enabled ? _denoiser.Level + "档" : "关")} · UDP {_localPort} · {mode} {_bitrate.CurrentKbps}kbps");
        return true;
    }

    private bool OpenSocket()
    {
        try
        {
            var socket = new Socket(AddressFamily.InterNetworkV6, SocketType.Dgram, ProtocolType.Udp)
            {
                DualMode = true,
                ReceiveBufferSize = 1 << 20,
                SendBufferSize = 1 << 20,
            };
            socket.Bind(new IPEndPoint(IPAddress.IPv6Any, 0));
            _socket = socket;
        }
        catch
        {
            try
            {
                var socket = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp)
                {
                    ReceiveBufferSize = 1 << 20,
                    SendBufferSize = 1 << 20,
                };
                socket.Bind(new IPEndPoint(IPAddress.Any, 0));
                _socket = socket;
            }
            catch (Exception ex)
            {
                Error?.Invoke("UDP 端口绑定失败：" + ex.Message);
                return false;
            }
        }

        _localPort = ((IPEndPoint)_socket!.LocalEndPoint!).Port;
        return true;
    }

    public void SetMuted(bool muted)
    {
        _muted = muted;
        if (muted && _speaking)
        {
            _speaking = false;
            LocalSpeaking?.Invoke(false);
        }
    }

    public void AddPeer(string peerId)
    {
        if (!_running || string.IsNullOrEmpty(peerId) || peerId == _selfId)
        {
            return;
        }
        bool added;
        lock (_gate)
        {
            added = !_peers.ContainsKey(peerId);
            if (added)
            {
                _peers[peerId] = new PeerState { Id = peerId };
            }
        }
        if (added)
        {
            SendCandidatesTo(peerId);
            ScheduleCandidateRequest(peerId);
        }
    }

    public void RemovePeer(string peerId)
    {
        PeerState? removed = null;
        lock (_gate)
        {
            if (_peers.Remove(peerId, out var peer))
            {
                removed = peer;
                foreach (var key in peer.Endpoints.Keys)
                {
                    _endpointToPeer.Remove(key);
                }
            }
            _bindings.Remove(peerId);
            _duties.Remove(peerId);
        }
        removed?.Decoder?.Dispose();
    }

    public void SetPeers(IEnumerable<string> peerIds)
    {
        if (!_running)
        {
            return;
        }
        var wanted = new HashSet<string>(peerIds);
        wanted.Remove(_selfId);
        List<string> remove;
        lock (_gate)
        {
            remove = _peers.Keys.Where(id => !wanted.Contains(id)).ToList();
        }
        foreach (var id in remove)
        {
            RemovePeer(id);
        }
        foreach (var id in wanted)
        {
            AddPeer(id);
        }
    }

    /// <summary>测试用：每个 peer 只保留 127.0.0.1 候选，避免多网卡副本掩盖注入丢包。</summary>
    public void RestrictToLoopback()
    {
        lock (_gate)
        {
            foreach (var peer in _peers.Values)
            {
                foreach (var key in peer.Endpoints.Keys.ToList())
                {
                    if (peer.Endpoints[key].Address.Equals(IPAddress.Loopback))
                    {
                        continue;
                    }
                    _endpointToPeer.Remove(key);
                    peer.Endpoints.Remove(key);
                }
            }
        }
    }

    /// <summary>处理服务端下发的 signal：候选与中转协商。</summary>
    public void HandleSignal(string from, JsonElement data)
    {
        if (!_running || string.IsNullOrEmpty(from) || data.ValueKind != JsonValueKind.Object)
        {
            return;
        }
        if (!data.TryGetProperty("kind", out var kind) || kind.GetString() is not { } kindName)
        {
            return;
        }

        switch (kindName)
        {
            case "candidates":
                if (data.TryGetProperty("items", out var items) && items.ValueKind == JsonValueKind.Array)
                {
                    foreach (var item in items.EnumerateArray())
                    {
                        HandleCandidate(from, item);
                    }
                }
                break;
            case "candidate":
                HandleCandidate(from, data);
                break;
            case "need-candidates":
                AddPeer(from);
                SendCandidatesTo(from, true);
                break;
            case "relay-request":
                HandleRelayRequest(from, data);
                break;
            case "relay-accept":
                HandleRelayAccept(from, data);
                break;
            case "relay-active":
                HandleRelayActive(from, data);
                break;
            case "relay-off":
                lock (_gate)
                {
                    _bindings.Remove(from);
                }
                break;
        }
    }

    private void HandleCandidate(string from, JsonElement data)
    {
        if (data.ValueKind != JsonValueKind.Object)
        {
            return;
        }
        var addr = data.TryGetProperty("addr", out var addrValue) ? addrValue.GetString() : null;
        var port = data.TryGetProperty("port", out var portValue) && portValue.TryGetInt32(out var p) ? p : 0;
        var type = data.TryGetProperty("type", out var typeValue) ? typeValue.GetString() : "host";
        if (string.IsNullOrEmpty(addr) || port <= 0 || port > 65535 || !IPAddress.TryParse(addr, out var ip))
        {
            return;
        }

        var endpoint = new IPEndPoint(ip, port);
        if (IsSelfEndpoint(endpoint))
        {
            return;
        }

        bool isNewPeer = false;
        lock (_gate)
        {
            if (!_peers.TryGetValue(from, out var peer))
            {
                peer = new PeerState { Id = from };
                _peers[from] = peer;
                isNewPeer = true;
            }
            var key = endpoint.ToString();
            if (peer.Endpoints.TryAdd(key, endpoint))
            {
                _endpointToPeer[key] = from;
                peer.EndpointTypes[key] = type;
            }
        }

        _turn?.EnsurePermission(endpoint);
        if (isNewPeer)
        {
            SendCandidatesTo(from);
            ScheduleCandidateRequest(from);
        }
        if (type == "relay")
        {
            Info?.Invoke("已获取对端 TURN 中继候选");
        }
    }

    private void ScheduleCandidateRequest(string peerId)
    {
        _ = Task.Run(async () =>
        {
            foreach (var delayMs in new[] { 2000, 4000 })
            {
                try
                {
                    await Task.Delay(delayMs).ConfigureAwait(false);
                    bool empty;
                    bool noTraffic;
                    lock (_gate)
                    {
                        empty = _peers.TryGetValue(peerId, out var peer) && peer.Endpoints.Count == 0;
                        noTraffic = _peers.TryGetValue(peerId, out var p2) && p2.Received == 0;
                    }
                    if (!_running)
                    {
                        return;
                    }
                    if (noTraffic)
                    {
                        // 直连 2 秒无收包，补发中继候选，让 TURN 兜底而不是静默切走
                        TrySendRelayCandidate(peerId);
                    }
                    if (!empty)
                    {
                        return;
                    }
                    _signal?.Invoke(peerId, new Dictionary<string, object?> { ["kind"] = "need-candidates" });
                }
                catch
                {
                    return;
                }
            }
        });
    }

    private bool IsSelfEndpoint(IPEndPoint endpoint)
    {
        if (endpoint.Port != _localPort)
        {
            return false;
        }
        return _localCandidates.Any(local => local.Address.Equals(endpoint.Address));
    }

    private void SendCandidatesTo(string peerId, bool force = false)
    {
        var signal = _signal;
        if (signal is null)
        {
            return;
        }
        lock (_gate)
        {
            if (!_peers.TryGetValue(peerId, out var peer) || (peer.CandidatesSent && !force))
            {
                return;
            }
            peer.CandidatesSent = true;
        }

        var items = new List<Dictionary<string, object?>>();
        foreach (var endpoint in _localCandidates)
        {
            items.Add(new Dictionary<string, object?>
            {
                ["addr"] = endpoint.Address.ToString(),
                ["port"] = _localPort,
                ["type"] = "host",
            });
        }
        signal(peerId, new Dictionary<string, object?>
        {
            ["kind"] = "candidates",
            ["codec"] = "opus",
            ["items"] = items,
        });
        // 先只交换直连候选；2 秒内没有任何直连收包时才补发 TURN 中继候选。
    }

    private void TrySendRelayCandidate(string peerId)
    {
        var signal = _signal;
        var relay = _turn?.RelayEndPoint;
        if (signal is null || relay is null || relay.Port == 0)
        {
            return;
        }
        lock (_gate)
        {
            if (!_peers.TryGetValue(peerId, out var peer) || peer.RelaySent)
            {
                return;
            }
            peer.RelaySent = true;
        }
        signal(peerId, new Dictionary<string, object?>
        {
            ["kind"] = "candidate",
            ["addr"] = relay.Address.ToString(),
            ["port"] = relay.Port,
            ["type"] = "relay",
            ["codec"] = "opus",
            ["proto"] = "udp",
        });
    }

    /// <summary>采集回调只入队，编码与发送在独立线程完成，避免阻塞声卡回调造成节拍抖动。</summary>
    private void EnqueueFrame(short[] frame)
    {
        if (!_running)
        {
            return;
        }
        if (_captureQueue.Count >= 6)
        {
            return;
        }
        _captureQueue.Enqueue(frame);
        Interlocked.Increment(ref _captureFrames);
        _captureSignal.Set();
    }

    private void SendLoop()
    {
        var cts = _cts;
        if (cts is null)
        {
            return;
        }
        long last = 0;
        while (!cts.IsCancellationRequested)
        {
            Interlocked.Increment(ref _sendHeartbeat);
            if (!_captureQueue.TryDequeue(out var frame))
            {
                _captureSignal.WaitOne(20);
                continue;
            }
            long now = Environment.TickCount64;
            if (last != 0)
            {
                double deviation = Math.Abs(now - last - 20.0);
                double smoothed = Interlocked.Read(ref _pacingJitterUs) / 1000.0 * 0.9 + deviation * 0.1;
                Interlocked.Exchange(ref _pacingJitterUs, (long)(smoothed * 1000));
            }
            last = now;
            Interlocked.Increment(ref _sendFrames);
            ProcessFrame(frame);
        }
    }

    private void ProcessFrame(short[] frame)
    {
        if (!_running)
        {
            return;
        }
        if (_muted)
        {
            SetSpeaking(false);
            return;
        }

        bool speaking = _denoiser.Process(frame, frame.Length, out var level);
        SetSpeaking(speaking);
        var now = Environment.TickCount64;
        if (now - Interlocked.Read(ref _lastLevelTicks) >= 100)
        {
            Interlocked.Exchange(ref _lastLevelTicks, now);
            LocalLevel?.Invoke(level);
        }

        byte[]? stdPayload = null;
        byte[]? highPayload = null;
        int length = 0;
        long encodeStart = Stopwatch.GetTimestamp();
        try
        {
            lock (_encoderGate)
            {
                if (_encoder is null)
                {
                    return;
                }
                length = _encoder.Encode(frame);
                if (length > 0)
                {
                    stdPayload = _encoder.Packet[..length].ToArray();
                }
                if (HighFidelity)
                {
                    // 双档同时编码：高保真 96kbps + 标准 32kbps，按每个接收端网络独立选择
                    _encoderHigh ??= new OpusEncoder(96000);
                    int lossPercent = (int)Math.Clamp(Math.Round(Math.Max(_uplinkLoss, CurrentLoss()) * 100), 0, 40);
                    _encoderHigh.SetPacketLoss(lossPercent);
                    int highLength = _encoderHigh.Encode(frame);
                    if (highLength > 0)
                    {
                        highPayload = _encoderHigh.Packet[..highLength].ToArray();
                    }
                }
                else if (_encoderHigh is not null)
                {
                    _encoderHigh.Dispose();
                    _encoderHigh = null;
                }
            }
        }
        catch
        {
            return;
        }
        Interlocked.Add(ref _encodeTicks, Stopwatch.GetTimestamp() - encodeStart);
        Interlocked.Increment(ref _encodeCount);
        if (length <= 0 || stdPayload is null)
        {
            return;
        }

        var seq = ++_seq;
        uint ts = (uint)Environment.TickCount64;
        var packet = BuildAudioPacket(seq, ts, stdPayload);
        var highPacket = highPayload is null ? null : BuildAudioPacket(seq, ts, highPayload);

        // 实测码率（含 VBR 波动）与 TOC 实际带宽，供界面与测试报告；有高保真档时按其统计
        int measuredLength = highPayload?.Length ?? length;
        double instantKbps = measuredLength * 8 / 0.02 / 1000.0;
        double previousKbps = Interlocked.Read(ref _actualKbpsX100) / 100.0;
        Interlocked.Exchange(ref _actualKbpsX100,
            (long)((previousKbps * 0.9 + instantKbps * 0.1) * 100));
        _codecMode = OpusEncoder.DescribePacket(highPayload ?? stdPayload);

        lock (_gate)
        {
            // NACK 重传统一用高保真包，任何档位都能解码
            _recent[seq] = highPacket ?? packet;
            while (_recent.Count > 200)
            {
                _recent.Remove(_recent.Keys.Min());
            }
        }

        FanOut(seq, ts, stdPayload, highPayload);

    }

    private static byte[] BuildAudioPacket(uint seq, uint timestamp, byte[] payload)
    {
        var packet = new byte[AudioHeader + payload.Length];
        packet[0] = TypeAudio;
        WriteSeq(packet, 1, seq);
        WriteTimestamp(packet, 5, timestamp);
        payload.CopyTo(packet.AsSpan(AudioHeader));
        return packet;
    }

    private void FanOut(uint seq, uint ts, byte[] stdPayload, byte[]? highPayload)
    {
        List<(PeerState Peer, List<IPEndPoint> Endpoints, string? RelayId, bool DownRelay)> targets = new();
        string? upRelay;
        bool relayUp;
        bool dual;
        lock (_gate)
        {
            upRelay = _relayPeerId;
            relayUp = _relayUp;
            dual = HighFidelity && highPayload is not null;
            foreach (var peer in _peers.Values)
            {
                // 已收到过直连包时只发确认过的地址，避免同时向 TURN 中继复制流量
                var endpoints = peer.Confirmed is { } confirmed
                    ? new List<IPEndPoint> { confirmed }
                    : peer.Endpoints.Values.ToList();
                if (endpoints.Count == 0)
                {
                    continue;
                }
                _bindings.TryGetValue(peer.Id, out var binding);
                targets.Add((peer, endpoints, binding?.RelayId, binding?.Down ?? false));
            }
        }

        var stdPacket = BuildAudioPacket(seq, ts, stdPayload);
        var highPacket = highPayload is null ? stdPacket : BuildAudioPacket(seq, ts, highPayload);

        // 上行已代理：只发给中转者，由它转发给所有人
        if (relayUp && upRelay is not null)
        {
            var relayEndpoints = ResolveEndpoints(upRelay);
            if (relayEndpoints.Count > 0)
            {
                SendControl(relayEndpoints, BuildRelayAudio(seq, ts, _selfId, highPayload ?? stdPayload));
                // 对被代理下行的成员，仍按需发给其下行中转者
                foreach (var target in targets)
                {
                    if (target.DownRelay && target.RelayId is not null && target.RelayId != upRelay)
                    {
                        var relay = ResolveEndpoints(target.RelayId);
                        if (relay.Count > 0)
                        {
                            var payload = dual && target.Peer.HighTier ? highPayload! : stdPayload;
                            target.Peer.AddSentBytes(payload.Length);
                            SendControl(relay, BuildRelaySend(seq, ts, _selfId, target.Peer.Id, payload));
                        }
                    }
                }
                return;
            }
        }

        var sent = 0;
        foreach (var target in targets)
        {
            var payload = dual && target.Peer.HighTier ? highPayload! : stdPayload;
            target.Peer.AddSentBytes(payload.Length);
            if (target.DownRelay && target.RelayId is not null)
            {
                var relayEndpoints = ResolveEndpoints(target.RelayId);
                if (relayEndpoints.Count == 0)
                {
                    continue;
                }
                SendControl(relayEndpoints, BuildRelaySend(seq, ts, _selfId, target.Peer.Id, payload));
                sent += relayEndpoints.Count;
                continue;
            }
            var datagram = ReferenceEquals(payload, stdPayload) ? stdPacket : highPacket;
            SendDatagram(target.Endpoints, datagram);
            sent += target.Endpoints.Count;
            for (int copy = 0; copy < _simulatedDuplicates; copy++)
            {
                SendDatagram(target.Endpoints, datagram);
                sent += target.Endpoints.Count;
            }
            if (DredEnabled && (_bitrate.CurrentKbps <= 12000 || CurrentLoss() > 0.08))
            {
                SendDatagram(target.Endpoints, datagram);
            }
        }
        Interlocked.Add(ref _packetsSent, sent);
    }

    private double CurrentLoss()
    {
        lock (_gate)
        {
            return _peers.Count == 0 ? 0 : _peers.Values.Average(p => p.LossRate);
        }
    }

    private List<IPEndPoint> ResolveEndpoints(string peerId)
    {
        lock (_gate)
        {
            return _peers.TryGetValue(peerId, out var peer) ? peer.Endpoints.Values.ToList() : new List<IPEndPoint>();
        }
    }

    private void SendDatagram(List<IPEndPoint> endpoints, byte[] data)
    {
        foreach (var endpoint in endpoints)
        {
            SendUdp(endpoint, data);
            if (_turn is { } turn && IsPublic(endpoint.Address))
            {
                turn.Send(endpoint, data);
            }
        }
    }

    private void SendControl(List<IPEndPoint> endpoints, byte[] data)
    {
        foreach (var endpoint in endpoints)
        {
            SendUdp(endpoint, data);
        }
    }

    private void SendUdp(IPEndPoint endpoint, byte[] data)
    {
        var socket = _socket;
        if (socket is null)
        {
            return;
        }
        // 测试注入：仅丢音频包（含 NACK 重传），控制包不受影响
        if (_simulatedTxLossPercent > 0 && data.Length > 0 &&
            (data[0] == TypeAudio || data[0] == TypeRelayAudio) &&
            Random.Shared.Next(100) < _simulatedTxLossPercent)
        {
            Interlocked.Increment(ref _simulatedDropped);
            return;
        }
        var target = endpoint;
        if (socket.AddressFamily == AddressFamily.InterNetworkV6 &&
            endpoint.AddressFamily == AddressFamily.InterNetwork)
        {
            target = new IPEndPoint(endpoint.Address.MapToIPv6(), endpoint.Port);
        }
        try
        {
            socket.SendTo(data, target);
        }
        catch
        {
            // 单个对端发送失败不影响其他成员
        }
    }

    private static bool IsPublic(IPAddress ip)
    {
        if (ip.AddressFamily == AddressFamily.InterNetwork)
        {
            var b = ip.GetAddressBytes();
            return !(b[0] == 10 || b[0] == 127 || (b[0] == 192 && b[1] == 168) ||
                     (b[0] == 172 && b[1] >= 16 && b[1] <= 31) || (b[0] == 169 && b[1] == 254));
        }
        return !(ip.IsIPv6LinkLocal || ip.IsIPv6SiteLocal || ip.IsIPv6Multicast ||
                 IPAddress.IPv6Loopback.Equals(ip) || (ip.GetAddressBytes()[0] & 0xFE) == 0xFC);
    }

    private void ReceiveLoop()
    {
        var socket = _socket;
        var cts = _cts;
        if (socket is null || cts is null)
        {
            return;
        }
        socket.ReceiveTimeout = 250;
        var buffer = new byte[2048];
        EndPoint remote = socket.AddressFamily == AddressFamily.InterNetworkV6
            ? new IPEndPoint(IPAddress.IPv6Any, 0)
            : new IPEndPoint(IPAddress.Any, 0);
        while (!cts.IsCancellationRequested)
        {
            try
            {
                int n = socket.ReceiveFrom(buffer, ref remote);
                if (n > 1 && remote is IPEndPoint endpoint)
                {
                    HandleDatagram(Normalize(endpoint), buffer, n);
                }
            }
            catch (SocketException ex) when (ex.SocketErrorCode == SocketError.TimedOut ||
                                             ex.SocketErrorCode == SocketError.WouldBlock)
            {
                // 继续轮询
            }
            catch
            {
                if (!cts.IsCancellationRequested)
                {
                    Thread.Sleep(50);
                }
            }
        }
    }

    private static IPEndPoint Normalize(IPEndPoint endpoint) =>
        endpoint.Address.IsIPv4MappedToIPv6
            ? new IPEndPoint(endpoint.Address.MapToIPv4(), endpoint.Port)
            : endpoint;

    private void HandleDatagram(IPEndPoint endpoint, byte[] buffer, int length, bool viaTurn = false)
    {
        switch (buffer[0])
        {
            case TypeAudio:
                if (length > AudioHeader)
                {
                    var payload = new byte[length - AudioHeader];
                    Buffer.BlockCopy(buffer, AudioHeader, payload, 0, payload.Length);
                    DispatchAudio(endpoint, ReadSeq(buffer, 1), payload, ReadTimestamp(buffer, 5), viaTurn);
                }
                break;
            case TypeNack:
                if (length >= AudioHeader)
                {
                    HandleNack(endpoint, ReadSeq(buffer, 1));
                }
                break;
            case TypePing:
                if (length >= 13)
                {
                    var pong = new byte[13];
                    pong[0] = TypePong;
                    Buffer.BlockCopy(buffer, 1, pong, 1, 12);
                    SendUdp(endpoint, pong);
                }
                break;
            case TypePong:
                if (length >= 13)
                {
                    long ticks = BitConverter.ToInt64(buffer, 5);
                    double rtt = (Environment.TickCount64 - ticks) & 0x7FFFFFFF;
                    var peer = FindPeerByEndpoint(endpoint);
                    if (peer is not null)
                    {
                        peer.RttMs = peer.RttMs <= 0 ? rtt : peer.RttMs * 0.8 + rtt * 0.2;
                    }
                }
                break;
            case TypeRelayAudio:
                if (length > AudioHeader + 1)
                {
                    int idLen = buffer[AudioHeader];
                    int offset = AudioHeader + 1 + idLen;
                    if (idLen > 0 && offset <= length)
                    {
                        var origin = Encoding.UTF8.GetString(buffer, AudioHeader + 1, idLen);
                        var payload = new byte[length - offset];
                        Buffer.BlockCopy(buffer, offset, payload, 0, payload.Length);
                        DispatchAudioByPeerId(origin, ReadSeq(buffer, 1), payload, "relay");
                    }
                }
                break;
            case TypeRelaySend:
                HandleRelaySend(endpoint, buffer, length);
                break;
        }
    }

    private void HandleNack(IPEndPoint endpoint, uint seq)
    {
        if (!NackEnabled)
        {
            return;
        }
        byte[]? packet;
        lock (_gate)
        {
            _recent.TryGetValue(seq, out packet);
            _nackWindowCount++;
        }
        // 对方请求重传说明我方下行丢了包，用于该 peer 的独立降档判断
        FindPeerByEndpoint(endpoint)?.NoteOutboundNack();
        if (packet is not null)
        {
            SendUdp(endpoint, packet);
        }
    }

    private void HandleRelaySend(IPEndPoint endpoint, byte[] buffer, int length)
    {
        int offset = AudioHeader;
        if (offset >= length)
        {
            return;
        }
        int originLen = buffer[offset++];
        if (originLen <= 0 || offset + originLen >= length)
        {
            return;
        }
        var origin = Encoding.UTF8.GetString(buffer, offset, originLen);
        offset += originLen;
        int targetLen = buffer[offset++];
        if (targetLen <= 0 || offset + targetLen > length)
        {
            return;
        }
        var target = Encoding.UTF8.GetString(buffer, offset, targetLen);
        offset += targetLen;
        bool allowed;
        lock (_gate)
        {
            allowed = _duties.ContainsKey(target);
        }
        if (!allowed)
        {
            return;
        }
        var payload = new byte[length - offset];
        Buffer.BlockCopy(buffer, offset, payload, 0, payload.Length);
        var endpoints = ResolveEndpoints(target);
        if (endpoints.Count == 0)
        {
            return;
        }
        SendControl(endpoints, BuildRelayAudio(ReadSeq(buffer, 1), ReadTimestamp(buffer, 5), origin, payload));
    }

    private PeerState? FindPeerByEndpoint(IPEndPoint endpoint)
    {
        lock (_gate)
        {
            if (_endpointToPeer.TryGetValue(endpoint.ToString(), out var peerId) &&
                _peers.TryGetValue(peerId, out var peer))
            {
                return peer;
            }
            foreach (var item in _peers.Values)
            {
                if (item.Endpoints.Values.Any(ep => ep.Address.Equals(endpoint.Address)))
                {
                    return item;
                }
            }
        }
        return null;
    }

    private void DispatchAudio(IPEndPoint endpoint, uint seq, byte[] payload, uint sendTs, bool viaTurn)
    {
        PeerState? peer;
        string endpointKey = endpoint.ToString();
        string type = "host";
        lock (_gate)
        {
            if (_endpointToPeer.TryGetValue(endpointKey, out var peerId) &&
                _peers.TryGetValue(peerId, out peer))
            {
                if (!peer.EndpointTypes.TryGetValue(endpointKey, out type))
                {
                    type = "host";
                }
            }
            else
            {
                peer = null;
                foreach (var item in _peers.Values)
                {
                    if (item.Endpoints.Values.Any(ep => ep.Address.Equals(endpoint.Address)))
                    {
                        peer = item;
                        break;
                    }
                }
            }
        }
        if (peer is null)
        {
            return;
        }

        lock (_gate)
        {
            peer.Confirmed = endpoint;
            peer.ViaTurn = viaTurn;
            peer.LastRecvType = type;
        }
        RecordTransit(sendTs);
        Enqueue(peer, seq, payload);
    }

    private void DispatchAudioByPeerId(string peerId, uint seq, byte[] payload, string type)
    {
        PeerState? peer;
        lock (_gate)
        {
            _peers.TryGetValue(peerId, out peer);
        }
        if (peer is null)
        {
            return;
        }
        lock (_gate)
        {
            peer.LastRecvType = type;
            peer.ViaTurn = false;
        }
        Enqueue(peer, seq, payload);
    }

    /// <summary>记录发送端时间戳到接收时刻的差值（同机测试可视为网络+排队延迟）。</summary>
    private void RecordTransit(uint sendTs)
    {
        if (sendTs == 0)
        {
            return;
        }
        uint delta = unchecked((uint)Environment.TickCount64 - sendTs);
        if (delta > 10000)
        {
            return;
        }
        Interlocked.Add(ref _transitMsTotal, delta);
        Interlocked.Increment(ref _transitCount);
    }

    private void Enqueue(PeerState peer, uint seq, byte[] payload)
    {
        int jitter = _simulatedRxJitterMs;
        if (jitter > 0)
        {
            int delay = Random.Shared.Next(0, jitter + 1);
            _ = Task.Run(async () =>
            {
                await Task.Delay(delay).ConfigureAwait(false);
                EnqueueCore(peer, seq, payload);
            });
            return;
        }
        EnqueueCore(peer, seq, payload);
    }

    private void EnqueueCore(PeerState peer, uint seq, byte[] payload)
    {
        bool needNack;
        uint missingStart = 0;
        uint missingCount = 0;
        lock (_gate)
        {
            needNack = peer.Insert(seq, payload, out missingStart, out missingCount);
        }
        if (needNack)
        {
            // 只统计新到达的音频负载，供界面显示「该用户发给我的实际码率」
            peer.AddRecvBytes(Math.Max(0, payload.Length - AudioHeader));
        }
        Interlocked.Increment(ref _packetsReceived);
        if (!needNack || !NackEnabled)
        {
            return;
        }
        var now = Environment.TickCount64;
        var endpoints = ResolveEndpoints(peer.Id).Take(2).ToList();
        // 发现缺口立刻请求，不再等 100ms 窗口，避免字中间出现 2~4 帧空档
        for (uint i = 0; i < Math.Min(missingCount, 5u); i++)
        {
            uint nackSeq = missingStart + i;
            if (!peer.MarkNackRequested(nackSeq, now))
            {
                continue;
            }
            var packet = new byte[AudioHeader];
            packet[0] = TypeNack;
            WriteSeq(packet, 1, nackSeq);
            SendControl(endpoints, packet);
        }
    }

    private void OnTurnData(IPEndPoint peer, byte[] payload)
    {
        if (payload.Length > 1)
        {
            HandleDatagram(Normalize(peer), payload, payload.Length, true);
        }
    }

    private void MixLoop()
    {
        var cts = _cts;
        if (cts is null)
        {
            return;
        }
        var mix = new short[OpusEncoder.FrameSamples];
        var scratch = new short[OpusEncoder.FrameSamples];
        var clock = Stopwatch.StartNew();
        long next = 0;
        while (!cts.IsCancellationRequested)
        {
            long loopTick = clock.ElapsedMilliseconds;
            long previousTick = Interlocked.Read(ref _lastMixTick);
            if (previousTick != 0)
            {
                double deviation = Math.Abs(loopTick - previousTick - 20.0);
                double smoothed = Interlocked.Read(ref _mixJitterUs) / 1000.0 * 0.9 + deviation * 0.1;
                Interlocked.Exchange(ref _mixJitterUs, (long)(smoothed * 1000));
            }
            Interlocked.Exchange(ref _lastMixTick, loopTick);

            Array.Clear(mix);
            PeerState[] peers;
            lock (_gate)
            {
                peers = _peers.Values.ToArray();
            }

            foreach (var peer in peers)
            {
                if (peer.Decoder is null)
                {
                    peer.Decoder = new OpusDecoder();
                }
                if (!DecodeAudio || peer.LocallyMuted)
                {
                    peer.Drain();
                    continue;
                }
                long decodeStart = Stopwatch.GetTimestamp();
                int samples = peer.Pull(peer.Decoder, scratch, out bool concealed, AdaptiveJitter);
                if (samples > 0)
                {
                    peer.AddDecodeSample(Stopwatch.GetElapsedTime(decodeStart).TotalMilliseconds);
                    for (int i = 0; i < samples; i++)
                    {
                        int sum = mix[i] + scratch[i];
                        mix[i] = (short)Math.Clamp(sum, short.MinValue, short.MaxValue);
                    }
                    if (concealed)
                    {
                        Interlocked.Increment(ref _framesConcealed);
                    }
                    else
                    {
                        Interlocked.Increment(ref _framesDecoded);
                    }
                }
            }

            if (_playback is not null && !_playbackMuted)
            {
                _playback.Write(mix, mix.Length);
            }

            next += 20;
            long nowMs = clock.ElapsedMilliseconds;
            // 已落后超过一帧时直接重锚，绝不连续补写多帧，避免播放端瞬间涌入一批音频
            if (next < nowMs - 20)
            {
                next = nowMs;
            }
            WaitUntil(clock, next);
        }
    }

    /// <summary>高精度等待：粗睡到接近目标时刻后用自旋补齐，配合 timeBeginPeriod(1) 稳定 20ms 节拍。</summary>
    private static void WaitUntil(Stopwatch clock, long dueMs)
    {
        while (true)
        {
            long remain = dueMs - clock.ElapsedMilliseconds;
            if (remain <= 0)
            {
                return;
            }
            if (remain > 2)
            {
                Thread.Sleep((int)(remain - 1));
            }
            else
            {
                Thread.SpinWait(120);
            }
        }
    }

    private void ToneLoop()
    {
        var cts = _cts;
        if (cts is null)
        {
            return;
        }
        var frame = new short[OpusEncoder.FrameSamples];
        double phase = 0;
        var clock = Stopwatch.StartNew();
        long next = 0;
        while (!cts.IsCancellationRequested)
        {
            for (int i = 0; i < frame.Length; i++)
            {
                frame[i] = (short)(Math.Sin(phase) * 7800);
                phase += 2 * Math.PI * 440 / OpusEncoder.SampleRate;
            }
            EnqueueFrame(frame);
            next += 20;
            long nowMs = clock.ElapsedMilliseconds;
            // 已落后超过一帧时直接重锚，绝不连续补写多帧，避免播放端瞬间涌入一批音频
            if (next < nowMs - 20)
            {
                next = nowMs;
            }
            WaitUntil(clock, next);
        }
    }

    /// <summary>测试用音源线程：按 20ms 节奏从 PcmSource 拉取一帧，走完整编码/分发链路。</summary>
    private void SourceLoop()
    {
        var cts = _cts;
        if (cts is null)
        {
            return;
        }
        var clock = Stopwatch.StartNew();
        long next = 0;
        while (!cts.IsCancellationRequested)
        {
            short[]? frame;
            try
            {
                frame = PcmSource?.Invoke();
            }
            catch
            {
                frame = null;
            }
            if (frame is null)
            {
                // 测试音源可能被重新开始；保持线程存活等待下一次有效帧
                Thread.Sleep(10);
                continue;
            }
            if (frame.Length < OpusEncoder.FrameSamples)
            {
                var padded = new short[OpusEncoder.FrameSamples];
                frame.CopyTo(padded, 0);
                frame = padded;
            }
            EnqueueFrame(frame);
            next += 20;
            long nowMs = clock.ElapsedMilliseconds;
            // 已落后超过一帧时直接重锚，绝不连续补写多帧，避免播放端瞬间涌入一批音频
            if (next < nowMs - 20)
            {
                next = nowMs;
            }
            WaitUntil(clock, next);
        }
    }

    private void SetSpeaking(bool speaking)
    {
        if (_speaking == speaking)
        {
            return;
        }
        _speaking = speaking;
        LocalSpeaking?.Invoke(speaking);
    }

    /// <summary>每秒评估码率、RTT/抖动与中转触发；中转生效后 30 秒内不再评估。</summary>
    private async Task PolicyLoopAsync(CancellationToken token)
    {
        try
        {
            while (!token.IsCancellationRequested)
            {
                await Task.Delay(1000, token).ConfigureAwait(false);
                if (!_running || _encoder is null)
                {
                    continue;
                }
                var now = Environment.TickCount64;
                double lossDown;
                double rtt;
                double jitter;
                List<PeerState> peers;
                lock (_gate)
                {
                    peers = _peers.Values.ToList();
                    lossDown = peers.Count == 0 ? 0 : peers.Average(p => p.LossRate);
                    rtt = peers.Count == 0 ? 0 : peers.Average(p => p.RttMs);
                    jitter = peers.Count == 0 ? 0 : peers.Average(p => p.JitterMs);
                }
                foreach (var peer in peers)
                {
                    peer.SampleStats(now);
                }
                if (HighFidelity)
                {
                    UpdatePeerTiers(peers, now);
                }

                if (now - _nackWindowStart >= 1000)
                {
                    _uplinkLoss = _nackWindowCount / 50.0;
                    _nackWindowCount = 0;
                    _nackWindowStart = now;
                }

                if (HighFidelity)
                {
                    // 双档同时编码时，标准档固定 32kbps，只补充丢包补偿提示
                    _bitrate.ApplyLoss(_encoder, Math.Max(_uplinkLoss, lossDown));
                }
                else
                {
                    _bitrate.Update(_encoder, _uplinkLoss, lossDown, rtt, jitter, now);
                }

                // 高保真模式：人数达到上限时回落标准模式并提示；单个弱网成员按 peer 独立降档
                if (HighFidelity)
                {
                    int members;
                    lock (_gate)
                    {
                        members = _peers.Count + 1;
                    }
                    if (members >= HighFidelityMemberLimit)
                    {
                        HighFidelity = false;
                        _bitrate.SetHighFidelity(_encoder, false);
                        Info?.Invoke($"高保真已自动回落标准模式（频道已有 {members} 人）");
                    }
                }

                if (now - _lastPing >= 2000)
                {
                    _lastPing = now;
                    SendPings();
                }

                bool upBad = _uplinkLoss > 0.1;
                bool downBad = lossDown > 0.1;
                _badUpSince = upBad ? (_badUpSince == 0 ? now : _badUpSince) : 0;
                _badDownSince = downBad ? (_badDownSince == 0 ? now : _badDownSince) : 0;

                if (_relayPeerId is not null || now < _relayCooldownUntil)
                {
                    continue;
                }
                bool needUp = upBad && now - _badUpSince >= 5000;
                bool needDown = downBad && now - _badDownSince >= 5000;
                if ((needUp || needDown) && AutoRelay)
                {
                    EvaluateRelay(needUp, needDown);
                }
            }
        }
        catch (OperationCanceledException)
        {
            // 正常退出
        }
    }

    /// <summary>
    /// 按每个接收端自己的丢包（对方 NACK）与 RTT 选择高保真/标准档；
    /// 降档在持续 1 秒变差后执行，恢复需连续 5 秒健康，避免频繁切换。
    /// </summary>
    private void UpdatePeerTiers(List<PeerState> peers, long now)
    {
        foreach (var peer in peers)
        {
            double loss = peer.OutLossRate;
            bool bad = loss > 0.08 || peer.RttMs > 300;
            bool healthy = loss < 0.03 && peer.RttMs < 150;
            if (peer.HighTier)
            {
                if (bad && now - peer.TierSince >= 1000)
                {
                    peer.HighTier = false;
                    peer.TierSince = now;
                    peer.TierOkSince = 0;
                    Info?.Invoke($"{peer.Id} 网络变差（丢包 {loss * 100:F0}% · RTT {peer.RttMs:F0}ms），已降至 32kbps");
                }
                continue;
            }
            if (!healthy)
            {
                peer.TierOkSince = 0;
                continue;
            }
            if (peer.TierOkSince == 0)
            {
                peer.TierOkSince = now;
            }
            if (now - peer.TierOkSince >= 5000 && now - peer.TierSince >= 2000)
            {
                peer.HighTier = true;
                peer.TierSince = now;
                peer.TierOkSince = 0;
                Info?.Invoke($"{peer.Id} 网络恢复，已回到 96kbps 高保真");
            }
        }
    }

    /// <summary>媒体层 RTT 探测（type=2/3），用于码率与中转决策。</summary>
    private void SendPings()
    {
        List<IPEndPoint> targets = new();
        lock (_gate)
        {
            foreach (var peer in _peers.Values)
            {
                targets.AddRange(peer.Endpoints.Values);
            }
        }
        if (targets.Count == 0)
        {
            return;
        }
        var packet = new byte[13];
        packet[0] = TypePing;
        BitConverter.GetBytes(Environment.TickCount64).CopyTo(packet, 5);
        foreach (var endpoint in targets)
        {
            SendUdp(endpoint, packet);
        }
    }

    private void EvaluateRelay(bool up, bool down)
    {
        string? bestId = null;
        int bestScore = -1;
        lock (_gate)
        {
            foreach (var peer in _peers.Values)
            {
                if (!peer.Endpoints.Any())
                {
                    continue;
                }
                // 选择收包最多（连通性最好）的对端作为中转者
                if (peer.Received > bestScore)
                {
                    bestScore = peer.Received;
                    bestId = peer.Id;
                }
            }
        }
        if (bestId is null || bestScore <= 0)
        {
            return;
        }
        _relayCooldownUntil = Environment.TickCount64 + 30000;
        var scope = up && down ? "both" : up ? "up" : "down";
        _signal?.Invoke(bestId, new Dictionary<string, object?>
        {
            ["kind"] = "relay-request",
            ["scope"] = scope,
        });
        Info?.Invoke($"网络持续变差，请求 {bestId} 中转（{scope}）");
    }

    private void HandleRelayRequest(string from, JsonElement data)
    {
        var scope = data.TryGetProperty("scope", out var scopeValue) ? scopeValue.GetString() : "down";
        if (scope is not ("up" or "down" or "both"))
        {
            return;
        }
        lock (_gate)
        {
            if (_duties.Count >= 4)
            {
                return;
            }
            _duties[from] = scope;
        }
        _signal?.Invoke(from, new Dictionary<string, object?>
        {
            ["kind"] = "relay-accept",
            ["scope"] = scope,
        });
        Info?.Invoke($"同意为 {from} 中转（{scope}）");
    }

    private void HandleRelayAccept(string from, JsonElement data)
    {
        var scope = (data.TryGetProperty("scope", out var scopeValue) ? scopeValue.GetString() : null) ?? "down";
        _relayPeerId = from;
        _relayUp = scope is "up" or "both";
        _relayDown = scope is "down" or "both";
        _relayCooldownUntil = Environment.TickCount64 + 30000;
        BroadcastRelayActive(scope);
        Info?.Invoke($"{from} 已接受中转（{scope}）");
    }

    private void BroadcastRelayActive(string scope)
    {
        List<string> ids;
        lock (_gate)
        {
            ids = _peers.Keys.ToList();
        }
        foreach (var id in ids)
        {
            _signal?.Invoke(id, new Dictionary<string, object?>
            {
                ["kind"] = "relay-active",
                ["target"] = _selfId,
                ["relay"] = _relayPeerId,
                ["scope"] = scope,
            });
        }
    }

    private void HandleRelayActive(string from, JsonElement data)
    {
        var relay = data.TryGetProperty("relay", out var relayValue) ? relayValue.GetString() : null;
        var scope = data.TryGetProperty("scope", out var scopeValue) ? scopeValue.GetString() : "down";
        if (string.IsNullOrEmpty(relay))
        {
            return;
        }
        lock (_gate)
        {
            _bindings[from] = new RelayBinding
            {
                RelayId = relay,
                Up = scope is "up" or "both",
                Down = scope is "down" or "both",
            };
        }
    }

    private async Task TurnLoopAsync(IReadOnlyList<IceServerDto> iceServers, CancellationToken token)
    {
        var servers = iceServers
            .Where(s => (s.Urls ?? new List<string>()).Any(u =>
                u.StartsWith("turn:", StringComparison.OrdinalIgnoreCase)))
            .ToList();
        if (servers.Count == 0)
        {
            return;
        }

        while (!token.IsCancellationRequested)
        {
            foreach (var server in servers)
            {
                try
                {
                    var allocation = await TurnAllocation.AllocateAsync(server, TimeSpan.FromSeconds(4), token)
                        .ConfigureAwait(false);
                    allocation.DataReceived += OnTurnData;
                    _turn = allocation;
                    Info?.Invoke($"TURN 中继已就绪（{allocation.TransportName}）");
                    List<string> peerIds;
                    List<IPEndPoint> endpoints;
                    lock (_gate)
                    {
                        peerIds = _peers.Keys.ToList();
                        endpoints = _peers.Values.SelectMany(p => p.Endpoints.Values).ToList();
                    }
                    foreach (var endpoint in endpoints)
                    {
                        allocation.EnsurePermission(endpoint);
                    }
                    foreach (var peerId in peerIds)
                    {
                        bool directWorks;
                        lock (_gate)
                        {
                            directWorks = _peers.TryGetValue(peerId, out var peer) && peer.Received > 0;
                        }
                        if (!directWorks)
                        {
                            TrySendRelayCandidate(peerId);
                        }
                    }
                    return;
                }
                catch (OperationCanceledException)
                {
                    return;
                }
                catch
                {
                    // 尝试下一个 TURN 地址
                }
            }

            try
            {
                await Task.Delay(TimeSpan.FromSeconds(30), token).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                return;
            }
        }
    }

    private static List<IPEndPoint> CollectLocalCandidates()
    {
        IPAddress? v4 = null;
        IPAddress? v6 = null;
        try
        {
            foreach (var nif in NetworkInterface.GetAllNetworkInterfaces())
            {
                if (nif.OperationalStatus != OperationalStatus.Up ||
                    nif.NetworkInterfaceType == NetworkInterfaceType.Loopback)
                {
                    continue;
                }
                foreach (var unicast in nif.GetIPProperties().UnicastAddresses)
                {
                    var ip = unicast.Address;
                    if (ip.AddressFamily == AddressFamily.InterNetwork)
                    {
                        if (v4 is null && !IPAddress.IsLoopback(ip) && !ip.ToString().StartsWith("169.254."))
                        {
                            v4 = ip;
                        }
                    }
                    else if (ip.AddressFamily == AddressFamily.InterNetworkV6)
                    {
                        if (v6 is null && !ip.IsIPv6LinkLocal && !ip.IsIPv6Multicast &&
                            !ip.Equals(IPAddress.IPv6Loopback) && !ip.IsIPv6SiteLocal)
                        {
                            v6 = ip;
                        }
                    }
                }
            }
        }
        catch
        {
            // 忽略接口枚举异常
        }

        var result = new List<IPEndPoint>(4);
        if (v4 is not null)
        {
            result.Add(new IPEndPoint(v4, 0));
        }
        if (v6 is not null)
        {
            result.Add(new IPEndPoint(v6, 0));
        }
        result.Add(new IPEndPoint(IPAddress.Loopback, 0));
        result.Add(new IPEndPoint(IPAddress.IPv6Loopback, 0));
        return result;
    }

    private static byte[] BuildRelayAudio(uint seq, uint ts, string origin, byte[] opus)
    {
        var id = Encoding.UTF8.GetBytes(origin);
        var packet = new byte[AudioHeader + 1 + id.Length + opus.Length];
        packet[0] = TypeRelayAudio;
        WriteSeq(packet, 1, seq);
        WriteTimestamp(packet, 5, ts);
        packet[AudioHeader] = (byte)id.Length;
        id.CopyTo(packet, AudioHeader + 1);
        opus.CopyTo(packet, AudioHeader + 1 + id.Length);
        return packet;
    }

    private static byte[] BuildRelaySend(uint seq, uint ts, string origin, string target, byte[] opus)
    {
        var originBytes = Encoding.UTF8.GetBytes(origin);
        var targetBytes = Encoding.UTF8.GetBytes(target);
        var packet = new byte[AudioHeader + 1 + originBytes.Length + 1 + targetBytes.Length + opus.Length];
        packet[0] = TypeRelaySend;
        WriteSeq(packet, 1, seq);
        WriteTimestamp(packet, 5, ts);
        int offset = AudioHeader;
        packet[offset++] = (byte)originBytes.Length;
        originBytes.CopyTo(packet, offset);
        offset += originBytes.Length;
        packet[offset++] = (byte)targetBytes.Length;
        targetBytes.CopyTo(packet, offset);
        offset += targetBytes.Length;
        opus.CopyTo(packet, offset);
        return packet;
    }

    private static void WriteSeq(byte[] buffer, int offset, uint seq)
    {
        buffer[offset] = (byte)(seq >> 24);
        buffer[offset + 1] = (byte)(seq >> 16);
        buffer[offset + 2] = (byte)(seq >> 8);
        buffer[offset + 3] = (byte)seq;
    }

    private static uint ReadSeq(byte[] buffer, int offset) =>
        (uint)((buffer[offset] << 24) | (buffer[offset + 1] << 16) | (buffer[offset + 2] << 8) | buffer[offset + 3]);

    private static void WriteTimestamp(byte[] buffer, int offset, uint ts)
    {
        buffer[offset] = (byte)(ts >> 24);
        buffer[offset + 1] = (byte)(ts >> 16);
        buffer[offset + 2] = (byte)(ts >> 8);
        buffer[offset + 3] = (byte)ts;
    }

    private static uint ReadTimestamp(byte[] buffer, int offset)
    {
        if (buffer.Length < offset + 4)
        {
            return 0;
        }
        return (uint)((buffer[offset] << 24) | (buffer[offset + 1] << 16) | (buffer[offset + 2] << 8) | buffer[offset + 3]);
    }

    public void Stop()
    {
        if (!_running && _socket is null && _encoder is null)
        {
            return;
        }
        _running = false;
        _cts?.Cancel();
        _diag?.Dispose();
        _diag = null;
        if (_timerAcquired)
        {
            _timerAcquired = false;
            TimerResolution.Release();
        }
        try
        {
            System.Runtime.GCSettings.LatencyMode = System.Runtime.GCLatencyMode.Interactive;
        }
        catch
        {
            // 忽略
        }

        try
        {
            _socket?.Dispose();
        }
        catch
        {
            // 忽略
        }
        _socket = null;

        _capture?.Dispose();
        _capture = null;
        _playback?.Dispose();
        _playback = null;

        if (_speaking)
        {
            _speaking = false;
            LocalSpeaking?.Invoke(false);
        }

        var turn = Interlocked.Exchange(ref _turn, null);
        turn?.Dispose();

        JoinQuietly(_receiveThread);
        JoinQuietly(_mixThread);
        JoinQuietly(_toneThread);
        JoinQuietly(_sourceThread);
        JoinQuietly(_sendThread);
        _receiveThread = null;
        _mixThread = null;
        _toneThread = null;
        _sourceThread = null;
        _sendThread = null;
        _captureQueue.Clear();

        lock (_gate)
        {
            foreach (var peer in _peers.Values)
            {
                peer.Decoder?.Dispose();
            }
            _peers.Clear();
            _endpointToPeer.Clear();
            _recent.Clear();
            _bindings.Clear();
            _duties.Clear();
        }
        lock (_encoderGate)
        {
            _encoder?.Dispose();
            _encoder = null;
            _encoderHigh?.Dispose();
            _encoderHigh = null;
        }
        _localCandidates.Clear();
        _cts?.Dispose();
        _cts = null;
        _localPort = 0;
        _simulatedTxLossPercent = 0;
        Interlocked.Exchange(ref _simulatedDropped, 0);
    }

    private static void JoinQuietly(Thread? thread)
    {
        if (thread is null || thread == Thread.CurrentThread)
        {
            return;
        }
        try
        {
            thread.Join(400);
        }
        catch
        {
            // 忽略
        }
    }

    public void Dispose() => Stop();

    private sealed class RelayBinding
    {
        public string RelayId = "";
        public bool Up;
        public bool Down;
    }

    /// <summary>每个 peer 的抖动缓冲、丢包统计与解码状态。</summary>
    private sealed class PeerState
    {
        private readonly object _sync = new();
        public string Id = "";
        public readonly Dictionary<string, IPEndPoint> Endpoints = new();
        public readonly Dictionary<string, string> EndpointTypes = new();
        public readonly SortedDictionary<uint, PacketEntry> Buffer = new();
        public IPEndPoint? Confirmed;
        public bool ViaTurn;
        public string LastRecvType = "host";
        public OpusDecoder? Decoder;
        public bool CandidatesSent;
        public bool RelaySent;
        public bool SeqInit;
        public uint NextSeq;
        public uint PrevSeq;
        public long LastArrival;
        public long LastNackAt;
        public long WindowStart;
        public int WindowRecv;
        public int WindowGap;
        public int PlcStreak;
        public double JitterMs;
        public double RttMs;
        public int Received;
        /// <summary>仅本端静音该 peer：包照常收，解码/混音时丢弃。</summary>
        public volatile bool LocallyMuted;
        /// <summary>已播放/缓冲中重复到达的包，直接丢弃，避免同一段音频重复播放。</summary>
        public long DuplicateDropped;
        public int BufferedCount
        {
            get
            {
                lock (_sync)
                {
                    return Buffer.Count;
                }
            }
        }

        public void AddRecvBytes(int bytes) => Interlocked.Add(ref _recvBytes, bytes);
        public void AddSentBytes(int bytes) => Interlocked.Add(ref _sentBytes, bytes);
        public void NoteOutboundNack() => Interlocked.Increment(ref _nackOut);

        /// <summary>每秒结算一次上下行码率与 NACK 丢包率。</summary>
        public void SampleStats(long now)
        {
            if (_statWindowStart == 0)
            {
                _statWindowStart = now;
                return;
            }
            long elapsed = now - _statWindowStart;
            if (elapsed < 500)
            {
                return;
            }
            long recv = Interlocked.Exchange(ref _recvBytes, 0);
            long sent = Interlocked.Exchange(ref _sentBytes, 0);
            long nack = Interlocked.Exchange(ref _nackOut, 0);
            RecvKbps = recv * 8.0 / elapsed;
            SendKbps = sent * 8.0 / elapsed;
            // 50 包/秒；NACK 占比即可近似下行丢包
            OutLossRate = Math.Min(1.0, nack * 20.0 / elapsed);
            _statWindowStart = now;
        }
        public long WaitMsTotal;
        public long WaitCount;
        public long DecodeMsTotal;
        public long DecodeCount;

        // 每用户上下行实际码率与按 peer 的双档选择
        public double RecvKbps;
        public double SendKbps;
        /// <summary>由对方 NACK 估算的我方发送丢包率（0~1）。</summary>
        public double OutLossRate;
        /// <summary>当前是否使用 96kbps 高保真档；弱网时降为 32kbps 标准档。</summary>
        public bool HighTier = true;
        public long TierSince;
        public long TierOkSince;
        private long _statWindowStart;
        private long _recvBytes;
        private long _sentBytes;
        private long _nackOut;

        // 自适应抖动缓冲
        public int TargetPackets = 3;
        public bool Primed;
        public long Underruns;
        public long LastDeepenAt;
        public long LastShrinkAt;
        public long LastUnderrunAt;
        public long LastRaiseAt;
        public long JitterHighSince;

        // NACK 命中统计（按缺失包去重）
        public readonly Dictionary<uint, long> NackSeqs = new();
        public long NackRequests;
        public long NackHit;
        public long PlcGap;
        public long PlcUnderrun;

        /// <summary>标记一次 NACK 请求；同一缺失包 200ms 内不重复请求。</summary>
        public bool MarkNackRequested(uint seq, long now)
        {
            lock (_sync)
            {
                if (NackSeqs.TryGetValue(seq, out var at) && now - at < 200)
                {
                    return false;
                }
                NackSeqs[seq] = now;
                NackRequests++;
                if (NackSeqs.Count > 240)
                {
                    foreach (var stale in NackSeqs.Where(kv => now - kv.Value > 2000)
                                 .Select(kv => kv.Key).ToList())
                    {
                        NackSeqs.Remove(stale);
                    }
                }
                return true;
            }
        }

        public double LossRate => WindowRecv + WindowGap == 0
            ? 0
            : (double)WindowGap / (WindowRecv + WindowGap);

        public bool Insert(uint seq, byte[] payload, out uint missingStart, out uint missingCount)
        {
            lock (_sync)
            {
                return InsertLocked(seq, payload, out missingStart, out missingCount);
            }
        }

        private bool InsertLocked(uint seq, byte[] payload, out uint missingStart, out uint missingCount)
        {
            missingStart = 0;
            missingCount = 0;
            var now = Environment.TickCount64;
            if (LastArrival > 0)
            {
                double delta = now - LastArrival;
                JitterMs = JitterMs * 0.95 + Math.Abs(delta - 20) * 0.05;
            }
            LastArrival = now;
            if (NackSeqs.Remove(seq))
            {
                NackHit++;
            }
            if (WindowStart == 0)
            {
                WindowStart = now;
            }
            WindowRecv++;
            Received++;

            if (!SeqInit)
            {
                SeqInit = true;
                NextSeq = seq;
                PrevSeq = seq;
            }
            else if (seq > PrevSeq + 1 && seq - PrevSeq < 1000)
            {
                WindowGap += (int)(seq - PrevSeq - 1);
                missingStart = PrevSeq + 1;
                missingCount = seq - PrevSeq - 1;
            }
            if (seq > PrevSeq)
            {
                PrevSeq = seq;
            }
            if (now - WindowStart >= 5000)
            {
                WindowRecv = 1;
                WindowGap = 0;
                WindowStart = now;
            }

            if (seq < NextSeq)
            {
                DuplicateDropped++;
                return false;
            }
            if (Buffer.ContainsKey(seq))
            {
                DuplicateDropped++;
                return false;
            }
            Buffer[seq] = new PacketEntry { Payload = payload, Arrived = now };
            while (Buffer.Count > MaxJitterPackets)
            {
                Buffer.Remove(Buffer.Keys.First());
            }
            return missingCount > 0;
        }

        /// <summary>取出下一帧；缺包时用 PLC（opus_decode 空包）生成替代音频。</summary>
        public int Pull(OpusDecoder decoder, short[] pcm, out bool concealed, bool adaptive)
        {
            lock (_sync)
            {
                return adaptive
                    ? PullAdaptiveLocked(decoder, pcm, out concealed)
                    : PullLegacyLocked(decoder, pcm, out concealed);
            }
        }

        /// <summary>
        /// 自适应抖动缓冲：稳态基线 3 包（60ms），下限 2 包（40ms）；
        /// 持续抖动（&gt;45ms 且 ≥2s）或欠载才加深，加深后至少 10 秒不回收，
        /// 稳定 10 秒以上才缓慢回落，避免在 1~4 包之间反复跳变。
        /// </summary>
        private int PullAdaptiveLocked(OpusDecoder decoder, short[] pcm, out bool concealed)
        {
            concealed = false;
            if (!SeqInit)
            {
                return 0;
            }
            var now = Environment.TickCount64;

            // 稳态 3 包（60ms）基线，下限 2 包；只有抖动持续 2 秒才加深，
            // 加深后至少 10 秒不回收，避免在 1~4 包之间反复跳变。
            if (JitterMs > 45)
            {
                if (JitterHighSince == 0)
                {
                    JitterHighSince = now;
                }
            }
            else
            {
                JitterHighSince = 0;
            }
            bool sustainedJitter = JitterHighSince != 0 && now - JitterHighSince >= 2000;
            if (sustainedJitter && now - LastDeepenAt >= 2000 && TargetPackets < 8)
            {
                TargetPackets++;
                LastDeepenAt = now;
                LastRaiseAt = now;
            }
            if (TargetPackets > 2 && now - LastRaiseAt >= 10000 && now - LastUnderrunAt >= 10000 &&
                now - LastShrinkAt >= 10000 && JitterMs < 25)
            {
                TargetPackets--;
                LastShrinkAt = now;
            }

            if (!Primed)
            {
                if (Buffer.Count >= TargetPackets)
                {
                    Primed = true;
                }
                else if (Buffer.Count == 0 && now - LastArrival > 60 && PlcStreak < 2)
                {
                    PlcStreak++;
                    PlcUnderrun++;
                    concealed = true;
                    return decoder.Decode(ReadOnlySpan<byte>.Empty, pcm);
                }
                else
                {
                    // 等待缓冲填到目标深度，用静音换取后续连续播放
                    return 0;
                }
            }

            if (Buffer.Count > 0 && Buffer.Keys.First() > NextSeq + (uint)(TargetPackets + 6))
            {
                NextSeq = Buffer.Keys.First();
                Primed = false;
                PlcStreak = 0;
            }

            if (Buffer.TryGetValue(NextSeq, out var entry))
            {
                Buffer.Remove(NextSeq);
                NextSeq++;
                PlcStreak = 0;
                WaitMsTotal += Math.Max(0, now - entry.Arrived);
                WaitCount++;
                return decoder.Decode(entry.Payload, pcm);
            }

            if (Buffer.Count > 0)
            {
                NextSeq++;
                PlcStreak++;
                PlcGap++;
                concealed = true;
                if (PlcStreak >= 3)
                {
                    NextSeq = Buffer.Keys.First();
                    Primed = false;
                    PlcStreak = 0;
                }
                return decoder.Decode(ReadOnlySpan<byte>.Empty, pcm);
            }

            if (now - LastArrival > 40)
            {
                if (now - LastUnderrunAt >= 500)
                {
                    Underruns++;
                    LastUnderrunAt = now;
                    if (TargetPackets < 8)
                    {
                        TargetPackets++;
                        LastRaiseAt = now;
                    }
                }
                Primed = false;
                PlcStreak++;
                PlcUnderrun++;
                concealed = true;
                return decoder.Decode(ReadOnlySpan<byte>.Empty, pcm);
            }
            return 0;
        }

        /// <summary>旧的固定最小缓冲逻辑，仅用于前后对比测试。</summary>
        private int PullLegacyLocked(OpusDecoder decoder, short[] pcm, out bool concealed)
        {
            concealed = false;
            if (!SeqInit)
            {
                return 0;
            }
            var now = Environment.TickCount64;
            int target = Math.Clamp(1 + (int)(JitterMs / 20), 1, 4);

            if (Buffer.Count > 0 && Buffer.Keys.First() > NextSeq + (uint)(target + 5))
            {
                NextSeq = Buffer.Keys.First();
            }

            if (Buffer.TryGetValue(NextSeq, out var entry))
            {
                Buffer.Remove(NextSeq);
                NextSeq++;
                PlcStreak = 0;
                WaitMsTotal += Math.Max(0, now - entry.Arrived);
                WaitCount++;
                return decoder.Decode(entry.Payload, pcm);
            }

            if (Buffer.Count > 0 && Buffer.Count >= target)
            {
                NextSeq++;
                PlcStreak++;
                PlcGap++;
                concealed = true;
                return decoder.Decode(ReadOnlySpan<byte>.Empty, pcm);
            }

            if (Buffer.Count == 0 && now - LastArrival > 40 && PlcStreak < 3)
            {
                Underruns++;
                PlcUnderrun++;
                PlcStreak++;
                concealed = true;
                return decoder.Decode(ReadOnlySpan<byte>.Empty, pcm);
            }
            return 0;
        }

        public void Drain()
        {
            lock (_sync)
            {
                Buffer.Clear();
                Primed = false;
                PlcStreak = 0;
            }
        }

        public void AddDecodeSample(double ms)
        {
            lock (_sync)
            {
                DecodeMsTotal += (long)Math.Round(ms);
                DecodeCount++;
            }
        }

        public sealed class PacketEntry
        {
            public byte[] Payload = Array.Empty<byte>();
            public long Arrived;
        }
    }
}
