<div align="center">
  <img src="docs/brand/png/ovo-256.png" width="96" alt="OVO" />
  <h1>OVO 语音</h1>
  <p><strong>纯语音房间 · UDP 打洞 P2P 直连 · 低延迟 · 高保真</strong></p>
  <p>
    <a href="https://github.com/xueshui/ovo-voice/releases/latest"><img src="https://img.shields.io/github/v/release/xueshui/ovo-voice" alt="Release" /></a>
    <a href="https://github.com/xueshui/ovo-voice/actions/workflows/release.yml"><img src="https://github.com/xueshui/ovo-voice/actions/workflows/release.yml/badge.svg" alt="Release workflow" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-green.svg" alt="License: MIT" /></a>
  </p>
</div>

## 简介

OVO 是一款专注语音的房间软件：没有文字、没有图片，只有开盖即用的多人语音。客户端使用 Rust + egui 构建，服务端使用 Go，内置信令、STUN/TURN 与后台管理页，可自行部署。

成员之间优先通过 UDP 打洞建立 P2P 直连，打洞失败时自动切换到 TURN 中继兜底，并在网络恢复后重新打洞回到直连，保证语音不中断。

## 特性

- **P2P 直连优先**：UDP 打洞组建网状网络，尽量避免服务器中转；通道失效先切中继保底，再按指数退避重新打洞，打通后自动回到直连。
- **低延迟**：Opus 20ms 帧长、最小化抖动缓冲与播放缓冲，端到端延迟目标控制在 200ms 以内。
- **高保真语音**：默认 48kHz Opus，支持 64~96kbps 高保真档位；按每个接收端独立网络状况选择码率，弱网自动降档、恢复后切回。
- **AI 降噪**：内置 RNNoise 纯 CPU 降噪，提供开关与强度档位，采集侧生效。
- **响度均衡**：自动均衡不同说话人的音量，避免忽大忽小；每个成员卡片还可单独拖动音量滑条。
- **弱网优化**：动态码率（32/24/16/12kbps）、Opus 内联 FEC、NACK 重传、抖动缓冲、PLC 丢包补偿、心跳保活。
- **清晰的连接状态**：每个成员卡片标注与本机的连接方式（直连 / 中继 UDP / 中继 TCP）及实时接收码率。
- **房间与频道**：每个房间至少 6 位唯一房间号（可点击复制），最多 6 个语音频道，单频道最多 16 人同时语音。
- **房主管理**：设置/清除房间加入密码（4~32 位，bcrypt 存储）、新建频道、修改头图、踢出成员、解散房间。
- **桌面体验**：圆角半透明界面、自定义背景与头图、桌面悬浮窗（仅显示正在说话的成员）、托盘图标与原生右键菜单、自动登录、麦克风/播放音量调节。
- **自建友好**：服务端内置 STUN/TURN、HTTP 管理后台与免鉴权运行参数接口，客户端自动获取 TURN 端口与公网地址。

## 界面预览

| 语音房间 | 登录注册 |
| --- | --- |
| <img src="site/assets/screens/voice-stage.png" width="420" alt="语音房间" /> | <img src="site/assets/screens/login.png" width="420" alt="登录注册" /> |

| 账号设置 | 界面设置 |
| --- | --- |
| <img src="site/assets/screens/settings-account.png" width="420" alt="账号设置" /> | <img src="site/assets/screens/settings-interface.png" width="420" alt="界面设置" /> |

| 创建房间 | 桌面悬浮窗 |
| --- | --- |
| <img src="docs/screenshots/windows-create-header.png" width="420" alt="创建房间" /> | <img src="docs/screenshots/windows-overlay.png" width="420" alt="桌面悬浮窗" /> |

## 下载

前往 [Releases](https://github.com/xueshui/ovo-voice/releases/latest) 获取最新版本。

| 文件 | 说明 |
| --- | --- |
| [ovo-client.exe](https://github.com/xueshui/ovo-voice/releases/latest/download/ovo-client.exe) | Windows 客户端（单文件、免安装） |
| [ovo-server-windows-amd64.exe](https://github.com/xueshui/ovo-voice/releases/latest/download/ovo-server-windows-amd64.exe) | 服务端 Windows x64 |
| [ovo-server-linux-amd64](https://github.com/xueshui/ovo-voice/releases/latest/download/ovo-server-linux-amd64) | 服务端 Linux amd64 |
| [ovo-server-linux-arm64](https://github.com/xueshui/ovo-voice/releases/latest/download/ovo-server-linux-arm64) | 服务端 Linux arm64 |
| [ovo.example.json](https://github.com/xueshui/ovo-voice/releases/latest/download/ovo.example.json) | 服务端配置示例 |
| [SHA256SUMS.txt](https://github.com/xueshui/ovo-voice/releases/latest/download/SHA256SUMS.txt) | 可执行文件的 SHA256 校验值 |

> 推送 `v*` 标签会触发 GitHub Actions 自动编译 Windows 客户端与三平台服务端，并生成 Releases 附件。

## 自建服务端

1. 下载对应平台的服务端二进制与 `ovo.example.json`，放在同一目录。
2. 将 `ovo.example.json` 复制为 `ovo.json`，按需填写 `publicIp`（留空则自动探测公网 IPv4/IPv6）与 `turn.secret`（留空则启动时生成）。
3. 运行服务端，默认监听 TCP `8126`、TURN UDP/TCP `3478`，并放行 TURN 中继端口范围。
4. 浏览器手动访问 `<管理页路径>/`（默认 `/admin/`）进入后台；首次启动会创建管理员，默认密码为「用户名 + `123456`」，登录后请立即修改。
5. 客户端在「设置 → 系统 → 服务器地址」填写 `服务器IP:端口` 或完整的 `ws://…/ws` 地址即可连接。

详细步骤见：

- [Windows 部署文档](docs/DEPLOY-WINDOWS.md)
- [宝塔面板部署文档](docs/DEPLOY-BAOTA.md)
- [架构与协议说明](docs/ARCHITECTURE.md)

## 项目结构

```
server/      Go 服务端：信令、STUN/TURN、HTTP 接口与后台管理页
client-rs/   当前 Windows 客户端（Rust + egui）
client/      历史客户端源码（.NET WPF / Android，已停止维护）
docs/        架构、部署文档与品牌资源
site/        项目介绍页源码
```

## 技术栈

- 信令：WebSocket + JSON
- 媒体：Opus、UDP 多路复用、STUN/TURN（pion）
- 客户端：Rust、egui/eframe、cpal
- 服务端：Go、gorilla/websocket、pion/turn

## 本地构建

```bash
# 服务端
cd server
go build ./cmd/ovo-server

# Windows 客户端
cd client-rs
cargo build --release
```

构建产物与服务端运行数据（`data/`、`ovo.json`、`admin.json`）不会提交到仓库。

## 开源协议

本项目采用 [MIT License](LICENSE) 开源。

你可以自由使用、复制、修改、合并、发布、分发、再许可和/或销售本软件，唯一要求是：在所有副本或软件的实质部分中保留版权声明与许可文本，即**需要署名**。软件按「原样」提供，不附带任何明示或暗示的担保。完整条款请阅读 [LICENSE](LICENSE) 文件。

