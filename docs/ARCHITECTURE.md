# OVO 技术架构

> OVO（连接你我）——纯语音房间软件。UDP 打洞组 P2P 网状网络 + Opus + AI 降噪，服务端 Go，客户端 Windows 桌面端（Android 端已停止维护）。服务端只包含信令、STUN/TURN 与管理后台，不提供官网页面；默认信令 `ws://服务器IP:8126/ws`。

## 0. 产品形态

| 约束 | 说明 |
|---|---|
| **纯语音** | 不提供文字频道、文件消息；成员昵称与头像仅作为身份标识 |
| **两层结构** | 房间（Guild）→ 语音频道（Channel），**每个房间最多 6 个语音频道** |
| **房间号与密码** | 每个房间生成 6 位数字房间号，可点击复制、按房间号搜索加入；房主可设置加入密码 |
| **默认图片** | 内置 6 张默认房间头图（100×100）与 6 个默认头像（60×60）；支持自定义上传，服务端压缩为 JPG 以节省空间 |
| **视觉语言** | 大圆角、半透明层叠、可自定义背景（渐变预设或本地图片作为窗口底图） |
| **信息结构** | 沿用 KOOK 的三栏骨架：房间栏 → 频道栏 → 语音舞台，不含文字与文件消息 |

所有约束同时体现在服务端数据模型（`Guild` / `Channel`，频道数上限 6）与客户端骨架中。

## 1. 全局拓扑

```
                        ┌──────────────────────────────────────────┐
                        │        VoxMesh 信令服务器 (Go)            │
                        │  /ws  房间 / 频道 / 成员 / ICE 信令转发     │
                        │  /api/guilds 房间列表 / TURN 临时凭证       │
                        │  :3478 UDP+TCP  STUN + TURN (内嵌 pion)   │
                        └───────────────┬──────────────────────────┘
                                        │ WebSocket(JSON) + REST
              ┌─────────────────────────┼─────────────────────────┐
              │                         │                         │
        ┌─────▼─────┐             ┌─────▼─────┐             ┌─────▼─────┐
        │ 客户端 A   │◄─UDP P2P───►│ 客户端 B   │◄─UDP P2P───►│ 客户端 C   │
        │ 采集/降噪  │             │           │             │           │
        │ Opus/加密 │◄────────────┴───────────┴────────────►│           │
        └───────────┘        直接 UDP 媒体（同频道网状全连接）   └───────────┘
                                         ▲
                          打洞失败时：媒体经 TURN 中继（同上服务器 3478）
```

设计取舍：

- **信令与媒体彻底分离**。信令走 WebSocket（可靠、易穿透企业代理），媒体只走 UDP，避免 TCP 队头阻塞放大语音抖动。
- **不使用完整 WebRTC 栈**。只复用其标准件：ICE（RFC 8445 简化版）、STUN（RFC 5389）、TURN（RFC 5766）。媒体采用自定义轻量封装 + 应用层加密（ChaCha20-Poly1305），省掉 DTLS/SRTP 握手，后续做 FEC、动态码率、服务端混音更自由。
- **网状（full mesh）而非 SFU**。单频道 ≤ 8 人时 N(N-1)/2 条直连延迟最低、服务器零媒体成本；超过 8 人切换 SFU（M6）。
- **房间内多频道隔离**。只有同一频道的成员互相建立媒体连接、互相转发 ICE 信令，房间内其他频道成员仅可见在线状态。

## 2. 数据模型

```
Guild  房间：id, name, code(6位), header, ownerId, passwordHash, createdAt, channels[≤6], members[]
Channel 语音频道：id, name, members[]（运行时，空频道可回收，至少保留 1 个）
Member  成员：id, name, avatar(o1..o6|custom), muted, speaking, channelId, joinedAt
```

- 新房间自带 1 个默认频道「大厅」，用户可按需新增，服务端强制上限 6。
- M0 为纯内存实现，房间无人时自动销毁；持久化在 M5。

## 3. 信令协议

WebSocket `ws://host:8126/ws`，文本帧 JSON。所有消息形如 `{"type": "...", ...}`，字段采用 camelCase。

客户端填写服务器地址后会先请求 `GET {httpBase}/api/runtime` 获取运行参数（无需鉴权）：

```json
{
  "turn": {"realm": "ovo", "udpPort": 3478, "tcpPort": 3478,
           "relayPortRange": "40000-40100", "relayPortMin": 40000, "relayPortMax": 40100},
  "ipv4": {"supported": true, "address": "203.0.113.10"},
  "ipv6": {"supported": true, "address": "2001:db8::1"}
}
```

端口与中继范围全部来自服务端配置，客户端不写死；`ipv6` 即使服务端只配置了 IPv4，也会返回自动探测到的公网 IPv6，客户端据此补充 STUN 服务器用于 IPv6 打洞。旧服务端没有该接口时客户端自动忽略，仍使用 `welcome.iceServers` 下发的端口。

客户端 → 服务端：

| type | 字段 | 说明 |
|---|---|---|
| `auth.register` | `username`, `password`, `name` | 注册并自动登录；账号 3~32 位字母/数字/下划线，密码 6~64 位 |
| `auth.login` | `username`, `password` | 账号密码登录，返回长期令牌 |
| `auth.token` | `token` | 用本地保存的令牌恢复会话 |
| `auth.logout` | – | 退出登录（连接保留为游客） |
| `hello` | `name` | 游客昵称（兼容旧客户端；正式客户端使用账号登录） |
| `guild.create` | `name`, `header` | 创建房间并加入，自动生成 6 位房间号与默认频道 |
| `guild.join` | `guildId` 或 `code`+`password` | 按 ID 或 6 位房间号加入；加密房间需密码 |
| `guild.leave` | – | 离开房间 |
| `guild.setPassword` | `password` | 房主设置/清除（空串）房间密码 |
| `guild.addChannel` | `name` | 新增语音频道（第 7 个被拒绝） |
| `avatar.set` | `avatar` | 切换默认头像 o1..o6 |
| `channel.join` | `channelId` | 进入语音频道（自动退出原频道） |
| `channel.leave` | – | 退出语音频道 |
| `signal` | `to`, `data` | 仅在同频道内转发 ICE 信令 |
| `state` | `muted`, `speaking` | 同步麦克风与说话状态（悬浮窗高亮） |
| `ping` | – | 心跳 |

服务端 → 客户端：

| type | 字段 | 说明 |
|---|---|---|
| `welcome` | `id`,`name`,`iceServers`,`serverTime` | 会话 id + STUN/TURN 配置 |
| `auth_ok` | `token`,`user{id,username,name,avatar}`,`iceServers`,`serverTime` | 登录 / 注册成功；令牌 30 天有效 |
| `my_guilds` | `guilds[]` | 当前账号加入过的房间（重新登录后仍返回） |
| `guild_list` | `guilds[]` | 房间列表（含 code、header、locked、频道数、在线数） |
| `guild_state` | `guild{id,name,code,header,ownerId,locked,channels[],members[]}` | 房间全量快照 |
| `guild_updated` | `guild` | 频道结构/密码/头图/成员分布变化 |
| `channel_state` | `guildId`,`channelId`,`members[]` | 当前频道成员快照 |
| `channel_member_joined` / `channel_member_left` | `member` / `id` | 频道成员增量 |
| `guild_member_joined` / `guild_member_left` | `member` / `id` | 房间成员增量 |
| `member_updated` | `member` | 静音、说话、头像、所在频道变化 |
| `signal` | `from`,`guildId`,`channelId`,`data` | 来自同频道成员的 ICE 信令 |
| `error` | `code`,`message` | 协议错误；加入相关错误码：`need_password` / `bad_password` / `not_found` / `guild_full`；登录相关：`auth_failed` / `auth_expired` |

### 3.1 数据持久化

- `data/users.json`：账号 ID、用户名、bcrypt 密码哈希、昵称、头像键、加入过的房间 ID；登录时按用户名返回。
- `data/guilds.json`：房间 ID / 名称 / 头图 / 6 位房间号 / 房主 / 密码哈希 / 创建时间 / 频道列表；服务端启动时恢复，空房不再回收。
- 写入采用临时文件 + 原子替换；文件权限 0600。
- 会话令牌为 `base64(uid.exp).HMAC-SHA256`，服务端重启后仍可校验，无需令牌表。

### 3.1 图片接口

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/header/{key}.jpg` | 6 张内置头图（100×100） |
| GET | `/api/avatar/{key}.jpg` | 6 个内置头像（60×60） |
| POST | `/api/guilds/{id}/header?clientId=` | 上传房间头图，仅房间成员；居中裁切压缩为 100×100 JPG |
| GET | `/api/guilds/{id}/header` | 读取自定义头图 |
| POST | `/api/avatars?clientId=` | 上传头像，仅 PNG/JPG；压缩为 60×60 JPG |
| GET | `/api/avatars/{clientId}.jpg` | 读取自定义头像 |

上传限制：只接受 PNG/JPG，超过 6MB 拒绝；透明像素合成深色底，避免转 JPG 后出现白边。

ICE 信令载荷（M2 起）：

```json
{"kind":"offer","sdp":"..."}
{"kind":"candidate","candidate":"candidate:1 1 udp 2130706431 192.168.1.9 51234 typ host"}
{"kind":"answer","sdp":"..."}
```

## 4. NAT 穿透与 ICE

### 4.1 候选收集

1. **host**：枚举本机网卡（含 IPv6），UDP socket 绑定随机端口。
2. **srflx**：向服务器 :3478 发 STUN Binding Request，取 XOR-MAPPED-ADDRESS；多次更换源端口比对映射，做 NAT 行为分类（EIM/EDM/APDM）。
3. **relay**：TURN Allocate 预先取得中继地址，打洞失败即可切换。

### 4.2 连通性检查

- 双方通过 `signal` 交换候选（trickle，边收集边发）。
- 每条候选对向对端发 STUN Binding Request（带 `USE-CANDIDATE`），收到 Success 即该对可用。
- 优先级 = `(2^24)*typePref + (2^8)*localPref + (256 - component)`，typePref：host 126 > srflx 100 > relay 0。
- 提名后该对成为媒体通道；其余对保留 10s 作为备份，链路切换不断流。

### 4.3 TURN 兜底

- 候选对全部超时（约 3s）→ 切换到预分配的 relay 通道，媒体经 TURN 按 permission 转发。
- 中继端口由 `turn.relayPortRange`（如 `40000-40100`）固定范围分配，便于安全组按 UDP 范围放行；范围耗尽时返回明确拒绝并记录日志。
- TURN 凭证：服务端 HMAC-SHA1 签发 `<expiry>:<userId>` 用户名与派生密码，有效期 10 分钟，客户端到期前续期；不在客户端保存长期密钥。
- 提供 `turn:...?transport=tcp` 作为 UDP 被封时的最后通道。

### 4.4 网状连接建立顺序

进入频道后由**后加入者主动**向频道内每个已有成员发 offer（避免 glare），对端回 answer。每条 PeerLink 独立维护 ICE 状态机与 RTT/丢包统计。

### 4.5 IPv6 与双栈

- HTTP/WebSocket 在通配地址（`:8126`、`0.0.0.0:8126`、`[::]:8126`）下双栈监听，客户端可直接使用 `ws://[2001:db8::1]:8126/ws`。
- `publicIp` 支持单个 IPv4、单个 IPv6（可带方括号）或逗号分隔的双栈列表；`welcome.iceServers` 为每个地址下发 `stun:` / `turn:` URL，IPv6 自动加方括号（如 `turn:[2001:db8::1]:3478?transport=udp`）。
- TURN 在 3478 上按协议族分别监听（udp4/udp6、tcp4/tcp6），中继地址与监听族匹配；纯 IPv6 服务器只监听 IPv6，不产生无效 IPv4 中继。
- 客户端 host 候选优先 IPv4，纯 IPv6 环境回退到全局 IPv6；候选与直连使用同一地址族。

## 5. 音频链路

发送方向：

```
WASAPI 采集(48k/2ch/10ms)
  → 混单声道 + 重采样(设备非 48k 时)
  → AEC 参考信号消除(外放时)
  → AI 降噪 RNNoise(10ms 帧)
  → VAD + 自动增益 AGC
  → Opus 编码(20ms, 48kHz 单声道, 32kbps VBR 起, 下限 24kbps, in-band FEC)
  → ChaCha20-Poly1305 加密
  → UDP 发送(每对端一份，含 seq/ssrc/timestamp)
```

接收方向：

```
UDP 收包(记录到达时刻) → 自适应抖动缓冲(基线 3 包/60ms，下限 2 包/40ms)
  → Opus 解码(缺包 PLC) → 各路 PCM 对齐混音
  → WaveOut 播放(约 60ms 缓冲，每 20ms 写入一帧)
```

关键参数：

- **编码**：Opus 48kHz 单声道 20ms 帧，VOIP 应用模式，`MaxBandwidth=FULLBAND`，非约束 VBR，`Complexity=8`，内联 FEC；标准码率档 `32/28/24kbps`（下限 24kbps），高保真档 `96/80/64kbps`。实际带宽/模式由 Opus TOC 解析后显示在界面（如 `Hybrid FB 48kHz`）。
- **抖动缓冲**：稳态固定 3 包（60ms）为基线，下限 2 包（40ms）；仅在持续抖动（>45ms 且持续 ≥2s）或发生欠载时上调，上调后至少 10 秒不回收，稳定 10 秒以上才缓慢回落，避免 1~4 包反复跳变。播放缓冲保持小值。
- **NACK**：收到缺包立即按 seq 请求，单包 200ms 内去重，不再走全局 100ms 闸门；PLC 原因拆分为「缺包」（NACK 未及时补到）与「欠载」。
- **界面指标**：实时采样率 / 目标与实测码率 / 丢包率 / 缓冲深度 / PLC 缺包与欠载 / NACK 命中率，由后台线程每 500ms 计算，UI 仅做渲染。
- 延迟分段打点：编码 / 网络+排队 / 抖动缓冲 / 解码 / 播放缓冲；实测端到端约 50~70ms。
- **播放与定时**：播放端改为 WASAPI 共享模式 + 事件回调（60ms），启动预填 80ms 静音避免周期性欠载；失败回退 WaveOutEvent。媒体运行期间 `timeBeginPeriod(1)`，混音线程 Highest、发送/接收线程 AboveNormal，GC 使用 `SustainedLowLatency`。混音线程严格按 20ms 匀速写出，落后超过一帧直接重锚，绝不连续补帧造成突发。
- **重复包去重**：接收端对 `seq < NextSeq` 或已在缓冲中的包直接丢弃并计入 `DuplicateDropped`，NACK 重传与多路径副本不会二次播放；PLC 仅对真正缺失的序号生成替代帧。
- **现场诊断**：每 5 秒写入 `%APPDATA%\OVO\logs\audio-yyyyMMdd-<id>.log` 一行，含丢包率、PLC 缺包/欠载、抖动缓冲深度/目标、播放缓冲与见底次数、目标/实测码率、收发节拍抖动、GC 暂停、队列深度、NACK 命中率；设置面板可一键导出。
- **线程模型**：采集回调只把 PCM 入队（`ConcurrentQueue`），独立发送线程按 20ms 节拍编码分发并统计节拍抖动；UDP 收发、解码混音、状态统计、UI 渲染彼此独立，主线程不做统计计算。

## 6. AI 降噪管线

当前实现为纯 CPU 时域降噪（48kHz / 20ms 单声道）：高通 → 噪声底跟踪 → 平滑门限 → 增益/AGC → VAD，运行在采集侧，额外占用极低。

设置中提供开关与三档强度：

| 档位 | 门限 | 静音压制 | 说明 |
|---|---|---|---|
| 轻度 | 1.7× 噪声底 | 0.5 | 默认（避免削人声、保留自然度） |
| 标准 | 2.4× 噪声底 | 0.22 | 一般环境 |
| 强力 | 3.2× 噪声底 | 0.06 | 强噪声环境，尾音更干净 |

关闭后完全旁路（仍计算电平与 VAD）。RNNoise / DeepFilterNet 仍可作为后续替换实现，接口与档位保持不变。

## 7. 模块划分

```
server/                      Go 信令服务器
  cmd/ovo-server/            入口：HTTP + WS + STUN/TURN 生命周期
  internal/config/           配置（端口、TURN 密钥、容量上限、反代信任）
  internal/signal/           Hub(Guild/Channel) / Client 读写泵 / 协议 DTO / 图片压缩
    assets/headers|avatars   内置头图与头像（go:embed）
  internal/turnserver/       内嵌 pion/turn（STUN Binding 同端口复用）
  internal/icecreds/         TURN 临时凭证 HMAC 签发与校验
  internal/admin/            后台管理（登录、概览、改密，Go html/template 内嵌）
    templates/               后台页面，无外部静态资源

client/src/VoxMesh.Client/   Windows 桌面端 (.NET 10 / WPF, MVVM, AssemblyName Ovo.Client)
  Models/                    协议 DTO 与界面模型
  Services/SignalingClient   WebSocket 传输层
  Services/VoiceSession      连接与房间/频道状态机
  Services/SelfTest          无界面端到端自检（--selftest）
  ViewModels/                MainViewModel：命令、背景、房间号/密码/头像
  Views/                     MainWindow 三栏布局 + OverlayWindow 悬浮窗
  Networking/                M2: StunClient / TurnClient / IceAgent / PeerLink / Crypto
  Audio/                     M2: IAudioSource / IAudioSink / IAudioCodec / JitterBuffer
  Denoise/                   M4: INoiseSuppressor + RnnoiseSuppressor

client/android/              Android 客户端（已停止维护，仅保留历史代码）
  java/cn/iqovo/v/net        WsClient（自写 RFC6455）/ Signaling / MediaApi
  java/cn/iqovo/v/audio      OpusCodec(MediaCodec) / Denoiser / VoiceEngine
  java/cn/iqovo/v/ui         MainActivity / ImageLoader / ToggleSwitch / OverlayService
```

依赖方向：`Views → ViewModels → Services → Networking/Audio`，底层模块不反向依赖 UI，便于后续抽出独立类库或复用为 CLI。

## 8. 后台管理

- 地址 `/admin/`，默认账号取 `ovo.json` 的 `admin.username`，默认密码为该用户名 + `123456`，首次启动自动生成 `data/admin.json`（bcrypt 哈希，0600 权限）。
- 支持登录、退出、修改密码（改密后其他会话失效）；登录失败 5 次锁定 60 秒，会话 2 小时滑动续期。
- 概览页展示房间数、在线成员、堆内存、进程占用与协程数，5 秒自动刷新；页面无外部静态资源，单进程零额外服务。

## 9. 资源占用策略

| 位置 | 措施 |
|---|---|
| 服务端 | 单进程承载信令 + STUN/TURN；无数据库，用户与房间落 JSON 文件（原子写）；空房保留以支持重新登录；WebSocket 发送队列满即断开慢客户端；GC 保持默认（低分配模型：复用缓冲、小消息） |
| 管理后台 | 模板启动时预解析，页面无 JS/图片，meta refresh 5s，避免轮询开销 |
| 客户端 | 头像与头图均为 60×60 / 100×100 小图，服务端预压缩，客户端只做内存缓存；背景图解码限制宽度 1920 并 Freeze；信令复用 8KB 缓冲；界面无持续动画 |
| 后续 | Opus 编解码零拷贝、PCM 环形缓冲、按需解码非活跃成员音频 |

## 10. Windows Server 部署

1. 将 `ovo-server.exe` 与 `ovo.json` 放在 `C:\OVO`，`httpAddr` 设 `:81`（双栈），`publicIp` 填客户端可达 IP（IPv6 直接填 IPv6，双栈可用逗号分隔），`turn.secret` 可留空（启动自动生成随机密钥），中继范围写入 `turn.relayPortRange`。
2. 用管理员 PowerShell 注册服务并设为开机自启：

```powershell
sc.exe create OVO binPath= "C:\OVO\ovo-server.exe" start= auto DisplayName= "OVO Voice Server"
sc.exe start OVO
```

3. 防火墙放行入站 TCP 81、UDP 3478、TCP 3478、UDP 40000-40100；`netsh` 规则默认同时覆盖 IPv4/IPv6，云服务器同步放行安全组。
4. 管理后台 `http://服务器IP:81/admin/`（IPv6：`http://[地址]:81/admin/`），根路径 `/` 自动跳转到后台；不提供官网与下载页。
5. Windows 客户端服务地址填写 `ws://服务器IP:81/ws` 或 `ws://[IPv6]:81/ws`（当前构建已内置）。
6. 完整步骤见 `docs/DEPLOY-WINDOWS.md`（Linux/宝塔部署见 `docs/DEPLOY-BAOTA.md`）。

## 11. 里程碑

| 阶段 | 内容 | 验收 |
|---|---|---|
| **M0（本轮）** | 架构 + Go 信令服务器（内嵌 STUN/TURN）+ WPF 客户端骨架（圆角半透明、自定义背景、房间→≤6 频道） | 双客户端连接、同房间同频道、成员列表实时同步、第 7 个频道被拒 |
| M1 | 双人 LAN 语音：采集/播放 + Opus + UDP 直连 | 同一交换机下通话，延迟 < 100ms |
| M2 | STUN 打洞 + 候选交换 + 加密 | 跨 NAT 双人通话，日志可见候选对选择 |
| M3 | TURN 兜底 + 4~8 人网状 + 抖动缓冲 | 对称 NAT 自动中继；8 人频道稳定 |
| M4 | RNNoise + AEC + AGC + VAD | 噪声环境可懂度提升，外放无啸叫 |
| M5 | 设备热切换、断线重连、房间持久化、安装包 | 拔插耳机不断会；弱网自动降码率 |
| M6 | 8 人以上 SFU、屏幕共享、服务端混音 | 20 人房间可用 |
