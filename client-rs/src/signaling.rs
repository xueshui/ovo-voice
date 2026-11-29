use crate::events::AppEvent;
use crate::protocol::Incoming;
use crossbeam_channel::{unbounded, Receiver, Sender};
use serde_json::Value;
use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct SignalingHandle {
    tx: Sender<Value>,
    closed: Arc<AtomicBool>,
}

impl SignalingHandle {
    pub fn send(&self, value: Value) {
        let _ = self.tx.send(value);
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Value::Null);
    }
}

/// 解析 ws:// 地址，支持 IPv6 方括号写法。
fn parse_ws_url(raw: &str) -> Result<(String, u16, String), String> {
    let value = raw.trim();
    let rest = value
        .strip_prefix("ws://")
        .ok_or_else(|| "仅支持 ws:// 地址".to_string())?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err("服务器地址缺少主机".to_string());
    }
    if let Some(stripped) = authority.strip_prefix('[') {
        let end = stripped.find(']').ok_or_else(|| "IPv6 地址缺少 ]".to_string())?;
        let host = stripped[..end].to_string();
        let port_text = stripped[end + 1..].trim_start_matches(':');
        let port = if port_text.is_empty() {
            80
        } else {
            port_text.parse::<u16>().map_err(|_| "端口无效".to_string())?
        };
        Ok((host, port, path.to_string()))
    } else if let Some((host, port_text)) = authority.rsplit_once(':') {
        let port = port_text.parse::<u16>().map_err(|_| "端口无效".to_string())?;
        Ok((host.to_string(), port, path.to_string()))
    } else {
        Ok((authority.to_string(), 80, path.to_string()))
    }
}

/// 启动信令连接线程；连接成功后立即发送 initial（登录/注册请求）。
pub fn spawn(
    url: String,
    initial: Option<Value>,
    generation: u64,
    ev: Sender<AppEvent>,
) -> SignalingHandle {
    let (tx, rx) = unbounded::<Value>();
    let closed = Arc::new(AtomicBool::new(false));
    let closed_thread = closed.clone();
    std::thread::Builder::new()
        .name("ovo-signal".into())
        .spawn(move || {
            let reason = run(&url, initial, &rx, &ev, &closed_thread);
            closed_thread.store(true, Ordering::Relaxed);
            let _ = ev.send(AppEvent::SignalDisconnected { generation, reason });
        })
        .ok();
    SignalingHandle { tx, closed }
}

fn run(
    url: &str,
    initial: Option<Value>,
    rx: &Receiver<Value>,
    ev: &Sender<AppEvent>,
    closed: &AtomicBool,
) -> String {
    let (host, port, path) = match parse_ws_url(url) {
        Ok(parts) => parts,
        Err(err) => return err,
    };
    let addrs = match (host.as_str(), port).to_socket_addrs() {
        Ok(addrs) => addrs.collect::<Vec<_>>(),
        Err(err) => return format!("无法解析服务器地址：{err}"),
    };
    if addrs.is_empty() {
        return "服务器地址无可用记录".to_string();
    }

    let mut stream = None;
    for addr in &addrs {
        match TcpStream::connect_timeout(addr, Duration::from_secs(5)) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(_) => continue,
        }
    }
    let mut stream = match stream {
        Some(s) => s,
        None => return "连接服务器失败，请检查网络".to_string(),
    };
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(6)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(6)));

    let host_header = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let request_url = format!("ws://{host_header}{path}");
    let (mut socket, _response) = match tungstenite::client(request_url.as_str(), stream.try_clone().unwrap()) {
        Ok(pair) => pair,
        Err(err) => return format!("WebSocket 握手失败：{err}"),
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(20)));
    let _ = socket
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(20)));
    let _ = ev.send(AppEvent::SignalConnected);

    if let Some(value) = initial {
        let text = value.to_string();
        if socket.send(tungstenite::Message::Text(text)).is_err() {
            return "发送登录请求失败".to_string();
        }
        let _ = socket.flush();
    }

    let mut reason = "连接已断开".to_string();
    let mut last_ping = Instant::now();
    while !closed.load(Ordering::Relaxed) {
        // 发送队列
        loop {
            match rx.try_recv() {
                Ok(Value::Null) => {
                    reason = "已断开".to_string();
                    let _ = socket.close(None);
                    return reason;
                }
                Ok(value) => {
                    if socket
                        .send(tungstenite::Message::Text(value.to_string()))
                        .is_err()
                    {
                        return "发送消息失败".to_string();
                    }
                }
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    return "信令通道已关闭".to_string()
                }
            }
        }
        let _ = socket.flush();

        match socket.read() {
            Ok(tungstenite::Message::Text(text)) => {
                if let Some(message) = Incoming::parse(&text) {
                    if ev.send(AppEvent::SignalMessage(message)).is_err() {
                        return "界面已关闭".to_string();
                    }
                }
            }
            Ok(tungstenite::Message::Close(_)) => {
                reason = "服务器关闭了连接".to_string();
                break;
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(err))
                if err.kind() == ErrorKind::WouldBlock || err.kind() == ErrorKind::TimedOut =>
            {
                // 读超时属于正常轮询
            }
            Err(err) => {
                reason = if let tungstenite::Error::Io(io) = &err {
                    format!("连接已断开：{io}")
                } else {
                    "连接已断开".to_string()
                };
                break;
            }
        }

        if last_ping.elapsed() >= Duration::from_secs(25) {
            last_ping = Instant::now();
            let _ = socket.send(tungstenite::Message::Ping(Vec::new()));
            let _ = socket.flush();
        }
    }
    reason
}
