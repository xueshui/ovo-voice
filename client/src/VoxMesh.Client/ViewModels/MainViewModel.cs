using System.Collections.ObjectModel;
using System.IO;
using System.Windows.Media;
using Brush = System.Windows.Media.Brush;
using Color = System.Windows.Media.Color;
using ColorConverter = System.Windows.Media.ColorConverter;
using OpenFileDialog = Microsoft.Win32.OpenFileDialog;
using System.Windows.Media.Imaging;
using Microsoft.Win32;
using VoxMesh.Client.Common;
using VoxMesh.Client.Media;
using VoxMesh.Client.Models;
using VoxMesh.Client.Services;

namespace VoxMesh.Client.ViewModels;

public sealed class BackgroundOption
{
    public BackgroundOption(string key, string name, Brush brush)
    {
        Key = key;
        Name = name;
        Brush = brush;
    }

    public string Key { get; }
    public string Name { get; }
    public Brush Brush { get; }
}

public sealed class HeaderOption : ObservableObject
{
    private bool _isSelected;
    private string _url;

    public HeaderOption(string key, string name, string url)
    {
        Key = key;
        Name = name;
        _url = url;
    }

    public string Key { get; }
    public string Name { get; }

    public string Url
    {
        get => _url;
        set => SetProperty(ref _url, value);
    }

    public bool IsSelected
    {
        get => _isSelected;
        set => SetProperty(ref _isSelected, value);
    }
}

public sealed class AvatarOption : ObservableObject
{
    private bool _isSelected;
    private string _url;

    public AvatarOption(string key, string url)
    {
        Key = key;
        _url = url;
    }

    public string Key { get; }

    public string Url
    {
        get => _url;
        set => SetProperty(ref _url, value);
    }

    public bool IsSelected
    {
        get => _isSelected;
        set => SetProperty(ref _isSelected, value);
    }
}

public sealed class MainViewModel : ObservableObject
{
    private static readonly string[] HeaderKeys = { "aurora", "dusk", "ember", "ocean", "forest", "mono" };
    private static readonly string[] HeaderNames = { "极光", "暮光", "余烬", "海洋", "森林", "石墨" };
    private static readonly string[] AvatarKeys = { "o1", "o2", "o3", "o4", "o5", "o6" };

    private readonly AppSettings _settings;
    private string _nickname;
    private string _newGuildName = "";
    private string _newChannelName = "";
    private string _searchCode = "";
    private string _pendingJoinCode = "";
    private string _joinPassword = "";
    private string _newPassword = "";
    private string _selectedHeader = "aurora";
    /// <summary>创建房间时选择的本地自定义头图路径。</summary>
    private string _customHeaderPath = "";
    private bool _showCreateGuild;
    private bool _isSettingsOpen;
    private bool _isJoinPasswordOpen;
    private bool _isPasswordPanelOpen;
    private bool _isOverlayEnabled;
    private bool _closeToTray = true;
    private bool _dredEnabled;
    private Brush _backgroundBrush;
    private string _username = "";
    private string _password = "";
    private bool _isRegisterMode;
    private bool _isBusy;
    private bool _noiseSuppressionEnabled = true;
    private int _noiseSuppressionLevel = 1;
    private bool _highFidelityEnabled;
    private bool _autoLoginEnabled = true;
    private string _settingsTab = "account";
    private bool _isCreateChannelOpen;
    private bool _autoStart;
    private bool _overlaySpeakingOnly;
    private bool _soundMicMute = true;
    private bool _soundMicUnmute = true;
    private bool _soundHeadsetMute = true;
    private bool _soundHeadsetUnmute = true;
    private bool _soundJoinChannel = true;
    private bool _soundLeaveChannel = true;
    private bool _soundUserJoin = true;
    private bool _soundUserLeave = true;
    private string _selectedMicId = "";
    private string _selectedSpeakerId = "";

    private static readonly AudioDeviceOption FollowSystem = new("", "与系统一致");
    private readonly System.Windows.Threading.DispatcherTimer _deviceTimer;

    public MainViewModel()
    {
        _settings = SettingsStore.Load();
        _nickname = string.IsNullOrWhiteSpace(_settings.AccountName) ? Environment.UserName : _settings.AccountName;
        _username = _settings.AccountUsername;
        _isOverlayEnabled = _settings.OverlayEnabled;
        _closeToTray = _settings.CloseToTray;
        _dredEnabled = _settings.DredEnabled;
        _autoLoginEnabled = _settings.AutoLoginEnabled;
        _autoStart = _settings.AutoStart;
        _overlaySpeakingOnly = _settings.OverlaySpeakingOnly;
        _soundMicMute = _settings.SoundMicMute;
        _soundMicUnmute = _settings.SoundMicUnmute;
        _soundHeadsetMute = _settings.SoundHeadsetMute;
        _soundHeadsetUnmute = _settings.SoundHeadsetUnmute;
        _soundJoinChannel = _settings.SoundJoinChannel;
        _soundLeaveChannel = _settings.SoundLeaveChannel;
        _soundUserJoin = _settings.SoundUserJoin;
        _soundUserLeave = _settings.SoundUserLeave;
        Session.DredEnabled = _dredEnabled;
        _noiseSuppressionEnabled = _settings.NoiseSuppressionEnabled;
        _noiseSuppressionLevel = Math.Clamp(_settings.NoiseSuppressionLevel, 1, 3);
        _highFidelityEnabled = _settings.HighFidelityEnabled;
        Session.NoiseSuppressionEnabled = _noiseSuppressionEnabled;
        Session.NoiseSuppressionLevel = _noiseSuppressionLevel;
        Session.HighFidelityEnabled = _highFidelityEnabled;
        Session.RememberedGuildId = _settings.LastGuildId;
        Session.GuildOrder = _settings.GuildOrder;

        // 音频设备：读取上次选择，周期性刷新以跟随设备插拔
        _selectedMicId = _settings.MicDeviceId;
        _selectedSpeakerId = _settings.SpeakerDeviceId;
        MicrophoneDevices = new ObservableCollection<AudioDeviceOption>();
        SpeakerDevices = new ObservableCollection<AudioDeviceOption>();
        RefreshAudioDevices();
        Session.SetCaptureDevice(_selectedMicId);
        Session.SetPlaybackDevice(_selectedSpeakerId);
        _deviceTimer = new System.Windows.Threading.DispatcherTimer
        {
            Interval = TimeSpan.FromSeconds(3),
        };
        // 空闲（未进频道）时不轮询设备，打开语音设置页或进频道后再刷新
        _deviceTimer.Tick += (_, _) =>
        {
            if (Session.IsInChannel)
            {
                RefreshAudioDevices();
            }
        };
        _deviceTimer.Start();

        Session.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(VoiceSession.IsInChannel))
            {
                OnPropertyChanged(nameof(IsOverlayVisible));
                if (Session.IsInChannel)
                {
                    // 进频道即开始通话，立即枚举一次设备，随后由定时器兜底
                    RefreshAudioDevices();
                }
            }
            else if (e.PropertyName == nameof(VoiceSession.CurrentGuildId) &&
                     Session.CurrentGuildId is { Length: > 0 } guildId &&
                     _settings.LastGuildId != guildId)
            {
                // 本地记住最后进入的房间，服务端旧版本未下发时仍能自动回到该房间
                _settings.LastGuildId = guildId;
                Session.RememberedGuildId = guildId;
                SettingsStore.Save(_settings);
            }
        };

        Session.Guilds.CollectionChanged += (_, _) => UpdateSearchResults();
        Session.Kicked += () =>
        {
            // 被踢出后清除本地“上次房间”，避免下次启动自动尝试回到该房间
            _settings.LastGuildId = "";
            SettingsStore.Save(_settings);
        };

        Backgrounds = new ObservableCollection<BackgroundOption>(CreatePresets());
        _backgroundBrush = ResolveBackground(_settings, Backgrounds);

        HeaderOptions = new ObservableCollection<HeaderOption>(
            HeaderKeys.Select((key, i) => new HeaderOption(key, HeaderNames[i], "")));
        // 预设头图末尾追加「自定义头图」，选择本地图片后按既有规则压缩上传
        HeaderOptions.Add(new HeaderOption("custom", "自定义", ""));
        AvatarOptions = new ObservableCollection<AvatarOption>(AvatarKeys.Select(key => new AvatarOption(key, "")));
        RefreshMediaOptions();

        Session.PasswordRequired += code =>
        {
            PendingJoinCode = code;
            JoinPassword = "";
            IsJoinPasswordOpen = true;
        };

        LoginCommand = new AsyncRelayCommand(_ => SignInAsync(false), _ => !IsBusy);
        RegisterCommand = new AsyncRelayCommand(_ => SignInAsync(true), _ => !IsBusy);
        AutoLoginCommand = new AsyncRelayCommand(_ => AutoLoginAsync(), _ => !IsBusy);
        ToggleAuthModeCommand = new RelayCommand(_ =>
        {
            IsRegisterMode = !IsRegisterMode;
            OnPropertyChanged(nameof(AuthTitle));
            OnPropertyChanged(nameof(AuthSubtitle));
            OnPropertyChanged(nameof(AuthPrimaryText));
            OnPropertyChanged(nameof(AuthSwitchText));
        }, _ => !Session.IsConnected);
        LogoutCommand = new AsyncRelayCommand(_ => LogoutAsync(), _ => Session.IsConnected);

        DisconnectCommand = new AsyncRelayCommand(_ => Session.DisconnectAsync(), _ => Session.IsConnected);

        CreateGuildCommand = new AsyncRelayCommand(async _ =>
        {
            var name = string.IsNullOrWhiteSpace(NewGuildName) ? "我的语音房" : NewGuildName.Trim();
            var customPath = SelectedHeader == "custom" ? _customHeaderPath : "";
            await Session.CreateGuildAsync(name, customPath.Length > 0 ? "aurora" : SelectedHeader);
            if (customPath.Length > 0)
            {
                // 等 guild_state 到达拿到房间 ID，再上传自定义头图（服务端压缩为 100×100 JPG）
                for (var i = 0; i < 30 && string.IsNullOrEmpty(Session.CurrentGuildId); i++)
                {
                    await Task.Delay(100);
                }
                await Session.UploadGuildHeaderAsync(customPath);
            }
            NewGuildName = "";
            ShowCreateGuild = false;
            _customHeaderPath = "";
            var customOption = HeaderOptions.FirstOrDefault(o => o.Key == "custom");
            if (customOption is not null)
            {
                customOption.Url = "";
                customOption.IsSelected = false;
            }
            SelectedHeader = "aurora";
        });

        JoinGuildCommand = new AsyncRelayCommand(async parameter =>
        {
            if (parameter is GuildItem guild)
            {
                await Session.JoinGuildAsync(guild.Id);
            }
        });

        JoinByCodeCommand = new AsyncRelayCommand(async _ =>
        {
            var code = SearchCode.Trim();
            if (code.Length < 6)
            {
                return;
            }
            await Session.JoinGuildByCodeAsync(code);
            if (Session.CurrentGuildId is { Length: > 0 })
            {
                SearchCode = "";
                IsSearchOpen = false;
            }
        });

        SubmitJoinPasswordCommand = new AsyncRelayCommand(async _ =>
        {
            IsJoinPasswordOpen = false;
            await Session.JoinGuildByCodeAsync(PendingJoinCode, JoinPassword);
        });

        CancelJoinPasswordCommand = new RelayCommand(_ => IsJoinPasswordOpen = false);

        LeaveGuildCommand = new AsyncRelayCommand(_ => Session.LeaveGuildAsync());

        CreateChannelCommand = new AsyncRelayCommand(async _ =>
        {
            var name = string.IsNullOrWhiteSpace(NewChannelName) ? "语音频道" : NewChannelName.Trim();
            await Session.CreateChannelAsync(name);
            NewChannelName = "";
            IsCreateChannelOpen = false;
        }, _ => Session.CanCreateChannel);

        JoinChannelCommand = new AsyncRelayCommand(async parameter =>
        {
            if (parameter is ChannelItem channel)
            {
                await Session.JoinChannelAsync(channel.Id);
            }
        });

        LeaveChannelCommand = new AsyncRelayCommand(_ => Session.LeaveChannelAsync());
        ToggleMuteCommand = new AsyncRelayCommand(_ => Session.ToggleMuteAsync());
        ToggleReceiveMuteCommand = new RelayCommand(_ => Session.IsReceiveMuted = !Session.IsReceiveMuted);
        ToggleMemberMuteCommand = new RelayCommand(parameter =>
        {
            if (parameter is MemberItem member)
            {
                Session.TogglePeerMute(member);
            }
        });
        KickMemberCommand = new RelayCommand(parameter =>
        {
            if (parameter is MemberItem member && member.CanKick)
            {
                var confirm = System.Windows.MessageBox.Show(
                    $"确定将「{member.Name}」踢出房间？", "踢出成员",
                    System.Windows.MessageBoxButton.YesNo, System.Windows.MessageBoxImage.Question);
                if (confirm == System.Windows.MessageBoxResult.Yes)
                {
                    _ = Session.KickMemberAsync(member.Id);
                }
            }
        });
        RemoveGuildCommand = new AsyncRelayCommand(async parameter =>
        {
            var guildId = parameter as string ?? Session.CurrentGuildId;
            if (string.IsNullOrEmpty(guildId))
            {
                return;
            }
            var confirm = System.Windows.MessageBox.Show(
                "仅从你的房间列表移除，不会解散房间。确定移除？", "移除房间",
                System.Windows.MessageBoxButton.YesNo, System.Windows.MessageBoxImage.Question);
            if (confirm == System.Windows.MessageBoxResult.Yes)
            {
                await Session.RemoveGuildAsync(guildId);
            }
        });
        JoinSearchGuildCommand = new AsyncRelayCommand(async parameter =>
        {
            if (parameter is GuildItem guild)
            {
                await Session.JoinGuildAsync(guild.Id);
                SearchCode = "";
                IsSearchOpen = false;
            }
        });

        ToggleSettingsCommand = new RelayCommand(_ =>
        {
            if (IsSettingsOpen)
            {
                IsSettingsOpen = false;
                return;
            }
            SelectSettingsTab("account");
            IsSettingsOpen = true;
        });
        CloseSettingsCommand = new RelayCommand(_ => IsSettingsOpen = false);
        SelectSettingsTabCommand = new RelayCommand(parameter => SelectSettingsTab(parameter as string ?? "account"));
        OpenCreateChannelCommand = new RelayCommand(_ =>
        {
            // 仅房主可新建频道
            if (Session.CanCreateChannel)
            {
                IsCreateChannelOpen = true;
            }
        });
        CloseCreateChannelCommand = new RelayCommand(_ => IsCreateChannelOpen = false);
        CopyMyIdCommand = new RelayCommand(_ =>
        {
            if (!string.IsNullOrEmpty(Session.MyId))
            {
                System.Windows.Clipboard.SetText(Session.MyId);
            }
        });
        DissolveGuildCommand = new AsyncRelayCommand(async _ =>
        {
            var confirm = System.Windows.MessageBox.Show(
                "解散后房间与频道将被删除，所有成员会退出。确定解散？",
                "解散房间", System.Windows.MessageBoxButton.YesNo, System.Windows.MessageBoxImage.Warning);
            if (confirm == System.Windows.MessageBoxResult.Yes)
            {
                await Session.DissolveGuildAsync();
            }
        });
        ToggleCreateGuildCommand = new RelayCommand(_ => ShowCreateGuild = !ShowCreateGuild);

        ApplyBackgroundCommand = new RelayCommand(parameter =>
        {
            if (parameter is not BackgroundOption option)
            {
                return;
            }
            BackgroundBrush = option.Brush;
            _settings.BackgroundKey = option.Key;
            _settings.BackgroundImagePath = null;
            SettingsStore.Save(_settings);
        });

        PickBackgroundImageCommand = new RelayCommand(_ => PickBackgroundImage());
        ResetBackgroundCommand = new RelayCommand(_ =>
        {
            var preset = Backgrounds[0];
            BackgroundBrush = preset.Brush;
            _settings.BackgroundKey = preset.Key;
            _settings.BackgroundImagePath = null;
            SettingsStore.Save(_settings);
        });

        CopyCodeCommand = new RelayCommand(_ =>
        {
            if (!string.IsNullOrEmpty(Session.CurrentGuildCode))
            {
                System.Windows.Clipboard.SetText(Session.CurrentGuildCode);
            }
        });

        TogglePasswordPanelCommand = new RelayCommand(_ => IsPasswordPanelOpen = !IsPasswordPanelOpen);
        SavePasswordCommand = new AsyncRelayCommand(async _ =>
        {
            await Session.SetPasswordAsync(NewPassword.Trim());
            NewPassword = "";
            IsPasswordPanelOpen = false;
        });

        SelectHeaderCommand = new RelayCommand(parameter =>
        {
            if (parameter is not HeaderOption option)
            {
                return;
            }
            if (option.Key == "custom")
            {
                var dialog = new OpenFileDialog
                {
                    Title = "选择房间头图",
                    Filter = "图片文件|*.png;*.jpg;*.jpeg;*.bmp;*.gif",
                };
                if (dialog.ShowDialog() != true)
                {
                    return;
                }
                option.Url = dialog.FileName;
                _customHeaderPath = dialog.FileName;
            }
            else
            {
                _customHeaderPath = "";
            }
            SelectedHeader = option.Key;
            foreach (var item in HeaderOptions)
            {
                item.IsSelected = item.Key == option.Key;
            }
        });

        SelectAvatarCommand = new AsyncRelayCommand(async parameter =>
        {
            if (parameter is not AvatarOption option)
            {
                return;
            }
            foreach (var item in AvatarOptions)
            {
                item.IsSelected = item.Key == option.Key;
            }
            _settings.AvatarKey = option.Key;
            SettingsStore.Save(_settings);
            if (Session.IsConnected)
            {
                await Session.SetAvatarAsync(option.Key);
            }
        });

        PickHeaderImageCommand = new RelayCommand(_ => PickGuildHeaderImage());
        PickAvatarImageCommand = new RelayCommand(_ => PickAvatarImage());
        ExportDiagnosticsCommand = new RelayCommand(_ => ExportDiagnostics());
    }

    public VoiceSession Session { get; } = new();

    public ObservableCollection<BackgroundOption> Backgrounds { get; }
    public ObservableCollection<HeaderOption> HeaderOptions { get; }
    public ObservableCollection<AvatarOption> AvatarOptions { get; }

    public string SearchCode
    {
        get => _searchCode;
        set
        {
            if (SetProperty(ref _searchCode, value))
            {
                UpdateSearchResults();
            }
        }
    }

    /// <summary>顶栏搜索的就地结果（按房间号或名称匹配）。</summary>
    public ObservableCollection<GuildItem> SearchResults { get; } = new();

    private bool _isSearchOpen;
    public bool IsSearchOpen
    {
        get => _isSearchOpen;
        set => SetProperty(ref _isSearchOpen, value);
    }

    private void UpdateSearchResults()
    {
        var query = SearchCode.Trim();
        SearchResults.Clear();
        if (query.Length > 0)
        {
            foreach (var guild in Session.Guilds)
            {
                if (guild.Code.Contains(query, StringComparison.OrdinalIgnoreCase) ||
                    guild.Name.Contains(query, StringComparison.OrdinalIgnoreCase))
                {
                    SearchResults.Add(guild);
                    if (SearchResults.Count >= 6)
                    {
                        break;
                    }
                }
            }
        }
        IsSearchOpen = SearchResults.Count > 0;
    }

    public string PendingJoinCode
    {
        get => _pendingJoinCode;
        private set => SetProperty(ref _pendingJoinCode, value);
    }

    public string JoinPassword
    {
        get => _joinPassword;
        set => SetProperty(ref _joinPassword, value);
    }

    public bool IsJoinPasswordOpen
    {
        get => _isJoinPasswordOpen;
        private set => SetProperty(ref _isJoinPasswordOpen, value);
    }

    public string NewPassword
    {
        get => _newPassword;
        set => SetProperty(ref _newPassword, value);
    }

    public bool IsPasswordPanelOpen
    {
        get => _isPasswordPanelOpen;
        set => SetProperty(ref _isPasswordPanelOpen, value);
    }

    public string SelectedHeader
    {
        get => _selectedHeader;
        private set => SetProperty(ref _selectedHeader, value);
    }

    public string Nickname
    {
        get => _nickname;
        set => SetProperty(ref _nickname, value);
    }

    public string Username
    {
        get => _username;
        set => SetProperty(ref _username, value);
    }

    public string Password
    {
        get => _password;
        set => SetProperty(ref _password, value);
    }

    public bool IsRegisterMode
    {
        get => _isRegisterMode;
        private set => SetProperty(ref _isRegisterMode, value);
    }

    public bool IsBusy
    {
        get => _isBusy;
        private set
        {
            if (SetProperty(ref _isBusy, value))
            {
                System.Windows.Input.CommandManager.InvalidateRequerySuggested();
            }
        }
    }

    public bool HasSavedSession => _settings.AccountToken.Length > 0;

    public string SavedAccountName =>
        string.IsNullOrWhiteSpace(_settings.AccountName) ? _settings.AccountUsername : _settings.AccountName;

    public string AuthTitle => IsRegisterMode ? "注册 OVO 账号" : "登录 OVO";
    public string AuthSubtitle => IsRegisterMode ? "注册后自动登录，房间会保存在账号里。" : "登录后加入语音房间，房间记录会保留。";
    public string AuthPrimaryText => IsRegisterMode ? "注册并登录" : "登录";
    public string AuthSwitchText => IsRegisterMode ? "已有账号？去登录" : "还没有账号？注册";

    /// <summary>采集侧降噪开关，持久化并即时生效。</summary>
    public bool NoiseSuppressionEnabled
    {
        get => _noiseSuppressionEnabled;
        set
        {
            if (SetProperty(ref _noiseSuppressionEnabled, value))
            {
                _settings.NoiseSuppressionEnabled = value;
                SettingsStore.Save(_settings);
                Session.NoiseSuppressionEnabled = value;
            }
        }
    }

    public int NoiseSuppressionLevel
    {
        get => _noiseSuppressionLevel;
        set
        {
            var level = Math.Clamp(value, 1, 3);
            if (SetProperty(ref _noiseSuppressionLevel, level))
            {
                _settings.NoiseSuppressionLevel = level;
                SettingsStore.Save(_settings);
                Session.NoiseSuppressionLevel = level;
                OnPropertyChanged(nameof(NoiseLevelText));
            }
        }
    }

    public string NoiseLevelText => NoiseSuppressionLevel switch
    {
        1 => "轻度",
        3 => "强力",
        _ => "标准",
    };

    public bool HighFidelityEnabled
    {
        get => _highFidelityEnabled;
        set
        {
            if (SetProperty(ref _highFidelityEnabled, value))
            {
                _settings.HighFidelityEnabled = value;
                SettingsStore.Save(_settings);
                Session.HighFidelityEnabled = value;
            }
        }
    }

    /// <summary>语音设置里的麦克风设备列表（首项为「与系统一致」）。</summary>
    public ObservableCollection<AudioDeviceOption> MicrophoneDevices { get; }

    /// <summary>语音设置里的扬声器设备列表（首项为「与系统一致」）。</summary>
    public ObservableCollection<AudioDeviceOption> SpeakerDevices { get; }

    public string SelectedMicId
    {
        get => _selectedMicId;
        set
        {
            if (!SetProperty(ref _selectedMicId, value ?? ""))
            {
                return;
            }
            _settings.MicDeviceId = _selectedMicId;
            SettingsStore.Save(_settings);
            Session.SetCaptureDevice(_selectedMicId);
        }
    }

    public string SelectedSpeakerId
    {
        get => _selectedSpeakerId;
        set
        {
            if (!SetProperty(ref _selectedSpeakerId, value ?? ""))
            {
                return;
            }
            _settings.SpeakerDeviceId = _selectedSpeakerId;
            SettingsStore.Save(_settings);
            Session.SetPlaybackDevice(_selectedSpeakerId);
        }
    }

    /// <summary>设备插拔后刷新列表；已选设备消失时回退到系统默认。</summary>
    public void RefreshAudioDevices()
    {
        var mics = AudioDeviceCatalog.CaptureDevices();
        if (!SameDevices(MicrophoneDevices, mics))
        {
            MicrophoneDevices.Clear();
            MicrophoneDevices.Add(FollowSystem);
            foreach (var device in mics)
            {
                MicrophoneDevices.Add(device);
            }
        }
        if (!mics.Exists(d => d.Id == _selectedMicId) && _selectedMicId.Length > 0)
        {
            SelectedMicId = "";
        }

        var speakers = AudioDeviceCatalog.RenderDevices();
        if (!SameDevices(SpeakerDevices, speakers))
        {
            SpeakerDevices.Clear();
            SpeakerDevices.Add(FollowSystem);
            foreach (var device in speakers)
            {
                SpeakerDevices.Add(device);
            }
        }
        if (!speakers.Exists(d => d.Id == _selectedSpeakerId) && _selectedSpeakerId.Length > 0)
        {
            SelectedSpeakerId = "";
        }
    }

    private static bool SameDevices(ObservableCollection<AudioDeviceOption> current, List<AudioDeviceOption> found)
    {
        if (current.Count != found.Count + 1)
        {
            return false;
        }
        for (var i = 0; i < found.Count; i++)
        {
            if (current[i + 1].Id != found[i].Id || current[i + 1].Name != found[i].Name)
            {
                return false;
            }
        }
        return true;
    }

    public string NewGuildName
    {
        get => _newGuildName;
        set => SetProperty(ref _newGuildName, value);
    }

    public string NewChannelName
    {
        get => _newChannelName;
        set => SetProperty(ref _newChannelName, value);
    }

    public bool ShowCreateGuild
    {
        get => _showCreateGuild;
        set => SetProperty(ref _showCreateGuild, value);
    }

    public bool IsSettingsOpen
    {
        get => _isSettingsOpen;
        set => SetProperty(ref _isSettingsOpen, value);
    }

    /// <summary>设置页当前分类：account / voice / interface / sound / overlay / system。</summary>
    public string SettingsTab => _settingsTab;
    public bool IsSettingsTabAccount => _settingsTab == "account";
    public bool IsSettingsTabVoice => _settingsTab == "voice";
    public bool IsSettingsTabInterface => _settingsTab == "interface";
    public bool IsSettingsTabSound => _settingsTab == "sound";
    public bool IsSettingsTabOverlay => _settingsTab == "overlay";
    public bool IsSettingsTabSystem => _settingsTab == "system";

    public string SettingsPageTitle => _settingsTab switch
    {
        "voice" => "语音设置",
        "interface" => "界面设置",
        "sound" => "提示音",
        "overlay" => "屏幕覆盖",
        "system" => "系统设置",
        _ => "账号设置",
    };

    private void SelectSettingsTab(string tab)
    {
        _settingsTab = tab;
        if (tab == "voice")
        {
            // 打开语音设置时立即枚举一次，避免等待定时刷新
            RefreshAudioDevices();
        }
        OnPropertyChanged(nameof(SettingsTab));
        OnPropertyChanged(nameof(SettingsPageTitle));
        OnPropertyChanged(nameof(IsSettingsTabAccount));
        OnPropertyChanged(nameof(IsSettingsTabVoice));
        OnPropertyChanged(nameof(IsSettingsTabInterface));
        OnPropertyChanged(nameof(IsSettingsTabSound));
        OnPropertyChanged(nameof(IsSettingsTabOverlay));
        OnPropertyChanged(nameof(IsSettingsTabSystem));
    }

    /// <summary>房间标题旁菜单里的「新建频道」浮层是否展开。</summary>
    public bool IsCreateChannelOpen
    {
        get => _isCreateChannelOpen;
        set => SetProperty(ref _isCreateChannelOpen, value);
    }

    /// <summary>开机自动启动（写入当前用户 Run 项）。</summary>
    public bool AutoStart
    {
        get => _autoStart;
        set
        {
            if (SetProperty(ref _autoStart, value))
            {
                _settings.AutoStart = value;
                SettingsStore.Save(_settings);
                ApplyAutoStart(value);
            }
        }
    }

    /// <summary>屏幕覆盖仅显示正在说话的成员。</summary>
    public bool OverlaySpeakingOnly
    {
        get => _overlaySpeakingOnly;
        set
        {
            if (SetProperty(ref _overlaySpeakingOnly, value))
            {
                _settings.OverlaySpeakingOnly = value;
                SettingsStore.Save(_settings);
            }
        }
    }

    public bool SoundMicMute
    {
        get => _soundMicMute;
        set => SetSound(ref _soundMicMute, value, nameof(SoundMicMute));
    }

    public bool SoundMicUnmute
    {
        get => _soundMicUnmute;
        set => SetSound(ref _soundMicUnmute, value, nameof(SoundMicUnmute));
    }

    public bool SoundHeadsetMute
    {
        get => _soundHeadsetMute;
        set => SetSound(ref _soundHeadsetMute, value, nameof(SoundHeadsetMute));
    }

    public bool SoundHeadsetUnmute
    {
        get => _soundHeadsetUnmute;
        set => SetSound(ref _soundHeadsetUnmute, value, nameof(SoundHeadsetUnmute));
    }

    public bool SoundJoinChannel
    {
        get => _soundJoinChannel;
        set => SetSound(ref _soundJoinChannel, value, nameof(SoundJoinChannel));
    }

    public bool SoundLeaveChannel
    {
        get => _soundLeaveChannel;
        set => SetSound(ref _soundLeaveChannel, value, nameof(SoundLeaveChannel));
    }

    public bool SoundUserJoin
    {
        get => _soundUserJoin;
        set => SetSound(ref _soundUserJoin, value, nameof(SoundUserJoin));
    }

    public bool SoundUserLeave
    {
        get => _soundUserLeave;
        set => SetSound(ref _soundUserLeave, value, nameof(SoundUserLeave));
    }

    private void SetSound(ref bool field, bool value, string propertyName)
    {
        if (!SetProperty(ref field, value, propertyName))
        {
            return;
        }
        _settings.SoundMicMute = _soundMicMute;
        _settings.SoundMicUnmute = _soundMicUnmute;
        _settings.SoundHeadsetMute = _soundHeadsetMute;
        _settings.SoundHeadsetUnmute = _soundHeadsetUnmute;
        _settings.SoundJoinChannel = _soundJoinChannel;
        _settings.SoundLeaveChannel = _soundLeaveChannel;
        _settings.SoundUserJoin = _soundUserJoin;
        _settings.SoundUserLeave = _soundUserLeave;
        SettingsStore.Save(_settings);
    }

    /// <summary>拖动排序结束后保存房间列表顺序。</summary>
    public void SaveGuildOrder()
    {
        _settings.GuildOrder = Session.MyGuilds.Select(g => g.Id).ToList();
        Session.GuildOrder = _settings.GuildOrder;
        SettingsStore.Save(_settings);
    }

    private void ApplyAutoStart(bool enabled)
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(
                @"Software\Microsoft\Windows\CurrentVersion\Run", true);
            if (key is null)
            {
                return;
            }
            if (enabled && !string.IsNullOrEmpty(Environment.ProcessPath))
            {
                key.SetValue("OVO", $"\"{Environment.ProcessPath}\"");
            }
            else
            {
                key.DeleteValue("OVO", false);
            }
        }
        catch
        {
            // 无权限写入注册表时忽略，不影响其它设置
        }
    }

    /// <summary>桌面悬浮窗开关：控制顶栏在频道内时是否出现在屏幕左上角。</summary>
    public bool IsOverlayEnabled
    {
        get => _isOverlayEnabled;
        set
        {
            if (SetProperty(ref _isOverlayEnabled, value))
            {
                _settings.OverlayEnabled = value;
                SettingsStore.Save(_settings);
                OnPropertyChanged(nameof(IsOverlayVisible));
            }
        }
    }

    public bool IsOverlayVisible => IsOverlayEnabled && Session.IsInChannel;

    /// <summary>关闭窗口时最小化到托盘，而不是退出进程。</summary>
    public bool CloseToTray
    {
        get => _closeToTray;
        set
        {
            if (SetProperty(ref _closeToTray, value))
            {
                _settings.CloseToTray = value;
                SettingsStore.Save(_settings);
            }
        }
    }

    /// <summary>启动时自动登录开关（默认开启）；关闭后清除本地令牌，改为每次手动登录。</summary>
    public bool AutoLoginEnabled
    {
        get => _autoLoginEnabled;
        set
        {
            if (!SetProperty(ref _autoLoginEnabled, value))
            {
                return;
            }
            _settings.AutoLoginEnabled = value;
            if (!value)
            {
                _settings.AccountToken = "";
                OnPropertyChanged(nameof(HasSavedSession));
                OnPropertyChanged(nameof(SavedAccountName));
            }
            else if (Session.IsConnected && Session.SessionToken.Length > 0)
            {
                // 已登录状态下重新开启时立即持久化当前令牌，下次启动即可自动登录
                PersistSession();
                return;
            }
            SettingsStore.Save(_settings);
        }
    }

    public bool DredEnabled
    {
        get => _dredEnabled;
        set
        {
            if (SetProperty(ref _dredEnabled, value))
            {
                _settings.DredEnabled = value;
                SettingsStore.Save(_settings);
                Session.DredEnabled = value;
            }
        }
    }

    public Brush BackgroundBrush
    {
        get => _backgroundBrush;
        set => SetProperty(ref _backgroundBrush, value);
    }

    public AsyncRelayCommand LoginCommand { get; }
    public AsyncRelayCommand RegisterCommand { get; }
    public AsyncRelayCommand AutoLoginCommand { get; }
    public AsyncRelayCommand LogoutCommand { get; }
    public RelayCommand ToggleAuthModeCommand { get; }
    public RelayCommand SetNoiseLevelCommand => _setNoiseLevelCommand ??= new RelayCommand(parameter =>
    {
        if (parameter is string text && int.TryParse(text, out var level))
        {
            NoiseSuppressionLevel = level;
        }
    });
    private RelayCommand? _setNoiseLevelCommand;
    public RelayCommand ExportDiagnosticsCommand { get; }
    public AsyncRelayCommand DisconnectCommand { get; }
    public AsyncRelayCommand CreateGuildCommand { get; }
    public AsyncRelayCommand JoinGuildCommand { get; }
    public AsyncRelayCommand LeaveGuildCommand { get; }
    public AsyncRelayCommand JoinByCodeCommand { get; }
    public AsyncRelayCommand SubmitJoinPasswordCommand { get; }
    public RelayCommand CancelJoinPasswordCommand { get; }
    public RelayCommand CopyCodeCommand { get; }
    public RelayCommand TogglePasswordPanelCommand { get; }
    public AsyncRelayCommand SavePasswordCommand { get; }
    public RelayCommand SelectHeaderCommand { get; }
    public AsyncRelayCommand SelectAvatarCommand { get; }
    public RelayCommand PickHeaderImageCommand { get; }
    public RelayCommand PickAvatarImageCommand { get; }
    public AsyncRelayCommand CreateChannelCommand { get; }
    public AsyncRelayCommand JoinChannelCommand { get; }
    public AsyncRelayCommand LeaveChannelCommand { get; }
    public AsyncRelayCommand ToggleMuteCommand { get; }
    public RelayCommand ToggleReceiveMuteCommand { get; }
    public RelayCommand ToggleMemberMuteCommand { get; }
    public AsyncRelayCommand JoinSearchGuildCommand { get; }
    public RelayCommand KickMemberCommand { get; }
    public AsyncRelayCommand RemoveGuildCommand { get; }
    public RelayCommand ToggleSettingsCommand { get; }
    public RelayCommand CloseSettingsCommand { get; }
    public RelayCommand SelectSettingsTabCommand { get; }
    public RelayCommand OpenCreateChannelCommand { get; }
    public RelayCommand CloseCreateChannelCommand { get; }
    public RelayCommand CopyMyIdCommand { get; }
    public AsyncRelayCommand DissolveGuildCommand { get; }
    public RelayCommand ToggleCreateGuildCommand { get; }
    public RelayCommand ApplyBackgroundCommand { get; }
    public RelayCommand PickBackgroundImageCommand { get; }
    public RelayCommand ResetBackgroundCommand { get; }

    private async Task SignInAsync(bool register)
    {
        if (IsBusy)
        {
            return;
        }
        if (string.IsNullOrWhiteSpace(Username) || Password.Length == 0)
        {
            Session.ShowStatus("请输入账号和密码");
            return;
        }
        IsBusy = true;
        try
        {
            var ok = await Session.AuthenticateAsync(
                AppSettings.FixedServerUrl, Username.Trim(), Password, register,
                string.IsNullOrWhiteSpace(Nickname) ? Username.Trim() : Nickname.Trim());
            if (ok)
            {
                PersistSession();
                Password = "";
                RefreshMediaOptions();
                await RestoreAvatarAsync();
            }
        }
        finally
        {
            IsBusy = false;
        }
    }

    private async Task AutoLoginAsync()
    {
        if (IsBusy || !HasSavedSession)
        {
            return;
        }
        IsBusy = true;
        try
        {
            var ok = await Session.AuthenticateWithTokenAsync(AppSettings.FixedServerUrl, _settings.AccountToken);
            if (ok)
            {
                PersistSession();
                Nickname = Session.AccountName;
                RefreshMediaOptions();
                await RestoreAvatarAsync();
            }
            else if (Session.LastAuthError is "auth_failed" or "auth_expired")
            {
                // 令牌失效或被服务端拒绝：清除本地凭证并回到登录页
                _settings.AccountToken = "";
                SettingsStore.Save(_settings);
                OnPropertyChanged(nameof(HasSavedSession));
                OnPropertyChanged(nameof(SavedAccountName));
            }
            // 网络异常导致失败时保留令牌，下次启动继续尝试
        }
        finally
        {
            IsBusy = false;
        }
    }

    private async Task LogoutAsync()
    {
        await Session.LogoutAsync();
        // 退出登录时清除本机凭证，避免下次启动用旧令牌进入
        _settings.AccountToken = "";
        _settings.AccountUsername = "";
        _settings.AccountName = "";
        _settings.Nickname = "";
        _settings.LastGuildId = "";
        SettingsStore.Save(_settings);
        Username = "";
        Nickname = Environment.UserName;
        Password = "";
        Session.RememberedGuildId = "";
        OnPropertyChanged(nameof(HasSavedSession));
        OnPropertyChanged(nameof(SavedAccountName));
    }

    private void PersistSession()
    {
        _settings.AccountUsername = Session.AccountUsername;
        _settings.AccountName = Session.AccountName;
        // 关闭自动登录时不落盘令牌，确保下次必须手动输入
        _settings.AccountToken = AutoLoginEnabled ? Session.SessionToken : "";
        _settings.Nickname = Session.AccountName;
        SettingsStore.Save(_settings);
        OnPropertyChanged(nameof(HasSavedSession));
        OnPropertyChanged(nameof(SavedAccountName));
    }

    /// <summary>主窗口加载后调用：按设置用本地令牌自动登录。</summary>
    public void TryStartAutoLogin()
    {
        if (!_autoLoginEnabled || !HasSavedSession || IsBusy)
        {
            return;
        }
        _ = AutoLoginAsync();
    }

    private async Task RestoreAvatarAsync()
    {
        if (!string.IsNullOrWhiteSpace(_settings.AvatarKey))
        {
            await Session.SetAvatarAsync(_settings.AvatarKey);
        }
    }

    public void Dispose()
    {
        _ = Session.DisposeAsync().AsTask();
    }

    private void PickGuildHeaderImage()
    {
        var dialog = new OpenFileDialog
        {
            Title = "选择房间头图",
            Filter = "图片文件|*.png;*.jpg;*.jpeg",
        };
        if (dialog.ShowDialog() == true)
        {
            _ = Session.UploadGuildHeaderAsync(dialog.FileName);
        }
    }

    private void PickAvatarImage()
    {
        var dialog = new OpenFileDialog
        {
            Title = "选择头像",
            Filter = "图片文件|*.png;*.jpg;*.jpeg",
        };
        if (dialog.ShowDialog() != true)
        {
            return;
        }
        _ = UploadAvatarAsync(dialog.FileName);
    }

    private async Task UploadAvatarAsync(string path)
    {
        if (await Session.UploadAvatarAsync(path))
        {
            _settings.AvatarKey = "";
            SettingsStore.Save(_settings);
            foreach (var item in AvatarOptions)
            {
                item.IsSelected = false;
            }
        }
    }

    /// <summary>连接后刷新默认头图 / 头像地址，供选择面板显示缩略图。</summary>
    private void RefreshMediaOptions()
    {
        var baseUrl = Session.HttpBase;
        if (baseUrl.Length == 0)
        {
            baseUrl = ServerAddress.ToHttpBase(AppSettings.FixedServerUrl);
        }
        foreach (var option in HeaderOptions)
        {
            option.Url = baseUrl.Length == 0 ? "" : baseUrl + "/api/header/" + option.Key + ".jpg";
            option.IsSelected = option.Key == SelectedHeader;
        }
        foreach (var option in AvatarOptions)
        {
            option.Url = baseUrl.Length == 0 ? "" : baseUrl + "/api/avatar/" + option.Key + ".jpg";
            option.IsSelected = option.Key == _settings.AvatarKey;
        }
    }

    /// <summary>把 %APPDATA%\OVO\logs 下的音频诊断日志合并导出，便于用户回传现场数据。</summary>
    private void ExportDiagnostics()
    {
        var dialog = new Microsoft.Win32.SaveFileDialog
        {
            Title = "导出音频诊断日志",
            FileName = $"OVO-audio-diagnostics-{DateTime.Now:yyyyMMdd-HHmmss}.log",
            Filter = "日志文件|*.log|文本文件|*.txt",
        };
        if (dialog.ShowDialog() != true)
        {
            return;
        }
        try
        {
            int lines = AudioDiagnostics.ExportTo(dialog.FileName);
            Session.ShowStatus($"诊断日志已导出（{lines} 行）");
        }
        catch (Exception ex)
        {
            Session.ShowStatus("诊断日志导出失败：" + ex.Message);
        }
    }

    private void PickBackgroundImage()
    {        var dialog = new OpenFileDialog
        {
            Title = "选择背景图片",
            Filter = "图片文件|*.png;*.jpg;*.jpeg;*.bmp;*.webp",
        };
        if (dialog.ShowDialog() != true)
        {
            return;
        }

        try
        {
            var image = new BitmapImage();
            image.BeginInit();
            image.CacheOption = BitmapCacheOption.OnLoad;
            // 限制解码尺寸，避免大图占用过多内存
            image.DecodePixelWidth = 1920;
            image.UriSource = new Uri(dialog.FileName);
            image.EndInit();
            image.Freeze();

            var brush = new ImageBrush(image) { Stretch = Stretch.UniformToFill };
            brush.Freeze();
            BackgroundBrush = brush;

            _settings.BackgroundKey = "custom";
            _settings.BackgroundImagePath = dialog.FileName;
            SettingsStore.Save(_settings);
        }
        catch
        {
            // 图片无效时保持原背景
        }
    }

    private static Brush ResolveBackground(AppSettings settings, IReadOnlyList<BackgroundOption> presets)
    {
        if (settings.BackgroundKey == "custom" &&
            !string.IsNullOrWhiteSpace(settings.BackgroundImagePath) &&
            File.Exists(settings.BackgroundImagePath))
        {
            try
            {
                var image = new BitmapImage();
                image.BeginInit();
                image.CacheOption = BitmapCacheOption.OnLoad;
                image.DecodePixelWidth = 1920;
                image.UriSource = new Uri(settings.BackgroundImagePath);
                image.EndInit();
                image.Freeze();
                var brush = new ImageBrush(image) { Stretch = Stretch.UniformToFill };
                brush.Freeze();
                return brush;
            }
            catch
            {
                // 回退到默认渐变
            }
        }

        return presets.FirstOrDefault(p => p.Key == settings.BackgroundKey)?.Brush ?? presets[0].Brush;
    }

    private static IEnumerable<BackgroundOption> CreatePresets() => new[]
    {
        Create("deep", "深空", "#1C1F2E", "#0B0C11"),
        Create("aurora", "极光", "#0E2F2C", "#0A1220"),
        Create("lava", "熔岩", "#3B1D24", "#120E13"),
        Create("dusk", "暮光", "#271E3D", "#0F1118"),
        Create("ocean", "海洋", "#0F2B3C", "#0A1016"),
        Create("graphite", "石墨", "#26282F", "#0F1014"),
    };

    private static BackgroundOption Create(string key, string name, string from, string to)
    {
        var brush = new LinearGradientBrush(
            (Color)ColorConverter.ConvertFromString(from),
            (Color)ColorConverter.ConvertFromString(to),
            new System.Windows.Point(0, 0),
            new System.Windows.Point(1, 1));
        brush.Freeze();
        return new BackgroundOption(key, name, brush);
    }
}
