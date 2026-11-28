package admin

import (
	"bytes"
	"crypto/rand"
	"embed"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"html/template"
	"log/slog"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"time"

	"golang.org/x/crypto/bcrypt"

	"ovo/server/internal/signal"
)

//go:embed templates/*.html
var templateFS embed.FS

const (
	DefaultUsername = "iqovocn"
	// 默认密码规则：默认用户名 + 123456
	DefaultPassword = DefaultUsername + "123456"

	cookieName      = "OVO_admin"
	sessionTTL      = 2 * time.Hour
	minPasswordLen  = 8
	maxLoginFailure = 5
	lockoutDuration = 60 * time.Second

	// DefaultPath 是管理页默认路由，可在 ovo.json 的 admin.path 中修改
	DefaultPath = "/admin"
)

type credentials struct {
	Username     string `json:"username"`
	PasswordHash string `json:"passwordHash"`
}

type failure struct {
	count int
	until time.Time
}

type Server struct {
	mu          sync.Mutex
	creds       credentials
	filePath    string
	sessions    map[string]time.Time
	failures    map[string]*failure
	tpl         map[string]*template.Template
	hub         *signal.Hub
	started     time.Time
	trustProxy  bool
	defaultUser string
	// path 是当前管理页路由前缀（如 /admin），可在管理页内修改
	path string
	// configPath 指向 ovo.json，修改路由后写回
	configPath string
}

func New(dataDir string, hub *signal.Hub, trustProxy bool, defaultUsername, adminPath, configPath string) (*Server, error) {
	if err := os.MkdirAll(dataDir, 0o750); err != nil {
		return nil, err
	}

	s := &Server{
		filePath:    filepath.Join(dataDir, "admin.json"),
		sessions:    make(map[string]time.Time),
		failures:    make(map[string]*failure),
		hub:         hub,
		started:     time.Now(),
		tpl:         parseTemplates(),
		trustProxy:  trustProxy,
		defaultUser: orDefault(defaultUsername, DefaultUsername),
		path:        NormalizePath(adminPath),
		configPath:  configPath,
	}
	if err := s.loadOrSeed(); err != nil {
		return nil, err
	}
	return s, nil
}

func parseTemplates() map[string]*template.Template {
	out := make(map[string]*template.Template, 3)
	for _, page := range []string{"login", "dashboard", "password"} {
		out[page] = template.Must(template.ParseFS(templateFS, "templates/layout.html", "templates/"+page+".html"))
	}
	return out
}

func (s *Server) loadOrSeed() error {
	raw, err := os.ReadFile(s.filePath)
	if err == nil {
		var c credentials
		if err := json.Unmarshal(raw, &c); err == nil && c.Username != "" && c.PasswordHash != "" {
			s.creds = c
			return nil
		}
		slog.Warn("管理员配置损坏，重置为默认账号", "path", s.filePath)
	} else if !errors.Is(err, os.ErrNotExist) {
		return err
	}

	password := s.defaultUser + "123456"
	hash, err := bcrypt.GenerateFromPassword([]byte(password), bcrypt.DefaultCost)
	if err != nil {
		return err
	}
	s.creds = credentials{Username: s.defaultUser, PasswordHash: string(hash)}
	if err := s.persistLocked(); err != nil {
		return err
	}
	slog.Warn("已生成默认管理员账号，请登录后台后立即修改密码", "username", s.defaultUser)
	return nil
}

func orDefault(value, fallback string) string {
	if strings.TrimSpace(value) == "" {
		return fallback
	}
	return value
}

func (s *Server) persistLocked() error {
	raw, err := json.MarshalIndent(s.creds, "", "  ")
	if err != nil {
		return err
	}
	tmp := s.filePath + ".tmp"
	if err := os.WriteFile(tmp, raw, 0o600); err != nil {
		return err
	}
	return os.Rename(tmp, s.filePath)
}

// NormalizePath 规整管理页路由：以 / 开头、无结尾斜杠、仅字母数字与 _-；
// 非法或与内置接口冲突时回退默认值。
func NormalizePath(raw string) string {
	value, err := ValidatePath(raw)
	if err != nil {
		return DefaultPath
	}
	return value
}

// ValidatePath 校验并规整管理页路由。
func ValidatePath(raw string) (string, error) {
	value := strings.TrimSpace(raw)
	if value == "" {
		return "", errors.New("路由地址不能为空")
	}
	if !strings.HasPrefix(value, "/") {
		value = "/" + value
	}
	value = strings.TrimRight(value, "/")
	if value == "" || value == "/" {
		return "", errors.New("不能使用根路径")
	}
	if len(value) > 64 {
		return "", errors.New("路由地址最长 64 个字符")
	}
	for _, r := range value {
		ok := r == '/' ||
			(r >= 'a' && r <= 'z') ||
			(r >= 'A' && r <= 'Z') ||
			(r >= '0' && r <= '9') ||
			r == '_' || r == '-'
		if !ok {
			return "", errors.New("只能包含字母、数字、- 和 _")
		}
	}
	lower := strings.ToLower(value)
	for _, reserved := range []string{"/ws", "/api", "/healthz", "/assets", "/favicon.ico"} {
		if lower == reserved || strings.HasPrefix(lower, reserved+"/") {
			return "", fmt.Errorf("该路径与内置接口冲突：%s", reserved)
		}
	}
	return value, nil
}

// BasePath 返回当前管理页路由前缀。
func (s *Server) BasePath() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.path
}

// Matches 判断请求路径是否属于管理页。
func (s *Server) Matches(path string) bool {
	base := s.BasePath()
	return path == base || strings.HasPrefix(path, base+"/")
}

func (s *Server) url(suffix string) string {
	base := s.BasePath()
	if suffix == "" || suffix == "/" {
		return base + "/"
	}
	return base + suffix
}

func (s *Server) redirect(w http.ResponseWriter, r *http.Request, suffix string) {
	http.Redirect(w, r, s.url(suffix), http.StatusFound)
}

// ServeHTTP 处理管理页请求；路由前缀支持运行期修改，因此内部按相对路径分发。
func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	base := s.BasePath()
	if r.URL.Path != base && !strings.HasPrefix(r.URL.Path, base+"/") {
		http.NotFound(w, r)
		return
	}
	rest := strings.TrimPrefix(r.URL.Path, base)
	if rest == "" {
		http.Redirect(w, r, base+"/", http.StatusFound)
		return
	}
	w.Header().Set("X-Frame-Options", "DENY")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Referrer-Policy", "same-origin")
	w.Header().Set("Cache-Control", "no-store")
	switch rest {
	case "/":
		s.handleDashboard(w, r)
	case "/login":
		s.handleLogin(w, r)
	case "/logout":
		s.handleLogout(w, r)
	case "/password":
		s.handlePassword(w, r)
	case "/path":
		s.handlePath(w, r)
	default:
		http.NotFound(w, r)
	}
}

// Handler 返回管理页处理器。
func (s *Server) Handler() http.Handler { return http.HandlerFunc(s.ServeHTTP) }

func (s *Server) handleDashboard(w http.ResponseWriter, r *http.Request) {
	if _, ok := s.sessionUser(r); !ok {
		s.redirect(w, r, "/login")
		return
	}

	var mem runtime.MemStats
	runtime.ReadMemStats(&mem)

	s.mu.Lock()
	username := s.creds.Username
	s.mu.Unlock()

	data := map[string]any{
		"Authed":     true,
		"Refresh":    true,
		"Username":   username,
		"Guilds":     s.hub.Guilds(),
		"GuildCount": s.hub.GuildCount(),
		"Members":    s.hub.MemberCount(),
		"Uptime":     time.Since(s.started).Round(time.Second).String(),
		"MemoryMB":   float64(mem.Alloc) / 1024 / 1024,
		"SysMB":      float64(mem.Sys) / 1024 / 1024,
		"Goroutines": runtime.NumGoroutine(),
		"Now":        time.Now().Format("2006-01-02 15:04:05"),
		"Base":       s.BasePath(),
	}
	if err := s.tpl["dashboard"].ExecuteTemplate(w, "layout", data); err != nil {
		slog.Error("渲染后台首页失败", "err", err)
	}
}

func (s *Server) handleLogin(w http.ResponseWriter, r *http.Request) {
	if _, ok := s.sessionUser(r); ok {
		s.redirect(w, r, "/")
		return
	}

	if r.Method == http.MethodPost {
		ip := s.clientIP(r)
		if wait := s.lockedFor(ip); wait > 0 {
			s.renderLogin(w, "尝试过于频繁，请 "+wait.Round(time.Second).String()+" 后再试", "")
			return
		}

		username := strings.TrimSpace(r.FormValue("username"))
		password := r.FormValue("password")

		s.mu.Lock()
		valid := constantEqual(username, s.creds.Username) &&
			bcrypt.CompareHashAndPassword([]byte(s.creds.PasswordHash), []byte(password)) == nil
		s.mu.Unlock()

		if !valid {
			s.recordFailure(ip)
			s.renderLogin(w, "账号或密码不正确", username)
			return
		}

		s.clearFailures(ip)
		token := newToken()
		s.mu.Lock()
		s.sessions[token] = time.Now().Add(sessionTTL)
		s.mu.Unlock()

		http.SetCookie(w, &http.Cookie{
			Name:     cookieName,
			Value:    token,
			Path:     s.url("/"),
			HttpOnly: true,
			SameSite: http.SameSiteLaxMode,
			MaxAge:   int(sessionTTL.Seconds()),
		})
		s.redirect(w, r, "/")
		return
	}

	s.renderLogin(w, "", "")
}

func (s *Server) handleLogout(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	if c, err := r.Cookie(cookieName); err == nil {
		s.mu.Lock()
		delete(s.sessions, c.Value)
		s.mu.Unlock()
	}
	http.SetCookie(w, &http.Cookie{Name: cookieName, Value: "", Path: s.url("/"), MaxAge: -1, HttpOnly: true})
	s.redirect(w, r, "/login")
}

func (s *Server) handlePassword(w http.ResponseWriter, r *http.Request) {
	if _, ok := s.sessionUser(r); !ok {
		s.redirect(w, r, "/login")
		return
	}

	message, isError := "", false
	if r.Method == http.MethodPost {
		old := r.FormValue("oldPassword")
		next := r.FormValue("newPassword")
		confirm := r.FormValue("confirmPassword")

		s.mu.Lock()
		validOld := bcrypt.CompareHashAndPassword([]byte(s.creds.PasswordHash), []byte(old)) == nil
		s.mu.Unlock()

		switch {
		case !validOld:
			message, isError = "原密码不正确", true
		case len([]rune(next)) < minPasswordLen:
			message, isError = "新密码至少 8 位", true
		case next != confirm:
			message, isError = "两次输入的新密码不一致", true
		case next == old:
			message, isError = "新密码不能与原密码相同", true
		default:
			hash, err := bcrypt.GenerateFromPassword([]byte(next), bcrypt.DefaultCost)
			if err != nil {
				message, isError = "密码更新失败，请查看服务端日志", true
				slog.Error("生成密码哈希失败", "err", err)
				break
			}
			s.mu.Lock()
			s.creds.PasswordHash = string(hash)
			err = s.persistLocked()
			// 修改密码后注销其他会话，只保留当前会话
			if current, cerr := r.Cookie(cookieName); cerr == nil {
				for token := range s.sessions {
					if token != current.Value {
						delete(s.sessions, token)
					}
				}
			}
			s.mu.Unlock()
			if err != nil {
				message, isError = "密码已修改但写入磁盘失败: "+err.Error(), true
				slog.Error("保存管理员配置失败", "err", err)
				break
			}
			message = "密码已更新"
		}
	}

	s.mu.Lock()
	username := s.creds.Username
	s.mu.Unlock()

	data := map[string]any{
		"Authed":   true,
		"Username": username,
		"Message":  message,
		"IsError":  isError,
		"Base":     s.BasePath(),
	}
	if err := s.tpl["password"].ExecuteTemplate(w, "layout", data); err != nil {
		slog.Error("渲染修改密码页失败", "err", err)
	}
}

// handlePath 修改管理页路由并写回 ovo.json；修改后立即生效。
func (s *Server) handlePath(w http.ResponseWriter, r *http.Request) {
	if _, ok := s.sessionUser(r); !ok {
		s.redirect(w, r, "/login")
		return
	}
	if r.Method != http.MethodPost {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	next, err := ValidatePath(r.FormValue("path"))
	if err != nil {
		s.renderDashboardWithError(w, err.Error())
		return
	}
	s.mu.Lock()
	s.path = next
	s.mu.Unlock()
	if saveErr := s.persistPath(next); saveErr != nil {
		slog.Error("保存管理页路由失败", "err", saveErr)
		s.renderDashboardWithError(w, "路由已生效，但写入配置文件失败："+saveErr.Error())
		return
	}
	slog.Info("管理页路由已更新", "path", next)
	// 会话令牌有效，直接按新路径重发 Cookie，避免重新登录
	if c, cerr := r.Cookie(cookieName); cerr == nil {
		http.SetCookie(w, &http.Cookie{
			Name:     cookieName,
			Value:    c.Value,
			Path:     next + "/",
			HttpOnly: true,
			SameSite: http.SameSiteLaxMode,
			MaxAge:   int(sessionTTL.Seconds()),
		})
	}
	http.Redirect(w, r, next+"/", http.StatusFound)
}

func (s *Server) renderDashboardWithError(w http.ResponseWriter, message string) {
	var mem runtime.MemStats
	runtime.ReadMemStats(&mem)
	s.mu.Lock()
	username := s.creds.Username
	s.mu.Unlock()
	data := map[string]any{
		"Authed":     true,
		"Refresh":    true,
		"Username":   username,
		"Guilds":     s.hub.Guilds(),
		"GuildCount": s.hub.GuildCount(),
		"Members":    s.hub.MemberCount(),
		"Uptime":     time.Since(s.started).Round(time.Second).String(),
		"MemoryMB":   float64(mem.Alloc) / 1024 / 1024,
		"SysMB":      float64(mem.Sys) / 1024 / 1024,
		"Goroutines": runtime.NumGoroutine(),
		"Now":        time.Now().Format("2006-01-02 15:04:05"),
		"Base":       s.BasePath(),
		"PathError":  message,
	}
	w.WriteHeader(http.StatusBadRequest)
	if err := s.tpl["dashboard"].ExecuteTemplate(w, "layout", data); err != nil {
		slog.Error("渲染后台首页失败", "err", err)
	}
}

// persistPath 把新的管理页路由写回 ovo.json（保留其它字段）。
func (s *Server) persistPath(next string) error {
	if s.configPath == "" {
		return nil
	}
	raw, err := os.ReadFile(s.configPath)
	if err != nil {
		return err
	}
	raw = bytes.TrimPrefix(raw, []byte{0xEF, 0xBB, 0xBF})
	var doc map[string]any
	if err := json.Unmarshal(raw, &doc); err != nil {
		return err
	}
	adminSection, _ := doc["admin"].(map[string]any)
	if adminSection == nil {
		adminSection = map[string]any{}
	}
	adminSection["path"] = next
	doc["admin"] = adminSection
	encoded, err := json.MarshalIndent(doc, "", "  ")
	if err != nil {
		return err
	}
	tmp := s.configPath + ".tmp"
	if err := os.WriteFile(tmp, append(encoded, '\n'), 0o640); err != nil {
		return err
	}
	return os.Rename(tmp, s.configPath)
}

func (s *Server) renderLogin(w http.ResponseWriter, message, username string) {
	data := map[string]any{"Message": message, "Username": username, "Base": s.BasePath()}
	if err := s.tpl["login"].ExecuteTemplate(w, "layout", data); err != nil {
		slog.Error("渲染登录页失败", "err", err)
	}
}

func (s *Server) sessionUser(r *http.Request) (string, bool) {
	c, err := r.Cookie(cookieName)
	if err != nil || c.Value == "" {
		return "", false
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	expiry, ok := s.sessions[c.Value]
	if !ok {
		return "", false
	}
	if time.Now().After(expiry) {
		delete(s.sessions, c.Value)
		return "", false
	}
	// 滑动续期，避免操作中途掉线
	s.sessions[c.Value] = time.Now().Add(sessionTTL)
	return s.creds.Username, true
}

func (s *Server) recordFailure(ip string) {
	s.mu.Lock()
	defer s.mu.Unlock()

	f, ok := s.failures[ip]
	if !ok {
		f = &failure{}
		s.failures[ip] = f
	}
	f.count++
	if f.count >= maxLoginFailure {
		f.until = time.Now().Add(lockoutDuration)
		f.count = 0
	}
}

func (s *Server) clearFailures(ip string) {
	s.mu.Lock()
	delete(s.failures, ip)
	s.mu.Unlock()
}

func (s *Server) lockedFor(ip string) time.Duration {
	s.mu.Lock()
	defer s.mu.Unlock()

	f, ok := s.failures[ip]
	if !ok || f.until.IsZero() {
		return 0
	}
	if time.Now().After(f.until) {
		f.until = time.Time{}
		return 0
	}
	return time.Until(f.until)
}

func newToken() string {
	buf := make([]byte, 32)
	if _, err := rand.Read(buf); err != nil {
		return strconv.FormatInt(time.Now().UnixNano(), 36)
	}
	return base64.RawURLEncoding.EncodeToString(buf)
}

// constantEqual 长度不同也走固定次数比较，避免时序泄漏。
func constantEqual(a, b string) bool {
	if len(a) != len(b) {
		return false
	}
	var v byte
	for i := 0; i < len(a); i++ {
		v |= a[i] ^ b[i]
	}
	return v == 0
}

func (s *Server) clientIP(r *http.Request) string {
	if s.trustProxy {
		if v := strings.TrimSpace(r.Header.Get("X-Real-IP")); v != "" {
			return v
		}
		if xff := r.Header.Get("X-Forwarded-For"); xff != "" {
			if first := strings.TrimSpace(strings.Split(xff, ",")[0]); first != "" {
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
