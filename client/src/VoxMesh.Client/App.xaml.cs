using System.Windows;
using VoxMesh.Client.Services;
using Application = System.Windows.Application;

namespace VoxMesh.Client;

public partial class App : Application
{
    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);

        // 无界面 WASAPI 回环验证：Ovo.Client.exe --loopback [结果文件]
        if (e.Args.Length >= 1 && e.Args[0] == "--loopback")
        {
            var outputPath = e.Args.Length >= 2 ? e.Args[1] : null;
            var exitCode = Task.Run(() => AudioVerify.RunLoopbackAsync(outputPath)).GetAwaiter().GetResult();
            Shutdown(exitCode);
            return;
        }

        // 无界面实时语音回放验证：Ovo.Client.exe --livevoice [音频文件或目录] [结果文件]
        // 省略音源时默认读取 D:\Documents\录音，目录内多个文件按文件名顺序逐一测试。
        if (e.Args.Length >= 1 && e.Args[0] == "--livevoice")
        {
            var sourcePath = e.Args.Length >= 2 ? e.Args[1] : null;
            var outputPath = e.Args.Length >= 3 ? e.Args[2] : null;
            var exitCode = Task.Run(() => AudioVerify.RunLiveVoiceAsync(sourcePath, outputPath))
                .GetAwaiter().GetResult();
            Shutdown(exitCode);
            return;
        }

        // 无界面音频自检：Ovo.Client.exe --audiotest [结果文件]
        if (e.Args.Length >= 1 && e.Args[0] == "--audiotest")
        {
            var outputPath = e.Args.Length >= 2 ? e.Args[1] : null;
            var exitCode = Task.Run(() => SelfTest.RunAudioAsync(outputPath)).GetAwaiter().GetResult();
            Shutdown(exitCode);
            return;
        }

        // 无界面自检：Ovo.Client.exe --selftest ws://127.0.0.1:8080/ws [结果文件]
        if (e.Args.Length >= 2 && e.Args[0] == "--selftest")
        {
            var outputPath = e.Args.Length >= 3 ? e.Args[2] : null;
            var exitCode = Task.Run(() => SelfTest.RunAsync(e.Args[1], outputPath)).GetAwaiter().GetResult();
            Shutdown(exitCode);
            return;
        }

        var window = new Views.MainWindow
        {
            DataContext = new ViewModels.MainViewModel(),
        };
        MainWindow = window;
        window.Show();
    }

}
