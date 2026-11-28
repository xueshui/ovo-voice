package signal

import (
	"encoding/json"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

type wsClient struct {
	t       *testing.T
	conn    *websocket.Conn
	inbox   chan map[string]any
	pending []map[string]any
	id      string
}

func newServer(t *testing.T) (*httptest.Server, *Hub) {
	t.Helper()
	hub := NewHub(16, 8)
	api := NewServer(ServerConfig{
		Hub:       hub,
		Secret:    "test-secret",
		Realm:     "ovo",
		PublicIPs: []string{"127.0.0.1"},
		TurnPort:  3478,
		CredTTL:   time.Minute,
		HeaderDir: t.TempDir(),
		AvatarDir: t.TempDir(),
	})
	srv := httptest.NewServer(api.Routes())
	t.Cleanup(srv.Close)
	return srv, hub
}

func dial(t *testing.T, srv *httptest.Server) *wsClient {
	t.Helper()
	url := "ws" + strings.TrimPrefix(srv.URL, "http") + "/ws"
	conn, _, err := websocket.DefaultDialer.Dial(url, nil)
	if err != nil {
		t.Fatalf("连接 WebSocket 失败: %v", err)
	}
	c := &wsClient{t: t, conn: conn, inbox: make(chan map[string]any, 128)}
	t.Cleanup(func() { _ = conn.Close() })

	go func() {
		for {
			_, raw, err := conn.ReadMessage()
			if err != nil {
				close(c.inbox)
				return
			}
			var msg map[string]any
			if err := json.Unmarshal(raw, &msg); err != nil {
				continue
			}
			c.inbox <- msg
		}
	}()

	welcome := c.wait("welcome")
	c.id, _ = welcome["id"].(string)
	if c.id == "" {
		t.Fatal("welcome 缺少 id")
	}
	return c
}

func (c *wsClient) send(payload map[string]any) {
	c.t.Helper()
	if err := c.conn.WriteJSON(payload); err != nil {
		c.t.Fatalf("发送失败: %v", err)
	}
}

// wait 等待指定类型的消息；不匹配的消息暂存，供后续断言复用。
func (c *wsClient) wait(kind string) map[string]any {
	return c.waitMatch(kind, nil)
}

func (c *wsClient) waitMatch(kind string, match func(map[string]any) bool) map[string]any {
	c.t.Helper()
	for i, msg := range c.pending {
		if msg["type"] == kind && (match == nil || match(msg)) {
			c.pending = append(c.pending[:i], c.pending[i+1:]...)
			return msg
		}
	}

	timeout := time.After(3 * time.Second)
	for {
		select {
		case msg, ok := <-c.inbox:
			if !ok {
				c.t.Fatalf("连接已关闭，仍未收到 %q", kind)
			}
			if msg["type"] == kind && (match == nil || match(msg)) {
				return msg
			}
			c.pending = append(c.pending, msg)
		case <-timeout:
			c.t.Fatalf("等待 %q 超时，已缓存 %d 条消息", kind, len(c.pending))
		}
	}
}

func (c *wsClient) hello(name string) {
	c.t.Helper()
	c.send(map[string]any{"type": "hello", "name": name})
	msg := c.wait("welcome")
	if msg["name"] != name {
		c.t.Fatalf("昵称未生效: %v", msg["name"])
	}
}

func guildOf(t *testing.T, msg map[string]any) (guildID, channelID string) {
	t.Helper()
	guild, ok := msg["guild"].(map[string]any)
	if !ok {
		t.Fatalf("缺少 guild 字段: %v", msg)
	}
	guildID, _ = guild["id"].(string)
	channels, _ := guild["channels"].([]any)
	if len(channels) == 0 {
		t.Fatal("房间缺少默认频道")
	}
	first, _ := channels[0].(map[string]any)
	channelID, _ = first["id"].(string)
	return guildID, channelID
}

func TestGuildChannelPresence(t *testing.T) {
	srv, hub := newServer(t)

	alice := dial(t, srv)
	alice.hello("Alice")
	alice.send(map[string]any{"type": "guild.create", "name": "开黑房"})
	state := alice.wait("guild_state")
	guildID, channelID := guildOf(t, state)
	alice.wait("guild_list")

	bob := dial(t, srv)
	bob.hello("Bob")
	bob.send(map[string]any{"type": "guild.join", "guildId": guildID})
	joined := bob.wait("guild_state")
	if members, _ := joined["guild"].(map[string]any)["members"].([]any); len(members) != 2 {
		t.Fatalf("加入后应有 2 名成员，实际 %d", len(members))
	}
	alice.wait("guild_member_joined")

	alice.send(map[string]any{"type": "channel.join", "channelId": channelID})
	alice.wait("channel_state")

	bob.send(map[string]any{"type": "channel.join", "channelId": channelID})
	bob.wait("channel_state")
	joinedEvent := alice.wait("channel_member_joined")
	if member, _ := joinedEvent["member"].(map[string]any); member["id"] != bob.id {
		t.Fatalf("加入事件成员不匹配: %v", member)
	}

	// 静音状态同步
	alice.send(map[string]any{"type": "state", "muted": true})
	updated := bob.waitMatch("member_updated", func(msg map[string]any) bool {
		member, _ := msg["member"].(map[string]any)
		return member != nil && member["muted"] == true
	})
	if member, _ := updated["member"].(map[string]any); member["id"] != alice.id {
		t.Fatalf("静音状态成员不匹配: %v", member)
	}

	// 信令仅在同频道内转发
	bob.send(map[string]any{"type": "signal", "to": alice.id, "data": map[string]any{"kind": "offer"}})
	sig := alice.wait("signal")
	if sig["from"] != bob.id {
		t.Fatalf("信令来源不匹配: %v", sig["from"])
	}

	// 频道数量硬约束：默认 1 个，最多再加 5 个
	for i := 0; i < 5; i++ {
		alice.send(map[string]any{"type": "guild.addChannel", "name": "频道"})
		alice.wait("guild_updated")
	}
	alice.send(map[string]any{"type": "guild.addChannel", "name": "溢出"})
	if errMsg := alice.wait("error"); errMsg["code"] != "channel_add_failed" {
		t.Fatalf("第 7 个频道应被拒绝，实际: %v", errMsg)
	}

	// 断线清理
	_ = bob.conn.Close()
	left := alice.wait("guild_member_left")
	if left["id"] != bob.id {
		t.Fatalf("离线事件成员不匹配: %v", left)
	}

	deadline := time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) {
		if hub.MemberCount() == 1 {
			return
		}
		time.Sleep(20 * time.Millisecond)
	}
	t.Fatalf("断线后成员未清理，剩余 %d", hub.MemberCount())
}

func TestSignalRequiresSameChannel(t *testing.T) {
	srv, _ := newServer(t)

	alice := dial(t, srv)
	alice.hello("Alice")
	alice.send(map[string]any{"type": "guild.create", "name": "房间"})
	state := alice.wait("guild_state")
	guildID, channelID := guildOf(t, state)
	alice.send(map[string]any{"type": "channel.join", "channelId": channelID})
	alice.wait("channel_state")

	bob := dial(t, srv)
	bob.hello("Bob")
	bob.send(map[string]any{"type": "guild.join", "guildId": guildID})
	bob.wait("guild_state")

	// Bob 尚未进频道，Alice 向他发信令应被拒绝
	alice.send(map[string]any{"type": "signal", "to": bob.id, "data": map[string]any{"kind": "offer"}})
	errMsg := alice.wait("error")
	if errMsg["code"] != "target_unavailable" {
		t.Fatalf("应拒绝跨频道信令，实际: %v", errMsg)
	}
}

// 双栈 publicIp 应同时下发 IPv4 与带方括号的 IPv6 ICE 地址。
func TestIceServersIPv4AndIPv6(t *testing.T) {
	api := NewServer(ServerConfig{
		Hub:       NewHub(4, 4),
		Secret:    "test-secret",
		Realm:     "ovo",
		PublicIPs: []string{"203.0.113.10", "2001:db8::1"},
		TurnPort:  3478,
		HeaderDir: t.TempDir(),
		AvatarDir: t.TempDir(),
	})

	servers := api.iceServers("u1")
	var urls []string
	for _, server := range servers {
		urls = append(urls, server.URLs...)
	}
	joined := strings.Join(urls, " ")
	for _, want := range []string{
		"stun:203.0.113.10:3478",
		"stun:[2001:db8::1]:3478",
		"turn:[2001:db8::1]:3478?transport=udp",
		"turn:[2001:db8::1]:3478?transport=tcp",
	} {
		if !strings.Contains(joined, want) {
			t.Fatalf("ICE 地址缺少 %s，实际: %s", want, joined)
		}
	}
}
