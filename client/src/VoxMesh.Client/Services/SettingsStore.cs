using System.IO;
using System.Text.Json;

namespace VoxMesh.Client.Services;

public sealed class AppSettings
{
    /// <summary>内置服务器地址，用户不可修改；界面不展示。</summary>
    public const string FixedServerUrl = "ws://[2409:8c85:1:53a6:96b6:2122:2935:45d6]:81/ws";

    public string ServerUrl { get; set; } = FixedServerUrl;
    public string Nickname { get; set; } = "";
    public string BackgroundKey { get; set; } = "deep";
    public string? BackgroundImagePath { get; set; }
    public bool OverlayEnabled { get; set; }
    /// <summary>点击关闭按钮时最小化到托盘（默认）；关闭后可在托盘菜单真正退出。</summary>
    public bool CloseToTray { get; set; } = true;
    /// <summary>弱网增强开关（DRED 近似：FEC + 冗余包），默认关闭。</summary>
    public bool DredEnabled { get; set; }
    public string AvatarKey { get; set; } = "";

    /// <summary>采集侧降噪开关，默认开启。</summary>
    public bool NoiseSuppressionEnabled { get; set; } = true;
    /// <summary>降噪强度：1 轻度（默认，避免削人声）/ 2 标准 / 3 强力。</summary>
    public int NoiseSuppressionLevel { get; set; } = 1;
    /// <summary>高保真语音（默认开启）：同时编码 96kbps 高保真与 32kbps 标准，按每个接收端网络独立选择。</summary>
    public bool HighFidelityEnabled { get; set; } = true;

    /// <summary>上次登录的账号，用于回填登录框。</summary>
    public string AccountUsername { get; set; } = "";
    /// <summary>长期会话令牌，重新打开客户端后自动登录。</summary>
    public string AccountToken { get; set; } = "";
    public string AccountName { get; set; } = "";
    /// <summary>启动时用本地令牌自动登录；关闭后每次手动输入账号密码。</summary>
    public bool AutoLoginEnabled { get; set; } = true;
    /// <summary>开机自动启动（写入当前用户 Run 项）。</summary>
    public bool AutoStart { get; set; }
    /// <summary>屏幕覆盖仅显示正在说话的成员。</summary>
    public bool OverlaySpeakingOnly { get; set; }

    /// <summary>麦克风设备 ID（MME 设备序号，空表示跟随系统默认）。</summary>
    public string MicDeviceId { get; set; } = "";
    /// <summary>扬声器设备 ID（WASAPI endpoint ID，空表示跟随系统默认）。</summary>
    public string SpeakerDeviceId { get; set; } = "";

    /// <summary>客户端记住的最后进入房间 ID（服务端旧版本未下发时用于自动进入）。</summary>
    public string LastGuildId { get; set; } = "";

    /// <summary>房间列表本地排序（房间 ID 顺序）。</summary>
    public List<string> GuildOrder { get; set; } = new();

    // 提示音开关（默认全部开启）
    public bool SoundMicMute { get; set; } = true;
    public bool SoundMicUnmute { get; set; } = true;
    public bool SoundHeadsetMute { get; set; } = true;
    public bool SoundHeadsetUnmute { get; set; } = true;
    public bool SoundJoinChannel { get; set; } = true;
    public bool SoundLeaveChannel { get; set; } = true;
    public bool SoundUserJoin { get; set; } = true;
    public bool SoundUserLeave { get; set; } = true;
}

public static class SettingsStore
{
    private static readonly JsonSerializerOptions Options = new() { WriteIndented = true };

    private static string FilePath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "OVO", "settings.json");

    public static AppSettings Load()
    {
        try
        {
            if (File.Exists(FilePath))
            {
                var settings = JsonSerializer.Deserialize<AppSettings>(File.ReadAllText(FilePath));
                if (settings is not null)
                {
                    // 服务器地址固定内置，忽略旧配置中的自定义地址
                    settings.ServerUrl = AppSettings.FixedServerUrl;
                    return settings;
                }
            }
        }
        catch
        {
            // 配置损坏时回退默认值，不影响启动
        }
        return new AppSettings();
    }

    public static void Save(AppSettings settings)
    {
        try
        {
            var dir = Path.GetDirectoryName(FilePath)!;
            Directory.CreateDirectory(dir);
            File.WriteAllText(FilePath, JsonSerializer.Serialize(settings, Options));
        }
        catch
        {
            // 写入失败不阻断主流程
        }
    }
}
