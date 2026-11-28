package signal

import (
	"encoding/json"
	"time"
)

const (
	// MaxChannelsPerGuild 产品硬约束：每个房间（Guild）最多 6 个语音频道。
	MaxChannelsPerGuild = 6
)

// 客户端 → 服务端消息。
type Inbound struct {
	Type      string          `json:"type"`
	Name      string          `json:"name,omitempty"`
	Username  string          `json:"username,omitempty"`
	Token     string          `json:"token,omitempty"`
	GuildID   string          `json:"guildId,omitempty"`
	Code      string          `json:"code,omitempty"`
	Password  string          `json:"password,omitempty"`
	ChannelID string          `json:"channelId,omitempty"`
	To        string          `json:"to,omitempty"`
	Data      json.RawMessage `json:"data,omitempty"`
	Muted     *bool           `json:"muted,omitempty"`
	Speaking  *bool           `json:"speaking,omitempty"`
	Header    string          `json:"header,omitempty"`
	Avatar    string          `json:"avatar,omitempty"`
	TargetID  string          `json:"targetId,omitempty"`
}

type Member struct {
	ID            string    `json:"id"`
	Name          string    `json:"name"`
	Muted         bool      `json:"muted"`
	Speaking      bool      `json:"speaking"`
	Avatar        string    `json:"avatar"`
	AvatarVersion int       `json:"avatarVersion,omitempty"`
	ChannelID     string    `json:"channelId,omitempty"`
	JoinedAt      time.Time `json:"joinedAt"`
}

type ChannelInfo struct {
	ID          string   `json:"id"`
	Name        string   `json:"name"`
	MemberCount int      `json:"memberCount"`
	Members     []Member `json:"members"`
}

type GuildSummary struct {
	ID            string `json:"id"`
	Name          string `json:"name"`
	Header        string `json:"header"`
	HeaderVersion int    `json:"headerVersion,omitempty"`
	Code          string `json:"code"`
	OwnerID       string `json:"ownerId"`
	Locked        bool   `json:"locked"`
	ChannelCount  int    `json:"channelCount"`
	MemberCount   int    `json:"memberCount"`
}

type GuildState struct {
	ID            string        `json:"id"`
	Name          string        `json:"name"`
	Header        string        `json:"header"`
	HeaderVersion int           `json:"headerVersion,omitempty"`
	Code          string        `json:"code"`
	Locked        bool          `json:"locked"`
	OwnerID       string        `json:"ownerId"`
	Channels      []ChannelInfo `json:"channels"`
	Members       []Member      `json:"members"`
}

type ICEConfig struct {
	URLs       []string `json:"urls"`
	Username   string   `json:"username,omitempty"`
	Credential string   `json:"credential,omitempty"`
}

// 服务端 → 客户端消息。
type welcomeMsg struct {
	Type       string      `json:"type"`
	ID         string      `json:"id"`
	Name       string      `json:"name"`
	IceServers []ICEConfig `json:"iceServers"`
	ServerTime int64       `json:"serverTime"`
}

type guildListMsg struct {
	Type   string         `json:"type"`
	Guilds []GuildSummary `json:"guilds"`
}

type myGuildsMsg struct {
	Type   string         `json:"type"`
	Guilds []GuildSummary `json:"guilds"`
}

type authUser struct {
	ID       string `json:"id"`
	Username string `json:"username"`
	Name     string `json:"name"`
	Avatar   string `json:"avatar"`
}

type authOKMsg struct {
	Type        string      `json:"type"`
	Token       string      `json:"token"`
	User        authUser    `json:"user"`
	IceServers  []ICEConfig `json:"iceServers"`
	ServerTime  int64       `json:"serverTime"`
	LastGuildID string      `json:"lastGuildId"`
}

type guildStateMsg struct {
	Type  string     `json:"type"`
	Guild GuildState `json:"guild"`
}

type channelStateMsg struct {
	Type      string   `json:"type"`
	GuildID   string   `json:"guildId"`
	ChannelID string   `json:"channelId"`
	Members   []Member `json:"members"`
}

type guildMemberEventMsg struct {
	Type   string `json:"type"`
	Member Member `json:"member"`
}

type guildMemberLeftMsg struct {
	Type string `json:"type"`
	ID   string `json:"id"`
}

// guildDissolvedMsg 房间被房主解散，所有在线成员收到后回到房间提示页。
type guildDissolvedMsg struct {
	Type    string `json:"type"`
	GuildID string `json:"guildId"`
}

type channelMemberEventMsg struct {
	Type      string `json:"type"`
	GuildID   string `json:"guildId"`
	ChannelID string `json:"channelId"`
	Member    Member `json:"member"`
}

type channelMemberLeftMsg struct {
	Type      string `json:"type"`
	GuildID   string `json:"guildId"`
	ChannelID string `json:"channelId"`
	ID        string `json:"id"`
}

type memberUpdatedMsg struct {
	Type   string `json:"type"`
	Member Member `json:"member"`
}

type guildUpdatedMsg struct {
	Type  string     `json:"type"`
	Guild GuildState `json:"guild"`
}

type signalMsg struct {
	Type      string          `json:"type"`
	From      string          `json:"from"`
	GuildID   string          `json:"guildId"`
	ChannelID string          `json:"channelId"`
	Data      json.RawMessage `json:"data"`
}

type errorMsg struct {
	Type    string `json:"type"`
	Code    string `json:"code"`
	Message string `json:"message"`
}

type pongMsg struct {
	Type       string `json:"type"`
	ServerTime int64  `json:"serverTime"`
}
