package turnserver

import (
	"net"
	"strings"
	"testing"
	"time"

	"github.com/pion/stun/v3"
)

// 验证内嵌服务在 TURN 端口上同时响应 STUN Binding 请求。
func TestStunBinding(t *testing.T) {
	srv, err := Start(Config{
		Realm:    "ovo",
		Secret:   "test-secret",
		UDPAddr:  "127.0.0.1:0",
		TCPAddr:  "127.0.0.1:0",
		RelayIPs: []string{"127.0.0.1"},
		TurnPort: 3478,
	})
	if err != nil {
		t.Fatalf("启动 STUN/TURN 失败: %v", err)
	}
	t.Cleanup(func() { _ = srv.Close() })

	client, err := stun.Dial("udp4", srv.UDPAddr().String())
	if err != nil {
		t.Fatalf("连接 STUN 失败: %v", err)
	}
	t.Cleanup(func() { _ = client.Close() })

	result := make(chan string, 1)
	go func() {
		err := client.Do(stun.MustBuild(stun.TransactionID, stun.BindingRequest), func(event stun.Event) {
			if event.Error != nil {
				result <- "ERR " + event.Error.Error()
				return
			}
			var mapped stun.XORMappedAddress
			if err := mapped.GetFrom(event.Message); err != nil {
				result <- "ERR 缺少 XOR-MAPPED-ADDRESS"
				return
			}
			result <- mapped.String()
		})
		if err != nil {
			result <- "ERR " + err.Error()
		}
	}()

	select {
	case got := <-result:
		if strings.HasPrefix(got, "ERR") {
			t.Fatalf("STUN 响应异常: %s", got)
		}
		if !strings.Contains(got, "127.0.0.1") {
			t.Fatalf("映射地址异常: %s", got)
		}
	case <-time.After(3 * time.Second):
		t.Fatal("STUN Binding 响应超时")
	}
}

// 通配监听地址应展开为 IPv4 + IPv6 两个套接字。
func TestExpandListenDualStack(t *testing.T) {
	specs, err := expandListen("0.0.0.0:3478", "udp")
	if err != nil {
		t.Fatalf("展开监听地址失败: %v", err)
	}
	if len(specs) != 2 {
		t.Fatalf("应展开为双栈，实际 %d 个: %+v", len(specs), specs)
	}
	if specs[0].network != "udp4" || specs[0].address != "0.0.0.0:3478" {
		t.Fatalf("IPv4 监听异常: %+v", specs[0])
	}
	if specs[1].network != "udp6" || specs[1].address != "[::]:3478" || !specs[1].ipv6 || specs[1].anyAddr != "::" {
		t.Fatalf("IPv6 监听异常: %+v", specs[1])
	}

	specs, err = expandListen("[2001:db8::1]:3478", "tcp")
	if err != nil {
		t.Fatalf("展开 IPv6 监听地址失败: %v", err)
	}
	if len(specs) != 1 || specs[0].network != "tcp6" || specs[0].address != "[2001:db8::1]:3478" {
		t.Fatalf("指定 IPv6 地址监听异常: %+v", specs)
	}
}

// publicIp 支持 IPv6、方括号写法与去重，并能按协议族挑选中继地址。
func TestParseRelayIPs(t *testing.T) {
	ips := parseRelayIPs([]string{"203.0.113.10", "[2001:db8::1]", "2001:db8::1", "not-an-ip"})
	if len(ips) != 2 {
		t.Fatalf("应解析出 2 个地址，实际 %d: %v", len(ips), ips)
	}
	if ips[0].String() != "203.0.113.10" || ips[1].String() != "2001:db8::1" {
		t.Fatalf("地址解析异常: %v", ips)
	}
	if relayFor(ips, false) == nil || relayFor(ips, true) == nil {
		t.Fatalf("应按协议族找到中继地址: %v", ips)
	}
}

// 中继端口只在配置范围内分配，范围耗尽时返回明确错误。
func TestPortRangeRelayExhaustion(t *testing.T) {
	probe, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("探测空闲端口失败: %v", err)
	}
	freePort := probe.LocalAddr().(*net.UDPAddr).Port
	_ = probe.Close()

	gen := newPortRangeRelay(net.ParseIP("127.0.0.1"), "127.0.0.1", uint16(freePort), uint16(freePort))
	if err := gen.Validate(); err != nil {
		t.Fatalf("端口范围生成器校验失败: %v", err)
	}

	conn, addr, err := gen.AllocatePacketConn("udp4", 0)
	if err != nil {
		t.Fatalf("范围内分配失败: %v", err)
	}
	defer conn.Close()
	if got := addr.(*net.UDPAddr).Port; got != freePort {
		t.Fatalf("分配端口 %d 不在范围 %d 内", got, freePort)
	}

	if _, _, err := gen.AllocatePacketConn("udp4", 0); err == nil ||
		!strings.Contains(err.Error(), "已耗尽") {
		t.Fatalf("范围耗尽应返回明确错误，实际: %v", err)
	}

	if _, _, err := gen.AllocatePacketConn("udp4", freePort+1); err == nil ||
		!strings.Contains(err.Error(), "不在允许范围") {
		t.Fatalf("越界端口请求应被拒绝，实际: %v", err)
	}
}
