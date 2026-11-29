package config

import (
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/pion/stun/v3"
)

const FileName = "ovo.json"

// Config 是运行期配置，全部来自程序同目录的 ovo.json。
type Config struct {
	HTTPAddr       string
	TurnUDP        string
	TurnTCP        string
	Realm          string
	Secret         string
	PublicIPs      []string
	DataDir        string
	TurnPort       int
	TurnUDPPort    int
	TurnTCPPort    int
	RelayPortMin   int
	RelayPortMax   int
	CredTTL        time.Duration
	MaxRooms       int
	MaxPerRoom     int
	TrustProxy     bool
	AllowedOrigins string
	AdminUser      string
	// AdminPath 是后台管理页的路由前缀，可在 ovo.json 中配置、也可在管理页内修改
	AdminPath      string
	// IPv6Public 是服务端自动探测到的公网 IPv6 地址（即使 publicIp 只配置了 IPv4 也会探测）
	IPv6Public string
	// LanMode 为 true 时启用内网（局域网）模式：不探测公网地址与 STUN，
	// 直接向客户端下发局域网地址与本机监听端口。
	LanMode bool
}

// fileConfig 与 ovo.json 的字段一一对应，便于运维直接编辑。
type fileConfig struct {
	HTTPAddr string `json:"httpAddr"`
	DataDir  string `json:"dataDir"`
	// LanMode 打开后为内网（局域网）版本：跳过公网/STUN 探测，下发局域网地址
	LanMode  bool   `json:"lanMode"`
	PublicIP string `json:"publicIp"`
	Turn     struct {
		UDPAddr        string `json:"udpAddr"`
		TCPAddr        string `json:"tcpAddr"`
		Port           int    `json:"port"`
		Realm          string `json:"realm"`
		Secret         string `json:"secret"`
		RelayPortRange string `json:"relayPortRange"`
		CredTTLMinutes int    `json:"credTtlMinutes"`
	} `json:"turn"`
	Limits struct {
		MaxRooms   int `json:"maxRooms"`
		MaxPerRoom int `json:"maxPerRoom"`
	} `json:"limits"`
	Proxy struct {
		TrustProxy     bool   `json:"trustProxy"`
		AllowedOrigins string `json:"allowedOrigins"`
	} `json:"proxy"`
	Admin struct {
		Username string `json:"username"`
		Path     string `json:"path"`
		Note     string `json:"note"`
	} `json:"admin"`
}

// Path 返回配置文件路径：可执行文件所在目录 / ovo.json。
func Path() string {
	exe, err := os.Executable()
	if err != nil {
		return FileName
	}
	return filepath.Join(filepath.Dir(exe), FileName)
}

// Load 读取程序同目录的 ovo.json；文件不存在时生成一份默认配置后继续启动。
func Load() (Config, error) {
	path := Path()
	dir := filepath.Dir(path)

	raw, err := os.ReadFile(path)
	if errors.Is(err, os.ErrNotExist) {
		defaults := defaultFileConfig()
		encoded, marshalErr := json.MarshalIndent(defaults, "", "  ")
		if marshalErr != nil {
			return Config{}, marshalErr
		}
		if writeErr := os.WriteFile(path, append(encoded, '\n'), 0o640); writeErr != nil {
			return Config{}, fmt.Errorf("写入默认配置 %s 失败: %w", path, writeErr)
		}
		slog.Warn("未找到配置文件，已生成默认配置，请按需修改后重启", "path", path)
		raw = encoded
	} else if err != nil {
		return Config{}, fmt.Errorf("读取配置 %s 失败: %w", path, err)
	}

	var file fileConfig
	// 兼容 Windows 记事本 / PowerShell 写出的 UTF-8 BOM。
	raw = bytesTrimBOM(raw)
	if err := json.Unmarshal(raw, &file); err != nil {
		return Config{}, fmt.Errorf("解析配置 %s 失败: %w", path, err)
	}

	cfg := Config{
		HTTPAddr:   orDefault(file.HTTPAddr, ":8126"),
		TurnUDP:    orDefault(file.Turn.UDPAddr, ":3478"),
		TurnTCP:    orDefault(file.Turn.TCPAddr, ":3478"),
		Realm:      orDefault(file.Turn.Realm, "ovo"),
		Secret:     file.Turn.Secret,
		PublicIPs:  parseIPList(file.PublicIP),
		DataDir:    orDefault(file.DataDir, "data"),
		TurnPort:   file.Turn.Port,
		MaxRooms:   file.Limits.MaxRooms,
		MaxPerRoom: file.Limits.MaxPerRoom,
		TrustProxy: file.Proxy.TrustProxy,
		AdminUser:  orDefault(strings.TrimSpace(file.Admin.Username), "iqovocn"),
		AdminPath:  normalizeAdminPath(file.Admin.Path),
		LanMode:    file.LanMode,
	}
	relayMin, relayMax, parseErr := parseRelayPortRange(file.Turn.RelayPortRange)
	if parseErr != nil {
		return Config{}, fmt.Errorf("解析配置 %s 失败: %w", path, parseErr)
	}
	cfg.RelayPortMin, cfg.RelayPortMax = relayMin, relayMax

	if cfg.TurnPort <= 0 {
		cfg.TurnPort = 3478
	}
	cfg.TurnUDPPort = portFromAddr(cfg.TurnUDP, cfg.TurnPort)
	cfg.TurnTCPPort = portFromAddr(cfg.TurnTCP, cfg.TurnPort)
	if cfg.MaxRooms <= 0 {
		cfg.MaxRooms = 512
	}
	if cfg.MaxPerRoom <= 0 {
		cfg.MaxPerRoom = 16
	}
	ttl := file.Turn.CredTTLMinutes
	if ttl <= 0 {
		ttl = 10
	}
	cfg.CredTTL = time.Duration(ttl) * time.Minute
	cfg.AllowedOrigins = file.Proxy.AllowedOrigins

	// 相对数据目录以可执行文件所在目录为基准，避免守护进程工作目录不同导致数据丢失。
	if !filepath.IsAbs(cfg.DataDir) {
		cfg.DataDir = filepath.Join(dir, cfg.DataDir)
	}
	if cfg.Secret == "" {
		cfg.Secret = randomSecret()
		slog.Warn("turn.secret 为空，已生成临时密钥；重启后 TURN 凭证会变化，建议写入配置", "path", path)
	}
	if cfg.LanMode {
		// 内网（局域网）模式：不做公网地址与 STUN 探测，忽略已配置的 publicIp，
		// 直接把局域网地址与本机监听端口下发给客户端（信令 / 打洞 / TURN 中继共用）。
		cfg.PublicIPs = detectLocalIPs()
		if len(cfg.PublicIPs) == 0 {
			cfg.PublicIPs = []string{"127.0.0.1"}
		}
		cfg.IPv6Public = detectIPv6Public(cfg.PublicIPs)
		slog.Info("内网（局域网）模式已启用：不探测公网地址，直接下发局域网地址",
			"lanIp", strings.Join(cfg.PublicIPs, ","), "ipv6", cfg.IPv6Public)
	} else {
		if cfg.PublicIPs == nil {
			// 未配置 publicIp 时优先通过公网 STUN 自动探测出口地址
			if detected := detectPublicIPs(); len(detected) > 0 {
				cfg.PublicIPs = detected
				slog.Info("publicIp 未配置，已自动探测公网地址", "publicIp", strings.Join(detected, ","))
			}
		}
		if cfg.PublicIPs == nil {
			cfg.PublicIPs = detectLocalIPs()
		}
		if len(cfg.PublicIPs) == 0 {
			slog.Warn("publicIp 为空且无法探测本机地址，回退 127.0.0.1；公网部署请填写公网 IPv4 或 IPv6 地址")
			cfg.PublicIPs = []string{"127.0.0.1"}
		}
		// IPv6 地址单独探测：IPv4 部署也要把自动探测到的 IPv6 公网地址下发给客户端用于打洞
		cfg.IPv6Public = detectIPv6Public(cfg.PublicIPs)
		if cfg.IPv6Public == "" {
			cfg.IPv6Public = stunPublicIP("udp6", "")
		}
	}

	slog.Info("已加载配置", "path", path, "http", cfg.HTTPAddr, "data", cfg.DataDir,
		"turnUDP", cfg.TurnUDP, "turnTCP", cfg.TurnTCP,
		"turnUDPPort", cfg.TurnUDPPort, "turnTCPPort", cfg.TurnTCPPort,
		"relayPorts", relayPortRangeText(cfg.RelayPortMin, cfg.RelayPortMax),
		"publicIp", strings.Join(cfg.PublicIPs, ","), "ipv6", cfg.IPv6Public, "lanMode", cfg.LanMode)
	return cfg, nil
}

// defaultFileConfig 只在首次启动生成文件时使用。
func defaultFileConfig() fileConfig {
	var file fileConfig
	file.HTTPAddr = ":8126"
	file.DataDir = "data"
	file.LanMode = false
	file.PublicIP = ""
	file.Turn.UDPAddr = ":3478"
	file.Turn.TCPAddr = ":3478"
	file.Turn.Port = 3478
	file.Turn.Realm = "ovo"
	file.Turn.Secret = randomSecret()
	file.Turn.RelayPortRange = "40000-40100"
	file.Turn.CredTTLMinutes = 10
	file.Limits.MaxRooms = 512
	file.Limits.MaxPerRoom = 16
	file.Proxy.TrustProxy = true
	file.Admin.Username = "iqovocn"
	file.Admin.Path = DefaultAdminPath
	file.Admin.Note = "默认管理员用户名：首次启动时用它创建后台管理员；默认密码 = 该用户名 + 123456；path 为管理页路由，可在此修改或登录后台后修改"
	return file
}

// parseRelayPortRange 解析 "40000-40100"；留空表示不限制中继端口（由系统随机分配）。
func parseRelayPortRange(raw string) (int, int, error) {
	value := strings.TrimSpace(raw)
	if value == "" {
		return 0, 0, nil
	}
	parts := strings.SplitN(value, "-", 2)
	if len(parts) != 2 {
		return 0, 0, fmt.Errorf("turn.relayPortRange 应为 起始-结束，例如 40000-40100，当前为 %q", raw)
	}
	minPort, err := strconv.Atoi(strings.TrimSpace(parts[0]))
	if err != nil {
		return 0, 0, fmt.Errorf("turn.relayPortRange 起始端口非法: %q", parts[0])
	}
	maxPort, err := strconv.Atoi(strings.TrimSpace(parts[1]))
	if err != nil {
		return 0, 0, fmt.Errorf("turn.relayPortRange 结束端口非法: %q", parts[1])
	}
	if minPort < 1 || maxPort > 65535 || minPort > maxPort {
		return 0, 0, fmt.Errorf("turn.relayPortRange 范围非法: %d-%d（需 1~65535 且起始不大于结束）", minPort, maxPort)
	}
	return minPort, maxPort, nil
}

func relayPortRangeText(minPort, maxPort int) string {
	if minPort <= 0 || maxPort <= 0 {
		return "unlimited"
	}
	return strconv.Itoa(minPort) + "-" + strconv.Itoa(maxPort)
}

// portFromAddr 从监听地址（如 ":3478"、"[::]:3478"）解析端口，失败时使用回退端口。
func portFromAddr(addr string, fallback int) int {
	if _, portText, err := net.SplitHostPort(strings.TrimSpace(addr)); err == nil {
		if port, convErr := strconv.Atoi(portText); convErr == nil && port > 0 && port <= 65535 {
			return port
		}
	}
	if fallback > 0 {
		return fallback
	}
	return 3478
}

// detectIPv6Public 返回服务端公网 IPv6：优先使用 publicIp 中配置的 IPv6，
// 未配置时自动探测本机出口 IPv6 地址（供客户端打洞使用）。
func detectIPv6Public(configured []string) string {
	for _, item := range configured {
		if ip := net.ParseIP(item); ip != nil && ip.To4() == nil && ip.IsGlobalUnicast() {
			return ip.String()
		}
	}
	for _, item := range detectLocalIPs() {
		if ip := net.ParseIP(item); ip != nil && ip.To4() == nil && ip.IsGlobalUnicast() {
			return ip.String()
		}
	}
	return ""
}

func orDefault(value, fallback string) string {
	if value == "" {
		return fallback
	}
	return value
}

func bytesTrimBOM(raw []byte) []byte {
	if len(raw) >= 3 && raw[0] == 0xEF && raw[1] == 0xBB && raw[2] == 0xBF {
		return raw[3:]
	}
	return raw
}

func randomSecret() string {
	buf := make([]byte, 24)
	if _, err := rand.Read(buf); err != nil {
		// 系统随机源异常时也不写入占位文字，改用时间派生的长密钥兜底
		sum := sha256.Sum256([]byte(strconv.FormatInt(time.Now().UnixNano(), 10)))
		return hex.EncodeToString(sum[:24])
	}
	return hex.EncodeToString(buf)
}

// parseIPList 解析 publicIp：支持单个 IPv4、单个 IPv6（可带方括号），
// 也支持用英文逗号分隔同时声明 IPv4 与 IPv6（双栈对外）。
func parseIPList(raw string) []string {
	if strings.TrimSpace(raw) == "" {
		return nil
	}
	seen := make(map[string]bool)
	var out []string
	for _, part := range strings.Split(raw, ",") {
		item := strings.TrimSpace(part)
		item = strings.TrimPrefix(item, "[")
		item = strings.TrimSuffix(item, "]")
		if item == "" {
			continue
		}
		ip := net.ParseIP(item)
		if ip == nil {
			slog.Warn("publicIp 中的地址无效，已忽略", "value", item)
			continue
		}
		normalized := ip.String()
		if !seen[normalized] {
			seen[normalized] = true
			out = append(out, normalized)
		}
	}
	return out
}

// detectLocalIPs 在未配置 publicIp 时探测本机地址，IPv4 / IPv6 各取一个出口地址。
func detectLocalIPs() []string {
	seen := make(map[string]bool)
	var out []string
	add := func(ip net.IP) {
		if ip == nil || ip.IsLoopback() || ip.IsUnspecified() || ip.IsLinkLocalUnicast() || ip.IsMulticast() {
			return
		}
		value := ip.String()
		if !seen[value] {
			seen[value] = true
			out = append(out, value)
		}
	}

	// 通过默认路由探测出口地址；纯 IPv6 环境时 udp4 会失败，udp6 成功。
	for _, target := range []struct{ network, addr string }{
		{"udp4", "8.8.8.8:80"},
		{"udp6", "[2606:4700:4700::1111]:80"},
	} {
		conn, err := net.Dial(target.network, target.addr)
		if err != nil {
			continue
		}
		if addr, ok := conn.LocalAddr().(*net.UDPAddr); ok {
			add(addr.IP)
		}
		_ = conn.Close()
	}
	if len(out) > 0 {
		return out
	}

	// 回退：扫描网卡，优先返回 IPv4，再补充全局 IPv6。
	ifaces, err := net.Interfaces()
	if err != nil {
		return out
	}
	var v6 []string
	for _, iface := range ifaces {
		if iface.Flags&net.FlagLoopback != 0 || iface.Flags&net.FlagUp == 0 {
			continue
		}
		addrs, err := iface.Addrs()
		if err != nil {
			continue
		}
		for _, addr := range addrs {
			ipnet, ok := addr.(*net.IPNet)
			if !ok {
				continue
			}
			if ipnet.IP.To4() != nil {
				add(ipnet.IP)
			} else if len(v6) == 0 && ipnet.IP.IsGlobalUnicast() && !ipnet.IP.IsLinkLocalUnicast() {
				v6 = append(v6, ipnet.IP.String())
			}
		}
	}
	for _, value := range v6 {
		if !seen[value] {
			seen[value] = true
			out = append(out, value)
		}
	}
	return out
}

// DefaultAdminPath 是管理页默认路由；可在 ovo.json 的 admin.path 中修改。
const DefaultAdminPath = "/admin"

// normalizeAdminPath 规整 admin.path：必须为 / 开头的简单路径，非法时回退默认值。
func normalizeAdminPath(raw string) string {
	value := strings.TrimSpace(raw)
	if value == "" {
		return DefaultAdminPath
	}
	if !strings.HasPrefix(value, "/") {
		value = "/" + value
	}
	value = strings.TrimRight(value, "/")
	if value == "" || len(value) > 64 {
		return DefaultAdminPath
	}
	for _, r := range value {
		ok := r == '/' ||
			(r >= 'a' && r <= 'z') ||
			(r >= 'A' && r <= 'Z') ||
			(r >= '0' && r <= '9') ||
			r == '_' || r == '-'
		if !ok {
			return DefaultAdminPath
		}
	}
	lower := strings.ToLower(value)
	for _, reserved := range []string{"/ws", "/api", "/healthz", "/assets", "/favicon.ico"} {
		if lower == reserved || strings.HasPrefix(lower, reserved+"/") {
			return DefaultAdminPath
		}
	}
	if value == "/" {
		return DefaultAdminPath
	}
	return value
}

// publicSTUNServers 用于自动探测出口公网地址；按顺序尝试。
var publicSTUNServers = []string{
	"stun.cloudflare.com:3478",
	"stun.l.google.com:19302",
	"stun.miwifi.com:3478",
}

// detectPublicIPs 通过公网 STUN 探测本机出口地址，IPv4 / IPv6 各取一个。
func detectPublicIPs() []string {
	var out []string
	seen := map[string]bool{}
	for _, network := range []string{"udp4", "udp6"} {
		ip := stunPublicIP(network, "")
		if ip == "" || seen[ip] {
			continue
		}
		seen[ip] = true
		out = append(out, ip)
	}
	return out
}

// stunPublicIP 向公网 STUN 服务器发送 Binding 请求，返回本机在该协议族下的出口地址。
// server 为空时按 publicSTUNServers 依次尝试；探测失败返回空字符串。
func stunPublicIP(network, server string) string {
	servers := publicSTUNServers
	if server != "" {
		servers = []string{server}
	}
	for _, candidate := range servers {
		addr, err := net.ResolveUDPAddr(network, candidate)
		if err != nil {
			continue
		}
		conn, err := net.DialUDP(network, nil, addr)
		if err != nil {
			continue
		}
		_ = conn.SetDeadline(time.Now().Add(3 * time.Second))
		client, err := stun.NewClient(conn)
		if err != nil {
			_ = conn.Close()
			continue
		}
		message, err := stun.Build(stun.TransactionID, stun.BindingRequest)
		if err != nil {
			_ = client.Close()
			continue
		}
		var mapped string
		_ = client.Do(message, func(event stun.Event) {
			if event.Error != nil {
				return
			}
			var xorAddr stun.XORMappedAddress
			if err := xorAddr.GetFrom(event.Message); err == nil {
				mapped = xorAddr.IP.String()
			}
		})
		_ = client.Close()
		if mapped != "" {
			return mapped
		}
	}
	return ""
}
