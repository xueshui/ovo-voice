package admin

import (
	"io"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"

	"golang.org/x/crypto/bcrypt"

	"ovo/server/internal/signal"
)

func newAdminServer(t *testing.T) (*Server, *httptest.Server) {
	t.Helper()
	s, err := New(t.TempDir(), signal.NewHub(8, 8), true, DefaultUsername, DefaultPath, "")
	if err != nil {
		t.Fatalf("初始化管理后台失败: %v", err)
	}
	srv := httptest.NewServer(s.Handler())
	t.Cleanup(srv.Close)
	return s, srv
}

func newClient(t *testing.T) *http.Client {
	t.Helper()
	jar, err := cookiejar.New(nil)
	if err != nil {
		t.Fatalf("创建 cookie jar 失败: %v", err)
	}
	return &http.Client{
		Jar: jar,
		CheckRedirect: func(req *http.Request, via []*http.Request) error {
			return http.ErrUseLastResponse
		},
	}
}

func postForm(t *testing.T, client *http.Client, endpoint string, form url.Values) *http.Response {
	t.Helper()
	resp, err := client.PostForm(endpoint, form)
	if err != nil {
		t.Fatalf("POST %s 失败: %v", endpoint, err)
	}
	return resp
}

func readBody(t *testing.T, resp *http.Response) string {
	t.Helper()
	defer resp.Body.Close()
	raw, err := io.ReadAll(resp.Body)
	if err != nil {
		t.Fatalf("读取响应失败: %v", err)
	}
	return string(raw)
}

func TestAdminLoginAndChangePassword(t *testing.T) {
	_, srv := newAdminServer(t)
	client := newClient(t)

	resp, err := client.Get(srv.URL + "/admin/")
	if err != nil {
		t.Fatalf("访问后台失败: %v", err)
	}
	if resp.StatusCode != http.StatusFound || resp.Header.Get("Location") != "/admin/login" {
		t.Fatalf("未登录应跳转登录页，实际 %d %s", resp.StatusCode, resp.Header.Get("Location"))
	}
	resp.Body.Close()

	bad := postForm(t, client, srv.URL+"/admin/login", url.Values{
		"username": {DefaultUsername}, "password": {"wrong-password"},
	})
	if body := readBody(t, bad); !strings.Contains(body, "账号或密码不正确") {
		t.Fatal("错误密码应返回提示")
	}

	ok := postForm(t, client, srv.URL+"/admin/login", url.Values{
		"username": {DefaultUsername}, "password": {DefaultPassword},
	})
	if ok.StatusCode != http.StatusFound {
		t.Fatalf("默认账号应能登录，实际 %d", ok.StatusCode)
	}
	ok.Body.Close()

	dashboard, err := client.Get(srv.URL + "/admin/")
	if err != nil || dashboard.StatusCode != http.StatusOK {
		t.Fatalf("登录后应能访问概览页: %v", err)
	}
	if body := readBody(t, dashboard); !strings.Contains(body, "运行概览") {
		t.Fatal("概览页内容缺失")
	}

	wrongOld := postForm(t, client, srv.URL+"/admin/password", url.Values{
		"oldPassword": {"nope"}, "newPassword": {"NewPass12345"}, "confirmPassword": {"NewPass12345"},
	})
	if body := readBody(t, wrongOld); !strings.Contains(body, "原密码不正确") {
		t.Fatal("原密码错误应被拒绝")
	}

	short := postForm(t, client, srv.URL+"/admin/password", url.Values{
		"oldPassword": {DefaultPassword}, "newPassword": {"123"}, "confirmPassword": {"123"},
	})
	if body := readBody(t, short); !strings.Contains(body, "至少 8 位") {
		t.Fatal("过短密码应被拒绝")
	}

	changed := postForm(t, client, srv.URL+"/admin/password", url.Values{
		"oldPassword": {DefaultPassword}, "newPassword": {"NewPass12345"}, "confirmPassword": {"NewPass12345"},
	})
	if body := readBody(t, changed); !strings.Contains(body, "密码已更新") {
		t.Fatal("修改密码应成功")
	}
}

func TestAdminPasswordPersists(t *testing.T) {
	dir := t.TempDir()
	hub := signal.NewHub(8, 8)

	first, err := New(dir, hub, true, DefaultUsername, DefaultPath, "")
	if err != nil {
		t.Fatalf("初始化失败: %v", err)
	}
	first.mu.Lock()
	first.creds.PasswordHash = mustHash(t, "PersistedPass1")
	err = first.persistLocked()
	first.mu.Unlock()
	if err != nil {
		t.Fatalf("保存密码失败: %v", err)
	}

	second, err := New(dir, hub, true, DefaultUsername, DefaultPath, "")
	if err != nil {
		t.Fatalf("重新加载失败: %v", err)
	}
	second.mu.Lock()
	defer second.mu.Unlock()
	if second.creds.PasswordHash != first.creds.PasswordHash {
		t.Fatal("重启后密码哈希未保留")
	}
}

func mustHash(t *testing.T, plain string) string {
	t.Helper()
	hash, err := bcrypt.GenerateFromPassword([]byte(plain), bcrypt.MinCost)
	if err != nil {
		t.Fatalf("生成哈希失败: %v", err)
	}
	return string(hash)
}

func TestAdminPathChange(t *testing.T) {
	_, srv := newAdminServer(t)
	client := newClient(t)

	postForm(t, client, srv.URL+"/admin/login", url.Values{
		"username": {DefaultUsername},
		"password": {DefaultPassword},
	})

	// 非法路由（与内置接口冲突）应被拒绝
	bad := postForm(t, client, srv.URL+"/admin/path", url.Values{"path": {"/ws"}})
	if bad.StatusCode != http.StatusBadRequest {
		t.Fatalf("非法路由应返回 400，实际 %d", bad.StatusCode)
	}

	// 修改路由后跳到新地址
	changed := postForm(t, client, srv.URL+"/admin/path", url.Values{"path": {"ovo-panel"}})
	if changed.StatusCode != http.StatusFound || changed.Header.Get("Location") != "/ovo-panel/" {
		t.Fatalf("修改路由未跳转：%d %q", changed.StatusCode, changed.Header.Get("Location"))
	}

	// 旧地址不再可用
	old, err := client.Get(srv.URL + "/admin/")
	if err != nil {
		t.Fatalf("访问旧地址失败: %v", err)
	}
	if old.StatusCode != http.StatusNotFound {
		t.Fatalf("旧地址应 404，实际 %d", old.StatusCode)
	}

	// 新地址可正常访问
	fresh, err := client.Get(srv.URL + "/ovo-panel/")
	if err != nil {
		t.Fatalf("访问新地址失败: %v", err)
	}
	if fresh.StatusCode != http.StatusOK {
		t.Fatalf("新地址应可访问，实际 %d", fresh.StatusCode)
	}
}
