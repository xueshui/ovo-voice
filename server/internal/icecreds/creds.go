package icecreds

import (
	"crypto/hmac"
	"crypto/sha1"
	"encoding/base64"
	"fmt"
	"strconv"
	"strings"
	"time"
)

// Credentials 是 TURN 的短期凭证（RFC 5766 long-term credential 机制）。
type Credentials struct {
	Username string `json:"username"`
	Password string `json:"password"`
	Expires  int64  `json:"expires"`
}

// Generate 生成用户专属的临时凭证，格式为 "<expiry>:<user>" + HMAC-SHA1 密码。
// 客户端无法伪造凭证，也不需要在本地保存长期密钥。
func Generate(secret, user string, ttl time.Duration) Credentials {
	expiry := time.Now().Add(ttl).Unix()
	username := fmt.Sprintf("%d:%s", expiry, user)
	return Credentials{
		Username: username,
		Password: sign(secret, username),
		Expires:  expiry,
	}
}

// Validate 校验 TURN 客户端提交的用户名与密码。
func Validate(secret, username, password string) bool {
	parts := strings.SplitN(username, ":", 2)
	if len(parts) != 2 {
		return false
	}
	expiry, err := strconv.ParseInt(parts[0], 10, 64)
	if err != nil || time.Now().Unix() > expiry {
		return false
	}
	expected := sign(secret, username)
	return hmac.Equal([]byte(expected), []byte(password))
}

func sign(secret, username string) string {
	mac := hmac.New(sha1.New, []byte(secret))
	mac.Write([]byte(username))
	return base64.StdEncoding.EncodeToString(mac.Sum(nil))
}

// PasswordFor 根据用户名重算密码，供 TURN AuthHandler 使用。
func PasswordFor(secret, username string) string {
	return sign(secret, username)
}

// ValidUsername 只要用户名格式合法且未过期即可（密码由密钥派生，不需要存储）。
func ValidUsername(username string) bool {
	parts := strings.SplitN(username, ":", 2)
	if len(parts) != 2 {
		return false
	}
	expiry, err := strconv.ParseInt(parts[0], 10, 64)
	if err != nil {
		return false
	}
	return time.Now().Unix() <= expiry
}
