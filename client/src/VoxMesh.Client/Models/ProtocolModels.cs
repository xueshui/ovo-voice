using System.Text.Json;
using System.Text.Json.Serialization;

namespace VoxMesh.Client.Models;

/// <summary>服务端下发的单条信令消息，字段与 docs/ARCHITECTURE.md 第 3 节一致。</summary>
public sealed class ProtocolMessage
{
    public string? Type { get; set; }
    public string? Id { get; set; }
    public string? Name { get; set; }
    public string? Code { get; set; }
    public string? Message { get; set; }
    public string? GuildId { get; set; }
    public string? ChannelId { get; set; }
    public string? From { get; set; }
    public bool? Muted { get; set; }
    public string? Avatar { get; set; }
    public string? Password { get; set; }
    public string? Header { get; set; }
    public MemberDto? Member { get; set; }
    public GuildStateDto? Guild { get; set; }
    public List<GuildSummaryDto>? Guilds { get; set; }
    public List<GuildSummaryDto>? MyGuilds { get; set; }
    public string? Token { get; set; }
    public UserDto? User { get; set; }
    public List<MemberDto>? Members { get; set; }
    public List<IceServerDto>? IceServers { get; set; }
    public JsonElement? Data { get; set; }
    public long? ServerTime { get; set; }
    /// <summary>登录用户最后进入的房间（auth_ok 下发），登录后默认回到该房间。</summary>
    public string? LastGuildId { get; set; }
}

public sealed class UserDto
{
    public string Id { get; set; } = "";
    public string Username { get; set; } = "";
    public string Name { get; set; } = "";
    public string? Avatar { get; set; }
}

public sealed class MemberDto
{
    public string Id { get; set; } = "";
    public string Name { get; set; } = "";
    public bool Muted { get; set; }
    public bool Speaking { get; set; }
    public string? Avatar { get; set; }
    public string? ChannelId { get; set; }
    public DateTimeOffset JoinedAt { get; set; }
}

public sealed class ChannelDto
{
    public string Id { get; set; } = "";
    public string Name { get; set; } = "";
    public int MemberCount { get; set; }
    public List<MemberDto> Members { get; set; } = new();
}

public sealed class GuildStateDto
{
    public string Id { get; set; } = "";
    public string Name { get; set; } = "";
    public string? Code { get; set; }
    public string? Header { get; set; }
    public string? OwnerId { get; set; }
    public bool Locked { get; set; }
    public List<ChannelDto> Channels { get; set; } = new();
    public List<MemberDto> Members { get; set; } = new();
}

public sealed class GuildSummaryDto
{
    public string Id { get; set; } = "";
    public string Name { get; set; } = "";
    public string? Code { get; set; }
    public string? Header { get; set; }
    public string? OwnerId { get; set; }
    public bool Locked { get; set; }
    public int ChannelCount { get; set; }
    public int MemberCount { get; set; }
}

public sealed class IceServerDto
{
    public List<string> Urls { get; set; } = new();
    public string? Username { get; set; }
    public string? Credential { get; set; }
}
