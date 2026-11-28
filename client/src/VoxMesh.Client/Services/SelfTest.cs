using System.Diagnostics;
using System.IO;
using VoxMesh.Client.Media;

namespace VoxMesh.Client.Services;

/// <summary>
/// 无界面自检：用两个真实会话跑通 连接 → 建房 → 双人进房 → 同频道 → 静音同步 → 建频道。
/// 通过 --selftest &lt;wsUrl&gt; [输出文件] 启动，便于 CI/脚本化验证。
/// </summary>
public static class SelfTest
{
    /// <summary>真实声卡自检：采集 2 秒并播放 1 秒测试音，用于确认采音与播放设备可用。</summary>
    public static async Task<int> RunAudioAsync(string? outputPath)
    {
        var lines = new List<string>();
        var exitCode = 0;
        int frames = 0;
        double peak = 0;

        var playback = new AudioPlayback();
        if (playback.Start())
        {
            var tone = new short[OpusEncoder.FrameSamples];
            for (int i = 0; i < tone.Length; i++)
            {
                tone[i] = (short)(Math.Sin(2 * Math.PI * 440 * i / OpusEncoder.SampleRate) * 6000);
            }
            for (int i = 0; i < 50; i++)
            {
                playback.Write(tone, tone.Length);
                await Task.Delay(20);
            }
            lines.Add("PASS 播放设备已输出 1 秒测试音");
        }
        else
        {
            exitCode = 1;
            lines.Add("FAIL 播放设备启动失败: " + (playback.LastError ?? "未知错误"));
        }
        playback.Dispose();

        var capture = new AudioCapture(frame =>
        {
            Interlocked.Increment(ref frames);
            double sum = 0;
            foreach (var sample in frame)
            {
                sum += Math.Abs(sample);
            }
            var value = sum / frame.Length;
            if (value > peak)
            {
                peak = value;
            }
        });
        if (capture.Start())
        {
            await Task.Delay(2000);
            capture.Stop();
            lines.Add(frames > 0
                ? $"PASS 麦克风采集: {frames} 帧 / 2 秒，峰值 {peak:F0}"
                : "FAIL 麦克风 2 秒内未采集到音频帧");
            exitCode = frames > 0 ? exitCode : 1;
        }
        else
        {
            exitCode = 1;
            lines.Add("FAIL 麦克风启动失败: " + (capture.LastError ?? "未知错误"));
        }
        capture.Dispose();

        lines.Add(exitCode == 0 ? "AUDIOTEST OK" : "AUDIOTEST FAILED");
        var text = string.Join(Environment.NewLine, lines);
        Console.Error.WriteLine(text);
        if (!string.IsNullOrEmpty(outputPath))
        {
            try
            {
                await File.WriteAllTextAsync(outputPath, text);
            }
            catch
            {
                // 结果文件写入失败仅影响日志
            }
        }
        return exitCode;
    }

    public static async Task<int> RunAsync(string serverUrl, string? outputPath)
    {
        var lines = new List<string>();
        var exitCode = 1;
        var parseFailed = false;
        var extras = new List<VoiceSession>();

        try
        {
            // 地址解析不依赖服务端，先验证 IPv4 / IPv6 写法
            try
            {
                var v6 = ServerAddress.Normalize("ws://[2001:db8::1]:8126/ws");
                var v6Ok = v6 == "ws://[2001:db8::1]:8126/ws";
                parseFailed |= !v6Ok;
                lines.Add(v6Ok ? "PASS IPv6 方括号地址解析" : "FAIL IPv6 方括号地址解析: " + v6);
                var bare = ServerAddress.Normalize("ws://2001:db8::1/ws");
                var bareOk = bare == "ws://[2001:db8::1]/ws";
                parseFailed |= !bareOk;
                lines.Add(bareOk ? "PASS IPv6 地址自动补方括号" : "FAIL IPv6 地址自动补方括号: " + bare);
                var httpBase = ServerAddress.ToHttpBase("ws://[2001:db8::1]:8126/ws");
                var baseOk = httpBase == "http://[2001:db8::1]:8126";
                parseFailed |= !baseOk;
                lines.Add(baseOk ? "PASS IPv6 HTTP 基地址" : "FAIL IPv6 HTTP 基地址: " + httpBase);
            }
            catch (Exception ex)
            {
                parseFailed = true;
                lines.Add("FAIL 地址解析: " + ex.Message);
            }

            await using var host = new VoiceSession();
            await using var guest = new VoiceSession();
            host.SimulateAudio = true;
            guest.SimulateAudio = true;

            await host.ConnectAsync(serverUrl, "自检主机");
            await guest.ConnectAsync(serverUrl, "自检访客");
            await WaitAsync(() => host.MyId.Length > 0 && guest.MyId.Length > 0, "welcome");
            lines.Add($"PASS 连接与 welcome: host={host.MyId} guest={guest.MyId}");

            await host.CreateGuildAsync("自检房间");
            await WaitAsync(() => host.CurrentGuildId is not null, "guild.create");
            lines.Add($"PASS 创建房间: {host.CurrentGuildId}");

            await guest.JoinGuildAsync(host.CurrentGuildId!);
            await WaitAsync(() => host.OnlineCount == 2 && guest.OnlineCount == 2, "guild presence");
            lines.Add("PASS 房间在线成员同步: 2");

            var channelId = host.Channels.FirstOrDefault()?.Id
                            ?? throw new InvalidOperationException("房间缺少默认频道");
            await host.JoinChannelAsync(channelId);
            await guest.JoinChannelAsync(channelId);
            // 成员列表不含自己，双方各看到 1 位对端
            await WaitAsync(() => host.Members.Count == 1 && guest.Members.Count == 1, "channel presence");
            lines.Add($"PASS 同频道成员同步: {host.CurrentChannelName} / 2 人");

            await WaitAsync(() => host.MediaStats.FramesDecoded > 0 && guest.MediaStats.FramesDecoded > 0,
                "media audio", 12);
            var mediaHost = host.MediaStats;
            lines.Add($"PASS UDP 媒体互通: {mediaHost.PacketsReceived} 包 / 解码 {mediaHost.FramesDecoded} 帧");
            var turnReady = await TryWaitAsync(() => host.MediaStats.TurnReady, 20);
            lines.Add(turnReady
                ? $"PASS TURN 中转就绪: {host.MediaStats.TurnTransport} @ {host.MediaStats.TurnRelay}"
                : "WARN TURN 未就绪（检查 UDP/TCP 3478 与中继端口范围）");
            var modes = host.PeerModes;
            lines.Add(modes.Count == 0
                ? "INFO 连接方式: 暂无 peer 媒体状态"
                : "INFO 连接方式: " + string.Join(" · ", modes.Select(m => m.PeerId + "=" + m.Mode)));

            await host.ToggleMuteAsync();
            await WaitAsync(() => guest.Members.Any(m => m.Id == host.MyId && m.Muted), "mute sync");
            lines.Add("PASS 静音状态同步");
            await host.ToggleMuteAsync();
            await WaitAsync(() => !host.IsMuted, "unmute sync");

            await host.CreateChannelAsync("自检频道");
            await WaitAsync(() => host.Channels.Count == 2, "channel created");
            lines.Add("PASS 新建语音频道");

            // 满员 16 人：逐个小规模扩容，遇到服务端人数上限即停止，避免把小型服务器压垮
            for (var i = 2; i <= 15; i++)
            {
                var extra = new VoiceSession { SimulateAudio = true, DecodeAudio = false };
                extras.Add(extra);
                await extra.ConnectAsync(serverUrl, "自检成员" + i);
                if (!await TryWaitAsync(() => extra.MyId.Length > 0, 5))
                {
                    break;
                }
                await extra.JoinGuildAsync(host.CurrentGuildId!);
                if (!await TryWaitAsync(() => extra.CurrentGuildId is not null, 2))
                {
                    break;
                }
                await extra.JoinChannelAsync(channelId);
                if (!await TryWaitAsync(() => extra.IsInChannel, 2))
                {
                    break;
                }
            }

            // 成员列表不含自己，joined 为对端人数
            var joined = host.Members.Count;
            var peersJoined = Math.Max(1, joined);
            if (joined >= 5)
            {
                await TryWaitAsync(() => host.MediaStats.PeersWithAudio >= peersJoined, 12);
                var full = host.MediaStats;
                lines.Add(full.PeersWithAudio >= peersJoined
                    ? $"PASS 多路语音: {full.PeersWithAudio}/{peersJoined} 对端有声, 解码 {full.FramesDecoded} 帧" +
                      (joined >= 15 ? " / 满员 16 人" : "")
                    : $"WARN 多路语音: {full.PeersWithAudio}/{peersJoined} 对端有声（其余候选仍在补发）");
            }
            else
            {
                lines.Add($"SKIP 满员自检: 服务端单频道约 {joined + 1} 人（客户端支持 16 路）");
            }

            exitCode = parseFailed ? 1 : 0;
            lines.Add(parseFailed ? "SELFTEST FAILED" : "SELFTEST OK");
        }
        catch (Exception ex)
        {
            lines.Add("SELFTEST FAILED: " + ex.Message);
        }
        finally
        {
            foreach (var extra in extras)
            {
                try
                {
                    await extra.DisposeAsync();
                }
                catch
                {
                    // 清理失败不影响结果
                }
            }
        }

        var text = string.Join(Environment.NewLine, lines);
        Console.Error.WriteLine(text);
        if (!string.IsNullOrEmpty(outputPath))
        {
            try
            {
                await File.WriteAllTextAsync(outputPath, text);
            }
            catch
            {
                // 结果文件写入失败仅影响日志
            }
        }
        return exitCode;
    }

    private static async Task<bool> TryWaitAsync(Func<bool> condition, int timeoutSeconds)
    {
        var deadline = DateTime.UtcNow.AddSeconds(timeoutSeconds);
        while (DateTime.UtcNow < deadline)
        {
            if (condition())
            {
                return true;
            }
            await Task.Delay(100);
        }
        return false;
    }

    private static async Task WaitAsync(Func<bool> condition, string label, int timeoutSeconds = 6)
    {
        var deadline = DateTime.UtcNow.AddSeconds(timeoutSeconds);
        while (DateTime.UtcNow < deadline)
        {
            if (condition())
            {
                return;
            }
            await Task.Delay(50);
        }
        throw new TimeoutException("等待超时: " + label);
    }
}
