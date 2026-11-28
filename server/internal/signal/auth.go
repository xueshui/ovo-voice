package signal

import (
	"time"
)

// Account 返回当前连接登录的账号；未登录时为 nil。
func (c *Client) Account() *UserAccount {
	c.accountMu.RLock()
	defer c.accountMu.RUnlock()
	return c.account
}

func (c *Client) setAccount(account *UserAccount) {
	c.accountMu.Lock()
	c.account = account
	c.accountMu.Unlock()
}

// handleRegister 注册并直接登录，返回长期令牌供客户端保存。
func (s *Server) handleRegister(c *Client, msg Inbound) {
	name := sanitizeName(msg.Name, maxNameRunes)
	account, err := s.users.Register(msg.Username, msg.Password, name)
	if err != nil {
		c.sendError("auth_failed", err.Error())
		return
	}
	s.attachAccount(c, account)
}

// handleLogin 账号密码登录。
func (s *Server) handleLogin(c *Client, msg Inbound) {
	account, err := s.users.Login(msg.Username, msg.Password)
	if err != nil {
		c.sendError("auth_failed", err.Error())
		return
	}
	s.attachAccount(c, account)
}

// handleToken 使用保存的令牌恢复会话，避免每次启动重新输入密码。
func (s *Server) handleToken(c *Client, msg Inbound) {
	account, err := s.users.VerifyToken(msg.Token, s.secret)
	if err != nil {
		c.sendError("auth_expired", err.Error())
		return
	}
	s.attachAccount(c, account)
}

// handleLogout 退出登录，连接保留为游客状态。
func (s *Server) handleLogout(c *Client) {
	c.setAccount(nil)
	c.sendJSON(map[string]any{"type": "logout_ok"})
}

func (s *Server) attachAccount(c *Client, account *UserAccount) {
	c.setAccount(account)

	c.nameMu.Lock()
	c.Name = account.Nickname
	c.nameMu.Unlock()
	if account.Avatar != "" {
		c.SetAvatar(account.Avatar)
	}

	token := s.users.IssueToken(account.ID, s.secret)
	c.sendJSON(authOKMsg{
		Type:  "auth_ok",
		Token: token,
		User: authUser{
			ID:       account.ID,
			Username: account.Username,
			Name:     account.Nickname,
			Avatar:   account.Avatar,
		},
		IceServers:  s.iceServers(c.ID),
		ServerTime:  time.Now().UnixMilli(),
		LastGuildID: account.LastGuildID,
	})
	c.sendJSON(guildListMsg{Type: "guild_list", Guilds: s.hub.Guilds()})
	s.sendMyGuilds(c)

	// 登录前可能已加入房间（游客状态），同步一次成员信息。
	if guildID := s.hub.GuildID(c); guildID != "" {
		s.hub.BroadcastGuild(guildID, memberUpdatedMsg{Type: "member_updated", Member: s.memberOf(c)}, "")
	}
}

func (s *Server) sendMyGuilds(c *Client) {
	account := c.Account()
	if account == nil {
		c.sendJSON(myGuildsMsg{Type: "my_guilds", Guilds: []GuildSummary{}})
		return
	}
	c.sendJSON(myGuildsMsg{
		Type:   "my_guilds",
		Guilds: s.hub.GuildSummaries(account.GuildIDs),
	})
}

// rememberGuild 把加入/创建的房间写入用户数据，供重新登录后侧边栏展示。
func (s *Server) rememberGuild(c *Client, guildID string) {
	account := c.Account()
	if account == nil || guildID == "" {
		return
	}
	if s.users.AddGuild(account.ID, guildID) {
		s.sendMyGuilds(c)
	}
}
