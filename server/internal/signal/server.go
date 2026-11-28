package signal

import (
	"encoding/json"
	"log/slog"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/gorilla/websocket"

	"ovo/server/internal/icecreds"
)

type ServerConfig struct {
	Hub            *Hub
	Secret         string
	Realm          string
	PublicIPs      []string
	TurnPort       int
	TurnUDPPort    int
	TurnTCPPort    int
	RelayPortMin   int
	RelayPortMax   int
	IPv6Address    string
	CredTTL        time.Duration
	TrustProxy     bool
	AllowedOrigins string
	HeaderDir      string
	AvatarDir      string
	DataDir        string
}

type Server struct {
	hub          *Hub
	secret       string
	realm        string
	publicIPs    []string
	turnPort     int
	turnUDPPort  int
	turnTCPPort  int
	relayPortMin int
	relayPortMax int
	ipv6Address  string
	credTTL      time.Duration
	trustProxy   bool
	origins      []string
	upgrader     websocket.Upgrader
	headerDir    string
	avatarDir    string
	users        *UserStore

	clientsMu sync.RWMutex
	clients   map[string]*Client

	avatarMu sync.RWMutex
	avatars  map[string][]byte
}

func NewServer(cfg ServerConfig) *Server {
	turnPort := cfg.TurnPort
	if turnPort == 0 {
		turnPort = 3478
	}
	turnUDPPort := cfg.TurnUDPPort
	if turnUDPPort == 0 {
		turnUDPPort = turnPort
	}
	turnTCPPort := cfg.TurnTCPPort
	if turnTCPPort == 0 {
		turnTCPPort = turnPort
	}
	realm := cfg.Realm
	if realm == "" {
		realm = "ovo"
	}
	credTTL := cfg.CredTTL
	if credTTL == 0 {
		credTTL = 10 * time.Minute
	}
	origins := splitOrigins(cfg.AllowedOrigins)
	headerDir := cfg.HeaderDir
	if headerDir == "" {
		headerDir = filepath.Join("data", "headers")
	}
	_ = os.MkdirAll(headerDir, 0o750)
	avatarDir := cfg.AvatarDir
	if avatarDir == "" {
		avatarDir = filepath.Join("data", "avatars")
	}
	_ = os.MkdirAll(avatarDir, 0o750)

	publicIPs := cfg.PublicIPs
	if len(publicIPs) == 0 {
		publicIPs = []string{"127.0.0.1"}
	}

	s := &Server{
		hub:          cfg.Hub,
		secret:       cfg.Secret,
		realm:        realm,
		publicIPs:    publicIPs,
		turnPort:     turnPort,
		turnUDPPort:  turnUDPPort,
		turnTCPPort:  turnTCPPort,
		relayPortMin: cfg.RelayPortMin,
		relayPortMax: cfg.RelayPortMax,
		ipv6Address:  cfg.IPv6Address,
		credTTL:      credTTL,
		trustProxy:   cfg.TrustProxy,
		origins:      origins,
		headerDir:    headerDir,
		avatarDir:    avatarDir,
		users:        NewUserStore(cfg.DataDir),
		clients:      make(map[string]*Client),
		avatars:      make(map[string][]byte),
		upgrader: websocket.Upgrader{
			ReadBufferSize:  4096,
			WriteBufferSize: 4096,
			CheckOrigin:     originChecker(origins),
		},
	}
	s.migrateLegacyGuildOwners()
	return s
}

// migrateLegacyGuildOwners 旧版服务端把房主记为连接 ID，登录后无法识别；
// 若房主 ID 找不到对应账号，且恰有一个账号把该房间记为最后进入房间，则迁移为该账号。
func (s *Server) migrateLegacyGuildOwners() {
	s.hub.migrateOwners(
		func(id string) bool { return s.users.Exists(id) },
		func(guildID string) (string, bool) { return s.users.UniqueAccountByLastGuild(guildID) },
	)
}

func splitOrigins(raw string) []string {
	parts := strings.Split(raw, ",")
	out := make([]string, 0, len(parts))
	for _, p := range parts {
		if p = strings.TrimSpace(p); p != "" {
			out = append(out, strings.TrimSuffix(p, "/"))
		}
	}
	return out
}

// originChecker 允许同源与白名单来源；白名单为空时放开（仅建议本机调试使用）。
// 反向代理把 https://v.iqovo.cn 原样透传为 Origin，因此这里按完整 Origin 前缀匹配。
func originChecker(allowed []string) func(*http.Request) bool {
	if len(allowed) == 0 {
		return func(*http.Request) bool { return true }
	}
	return func(r *http.Request) bool {
		origin := strings.TrimSuffix(r.Header.Get("Origin"), "/")
		if origin == "" {
			// 非浏览器客户端（Android / 桌面端）不带 Origin，直接放行。
			return true
		}
		for _, item := range allowed {
			if item == "*" || strings.EqualFold(origin, item) {
				return true
			}
		}
		slog.Warn("拒绝来源不在白名单的 WebSocket", "origin", origin, "remote", remoteIP(r, true))
		return false
	}
}

// remoteIP 优先取反向代理透传的真实 IP，回退到 TCP 对端地址。
func remoteIP(r *http.Request, trustProxy bool) string {
	if trustProxy {
		if v := strings.TrimSpace(r.Header.Get("X-Real-IP")); v != "" {
			return v
		}
		if xff := r.Header.Get("X-Forwarded-For"); xff != "" {
			first := strings.TrimSpace(strings.Split(xff, ",")[0])
			if first != "" {
				return first
			}
		}
	}
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		return r.RemoteAddr
	}
	return host
}

func (s *Server) Routes() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("/healthz", s.handleHealth)
	mux.HandleFunc("/api/runtime", s.handleRuntime)
	mux.HandleFunc("/api/guilds", s.handleGuildList)
	mux.HandleFunc("/api/guilds/", s.handleGuildMedia)
	mux.HandleFunc("/api/header/", s.handleHeaderAsset)
	mux.HandleFunc("/api/avatar/", s.handleAvatarAsset)
	mux.HandleFunc("/api/avatars", s.handleAvatarUpload)
	mux.HandleFunc("/api/avatars/", s.handleCustomAvatar)
	mux.HandleFunc("/ws", s.handleWS)
	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		// 根路径不再自动跳转管理页，管理页地址由配置文件 / 管理页内手动维护
		http.NotFound(w, r)
	})
	return mux
}

func (s *Server) handleHealth(w http.ResponseWriter, r *http.Request) {
	writeJSON(w, http.StatusOK, map[string]any{
		"status":  "ok",
		"guilds":  s.hub.GuildCount(),
		"members": s.hub.MemberCount(),
		"time":    time.Now().UnixMilli(),
	})
}

func (s *Server) handleGuildList(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"guilds": s.hub.Guilds()})
}

func (s *Server) handleWS(w http.ResponseWriter, r *http.Request) {
	conn, err := s.upgrader.Upgrade(w, r, nil)
	if err != nil {
		slog.Warn("WebSocket 升级失败", "err", err, "remote", remoteIP(r, s.trustProxy))
		return
	}

	c := &Client{
		ID:       NewID("u"),
		Name:     "语音用户",
		JoinedAt: time.Now(),
		Conn:     conn,
		server:   s,
		send:     make(chan []byte, sendBuffer),
		done:     make(chan struct{}),
	}
	c.SetAvatar(defaultAvatarKey(c.ID))
	s.registerClient(c)
	defer s.unregisterClient(c)

	slog.Info("客户端已连接", "id", c.ID, "remote", remoteIP(r, s.trustProxy))
	c.sendJSON(welcomeMsg{
		Type:       "welcome",
		ID:         c.ID,
		Name:       c.Name,
		IceServers: s.iceServers(c.ID),
		ServerTime: time.Now().UnixMilli(),
	})
	c.sendJSON(guildListMsg{Type: "guild_list", Guilds: s.hub.Guilds()})

	go c.writePump()
	c.readPump()

	guildID, channelID, destroyed := s.cleanup(c)
	if guildID != "" {
		if channelID != "" {
			s.hub.BroadcastChannel(guildID, channelID, channelMemberLeftMsg{
				Type: "channel_member_left", GuildID: guildID, ChannelID: channelID, ID: c.ID,
			}, "")
		}
		s.hub.BroadcastGuild(guildID, guildMemberLeftMsg{Type: "guild_member_left", ID: c.ID}, "")
		if destroyed {
			s.removeGuildHeader(guildID)
		}
		s.broadcastGuildList()
	}
	slog.Info("客户端已断开", "id", c.ID)
}

func (s *Server) cleanup(c *Client) (guildID, channelID string, destroyed bool) {
	channelID = s.hub.ChannelID(c)
	guildID, destroyed = s.hub.LeaveGuild(c)
	return guildID, channelID, destroyed
}

func (s *Server) registerClient(c *Client) {
	s.clientsMu.Lock()
	s.clients[c.ID] = c
	s.clientsMu.Unlock()
}

func (s *Server) unregisterClient(c *Client) {
	s.clientsMu.Lock()
	delete(s.clients, c.ID)
	s.clientsMu.Unlock()

	s.avatarMu.Lock()
	delete(s.avatars, c.ID)
	s.avatarMu.Unlock()
}

func (s *Server) clientByID(id string) *Client {
	s.clientsMu.RLock()
	defer s.clientsMu.RUnlock()
	if c := s.clients[id]; c != nil {
		return c
	}
	// 登录客户端上传图片时携带的是账号 ID，按账号反查连接
	for _, c := range s.clients {
		if account := c.Account(); account != nil && account.ID == id {
			return c
		}
	}
	return nil
}

func (s *Server) broadcastGuildList() {
	payload := guildListMsg{Type: "guild_list", Guilds: s.hub.Guilds()}
	data, err := json.Marshal(payload)
	if err != nil {
		return
	}
	s.clientsMu.RLock()
	targets := make([]*Client, 0, len(s.clients))
	for _, c := range s.clients {
		targets = append(targets, c)
	}
	s.clientsMu.RUnlock()
	for _, c := range targets {
		c.Enqueue(data)
	}
}

// iceServers 下发 STUN 与 TURN 地址，TURN 使用短期凭证。
// publicIp 支持 IPv4 / IPv6，IPv6 地址会自动加方括号（如 turn:[2001:db8::1]:3478）。
func (s *Server) iceServers(clientID string) []ICEConfig {
	creds := icecreds.Generate(s.secret, clientID, s.credTTL)
	udpPort := strconv.Itoa(s.turnUDPPort)
	tcpPort := strconv.Itoa(s.turnTCPPort)
	var stunURLs, turnURLs []string
	for _, ip := range s.publicIPs {
		stunHost := net.JoinHostPort(ip, udpPort)
		stunURLs = append(stunURLs, "stun:"+stunHost)
		turnURLs = append(turnURLs,
			"turn:"+net.JoinHostPort(ip, udpPort)+"?transport=udp",
			"turn:"+net.JoinHostPort(ip, tcpPort)+"?transport=tcp")
	}
	return []ICEConfig{
		{URLs: stunURLs},
		{
			URLs:       turnURLs,
			Username:   creds.Username,
			Credential: creds.Password,
		},
	}
}

// handleRuntime 下发客户端运行参数：端口、中继端口范围、IPv4/IPv6 支持情况。
// 客户端填写服务器地址后先拉取该接口，因此服务端改端口不需要改客户端或文档。
func (s *Server) handleRuntime(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	w.Header().Set("Access-Control-Allow-Origin", "*")
	var ipv4 runtimeAddrInfo
	var ipv6 runtimeAddrInfo
	for _, item := range s.publicIPs {
		ip := net.ParseIP(item)
		if ip == nil {
			continue
		}
		if ip.To4() != nil && !ipv4.Supported {
			ipv4 = runtimeAddrInfo{Supported: true, Address: ip.String()}
		} else if ip.To4() == nil && !ipv6.Supported {
			ipv6 = runtimeAddrInfo{Supported: true, Address: ip.String()}
		}
	}
	if !ipv6.Supported && s.ipv6Address != "" {
		ipv6 = runtimeAddrInfo{Supported: true, Address: s.ipv6Address}
	}
	relayRange := ""
	if s.relayPortMin > 0 && s.relayPortMax > 0 {
		relayRange = strconv.Itoa(s.relayPortMin) + "-" + strconv.Itoa(s.relayPortMax)
	}
	writeJSON(w, http.StatusOK, runtimeInfo{
		ServerTime: time.Now().UnixMilli(),
		WSPath:     "/ws",
		Turn: runtimeTurnInfo{
			Realm:          s.realm,
			UDPPort:        s.turnUDPPort,
			TCPPort:        s.turnTCPPort,
			RelayPortRange: relayRange,
			RelayPortMin:   s.relayPortMin,
			RelayPortMax:   s.relayPortMax,
		},
		IPv4: ipv4,
		IPv6: ipv6,
	})
}

type runtimeInfo struct {
	ServerTime int64           `json:"serverTime"`
	WSPath     string          `json:"wsPath"`
	Turn       runtimeTurnInfo `json:"turn"`
	IPv4       runtimeAddrInfo `json:"ipv4"`
	IPv6       runtimeAddrInfo `json:"ipv6"`
}

type runtimeTurnInfo struct {
	Realm          string `json:"realm"`
	UDPPort        int    `json:"udpPort"`
	TCPPort        int    `json:"tcpPort"`
	RelayPortRange string `json:"relayPortRange"`
	RelayPortMin   int    `json:"relayPortMin"`
	RelayPortMax   int    `json:"relayPortMax"`
}

type runtimeAddrInfo struct {
	Supported bool   `json:"supported"`
	Address   string `json:"address"`
}

func writeJSON(w http.ResponseWriter, status int, payload any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(payload)
}
