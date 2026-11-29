# OVO 内网（局域网）部署教程

适用：家庭、办公室、机房等纯局域网环境，没有公网 IP、不做端口映射，只让同一网络内的设备语音。

开启内网模式后，服务端不再请求公网 STUN、也不探测公网 IP，而是直接把本机局域网地址与监听端口下发给客户端；信令、P2P 打洞与 TURN 中继都使用这套局域网地址。需要公网访问时请关闭 `lanMode`，改用 `DEPLOY-WINDOWS.md` 或 `DEPLOY-BAOTA.md`。

> 客户端与服务端无需特殊版本，能正常登录、进房、通话即可；建议两端使用同一版本。

## 1. 准备

1. 一台常开的服务器或电脑运行服务端（Windows x64、Linux amd64 / arm64）。
2. 服务器与所有客户端连接**同一个局域网 / 同一网段**。
3. 给服务器设置**固定内网 IP**（静态 IP 或路由器 DHCP 保留），避免重启后地址变化导致客户端连不上。
4. 规划端口（均可在 `ovo.json` 中修改）：

| 端口 | 协议 | 用途 |
|---|---|---|
| 81 | TCP | HTTP / WebSocket 信令、网页管理后台（示例值） |
| 3478 | UDP + TCP | STUN / TURN |
| 40000-40100 | UDP | TURN 中继端口范围（示例值） |

## 2. 配置 `ovo.json`

把下载的 `ovo.example.json` 复制为 `ovo.json`，与可执行文件放在同一目录，至少修改为：

```json
{
  "httpAddr": ":81",
  "dataDir": "data",
  "lanMode": true,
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

- `lanMode` 设为 `true` 是内网模式的唯一开关；设为 `false` 即恢复公网行为。
- `publicIp` 在内网模式下被忽略，留空即可，即使原来配置了公网地址也只下发局域网地址。
- 服务端使用**默认路由所在网卡**的局域网地址（IPv4 与 IPv6 各取一个）。服务器有多块网卡或开着 VPN / 虚拟网卡时，请确认默认路由指向客户端所在的局域网；否则可临时关闭 `lanMode`，在 `publicIp` 中手动填写要给客户端使用的内网 IP。
- `httpAddr` 可写 `:81`、`0.0.0.0:81` 或 `[::]:81`（双栈监听）；改成其他端口时，防火墙放行与客户端填写的端口要同步替换。
- `turn.relayPortRange` 至少覆盖“同时在线的中继会话数”；局域网内多数情况会 P2P 直连，中继只作兜底，示例 101 个端口足够日常使用。
- `turn.secret` 留空时启动会自动生成随机密钥；已有配置文件不会被改写，生产环境建议填入随机长字符串。
- 首次启动会创建 `data/admin.json`：默认管理员取 `admin.username`（示例 `iqovocn`），默认密码为该用户名 + `123456`，登录后台后立即修改。

## 3. 启动服务端

### Windows

1. 新建目录 `C:\OVO`，放入 `ovo-server.exe` 与 `ovo.json`。
2. 直接双击 `ovo-server.exe`，或在 PowerShell 中运行 `C:\OVO\ovo-server.exe`。
3. 需要开机自启时，以管理员身份执行：

```powershell
sc.exe create OVO binPath= "C:\OVO\ovo-server.exe" start= auto DisplayName= "OVO Voice Server"
sc.exe start OVO
```

### Linux

1. 上传 `ovo-server-linux-amd64`（或 arm64）与 `ovo.json` 到同一目录，例如 `/opt/ovo`。
2. 赋予执行权限并启动：

```bash
cd /opt/ovo
chmod +x ovo-server-linux-amd64
./ovo-server-linux-amd64
```

3. 需要常驻时可用 systemd（示例）：

```ini
[Unit]
Description=OVO Voice Server
After=network-online.target

[Service]
WorkingDirectory=/opt/ovo
ExecStart=/opt/ovo/ovo-server-linux-amd64
Restart=always

[Install]
WantedBy=multi-user.target
```

保存为 `/etc/systemd/system/ovo.service` 后执行 `systemctl daemon-reload && systemctl enable --now ovo`。

启动日志应出现 `内网（局域网）模式已启用`，并打印实际下发的局域网地址。

## 4. 放行局域网端口

### Windows 防火墙（管理员 PowerShell）

```powershell
netsh advfirewall firewall add rule name="OVO HTTP 81" dir=in action=allow protocol=TCP localport=81
netsh advfirewall firewall add rule name="OVO TURN UDP 3478" dir=in action=allow protocol=UDP localport=3478
netsh advfirewall firewall add rule name="OVO TURN TCP 3478" dir=in action=allow protocol=TCP localport=3478
netsh advfirewall firewall add rule name="OVO TURN Relay UDP 40000-40100" dir=in action=allow protocol=UDP localport=40000-40100
```

### Linux

```bash
# ufw
sudo ufw allow 81/tcp
sudo ufw allow 3478/tcp
sudo ufw allow 3478/udp
sudo ufw allow 40000:40100/udp

# firewalld
sudo firewall-cmd --permanent --add-port=81/tcp
sudo firewall-cmd --permanent --add-port=3478/tcp
sudo firewall-cmd --permanent --add-port=3478/udp
sudo firewall-cmd --permanent --add-port=40000-40100/udp
sudo firewall-cmd --reload
```

内网部署**不需要**在路由器上做端口映射。

## 5. 客户端连接

1. 客户端与服务器接入同一局域网。
2. 打开客户端，在登录页**右下角的齿轮**点击「服务器设置」，或进入「设置 → 系统 → 服务器地址」。
3. 填写服务器的局域网地址，例如 `192.168.1.10:81`：
   - 不用写 `ws://`，客户端会自动补全 `ws://` 与 `/ws`；
   - 也接受 `ws://192.168.1.10:81/ws`、`http://192.168.1.10:81/` 等完整写法；
   - IPv6 使用方括号，例如 `[fd00::10]:81`；不建议使用 `fe80::` 链路本地地址（需要网卡标识，容易失败）。
4. 保存后回到登录页登录或注册账号。
5. 地址**留空**表示使用内置公网服务器；想切回内网时重新填写即可。

## 6. 验证

在服务器本机：

```powershell
curl.exe http://127.0.0.1:81/healthz   # 81 为示例端口
```

```bash
curl http://127.0.0.1:81/healthz
```

- 返回 `{"status":"ok",...}` 说明信令服务正常。
- 浏览器打开 `http://服务器局域网IP:81/admin/`，用默认管理员登录并改密。
- 用第二台设备（另一台电脑 / 手机热点外的同网设备）登录同一服务器，创建房间并进入频道，互相说话；成员卡片显示「直连」即 P2P 打洞成功，显示「中继」也能正常通话。

## 7. 常见问题

| 现象 | 处理 |
|---|---|
| 客户端连不上服务器 | 确认服务器已启动、客户端填写的是服务器**当前**局域网 IP 与 `httpAddr` 端口、两者在同一网段；检查 Windows 防火墙或 Linux 防火墙是否放行 TCP 81 |
| 能连上但语音不通 | 放行 UDP 3478 与 UDP 中继范围；Windows 请确认当前网络配置文件（专用/公用）都允许入站；第三方安全软件也可能拦截 UDP |
| 服务器 IP 重启后变了 | 为服务器设置静态 IP 或在路由器做 DHCP 地址保留，然后客户端改填新地址 |
| 多网卡 / VPN / 虚拟机网卡导致连错地址 | 内网模式使用默认路由所在网卡的地址；禁用无关虚拟网卡，或关闭 `lanMode` 后在 `publicIp` 中手动填写要给客户端使用的内网 IP |
| 跨网段 / VLAN 不通 | 内网模式只下发服务器本机地址；跨网段需保证路由可达并放行上述端口，否则请把服务端部署到客户端所在网段 |
| 访客 Wi-Fi 连不上 | 路由器可能开启了 AP 隔离 / 访客网络隔离，关闭隔离或改用主网络 |
| 想同时支持公网访问 | 把 `lanMode` 改回 `false`，按公网部署文档配置 `publicIp`、端口映射与安全组 |
| 管理后台打不开 | 手动访问 `http://服务器IP:81/admin/`（端口按实际 `httpAddr`），确认该 TCP 端口已放行 |
| 修改配置不生效 | `ovo.json` 必须与可执行文件同目录，修改后重启服务端 |

## 8. 安全提示

- 内网模式只面向局域网，**不要**把 81、3478 与中继端口映射到公网。
- 首次登录管理后台后立即修改默认密码。
- 访客网络建议开启 AP 隔离，避免访客设备直接访问内网服务。
- 服务器操作系统与 OVO 服务端保持更新；升级时覆盖可执行文件并保留 `ovo.json` 与 `data` 目录。
