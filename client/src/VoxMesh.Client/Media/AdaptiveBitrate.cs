namespace VoxMesh.Client.Media;

/// <summary>
/// 动态码率：标准 32/28/24 kbps（下限 24k，避免掉到窄带），高保真 96/80/64 kbps。
/// 按丢包、RTT、抖动决策；降档快（1 秒一次），升档慢（健康满 5 秒才升一档）。
/// </summary>
public sealed class BitrateController
{
    private static readonly int[] StandardLevels = { 32000, 28000, 24000 };
    private static readonly int[] HighFidelityLevels = { 96000, 80000, 64000 };

    private int[] _levels = StandardLevels;
    private int _index;
    private long _lastChangeAt;
    private long _healthySince;
    private int _lastLossPercent = -1;

    public bool HighFidelity => ReferenceEquals(_levels, HighFidelityLevels);
    public int CurrentBps => _levels[_index];
    public int CurrentKbps => _levels[_index] / 1000;

    public void Apply(OpusEncoder encoder)
    {
        encoder.SetBitrate(CurrentBps);
        ApplyLoss(encoder, 0);
    }

    /// <summary>切换标准/高保真档位，立即套用新的起始码率。</summary>
    public void SetHighFidelity(OpusEncoder encoder, bool enabled)
    {
        var target = enabled ? HighFidelityLevels : StandardLevels;
        if (ReferenceEquals(_levels, target))
        {
            return;
        }
        _levels = target;
        _index = 0;
        _healthySince = 0;
        _lastChangeAt = 0;
        encoder.SetBitrate(CurrentBps);
    }

    /// <summary>回到标准档起始码率（32kbps），用于双档编码切换后重置标准编码器。</summary>
    public void Reset(OpusEncoder encoder)
    {
        _levels = StandardLevels;
        _index = 0;
        _healthySince = 0;
        _lastChangeAt = 0;
        _lastLossPercent = -1;
        Apply(encoder);
    }

    public void ApplyLoss(OpusEncoder encoder, double loss)
    {
        int percent = (int)Math.Clamp(Math.Round(loss * 100), 0, 40);
        if (percent != _lastLossPercent)
        {
            _lastLossPercent = percent;
            encoder.SetPacketLoss(percent);
        }
    }

    /// <summary>每秒调用一次；参数为最近窗口的上下行丢包率、RTT 与抖动。</summary>
    public void Update(OpusEncoder encoder, double lossUp, double lossDown, double rttMs, double jitterMs,
        long nowMs)
    {
        double loss = Math.Max(lossUp, lossDown);

        ApplyLoss(encoder, loss);

        bool bad = loss > 0.08 || rttMs > 300 || jitterMs > 50;
        bool healthy = loss < 0.03 && rttMs < 150 && jitterMs < 25;

        if (bad)
        {
            _healthySince = 0;
            if (nowMs - _lastChangeAt >= 1000 && _index < _levels.Length - 1)
            {
                _index++;
                _lastChangeAt = nowMs;
                encoder.SetBitrate(CurrentBps);
            }
            return;
        }

        if (!healthy)
        {
            _healthySince = 0;
            return;
        }

        if (_healthySince == 0)
        {
            _healthySince = nowMs;
        }
        if (nowMs - _healthySince >= 5000 && nowMs - _lastChangeAt >= 5000 && _index > 0)
        {
            _index--;
            _lastChangeAt = nowMs;
            encoder.SetBitrate(CurrentBps);
        }
    }
}
