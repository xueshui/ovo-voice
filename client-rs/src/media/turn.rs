use super::stun::*;
use crate::protocol::IceServer;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

enum Transport {
    Udp(UdpSocket),
    Tcp(Mutex<TcpStream>),
}

pub struct TurnClient {
    relay: Mutex<Option<SocketAddr>>,
    pub proto: String,
    pub server: SocketAddr,
    username: String,
    password: String,
    realm: Mutex<String>,
    nonce: Mutex<String>,
    key: Mutex<Vec<u8>>,
    transport: Transport,
    pending: Mutex<HashMap<[u8; 12], Sender<StunMessage>>>,
    permissions: Mutex<HashMap<SocketAddr, Instant>>,
    closed: AtomicBool,
    handler: Arc<dyn Fn(SocketAddr, Vec<u8>) + Send + Sync>,
    pub last_error: Mutex<String>,
}

struct TurnUrl {
    host: String,
    port: u16,
    tcp: bool,
}

fn parse_turn_url(raw: &str) -> Option<TurnUrl> {
    let lower = raw.trim().to_ascii_lowercase();
    if !lower.starts_with("turn:") {
        return None;
    }
    let tcp = lower.contains("transport=tcp");
    let mut value = &raw.trim()[5..];
    if let Some(index) = value.find('?') {
        value = &value[..index];
    }
    let (host, port_text) = if let Some(stripped) = value.strip_prefix('[') {
        let end = stripped.find(']')?;
        let host = stripped[..end].to_string();
        let port_text = stripped[end + 1..].trim_start_matches(':');
        (host, port_text.to_string())
    } else {
        let colon = value.rfind(':')?;
        (value[..colon].to_string(), value[colon + 1..].to_string())
    };
    let port = port_text.parse::<u16>().ok()?;
    Some(TurnUrl { host, port, tcp })
}

fn resolve(host: &str, port: u16, prefer_v6: bool) -> Option<SocketAddr> {
    let addrs: Vec<SocketAddr> = (host, port).to_socket_addrs().ok()?.collect();
    addrs
        .iter()
        .find(|addr| addr.is_ipv6() == prefer_v6)
        .or_else(|| addrs.first())
        .copied()
}

impl TurnClient {
    pub fn allocate(
        ice: &IceServer,
        handler: Arc<dyn Fn(SocketAddr, Vec<u8>) + Send + Sync>,
    ) -> Result<Arc<Self>, String> {
        let username = ice.username.clone().unwrap_or_default();
        let password = ice.credential.clone().unwrap_or_default();
        if username.is_empty() || password.is_empty() {
            return Err("TURN 未提供凭证".to_string());
        }
        let mut urls: Vec<TurnUrl> = ice
            .urls
            .iter()
            .filter_map(|url| parse_turn_url(url))
            .collect();
        // UDP 优先，其次 TCP
        urls.sort_by_key(|url| if url.tcp { 1 } else { 0 });
        let mut last_error = "没有可用的 TURN 地址".to_string();
        for url in urls {
            match Self::allocate_one(&url, &username, &password, handler.clone()) {
                Ok(client) => return Ok(client),
                Err(err) => {
                    last_error = format!("TURN {} 失败：{err}", if url.tcp { "TCP" } else { "UDP" });
                }
            }
        }
        Err(last_error)
    }

    fn allocate_one(
        url: &TurnUrl,
        username: &str,
        password: &str,
        handler: Arc<dyn Fn(SocketAddr, Vec<u8>) + Send + Sync>,
    ) -> Result<Arc<Self>, String> {
        let server = resolve(&url.host, url.port, false).ok_or_else(|| "无法解析 TURN 地址".to_string())?;
        let transport = if url.tcp {
            let stream = TcpStream::connect_timeout(&server, Duration::from_secs(6))
                .map_err(|err| format!("连接失败 {err}"))?;
            let _ = stream.set_nodelay(true);
            let _ = stream.set_read_timeout(None);
            Transport::Tcp(Mutex::new(stream))
        } else {
            let bind = if server.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
            let socket = UdpSocket::bind(bind).map_err(|err| format!("绑定失败 {err}"))?;
            socket
                .connect(server)
                .map_err(|err| format!("连接失败 {err}"))?;
            let _ = socket.set_read_timeout(Some(Duration::from_millis(200)));
            Transport::Udp(socket)
        };
        let client = Arc::new(Self {
            relay: Mutex::new(None),
            proto: if url.tcp { "tcp".into() } else { "udp".into() },
            server,
            username: username.to_string(),
            password: password.to_string(),
            realm: Mutex::new(String::new()),
            nonce: Mutex::new(String::new()),
            key: Mutex::new(Vec::new()),
            transport,
            pending: Mutex::new(HashMap::new()),
            permissions: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
            handler,
            last_error: Mutex::new(String::new()),
        });

        let reader = client.clone();
        std::thread::Builder::new()
            .name("ovo-turn-read".into())
            .spawn(move || reader.read_loop())
            .map_err(|err| format!("启动 TURN 读线程失败：{err}"))?;

        let request = StunMessage::new(ALLOCATE_REQUEST)
            .with(ATTR_REQUESTED_TRANSPORT, vec![17, 0, 0, 0])
            .with(ATTR_LIFETIME, 600u32.to_be_bytes().to_vec());
        let mut response = client.request(&request, false, Duration::from_millis(900))?;
        if response.is_error() && response.error_code() == 401 {
            let realm = response
                .get(ATTR_REALM)
                .map(|v| String::from_utf8_lossy(v).to_string())
                .unwrap_or_default();
            let nonce = response
                .get(ATTR_NONCE)
                .map(|v| String::from_utf8_lossy(v).to_string())
                .unwrap_or_default();
            *client.realm.lock().unwrap() = realm.clone();
            *client.nonce.lock().unwrap() = nonce;
            {
                use md5::{Digest, Md5};
                let mut hasher = Md5::new();
                hasher.update(format!("{username}:{realm}:{password}").as_bytes());
                *client.key.lock().unwrap() = hasher.finalize().to_vec();
            }
            response = client.request(&request, true, Duration::from_millis(1200))?;
        }
        if response.is_error() {
            let code = response.error_code();
            let error = format!("TURN Allocate 失败（{code}）");
            *client.last_error.lock().unwrap() = error.clone();
            client.close();
            return Err(error);
        }
        let relay_value = response
            .get(ATTR_XOR_RELAYED)
            .ok_or_else(|| "TURN 响应缺少中继地址".to_string())?;
        let relay = decode_xor_address(relay_value, &response.tid)
            .ok_or_else(|| "TURN 中继地址解析失败".to_string())?;
        *client.relay.lock().unwrap() = Some(relay);

        let keepalive = client.clone();
        std::thread::Builder::new()
            .name("ovo-turn-keep".into())
            .spawn(move || keepalive.keepalive_loop())
            .ok();
        Ok(client)
    }

    fn send_raw(&self, data: &[u8]) {
        match &self.transport {
            Transport::Udp(socket) => {
                let _ = socket.send(data);
            }
            Transport::Tcp(stream) => {
                if let Ok(mut stream) = stream.lock() {
                    let _ = stream.write_all(data);
                    let _ = stream.flush();
                }
            }
        }
    }

    fn request(
        &self,
        message: &StunMessage,
        auth: bool,
        timeout: Duration,
    ) -> Result<StunMessage, String> {
        let (tx, rx) = channel::<StunMessage>();
        self.pending.lock().unwrap().insert(message.tid, tx);
        let mut last_error = "TURN 请求超时".to_string();
        for _ in 0..3 {
            let mut request = message.clone();
            let key = if auth {
                let realm = self.realm.lock().unwrap().clone();
                let nonce = self.nonce.lock().unwrap().clone();
                request.set(ATTR_USERNAME, self.username.as_bytes().to_vec());
                request.set(ATTR_REALM, realm.into_bytes());
                request.set(ATTR_NONCE, nonce.into_bytes());
                Some(self.key.lock().unwrap().clone())
            } else {
                None
            };
            let encoded = request.encode(key.as_deref());
            self.send_raw(&encoded);
            match rx.recv_timeout(timeout) {
                Ok(response) => {
                    if response.is_error() && response.error_code() == 438 && auth {
                        if let Some(nonce) = response.get(ATTR_NONCE) {
                            *self.nonce.lock().unwrap() =
                                String::from_utf8_lossy(nonce).to_string();
                        }
                        continue;
                    }
                    self.pending.lock().unwrap().remove(&message.tid);
                    return Ok(response);
                }
                Err(_) => {
                    last_error = "TURN 请求超时".to_string();
                }
            }
        }
        self.pending.lock().unwrap().remove(&message.tid);
        Err(last_error)
    }

    fn read_loop(self: Arc<Self>) {
        match &self.transport {
            Transport::Udp(socket) => {
                let mut buffer = [0u8; 65_535];
                while !self.closed.load(Ordering::Relaxed) {
                    match socket.recv(&mut buffer) {
                        Ok(n) if n > 0 => self.handle_message(&buffer[..n]),
                        Ok(_) => {}
                        Err(err)
                            if err.kind() == std::io::ErrorKind::WouldBlock
                                || err.kind() == std::io::ErrorKind::TimedOut => {}
                        Err(_) => break,
                    }
                }
            }
            Transport::Tcp(stream) => {
                let cloned = stream.lock().ok().and_then(|stream| stream.try_clone().ok());
                if let Some(mut stream) = cloned {
                    loop {
                        let mut header = [0u8; 20];
                        if stream.read_exact(&mut header).is_err() {
                            break;
                        }
                        let length = ((header[2] as usize) << 8) | header[3] as usize;
                        let padded = (length + 3) & !3;
                        let mut body = vec![0u8; padded];
                        if padded > 0 && stream.read_exact(&mut body).is_err() {
                            break;
                        }
                        let mut message = Vec::with_capacity(20 + padded);
                        message.extend_from_slice(&header);
                        message.extend_from_slice(&body);
                        self.handle_message(&message);
                    }
                }
                self.closed.store(true, Ordering::Relaxed);
            }
        }
    }

    fn handle_message(&self, data: &[u8]) {
        let message = match StunMessage::parse(data) {
            Some(message) => message,
            None => return,
        };
        if message.typ == DATA_INDICATION {
            let peer = message
                .get(ATTR_XOR_PEER)
                .and_then(|value| decode_xor_address(value, &message.tid));
            let payload = message.get(ATTR_DATA);
            if let (Some(peer), Some(payload)) = (peer, payload) {
                (self.handler)(peer, payload.to_vec());
            }
            return;
        }
        if let Some(sender) = self.pending.lock().unwrap().get(&message.tid) {
            let _ = sender.send(message);
        }
    }

    pub fn send_indication(&self, peer: SocketAddr, payload: &[u8]) {
        let mut message = StunMessage::new(SEND_INDICATION);
        let peer_value = encode_xor_address(&peer, &message.tid);
        message.attrs.push((ATTR_XOR_PEER, peer_value));
        message.attrs.push((ATTR_DATA, payload.to_vec()));
        self.send_raw(&message.encode(None));
    }

    pub fn ensure_permission(self: &Arc<Self>, peer: SocketAddr) {
        {
            let mut permissions = self.permissions.lock().unwrap();
            if let Some(at) = permissions.get(&peer) {
                if at.elapsed() < Duration::from_secs(180) {
                    return;
                }
            }
            permissions.insert(peer, Instant::now());
        }
        let client = self.clone();
        std::thread::spawn(move || {
            let mut message = StunMessage::new(CREATE_PERMISSION_REQUEST);
            let value = encode_xor_address(&peer, &message.tid);
            message.attrs.push((ATTR_XOR_PEER, value));
            if client
                .request(&message, true, Duration::from_millis(1200))
                .is_err()
            {
                client.permissions.lock().unwrap().remove(&peer);
            }
        });
    }

    fn keepalive_loop(self: Arc<Self>) {
        let mut ticks = 0u32;
        while !self.closed.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_secs(10));
            if self.closed.load(Ordering::Relaxed) {
                break;
            }
            ticks += 1;
            let expired: Vec<SocketAddr> = self
                .permissions
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, at)| at.elapsed() > Duration::from_secs(170))
                .map(|(addr, _)| *addr)
                .collect();
            for addr in expired {
                self.permissions.lock().unwrap().remove(&addr);
                self.ensure_permission(addr);
            }
            if ticks % 12 == 0 {
                let _ = self.request(
                    &StunMessage::new(REFRESH_REQUEST)
                        .with(ATTR_LIFETIME, 600u32.to_be_bytes().to_vec()),
                    true,
                    Duration::from_millis(1500),
                );
            }
        }
    }

    pub fn relay(&self) -> Option<SocketAddr> {
        *self.relay.lock().unwrap()
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        if let Transport::Tcp(stream) = &self.transport {
            if let Ok(stream) = stream.lock() {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }
}
