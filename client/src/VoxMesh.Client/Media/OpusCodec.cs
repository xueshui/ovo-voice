using Concentus;
using Concentus.Enums;

namespace VoxMesh.Client.Media;

/// <summary>Opus 48kHz 单声道 20ms 编码器；全局仅一个，编码结果多路分发。</summary>
public sealed class OpusEncoder : IDisposable
{
    public const int SampleRate = 48000;
    public const int FrameSamples = 960;

    private readonly IOpusEncoder _encoder;
    private readonly byte[] _packet = new byte[1275];

    public OpusEncoder(int bitrate = 32000)
    {
        _encoder = OpusCodecFactory.CreateEncoder(SampleRate, 1, OpusApplication.OPUS_APPLICATION_VOIP);
        _encoder.Bitrate = bitrate;
        _encoder.Complexity = 8;
        _encoder.UseVBR = true;
        // 非约束 VBR 在低码率下留更多比特给语音细节，避免“压缩过度”的金属感
        _encoder.UseConstrainedVBR = false;
        _encoder.UseInbandFEC = true;
        _encoder.MaxBandwidth = OpusBandwidth.OPUS_BANDWIDTH_FULLBAND;
        _encoder.SignalType = OpusSignal.OPUS_SIGNAL_VOICE;
    }

    public int Encode(ReadOnlySpan<short> pcm) =>
        _encoder.Encode(pcm, FrameSamples, _packet, _packet.Length);

    public ReadOnlySpan<byte> Packet => _packet;

    /// <summary>从 Opus TOC 解析实际编码带宽与模式，用于界面展示与排查窄带问题。</summary>
    public static string DescribePacket(ReadOnlySpan<byte> packet)
    {
        if (packet.Length == 0)
        {
            return "无数据";
        }
        int config = packet[0] >> 3;
        string mode = config < 12 ? "SILK" : config < 16 ? "Hybrid" : "CELT";
        string band = config switch
        {
            < 4 => "NB 8kHz",
            < 8 => "MB 12kHz",
            < 12 => "WB 16kHz",
            < 14 => "SWB 24kHz",
            < 16 => "FB 48kHz",
            < 20 => "NB 8kHz",
            < 24 => "WB 16kHz",
            < 28 => "SWB 24kHz",
            _ => "FB 48kHz",
        };
        return $"{mode} {band}";
    }

    /// <summary>运行时切换码率（bps）。</summary>
    public void SetBitrate(int bitsPerSecond) => _encoder.Bitrate = bitsPerSecond;

    /// <summary>把实时预估丢包率喂给编码器，启用内联 FEC 抗丢包。</summary>
    public void SetPacketLoss(int percent) => _encoder.PacketLossPercent = Math.Clamp(percent, 0, 40);

    public int Bitrate => _encoder.Bitrate;

    public void Dispose() => (_encoder as IDisposable)?.Dispose();
}

/// <summary>每个 peer 独立一个解码器，互不共享状态，避免并发解码串音。</summary>
public sealed class OpusDecoder : IDisposable
{
    private readonly IOpusDecoder _decoder;

    public OpusDecoder()
    {
        _decoder = OpusCodecFactory.CreateDecoder(OpusEncoder.SampleRate, 1);
    }

    public int Decode(ReadOnlySpan<byte> packet, Span<short> pcm) =>
        _decoder.Decode(packet, pcm, OpusEncoder.FrameSamples, false);

    public void Dispose() => (_decoder as IDisposable)?.Dispose();
}
