package main

import (
	"context"
	"errors"
	"log/slog"
	"net"
	"net/http"
	"os"
	ossignal "os/signal"
	"path/filepath"
	"syscall"
	"time"

	"ovo/server/internal/admin"
	"ovo/server/internal/config"
	"ovo/server/internal/signal"
	"ovo/server/internal/turnserver"
)

func main() {
	slog.SetDefault(slog.New(slog.NewTextHandler(os.Stdout, &slog.HandlerOptions{Level: slog.LevelInfo})))
	cfg, err := config.Load()
	if err != nil {
		slog.Error("配置加载失败", "err", err)
		os.Exit(1)
	}

	hub := signal.NewHub(cfg.MaxRooms, cfg.MaxPerRoom, cfg.DataDir)
	api := signal.NewServer(signal.ServerConfig{
		Hub:            hub,
		Secret:         cfg.Secret,
		Realm:          cfg.Realm,
		PublicIPs:      cfg.PublicIPs,
		TurnPort:       cfg.TurnPort,
		TurnUDPPort:    cfg.TurnUDPPort,
		TurnTCPPort:    cfg.TurnTCPPort,
		RelayPortMin:   cfg.RelayPortMin,
		RelayPortMax:   cfg.RelayPortMax,
		IPv6Address:    cfg.IPv6Public,
		CredTTL:        cfg.CredTTL,
		TrustProxy:     cfg.TrustProxy,
		AllowedOrigins: cfg.AllowedOrigins,
		HeaderDir:      filepath.Join(cfg.DataDir, "headers"),
		AvatarDir:      filepath.Join(cfg.DataDir, "avatars"),
		DataDir:        cfg.DataDir,
	})

	turnSrv, err := turnserver.Start(turnserver.Config{
		Realm:        cfg.Realm,
		Secret:       cfg.Secret,
		UDPAddr:      cfg.TurnUDP,
		TCPAddr:      cfg.TurnTCP,
		RelayIPs:     cfg.PublicIPs,
		TurnPort:     cfg.TurnPort,
		RelayPortMin: cfg.RelayPortMin,
		RelayPortMax: cfg.RelayPortMax,
	})
	if err != nil {
		slog.Error("TURN 启动失败", "err", err)
		os.Exit(1)
	}
	defer turnSrv.Close()

	adminSrv, err := admin.New(cfg.DataDir, hub, cfg.TrustProxy, cfg.AdminUser, cfg.AdminPath, config.Path())
	if err != nil {
		slog.Error("管理后台初始化失败", "err", err)
		os.Exit(1)
	}
	apiHandler := api.Routes()
	// 管理页路由可在运行期修改，因此在这里按当前前缀动态分发；
	// 根路径不再自动跳转到管理页，必须手动访问配置的路由地址。
	root := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if adminSrv.Matches(r.URL.Path) {
			adminSrv.ServeHTTP(w, r)
			return
		}
		apiHandler.ServeHTTP(w, r)
	})

	httpSrv := &http.Server{
		Handler:           root,
		ReadHeaderTimeout: 10 * time.Second,
	}

	listener, err := listenHTTP(cfg.HTTPAddr)
	if err != nil {
		slog.Error("HTTP 监听失败", "addr", cfg.HTTPAddr, "err", err)
		os.Exit(1)
	}
	defer listener.Close()

	shutdown := make(chan os.Signal, 1)
	ossignal.Notify(shutdown, os.Interrupt, syscall.SIGTERM)

	go func() {
		slog.Info("OVO 信令服务器已启动", "addr", listener.Addr().String(), "ws", "/ws", "admin", cfg.AdminPath+"/", "publicIp", cfg.PublicIPs, "lanMode", cfg.LanMode, "trustProxy", cfg.TrustProxy)
		if err := httpSrv.Serve(listener); err != nil && !errors.Is(err, http.ErrServerClosed) {
			slog.Error("HTTP 服务异常退出", "err", err)
			shutdown <- os.Interrupt
		}
	}()

	<-shutdown
	slog.Info("正在关闭服务…")

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	_ = httpSrv.Shutdown(ctx)
	_ = turnSrv.Close()
	slog.Info("已退出")
}

// listenHTTP 在通配地址时使用双栈监听：既能接受 IPv4，也能接受 IPv6 连接。
func listenHTTP(addr string) (net.Listener, error) {
	host, port, err := net.SplitHostPort(addr)
	if err != nil {
		return nil, err
	}
	listenAddr := addr
	if host == "" || host == "0.0.0.0" || host == "::" || host == "[::]" {
		// 空主机名让 Go 同时绑定 IPv6 双栈（系统无 IPv6 时自动退回 IPv4）
		listenAddr = ":" + port
	}
	return net.Listen("tcp", listenAddr)
}
