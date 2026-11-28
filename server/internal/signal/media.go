package signal

import (
	"bytes"
	"embed"
	"errors"
	"hash/fnv"
	"image"
	"image/color"
	"image/jpeg"
	_ "image/png"
	"io"
	"math"
	"net/http"
	"os"
	"path/filepath"
	"strings"
)

const (
	guildHeaderSize = 100
	userAvatarSize  = 60
	maxUploadBytes  = 6 << 20
	maxCustomAvatar = 4096
)

//go:embed assets/headers/*.jpg
var headerAssets embed.FS

//go:embed assets/avatars/*.jpg
var avatarAssets embed.FS

var (
	headerKeys = []string{"aurora", "dusk", "ember", "ocean", "forest", "mono"}
	avatarKeys = []string{"o1", "o2", "o3", "o4", "o5", "o6"}
)

func normalizeGuildHeader(key string) string {
	for _, item := range headerKeys {
		if item == key {
			return key
		}
	}
	return "aurora"
}

func validAvatarKey(key string) bool {
	for _, item := range avatarKeys {
		if item == key {
			return true
		}
	}
	return false
}

func defaultAvatarKey(id string) string {
	h := fnv.New32a()
	_, _ = h.Write([]byte(id))
	return avatarKeys[int(h.Sum32())%len(avatarKeys)]
}

func (s *Server) headerPath(guildID string) string {
	return filepath.Join(s.headerDir, guildID+".jpg")
}

func (s *Server) avatarPath(key string) string {
	return filepath.Join(s.avatarDir, key+".jpg")
}

func (s *Server) removeGuildHeader(guildID string) {
	_ = os.Remove(s.headerPath(guildID))
}

func (s *Server) handleHeaderAsset(w http.ResponseWriter, r *http.Request) {
	key := strings.TrimSuffix(strings.TrimPrefix(r.URL.Path, "/api/header/"), ".jpg")
	if !validHeaderKey(key) {
		http.NotFound(w, r)
		return
	}
	data, err := headerAssets.ReadFile("assets/headers/" + key + ".jpg")
	if err != nil {
		http.NotFound(w, r)
		return
	}
	serveImage(w, data)
}

func validHeaderKey(key string) bool {
	for _, item := range headerKeys {
		if item == key {
			return true
		}
	}
	return false
}

func (s *Server) handleAvatarAsset(w http.ResponseWriter, r *http.Request) {
	key := strings.TrimSuffix(strings.TrimPrefix(r.URL.Path, "/api/avatar/"), ".jpg")
	if !validAvatarKey(key) {
		http.NotFound(w, r)
		return
	}
	data, err := avatarAssets.ReadFile("assets/avatars/" + key + ".jpg")
	if err != nil {
		http.NotFound(w, r)
		return
	}
	serveImage(w, data)
}

func (s *Server) handleCustomAvatar(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	id := strings.TrimSuffix(strings.TrimPrefix(r.URL.Path, "/api/avatars/"), ".jpg")
	if id == "" || strings.Contains(id, "/") {
		http.NotFound(w, r)
		return
	}
	// 成员列表用连接 ID，账号页用账号 ID，统一解析到稳定键读取
	key := id
	if c := s.clientByID(id); c != nil {
		if account := c.Account(); account != nil {
			key = account.ID
		}
	}
	s.avatarMu.RLock()
	data := s.avatars[key]
	if len(data) == 0 {
		data = s.avatars[id]
	}
	s.avatarMu.RUnlock()
	if len(data) == 0 {
		if raw, err := os.ReadFile(s.avatarPath(key)); err == nil {
			data = raw
		}
	}
	if len(data) == 0 {
		http.NotFound(w, r)
		return
	}
	serveImage(w, data)
}

func (s *Server) handleAvatarUpload(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	clientID := strings.TrimSpace(r.URL.Query().Get("clientId"))
	c := s.clientByID(clientID)
	if c == nil {
		writeJSON(w, http.StatusForbidden, map[string]string{"error": "会话不存在"})
		return
	}
	data, err := readCompressedImage(w, r, userAvatarSize)
	if err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
		return
	}

	key := ownerKey(c)
	s.avatarMu.Lock()
	if len(s.avatars) >= maxCustomAvatar && s.avatars[key] == nil {
		s.avatarMu.Unlock()
		writeJSON(w, http.StatusTooManyRequests, map[string]string{"error": "头像数量已达上限"})
		return
	}
	// 连接 ID 与账号 ID 都可作为图片地址：成员列表用连接 ID，客户端“我的头像”用账号 ID
	s.avatars[c.ID] = data
	s.avatars[key] = data
	s.avatarMu.Unlock()
	if err := os.WriteFile(s.avatarPath(key), data, 0o644); err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "保存失败"})
		return
	}

	c.SetAvatar("custom")
	if account := c.Account(); account != nil {
		// 回写账号头像字段，重新登录后仍显示自定义头像
		s.users.SetAvatar(account.ID, "custom")
	}
	if guildID := s.hub.GuildID(c); guildID != "" {
		s.hub.BroadcastGuild(guildID, memberUpdatedMsg{Type: "member_updated", Member: c.Member()}, "")
	}
	writeJSON(w, http.StatusOK, map[string]string{"avatar": "custom"})
}

func (s *Server) handleGuildMedia(w http.ResponseWriter, r *http.Request) {
	rest := strings.Trim(strings.TrimPrefix(r.URL.Path, "/api/guilds/"), "/")
	parts := strings.Split(rest, "/")
	if len(parts) != 2 || parts[1] != "header" {
		http.NotFound(w, r)
		return
	}
	guildID := parts[0]

	if r.Method == http.MethodGet {
		data, err := os.ReadFile(s.headerPath(guildID))
		if err != nil {
			http.NotFound(w, r)
			return
		}
		serveImage(w, data)
		return
	}

	if r.Method != http.MethodPost {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	clientID := strings.TrimSpace(r.URL.Query().Get("clientId"))
	c := s.clientByID(clientID)
	if c == nil || !s.hub.IsMember(guildID, c.ID) {
		writeJSON(w, http.StatusForbidden, map[string]string{"error": "只有房间成员可以上传头图"})
		return
	}
	data, err := readCompressedImage(w, r, guildHeaderSize)
	if err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
		return
	}
	path := s.headerPath(guildID)
	tmp := path + ".tmp"
	if err := os.WriteFile(tmp, data, 0o644); err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "保存失败"})
		return
	}
	if err := os.Rename(tmp, path); err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "保存失败"})
		return
	}
	if state, ok := s.hub.SetGuildHeader(c, "custom"); ok {
		s.hub.BroadcastGuild(guildID, guildUpdatedMsg{Type: "guild_updated", Guild: state}, "")
	}
	s.broadcastGuildList()
	writeJSON(w, http.StatusOK, map[string]string{"header": "custom"})
}

func serveImage(w http.ResponseWriter, data []byte) {
	w.Header().Set("Content-Type", "image/jpeg")
	w.Header().Set("Cache-Control", "public, max-age=3600")
	w.Header().Set("Content-Length", itoa(len(data)))
	_, _ = w.Write(data)
}

func itoa(n int) string {
	if n == 0 {
		return "0"
	}
	var buf [12]byte
	i := len(buf)
	for n > 0 {
		i--
		buf[i] = byte('0' + n%10)
		n /= 10
	}
	return string(buf[i:])
}

// readCompressedImage 只接受 PNG/JPG，居中裁切后缩放到 size×size 并压缩为 JPG。
func readCompressedImage(w http.ResponseWriter, r *http.Request, size int) ([]byte, error) {
	r.Body = http.MaxBytesReader(w, r.Body, maxUploadBytes)
	if err := r.ParseMultipartForm(maxUploadBytes); err != nil {
		return nil, errors.New("图片过大或表单无效")
	}
	file, _, err := r.FormFile("file")
	if err != nil {
		return nil, errors.New("缺少图片文件")
	}
	defer file.Close()

	src, format, err := image.Decode(io.LimitReader(file, maxUploadBytes))
	if err != nil {
		return nil, errors.New("无法解析图片")
	}
	if format != "jpeg" && format != "png" {
		return nil, errors.New("只支持 PNG、JPG 图片")
	}

	out := resizeSquare(src, size)
	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, out, &jpeg.Options{Quality: 84}); err != nil {
		return nil, errors.New("图片压缩失败")
	}
	return buf.Bytes(), nil
}

// resizeSquare 居中裁切为正方形后做双线性缩放，避免外部图像库依赖。
func resizeSquare(src image.Image, size int) *image.RGBA {
	b := src.Bounds()
	side := b.Dx()
	if b.Dy() < side {
		side = b.Dy()
	}
	startX := b.Min.X + (b.Dx()-side)/2
	startY := b.Min.Y + (b.Dy()-side)/2
	dst := image.NewRGBA(image.Rect(0, 0, size, size))
	scale := float64(side) / float64(size)

	for y := 0; y < size; y++ {
		sy := float64(startY) + (float64(y)+0.5)*scale - 0.5
		y0 := int(math.Floor(sy))
		fy := sy - float64(y0)
		if y0 < b.Min.Y {
			y0 = b.Min.Y
		}
		y1 := y0 + 1
		if y1 >= b.Max.Y {
			y1 = b.Max.Y - 1
		}
		for x := 0; x < size; x++ {
			sx := float64(startX) + (float64(x)+0.5)*scale - 0.5
			x0 := int(math.Floor(sx))
			fx := sx - float64(x0)
			if x0 < b.Min.X {
				x0 = b.Min.X
			}
			x1 := x0 + 1
			if x1 >= b.Max.X {
				x1 = b.Max.X - 1
			}

			r00, g00, b00 := flatten(src.At(x0, y0))
			r10, g10, b10 := flatten(src.At(x1, y0))
			r01, g01, b01 := flatten(src.At(x0, y1))
			r11, g11, b11 := flatten(src.At(x1, y1))

			r := lerp(lerp(r00, r10, fx), lerp(r01, r11, fx), fy)
			g := lerp(lerp(g00, g10, fx), lerp(g01, g11, fx), fy)
			bl := lerp(lerp(b00, b10, fx), lerp(b01, b11, fx), fy)
			dst.SetRGBA(x, y, color.RGBA{R: clamp8(r), G: clamp8(g), B: clamp8(bl), A: 255})
		}
	}
	return dst
}

// flatten 把带透明度的像素合成到深色底上，避免 PNG 透明区域变黑边。
func flatten(c color.Color) (float64, float64, float64) {
	r, g, b, a := c.RGBA()
	alpha := float64(a) / 65535.0
	bg := 0.07
	return (float64(r)/65535.0)*alpha + bg*(1-alpha),
		(float64(g)/65535.0)*alpha + bg*(1-alpha),
		(float64(b)/65535.0)*alpha + bg*(1-alpha)
}

func lerp(a, b, t float64) float64 {
	return a + (b-a)*t
}

func clamp8(v float64) uint8 {
	if v <= 0 {
		return 0
	}
	if v >= 1 {
		return 255
	}
	return uint8(v*255 + 0.5)
}
