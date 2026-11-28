package turnserver

import (
	"fmt"
	"log/slog"
	"net"
	"strconv"
	"strings"

	"github.com/pion/turn/v4"

	"ovo/server/internal/icecreds"
)

type Config struct {
	Realm        string
	Secret       string
	UDPAddr      string
	TCPAddr      string
	RelayIPs     []string
	TurnPort     int
	RelayPortMin int
	RelayPortMax int
}

// Server 内嵌 STUN + TURN。同一 UDP 端口同时响应 RFC 5389 Binding 与 TURN 分配请求。
type Server struct {
	turn    *turn.Server
	udpAddr net.Addr
}

// listenSpec 描述一个待监听的套接字：network 区分 udp4/udp6，anyAddr 用于中继绑定。
type listenSpec struct {
	network string
	address string
	anyAddr string
	ipv6    bool
}

func Start(cfg Config) (*Server, error) {
	authHandler := func(username, realm string, srcAddr net.Addr) ([]byte, bool) {
		if !icecreds.ValidUsername(username) {
			slog.Warn("TURN 认证失败：凭证过期或格式非法", "username", username, "src", srcAddr)
			return nil, false
		}
		password := icecreds.PasswordFor(cfg.Secret, username)
		return turn.GenerateAuthKey(username, realm, password), true
	}

	relayIPs := parseRelayIPs(cfg.RelayIPs)
	if len(relayIPs) == 0 {
		return nil, fmt.Errorf("publicIp 中没有可用的 IPv4/IPv6 地址，无法启动 TURN 中继")
	}

	udpSpecs, err := expandListen(cfg.UDPAddr, "udp")
	if err != nil {
		return nil, err
	}
	tcpSpecs, err := expandListen(cfg.TCPAddr, "tcp")
	if err != nil {
		return nil, err
	}

	var (
		packetConfigs   []turn.PacketConnConfig
		listenerConfigs []turn.ListenerConfig
		openedConns     []net.PacketConn
		openedListeners []net.Listener
		udpAddr         net.Addr
	)

	for _, spec := range udpSpecs {
		relay := relayFor(relayIPs, spec.ipv6)
		if relay == nil {
			slog.Warn("跳过 TURN UDP 监听：缺少对应协议族的 publicIp", "network", spec.network, "addr", spec.address)
			continue
		}
		conn, err := net.ListenPacket(spec.network, spec.address)
		if err != nil {
			slog.Warn("TURN UDP 监听失败，尝试下一协议族", "addr", spec.address, "err", err)
			continue
		}
		openedConns = append(openedConns, conn)
		packetConfigs = append(packetConfigs, turn.PacketConnConfig{
			PacketConn:            conn,
			RelayAddressGenerator: relayGenerator(relay, spec.anyAddr, cfg.RelayPortMin, cfg.RelayPortMax),
		})
		if udpAddr == nil {
			udpAddr = conn.LocalAddr()
		}
	}
	if len(packetConfigs) == 0 {
		return nil, fmt.Errorf("TURN UDP 无可用监听地址（监听 %s）", cfg.UDPAddr)
	}

	for _, spec := range tcpSpecs {
		relay := relayFor(relayIPs, spec.ipv6)
		if relay == nil {
			slog.Warn("跳过 TURN TCP 监听：缺少对应协议族的 publicIp", "network", spec.network, "addr", spec.address)
			continue
		}
		listener, err := net.Listen(spec.network, spec.address)
		if err != nil {
			slog.Warn("TURN TCP 监听失败，仅提供 UDP", "addr", spec.address, "err", err)
			continue
		}
		openedListeners = append(openedListeners, listener)
		listenerConfigs = append(listenerConfigs, turn.ListenerConfig{
			Listener:              listener,
			RelayAddressGenerator: relayGenerator(relay, spec.anyAddr, cfg.RelayPortMin, cfg.RelayPortMax),
		})
	}

	srv, err := turn.NewServer(turn.ServerConfig{
		Realm:             cfg.Realm,
		AuthHandler:       authHandler,
		PacketConnConfigs: packetConfigs,
		ListenerConfigs:   listenerConfigs,
	})
	if err != nil {
		for _, conn := range openedConns {
			_ = conn.Close()
		}
		for _, listener := range openedListeners {
			_ = listener.Close()
		}
		return nil, fmt.Errorf("启动 TURN 服务: %w", err)
	}

	port := strconv.Itoa(cfg.TurnPort)
	advertised := make([]string, 0, len(relayIPs))
	for _, ip := range relayIPs {
		advertised = append(advertised, net.JoinHostPort(ip.String(), port))
	}
	relayPorts := "unlimited"
	if cfg.RelayPortMin > 0 && cfg.RelayPortMax > 0 {
		relayPorts = strconv.Itoa(cfg.RelayPortMin) + "-" + strconv.Itoa(cfg.RelayPortMax)
	}
	slog.Info("STUN/TURN 已启动",
		"udp", cfg.UDPAddr,
		"tcp", cfg.TCPAddr,
		"relay", strings.Join(advertised, ","),
		"relayPorts", relayPorts,
	)
	return &Server{turn: srv, udpAddr: udpAddr}, nil
}

// UDPAddr 返回实际的 UDP 监听地址（测试或动态端口时使用）。
func (s *Server) UDPAddr() net.Addr { return s.udpAddr }

func (s *Server) Close() error {
	if s == nil || s.turn == nil {
		return nil
	}
	return s.turn.Close()
}

// parseRelayIPs 解析 publicIp 列表，去掉方括号并校验合法性。
func parseRelayIPs(values []string) []net.IP {
	seen := make(map[string]bool)
	var out []net.IP
	for _, raw := range values {
		item := strings.TrimSpace(raw)
		item = strings.TrimPrefix(item, "[")
		item = strings.TrimSuffix(item, "]")
		if item == "" {
			continue
		}
		ip := net.ParseIP(item)
		if ip == nil {
			slog.Warn("忽略非法的 publicIp", "value", raw)
			continue
		}
		if !seen[ip.String()] {
			seen[ip.String()] = true
			out = append(out, ip)
		}
	}
	return out
}

// relayFor 按协议族挑选中继地址。
func relayFor(ips []net.IP, ipv6 bool) net.IP {
	for _, ip := range ips {
		if (ip.To4() == nil) == ipv6 {
			return ip
		}
	}
	return nil
}

// expandListen 把监听地址展开为双栈：通配地址监听 IPv4 与 IPv6 两个套接字；
// 指定具体地址时只监听对应协议族。
func expandListen(addr, proto string) ([]listenSpec, error) {
	host, port, err := net.SplitHostPort(addr)
	if err != nil {
		return nil, fmt.Errorf("非法 %s 监听地址 %q: %w", proto, addr, err)
	}
	if port == "" {
		return nil, fmt.Errorf("非法 %s 监听地址 %q: 缺少端口", proto, addr)
	}

	if host == "" || host == "0.0.0.0" || host == "::" || host == "[::]" {
		return []listenSpec{
			{network: proto + "4", address: "0.0.0.0:" + port, anyAddr: "0.0.0.0"},
			{network: proto + "6", address: "[::]:" + port, anyAddr: "::", ipv6: true},
		}, nil
	}

	ip := net.ParseIP(host)
	if ip == nil {
		// 主机名等交给系统解析；中继地址仍用通配绑定。
		return []listenSpec{{network: proto, address: addr, anyAddr: "0.0.0.0"}}, nil
	}
	if ip.To4() != nil {
		return []listenSpec{{network: proto + "4", address: addr, anyAddr: "0.0.0.0"}}, nil
	}
	return []listenSpec{{
		network: proto + "6",
		address: "[" + ip.String() + "]:" + port,
		anyAddr: "::",
		ipv6:    true,
	}}, nil
}
