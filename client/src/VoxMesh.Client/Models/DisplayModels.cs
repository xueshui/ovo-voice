using System.Collections.ObjectModel;
using System.Windows.Media;
using Brush = System.Windows.Media.Brush;
using Color = System.Windows.Media.Color;
using VoxMesh.Client.Common;
using VoxMesh.Client.Models;

namespace VoxMesh.Client.Services;

public sealed class GuildItem : ObservableObject
{
    private bool _isCurrent;
    private string _headerUrl = "";
    private bool _isOwner;

    public GuildItem(GuildSummaryDto dto)
    {
        Id = dto.Id;
        Name = dto.Name;
        Code = dto.Code ?? "";
        OwnerId = dto.OwnerId ?? "";
        Locked = dto.Locked;
        ChannelCount = dto.ChannelCount;
        MemberCount = dto.MemberCount;
        DisplayChar = string.IsNullOrWhiteSpace(dto.Name) ? "?" : dto.Name[..1].ToUpperInvariant();
    }

    public string Id { get; }
    public string Name { get; }
    public string Code { get; }
    public string OwnerId { get; }
    public bool Locked { get; }
    public string DisplayChar { get; }
    public int ChannelCount { get; }
    public int MemberCount { get; }

    /// <summary>房间头图地址（房间列表图标位使用），空表示显示首字。</summary>
    public string HeaderUrl
    {
        get => _headerUrl;
        set => SetProperty(ref _headerUrl, value);
    }

    public bool IsCurrent
    {
        get => _isCurrent;
        set
        {
            if (SetProperty(ref _isCurrent, value))
            {
                OnPropertyChanged(nameof(CanDissolve));
            }
        }
    }

    /// <summary>当前账号是否为该房间房主（决定菜单显示解散还是移除）。</summary>
    public bool IsOwner
    {
        get => _isOwner;
        set
        {
            if (SetProperty(ref _isOwner, value))
            {
                OnPropertyChanged(nameof(CanDissolve));
            }
        }
    }

    /// <summary>房主且正处于该房间时才可从列表菜单解散。</summary>
    public bool CanDissolve => IsOwner && IsCurrent;
}

public sealed class ChannelItem : ObservableObject
{
    private int _memberCount;
    private bool _isJoined;

    public ChannelItem(ChannelDto dto)
    {
        Id = dto.Id;
        Name = dto.Name;
        _memberCount = dto.MemberCount;
    }

    public string Id { get; }
    public string Name { get; }

    public int MemberCount
    {
        get => _memberCount;
        set => SetProperty(ref _memberCount, value);
    }

    public bool IsJoined
    {
        get => _isJoined;
        set => SetProperty(ref _isJoined, value);
    }
}

public sealed class MemberItem : ObservableObject
{
    private static readonly (Color From, Color To)[] Palette =
    {
        (Color.FromRgb(0x6D, 0x7B, 0xF5), Color.FromRgb(0x9B, 0x8C, 0xF8)),
        (Color.FromRgb(0x2E, 0xB8, 0x9E), Color.FromRgb(0x4F, 0xD6, 0xAC)),
        (Color.FromRgb(0xF2, 0x8B, 0x6B), Color.FromRgb(0xF6, 0xB3, 0x7D)),
        (Color.FromRgb(0xD5, 0x6B, 0x9C), Color.FromRgb(0xF0, 0x8C, 0xB4)),
        (Color.FromRgb(0x5B, 0x9B, 0xE8), Color.FromRgb(0x74, 0xC0, 0xF0)),
        (Color.FromRgb(0xB0, 0x8C, 0xE8), Color.FromRgb(0xCB, 0xA8, 0xF5)),
    };

    private bool _muted;
    private bool _speaking;
    private bool _locallyMuted;
    private bool _canKick;
    private string _avatarUrl = "";
    private string _connectionMode = "";
    private string _recvBitrateText = "";

    public MemberItem(MemberDto dto, string avatarUrl = "")
    {
        Id = dto.Id;
        Name = dto.Name;
        _muted = dto.Muted;
        _speaking = dto.Speaking;
        _avatarUrl = avatarUrl;
        Initial = string.IsNullOrWhiteSpace(dto.Name) ? "?" : dto.Name[..1].ToUpperInvariant();
        AvatarBrush = CreateBrush(dto.Name);
    }

    public string Id { get; }
    public string Name { get; }
    public string Initial { get; }
    public Brush AvatarBrush { get; }

    /// <summary>头像地址；默认头像走 /api/avatar，自定义头像走 /api/avatars。</summary>
    public string AvatarUrl
    {
        get => _avatarUrl;
        set => SetProperty(ref _avatarUrl, value);
    }

    public bool Muted
    {
        get => _muted;
        set => SetProperty(ref _muted, value);
    }

    /// <summary>说话高亮状态，用于成员卡片与桌面悬浮窗。</summary>
    public bool Speaking
    {
        get => _speaking;
        set => SetProperty(ref _speaking, value);
    }

    /// <summary>与该成员的媒体连接方式：直连 / 中继 UDP / 中继 TCP / 等待连接。</summary>
    public string ConnectionMode
    {
        get => _connectionMode;
        set => SetProperty(ref _connectionMode, value);
    }

    /// <summary>头像下方显示：我实际收到的该用户音频码率。</summary>
    public string RecvBitrateText
    {
        get => _recvBitrateText;
        set => SetProperty(ref _recvBitrateText, value);
    }

    /// <summary>仅本端静音该成员，不影响其他听众。</summary>
    public bool IsLocallyMuted
    {
        get => _locallyMuted;
        set => SetProperty(ref _locallyMuted, value);
    }

    /// <summary>房主可对其他成员显示「踢出房间」。</summary>
    public bool CanKick
    {
        get => _canKick;
        set => SetProperty(ref _canKick, value);
    }

    private static Brush CreateBrush(string name)
    {
        var hash = 17;
        foreach (var ch in name)
        {
            hash = unchecked(hash * 31 + ch);
        }
        var (from, to) = Palette[Math.Abs(hash) % Palette.Length];
        var brush = new LinearGradientBrush(from, to, 45) { };
        brush.Freeze();
        return brush;
    }
}
