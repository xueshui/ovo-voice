namespace VoxMesh.Client.Media;

/// <summary>
/// 轻量自适应降噪 + 自动增益 + VAD（48kHz / 20ms，纯 CPU 时域处理）。
/// 噪声底跟踪后做平滑门限；强度档位控制门限与压制深度，关闭时完全旁路。
/// </summary>
public sealed class Denoiser
{
    private const float MinFloor = 0.0004f;

    private float _hpIn;
    private float _hpOut;
    private float _floor = 0.002f;
    private float _gain = 1f;
    private float _agc = 1f;
    private int _hold;
    private int _level = 1;
    private readonly float[] _hp = new float[OpusEncoder.FrameSamples];

    /// <summary>降噪总开关；关闭后仍计算电平与 VAD，但不做滤波和增益。</summary>
    public bool Enabled { get; set; } = true;

    /// <summary>强度档位：1 轻度 / 2 标准 / 3 强力。</summary>
    public int Level
    {
        get => _level;
        set => _level = Math.Clamp(value, 1, 3);
    }

    /// <summary>原地处理 PCM，返回是否检测到人声；level 为处理后 0~1 电平。</summary>
    public bool Process(short[] pcm, int length, out float level)
    {
        int n = Math.Min(length, _hp.Length);
        if (!Enabled)
        {
            double rawSum = 0;
            for (int i = 0; i < n; i++)
            {
                float x = pcm[i] / 32768f;
                rawSum += x * x;
            }
            float rawRms = (float)Math.Sqrt(rawSum / Math.Max(1, n));
            UpdateFloor(rawRms);
            level = Math.Clamp(rawRms * 8f, 0f, 1f);
            return rawRms > Math.Max(_floor * 2.2f, 0.009f);
        }

        double sum = 0;
        for (int i = 0; i < n; i++)
        {
            float x = pcm[i] / 32768f;
            float y = x - _hpIn + 0.995f * _hpOut;
            _hpIn = x;
            _hpOut = y;
            _hp[i] = y;
            sum += y * y;
        }

        float rms = (float)Math.Sqrt(sum / Math.Max(1, n));
        UpdateFloor(rms);

        float thresholdScale = _level switch { 3 => 3.2f, 2 => 2.4f, _ => 1.7f };
        float floorLimit = _level == 3 ? 0.012f : 0.009f;
        float voiceThreshold = Math.Max(_floor * thresholdScale, floorLimit);
        if (rms > voiceThreshold)
        {
            _hold = _level == 3 ? 10 : 8;
        }
        else if (_hold > 0)
        {
            _hold--;
        }
        bool speaking = _hold > 0;

        float gateTarget = _level switch { 3 => 0.06f, 2 => 0.22f, _ => 0.5f };
        float targetGain = rms > _floor * 1.5f ? 1f : gateTarget;
        float gainStep = targetGain > _gain ? 0.08f : (_level == 3 ? 0.012f : 0.02f);

        float agcTargetLevel = _level switch { 3 => 0.09f, 2 => 0.07f, _ => 0.06f };
        float targetAgc = speaking && rms > 0.001f
            ? Math.Clamp(agcTargetLevel / rms, 0.75f, 1.8f)
            : 1f;
        float agcStep = targetAgc > _agc ? 0.01f : 0.004f;

        for (int i = 0; i < n; i++)
        {
            _gain += (targetGain - _gain) * gainStep;
            _agc += (targetAgc - _agc) * agcStep;
            float v = Math.Clamp(_hp[i] * _gain * _agc, -1f, 1f);
            pcm[i] = (short)(v * 32767f);
        }

        level = Math.Clamp(rms * 8f, 0f, 1f);
        return speaking;
    }

    private void UpdateFloor(float rms)
    {
        if (rms < _floor * 2.2f)
        {
            _floor = Math.Max(MinFloor, _floor * 0.9f + rms * 0.1f);
        }
        else
        {
            _floor = Math.Max(MinFloor, _floor * 0.999f + rms * 0.001f);
        }
    }

    public void Reset()
    {
        _hpIn = 0;
        _hpOut = 0;
        _floor = 0.002f;
        _gain = 1f;
        _agc = 1f;
        _hold = 0;
        Array.Clear(_hp);
    }
}
