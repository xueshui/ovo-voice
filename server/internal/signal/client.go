package signal

import (
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"log/slog"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/gorilla/websocket"
)

const (
	writeWait      = 10 * time.Second
	pongWait       = 90 * time.Second
	maxMessageSize = 64 * 1024
	sendBuffer     = 128

	// 产品约束：只做语音，不提供文字频道与图片消息，因此信令载荷保持很小。
	maxNameRunes    = 24
	maxGuildRunes   = 32
	maxChannelRunes = 16
)

// Client 是一条 WebSocket 连接及其房间/频道状态。
// 状态字段（muted/guild/channel）只在 Hub 的锁内读写。
type Client struct {
	ID       string
	Name     string
	JoinedAt time.Time
	Conn     *websocket.Conn
	server   *Server

	send      chan []byte
	done      chan struct{}
	closeOnce sync.Once

	nameMu        sync.RWMutex
	muted         bool
	speaking      bool
	avatar        string
	avatarVersion int
	guild         *Guild
	channel       *Channel

	accountMu sync.RWMutex
	account   *UserAccount
}

func NewID(prefix string) string {
	buf := make([]byte, 6)
	if _, err := rand.Read(buf); err != nil {
		return prefix + hex.EncodeToString([]byte(time.Now().Format("150405.000000")))
	}
	return prefix + hex.EncodeToString(buf)
}

func (c *Client) Member() Member {
	c.nameMu.RLock()
	name := c.Name
	c.nameMu.RUnlock()

	member := Member{
		ID:            c.ID,
		Name:          name,
		Muted:         c.muted,
		Speaking:      c.speaking && !c.muted,
		Avatar:        c.Avatar(),
		AvatarVersion: c.AvatarVersion(),
		JoinedAt:      c.JoinedAt,
	}
	if c.channel != nil {
		member.ChannelID = c.channel.ID
	}
	return member
}

// Avatar 返回头像键：默认头像为 o1..o6，自定义头像为 custom。
func (c *Client) Avatar() string {
	c.nameMu.RLock()
	defer c.nameMu.RUnlock()
	return c.avatar
}

func (c *Client) SetAvatar(key string) {
	c.nameMu.Lock()
	// 版本号使用毫秒时间戳：重复上传同一类头像也能得到新版本，
	// 且服务端重启后版本不会回退到旧值导致客户端命中过期缓存。
	if c.avatar != key || key == "custom" {
		c.avatarVersion = int(time.Now().UnixMilli())
	}
	c.avatar = key
	c.nameMu.Unlock()
}

// AvatarVersion 返回头像版本号，每次更换头像自增，用于客户端刷新图片缓存。
func (c *Client) AvatarVersion() int {
	c.nameMu.RLock()
	defer c.nameMu.RUnlock()
	return c.avatarVersion
}

func (c *Client) Enqueue(data []byte) {
	select {
	case c.send <- data:
	case <-c.done:
	default:
		slog.Warn("发送队列已满，断开慢客户端", "id", c.ID, "name", c.Name)
		c.Close()
	}
}

func (c *Client) sendJSON(payload any) {
	data, err := json.Marshal(payload)
	if err != nil {
		slog.Error("消息序列化失败", "err", err)
		return
	}
	c.Enqueue(data)
}

func (c *Client) sendError(code, message string) {
	c.sendJSON(errorMsg{Type: "error", Code: code, Message: message})
}

func (c *Client) Close() {
	c.closeOnce.Do(func() {
		close(c.done)
		_ = c.Conn.Close()
	})
}

func (c *Client) writePump() {
	ticker := time.NewTicker(30 * time.Second)
	defer func() {
		ticker.Stop()
		c.Close()
	}()

	for {
		select {
		case data := <-c.send:
			_ = c.Conn.SetWriteDeadline(time.Now().Add(writeWait))
			if err := c.Conn.WriteMessage(websocket.TextMessage, data); err != nil {
				return
			}
		case <-ticker.C:
			_ = c.Conn.SetWriteDeadline(time.Now().Add(writeWait))
			if err := c.Conn.WriteMessage(websocket.PingMessage, nil); err != nil {
				return
			}
		case <-c.done:
			return
		}
	}
}

func (c *Client) readPump() {
	defer c.Close()

	c.Conn.SetReadLimit(maxMessageSize)
	_ = c.Conn.SetReadDeadline(time.Now().Add(pongWait))
	c.Conn.SetPongHandler(func(string) error {
		return c.Conn.SetReadDeadline(time.Now().Add(pongWait))
	})

	for {
		_, raw, err := c.Conn.ReadMessage()
		if err != nil {
			return
		}
		_ = c.Conn.SetReadDeadline(time.Now().Add(pongWait))

		var msg Inbound
		if err := json.Unmarshal(raw, &msg); err != nil {
			c.sendError("bad_message", "消息不是合法 JSON")
			continue
		}
		c.server.handle(c, msg)
	}
}

func (s *Server) handle(c *Client, msg Inbound) {
	switch msg.Type {
	case "auth.register":
		s.handleRegister(c, msg)
	case "auth.login":
		s.handleLogin(c, msg)
	case "auth.token":
		s.handleToken(c, msg)
	case "auth.logout":
		s.handleLogout(c)
	case "hello":
		s.handleHello(c, msg)
	case "guild.create":
		s.handleCreateGuild(c, msg)
	case "guild.join":
		s.handleJoinGuild(c, msg)
	case "guild.leave":
		s.handleLeaveGuild(c)
	case "guild.dissolve":
		s.handleDissolveGuild(c)
	case "guild.kick":
		s.handleKickMember(c, msg)
	case "guild.remove":
		s.handleRemoveGuild(c, msg)
	case "guild.addChannel":
		s.handleAddChannel(c, msg)
	case "guild.setPassword":
		s.handleSetPassword(c, msg)
	case "avatar.set":
		s.handleSetAvatar(c, msg)
	case "channel.join":
		s.handleJoinChannel(c, msg)
	case "channel.leave":
		s.handleLeaveChannel(c)
	case "signal":
		s.handleSignal(c, msg)
	case "state":
		s.handleState(c, msg)
	case "ping":
		c.sendJSON(pongMsg{Type: "pong", ServerTime: time.Now().UnixMilli()})
	default:
		c.sendError("unknown_type", "未知消息类型: "+msg.Type)
	}
}

func (s *Server) handleHello(c *Client, msg Inbound) {
	name := sanitizeName(msg.Name, maxNameRunes)
	if name == "" {
		c.sendError("invalid_name", "昵称不能为空")
		return
	}

	c.nameMu.Lock()
	c.Name = name
	c.nameMu.Unlock()

	if account := c.Account(); account != nil {
		s.users.SetNickname(account.ID, name)
	}

	s.hub.mu.Lock()
	member := c.Member()
	guildID := ""
	if c.guild != nil {
		guildID = c.guild.ID
	}
	s.hub.mu.Unlock()

	if guildID != "" {
		s.hub.BroadcastGuild(guildID, memberUpdatedMsg{Type: "member_updated", Member: member}, "")
	}

	c.sendJSON(welcomeMsg{
		Type:       "welcome",
		ID:         c.ID,
		Name:       name,
		IceServers: s.iceServers(c.ID),
		ServerTime: time.Now().UnixMilli(),
	})
	c.sendJSON(guildListMsg{Type: "guild_list", Guilds: s.hub.Guilds()})
	s.sendMyGuilds(c)
}

func (s *Server) handleCreateGuild(c *Client, msg Inbound) {
	name := sanitizeName(msg.Name, maxGuildRunes)
	if name == "" {
		name = "未命名语音房"
	}
	state, err := s.hub.CreateGuild(c, name, normalizeGuildHeader(msg.Header))
	if err != nil {
		c.sendError("guild_create_failed", err.Error())
		return
	}
	s.rememberGuild(c, state.ID)
	c.sendJSON(guildStateMsg{Type: "guild_state", Guild: state})
	s.broadcastGuildList()
}

func (s *Server) handleJoinGuild(c *Client, msg Inbound) {
	code := strings.TrimSpace(msg.Code)
	if msg.GuildID == "" && code == "" {
		c.sendError("bad_request", "缺少房间号")
		return
	}
	state, err := s.hub.JoinGuild(c, msg.GuildID, code, msg.Password)
	if err != nil {
		errCode := "guild_join_failed"
		switch err {
		case ErrNeedPassword:
			errCode = "need_password"
		case ErrBadPassword:
			errCode = "bad_password"
		case ErrNotFound:
			errCode = "not_found"
		case ErrGuildFull:
			errCode = "guild_full"
		}
		c.sendError(errCode, err.Error())
		return
	}

	s.rememberGuild(c, state.ID)
	member := s.memberOf(c)
	c.sendJSON(guildStateMsg{Type: "guild_state", Guild: state})
	s.hub.BroadcastGuild(state.ID, guildMemberEventMsg{Type: "guild_member_joined", Member: member}, c.ID)
	s.broadcastGuildList()
}

func (s *Server) handleLeaveGuild(c *Client) {
	guildID, destroyed := s.hub.LeaveGuild(c)
	if guildID == "" {
		c.sendError("not_in_guild", "尚未加入任何房间")
		return
	}
	s.hub.BroadcastGuild(guildID, guildMemberLeftMsg{Type: "guild_member_left", ID: c.ID}, "")
	if destroyed {
		s.removeGuildHeader(guildID)
	}
	s.broadcastGuildList()
}

func (s *Server) handleDissolveGuild(c *Client) {
	guildID, members, err := s.hub.DissolveGuild(c)
	if err != nil {
		code := "dissolve_failed"
		if err == ErrNotOwner {
			code = "not_owner"
		}
		c.sendError(code, err.Error())
		return
	}
	s.users.RemoveGuild(guildID)
	s.removeGuildHeader(guildID)
	for _, m := range members {
		if m == nil {
			continue
		}
		m.sendJSON(guildDissolvedMsg{Type: "guild_dissolved", GuildID: guildID})
		s.sendMyGuilds(m)
	}
	s.broadcastGuildList()
}

// handleRemoveGuild 普通成员把房间从自己的列表移除：只解除账号与房间的关联，不解散房间。
func (s *Server) handleRemoveGuild(c *Client, msg Inbound) {
	account := c.Account()
	if account == nil {
		c.sendError("auth_required", "请先登录")
		return
	}
	guildID := msg.GuildID
	if guildID == "" {
		guildID = s.hub.GuildID(c)
	}
	if guildID == "" {
		c.sendError("bad_request", "缺少房间")
		return
	}
	s.users.RemoveGuildFor(account.ID, guildID)
	if c.guild != nil && c.guild.ID == guildID {
		leftID, destroyed := s.hub.LeaveGuild(c)
		if leftID != "" {
			s.hub.BroadcastGuild(leftID, guildMemberLeftMsg{Type: "guild_member_left", ID: c.ID}, "")
			if destroyed {
				s.removeGuildHeader(leftID)
			}
		}
	}
	c.sendJSON(map[string]any{"type": "guild_removed", "guildId": guildID})
	s.sendMyGuilds(c)
	s.broadcastGuildList()
}

func (s *Server) handleKickMember(c *Client, msg Inbound) {
	guildID, target, err := s.hub.KickMember(c, msg.TargetID)
	if err != nil {
		code := "kick_failed"
		if err == ErrNotOwner {
			code = "not_owner"
		}
		c.sendError(code, err.Error())
		return
	}
	if account := target.Account(); account != nil {
		s.users.RemoveGuildFor(account.ID, guildID)
	}
	target.sendJSON(map[string]any{
		"type":    "guild_kicked",
		"guildId": guildID,
		"reason":  "你已被房主移出房间",
	})
	s.sendMyGuilds(target)
	s.hub.BroadcastGuild(guildID, guildMemberLeftMsg{Type: "guild_member_left", ID: target.ID}, "")
	s.broadcastGuildList()
	c.sendJSON(map[string]any{"type": "guild_kicked_ok", "targetId": target.ID})
}

func (s *Server) handleSetPassword(c *Client, msg Inbound) {
	if err := s.hub.SetPassword(c, msg.Password); err != nil {
		c.sendError("password_failed", err.Error())
		return
	}
	guildID := s.hub.GuildID(c)
	if state, ok := s.hub.GuildState(c); ok {
		s.hub.BroadcastGuild(guildID, guildUpdatedMsg{Type: "guild_updated", Guild: state}, "")
	}
}

func (s *Server) handleSetAvatar(c *Client, msg Inbound) {
	if !validAvatarKey(msg.Avatar) {
		c.sendError("bad_avatar", "头像不存在")
		return
	}
	member, changed := s.hub.SetAvatar(c, msg.Avatar)
	if !changed {
		return
	}
	if account := c.Account(); account != nil {
		s.users.SetAvatar(account.ID, msg.Avatar)
	}
	if guildID := s.hub.GuildID(c); guildID != "" {
		s.hub.BroadcastGuild(guildID, memberUpdatedMsg{Type: "member_updated", Member: member}, "")
	}
}

func (s *Server) handleAddChannel(c *Client, msg Inbound) {
	name := sanitizeName(msg.Name, maxChannelRunes)
	if name == "" {
		name = "语音频道"
	}
	_, err := s.hub.AddChannel(c, name)
	if err != nil {
		code := "channel_add_failed"
		if err == ErrNotOwner {
			code = "not_owner"
		}
		c.sendError(code, err.Error())
		return
	}

	guildID := s.hub.GuildID(c)
	if state, ok := s.hub.GuildState(c); ok {
		s.hub.BroadcastGuild(guildID, guildUpdatedMsg{Type: "guild_updated", Guild: state}, "")
	}
}

func (s *Server) handleJoinChannel(c *Client, msg Inbound) {
	if msg.ChannelID == "" {
		c.sendError("bad_request", "缺少 channelId")
		return
	}
	guildID := s.hub.GuildID(c)
	if guildID == "" {
		c.sendError("not_in_guild", "请先加入房间")
		return
	}
	state, members, previous, err := s.hub.JoinChannel(c, msg.ChannelID)
	if err != nil {
		c.sendError("channel_join_failed", err.Error())
		return
	}

	if previous != "" {
		s.hub.BroadcastChannel(guildID, previous, channelMemberLeftMsg{
			Type: "channel_member_left", GuildID: guildID, ChannelID: previous, ID: c.ID,
		}, c.ID)
	}

	s.hub.BroadcastGuild(guildID, guildUpdatedMsg{Type: "guild_updated", Guild: state}, c.ID)
	c.sendJSON(guildStateMsg{Type: "guild_state", Guild: state})
	c.sendJSON(channelStateMsg{
		Type: "channel_state", GuildID: guildID, ChannelID: msg.ChannelID, Members: members,
	})

	member := s.memberOf(c)
	s.hub.BroadcastChannel(guildID, msg.ChannelID, channelMemberEventMsg{
		Type: "channel_member_joined", GuildID: guildID, ChannelID: msg.ChannelID, Member: member,
	}, c.ID)
	s.hub.BroadcastGuild(guildID, memberUpdatedMsg{Type: "member_updated", Member: member}, c.ID)
}

func (s *Server) handleLeaveChannel(c *Client) {
	guildID, channelID, _ := s.hub.LeaveChannel(c)
	if guildID == "" {
		c.sendError("not_in_channel", "当前不在语音频道中")
		return
	}
	s.hub.BroadcastChannel(guildID, channelID, channelMemberLeftMsg{
		Type: "channel_member_left", GuildID: guildID, ChannelID: channelID, ID: c.ID,
	}, "")

	member := s.memberOf(c)
	s.hub.BroadcastGuild(guildID, memberUpdatedMsg{Type: "member_updated", Member: member}, c.ID)
	if state, ok := s.hub.GuildState(c); ok {
		c.sendJSON(guildStateMsg{Type: "guild_state", Guild: state})
	}
}

func (s *Server) handleSignal(c *Client, msg Inbound) {
	if msg.To == "" || len(msg.Data) == 0 {
		c.sendError("bad_request", "信令需要 to 与 data")
		return
	}
	guildID := s.hub.GuildID(c)
	channelID := s.hub.ChannelID(c)
	if guildID == "" || channelID == "" {
		c.sendError("not_in_channel", "只有同频道成员之间才能交换信令")
		return
	}
	target, ok := s.hub.LookupInChannel(guildID, channelID, msg.To)
	if !ok {
		c.sendError("target_unavailable", "目标成员不在当前频道")
		return
	}
	target.sendJSON(signalMsg{
		Type: "signal", From: c.ID, GuildID: guildID, ChannelID: channelID, Data: msg.Data,
	})
}

func (s *Server) handleState(c *Client, msg Inbound) {
	if msg.Muted == nil && msg.Speaking == nil {
		c.sendError("bad_request", "缺少 muted 或 speaking 字段")
		return
	}
	member, changed := s.hub.SetState(c, msg.Muted, msg.Speaking)
	if !changed {
		return
	}
	if guildID := s.hub.GuildID(c); guildID != "" {
		s.hub.BroadcastGuild(guildID, memberUpdatedMsg{Type: "member_updated", Member: member}, "")
	}
}

func (s *Server) memberOf(c *Client) Member {
	s.hub.mu.RLock()
	defer s.hub.mu.RUnlock()
	return c.Member()
}

func sanitizeName(raw string, max int) string {
	name := strings.TrimSpace(raw)
	name = strings.Map(func(r rune) rune {
		if r < 0x20 || r == 0x7f {
			return -1
		}
		return r
	}, name)
	if utf8.RuneCountInString(name) > max {
		runes := []rune(name)
		name = string(runes[:max])
	}
	return name
}
