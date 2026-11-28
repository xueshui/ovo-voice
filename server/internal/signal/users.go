package signal

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"log/slog"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode"

	"golang.org/x/crypto/bcrypt"
)

var (
	ErrUsernameTaken    = errors.New("该账号已被注册")
	ErrInvalidUsername  = errors.New("账号需为 3~32 位字母、数字或下划线")
	ErrInvalidPassword  = errors.New("密码需为 6~64 位")
	ErrInvalidLogin     = errors.New("账号或密码不正确")
	ErrSessionExpired   = errors.New("登录状态已过期，请重新登录")
	ErrAccountNotExists = errors.New("账号不存在")
)

const sessionTTL = 30 * 24 * time.Hour

// UserAccount 是持久化的用户数据：账号、密码哈希与加入过的房间。
type UserAccount struct {
	ID           string    `json:"id"`
	Username     string    `json:"username"`
	PasswordHash string    `json:"passwordHash"`
	Nickname     string    `json:"nickname"`
	Avatar       string    `json:"avatar"`
	GuildIDs     []string  `json:"guildIds"`
	LastGuildID  string    `json:"lastGuildId"`
	CreatedAt    time.Time `json:"createdAt"`
}

type userFile struct {
	Users []*UserAccount `json:"users"`
}

// UserStore 负责账号注册、登录校验与长期会话令牌。
// 数据落在 dataDir/users.json，重启后仍可继续登录。
type UserStore struct {
	mu     sync.RWMutex
	path   string
	byName map[string]*UserAccount
	byID   map[string]*UserAccount
}

func NewUserStore(dataDir string) *UserStore {
	s := &UserStore{
		byName: make(map[string]*UserAccount),
		byID:   make(map[string]*UserAccount),
	}
	if dataDir != "" {
		s.path = filepath.Join(dataDir, "users.json")
		s.load()
	}
	return s
}

func (s *UserStore) load() {
	raw, err := os.ReadFile(s.path)
	if err != nil {
		if !errors.Is(err, os.ErrNotExist) {
			slog.Warn("读取用户数据失败", "path", s.path, "err", err)
		}
		return
	}
	var file userFile
	if err := json.Unmarshal(raw, &file); err != nil {
		slog.Warn("用户数据损坏，已忽略", "path", s.path, "err", err)
		return
	}
	for _, account := range file.Users {
		if account == nil || account.ID == "" || account.Username == "" {
			continue
		}
		if account.GuildIDs == nil {
			account.GuildIDs = []string{}
		}
		s.byID[account.ID] = account
		s.byName[strings.ToLower(account.Username)] = account
	}
	slog.Info("已加载用户数据", "path", s.path, "users", len(s.byID))
}

func (s *UserStore) persistLocked() error {
	if s.path == "" {
		return nil
	}
	file := userFile{Users: make([]*UserAccount, 0, len(s.byID))}
	for _, account := range s.byID {
		file.Users = append(file.Users, account)
	}
	raw, err := json.MarshalIndent(file, "", "  ")
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(s.path), 0o750); err != nil {
		return err
	}
	tmp := s.path + ".tmp"
	if err := os.WriteFile(tmp, raw, 0o600); err != nil {
		return err
	}
	return os.Rename(tmp, s.path)
}

// Register 创建账号；昵称为空时回退到账号名。
func (s *UserStore) Register(username, password, nickname string) (*UserAccount, error) {
	username = strings.TrimSpace(username)
	if !validUsername(username) {
		return nil, ErrInvalidUsername
	}
	if n := len([]rune(password)); n < 6 || n > 64 {
		return nil, ErrInvalidPassword
	}
	nickname = strings.TrimSpace(nickname)
	if nickname == "" {
		nickname = username
	}

	hash, err := bcrypt.GenerateFromPassword([]byte(password), bcrypt.DefaultCost)
	if err != nil {
		return nil, err
	}

	s.mu.Lock()
	defer s.mu.Unlock()
	key := strings.ToLower(username)
	if _, exists := s.byName[key]; exists {
		return nil, ErrUsernameTaken
	}
	account := &UserAccount{
		ID:           NewID("u"),
		Username:     username,
		PasswordHash: string(hash),
		Nickname:     nickname,
		Avatar:       defaultAvatarKey(username),
		GuildIDs:     []string{},
		CreatedAt:    time.Now(),
	}
	s.byID[account.ID] = account
	s.byName[key] = account
	if err := s.persistLocked(); err != nil {
		slog.Error("保存用户数据失败", "err", err)
	}
	return account, nil
}

func (s *UserStore) Login(username, password string) (*UserAccount, error) {
	username = strings.TrimSpace(username)
	s.mu.RLock()
	account := s.byName[strings.ToLower(username)]
	s.mu.RUnlock()
	if account == nil {
		return nil, ErrInvalidLogin
	}
	if bcrypt.CompareHashAndPassword([]byte(account.PasswordHash), []byte(password)) != nil {
		return nil, ErrInvalidLogin
	}
	return account, nil
}

func (s *UserStore) ByID(id string) *UserAccount {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.byID[id]
}

// RemoveGuild 从所有账号的加入记录中移除已解散房间，避免下次登录仍显示。
func (s *UserStore) RemoveGuild(guildID string) {
	if guildID == "" {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	changed := false
	for _, account := range s.byID {
		ids := account.GuildIDs[:0]
		for _, id := range account.GuildIDs {
			if id == guildID {
				changed = true
				continue
			}
			ids = append(ids, id)
		}
		account.GuildIDs = ids
		if account.LastGuildID == guildID {
			account.LastGuildID = ""
			changed = true
		}
	}
	if changed {
		if err := s.persistLocked(); err != nil {
			slog.Error("保存解散房间后的用户数据失败", "err", err)
		}
	}
}

// AddGuild 记录用户加入过的房间与最后一次进入的房间，返回是否有变化。
// Exists 判断账号 ID 是否存在。
func (s *UserStore) Exists(id string) bool {
	if id == "" {
		return false
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.byID[id] != nil
}

// UniqueAccountByLastGuild 返回唯一把该房间记为最后进入房间的账号 ID。
func (s *UserStore) UniqueAccountByLastGuild(guildID string) (string, bool) {
	if guildID == "" {
		return "", false
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	found := ""
	for _, account := range s.byID {
		if account.LastGuildID != guildID {
			continue
		}
		if found != "" {
			return "", false
		}
		found = account.ID
	}
	return found, found != ""
}

func (s *UserStore) RemoveGuildFor(userID, guildID string) {
	if userID == "" || guildID == "" {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	account := s.byID[userID]
	if account == nil {
		return
	}
	ids := account.GuildIDs[:0]
	for _, id := range account.GuildIDs {
		if id != guildID {
			ids = append(ids, id)
		}
	}
	account.GuildIDs = ids
	if account.LastGuildID == guildID {
		account.LastGuildID = ""
	}
	_ = s.persistLocked()
}

func (s *UserStore) AddGuild(userID, guildID string) bool {
	if userID == "" || guildID == "" {
		return false
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	account := s.byID[userID]
	if account == nil {
		return false
	}
	changed := false
	found := false
	for _, id := range account.GuildIDs {
		if id == guildID {
			found = true
			break
		}
	}
	if !found {
		account.GuildIDs = append(account.GuildIDs, guildID)
		changed = true
	}
	// 最后进入的房间每次都更新，登录后可默认回到该房间
	if account.LastGuildID != guildID {
		account.LastGuildID = guildID
		changed = true
	}
	if changed {
		if err := s.persistLocked(); err != nil {
			slog.Error("保存用户房间列表失败", "err", err)
		}
	}
	return changed
}

func (s *UserStore) GuildIDs(userID string) []string {
	s.mu.RLock()
	defer s.mu.RUnlock()
	account := s.byID[userID]
	if account == nil {
		return nil
	}
	out := make([]string, len(account.GuildIDs))
	copy(out, account.GuildIDs)
	return out
}

// SetAvatar 同步用户头像键，便于下次登录恢复。
func (s *UserStore) SetAvatar(userID, avatar string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	account := s.byID[userID]
	if account == nil || account.Avatar == avatar {
		return
	}
	account.Avatar = avatar
	if err := s.persistLocked(); err != nil {
		slog.Error("保存用户头像失败", "err", err)
	}
}

// SetNickname 同步用户昵称，便于下次登录恢复。
func (s *UserStore) SetNickname(userID, nickname string) {
	if nickname == "" {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	account := s.byID[userID]
	if account == nil || account.Nickname == nickname {
		return
	}
	account.Nickname = nickname
	if err := s.persistLocked(); err != nil {
		slog.Error("保存用户昵称失败", "err", err)
	}
}

// IssueToken 生成带过期时间的 HMAC 令牌：uid.exp.hmac。
// 令牌不落库，服务端重启后仍可用同一 secret 校验。
func (s *UserStore) IssueToken(userID, secret string) string {
	exp := time.Now().Add(sessionTTL).Unix()
	payload := userID + "." + strconv.FormatInt(exp, 10)
	return base64.RawURLEncoding.EncodeToString([]byte(payload)) + "." + signToken(payload, secret)
}

func (s *UserStore) VerifyToken(token, secret string) (*UserAccount, error) {
	parts := strings.Split(token, ".")
	if len(parts) != 2 {
		return nil, ErrSessionExpired
	}
	raw, err := base64.RawURLEncoding.DecodeString(parts[0])
	if err != nil {
		return nil, ErrSessionExpired
	}
	payload := string(raw)
	if !hmac.Equal([]byte(signToken(payload, secret)), []byte(parts[1])) {
		return nil, ErrSessionExpired
	}
	fields := strings.Split(payload, ".")
	if len(fields) != 2 {
		return nil, ErrSessionExpired
	}
	exp, err := strconv.ParseInt(fields[1], 10, 64)
	if err != nil || time.Now().Unix() > exp {
		return nil, ErrSessionExpired
	}
	account := s.ByID(fields[0])
	if account == nil {
		return nil, ErrSessionExpired
	}
	return account, nil
}

func signToken(payload, secret string) string {
	mac := hmac.New(sha256.New, []byte(secret))
	_, _ = mac.Write([]byte(payload))
	return base64.RawURLEncoding.EncodeToString(mac.Sum(nil))
}

func validUsername(name string) bool {
	if n := len([]rune(name)); n < 3 || n > 32 {
		return false
	}
	for _, r := range name {
		if !unicode.IsLetter(r) && !unicode.IsDigit(r) && r != '_' {
			return false
		}
	}
	return true
}
