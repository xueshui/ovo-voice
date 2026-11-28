package signal

import (
	"crypto/rand"
	"encoding/json"
	"errors"
	"log/slog"
	"math/big"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"sync"
	"time"

	"golang.org/x/crypto/bcrypt"
)

var (
	ErrGuildLimit    = errors.New("房间数量已达上限")
	ErrGuildFull     = errors.New("房间人数已满")
	ErrChannelFull   = errors.New("频道人数已满")
	ErrChannelCap    = errors.New("每个房间最多 6 个语音频道")
	ErrNotFound      = errors.New("房间或频道不存在")
	ErrNeedPassword  = errors.New("该房间需要密码")
	ErrBadPassword   = errors.New("房间密码不正确")
	ErrNotOwner      = errors.New("只有房主可以修改房间密码")
	ErrPasswordRange = errors.New("房间密码长度为 4~32 位")
)

// Hub 管理全部房间（Guild）与其下的语音频道（Channel）。
// 房间数据持久化到 dataDir/guilds.json，服务端重启后保留用户创建的房间。
type Hub struct {
	mu          sync.RWMutex
	guilds      map[string]*Guild
	guildCodes  map[string]string
	maxGuilds   int
	maxPerGuild int
	storePath   string
}

type Guild struct {
	ID            string
	Name          string
	Header        string
	HeaderVersion int
	Code          string
	OwnerID       string
	PasswordHash  string
	CreatedAt     time.Time
	channels      []*Channel
	members       map[string]*Client
}

type Channel struct {
	ID      string
	Name    string
	members map[string]*Client
}

// NewHub 创建房间管理器；dataDir 非空时从 guilds.json 恢复房间并持久化变更。
func NewHub(maxGuilds, maxPerGuild int, dataDir ...string) *Hub {
	h := &Hub{
		guilds:      make(map[string]*Guild),
		guildCodes:  make(map[string]string),
		maxGuilds:   maxGuilds,
		maxPerGuild: maxPerGuild,
	}
	if len(dataDir) > 0 && dataDir[0] != "" {
		h.storePath = filepath.Join(dataDir[0], "guilds.json")
		h.loadLocked()
	}
	return h
}

type guildRecord struct {
	ID           string          `json:"id"`
	Name         string          `json:"name"`
	Header       string          `json:"header"`
	Code         string          `json:"code"`
	OwnerID      string          `json:"ownerId"`
	PasswordHash string          `json:"passwordHash"`
	CreatedAt    time.Time       `json:"createdAt"`
	Channels     []channelRecord `json:"channels"`
}

type channelRecord struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}

type guildStoreFile struct {
	Guilds []guildRecord `json:"guilds"`
}

func (h *Hub) loadLocked() {
	raw, err := os.ReadFile(h.storePath)
	if err != nil {
		if !errors.Is(err, os.ErrNotExist) {
			slog.Warn("读取房间数据失败", "path", h.storePath, "err", err)
		}
		return
	}
	var file guildStoreFile
	if err := json.Unmarshal(raw, &file); err != nil {
		slog.Warn("房间数据损坏，已忽略", "path", h.storePath, "err", err)
		return
	}
	for _, rec := range file.Guilds {
		if rec.ID == "" || rec.Code == "" {
			continue
		}
		g := &Guild{
			ID:           rec.ID,
			Name:         rec.Name,
			Header:       normalizeGuildHeader(rec.Header),
			Code:         rec.Code,
			OwnerID:      rec.OwnerID,
			PasswordHash: rec.PasswordHash,
			CreatedAt:    rec.CreatedAt,
			members:      make(map[string]*Client),
		}
		for _, ch := range rec.Channels {
			if ch.ID == "" {
				continue
			}
			g.channels = append(g.channels, &Channel{ID: ch.ID, Name: ch.Name, members: make(map[string]*Client)})
		}
		h.guilds[g.ID] = g
		h.guildCodes[g.Code] = g.ID
	}
	slog.Info("已加载房间数据", "path", h.storePath, "guilds", len(h.guilds))
}

// persistLocked 将房间结构写入磁盘，需在 Hub 锁内调用。
// migrateOwners 把无法对应到账号的旧房主 ID 迁移为账号 ID（仅在候选唯一时）。
func (h *Hub) migrateOwners(isAccount func(string) bool, candidate func(string) (string, bool)) {
	h.mu.Lock()
	defer h.mu.Unlock()
	changed := false
	for _, g := range h.guilds {
		if g.OwnerID == "" || isAccount(g.OwnerID) {
			continue
		}
		if accountID, ok := candidate(g.ID); ok && accountID != "" {
			g.OwnerID = accountID
			changed = true
		}
	}
	if changed {
		h.persistLocked()
	}
}

func (h *Hub) persistLocked() {
	if h.storePath == "" {
		return
	}
	file := guildStoreFile{Guilds: make([]guildRecord, 0, len(h.guilds))}
	for _, g := range h.guilds {
		rec := guildRecord{
			ID:           g.ID,
			Name:         g.Name,
			Header:       g.Header,
			Code:         g.Code,
			OwnerID:      g.OwnerID,
			PasswordHash: g.PasswordHash,
			CreatedAt:    g.CreatedAt,
			Channels:     make([]channelRecord, 0, len(g.channels)),
		}
		for _, ch := range g.channels {
			rec.Channels = append(rec.Channels, channelRecord{ID: ch.ID, Name: ch.Name})
		}
		file.Guilds = append(file.Guilds, rec)
	}
	raw, err := json.MarshalIndent(file, "", "  ")
	if err != nil {
		slog.Error("序列化房间数据失败", "err", err)
		return
	}
	if err := os.MkdirAll(filepath.Dir(h.storePath), 0o750); err != nil {
		slog.Error("创建数据目录失败", "err", err)
		return
	}
	tmp := h.storePath + ".tmp"
	if err := os.WriteFile(tmp, raw, 0o600); err != nil {
		slog.Error("写入房间数据失败", "err", err)
		return
	}
	_ = os.Rename(tmp, h.storePath)
}

func (h *Hub) CreateGuild(c *Client, name, header string) (GuildState, error) {
	h.mu.Lock()
	defer h.mu.Unlock()

	if len(h.guilds) >= h.maxGuilds {
		return GuildState{}, ErrGuildLimit
	}
	g := &Guild{
		ID:        NewID("g"),
		Name:      name,
		Header:    header,
		Code:      h.newCodeLocked(),
		OwnerID:   ownerKey(c),
		CreatedAt: time.Now(),
		members:   make(map[string]*Client),
	}
	// 新房间默认创建一个「频道1」，进房即可直接使用；房主仍可在上限内继续新建。
	g.channels = append(g.channels, &Channel{
		ID:      NewID("c"),
		Name:    "频道1",
		members: make(map[string]*Client),
	})
	h.guilds[g.ID] = g
	h.guildCodes[g.Code] = g.ID

	if err := h.attachLocked(g, c); err != nil {
		delete(h.guilds, g.ID)
		delete(h.guildCodes, g.Code)
		return GuildState{}, err
	}
	h.persistLocked()
	return guildStateOf(g), nil
}

// newCodeLocked 生成 6 位数字房间号，需在 Hub 锁内调用。
func (h *Hub) newCodeLocked() string {
	for i := 0; i < 32; i++ {
		n, err := rand.Int(rand.Reader, big.NewInt(900000))
		if err != nil {
			continue
		}
		code := n.Int64() + 100000
		text := strconv.FormatInt(code, 10)
		if _, exists := h.guildCodes[text]; !exists {
			return text
		}
	}
	let := time.Now().UnixNano()%900000 + 100000
	return strconv.FormatInt(let, 10)
}

// JoinGuild 将连接放入房间大厅，并返回当前频道结构。
// guildID 为空时按 6 位房间号查找；设置密码的房间需要正确密码。
func (h *Hub) JoinGuild(c *Client, guildID, code, password string) (GuildState, error) {
	h.mu.Lock()
	defer h.mu.Unlock()

	if guildID == "" && code != "" {
		guildID = h.guildCodes[code]
	}
	g, ok := h.guilds[guildID]
	if !ok {
		return GuildState{}, ErrNotFound
	}
	if g.PasswordHash != "" {
		if password == "" {
			return GuildState{}, ErrNeedPassword
		}
		if bcrypt.CompareHashAndPassword([]byte(g.PasswordHash), []byte(password)) != nil {
			return GuildState{}, ErrBadPassword
		}
	}
	if err := h.attachLocked(g, c); err != nil {
		return GuildState{}, err
	}
	return guildStateOf(g), nil
}

// SetPassword 由房主设置/清除房间密码（空字符串表示取消密码）。
func (h *Hub) SetPassword(c *Client, password string) error {
	h.mu.Lock()
	defer h.mu.Unlock()

	if c.guild == nil {
		return ErrNotFound
	}
	if c.guild.OwnerID != ownerKey(c) {
		return ErrNotOwner
	}
	if password == "" {
		c.guild.PasswordHash = ""
		h.persistLocked()
		return nil
	}
	if len([]rune(password)) < 4 || len([]rune(password)) > 32 {
		return ErrPasswordRange
	}
	hash, err := bcrypt.GenerateFromPassword([]byte(password), bcrypt.DefaultCost)
	if err != nil {
		return err
	}
	c.guild.PasswordHash = string(hash)
	h.persistLocked()
	return nil
}

func (h *Hub) attachLocked(g *Guild, c *Client) error {
	if _, exists := g.members[c.ID]; !exists && len(g.members) >= h.maxPerGuild {
		return ErrGuildFull
	}
	if c.guild != nil && c.guild.ID != g.ID {
		h.detachLocked(c)
	}
	g.members[c.ID] = c
	c.guild = g
	c.channel = nil
	c.speaking = false
	return nil
}

// ownerKey 返回房间归属标识：登录用户使用账号 ID（跨连接稳定），游客使用连接 ID。
func ownerKey(c *Client) string {
	if account := c.Account(); account != nil {
		return account.ID
	}
	return c.ID
}

// LeaveGuild 退出房间，返回房间 ID、是否已销毁。
func (h *Hub) LeaveGuild(c *Client) (guildID string, destroyed bool) {
	h.mu.Lock()
	defer h.mu.Unlock()

	if c.guild == nil {
		return "", false
	}
	guildID = c.guild.ID
	h.detachLocked(c)

	// 房间数据持久化后不再因空房删除，用户下次登录仍可在侧边栏看到。
	return guildID, false
}

// DissolveGuild 解散房间（仅房主），返回房间 ID 与需要通知的在线成员。
func (h *Hub) DissolveGuild(c *Client) (string, []*Client, error) {
	h.mu.Lock()
	defer h.mu.Unlock()

	if c.guild == nil {
		return "", nil, ErrNotFound
	}
	g := c.guild
	if g.OwnerID != ownerKey(c) {
		return "", nil, ErrNotOwner
	}
	members := make([]*Client, 0, len(g.members))
	for _, m := range g.members {
		members = append(members, m)
	}
	for _, m := range members {
		m.guild = nil
		m.channel = nil
		m.speaking = false
	}
	delete(h.guilds, g.ID)
	delete(h.guildCodes, g.Code)
	h.persistLocked()
	return g.ID, members, nil
}

// KickMember 房主把成员移出房间，返回房间 ID 与被踢成员。
func (h *Hub) KickMember(actor *Client, targetID string) (string, *Client, error) {
	h.mu.Lock()
	defer h.mu.Unlock()

	g := actor.guild
	if g == nil {
		return "", nil, ErrNotFound
	}
	if g.OwnerID != ownerKey(actor) {
		return "", nil, ErrNotOwner
	}
	target := g.members[targetID]
	if target == nil || target == actor {
		return "", nil, ErrNotFound
	}
	guildID := g.ID
	h.detachLocked(target)
	h.persistLocked()
	return guildID, target, nil
}

func (h *Hub) detachLocked(c *Client) {
	g := c.guild
	if g == nil {
		return
	}
	if c.channel != nil {
		delete(c.channel.members, c.ID)
	}
	delete(g.members, c.ID)
	c.guild = nil
	c.channel = nil
	c.speaking = false
}

// JoinChannel 进入语音频道，返回房间状态、频道成员与之前的频道 ID。
func (h *Hub) JoinChannel(c *Client, channelID string) (GuildState, []Member, string, error) {
	h.mu.Lock()
	defer h.mu.Unlock()

	if c.guild == nil {
		return GuildState{}, nil, "", ErrNotFound
	}
	g := c.guild
	ch := findChannel(g, channelID)
	if ch == nil {
		return GuildState{}, nil, "", ErrNotFound
	}
	previous := ""
	if c.channel != nil {
		if c.channel.ID == channelID {
			return guildStateOf(g), membersOfChannel(ch), "", nil
		}
		previous = c.channel.ID
		delete(c.channel.members, c.ID)
		if len(c.channel.members) == 0 {
			h.reclaimChannelLocked(g, c.channel)
		}
	}
	if len(ch.members) >= h.maxPerGuild {
		if previous != "" {
			if prevCh := findChannel(g, previous); prevCh != nil {
				prevCh.members[c.ID] = c
				c.channel = prevCh
			}
		}
		return GuildState{}, nil, previous, ErrChannelFull
	}
	ch.members[c.ID] = c
	c.channel = ch
	c.speaking = false
	return guildStateOf(g), membersOfChannel(ch), previous, nil
}

// LeaveChannel 退出语音频道，返回房间 ID、频道 ID 与频道剩余人数。
func (h *Hub) LeaveChannel(c *Client) (guildID, channelID string, remaining int) {
	h.mu.Lock()
	defer h.mu.Unlock()

	if c.guild == nil || c.channel == nil {
		return "", "", 0
	}
	g := c.guild
	ch := c.channel
	delete(ch.members, c.ID)
	c.channel = nil
	c.speaking = false
	remaining = len(ch.members)
	if remaining == 0 {
		h.reclaimChannelLocked(g, ch)
	}
	return g.ID, ch.ID, remaining
}

// reclaimChannelLocked 回收空频道，但至少保留一个默认频道。
func (h *Hub) reclaimChannelLocked(g *Guild, ch *Channel) {
	if len(g.channels) <= 1 {
		return
	}
	for i, c := range g.channels {
		if c.ID == ch.ID {
			g.channels = append(g.channels[:i], g.channels[i+1:]...)
			return
		}
	}
}

func (h *Hub) AddChannel(c *Client, name string) (ChannelInfo, error) {
	h.mu.Lock()
	defer h.mu.Unlock()

	if c.guild == nil {
		return ChannelInfo{}, ErrNotFound
	}
	g := c.guild
	if g.OwnerID != ownerKey(c) {
		return ChannelInfo{}, ErrNotOwner
	}
	if len(g.channels) >= MaxChannelsPerGuild {
		return ChannelInfo{}, ErrChannelCap
	}
	ch := &Channel{ID: NewID("c"), Name: name, members: make(map[string]*Client)}
	g.channels = append(g.channels, ch)
	h.persistLocked()
	return channelInfoOf(ch), nil
}

// SetGuildHeader 更新房间头图键并返回房间快照。
func (h *Hub) SetGuildHeader(c *Client, header string) (GuildState, bool) {
	h.mu.Lock()
	defer h.mu.Unlock()

	if c.guild == nil {
		return GuildState{}, false
	}
	c.guild.Header = header
	// 头图版本用毫秒时间戳：重复上传同一种头图也会得到新版本，客户端据此刷新缓存
	c.guild.HeaderVersion = int(time.Now().UnixMilli())
	h.persistLocked()
	return guildStateOf(c.guild), true
}

// SetAvatar 更新当前连接的头像键，返回成员快照与是否变化。
func (h *Hub) SetAvatar(c *Client, key string) (Member, bool) {
	h.mu.Lock()
	defer h.mu.Unlock()

	if c.Avatar() == key {
		return c.Member(), false
	}
	c.SetAvatar(key)
	return c.Member(), true
}

// IsMember 判断某个客户端是否仍在该房间内（用于上传鉴权）。
func (h *Hub) IsMember(guildID, clientID string) bool {
	h.mu.RLock()
	defer h.mu.RUnlock()

	g, ok := h.guilds[guildID]
	if !ok {
		return false
	}
	_, ok = g.members[clientID]
	return ok
}

// SetState 更新麦克风/说话状态。静音时强制说话状态为 false，避免悬浮窗误高亮。
func (h *Hub) SetState(c *Client, muted, speaking *bool) (Member, bool) {
	h.mu.Lock()
	defer h.mu.Unlock()

	changed := false
	if muted != nil && c.muted != *muted {
		c.muted = *muted
		changed = true
	}
	if speaking != nil && !c.muted && c.speaking != *speaking {
		c.speaking = *speaking
		changed = true
	}
	if c.muted && c.speaking {
		c.speaking = false
		changed = true
	}
	return c.Member(), changed
}

func (h *Hub) GuildState(c *Client) (GuildState, bool) {
	h.mu.RLock()
	defer h.mu.RUnlock()

	if c.guild == nil {
		return GuildState{}, false
	}
	return guildStateOf(c.guild), true
}

func (h *Hub) GuildID(c *Client) string {
	h.mu.RLock()
	defer h.mu.RUnlock()
	if c.guild == nil {
		return ""
	}
	return c.guild.ID
}

func (h *Hub) ChannelID(c *Client) string {
	h.mu.RLock()
	defer h.mu.RUnlock()
	if c.channel == nil {
		return ""
	}
	return c.channel.ID
}

// BroadcastGuild 向房间内所有成员推送。
func (h *Hub) BroadcastGuild(guildID string, payload any, exceptID string) {
	h.broadcast(payload, func() []*Client {
		g, ok := h.guilds[guildID]
		if !ok {
			return nil
		}
		out := make([]*Client, 0, len(g.members))
		for id, c := range g.members {
			if id != exceptID {
				out = append(out, c)
			}
		}
		return out
	})
}

// BroadcastChannel 向频道内成员推送。
func (h *Hub) BroadcastChannel(guildID, channelID string, payload any, exceptID string) {
	h.broadcast(payload, func() []*Client {
		g, ok := h.guilds[guildID]
		if !ok {
			return nil
		}
		ch := findChannel(g, channelID)
		if ch == nil {
			return nil
		}
		out := make([]*Client, 0, len(ch.members))
		for id, c := range ch.members {
			if id != exceptID {
				out = append(out, c)
			}
		}
		return out
	})
}

func (h *Hub) broadcast(payload any, collect func() []*Client) {
	data, err := json.Marshal(payload)
	if err != nil {
		slog.Error("广播消息序列化失败", "err", err)
		return
	}

	h.mu.RLock()
	targets := collect()
	h.mu.RUnlock()

	for _, c := range targets {
		c.Enqueue(data)
	}
}

// LookupInChannel 在同房间同频道内查找目标连接。
func (h *Hub) LookupInChannel(guildID, channelID, id string) (*Client, bool) {
	h.mu.RLock()
	defer h.mu.RUnlock()

	g, ok := h.guilds[guildID]
	if !ok {
		return nil, false
	}
	ch := findChannel(g, channelID)
	if ch == nil {
		return nil, false
	}
	c, ok := ch.members[id]
	return c, ok
}

// GuildSummaries 按给定 ID 顺序返回仍在存在的房间摘要（用于“我的房间”）。
func (h *Hub) GuildSummaries(ids []string) []GuildSummary {
	h.mu.RLock()
	defer h.mu.RUnlock()

	out := make([]GuildSummary, 0, len(ids))
	seen := make(map[string]bool, len(ids))
	for _, id := range ids {
		if seen[id] {
			continue
		}
		g, ok := h.guilds[id]
		if !ok {
			continue
		}
		seen[id] = true
		out = append(out, GuildSummary{
			ID:            g.ID,
			Name:          g.Name,
			Header:        g.Header,
			HeaderVersion: g.HeaderVersion,
			Code:          g.Code,
			OwnerID:       g.OwnerID,
			Locked:        g.PasswordHash != "",
			ChannelCount:  len(g.channels),
			MemberCount:   len(g.members),
		})
	}
	return out
}

func (h *Hub) Guilds() []GuildSummary {
	h.mu.RLock()
	defer h.mu.RUnlock()

	out := make([]GuildSummary, 0, len(h.guilds))
	for _, g := range h.guilds {
		out = append(out, GuildSummary{
			ID:            g.ID,
			Name:          g.Name,
			Header:        g.Header,
			HeaderVersion: g.HeaderVersion,
			Code:          g.Code,
			OwnerID:       g.OwnerID,
			Locked:        g.PasswordHash != "",
			ChannelCount:  len(g.channels),
			MemberCount:   len(g.members),
		})
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].MemberCount == out[j].MemberCount {
			return out[i].ID < out[j].ID
		}
		return out[i].MemberCount > out[j].MemberCount
	})
	return out
}

func (h *Hub) GuildCount() int {
	h.mu.RLock()
	defer h.mu.RUnlock()
	return len(h.guilds)
}

func (h *Hub) MemberCount() int {
	h.mu.RLock()
	defer h.mu.RUnlock()

	n := 0
	for _, g := range h.guilds {
		n += len(g.members)
	}
	return n
}

func guildStateOf(g *Guild) GuildState {
	state := GuildState{
		ID:            g.ID,
		Name:          g.Name,
		Header:        g.Header,
		HeaderVersion: g.HeaderVersion,
		Code:          g.Code,
		Locked:        g.PasswordHash != "",
		OwnerID:       g.OwnerID,
		Channels:      make([]ChannelInfo, 0, len(g.channels)),
		Members:       make([]Member, 0, len(g.members)),
	}
	for _, ch := range g.channels {
		state.Channels = append(state.Channels, channelInfoOf(ch))
	}
	for _, c := range g.members {
		state.Members = append(state.Members, c.Member())
	}
	sort.Slice(state.Members, func(i, j int) bool {
		if state.Members[i].JoinedAt.Equal(state.Members[j].JoinedAt) {
			return state.Members[i].ID < state.Members[j].ID
		}
		return state.Members[i].JoinedAt.Before(state.Members[j].JoinedAt)
	})
	return state
}

func channelInfoOf(ch *Channel) ChannelInfo {
	return ChannelInfo{
		ID:          ch.ID,
		Name:        ch.Name,
		MemberCount: len(ch.members),
		Members:     membersOfChannel(ch),
	}
}

func membersOfChannel(ch *Channel) []Member {
	out := make([]Member, 0, len(ch.members))
	for _, c := range ch.members {
		out = append(out, c.Member())
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].JoinedAt.Equal(out[j].JoinedAt) {
			return out[i].ID < out[j].ID
		}
		return out[i].JoinedAt.Before(out[j].JoinedAt)
	})
	return out
}

func findChannel(g *Guild, channelID string) *Channel {
	for _, ch := range g.channels {
		if ch.ID == channelID {
			return ch
		}
	}
	return nil
}
