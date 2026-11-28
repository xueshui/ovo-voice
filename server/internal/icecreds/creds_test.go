package icecreds

import (
	"testing"
	"time"
)

func TestGenerateAndValidate(t *testing.T) {
	creds := Generate("secret", "u123", time.Minute)
	if !Validate("secret", creds.Username, creds.Password) {
		t.Fatal("合法凭证校验失败")
	}
	if Validate("other-secret", creds.Username, creds.Password) {
		t.Fatal("错误密钥不应通过校验")
	}
	if Validate("secret", creds.Username, "bad-password") {
		t.Fatal("错误密码不应通过校验")
	}
}

func TestExpiredCredential(t *testing.T) {
	creds := Generate("secret", "u123", -time.Second)
	if Validate("secret", creds.Username, creds.Password) {
		t.Fatal("过期凭证不应通过校验")
	}
	if ValidUsername(creds.Username) {
		t.Fatal("过期用户名不应被视为有效")
	}
}
