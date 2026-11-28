package signal

import (
	"bytes"
	"image"
	"image/color"
	"image/jpeg"
	"mime/multipart"
	"net/http"
	"testing"
)

func testJPEG(t *testing.T) []byte {
	t.Helper()
	img := image.NewRGBA(image.Rect(0, 0, 24, 24))
	for y := 0; y < 24; y++ {
		for x := 0; x < 24; x++ {
			img.Set(x, y, color.RGBA{R: 200, G: 120, B: 40, A: 255})
		}
	}
	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, img, nil); err != nil {
		t.Fatalf("生成测试图片失败: %v", err)
	}
	return buf.Bytes()
}

func postTestImage(t *testing.T, url string, data []byte) int {
	t.Helper()
	var body bytes.Buffer
	writer := multipart.NewWriter(&body)
	part, err := writer.CreateFormFile("file", "upload.jpg")
	if err != nil {
		t.Fatalf("构造表单失败: %v", err)
	}
	if _, err := part.Write(data); err != nil {
		t.Fatalf("写入图片失败: %v", err)
	}
	if err := writer.Close(); err != nil {
		t.Fatalf("关闭表单失败: %v", err)
	}
	req, err := http.NewRequest(http.MethodPost, url, &body)
	if err != nil {
		t.Fatalf("构造请求失败: %v", err)
	}
	req.Header.Set("Content-Type", writer.FormDataContentType())
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatalf("上传请求失败: %v", err)
	}
	defer resp.Body.Close()
	return resp.StatusCode
}

// TestKickMemberPermissions 回归：房主可踢人，非房主被拒绝；被踢者收到 guild_kicked 且房间列表移除该房间。
func TestKickMemberPermissions(t *testing.T) {
	srv, _ := newServer(t)

	owner := dial(t, srv)
	owner.send(map[string]any{"type": "auth.register", "username": "kick_owner", "password": "secret123", "name": "房主"})
	owner.wait("auth_ok")
	owner.wait("my_guilds")
	owner.send(map[string]any{"type": "guild.create", "name": "踢人测试房", "header": "aurora"})
	state := owner.wait("guild_state")
	guild, _ := state["guild"].(map[string]any)
	guildID, _ := guild["id"].(string)
	code, _ := guild["code"].(string)

	guest := dial(t, srv)
	guest.send(map[string]any{"type": "auth.register", "username": "kick_guest", "password": "secret123", "name": "成员"})
	guest.wait("auth_ok")
	guest.wait("my_guilds")
	guest.send(map[string]any{"type": "guild.join", "code": code})
	guest.wait("guild_state")

	// 非房主新建频道：服务端必须拒绝
	guest.send(map[string]any{"type": "guild.addChannel", "name": "越权频道"})
	if errMsg := guest.wait("error"); errMsg["code"] != "not_owner" {
		t.Fatalf("非房主新建频道应返回 not_owner，实际 %v", errMsg["code"])
	}
	// 房主新建频道：成功并广播 guild_updated
	owner.send(map[string]any{"type": "guild.addChannel", "name": "房主频道"})
	owner.wait("guild_updated")

	// 非房主踢人：应被拒绝
	guest.send(map[string]any{"type": "guild.kick", "targetId": owner.id})
	if errMsg := guest.wait("error"); errMsg["code"] != "not_owner" {
		t.Fatalf("非房主踢人应返回 not_owner，实际 %v", errMsg["code"])
	}

	// 房主踢人：被踢者收到 guild_kicked，列表不再包含该房间
	owner.send(map[string]any{"type": "guild.kick", "targetId": guest.id})
	kicked := guest.wait("guild_kicked")
	if kicked["guildId"] != guildID {
		t.Fatalf("guild_kicked 房间 ID 应为 %s，实际 %v", guildID, kicked["guildId"])
	}
	owner.wait("guild_kicked_ok")
	after := guest.waitMatch("my_guilds", func(msg map[string]any) bool {
		list, _ := msg["guilds"].([]any)
		return len(list) == 0
	})
	if after == nil {
		t.Fatal("被踢后 my_guilds 应为空")
	}
}

// TestRemoveOwnRoom 回归：成员移除房间只影响自己的列表，房间本身仍在。
func TestRemoveOwnRoom(t *testing.T) {
	srv, _ := newServer(t)

	owner := dial(t, srv)
	owner.send(map[string]any{"type": "auth.register", "username": "rm_owner", "password": "secret123", "name": "房主"})
	owner.wait("auth_ok")
	owner.wait("my_guilds")
	owner.send(map[string]any{"type": "guild.create", "name": "移除测试房", "header": "aurora"})
	state := owner.wait("guild_state")
	guild, _ := state["guild"].(map[string]any)
	guildID, _ := guild["id"].(string)
	code, _ := guild["code"].(string)

	guest := dial(t, srv)
	guest.send(map[string]any{"type": "auth.register", "username": "rm_guest", "password": "secret123", "name": "成员"})
	guest.wait("auth_ok")
	guest.wait("my_guilds")
	guest.send(map[string]any{"type": "guild.join", "code": code})
	guest.wait("guild_state")

	guest.send(map[string]any{"type": "guild.remove", "guildId": guildID})
	removed := guest.wait("guild_removed")
	if removed["guildId"] != guildID {
		t.Fatalf("guild_removed 房间 ID 应为 %s，实际 %v", guildID, removed["guildId"])
	}
	empty := guest.waitMatch("my_guilds", func(msg map[string]any) bool {
		list, _ := msg["guilds"].([]any)
		return len(list) == 0
	})
	if empty == nil {
		t.Fatal("移除后自己的房间列表应为空")
	}

	// 房间未被解散：另一位用户仍可按房间号加入
	other := dial(t, srv)
	other.send(map[string]any{"type": "auth.register", "username": "rm_other", "password": "secret123", "name": "旁观者"})
	other.wait("auth_ok")
	other.wait("my_guilds")
	other.send(map[string]any{"type": "guild.join", "code": code})
	if joined := other.wait("guild_state"); joined == nil {
		t.Fatal("房间应仍然存在，可被其他用户加入")
	}
}

// TestUploadWithAccountID 回归：登录客户端上传时携带账号 ID，头图与头像都应成功并可回读。
func TestUploadWithAccountID(t *testing.T) {
	srv, _ := newServer(t)

	owner := dial(t, srv)
	owner.send(map[string]any{
		"type":     "auth.register",
		"username": "uploader",
		"password": "secret123",
		"name":     "上传者",
	})
	auth := owner.wait("auth_ok")
	user, _ := auth["user"].(map[string]any)
	accountID, _ := user["id"].(string)
	owner.wait("my_guilds")

	owner.send(map[string]any{"type": "guild.create", "name": "上传测试房", "header": "aurora"})
	state := owner.wait("guild_state")
	guild, _ := state["guild"].(map[string]any)
	guildID, _ := guild["id"].(string)

	img := testJPEG(t)
	if code := postTestImage(t, srv.URL+"/api/guilds/"+guildID+"/header?clientId="+accountID, img); code != http.StatusOK {
		t.Fatalf("账号 ID 上传头图应成功，实际 %d", code)
	}
	if code := postTestImage(t, srv.URL+"/api/avatars?clientId="+accountID, img); code != http.StatusOK {
		t.Fatalf("账号 ID 上传头像应成功，实际 %d", code)
	}
	resp, err := http.Get(srv.URL + "/api/avatars/" + accountID + ".jpg")
	if err != nil {
		t.Fatalf("读取头像失败: %v", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		t.Fatalf("按账号 ID 读取头像应成功，实际 %d", resp.StatusCode)
	}
}

// TestRegisterCreateGuildRelogin 回归：注册→创建房间→用令牌重新登录后，
// 账号的房间列表应包含创建的房间，lastGuildId 应指向该房间，ownerId 应为账号 ID。
func TestRegisterCreateGuildRelogin(t *testing.T) {
	srv, _ := newServer(t)

	owner := dial(t, srv)
	owner.send(map[string]any{
		"type":     "auth.register",
		"username": "owner_reg",
		"password": "secret123",
		"name":     "房主",
	})
	auth := owner.wait("auth_ok")
	token, _ := auth["token"].(string)
	if token == "" {
		t.Fatal("auth_ok 缺少 token")
	}
	user, _ := auth["user"].(map[string]any)
	accountID, _ := user["id"].(string)
	if accountID == "" {
		t.Fatal("auth_ok.user 缺少 id")
	}
	owner.wait("my_guilds")

	owner.send(map[string]any{"type": "guild.create", "name": "我的房间", "header": "aurora"})
	state := owner.wait("guild_state")
	guild, _ := state["guild"].(map[string]any)
	guildID, _ := guild["id"].(string)
	if guildID == "" {
		t.Fatal("guild_state 缺少房间 ID")
	}
	if got := guild["ownerId"]; got != accountID {
		t.Fatalf("创建者应记为账号房主: got %v want %s（连接 ID %s）", got, accountID, owner.id)
	}
	mine := owner.waitMatch("my_guilds", func(msg map[string]any) bool {
		list, _ := msg["guilds"].([]any)
		for _, item := range list {
			if g, ok := item.(map[string]any); ok && g["id"] == guildID {
				return true
			}
		}
		return false
	})
	if mine == nil {
		t.Fatal("创建后 my_guilds 应包含新房间")
	}

	_ = owner.conn.Close()

	// 用令牌重新登录（等价于下次启动自动登录）
	again := dial(t, srv)
	again.send(map[string]any{"type": "auth.token", "token": token})
	relogin := again.wait("auth_ok")
	if got, _ := relogin["lastGuildId"].(string); got != guildID {
		t.Fatalf("重新登录 lastGuildId 应为 %s，实际 %q", guildID, got)
	}
	list := again.wait("my_guilds")
	guilds, _ := list["guilds"].([]any)
	if len(guilds) == 0 {
		t.Fatal("重新登录 my_guilds 不应为空")
	}
	first, _ := guilds[0].(map[string]any)
	if first["id"] != guildID {
		t.Fatalf("my_guilds 首个房间应为 %s，实际 %v", guildID, first["id"])
	}
	if first["ownerId"] != accountID {
		t.Fatalf("my_guilds.ownerId 应为账号 ID %s，实际 %v", accountID, first["ownerId"])
	}
}
