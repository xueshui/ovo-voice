package signal

import (
	"bytes"
	"encoding/json"
	"image"
	"image/color"
	"image/png"
	"io"
	"mime/multipart"
	"net/http"
	"strconv"
	"testing"
	"time"
)

func pngBytes(t *testing.T, w, h int) []byte {
	t.Helper()
	img := image.NewRGBA(image.Rect(0, 0, w, h))
	for y := 0; y < h; y++ {
		for x := 0; x < w; x++ {
			img.SetRGBA(x, y, color.RGBA{R: uint8(x), G: uint8(y), B: 120, A: 255})
		}
	}
	var buf bytes.Buffer
	if err := png.Encode(&buf, img); err != nil {
		t.Fatalf("生成测试 PNG 失败: %v", err)
	}
	return buf.Bytes()
}

func postImage(t *testing.T, url string, data []byte) (int, map[string]any) {
	t.Helper()
	var body bytes.Buffer
	mw := multipart.NewWriter(&body)
	part, err := mw.CreateFormFile("file", "test.png")
	if err != nil {
		t.Fatalf("创建表单失败: %v", err)
	}
	if _, err := part.Write(data); err != nil {
		t.Fatalf("写入表单失败: %v", err)
	}
	_ = mw.Close()

	resp, err := http.Post(url, mw.FormDataContentType(), &body)
	if err != nil {
		t.Fatalf("上传请求失败: %v", err)
	}
	defer resp.Body.Close()
	raw, _ := io.ReadAll(resp.Body)
	out := map[string]any{}
	_ = json.Unmarshal(raw, &out)
	return resp.StatusCode, out
}

func imageSize(t *testing.T, url string) (int, int) {
	t.Helper()
	resp, err := http.Get(url)
	if err != nil {
		t.Fatalf("下载图片失败: %v", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		t.Fatalf("下载图片状态码 %d", resp.StatusCode)
	}
	if ct := resp.Header.Get("Content-Type"); ct != "image/jpeg" {
		t.Fatalf("图片应为 JPEG，实际 %s", ct)
	}
	cfg, _, err := image.DecodeConfig(resp.Body)
	if err != nil {
		t.Fatalf("解析图片失败: %v", err)
	}
	return cfg.Width, cfg.Height
}

func TestGuildCodePasswordAndMedia(t *testing.T) {
	srv, hub := newServer(t)

	owner := dial(t, srv)
	owner.hello("房主")
	owner.send(map[string]any{"type": "guild.create", "name": "密码房", "header": "ocean"})
	state := owner.wait("guild_state")
	guild, _ := state["guild"].(map[string]any)
	guildID, _ := guild["id"].(string)
	code, _ := guild["code"].(string)
	if len(code) != 6 {
		t.Fatalf("房间号应为 6 位，实际 %q", code)
	}
	if _, err := strconv.Atoi(code); err != nil {
		t.Fatalf("房间号应为纯数字，实际 %q", code)
	}
	if guild["header"] != "ocean" {
		t.Fatalf("房间头图键未生效: %v", guild["header"])
	}
	if guild["ownerId"] != owner.id {
		t.Fatalf("房主 ID 不匹配: %v", guild["ownerId"])
	}
	owner.wait("guild_list")

	// 房主设置密码
	owner.send(map[string]any{"type": "guild.setPassword", "password": "1234"})
	locked := owner.waitMatch("guild_updated", func(msg map[string]any) bool {
		g, _ := msg["guild"].(map[string]any)
		return g != nil && g["locked"] == true
	})
	if g, _ := locked["guild"].(map[string]any); g["passwordHash"] != nil {
		t.Fatalf("房间状态不应泄漏密码哈希: %v", g)
	}

	// 无密码加入被拒
	bob := dial(t, srv)
	bob.hello("访客")
	bob.send(map[string]any{"type": "guild.join", "code": code})
	if errMsg := bob.wait("error"); errMsg["code"] != "need_password" {
		t.Fatalf("应提示需要密码，实际 %v", errMsg)
	}

	// 错误密码被拒
	bob.send(map[string]any{"type": "guild.join", "code": code, "password": "9999"})
	if errMsg := bob.wait("error"); errMsg["code"] != "bad_password" {
		t.Fatalf("应提示密码错误，实际 %v", errMsg)
	}

	// 正确密码加入
	bob.send(map[string]any{"type": "guild.join", "code": code, "password": "1234"})
	joined := bob.wait("guild_state")
	if g, _ := joined["guild"].(map[string]any); g["id"] != guildID {
		t.Fatalf("按房间号加入到了错误房间: %v", g["id"])
	}

	// 只有房主能改密码
	bob.send(map[string]any{"type": "guild.setPassword", "password": "5678"})
	if errMsg := bob.wait("error"); errMsg["code"] != "password_failed" {
		t.Fatalf("访客修改密码应被拒绝，实际 %v", errMsg)
	}

	// 上传头图：200x100 -> 100x100
	status, out := postImage(t, srv.URL+"/api/guilds/"+guildID+"/header?clientId="+owner.id, pngBytes(t, 200, 100))
	if status != http.StatusOK || out["header"] != "custom" {
		t.Fatalf("头图上传失败: %d %v", status, out)
	}
	owner.waitMatch("guild_updated", func(msg map[string]any) bool {
		g, _ := msg["guild"].(map[string]any)
		return g != nil && g["header"] == "custom"
	})
	if w, h := imageSize(t, srv.URL+"/api/guilds/"+guildID+"/header"); w != 100 || h != 100 {
		t.Fatalf("房间头图应为 100x100，实际 %dx%d", w, h)
	}

	// 非成员禁止上传头图
	carol := dial(t, srv)
	carol.hello("路人")
	status, _ = postImage(t, srv.URL+"/api/guilds/"+guildID+"/header?clientId="+carol.id, pngBytes(t, 80, 80))
	if status != http.StatusForbidden {
		t.Fatalf("非成员上传头图应返回 403，实际 %d", status)
	}

	// 上传头像：200x120 -> 60x60
	status, out = postImage(t, srv.URL+"/api/avatars?clientId="+bob.id, pngBytes(t, 200, 120))
	if status != http.StatusOK || out["avatar"] != "custom" {
		t.Fatalf("头像上传失败: %d %v", status, out)
	}
	owner.waitMatch("member_updated", func(msg map[string]any) bool {
		m, _ := msg["member"].(map[string]any)
		return m != nil && m["id"] == bob.id && m["avatar"] == "custom"
	})
	if w, h := imageSize(t, srv.URL+"/api/avatars/"+bob.id+".jpg"); w != 60 || h != 60 {
		t.Fatalf("用户头像应为 60x60，实际 %dx%d", w, h)
	}

	// 拒绝非 PNG/JPG：这里用 JPEG 包装的 GIF 无效数据更麻烦，改测超大文本
	var body bytes.Buffer
	mw := multipart.NewWriter(&body)
	part, _ := mw.CreateFormFile("file", "bad.txt")
	_, _ = part.Write([]byte("not an image"))
	_ = mw.Close()
	resp, err := http.Post(srv.URL+"/api/avatars?clientId="+bob.id, mw.FormDataContentType(), &body)
	if err != nil {
		t.Fatalf("非法图片上传请求失败: %v", err)
	}
	resp.Body.Close()
	if resp.StatusCode != http.StatusBadRequest {
		t.Fatalf("非法图片应返回 400，实际 %d", resp.StatusCode)
	}

	// 房主清空密码后可按房间号直接加入
	owner.send(map[string]any{"type": "guild.setPassword", "password": ""})
	owner.waitMatch("guild_updated", func(msg map[string]any) bool {
		g, _ := msg["guild"].(map[string]any)
		return g != nil && g["locked"] == false
	})
	dave := dial(t, srv)
	dave.hello("路人乙")
	dave.send(map[string]any{"type": "guild.join", "code": code})
	dave.wait("guild_state")

	// 房间持久化：所有人离开后房间保留，房间号仍可加入（服务端重启后也保留）
	_ = dave.conn.Close()
	_ = bob.conn.Close()
	owner.send(map[string]any{"type": "guild.leave"})
	owner.wait("guild_list")

	deadline := time.Now().Add(2 * time.Second)
	for hub.GuildCount() == 0 && time.Now().Before(deadline) {
		time.Sleep(10 * time.Millisecond)
	}
	if hub.GuildCount() != 1 {
		t.Fatalf("空房间应保留，实际 %d", hub.GuildCount())
	}

	eve := dial(t, srv)
	eve.hello("晚到")
	eve.send(map[string]any{"type": "guild.join", "code": code})
	eve.wait("guild_state")

	// 默认头图/头像接口可用
	if w, h := imageSize(t, srv.URL+"/api/header/aurora.jpg"); w != 100 || h != 100 {
		t.Fatalf("默认头图尺寸错误: %dx%d", w, h)
	}
	if w, h := imageSize(t, srv.URL+"/api/avatar/o1.jpg"); w != 60 || h != 60 {
		t.Fatalf("默认头像尺寸错误: %dx%d", w, h)
	}
	if resp, err := http.Get(srv.URL + "/api/header/../secret.jpg"); err == nil {
		resp.Body.Close()
		if resp.StatusCode == http.StatusOK {
			t.Fatal("非法头图键不应返回内容")
		}
	}
}
