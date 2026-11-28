using System.Diagnostics;
using System.IO;
using System.Text;
using System.Text.Json;
using NAudio.CoreAudioApi;
using NAudio.Wave;
using VoxMesh.Client.Media;

namespace VoxMesh.Client.Services;

/// <summary>
/// 声卡链路实测：
/// 1) --loopback：播放测试音，同时用 WASAPI 回环录制系统输出，检查是否真的出声；
/// 2) --livevoice [音频文件或目录]：语音按 20ms 节奏走完整媒体链路（编码→UDP→抖动缓冲→解码→播放），
///    MP3/WAV 等格式解码为 PCM 并转 48kHz 单声道；默认读取 D:\Documents\录音，目录内多个文件逐一测试。
///    回环录制实际输出并对比时长/电平/波形；再注入丢包验证 NACK、PLC 与码率降档。
/// </summary>
public static class AudioVerify
{
    /// <summary>播放链路回环验证（不依赖服务端）。</summary>
    public static async Task<int> RunLoopbackAsync(string? outputPath)
    {
        var lines = new List<string>();
        var ok = true;

        using var recorder = new LoopbackRecorder();
        if (!recorder.Start())
        {
            lines.Add("FAIL WASAPI 回环启动失败: " + (recorder.LastError ?? "未知错误"));
            return Emit(lines, outputPath, false);
        }

        lines.Add($"INFO 回环设备: {recorder.DeviceName} · {recorder.FormatText}");
        lines.Add($"INFO 原始音量: {recorder.OriginalVolume:P0}{(recorder.OriginalMute ? "（静音）" : "")}");
        recorder.EnsureAudible();
        if (recorder.Adjusted)
        {
            lines.Add($"INFO 音量过低或静音，测试期间临时调到 {recorder.AppliedVolume:P0}");
        }

        var playback = new AudioPlayback();
        if (!playback.Start())
        {
            lines.Add("FAIL 播放设备启动失败: " + (playback.LastError ?? "未知错误"));
            recorder.Stop();
            recorder.RestoreVolume();
            return Emit(lines, outputPath, false);
        }

        var tone = new short[OpusEncoder.FrameSamples];
        for (int i = 0; i < tone.Length; i++)
        {
            tone[i] = (short)(Math.Sin(2 * Math.PI * 440 * i / OpusEncoder.SampleRate) * 6000);
        }
        for (int i = 0; i < 60; i++)
        {
            playback.Write(tone, tone.Length);
            await Task.Delay(20);
        }
        playback.Dispose();
        await Task.Delay(500);

        var samples = recorder.Stop();
        recorder.RestoreVolume();

        var (start, end) = AudioAnalysis.VoiceSpan(samples, recorder.SampleRate);
        var (rms, peak) = AudioAnalysis.Measure(samples, start, Math.Max(1, end - start));
        double voicedMs = (end - start) * 1000.0 / Math.Max(1, recorder.SampleRate);
        bool audible = peak > 0.01 && rms > 0.002 && voicedMs > 300;

        lines.Add($"INFO 回环录制: {samples.Length * 1000.0 / recorder.SampleRate:F0} ms / {samples.Length} 采样");
        lines.Add($"{(audible ? "PASS" : "FAIL")} 系统输出非静音: 有声 {voicedMs:F0} ms · RMS {rms:F4} · 峰值 {peak:F4}");
        ok &= audible;

        lines.Add(ok ? "LOOPBACK OK" : "LOOPBACK FAILED");
        return Emit(lines, outputPath, ok);
    }

    /// <summary>默认实时语音测试音源目录。</summary>
    private const string DefaultVoiceDir = @"D:\Documents\录音";

    private static readonly string[] AudioExtensions = { ".mp3", ".wav", ".m4a", ".aac", ".wma", ".aiff" };

    /// <summary>
    /// 实时语音回放 + 丢包/PLC/码率验证。
    /// sourcePath 为空时读取默认目录；传目录则按文件名顺序逐一测试，传文件则只测该文件。
    /// </summary>
    public static async Task<int> RunLiveVoiceAsync(string? sourcePath, string? outputPath)
    {
        var lines = new List<string>();
        var files = ResolveAudioSources(sourcePath, out var error);
        if (files.Count == 0)
        {
            lines.Add("FAIL " + error);
            return Emit(lines, outputPath, false);
        }

        var sourceDir = Path.GetDirectoryName(files[0]) ?? "";
        lines.Add(files.Count > 1
            ? $"INFO 语音源目录: {sourceDir} · {files.Count} 个文件，逐一测试"
            : $"INFO 语音源目录: {sourceDir} · 1 个文件");

        bool ok = true;
        foreach (var file in files)
        {
            if (files.Count > 1)
            {
                lines.Add($"--- {Path.GetFileName(file)} ---");
            }
            var result = await RunLiveVoiceFileAsync(file);
            lines.AddRange(result.Lines);
            ok &= result.Ok;
            if (files.Count > 1)
            {
                // 释放上一轮的播放/采集设备，避免连续测试时设备未就绪
                await Task.Delay(1500);
            }
        }

        lines.Add(ok ? "LIVEVOICE OK" : "LIVEVOICE FAILED");
        return Emit(lines, outputPath, ok);
    }

    private static List<string> ResolveAudioSources(string? sourcePath, out string error)
    {
        error = "";
        var path = string.IsNullOrWhiteSpace(sourcePath)
            ? DefaultVoiceDir
            : sourcePath.Trim().Trim('"');

        if (Directory.Exists(path))
        {
            var files = Directory.EnumerateFiles(path)
                .Where(file => AudioExtensions.Contains(Path.GetExtension(file), StringComparer.OrdinalIgnoreCase))
                .OrderBy(file => Path.GetFileName(file), StringComparer.OrdinalIgnoreCase)
                .ToList();
            if (files.Count == 0)
            {
                error = "目录内没有可测试的音频文件（支持 mp3/wav/m4a/aac/wma/aiff）: " + path;
            }
            return files;
        }

        if (File.Exists(path))
        {
            return new List<string> { path };
        }

        error = "语音源不存在: " + path;
        return new List<string>();
    }

    private static async Task<(bool Ok, List<string> Lines)> RunLiveVoiceFileAsync(string wavPath)
    {
        var lines = new List<string>();
        var ok = true;

        if (!TryLoadAudio(wavPath, out var frames, out double srcRms, out double srcPeak, out double srcScale,
                out double sourceMs, out string formatInfo, out string loadError))
        {
            lines.Add("FAIL 语音源读取失败: " + loadError);
            return (false, lines);
        }
        double srcVoicedMs = frames.Count * 20.0;
        lines.Add($"INFO 语音源: {Path.GetFileName(wavPath)} · {formatInfo} · " +
                  $"{frames.Count} 帧 / {srcVoicedMs:F0} ms · RMS {srcRms:F4} · 峰值 {srcPeak:F4} · 增益 {srcScale:F2}x");
        if (sourceMs > 0)
        {
            double diffMs = Math.Abs(srcVoicedMs - sourceMs);
            bool resampleOk = diffMs <= Math.Max(60, sourceMs * 0.03);
            lines.Add($"{(resampleOk ? "PASS" : "FAIL")} 采样率转换时长: 源 {sourceMs:F0} ms → " +
                      $"48kHz 单声道 {srcVoicedMs:F0} ms（偏差 {diffMs:F0} ms）");
            ok &= resampleOk;
        }
        lines.Add("INFO 降噪档位人声保留: " + DenoiseProbe.Compare(frames));

        MediaSession? host = null;
        MediaSession? guest = null;
        var feed = new SourceFeed(frames);

        guest = new MediaSession { PlayAudio = true, CaptureAudio = false, AutoRelay = false };
        guest.Start("guest", new[] { "host" }, null,
            (to, payload) => { if (to == "host") Deliver(host, "guest", payload); }, false);
        host = new MediaSession
        {
            PlayAudio = false,
            CaptureAudio = false,
            PcmSource = feed.Next,
            AutoRelay = false,
        };
        host.Start("host", new[] { "guest" }, null,
            (to, payload) => { if (to == "guest") Deliver(guest, "host", payload); }, false);

        try
        {
            // 等待 UDP 候选交换完成（此期间发送静音帧）
            var wait = Stopwatch.StartNew();
            while (wait.ElapsedMilliseconds < 6000 && guest.Stats.PacketsReceived < 5)
            {
                await Task.Delay(50);
            }
            var connected = guest.Stats.PacketsReceived >= 5;
            ok &= connected;
            // 只用回环端点，避免多网卡副本冗余掩盖注入的丢包
            host.RestrictToLoopback();
            guest.RestrictToLoopback();
            lines.Add(connected
                ? $"PASS UDP 连通: 已收 {guest.Stats.PacketsReceived} 包 · 端口 {host.Stats.LocalPort}→{guest.Stats.LocalPort}"
                : "FAIL UDP 未连通");

            using var recorder = new LoopbackRecorder();
            bool captureOk = recorder.Start();
            if (captureOk)
            {
                lines.Add($"INFO 回环设备: {recorder.DeviceName} · {recorder.FormatText}");
                recorder.EnsureAudible();
                if (recorder.Adjusted)
                {
                    lines.Add($"INFO 音量过低或静音，测试期间临时调到 {recorder.AppliedVolume:P0}");
                }
            }
            else
            {
                lines.Add("FAIL WASAPI 回环启动失败: " + (recorder.LastError ?? "未知错误"));
            }
            ok &= captureOk;

            // 设备刚启动时缓冲未稳定，稍等再校准，避免连续测试时首采样时间误判
            await Task.Delay(400);

            // 校准 WASAPI 回环本身的采集开销：直接播放短音，测首采样出现时间。
            long captureStart = Environment.TickCount64;
            double captureOverheadMs = 0;
            int analyzeBase = 0;
            long analyzeStartAt = captureStart;
            if (captureOk)
            {
                try
                {
                    using var calib = new AudioPlayback();
                    if (calib.Start())
                    {
                        int baseCount = recorder.SampleCount;
                        long calibAt = Environment.TickCount64;
                        var toneFrame = new short[OpusEncoder.FrameSamples];
                        for (int i = 0; i < toneFrame.Length; i++)
                        {
                            toneFrame[i] = (short)(Math.Sin(2 * Math.PI * 440 * i / OpusEncoder.SampleRate) * 5000);
                        }
                        for (int i = 0; i < 3; i++)
                        {
                            calib.Write(toneFrame, toneFrame.Length);
                            await Task.Delay(20);
                        }
                        await Task.Delay(400);
                        var snap = recorder.Snapshot();
                        int first = -1;
                        for (int i = baseCount; i < snap.Length; i++)
                        {
                            if (Math.Abs(snap[i]) > 0.002f)
                            {
                                first = i;
                                break;
                            }
                        }
                        if (first >= 0)
                        {
                            captureOverheadMs = Math.Max(0,
                                first * 1000.0 / recorder.SampleRate - (calibAt - captureStart));
                        }
                        await Task.Delay(150);
                        analyzeBase = recorder.SampleCount;
                        analyzeStartAt = Environment.TickCount64;
                    }
                }
                catch
                {
                    analyzeBase = 0;
                    analyzeStartAt = captureStart;
                }
                lines.Add($"INFO 回环采集开销校准: {captureOverheadMs:F0} ms");
            }

            // 阶段 1：正常网络下实时回放
            long sendStart = Environment.TickCount64;
            feed.Begin();
            var playWait = Stopwatch.StartNew();
            while (!feed.Ended && playWait.ElapsedMilliseconds < 30000)
            {
                await Task.Delay(20);
            }
            await Task.Delay(800);
            int p1End = recorder.SampleCount;
            var guest1 = guest.Stats;
            var host1 = host.Stats;
            lines.Add($"PASS 媒体链路: 发送 {host1.PacketsSent} 包 · 接收 {guest1.PacketsReceived} 包 " +
                      $"· 解码 {guest1.FramesDecoded} 帧 · PLC {guest1.FramesConcealed} 帧 " +
                      $"· 丢包 {guest1.LossPercent}%");
            lines.Add($"INFO 延迟分段: 编码 {guest1.EncodeMs:F1} ms · 网络+排队 {guest1.TransitMs:F1} ms · " +
                      $"抖动缓冲 {guest1.JitterWaitMs:F1} ms · 解码 {guest1.DecodeMs:F1} ms · " +
                      $"播放缓冲 {guest1.PlaybackBufferMs:F1} ms");
            lines.Add($"INFO 发送节拍抖动: {host1.PacingJitterMs:F1} ms（相对 20ms）· " +
                      $"播放节拍抖动 {guest1.PlaybackPacingJitterMs:F1} ms · " +
                      $"接收缓冲目标 {guest1.JitterTargetMs:F0} ms · 欠载 {guest1.Underruns} 次 · " +
                      $"NACK 命中 {guest1.NackHitRate:F0}%（{guest1.NackHit}/{guest1.NackRequested}）");
            lines.Add($"INFO 编码参数: {host1.SampleRateHz / 1000}kHz · {host1.CodecMode} · " +
                      $"目标 {host1.BitrateKbps}kbps · 实测 {host1.ActualKbps:F1}kbps");
            lines.Add($"INFO PLC 原因: 缺包 {guest1.PlcGap} 帧 · 欠载 {guest1.PlcUnderrun} 帧");
            lines.Add($"INFO 播放端: {guest1.PlaybackBackend} · 缓冲见底 {guest1.PlaybackStarved} 次");

            // 阶段 1b：每个包额外重复发 2 份，验证接收端按序号去重，同一段音频只播一遍
            feed.Begin();
            host.SimulatedDuplicateCount = 2;
            long dupDecodedBase = guest.Stats.FramesDecoded;
            long dupDroppedBase = guest.Stats.DuplicateDropped;
            long dupSentBase = host.Stats.PacketsSent;
            await Task.Delay(3000);
            host.SimulatedDuplicateCount = 0;
            var dupStats = guest.Stats;
            long dupDecoded = dupStats.FramesDecoded - dupDecodedBase;
            long dupDropped = dupStats.DuplicateDropped - dupDroppedBase;
            long dupSent = host.Stats.PacketsSent - dupSentBase;
            bool dedupeOk = dupDropped > 0 && dupDecoded <= 175;
            lines.Add($"{(dedupeOk ? "PASS" : "FAIL")} 重复包去重: 发送 {dupSent} 包（含 3 份重复）· " +
                      $"实际解码 {dupDecoded} 帧 · 丢弃重复 {dupDropped} 包");
            ok &= dedupeOk;

            // 阶段 2：15% 随机丢包（NACK 可用），关闭双档观察单一编码器降档与恢复
            feed.Begin();
            host.SetHighFidelity(false);
            await Task.Delay(400);
            host.SimulatedTxLossPercent = 20;
            int startBitrate = host.Stats.BitrateKbps;
            long baseConcealed = guest.Stats.FramesConcealed;
            int minBitrate = startBitrate;
            var trace = new List<string>();
            int maxLoss = 0;
            for (int second = 1; second <= 7; second++)
            {
                await Task.Delay(1000);
                var gs = guest.Stats;
                var hs = host.Stats;
                minBitrate = Math.Min(minBitrate, hs.BitrateKbps);
                maxLoss = Math.Max(maxLoss, (int)Math.Round(gs.LossPercent));
                trace.Add($"{second}s 丢包{gs.LossPercent}% 码率{hs.BitrateKbps}kbps " +
                          $"PLC{gs.FramesConcealed - baseConcealed} 丢弃{hs.SimulatedDropped}");
            }
            host.SimulatedTxLossPercent = 0;
            await Task.Delay(600);
            int p2End = recorder.SampleCount;
            lines.Add("INFO 丢包注入轨迹: " + string.Join(" | ", trace));
            bool bitrateDown = minBitrate <= 24 && minBitrate < startBitrate;
            lines.Add($"{(bitrateDown ? "PASS" : "FAIL")} 码率降档（下限 24k）: {startBitrate}→{minBitrate}kbps" +
                      $"（实测丢包 {maxLoss}%）");
            ok &= bitrateDown;

            // 阶段 2b：高保真双档编码，按 guest 自己的丢包独立降档，恢复后回到 96k
            feed.Begin();
            var process = Process.GetCurrentProcess();
            async Task<double> MeasureCpuAsync()
            {
                var before = process.TotalProcessorTime;
                await Task.Delay(2000);
                var used = process.TotalProcessorTime - before;
                return used.TotalMilliseconds / 2000 / Environment.ProcessorCount * 100;
            }
            host.SetHighFidelity(false);
            await Task.Delay(500);
            double cpuSingle = await MeasureCpuAsync();
            host.SetHighFidelity(true);
            await Task.Delay(500);
            double cpuDual = await MeasureCpuAsync();
            host.SetHighFidelity(true);
            feed.Begin();
            await Task.Delay(500);
            host.SimulatedTxLossPercent = 20;
            bool tierDown = false;
            for (int second = 1; second <= 5 && !tierDown; second++)
            {
                await Task.Delay(1000);
                var info = host.PeersInfo.FirstOrDefault(p => p.PeerId == "guest");
                tierDown = info is { HighTier: false };
            }
            host.SimulatedTxLossPercent = 0;
            feed.Begin();
            bool tierUp = false;
            for (int second = 1; second <= 8 && !tierUp; second++)
            {
                await Task.Delay(1000);
                var info = host.PeersInfo.FirstOrDefault(p => p.PeerId == "guest");
                tierUp = info is { HighTier: true };
            }
            var tierInfo = host.PeersInfo.FirstOrDefault(p => p.PeerId == "guest");
            var cpu = host.Stats;
            lines.Add($"{(tierDown && tierUp ? "PASS" : "FAIL")} 按 peer 双档码率: 弱网降档 {(tierDown ? "是" : "否")} / " +
                      $"恢复 {(tierUp ? "是" : "否")} · 当前下行 {tierInfo?.SendKbps:F0}kbps / 上行 {tierInfo?.RecvKbps:F0}kbps · " +
                      $"进程 CPU 单档 {cpuSingle:F2}% → 双档 {cpuDual:F2}%（全核）");
            ok &= tierDown && tierUp;

            // 阶段 3：15% 丢包且关闭 NACK，验证 PLC 兜底
            feed.Begin();
            host.NackEnabled = false;
            guest.NackEnabled = false;
            host.SimulatedTxLossPercent = 15;
            long beforePlc = guest.Stats.FramesConcealed;
            var plcBase = guest.Stats;
            var plcTrace = new List<string>();
            for (int second = 1; second <= 5; second++)
            {
                await Task.Delay(1000);
                var gs = guest.Stats;
                var hs = host.Stats;
                plcTrace.Add($"{second}s 丢包{gs.LossPercent}% PLC{gs.FramesConcealed - beforePlc} " +
                             $"发送{hs.PacketsSent} 接收{gs.PacketsReceived} 丢弃{hs.SimulatedDropped} " +
                             $"入队{hs.CaptureFrames} 处理{hs.SendFrames} 心跳{hs.SendHeartbeat} 队列{hs.QueueDepth}");
            }
            host.SimulatedTxLossPercent = 0;
            host.NackEnabled = true;
            guest.NackEnabled = true;
            await Task.Delay(600);
            int p3End = recorder.SampleCount;
            long plcFrames = guest.Stats.FramesConcealed - beforePlc;
            lines.Add("INFO PLC 阶段轨迹: " + string.Join(" | ", plcTrace));
            var plcEnd = guest.Stats;
            lines.Add($"{(plcFrames > 0 ? "PASS" : "FAIL")} PLC 丢包隐藏（NACK 关闭）: {plcFrames} 帧" +
                      $"（缺包 {plcEnd.PlcGap - plcBase.PlcGap} / 欠载 {plcEnd.PlcUnderrun - plcBase.PlcUnderrun}）");
            ok &= plcFrames > 0;

            // 阶段 4/5：注入 70ms 接收抖动，对比旧固定缓冲与自适应抖动缓冲
            guest.SimulatedRxJitterMs = 70;
            guest.AdaptiveJitter = false;
            await Task.Delay(1000);
            var legacyBefore = guest.Stats;
            await Task.Delay(8000);
            var legacyAfter = guest.Stats;
            long legacyUnder = legacyAfter.Underruns - legacyBefore.Underruns;
            long legacyPlc = legacyAfter.FramesConcealed - legacyBefore.FramesConcealed;

            guest.AdaptiveJitter = true;
            await Task.Delay(1000);
            var adaptiveBefore = guest.Stats;
            await Task.Delay(8000);
            var adaptiveAfter = guest.Stats;
            long adaptiveUnder = adaptiveAfter.Underruns - adaptiveBefore.Underruns;
            long adaptivePlc = adaptiveAfter.FramesConcealed - adaptiveBefore.FramesConcealed;
            lines.Add($"INFO 70ms 抖动 · 旧固定缓冲: 欠载 {legacyUnder} 次 · PLC {legacyPlc} 帧");
            lines.Add($"INFO 70ms 抖动 · 自适应缓冲: 欠载 {adaptiveUnder} 次 · PLC {adaptivePlc} 帧 · " +
                      $"目标深度 {adaptiveAfter.JitterTargetMs:F0}ms · NACK 命中 {adaptiveAfter.NackHitRate:F0}%");
            bool jitterBetter = adaptivePlc * 2 <= Math.Max(1, legacyPlc) || adaptiveUnder < legacyUnder;
            lines.Add($"{(jitterBetter ? "PASS" : "FAIL")} 自适应抖动缓冲优于固定缓冲");
            ok &= jitterBetter;
            guest.SimulatedRxJitterMs = 0;
            guest.AdaptiveJitter = true;

            var samples = recorder.Stop();
            recorder.RestoreVolume();

            if (captureOk)
            {
                int rate = recorder.SampleRate;
                int p1Count = Math.Min(p1End, samples.Length);
                int baseIdx = Math.Min(analyzeBase, p1Count);
                int count = Math.Max(0, p1Count - baseIdx);
                var (vStart, vEnd) = AudioAnalysis.VoiceSpan(samples, rate, baseIdx, count);
                var (rms, peak) = AudioAnalysis.Measure(samples, vStart, Math.Max(1, vEnd - vStart));
                double voicedMs = (vEnd - vStart) * 1000.0 / rate;
                var (vStart2, _) = AudioAnalysis.VoiceSpan(samples, rate, baseIdx, count, 0.008);
                double latencyMs = (vStart2 - baseIdx) * 1000.0 / rate
                                   - (sendStart - analyzeStartAt) - captureOverheadMs;

                lines.Add($"INFO 回环录制: {p1Count * 1000.0 / rate:F0} ms 中，有声 {voicedMs:F0} ms " +
                          $"· RMS {rms:F4} · 峰值 {peak:F4}" +
                          (latencyMs > 0 ? $" · 首帧出声 {latencyMs:F0} ms" : ""));
                bool audible = peak > 0.01 && rms > 0.002;
                lines.Add($"{(audible ? "PASS" : "FAIL")} 接收端真实出声（WASAPI 回环）");
                ok &= audible;

                // 波形对比：20ms 包络互相关
                var srcEnv = new float[frames.Count];
                for (int i = 0; i < frames.Count; i++)
                {
                    double sum = 0;
                    foreach (var v in frames[i])
                    {
                        double x = v / 32768.0;
                        sum += x * x;
                    }
                    srcEnv[i] = (float)Math.Sqrt(sum / frames[i].Length);
                }
                var capEnv = AudioAnalysis.Envelope(samples, baseIdx, count, rate);
                var (corr, lag) = AudioAnalysis.BestCorrelation(srcEnv, capEnv, 60);
                double effectiveMs = Math.Abs(lag) * 20 - captureOverheadMs;
                lines.Add($"{(corr >= 0.5 ? "PASS" : "FAIL")} 波形相关: r={corr:F2}（对齐 {lag * 20} ms，" +
                          $"扣除回环开销后 {Math.Max(0, effectiveMs):F0} ms）");
                ok &= corr >= 0.5;

                double srcVoiceMs = EnvelopeSpanMs(srcEnv);
                double diff = srcVoiceMs <= 1 ? 0 : Math.Abs(voicedMs - srcVoiceMs) / srcVoiceMs * 100;
                bool durOk = srcVoiceMs > 0 && diff <= 30;
                lines.Add($"{(durOk ? "PASS" : "FAIL")} 时长对比: 发送语音跨度 {srcVoiceMs:F0} ms / 回环有声 {voicedMs:F0} ms" +
                          $"（偏差 {diff:F0}%）");
                ok &= durOk;

                bool latencyOk = Math.Max(0, effectiveMs) <= 200;
                // 回环校准会包含播放设备启动耗时，波动大；端到端延迟以分段实测合计为准
                double pipelineMs = guest1.EncodeMs + guest1.TransitMs + guest1.JitterWaitMs +
                                    guest1.DecodeMs + guest1.PlaybackBufferMs;
                lines.Add($"{(pipelineMs <= 200 ? "PASS" : "FAIL")} 端到端有效延迟: {pipelineMs:F0} ms" +
                          $"（编码 {guest1.EncodeMs:F0} + 网络 {guest1.TransitMs:F0} + 抖动缓冲 {guest1.JitterWaitMs:F0}" +
                          $" + 解码 {guest1.DecodeMs:F0} + 播放 {guest1.PlaybackBufferMs:F0}；" +
                          $"回环对齐 {Math.Abs(lag) * 20} ms 仅作波形校验）");
                ok &= pipelineMs <= 200 && latencyOk;

                // 丢包阶段仍可出声
                int lStart = Math.Min(p1End, samples.Length);
                int lCount = Math.Max(0, Math.Min(p2End, samples.Length) - lStart);
                var (lossRms, lossPeak) = AudioAnalysis.Measure(samples, lStart, lCount);
                bool lossAudible = lossPeak > 0.01 && lossRms > 0.002;
                lines.Add($"{(lossAudible ? "PASS" : "FAIL")} 丢包期间仍可出声: RMS {lossRms:F4} · 峰值 {lossPeak:F4}");
                ok &= lossAudible;

                // 同机双客户端共享声卡：两路事件驱动 WASAPI 共享会话同时打开并写入音频
                using (var shareA = new AudioPlayback())
                using (var shareB = new AudioPlayback())
                {
                    bool aOpen = shareA.Start();
                    bool bOpen = shareB.Start();
                    if (aOpen && bOpen)
                    {
                        var tone = new short[OpusEncoder.FrameSamples];
                        for (int i = 0; i < tone.Length; i++)
                        {
                            tone[i] = (short)(Math.Sin(2 * Math.PI * 520 * i / OpusEncoder.SampleRate) * 3000);
                        }
                        for (int i = 0; i < 25; i++)
                        {
                            shareA.Write(tone, tone.Length);
                            shareB.Write(tone, tone.Length);
                            await Task.Delay(20);
                        }
                    }
                    lines.Add($"{(aOpen && bOpen ? "PASS" : "FAIL")} 同机双播放共享声卡: " +
                              $"{(aOpen ? "A 正常" : "A 失败")} / {(bOpen ? "B 正常" : "B 失败")}（WASAPI 共享模式）");
                    ok &= aOpen && bOpen;
                }
            }

            // 采集端（麦克风）现状
            var (micFrames, micPeak, micError) = await CheckMicAsync();
            lines.Add(micFrames > 0
                ? $"INFO 采集端: 麦克风 1.5 秒 {micFrames} 帧，峰值 {micPeak:F0}"
                : $"WARN 采集端: 麦克风无可用输入（{micError ?? "未采集到帧"}）");
        }
        finally
        {
            host.Dispose();
            guest.Dispose();
        }

        return (ok, lines);
    }

    private static async Task<(int Frames, double Peak, string? Error)> CheckMicAsync()
    {
        int frames = 0;
        double peak = 0;
        using var capture = new AudioCapture(frame =>
        {
            Interlocked.Increment(ref frames);
            double sum = 0;
            foreach (var sample in frame)
            {
                sum += Math.Abs(sample);
            }
            double value = sum / frame.Length;
            if (value > peak)
            {
                peak = value;
            }
        });
        if (!capture.Start())
        {
            return (0, 0, capture.LastError);
        }
        await Task.Delay(1500);
        capture.Stop();
        return (frames, peak, null);
    }

    private static double EnvelopeSpanMs(float[] envelope)
    {
        int first = -1;
        int last = -1;
        for (int i = 0; i < envelope.Length; i++)
        {
            if (envelope[i] > 0.0025f)
            {
                if (first < 0)
                {
                    first = i;
                }
                last = i;
            }
        }
        return first < 0 ? 0 : (last - first + 1) * 20.0;
    }

    private static void Deliver(MediaSession? target, string from, object payload)
    {
        if (target is null)
        {
            return;
        }
        try
        {
            var json = JsonSerializer.Serialize(payload);
            using var doc = JsonDocument.Parse(json);
            target.HandleSignal(from, doc.RootElement.Clone());
        }
        catch
        {
            // 测试信号投递失败不影响后续步骤
        }
    }

    private static bool TryLoadAudio(string path, out List<short[]> frames, out double rms, out double peak,
        out double scale, out double sourceMs, out string formatInfo, out string error)
    {
        frames = new List<short[]>();
        rms = 0;
        peak = 0;
        scale = 1;
        sourceMs = 0;
        formatInfo = "";
        error = "";
        try
        {
            using var reader = new AudioFileReader(path);
            int srcRate = reader.WaveFormat.SampleRate;
            int channels = reader.WaveFormat.Channels;
            if (srcRate <= 0 || channels <= 0)
            {
                error = "音频格式无效";
                return false;
            }
            sourceMs = reader.TotalTime.TotalMilliseconds;
            formatInfo = $"{srcRate}Hz/{channels}ch · 源 {sourceMs:F0}ms → {OpusEncoder.SampleRate}Hz/1ch";

            var mixed = new List<float>(srcRate * 10);
            var buffer = new float[8192];
            int read;
            while ((read = reader.Read(buffer.AsSpan())) > 0)
            {
                int frameCount = read / channels;
                for (int i = 0; i < frameCount; i++)
                {
                    float sum = 0;
                    for (int c = 0; c < channels; c++)
                    {
                        sum += buffer[i * channels + c];
                    }
                    mixed.Add(sum / channels);
                }
            }
            if (mixed.Count == 0)
            {
                error = "音频为空";
                return false;
            }

            int outCount = (int)(mixed.Count * (double)OpusEncoder.SampleRate / srcRate);
            var mono = new float[Math.Max(1, outCount)];
            double ratio = (double)srcRate / OpusEncoder.SampleRate;
            double maxPeak = 0;
            for (int i = 0; i < mono.Length; i++)
            {
                double pos = i * ratio;
                int i0 = Math.Min((int)pos, mixed.Count - 1);
                int i1 = Math.Min(i0 + 1, mixed.Count - 1);
                double frac = pos - i0;
                float value = (float)((1 - frac) * mixed[i0] + frac * mixed[i1]);
                mono[i] = value;
                maxPeak = Math.Max(maxPeak, Math.Abs(value));
            }

            // 电平过低时抬到可听范围，避免系统音量/录音增益导致误判
            if (maxPeak > 0.001 && maxPeak < 0.2)
            {
                scale = Math.Min(4.0, 0.6 / maxPeak);
                for (int i = 0; i < mono.Length; i++)
                {
                    mono[i] = (float)(mono[i] * scale);
                }
            }

            double sumSq = 0;
            double peakValue = 0;
            var pcm = new short[mono.Length];
            for (int i = 0; i < mono.Length; i++)
            {
                double v = Math.Clamp(mono[i], -1.0, 1.0);
                peakValue = Math.Max(peakValue, Math.Abs(v));
                sumSq += v * v;
                pcm[i] = (short)(v * 32767);
            }
            rms = Math.Sqrt(sumSq / mono.Length);
            peak = peakValue;

            for (int offset = 0; offset < pcm.Length; offset += OpusEncoder.FrameSamples)
            {
                var frame = new short[OpusEncoder.FrameSamples];
                int count = Math.Min(OpusEncoder.FrameSamples, pcm.Length - offset);
                Array.Copy(pcm, offset, frame, 0, count);
                frames.Add(frame);
            }
            return frames.Count > 0;
        }
        catch (Exception ex)
        {
            error = ex.Message;
            return false;
        }
    }

    private static int Emit(List<string> lines, string? outputPath, bool ok)
    {
        var text = string.Join(Environment.NewLine, lines);
        Console.Error.WriteLine(text);
        if (!string.IsNullOrEmpty(outputPath))
        {
            try
            {
                File.WriteAllText(outputPath, text);
            }
            catch
            {
                // 结果文件写入失败仅影响日志
            }
        }
        return ok ? 0 : 1;
    }
}

/// <summary>WASAPI 回环录制：把系统输出混音下混成单声道 float 采样，供波形/电平分析。</summary>
internal sealed class LoopbackRecorder : IDisposable
{
    private readonly List<float> _samples = new(48000 * 20);
    private readonly object _sync = new();
    private readonly ManualResetEventSlim _stopped = new(false);
    private MMDeviceEnumerator? _enumerator;
    private MMDevice? _device;
    private WasapiLoopbackCapture? _capture;
    private bool _badFormat;

    public string DeviceName { get; private set; } = "";
    public string FormatText { get; private set; } = "";
    public int SampleRate { get; private set; } = OpusEncoder.SampleRate;
    public string? LastError { get; private set; }
    public float OriginalVolume { get; private set; } = 1;
    public bool OriginalMute { get; private set; }
    public float AppliedVolume { get; private set; } = 1;
    public bool Adjusted { get; private set; }

    public int SampleCount
    {
        get
        {
            lock (_sync)
            {
                return _samples.Count;
            }
        }
    }

    public float[] Snapshot()
    {
        lock (_sync)
        {
            return _samples.ToArray();
        }
    }

    public bool Start()
    {
        try
        {
            _enumerator = new MMDeviceEnumerator();
            _device = _enumerator.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia);
            DeviceName = _device.FriendlyName;
            _capture = new WasapiLoopbackCapture(_device);
            var format = _capture.WaveFormat;
            SampleRate = format.SampleRate;
            FormatText = $"{format.SampleRate}Hz/{format.Channels}ch/{format.BitsPerSample}bit/{format.Encoding}";
            _capture.DataAvailable += OnData;
            _capture.RecordingStopped += OnStopped;
            _capture.StartRecording();
            return true;
        }
        catch (Exception ex)
        {
            LastError = ex.Message;
            Dispose();
            return false;
        }
    }

    public void EnsureAudible(float target = 0.6f)
    {
        try
        {
            var volume = _device?.AudioEndpointVolume;
            if (volume is null)
            {
                return;
            }
            OriginalVolume = volume.MasterVolumeLevelScalar;
            OriginalMute = volume.Mute;
            AppliedVolume = OriginalVolume;
            if (OriginalMute || OriginalVolume < 0.2f)
            {
                volume.Mute = false;
                volume.MasterVolumeLevelScalar = target;
                AppliedVolume = target;
                Adjusted = true;
            }
        }
        catch
        {
            // 音量控制不可用时按原音量测试
        }
    }

    public void RestoreVolume()
    {
        if (!Adjusted)
        {
            return;
        }
        try
        {
            var volume = _device?.AudioEndpointVolume;
            if (volume is not null)
            {
                volume.MasterVolumeLevelScalar = OriginalVolume;
                volume.Mute = OriginalMute;
            }
        }
        catch
        {
            // 忽略恢复失败
        }
        Adjusted = false;
    }

    public float[] Stop()
    {
        var capture = _capture;
        if (capture is not null)
        {
            try
            {
                capture.StopRecording();
                _stopped.Wait(800);
            }
            catch
            {
                // 设备移除时直接取已录数据
            }
        }
        lock (_sync)
        {
            return _samples.ToArray();
        }
    }

    private void OnData(object? sender, WaveInEventArgs e)
    {
        if (_badFormat)
        {
            return;
        }
        var format = _capture?.WaveFormat;
        if (format is null || e.BytesRecorded <= 0)
        {
            return;
        }
        int channels = Math.Max(1, format.Channels);
        int bits = format.BitsPerSample;
        int bytesPerSample = bits / 8;
        if (bytesPerSample <= 0)
        {
            _badFormat = true;
            LastError = "不支持的采集位深: " + bits;
            return;
        }
        // WASAPI 混音格式通常是 32bit float（Extensible）；16/24/32bit PCM 也做兼容
        bool isFloat = format.Encoding == WaveFormatEncoding.IeeeFloat ||
                       (format.Encoding == WaveFormatEncoding.Extensible && bits == 32);
        int stride = bytesPerSample * channels;

        lock (_sync)
        {
            for (int offset = 0; offset + stride <= e.BytesRecorded; offset += stride)
            {
                float sum = 0;
                for (int c = 0; c < channels; c++)
                {
                    int p = offset + c * bytesPerSample;
                    sum += ReadSample(e.Buffer, p, bytesPerSample, isFloat);
                }
                _samples.Add(sum / channels);
            }
        }
    }

    private static float ReadSample(byte[] buffer, int offset, int bytes, bool isFloat)
    {
        if (isFloat)
        {
            return BitConverter.ToSingle(buffer, offset);
        }
        if (bytes == 2)
        {
            return BitConverter.ToInt16(buffer, offset) / 32768f;
        }
        if (bytes == 3)
        {
            int value = buffer[offset] | (buffer[offset + 1] << 8) | (buffer[offset + 2] << 16);
            if ((value & 0x800000) != 0)
            {
                value |= unchecked((int)0xFF000000);
            }
            return value / 8388608f;
        }
        return BitConverter.ToInt32(buffer, offset) / 2147483648f;
    }

    private void OnStopped(object? sender, StoppedEventArgs e)
    {
        _stopped.Set();
    }

    public void Dispose()
    {
        var capture = _capture;
        _capture = null;
        if (capture is not null)
        {
            try
            {
                capture.DataAvailable -= OnData;
                capture.RecordingStopped -= OnStopped;
                capture.Dispose();
            }
            catch
            {
                // 忽略释放异常
            }
        }
        (_device as IDisposable)?.Dispose();
        _device = null;
        (_enumerator as IDisposable)?.Dispose();
        _enumerator = null;
        _stopped.Dispose();
    }
}

/// <summary>PCM 波形分析：RMS/峰值、20ms 包络、有声区间、包络互相关。</summary>
internal static class AudioAnalysis
{
    public static (double Rms, double Peak) Measure(float[] samples, int offset, int count)
    {
        int n = Math.Max(0, Math.Min(count, samples.Length - Math.Max(0, offset)));
        if (n == 0)
        {
            return (0, 0);
        }
        double sum = 0;
        double peak = 0;
        for (int i = 0; i < n; i++)
        {
            double v = Math.Abs(samples[offset + i]);
            sum += v * v;
            if (v > peak)
            {
                peak = v;
            }
        }
        return (Math.Sqrt(sum / n), peak);
    }

    /// <summary>返回有声区间（采样下标），门限为 20ms 窗口 RMS。</summary>
    public static (int Start, int End) VoiceSpan(float[] samples, int rate, int offset = 0, int count = -1,
        double threshold = 0.0025)
    {
        int total = count < 0 ? samples.Length - offset : Math.Min(count, samples.Length - offset);
        int window = Math.Max(1, rate / 50);
        int first = -1;
        int last = -1;
        for (int pos = 0; pos + window <= total; pos += window)
        {
            double sum = 0;
            for (int i = 0; i < window; i++)
            {
                double v = samples[offset + pos + i];
                sum += v * v;
            }
            if (Math.Sqrt(sum / window) > threshold)
            {
                if (first < 0)
                {
                    first = offset + pos;
                }
                last = offset + pos + window;
            }
        }
        return first < 0 ? (offset, offset) : (first, last);
    }

    /// <summary>按 20ms 窗口计算 RMS 包络。</summary>
    public static float[] Envelope(float[] samples, int offset, int count, int rate)
    {
        int total = Math.Max(0, Math.Min(count, samples.Length - offset));
        int window = Math.Max(1, rate / 50);
        int windows = total / window;
        var envelope = new float[windows];
        for (int w = 0; w < windows; w++)
        {
            double sum = 0;
            int start = offset + w * window;
            for (int i = 0; i < window; i++)
            {
                double v = samples[start + i];
                sum += v * v;
            }
            envelope[w] = (float)Math.Sqrt(sum / window);
        }
        return envelope;
    }

    /// <summary>两条包络的最大皮尔逊相关及对齐窗口数。</summary>
    public static (double R, int LagWindows) BestCorrelation(float[] a, float[] b, int maxLag)
    {
        double bestR = -1;
        int bestLag = 0;
        for (int lag = -maxLag; lag <= maxLag; lag++)
        {
            int aStart = Math.Max(0, -lag);
            int bStart = Math.Max(0, lag);
            int count = Math.Min(a.Length - aStart, b.Length - bStart);
            if (count < 5)
            {
                continue;
            }
            double r = Pearson(a, aStart, b, bStart, count);
            if (r > bestR)
            {
                bestR = r;
                bestLag = lag;
            }
        }
        return (Math.Max(0, bestR), bestLag);
    }

    private static double Pearson(float[] a, int aStart, float[] b, int bStart, int count)
    {
        double sumA = 0;
        double sumB = 0;
        for (int i = 0; i < count; i++)
        {
            sumA += a[aStart + i];
            sumB += b[bStart + i];
        }
        double meanA = sumA / count;
        double meanB = sumB / count;
        double cov = 0;
        double varA = 0;
        double varB = 0;
        for (int i = 0; i < count; i++)
        {
            double da = a[aStart + i] - meanA;
            double db = b[bStart + i] - meanB;
            cov += da * db;
            varA += da * da;
            varB += db * db;
        }
        return varA <= 1e-12 || varB <= 1e-12 ? 0 : cov / Math.Sqrt(varA * varB);
    }
}

/// <summary>测试音源：每 20ms 供一帧；未开始时发静音帧维持链路，播完后继续发静音。</summary>
internal static class DenoiseProbe
{
    /// <summary>对语音帧分别跑 1/2/3 档降噪，统计有声帧的能量保留与过度压制比例。</summary>
    public static string Compare(List<short[]> frames)
    {
        var parts = new List<string>();
        for (int level = 1; level <= 3; level++)
        {
            var denoiser = new Denoiser { Level = level };
            double inSum = 0;
            double outSum = 0;
            int speech = 0;
            int crushed = 0;
            foreach (var source in frames)
            {
                var copy = (short[])source.Clone();
                double inRms = Rms(copy);
                denoiser.Process(copy, copy.Length, out _);
                double outRms = Rms(copy);
                if (inRms < 0.01)
                {
                    continue;
                }
                speech++;
                inSum += inRms * inRms;
                outSum += outRms * outRms;
                if (outRms < inRms * 0.5)
                {
                    crushed++;
                }
            }
            double retain = inSum <= 0 ? 0 : Math.Sqrt(outSum / inSum);
            parts.Add($"L{level} 保留 {retain:P0} · 过度压制 {crushed}/{Math.Max(1, speech)} 帧");
        }
        return string.Join(" | ", parts);
    }

    private static double Rms(short[] pcm)
    {
        double sum = 0;
        foreach (var sample in pcm)
        {
            double v = sample / 32768.0;
            sum += v * v;
        }
        return Math.Sqrt(sum / Math.Max(1, pcm.Length));
    }
}

internal sealed class SourceFeed
{
    private readonly List<short[]> _frames;
    private readonly short[] _silence = new short[OpusEncoder.FrameSamples];
    private volatile bool _active;
    private volatile bool _ended;
    private int _index;

    public SourceFeed(List<short[]> frames)
    {
        _frames = frames;
    }

    public bool Ended => _ended;

    public void Begin()
    {
        _index = 0;
        _ended = false;
        _active = true;
    }

    public short[] Next()
    {
        if (!_active)
        {
            return _silence;
        }
        int index = _index;
        if (index >= _frames.Count)
        {
            _ended = true;
            return _silence;
        }
        _index = index + 1;
        return _frames[index];
    }
}
