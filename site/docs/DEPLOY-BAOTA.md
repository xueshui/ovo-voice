# OVO 服务端宝塔面板部署

适用：`你的域名`（HTTPS） + WebSocket `wss://你的域名/ws` + TURN UDP 3478。

> 端口由服务端 `ovo.json` 决定，并通过 `GET /api/runtime` 自动下发给客户端（TURN UDP/TCP 端口、中继端口范围、IPv4/IPv6 支持与自动探测到的 IPv6 公网地址）。客户端无需写死端口，改端口后只需放行对应端口即可。下文出现的 3478、40000-40100 均为默认示例。

> Windows Server 2022 部署请见 `docs/DEPLOY-WINDOWS.md`；纯局域网部署请见 `docs/DEPLOY-LAN.md`（`lanMode: true`）。服务端只包含信令、STUN/TURN 与管理后台，不再提供官网与下载按钮页面。

服务端全部配置来自**程序同目录的 `ovo.json`**，启动时不再读取任何命令行参数。

## 0. 选择 Linux 包

| 文件 | 适用架构 |
|---|---|
| `ovo-server-linux-amd64` | x86_64 云服务器（绝大多数宝塔主机） |
| `ovo-server-linux-arm64` | ARM64（如华为鲲鹏、部分轻量云） |

在服务器执行 `uname -m`：输出 `x86_64` 选 amd64，输出 `aarch64` / `arm64` 选 arm64。静态编译，无外部动态库依赖。

## 1. 上传与启动

1. 宝塔「文件」中新建目录，例如 `/www/wwwroot/ovo`。
2. 从 `https://silver.yukaidi.com/s/V79Ohl` 获取对应架构的二进制、`ovo.example.json` 与 `SHA256SUMS.txt`，上传后把二进制重命名为 `ovo-server`。
3. 把示例配置复制为正式配置：`cp ovo.example.json ovo.json`，编辑 `ovo.json`（`publicIp` 可留空，服务端会自动探测公网 IPv4/IPv6；`turn.secret` 可留空，启动时自动生成随机密钥）。
4. 给执行权限：`chmod +x ovo-server`。
5. 在宝塔「进程守护管理器」中添加进程：
   - 启动命令：`/www/wwwroot/ovo/ovo-server`（**不需要任何参数**）
   - 运行目录：`/www/wwwroot/ovo`
   - 进程数：1
6. 修改 `ovo.json` 后，在进程守护里「重启」一次生效。
7. 首次启动会生成 `data/admin.json`，管理后台需在浏览器手动访问 `http://服务器IP:<httpAddr端口><admin.path>/`，示例 `http://服务器IP:81/admin/`（套 Nginx 时用 `https://你的域名<admin.path>/`）。默认管理员取 `ovo.json` 的 `admin.username`（示例 `iqovocn`），默认密码为该用户名 + `123456`，登录后立即修改。

> 配置文件位置固定为「`ovo-server` 可执行文件所在目录 / `ovo.json`」。如果启动时找不到该文件，程序会自动生成一份默认配置并继续启动，日志会提示路径；建议始终显式上传并维护 `ovo.json`。
>
> `dataDir` 写相对路径时，以**可执行文件所在目录**为基准，不受进程运行目录影响。

## 2. 示例配置 `ovo.json`

```json
{
  "httpAddr": ":81",
  "dataDir": "data",
  "lanMode": false,
  "publicIp": "",
  "turn": {
    "udpAddr": ":3478",
    "tcpAddr": ":3478",
    "port": 3478,
    "realm": "ovo",
    "secret": "",
    "relayPortRange": "40000-40100",
    "credTtlMinutes": 10
  },
  "limits": {
    "maxRooms": 512,
    "maxPerRoom": 16
  },
  "proxy": {
    "trustProxy": true,
    "allowedOrigins": ""
  },
  "admin": {
    "path": "/admin",
    "username": "iqovocn"
  }
}
```

| 字段 | 说明 |
|---|---|
| `httpAddr` | 信令 HTTP / WebSocket 监听地址，`:81` 表示所有网卡 81；宝塔反代时建议 `127.0.0.1:81` |
| `dataDir` | 数据目录（管理后台配置、自定义头图）；相对路径基于可执行文件目录 |
| `lanMode` | 内网（局域网）模式，默认 `false`。设为 `true` 时不做公网地址与 STUN 探测，直接把本机局域网地址与监听端口下发给客户端，用于信令、打洞与 TURN 中继；适合纯内网 / 家庭局域网部署。详见下方说明 |
| `publicIp` | 服务器公网 IP，用于下发 STUN/TURN 地址；留空自动探测公网 IPv4 与 IPv6（即使只填 IPv4，探测到的 IPv6 也会一并下发）；也支持手动填写 IPv4、IPv6（带不带方括号均可），双栈可写 `"203.0.113.10, 2001:db8::1"` |
| `turn.udpAddr` / `turn.tcpAddr` | STUN/TURN 本地监听地址，默认 `:3478` |
| `turn.port` | 下发给客户端的 TURN 端口；与监听端口不同时用于 NAT 端口映射 |
| `turn.realm` | TURN realm，默认 `ovo` |
| `turn.secret` | TURN 临时凭证签名密钥；自动生成的默认配置会直接写入随机长密钥，示例留空时启动自动生成临时随机密钥（重启会变化），已有配置不会被改写 |
| `turn.relayPortRange` | TURN 中继 UDP 端口范围，格式 `起始-结束`（如 `40000-40100`）；只在此范围内分配，范围耗尽会明确拒绝，便于安全组按范围放行；留空表示不限制 |
| `turn.credTtlMinutes` | TURN 临时凭证有效期（分钟） |
| `limits.maxRooms` / `limits.maxPerRoom` | 房间数上限 / 单房间人数上限 |
| `proxy.trustProxy` | 是否信任 Nginx 的 `X-Real-IP` / `X-Forwarded-For`，宝塔反代保持 `true` |
| `proxy.allowedOrigins` | WebSocket Origin 白名单，逗号分隔；留空不校验 |
| `admin.path` | 管理页路由前缀，默认 `/admin`；也可登录后台在概览页修改，修改后写回 `ovo.json` |
| `admin.username` | 首次启动创建的管理员用户名（示例 `iqovocn`）；默认密码 = 该用户名 + `123456` |

### 内网（局域网）模式

把 `lanMode` 设为 `true` 后重启服务端即可：

```json
{ "httpAddr": ":81", "lanMode": true, "publicIp": "" }
```

- 服务端不再请求公网 STUN、也不探测公网 IP，直接把本机局域网地址（有 IPv6 时一并下发）与本机监听端口下发给客户端
- 信令、P2P 打洞、TURN 中继都使用这套局域网地址；`turn.port` 仍是客户端看到的 TURN 端口，`turn.udpAddr`/`tcpAddr` 是实际监听端口
- `publicIp` 在该模式下被忽略（即使原来配置了公网地址，也只用局域网地址）
- 客户端登录页右下角齿轮或「设置 → 系统 → 服务器地址」直接填 `192.168.1.10:81`、`192.168.1.10:81/ws` 或 `http://192.168.1.10:81/` 都能连上（无需 `ws://` 前缀）
- 局域网内其他设备需能访问 81 与 TURN 端口，Windows 请在防火墙放行对应入站规则
- 关闭 `lanMode`（`false`）即恢复公网行为

## 3. 网站与反向代理（面板操作）

1. 宝塔「网站」→ 添加站点，域名填 `你的域名`，开启 SSL（Let's Encrypt）。
2. 进入该站点 →「反向代理」→ 添加反向代理：
   - 代理名称：`ovo`
   - 目标 URL：`http://127.0.0.1:81`（与 `httpAddr` 保持一致）
   - 发送域名：`$host`
   - 缓存：关闭
3. 保存后打开该反向代理的「配置文件」，确认有如下两行（宝塔默认会加，若没有请补上并保存）：
   - `proxy_set_header Upgrade $http_upgrade;`
   - `proxy_set_header Connection "upgrade";`
4. 确认代理会透传真实 IP（默认配置已包含）：
   - `proxy_set_header X-Real-IP $remote_addr;`
   - `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`
5. 不需要为 WebSocket 单独开端口，443 由 Nginx 升级转发到 `httpAddr`。
6. Markdown 文档默认由站内 [docs/view.html](view.html) 内联渲染，不会弹下载。若希望直接打开 `docs/*.md` 地址也在浏览器内显示，请在站点配置的 `server` 段补充（宝塔默认 mime 表没有 `.md`，否则会按 `application/octet-stream` 触发下载）：
   ```nginx
   types { text/markdown md markdown; }

   location ~* \.(md|markdown)$ {
       charset utf-8;
       add_header Content-Disposition "inline" always;
   }
   ```
   保存后重载 Nginx，`curl -I https://你的域名/docs/DEPLOY-BAOTA.md` 应返回 `Content-Type: text/markdown; charset=utf-8` 且没有 `attachment`。

## 4. 防火墙与安全组

1. 放行 TCP 443（网站与 wss）；若不套 Nginx、直接对外提供 HTTP/WS，则按实际 `httpAddr` 放行（当前部署为 TCP 81）。
2. **单独放行 UDP 3478**（TURN/STUN 直连），TCP 3478 可选；TURN 不经过 Nginx。
3. **放行 TURN 中继 UDP 范围**，如 `40000-40100`，与 `turn.relayPortRange` 保持一致；这是媒体中继端口，必须直连服务器。
4. 若云厂商有安全组，同样放行 UDP 3478 与中继 UDP 范围。
5. `publicIp` 留空时服务端会自动探测公网 IPv4/IPv6；手动填写时必须是公网可达地址，否则客户端拿到的 TURN 地址不可达。
6. 纯 IPv6 服务器：给域名加 AAAA 记录，`publicIp` 可留空自动探测或填 IPv6，并确认宝塔站点与 Nginx 监听 `[::]:443`；客户端可直接填 `[IPv6]:<httpAddr端口>`（自动补全 `ws://` 与 `/ws`），走 TLS 时填 `wss://域名/ws`。STUN/TURN 会自动在 IPv6 上监听，安全组需放行 UDP 3478 与中继范围（IPv6）。

## 5. 改端口示例

### 5.1 信令端口

编辑 `ovo.json`：

```json
"httpAddr": "127.0.0.1:9000"
```

重启进程，并把宝塔反向代理目标 URL 改为 `http://127.0.0.1:9000`，WebSocket 升级头不变。

若不走 Nginx、直接对外暴露，客户端直接填 `服务器IP:9000`（自动补全为 `ws://服务器IP:9000/ws`；端口与 `httpAddr` 一致、可自定义）；服务端本身不提供 TLS，公网建议保留 Nginx + 443（`wss://域名/ws`）。

### 5.2 TURN / STUN 端口

```json
"turn": {
  "udpAddr": ":5349",
  "tcpAddr": ":5349",
  "port": 5349
}
```

- 这三个端口字段要一起改，并放行防火墙 **UDP 5349**（需要 TCP 中继再放行 TCP 5349）。
- `port` 可用于公网映射：本机监听 3478、公网映射 40000 时，`udpAddr`/`tcpAddr` 保持 `:3478`，`port` 写 `40000`。
- 修改后无需改 Nginx，客户端连接后会通过 `GET /api/runtime` 与 `welcome.iceServers` 自动拿到新端口。

## 6. 验证

- 浏览器打开 `https://你的域名/healthz`，返回 `{"status":"ok",...}`。
- 管理后台需手动访问 `http://服务器IP:<httpAddr端口><admin.path>/`（套 Nginx 时用 `https://你的域名<admin.path>/`；根路径不再自动跳转），服务端不再提供官网与下载页；路由可在 `admin.path` 或后台概览页修改。
- 客户端填 `服务器IP:端口`（自动补全 `ws://` 与 `/ws`）或 `wss://你的域名/ws` 能连接并创建房间。
- 首页房间号搜索、密码加入、头像与头图上传正常。
- 进程日志应出现：`已加载配置 path=/www/wwwroot/ovo/ovo.json ...`。
