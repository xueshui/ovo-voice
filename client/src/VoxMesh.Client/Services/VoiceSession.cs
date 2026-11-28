using System.Collections.ObjectModel;
using System.IO;
using System.Text.Json;
using VoxMesh.Client.Common;
using VoxMesh.Client.Media;
using VoxMesh.Client.Models;

namespace VoxMesh.Client.Services;

/// <summary>
/// 客户端会话状态机：维护连接、当前房间、频道与成员，供 ViewModel 直接绑定。
/// 所有状态变更都切回创建时的同步上下文（UI 线程），避免跨线程更新集合。
/// </summary>
public sealed class VoiceSession : ObservableObject, IAsyncDisposable
{
    public const int MaxChannelsPerGuild = 6;

    private readonly SignalingClient _client = new();
    private readonly MediaSession _media = new();
    private readonly SynchronizationContext? _uiContext = SynchronizationContext.Current;
    private readonly HashSet<string> _guildMemberIds = new();
    private List<IceServerDto> _iceServers = new();
    private readonly List<(string From, JsonElement Data)> _pendingSignals = new();
    private bool _mediaStarted;
    private double _localLevel;
    private bool _isAuthenticated;
    private string _accountUsername = "";
    private string _accountName = "";
    private string _token = "";
    private bool _noiseSuppressionEnabled = true;
    private int _noiseSuppressionLevel = 1;
    private bool _highFidelityEnabled;
    private bool _receiveMuted;
    private TaskCompletionSource<bool>? _authTcs;
    private System.Threading.Timer? _peerModeTimer;
    private bool _autoEntryDone;

    private bool _isConnected;
    private bool _isInChannel;
    private bool _isMuted;
    private string _statusText = "未连接";
    private string _myId = "";
    /// <summary>本次连接的连接 ID（成员列表/媒体用），登录后与账号 ID 不同。</summary>
    private string _connectionId = "";

    /// <summary>房间列表的本地排序（房间 ID 顺序），由设置持久化。</summary>
    public List<string> GuildOrder { get; set; } = new();
    private string _myName = "";
    private string _myAvatar = "";
    private string _serverUrl = "";
    private string? _currentGuildId;
    private string? _currentGuildName;
    private string _currentGuildCode = "";
    private string _currentGuildHeaderUrl = "";
    private string? _guildOwnerId;
    private bool _isGuildLocked;
    private string? _currentChannelId;
    private string? _currentChannelName;
    private int _onlineCount;
    private int _channelCount;
    private int _headerVersion;
    private int _avatarVersion;
    private string _headerKey = "";

    public VoiceSession()
    {
        _client.MessageReceived += OnMessageReceived;
        _client.Disconnected += OnDisconnected;
        _media.Info += text => Post(() => StatusText = text);
        _media.Error += text => Post(() => StatusText = text);
        _media.LocalSpeaking += speaking => Post(() => OnLocalSpeaking(speaking));
        _media.LocalLevel += level => Post(() =>
        {
            _localLevel = level;
            OnPropertyChanged(nameof(LocalLevel));
        });
        // 成员列表不包含自己，人数展示需要随成员变化刷新
        Members.CollectionChanged += (_, _) => OnPropertyChanged(nameof(ChannelPeopleCount));
    }

    /// <summary>自检时用合成音频替代麦克风，避免依赖声卡。</summary>
    public bool SimulateAudio { get; set; }

    /// <summary>自检的附加成员可关闭解码，降低单进程多会话的 CPU 压力。</summary>
    public bool DecodeAudio { get; set; } = true;

    /// <summary>弱网增强开关（DRED 近似），默认关闭。</summary>
    public bool DredEnabled { get; set; }

    /// <summary>本机说话电平（0~1），供界面显示。</summary>
    public double LocalLevel => _localLevel;

    public bool IsAuthenticated
    {
        get => _isAuthenticated;
        private set => SetProperty(ref _isAuthenticated, value);
    }

    public string AccountUsername
    {
        get => _accountUsername;
        private set => SetProperty(ref _accountUsername, value);
    }

    public string AccountName
    {
        get => _accountName;
        private set => SetProperty(ref _accountName, value);
    }

    /// <summary>登录成功后由服务端下发的长期令牌，客户端负责持久化。</summary>
    public string SessionToken => _token;

    /// <summary>最近一次认证失败的服务器错误码（auth_failed / auth_expired），用于区分令牌失效与网络故障。</summary>
    public string LastAuthError { get; private set; } = "";

    /// <summary>客户端本地记住的最后进入房间，服务端未下发 lastGuildId 时作为回退。</summary>
    public string RememberedGuildId { get; set; } = "";

    /// <summary>被房主踢出房间时触发，供界面清理本地房间记忆。</summary>
    public event Action? Kicked;

    /// <summary>降噪开关（采集侧生效）。</summary>
    public bool NoiseSuppressionEnabled
    {
        get => _noiseSuppressionEnabled;
        set
        {
            if (SetProperty(ref _noiseSuppressionEnabled, value))
            {
                _media.SetNoiseSuppression(value, _noiseSuppressionLevel);
            }
        }
    }

    /// <summary>降噪强度：1 轻度 / 2 标准 / 3 强力。</summary>
    public int NoiseSuppressionLevel
    {
        get => _noiseSuppressionLevel;
        set
        {
            if (SetProperty(ref _noiseSuppressionLevel, Math.Clamp(value, 1, 3)))
            {
                _media.SetNoiseSuppression(_noiseSuppressionEnabled, _noiseSuppressionLevel);
            }
        }
    }

    /// <summary>高保真语音开关（Opus 64~96kbps）。</summary>
    public bool HighFidelityEnabled
    {
        get => _highFidelityEnabled;
        set
        {
            if (SetProperty(ref _highFidelityEnabled, value))
            {
                _media.SetHighFidelity(value);
            }
        }
    }

    /// <summary>切换麦克风设备（空为系统默认），通话中立即生效。</summary>
    public void SetCaptureDevice(string deviceId) => _media.SetCaptureDevice(deviceId);

    /// <summary>切换扬声器设备（空为系统默认），通话中立即生效。</summary>
    public void SetPlaybackDevice(string deviceId) => _media.SetPlaybackDevice(deviceId);

    /// <summary>本端是否停止接收播放（不影响其他客户端）。</summary>
    public bool IsReceiveMuted
    {
        get => _receiveMuted;
        set
        {
            if (SetProperty(ref _receiveMuted, value))
            {
                _media.SetPlaybackMuted(value);
            }
        }
    }

    /// <summary>仅本端静音某个成员。</summary>
    public void TogglePeerMute(MemberItem member)
    {
        member.IsLocallyMuted = !member.IsLocallyMuted;
        _media.SetPeerMuted(member.Id, member.IsLocallyMuted);
    }

    public MediaStats MediaStats => _media.Stats;

    /// <summary>各 peer 当前连接方式，供界面与自检展示。</summary>
    public IReadOnlyList<PeerMediaInfo> PeerModes => _media.PeersInfo;

    private string _mediaSummary = "";
    /// <summary>状态栏媒体摘要：码率与延迟分段。</summary>
    public string MediaSummary
    {
        get => _mediaSummary;
        private set => SetProperty(ref _mediaSummary, value);
    }

    public bool IsMediaRunning => _media.IsRunning;

    /// <summary>房间需要密码或密码错误时触发，参数为房间号。</summary>
    public event Action<string>? PasswordRequired;

    public string LastJoinCode { get; private set; } = "";

    /// <summary>账号最后一次进入的房间，登录后用于默认进入。</summary>
    public string LastGuildId { get; private set; } = "";

    public ObservableCollection<GuildItem> Guilds { get; } = new();
    /// <summary>当前账号加入过的房间，重新登录后仍保留。</summary>
    public ObservableCollection<GuildItem> MyGuilds { get; } = new();
    public ObservableCollection<ChannelItem> Channels { get; } = new();
    public ObservableCollection<MemberItem> Members { get; } = new();

    /// <summary>频道内总人数：成员列表不含自己，这里补上自己。</summary>
    public int ChannelPeopleCount => Members.Count + (IsInChannel ? 1 : 0);

    public string MyId
    {
        get => _myId;
        private set
        {
            if (SetProperty(ref _myId, value))
            {
                OnPropertyChanged(nameof(IsGuildOwner));
                OnPropertyChanged(nameof(CanCreateChannel));
                RefreshKickPermissions();
            }
        }
    }

    public string MyName
    {
        get => _myName;
        private set => SetProperty(ref _myName, value);
    }

    public bool IsConnected
    {
        get => _isConnected;
        private set
        {
            if (SetProperty(ref _isConnected, value))
            {
                OnPropertyChanged(nameof(IsDisconnected));
                OnPropertyChanged(nameof(StageState));
            }
        }
    }

    public bool IsDisconnected => !IsConnected;

    public string StatusText
    {
        get => _statusText;
        private set => SetProperty(ref _statusText, value);
    }

    /// <summary>供界面做本地提示（不经过服务端）。</summary>
    public void ShowStatus(string text) => StatusText = text;

    public string? CurrentGuildId
    {
        get => _currentGuildId;
        private set
        {
            if (SetProperty(ref _currentGuildId, value))
            {
                OnPropertyChanged(nameof(IsInGuild));
                OnPropertyChanged(nameof(IsNotInGuild));
                OnPropertyChanged(nameof(StageState));
            }
        }
    }

    public string? CurrentGuildName
    {
        get => _currentGuildName;
        private set => SetProperty(ref _currentGuildName, value);
    }

    public string CurrentGuildCode
    {
        get => _currentGuildCode;
        private set => SetProperty(ref _currentGuildCode, value);
    }

    public string CurrentGuildHeaderUrl
    {
        get => _currentGuildHeaderUrl;
        private set => SetProperty(ref _currentGuildHeaderUrl, value);
    }

    public string? GuildOwnerId
    {
        get => _guildOwnerId;
        private set
        {
            if (SetProperty(ref _guildOwnerId, value))
            {
                OnPropertyChanged(nameof(IsGuildOwner));
                OnPropertyChanged(nameof(CanCreateChannel));
                RefreshKickPermissions();
            }
        }
    }

    public bool IsGuildOwner =>
        GuildOwnerId is { Length: > 0 } ownerId && (ownerId == MyId || ownerId == _connectionId);

    private bool IsSelfId(string? id) =>
        !string.IsNullOrEmpty(id) && (id == _connectionId || id == MyId);

    private void RefreshKickPermissions()
    {
        for (var i = 0; i < Members.Count; i++)
        {
            Members[i].CanKick = IsGuildOwner && !IsSelfId(Members[i].Id);
        }
    }

    public bool IsGuildLocked
    {
        get => _isGuildLocked;
        private set => SetProperty(ref _isGuildLocked, value);
    }

    public string MyAvatar
    {
        get => _myAvatar;
        private set
        {
            if (SetProperty(ref _myAvatar, value))
            {
                OnPropertyChanged(nameof(MyAvatarUrl));
            }
        }
    }

    public string MyAvatarUrl => AvatarUrl(MyId, MyAvatar);

    public string HttpBase => ServerAddress.ToHttpBase(_serverUrl);

    /// <summary>最近一次连接使用的规范化地址，便于界面回填与持久化。</summary>
    public string NormalizedServerUrl => _serverUrl;

    public string? CurrentChannelId
    {
        get => _currentChannelId;
        private set => SetProperty(ref _currentChannelId, value);
    }

    public string? CurrentChannelName
    {
        get => _currentChannelName;
        private set => SetProperty(ref _currentChannelName, value);
    }

    public bool IsInGuild => CurrentGuildId is not null;

    public bool IsNotInGuild => CurrentGuildId is null;

    public bool IsInChannel
    {
        get => _isInChannel;
        private set
        {
            if (SetProperty(ref _isInChannel, value))
            {
                OnPropertyChanged(nameof(StageState));
                OnPropertyChanged(nameof(ChannelPeopleCount));
            }
        }
    }

    public bool IsMuted
    {
        get => _isMuted;
        private set => SetProperty(ref _isMuted, value);
    }

    public int OnlineCount
    {
        get => _onlineCount;
        private set => SetProperty(ref _onlineCount, value);
    }

    public int ChannelCount
    {
        get => _channelCount;
        private set
        {
            if (SetProperty(ref _channelCount, value))
            {
                OnPropertyChanged(nameof(CanCreateChannel));
            }
        }
    }

    public bool CanCreateChannel => IsGuildOwner && ChannelCount < MaxChannelsPerGuild;

    /// <summary>舞台显示状态：connect / guild / channel / voice，供 UI 单层切换。</summary>
    public string StageState => IsDisconnected ? "connect" : IsNotInGuild ? "guild" : IsInChannel ? "voice" : "channel";

    /// <summary>游客连接（自检与兼容旧客户端）；正式界面使用账号登录。</summary>
    public async Task ConnectAsync(string url, string name)
    {
        if (IsConnected)
        {
            return;
        }
        if (!await OpenSocketAsync(url).ConfigureAwait(true))
        {
            return;
        }
        try
        {
            await _client.SendAsync(new { type = "hello", name }).ConfigureAwait(true);
            StatusText = "已连接信令服务器";
        }
        catch (Exception)
        {
            IsConnected = false;
            StatusText = "连接失败，请检查网络后重试";
        }
    }

    /// <summary>注册或登录；成功后自动保存令牌并拉到“我的房间”。</summary>
    public async Task<bool> AuthenticateAsync(string url, string username, string password, bool register,
        string nickname)
    {
        if (IsConnected || _authTcs is not null)
        {
            return false;
        }
        if (!await OpenSocketAsync(url).ConfigureAwait(true))
        {
            return false;
        }

        object payload = register
            ? new { type = "auth.register", username, password, name = nickname }
            : new { type = "auth.login", username, password };
        return await AwaitAuthAsync(payload).ConfigureAwait(true);
    }

    /// <summary>用本地保存的令牌恢复会话，无需再次输入密码。</summary>
    public async Task<bool> AuthenticateWithTokenAsync(string url, string token)
    {
        if (IsConnected || _authTcs is not null || token.Length == 0)
        {
            return false;
        }
        if (!await OpenSocketAsync(url).ConfigureAwait(true))
        {
            return false;
        }
        return await AwaitAuthAsync(new { type = "auth.token", token }).ConfigureAwait(true);
    }

    public async Task LogoutAsync()
    {
        try
        {
            await _client.SendAsync(new { type = "auth.logout" }).ConfigureAwait(true);
        }
        catch
        {
            // 断线时忽略
        }
        _token = "";
        IsAuthenticated = false;
        AccountUsername = "";
        AccountName = "";
        MyGuilds.Clear();
        await DisconnectAsync().ConfigureAwait(true);
    }

    private async Task<bool> OpenSocketAsync(string url)
    {
        string normalized;
        try
        {
            normalized = ServerAddress.Normalize(url);
        }
        catch (ArgumentException ex)
        {
            StatusText = "地址无效：" + ex.Message;
            return false;
        }

        _serverUrl = normalized;
        StatusText = "正在连接服务器…";
        try
        {
            await _client.ConnectAsync(normalized).ConfigureAwait(true);
            IsConnected = true;
            return true;
        }
        catch (Exception)
        {
            IsConnected = false;
            StatusText = "连接失败，请检查网络后重试";
            return false;
        }
    }

    private async Task<bool> AwaitAuthAsync(object payload)
    {
        var tcs = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        _authTcs = tcs;
        LastAuthError = "";
        try
        {
            StatusText = "正在验证账号…";
            await _client.SendAsync(payload).ConfigureAwait(true);
            var done = await Task.WhenAny(tcs.Task, Task.Delay(8000)).ConfigureAwait(true);
            if (done != tcs.Task)
            {
                StatusText = "登录超时，请检查网络后重试";
            }
            var ok = done == tcs.Task && tcs.Task.Result;
            if (!ok)
            {
                await DisconnectInternalAsync().ConfigureAwait(true);
            }
            return ok;
        }
        catch (Exception ex)
        {
            StatusText = "登录失败：" + ex.Message;
            await DisconnectInternalAsync().ConfigureAwait(true);
            return false;
        }
        finally
        {
            _authTcs = null;
        }
    }

    private async Task DisconnectInternalAsync()
    {
        try
        {
            await _client.DisconnectAsync().ConfigureAwait(true);
        }
        catch
        {
            // 忽略
        }
        IsConnected = false;
        IsAuthenticated = false;
    }

    public async Task CreateGuildAsync(string name, string header = "aurora")
    {
        await SendAsync(new { type = "guild.create", name, header }, "创建房间失败").ConfigureAwait(true);
    }

    public async Task JoinGuildAsync(string guildId)
    {
        LastJoinCode = "";
        StatusText = "正在加入房间…";
        await SendAsync(new { type = "guild.join", guildId }, "加入房间失败").ConfigureAwait(true);
    }

    /// <summary>按 6 位房间号加入；密码为空时由服务端提示需要密码。</summary>
    public async Task JoinGuildByCodeAsync(string code, string? password = null)
    {
        LastJoinCode = code;
        StatusText = "正在加入房间 " + code + " …";
        object payload = string.IsNullOrEmpty(password)
            ? new { type = "guild.join", code }
            : new { type = "guild.join", code, password };
        await SendAsync(payload, "加入房间失败").ConfigureAwait(true);
    }

    /// <summary>房主设置房间密码；空字符串表示取消。</summary>
    public async Task SetPasswordAsync(string password)
    {
        await SendAsync(new { type = "guild.setPassword", password }, "设置密码失败").ConfigureAwait(true);
    }

    /// <summary>切换默认头像（o1..o6）；custom 由上传接口设置。</summary>
    public async Task SetAvatarAsync(string key)
    {
        MyAvatar = key;
        await SendAsync(new { type = "avatar.set", avatar = key }, "设置头像失败").ConfigureAwait(true);
    }

    /// <summary>上传房间头图，服务端自动压缩为 100×100 JPG。</summary>
    public async Task<bool> UploadGuildHeaderAsync(string filePath)
    {
        var ok = await UploadImageAsync(
            $"{HttpBase}/api/guilds/{CurrentGuildId}/header?clientId={MyId}", filePath).ConfigureAwait(true);
        if (ok)
        {
            _headerVersion++;
            CurrentGuildHeaderUrl = HeaderUrl(CurrentGuildId ?? "", "custom");
        }
        return ok;
    }

    /// <summary>上传用户头像，服务端自动压缩为 60×60 JPG。</summary>
    public async Task<bool> UploadAvatarAsync(string filePath)
    {
        var ok = await UploadImageAsync(
            $"{HttpBase}/api/avatars?clientId={MyId}", filePath).ConfigureAwait(true);
        if (ok)
        {
            _avatarVersion++;
            MyAvatarUrlCacheBust();
        }
        return ok;
    }

    private void MyAvatarUrlCacheBust()
    {
        OnPropertyChanged(nameof(MyAvatarUrl));
        for (var i = 0; i < Members.Count; i++)
        {
            var member = Members[i];
            // 成员 ID 是连接 ID，不等于账号 ID，需要按 URL 判断哪些是自定义头像
            if (member.AvatarUrl.Contains("/api/avatars/"))
            {
                member.AvatarUrl = AvatarUrl(member.Id, "custom");
            }
        }
    }

    private async Task<bool> UploadImageAsync(string url, string filePath)
    {
        try
        {
            using var http = new System.Net.Http.HttpClient { Timeout = TimeSpan.FromSeconds(20) };
            using var form = new System.Net.Http.MultipartFormDataContent();
            var bytes = await File.ReadAllBytesAsync(filePath).ConfigureAwait(true);
            var file = new System.Net.Http.ByteArrayContent(bytes);
            var ext = Path.GetExtension(filePath).ToLowerInvariant();
            file.Headers.ContentType = new System.Net.Http.Headers.MediaTypeHeaderValue(
                ext is ".png" ? "image/png" : "image/jpeg");
            form.Add(file, "file", "upload" + (ext is ".png" ? ".png" : ".jpg"));
            var resp = await http.PostAsync(url, form).ConfigureAwait(true);
            if (resp.IsSuccessStatusCode)
            {
                StatusText = "图片已上传";
                return true;
            }
            StatusText = "上传失败（" + (int)resp.StatusCode + "）";
        }
        catch (Exception ex)
        {
            StatusText = "上传失败：" + ex.Message;
        }
        return false;
    }

    public async Task LeaveGuildAsync()
    {
        await SendAsync(new { type = "guild.leave" }, "离开房间失败").ConfigureAwait(true);
        ResetGuild();
    }

    /// <summary>房主解散房间；服务端删除房间并通知所有在线成员。</summary>
    public async Task DissolveGuildAsync()
    {
        await SendAsync(new { type = "guild.dissolve" }, "解散房间失败").ConfigureAwait(true);
    }

    /// <summary>房主把成员踢出房间（服务端校验房主身份）。</summary>
    public async Task KickMemberAsync(string memberId)
    {
        if (string.IsNullOrEmpty(memberId))
        {
            return;
        }
        await SendAsync(new { type = "guild.kick", targetId = memberId }, "踢出成员失败").ConfigureAwait(true);
    }

    /// <summary>普通成员把房间从自己的列表移除（不解散房间）。</summary>
    public async Task RemoveGuildAsync(string guildId)
    {
        if (string.IsNullOrEmpty(guildId))
        {
            return;
        }
        await SendAsync(new { type = "guild.remove", guildId }, "移除房间失败").ConfigureAwait(true);
    }

    public async Task CreateChannelAsync(string name)
    {
        await SendAsync(new { type = "guild.addChannel", name }, "创建频道失败").ConfigureAwait(true);
    }

    public async Task JoinChannelAsync(string channelId)
    {
        StatusText = "正在加入语音频道…";
        await SendAsync(new { type = "channel.join", channelId }, "加入频道失败").ConfigureAwait(true);
    }

    public async Task LeaveChannelAsync()
    {
        await SendAsync(new { type = "channel.leave" }, "退出频道失败").ConfigureAwait(true);
        ResetChannel();
    }

    public async Task ToggleMuteAsync()
    {
        var muted = !IsMuted;
        // 本地先行更新，避免连续点击时两次都按旧状态发送
        IsMuted = muted;
        _media.SetMuted(muted);
        await SendAsync(new { type = "state", muted }, "同步静音状态失败").ConfigureAwait(true);
    }

    public async Task DisconnectAsync()
    {
        await _client.DisconnectAsync().ConfigureAwait(true);
        IsConnected = false;
        IsAuthenticated = false;
        StatusText = "已断开";
        ResetGuild();
    }

    private async Task SendAsync(object payload, string errorPrefix)
    {
        try
        {
            await _client.SendAsync(payload).ConfigureAwait(true);
        }
        catch (Exception ex)
        {
            StatusText = $"{errorPrefix}：{ex.Message}";
        }
    }

    private void OnMessageReceived(ProtocolMessage message) => Post(() => Handle(message));

    private void OnDisconnected(string? reason) => Post(() =>
    {
        if (!IsConnected)
        {
            return;
        }
        IsConnected = false;
        StatusText = string.IsNullOrEmpty(reason) ? "连接已断开" : "连接已断开：" + reason;
        ResetGuild();
    });

    private void Post(Action action)
    {
        if (_uiContext is null)
        {
            action();
            return;
        }
        _uiContext.Post(_ => action(), null);
    }

    private void Handle(ProtocolMessage message)
    {
        switch (message.Type)
        {
            case "welcome":
                MyId = message.Id ?? "";
                _connectionId = MyId;
                // 旧版服务端用连接 ID 记录房主，连接建立后重新判定
                OnPropertyChanged(nameof(IsGuildOwner));
                OnPropertyChanged(nameof(CanCreateChannel));
                MyName = message.Name ?? "";
                _iceServers = message.IceServers ?? new List<IceServerDto>();
                IsConnected = true;
                StatusText = $"已连接 · {MyName}";
                break;

            case "auth_ok":
                ApplyAuth(message);
                break;

            case "logout_ok":
                _token = "";
                IsAuthenticated = false;
                break;

            case "my_guilds":
                ApplyMyGuilds(message.Guilds);
                break;

            case "guild_list":
                ApplyGuildList(message.Guilds);
                break;

            case "guild_state" when message.Guild is { } guild:
                ApplyGuildState(guild, false);
                break;

            case "guild_updated" when message.Guild is { } guild:
                ApplyGuildState(guild, true);
                break;

            case "channel_state":
                ApplyChannelState(message);
                break;

            case "channel_member_joined" when message.Member is { } joined:
                UpsertMember(joined);
                UpdateChannelCount(message.ChannelId, +1);
                if (_mediaStarted && message.ChannelId == CurrentChannelId)
                {
                    _media.AddPeer(joined.Id);
                }
                break;

            case "channel_member_left":
                RemoveMember(message.Id);
                UpdateChannelCount(message.ChannelId, -1);
                if (_mediaStarted && message.ChannelId == CurrentChannelId && message.Id is { } leftPeer)
                {
                    _media.RemovePeer(leftPeer);
                }
                break;

            case "guild_member_joined" when message.Member is { } guildMember:
                if (_guildMemberIds.Add(guildMember.Id))
                {
                    OnlineCount++;
                }
                break;

            case "guild_dissolved":
                ResetGuild();
                // 房间解散后允许重新自动进入：服务端随后下发的 my_guilds 会触发「最后的房间 → 自己的房间 → 提示页」
                _autoEntryDone = false;
                StatusText = "房间已被房主解散";
                break;

            case "guild_kicked":
                ResetGuild();
                // 被踢出后不再自动尝试回到该房间
                _autoEntryDone = true;
                LastGuildId = "";
                RememberedGuildId = "";
                StatusText = "你已被房主移出房间";
                Kicked?.Invoke();
                break;

            case "guild_removed":
                if (CurrentGuildId == message.GuildId)
                {
                    ResetGuild();
                    StatusText = "已从房间列表移除";
                }
                if (LastGuildId == message.GuildId)
                {
                    LastGuildId = "";
                    RememberedGuildId = "";
                }
                break;

            case "guild_member_left" when message.Id is { } leftId:
                if (_guildMemberIds.Remove(leftId))
                {
                    OnlineCount = Math.Max(0, OnlineCount - 1);
                }
                break;

            case "member_updated" when message.Member is { } updated:
                ApplyMemberUpdate(updated);
                break;

            case "signal" when message.From is { } from && message.Data is { } signalData:
                if (_mediaStarted)
                {
                    _media.HandleSignal(from, signalData);
                }
                else
                {
                    // 媒体启动前的候选先缓存，启动后立即回放，避免单向无声
                    lock (_pendingSignals)
                    {
                        if (_pendingSignals.Count < 256)
                        {
                            _pendingSignals.Add((from, signalData.Clone()));
                        }
                    }
                }
                break;

            case "error":
                HandleError(message);
                break;
        }
    }

    private void ApplyAuth(ProtocolMessage message)
    {
        var user = message.User;
        if (user is not null)
        {
            MyId = user.Id;
            AccountUsername = user.Username;
            AccountName = user.Name;
            MyName = user.Name;
            MyAvatar = user.Avatar ?? "";
        }
        if (!string.IsNullOrEmpty(message.Token))
        {
            _token = message.Token!;
        }
        if (message.IceServers is not null)
        {
            _iceServers = message.IceServers;
        }
        LastGuildId = message.LastGuildId ?? "";
        if (LastGuildId.Length == 0)
        {
            // 服务端未记录（旧版）时用本地记住的最后房间
            LastGuildId = RememberedGuildId;
        }
        _autoEntryDone = false;
        IsAuthenticated = true;
        StatusText = $"已登录 · {AccountName}";
        _authTcs?.TrySetResult(true);
    }

    private void ApplyMyGuilds(List<GuildSummaryDto>? summaries)
    {
        MyGuilds.Clear();
        if (summaries is null)
        {
            return;
        }
        // 按本地保存的顺序排列，未知房间排在最后并保持服务端顺序
        var ordered = summaries
            .Select((dto, index) => (dto, index))
            .OrderBy(pair => GuildOrder.IndexOf(pair.dto.Id) is var pos && pos >= 0 ? pos : int.MaxValue)
            .ThenBy(pair => pair.index)
            .Select(pair => pair.dto);
        foreach (var dto in ordered)
        {
            MyGuilds.Add(new GuildItem(dto)
            {
                IsCurrent = dto.Id == CurrentGuildId,
                IsOwner = IsSelfId(dto.OwnerId),
                HeaderUrl = HeaderUrl(dto.Id, dto.Header),
            });
        }
        // 首次登录没有任何房间时不推荐他人房间；有历史房间则默认进入
        MaybeAutoEnterGuild();
    }

    /// <summary>
    /// 登录后的默认进入：优先回到最后加入的房间；该房间已解散则进入自己创建的房间；
    /// 都没有时停留在提示页（创建语音房或输入房间号加入）。
    /// </summary>
    private void MaybeAutoEnterGuild()
    {
        if (_autoEntryDone || CurrentGuildId is not null)
        {
            return;
        }
        _autoEntryDone = true;
        GuildItem? target = null;
        if (!string.IsNullOrEmpty(LastGuildId))
        {
            target = MyGuilds.FirstOrDefault(g => g.Id == LastGuildId);
        }
        target ??= MyGuilds.FirstOrDefault(g => g.OwnerId == MyId && !string.IsNullOrEmpty(MyId));
        if (target is null && !string.IsNullOrEmpty(LastGuildId))
        {
            // 旧版服务端不返回账号房间列表时，仍按本地记住的最后房间直接尝试加入
            _ = EnterRememberedGuildAsync(LastGuildId);
            return;
        }
        if (target is null)
        {
            StatusText = "创建语音房，或用房间号加入";
            return;
        }
        _ = EnterRememberedGuildAsync(target.Id);
    }

    private async Task EnterRememberedGuildAsync(string guildId)
    {
        try
        {
            await JoinGuildAsync(guildId).ConfigureAwait(true);
        }
        catch
        {
            // 自动进入失败时回到提示页，用户可手动创建/加入
            StatusText = "自动进入房间失败，可重新创建或输入房间号加入";
        }
    }

    private void HandleError(ProtocolMessage message)
    {
        var code = message.Code ?? "";
        if (code is "auth_failed" or "auth_expired")
        {
            LastAuthError = code;
            StatusText = message.Message ?? "登录失败";
            _authTcs?.TrySetResult(false);
            return;
        }
        if ((code == "need_password" || code == "bad_password") && LastJoinCode.Length > 0)
        {
            StatusText = code == "bad_password" ? "房间密码不正确" : $"房间 {LastJoinCode} 需要密码";
            PasswordRequired?.Invoke(LastJoinCode);
            return;
        }
        StatusText = "服务器提示：" + (message.Message ?? "未知错误");
    }

    private void ApplyGuildList(List<GuildSummaryDto>? summaries)
    {
        Guilds.Clear();
        if (summaries is null)
        {
            return;
        }
        foreach (var dto in summaries)
        {
            Guilds.Add(new GuildItem(dto)
            {
                IsCurrent = dto.Id == CurrentGuildId,
                HeaderUrl = HeaderUrl(dto.Id, dto.Header),
            });
        }
    }

    private void ApplyGuildState(GuildStateDto guild, bool updated)
    {
        CurrentGuildId = guild.Id;
        CurrentGuildName = guild.Name;
        CurrentGuildCode = guild.Code ?? "";
        IsGuildLocked = guild.Locked;
        GuildOwnerId = guild.OwnerId;
        if (updated)
        {
            _headerVersion++;
        }
        _headerKey = guild.Header ?? "";
        CurrentGuildHeaderUrl = HeaderUrl(guild.Id, _headerKey);
        // 房间列表图标位跟随头图更新（含自己上传与其他客户端广播）
        foreach (var item in MyGuilds)
        {
            if (item.Id == guild.Id)
            {
                item.HeaderUrl = CurrentGuildHeaderUrl;
            }
        }
        foreach (var item in Guilds)
        {
            if (item.Id == guild.Id)
            {
                item.HeaderUrl = CurrentGuildHeaderUrl;
            }
        }
        LastJoinCode = "";
        ChannelCount = guild.Channels.Count;
        OnlineCount = guild.Members.Count;

        _guildMemberIds.Clear();
        foreach (var member in guild.Members)
        {
            _guildMemberIds.Add(member.Id);
            if (IsSelfId(member.Id))
            {
                MyAvatar = member.Avatar ?? "";
            }
        }

        Channels.Clear();
        foreach (var dto in guild.Channels)
        {
            Channels.Add(new ChannelItem(dto) { IsJoined = dto.Id == CurrentChannelId });
        }

        foreach (var item in Guilds)
        {
            item.IsCurrent = item.Id == guild.Id;
        }

        // 频道被服务端回收时，本地状态同步清空（空 channels 视为不完整状态，避免误清）
        if (guild.Channels.Count > 0 && CurrentChannelId is not null &&
            guild.Channels.TrueForAll(c => c.Id != CurrentChannelId))
        {
            ResetChannel();
        }
    }

    private void ApplyChannelState(ProtocolMessage message)
    {
        CurrentChannelId = message.ChannelId;
        var channel = Channels.FirstOrDefault(c => c.Id == message.ChannelId);
        CurrentChannelName = channel?.Name ?? "语音频道";
        IsInChannel = true;

        foreach (var item in Channels)
        {
            item.IsJoined = item.Id == message.ChannelId;
        }
        if (channel is not null)
        {
            channel.MemberCount = message.Members?.Count ?? 0;
        }

        Members.Clear();
        if (message.Members is null)
        {
            return;
        }
        foreach (var dto in message.Members)
        {
            if (IsSelfId(dto.Id))
            {
                // 自己不进入频道成员列表，只同步本地状态
                IsMuted = dto.Muted;
                MyAvatar = dto.Avatar ?? "";
                continue;
            }
            Members.Add(new MemberItem(dto, AvatarUrl(dto.Id, dto.Avatar))
            {
                CanKick = IsGuildOwner,
            });
        }
        StatusText = $"已加入 {CurrentChannelName}";
        StartMediaIfNeeded();
        SyncMediaPeers();
    }

    private void ApplyMemberUpdate(MemberDto dto)
    {
        if (dto.Avatar == "custom")
        {
            // 头像文件内容已变化，递增版本号避免客户端按同一 URL 命中旧缓存
            _avatarVersion++;
        }
        if (IsSelfId(dto.Id))
        {
            // 自己在成员列表之外，只更新本地状态
            IsMuted = dto.Muted;
            MyName = dto.Name;
            MyAvatar = dto.Avatar ?? "";
            _media.SetMuted(dto.Muted);
            return;
        }
        for (var i = 0; i < Members.Count; i++)
        {
            if (Members[i].Id == dto.Id)
            {
                Members[i].Muted = dto.Muted;
                Members[i].Speaking = dto.Speaking;
                Members[i].AvatarUrl = AvatarUrl(dto.Id, dto.Avatar);
                break;
            }
        }
    }

    private void UpsertMember(MemberDto dto)
    {
        if (IsSelfId(dto.Id))
        {
            // 自己在成员列表之外，只更新本地状态
            IsMuted = dto.Muted;
            MyAvatar = dto.Avatar ?? "";
            return;
        }
        foreach (var member in Members)
        {
            if (member.Id == dto.Id)
            {
                member.Muted = dto.Muted;
                member.Speaking = dto.Speaking;
                member.AvatarUrl = AvatarUrl(dto.Id, dto.Avatar);
                return;
            }
        }
        Members.Add(new MemberItem(dto, AvatarUrl(dto.Id, dto.Avatar))
        {
            CanKick = IsGuildOwner,
        });
    }

    private void RemoveMember(string? id)
    {
        if (id is null)
        {
            return;
        }
        for (var i = 0; i < Members.Count; i++)
        {
            if (Members[i].Id == id)
            {
                Members.RemoveAt(i);
                return;
            }
        }
    }

    private void UpdateChannelCount(string? channelId, int delta)
    {
        if (channelId is null)
        {
            return;
        }
        foreach (var channel in Channels)
        {
            if (channel.Id == channelId)
            {
                channel.MemberCount = Math.Max(0, channel.MemberCount + delta);
                return;
            }
        }
    }

    private void ResetGuild()
    {
        CurrentGuildId = null;
        CurrentGuildName = null;
        CurrentGuildCode = "";
        CurrentGuildHeaderUrl = "";
        GuildOwnerId = null;
        IsGuildLocked = false;
        ChannelCount = 0;
        OnlineCount = 0;
        MyAvatar = "";
        LastJoinCode = "";
        _guildMemberIds.Clear();
        Channels.Clear();
        ResetChannel();
        foreach (var guild in Guilds)
        {
            guild.IsCurrent = false;
        }
    }

    private string AvatarUrl(string id, string? avatar)
    {
        var baseUrl = HttpBase;
        if (baseUrl.Length == 0 || string.IsNullOrEmpty(avatar))
        {
            return "";
        }
        return avatar == "custom"
            ? $"{baseUrl}/api/avatars/{id}.jpg?v={_avatarVersion}"
            : $"{baseUrl}/api/avatar/{avatar}.jpg";
    }

    private string HeaderUrl(string guildId, string? header)
    {
        var baseUrl = HttpBase;
        if (baseUrl.Length == 0 || string.IsNullOrEmpty(header))
        {
            return "";
        }
        return header == "custom"
            ? $"{baseUrl}/api/guilds/{guildId}/header?v={_headerVersion}"
            : $"{baseUrl}/api/header/{header}.jpg";
    }

    private void StartMediaIfNeeded()
    {
        if (_mediaStarted || !IsInChannel || MyId.Length == 0)
        {
            return;
        }
        var peers = Members.Where(m => m.Id != MyId).Select(m => m.Id).ToList();
        _media.DecodeAudio = DecodeAudio;
        _media.DredEnabled = DredEnabled;
        _media.NoiseSuppressionEnabled = _noiseSuppressionEnabled;
        _media.NoiseSuppressionLevel = _noiseSuppressionLevel;
        _media.HighFidelity = _highFidelityEnabled;
        _mediaStarted = _media.Start(MyId, peers, _iceServers, SendSignal, SimulateAudio);
        if (_mediaStarted)
        {
            _media.SetMuted(IsMuted);
            List<(string From, JsonElement Data)> pending;
            lock (_pendingSignals)
            {
                pending = new List<(string, JsonElement)>(_pendingSignals);
                _pendingSignals.Clear();
            }
            foreach (var (from, data) in pending)
            {
                _media.HandleSignal(from, data);
            }
            _peerModeTimer ??= new System.Threading.Timer(_ => RefreshPeerModes(), null, 800, 1000);
        }
    }

    /// <summary>每秒刷新每个成员当前的媒体连接方式（直连 / 中继 UDP / 中继 TCP）。</summary>
    private void RefreshPeerModes()
    {
        if (!_mediaStarted)
        {
            return;
        }
        var infos = _media.PeersInfo;
        var stats = _media.Stats;
        var tierInfo = stats.HighTierPeers + stats.StandardTierPeers > 0
            ? $" · 高清 {stats.HighTierPeers} / 标准 {stats.StandardTierPeers}"
            : "";
        var summary = $"{stats.SampleRateHz / 1000}kHz · 目标 {stats.BitrateKbps}kbps / 实测 {stats.ActualKbps:F0}kbps" +
                      $"{tierInfo} · 丢包 {stats.LossPercent}% · 缓冲 {stats.JitterTargetMs:F0}ms · " +
                      $"PLC 缺包 {stats.PlcGap} / 欠载 {stats.PlcUnderrun} · NACK {stats.NackHitRate:F0}%";
        Post(() =>
        {
            foreach (var member in Members)
            {
                var info = infos.FirstOrDefault(i => i.PeerId == member.Id);
                member.ConnectionMode = info?.Mode ?? "";
                if (info is null || IsSelfId(member.Id))
                {
                    member.RecvBitrateText = "";
                    continue;
                }
                // 只显示我实际收到的该用户音频码率
                member.RecvBitrateText = info.RecvKbps >= 1 ? $"收到 {info.RecvKbps:F0}kbps" : "收到 --";
            }
            MediaSummary = summary;
        });
    }

    private void SyncMediaPeers()
    {
        if (!_mediaStarted)
        {
            return;
        }
        _media.SetPeers(Members.Where(m => m.Id != MyId).Select(m => m.Id));
        foreach (var member in Members)
        {
            if (member.Id != MyId)
            {
                _media.SetPeerMuted(member.Id, member.IsLocallyMuted);
            }
        }
    }

    private void StopMedia()
    {
        if (!_mediaStarted)
        {
            return;
        }
        _mediaStarted = false;
        _peerModeTimer?.Dispose();
        _peerModeTimer = null;
        _media.Stop();
    }

    private void OnLocalSpeaking(bool speaking)
    {
        if (!_mediaStarted || !IsInChannel)
        {
            return;
        }
        _ = SendStateAsync(speaking);
    }

    private async Task SendStateAsync(bool speaking)
    {
        try
        {
            await _client.SendAsync(new { type = "state", muted = IsMuted, speaking }).ConfigureAwait(false);
        }
        catch
        {
            // 断线时忽略
        }
    }

    private void SendSignal(string to, object data)
    {
        _ = Task.Run(async () =>
        {
            try
            {
                await _client.SendAsync(new { type = "signal", to, data }).ConfigureAwait(false);
            }
            catch
            {
                // 对端已离开或连接断开时忽略
            }
        });
    }

    private static string ToHttpBase(string raw) => ServerAddress.ToHttpBase(raw);

    private void ResetChannel()
    {
        StopMedia();
        lock (_pendingSignals)
        {
            _pendingSignals.Clear();
        }
        CurrentChannelId = null;
        CurrentChannelName = null;
        IsInChannel = false;
        Members.Clear();
        foreach (var channel in Channels)
        {
            channel.IsJoined = false;
        }
    }

    public async ValueTask DisposeAsync()
    {
        _media.Dispose();
        await _client.DisposeAsync().ConfigureAwait(false);
    }
}
