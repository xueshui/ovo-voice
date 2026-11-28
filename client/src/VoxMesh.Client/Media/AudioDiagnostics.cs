using System.IO;
using System.Text;

namespace VoxMesh.Client.Media;

/// <summary>诊断日志目录与导出入口。</summary>
public static class AudioDiagnostics
{
    public static string LogDirectory => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "OVO", "logs");

    /// <summary>把全部诊断日志合并导出到指定文件，返回写入总行数。</summary>
    public static int ExportTo(string targetPath)
    {
        Directory.CreateDirectory(LogDirectory);
        var builder = new StringBuilder();
        builder.AppendLine($"OVO 音频诊断日志导出 {DateTime.Now:yyyy-MM-dd HH:mm:ss}");
        foreach (var file in Directory.EnumerateFiles(LogDirectory, "audio-*.log")
                     .OrderBy(f => f, StringComparer.OrdinalIgnoreCase))
        {
            builder.AppendLine();
            builder.AppendLine($"########## {Path.GetFileName(file)} ##########");
            builder.Append(File.ReadAllText(file, Encoding.UTF8));
        }
        File.WriteAllText(targetPath, builder.ToString(), Encoding.UTF8);
        return builder.ToString().Split('\n').Length;
    }
}

/// <summary>
/// 单次媒体会话的现场诊断日志：每 5 秒追加一行到 %APPDATA%\OVO\logs\audio-yyyyMMdd-标签.log，
/// 记录丢包、PLC、欠载、缓冲深度、码率、节拍抖动、GC 暂停与播放缓冲见底次数。
/// 每个客户端进程只有一个会话；测试同进程多会话时按标签分文件。
/// </summary>
public sealed class AudioDiagnosticsWriter : IDisposable
{
    private readonly object _gate = new();
    private readonly Func<MediaStats> _stats;
    private readonly string _file;
    private System.Threading.Timer? _timer;
    private long _lastPauseMs;
    private int _lastG0;
    private int _lastG1;
    private int _lastG2;

    public AudioDiagnosticsWriter(string tag, Func<MediaStats> stats, params string[] context)
    {
        _stats = stats;
        string safeTag = string.Join("_", (tag ?? "").Split(Path.GetInvalidFileNameChars(),
            StringSplitOptions.RemoveEmptyEntries));
        if (safeTag.Length == 0)
        {
            safeTag = "session";
        }
        try
        {
            Directory.CreateDirectory(AudioDiagnostics.LogDirectory);
            _file = Path.Combine(AudioDiagnostics.LogDirectory,
                $"audio-{DateTime.Now:yyyyMMdd}-{safeTag}.log");
            var header = new StringBuilder();
            header.AppendLine();
            header.AppendLine($"=== OVO 音频诊断 {DateTime.Now:yyyy-MM-dd HH:mm:ss} · {safeTag} ===");
            header.AppendLine($"进程 PID {Environment.ProcessId} · 64 位 {(Environment.Is64BitProcess ? "是" : "否")} · " +
                              $"处理器 {Environment.ProcessorCount} 核 · OS {Environment.OSVersion.Version}");
            foreach (var line in context)
            {
                header.AppendLine(line);
            }
            header.AppendLine("时间 | 丢包 | PLC(缺包/欠载) | 抖动缓冲/目标 | 播放缓冲/见底次数 | 码率(目标/实测) | " +
                              "节拍抖动 | GC暂停/次数 | 接收/发送包 | 队列 | NACK命中");
            File.AppendAllText(_file, header.ToString(), Encoding.UTF8);
        }
        catch
        {
            _file = "";
        }
        _lastPauseMs = (long)GC.GetTotalPauseDuration().TotalMilliseconds;
        _lastG0 = GC.CollectionCount(0);
        _lastG1 = GC.CollectionCount(1);
        _lastG2 = GC.CollectionCount(2);
        _timer = new System.Threading.Timer(_ => Tick(), null, 5000, 5000);
    }

    public string FilePath
    {
        get
        {
            lock (_gate)
            {
                return _file;
            }
        }
    }

    public void Dispose()
    {
        var timer = Interlocked.Exchange(ref _timer, null);
        timer?.Dispose();
    }

    private void Tick()
    {
        string file;
        lock (_gate)
        {
            file = _file;
        }
        if (file.Length == 0)
        {
            return;
        }
        MediaStats s;
        try
        {
            s = _stats();
        }
        catch
        {
            return;
        }

        long pauseMs = (long)GC.GetTotalPauseDuration().TotalMilliseconds;
        int g0 = GC.CollectionCount(0);
        int g1 = GC.CollectionCount(1);
        int g2 = GC.CollectionCount(2);
        long pauseDelta = Math.Max(0, pauseMs - _lastPauseMs);
        int gcDelta = Math.Max(0, g0 - _lastG0);
        int gc1 = Math.Max(0, g1 - _lastG1);
        int gc2 = Math.Max(0, g2 - _lastG2);
        _lastPauseMs = pauseMs;
        _lastG0 = g0;
        _lastG1 = g1;
        _lastG2 = g2;

        var line = $"{DateTime.Now:HH:mm:ss} | 丢包 {s.LossPercent:F1}% | PLC {s.PlcGap}/{s.PlcUnderrun} | " +
                   $"缓冲 {s.JitterDepthMs:F0}ms/目标 {s.JitterTargetMs:F0}ms | 播放 {s.PlaybackBufferMs:F0}ms/" +
                   $"见底 {s.PlaybackStarved} | 码率 {s.BitrateKbps}/{s.ActualKbps:F0}kbps | 节拍 {s.PacingJitterMs:F1}/{s.PlaybackPacingJitterMs:F1}ms | " +
                   $"GC {pauseDelta}ms/{gcDelta}(g1 {gc1}, g2 {gc2}) | 收 {s.PacketsReceived}/发 {s.PacketsSent} | " +
                   $"队列 {s.QueueDepth} | NACK {s.NackHitRate:F0}%";
        try
        {
            File.AppendAllText(file, line + Environment.NewLine, Encoding.UTF8);
        }
        catch
        {
            // 日志写入失败不影响媒体
        }
    }
}
