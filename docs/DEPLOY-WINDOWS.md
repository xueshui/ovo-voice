# OVO 服务端 Windows Server 2022 部署

适用：Windows Server 2022 Datacenter 中文版 x64，服务端包含信令、STUN/TURN 与管理后台（不再提供官网与下载按钮页面）。

- 对外端口：默认示例 **TCP 81**（HTTP / WebSocket / 管理后台）、**UDP 3478 与 TCP 3478**（STUN/TURN）、**UDP 40000-40100**（TURN 中继端口范围）；这些端口都能在 `ovo.json` 中修改，改后防火墙、安全组与访问地址需同步替换
- 客户端连接：客户端内置默认地址，也可在登录页右下角的齿轮「服务器设置」，或「设置 → 系统 → 服务器地址」直接填 `服务器IP:<httpAddr端口>`（IPv6 用方括号，示例 81），会自动补全 `ws://` 与 `/ws`；也接受完整的 `ws://…/ws` 或 `http://…` 写法；留空则使用内置服务器；连接失败时客户端会弹窗要求填写
- 纯局域网部署：请优先参考 `DEPLOY-LAN.md`，把 `ovo.json` 的 `lanMode` 设为 `true`，无需公网 IP、端口映射或 STUN 探测
- 端口下发：TURN 的 UDP/TCP 端口与中继范围由服务端通过 `GET /api/runtime` 下发，客户端只需填写 WebSocket 地址，改 TURN 端口后两端都不用改
- 管理后台：`http://[IPv6地址]:<httpAddr端口>/admin/`（示例 81），需在浏览器手动输入完整路径
- 根路径 `/` 不再自动跳转管理页；后台路由默认 `/admin`，可在 `ovo.json` 的 `admin.path` 或后台概览页修改
- 服务端默认**双栈监听**：TCP 81 同时接受 IPv4/IPv6，STUN/TURN 在 3478 上同时监听两族；`publicIp` 留空会自动探测公网 IPv4/IPv6，也支持手动填写 IPv4、IPv6 或两者并存
- 中继端口固定为 `turn.relayPortRange` 配置的范围，避免安全组放开全部高端口

## 1. 准备文件

1. 新建目录 `C:\OVO`。
2. 从 [服务端下载页](https://silver.yukaidi.com/s/V79Ohl) 获取 [ovo-server.exe](https://silver.yukaidi.com/s/V79Ohl)、[ovo.example.json](https://silver.yukaidi.com/s/V79Ohl) 与 [SHA256SUMS.txt](https://silver.yukaidi.com/s/V79Ohl)。
3. 复制示例配置：`copy C:\OVO\ovo.example.json C:\OVO\ovo.json`。
4. Windows 客户端：从 [客户端下载页](https://silver.yukaidi.com/s/Jg7wtz) 获取 [ovo-client.exe](https://silver.yukaidi.com/s/Jg7wtz)（单文件、免安装）。客户端内置默认服务器地址，也可在登录页右下角的齿轮或「设置 → 系统 → 服务器地址」手动修改，或在连接失败弹窗中填写。
   > 安卓端已停止维护，本部署文档与本次 IPv6 适配只覆盖 Windows 客户端与服务端。
5. 用记事本编辑 `C:\OVO\ovo.json`，至少修改：

```json
{
  "httpAddr": ":81",
  "dataDir": "data",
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
  "limits": { "maxRooms": 512, "maxPerRoom": 16 },
  "proxy": { "trustProxy": true, "allowedOrigins": "" },
  "admin": { "path": "/admin", "username": "iqovocn" }
}
```

说明：

- 配置文件固定读取 **exe 同目录** 的 `ovo.json`；`dataDir` 写相对路径时也以 exe 目录为基准，服务以系统账号运行时不会跑偏。
- `httpAddr` 写 `:81`、`0.0.0.0:81` 或 `[::]:81` 都会展开为双栈监听；写 `127.0.0.1:81` 则只监听本机 IPv4。**端口可自定义**（示例统一用 81）；改成其他端口时，防火墙与安全组放行、客户端服务器地址、后台访问地址要全部改成同一端口。
- `publicIp` 留空时，服务端会自动探测本机出口的公网 IPv4 与 IPv6；即使只配置了 IPv4，探测到的公网 IPv6 也会一并下发给客户端用于打洞。有固定公网地址时也可手动填写：
  - 纯 IPv6 服务器：直接填 IPv6，例如 `"publicIp": "2001:db8::1"`，带不带方括号都行。
  - 同时有公网 IPv4 与 IPv6：用英文逗号分隔，例如 `"publicIp": "203.0.113.10, 2001:db8::1"`，服务端会同时下发两族 ICE 地址。
  - 纯内网部署：填内网 IP，确保客户端可达，否则 TURN 不可用。
- TURN 端口与中继范围由 `GET /api/runtime` 下发（`turn.udpPort` / `turn.tcpPort` / `turn.relayPortRange`）；客户端只填写 WebSocket 地址，无需写死 TURN 端口。
- `turn.secret` 为 TURN 临时凭证签名密钥：
  - 服务端首次启动自动生成 `ovo.json` 时，会直接写入随机长密钥（48 位十六进制），无需手工替换。
  - 示例中留空：启动时会自动生成临时随机密钥，重启后变化；已有配置文件不会被改写，建议自行填入随机长字符串。
- `turn.relayPortRange` 固定 TURN 中继 UDP 端口范围，格式 `起始-结束`：
  - 只在范围内分配，不会使用范围外的端口，安全组按这段 UDP 放行即可。
  - 范围耗尽时客户端收到明确的分配失败（服务端日志提示「TURN 中继端口范围 X-Y 已耗尽」），需扩大范围或减少并发频道。
  - 留空表示不限制（由系统随机分配高端口），不便于安全组收敛，不建议公网使用。
  - 按每路语音约 1 个中继端口估算：`范围长度 ≥ 同时在线的中继会话数`，示例 101 个端口约可支撑百级并发。
- 首次启动会自动创建 `C:\OVO\data\admin.json`，默认管理员取 `ovo.json` 的 `admin.username`，默认密码为该用户名 + `123456`，登录后立即修改密码。

## 2. 注册 Windows 服务（开机自启）

以**管理员身份**打开 PowerShell，执行：

```powershell
sc.exe create OVO binPath= "C:\OVO\ovo-server.exe" start= auto DisplayName= "OVO Voice Server"
sc.exe description OVO "OVO 纯语音服务端（信令 + STUN/TURN + 管理后台）"
sc.exe start OVO
```

常用维护命令：

```powershell
sc.exe query OVO
sc.exe stop OVO
sc.exe start OVO
sc.exe delete OVO
```

> `sc.exe` 创建的服务不会捕获程序 stdout，也不会在崩溃后自动重启。若需要日志和自动拉起，建议用 NSSM 注册（可选）：
>
> ```powershell
> nssm install OVO "C:\OVO\ovo-server.exe"
> nssm set OVO AppDirectory "C:\OVO"
> nssm set OVO Start SERVICE_AUTO_START
> nssm set OVO AppStdout "C:\OVO\server.log"
> nssm set OVO AppStderr "C:\OVO\server.log"
> nssm set OVO AppRotateFiles 1
> nssm start OVO
> ```

修改 `ovo.json` 后需重启服务：`sc.exe stop OVO; sc.exe start OVO`。

## 3. 防火墙放行

管理员 PowerShell 执行（Windows 防火墙入站规则）：

```powershell
netsh advfirewall firewall add rule name="OVO HTTP 81" dir=in action=allow protocol=TCP localport=81
netsh advfirewall firewall add rule name="OVO TURN UDP 3478" dir=in action=allow protocol=UDP localport=3478
netsh advfirewall firewall add rule name="OVO TURN TCP 3478" dir=in action=allow protocol=TCP localport=3478
netsh advfirewall firewall add rule name="OVO TURN Relay UDP 40000-40100" dir=in action=allow protocol=UDP localport=40000-40100
```

- 若使用云服务器（阿里云/腾讯云/华为云等），还需在控制台**安全组**放行：**TCP `<httpAddr端口>`（示例 81）**、**UDP 3478**、**TCP 3478**、**UDP 40000-40100**（中继范围与 `turn.relayPortRange` 保持一致）。
- 中继端口范围只需放行 UDP；TURN over TCP 仅用于客户端到服务端的 3478 连接，媒体中继仍走 UDP。
- 上述 `netsh` 规则默认同时匹配 IPv4 与 IPv6，无需为 IPv6 另建规则；若手工用图形界面建规则，协议仍选 TCP/UDP、端口不变即可。
- 只允许受信网络访问时，可在规则中加 `remoteip=你的网段`，避免管理后台暴露给所有人。
- 管理后台走明文 HTTP，公网部署请使用强密码；如条件允许，可后续加 Nginx/Caddy 做 TLS 反向代理。

### 纯 IPv6 环境补充

1. 服务器需要有全局 IPv6 地址与默认路由（`ipconfig` 能看到 `2001:` / `240e:` 等开头地址）。
2. `publicIp` 可留空由服务端自动探测，也可填该 IPv6：`"publicIp": "2001:db8::1"`；`httpAddr` 保持 `:81`。
3. STUN/TURN 会自动监听 `[::]:3478` 与 `[::]:中继范围`，无需额外配置；若服务器同时有 IPv4，可写成双地址列表。
4. 客户端直接填 `[2001:db8::1]:<httpAddr端口>`（IPv6 方括号必填，示例 81），管理后台用 `http://[2001:db8::1]:<httpAddr端口>/admin/`。
5. Windows 默认已启用 IPv6；如被组策略/网卡属性禁用，需先启用后再启动服务。

## 4. 验证

在服务器本机：

```powershell
curl.exe http://127.0.0.1:81/healthz   # 81 为示例端口，改为实际 httpAddr
curl.exe "http://[::1]:81/healthz"
Test-NetConnection 127.0.0.1 -Port 81
```

- `/healthz` 返回 `{"status":"ok",...}`；两条都能通说明 IPv4/IPv6 双栈监听正常（`[::1]` 不通时检查系统是否启用 IPv6）。
- 浏览器打开 `http://服务器IP:<httpAddr端口>/admin/`（IPv6：`http://[IPv6地址]:<httpAddr端口>/admin/`，示例 81），用默认账号登录并改密。
- Windows 客户端在登录页右下角的齿轮或「设置 → 系统 → 服务器地址」直接填 `[IPv6]:<httpAddr端口>`（方括号必填，或使用内置默认地址）；TURN 端口由服务端下发，客户端无需配置。
- 语音跨公网需要 TURN：确认 `publicIp` 正确，且 UDP/TCP 3478、UDP 40000-40100 已放行。
- 启动日志应出现：`STUN/TURN 已启动 ... relayPorts=40000-40100`。

## 5. 升级

1. `sc.exe stop OVO`。
2. 覆盖 `C:\OVO\ovo-server.exe`（保留 `ovo.json` 与 `data` 目录）。
3. `sc.exe start OVO`。

## 6. 常见问题

| 现象 | 处理 |
|---|---|
| 客户端连不上 | 确认服务已启动、客户端端口与 `httpAddr` 一致、防火墙与安全组已放行该 TCP 端口 |
| IPv6 地址连不上 | 直接填 `[2001:db8::1]:<端口>`（方括号必填）；确认服务器 IPv6 可路由、防火墙已放行 |
| 能连上但语音不通 | 检查 `publicIp` 是否为客户端可达 IP（IPv6 环境填 IPv6），UDP/TCP 3478 与 UDP 中继范围是否放行 |
| 中继分配失败/提示范围耗尽 | 扩大 `turn.relayPortRange`，并同步在防火墙与安全组放行新的 UDP 范围 |
| Windows 客户端连不上 | 在「设置 → 系统 → 服务器地址」确认地址与端口（IPv6 加方括号），并确认服务端 `httpAddr`、防火墙已放行 |
| 管理后台打不开 | 在浏览器手动访问 `http://服务器IP:<httpAddr端口>/admin/`（IPv6 加方括号），确认该端口已放行 |
| 修改配置不生效 | `ovo.json` 必须与 exe 同目录，改完重启服务 |
