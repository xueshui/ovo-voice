use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver};
use serde_json::{json, Value};
use socket2::{Domain, Protocol, Socket, Type};

use super::stun::*;
use super::turn::TurnClient;
use super::{
    make_channel, MediaCmd, MediaConfig, MediaEvent, MediaHandle, MediaStats, PeerInfo,
};
use crate::audio::denoise::Denoiser;
use crate::audio::io::{start_capture, start_playback, Capture, Playback};
use crate::audio::jitter::JitterBuffer;
use crate::audio::opus::{Decoder, Encoder};
use crate::audio::FRAME_SAMPLES;
use crate::events::AppEvent;
use crate::signaling::SignalingHandle;

/// 语音码率档位：索引 0 为高保真，向后逐级降低；连接建立时从最高档开始自适应
const TIERS: [i32; 4] = [96_000, 64_000, 48_000, 32_000];
const TIER_HIGHEST: usize = 0;
const TIER_LOWEST: usize = TIERS.len() - 1;

/// 心跳发送间隔（以统计循环 1 秒为单位）：即使双方都没说话也持续发送，
/// 维持 NAT 映射不被回收；远小于 15~20 秒的要求。
const PING_INTERVAL_TICKS: u32 = 2;
/// 直连通道超过该时长没收到任何包（含心跳回执）即判定失效，切中继保底并重打洞
const DIRECT_TIMEOUT_MS: u64 = 6000;
/// 中继通道超过该时长没收到包，退回候选广播继续重打洞
const RELAY_TIMEOUT_MS: u64 = 12000;

struct Peer {
    id: String,
    endpoints: Vec<SocketAddr>,
    types: HashMap<SocketAddr, String>,
    confirmed: Option<SocketAddr>,
    via_turn: bool,
    /// 最近一次收到该对端任意包（音频 / 心跳 / 回执）的时间
    last_seen: Instant,
    /// 直连通道最近一次收到包的时间
    last_direct_rx: Instant,
    /// 中继通道最近一次收到包的时间
    last_relay_rx: Instant,
    /// 直连通道失效后进入重打洞状态
    degraded: bool,
    /// 重打洞退避次数
    recover_attempts: u32,
    next_recover_at: Instant,
    jitter: JitterBuffer,
    decoder: Option<Decoder>,
    /// 当前码率档位（TIERS 索引，0 = 高保真）
    tier: usize,
    tier_changed: Instant,
    bad_ticks: u32,
    good_ticks: u32,
    nack_sent: u64,
    recv_bytes: u64,
    recv_packets: u64,
    sent_bytes: u64,
    sent_packets: u64,
    rtt_ms: f64,
    pings: HashMap<u64, Instant>,
    candidates_sent: bool,
    locally_muted: bool,
    /// 成员单独音量（手动滑条，0.0 ~ 2.0）
    member_gain: f32,
    /// 音量均衡的自动增益（关闭时为 1.0）
    auto_gain: f32,
    mode: String,
    last_level: f32,
    last_audio_at: Instant,
    /// 本地按播放电平判定的说话状态（用于点亮描边）
    playing: bool,
    playing_on_at: Instant,
    last_loud_at: Instant,
    peer_candidates: usize,
    loss_events: u64,
}

impl Peer {
    fn new(id: String) -> Self {
        let now = Instant::now();
        Self {
            id,
            endpoints: Vec::new(),
            types: HashMap::new(),
            confirmed: None,
            via_turn: false,
            last_seen: now,
            last_direct_rx: now,
            last_relay_rx: now,
            degraded: false,
            recover_attempts: 0,
            next_recover_at: now,
            jitter: JitterBuffer::default(),
            decoder: Decoder::new(),
            tier: TIER_HIGHEST,
            tier_changed: now,
            bad_ticks: 0,
            good_ticks: 0,
            nack_sent: 0,
            recv_bytes: 0,
            recv_packets: 0,
            sent_bytes: 0,
            sent_packets: 0,
            rtt_ms: 0.0,
            pings: HashMap::new(),
            candidates_sent: false,
            locally_muted: false,
            member_gain: 1.0,
            auto_gain: 1.0,
            mode: "协商中".to_string(),
            last_level: 0.0,
            last_audio_at: now,
            playing: false,
            playing_on_at: now - Duration::from_secs(10),
            last_loud_at: now - Duration::from_secs(10),
            peer_candidates: 0,
            loss_events: 0,
        }
    }
}

struct Shared {
    self_id: String,
    socket: UdpSocket,
    local_addr: SocketAddr,
    local_hosts: Vec<SocketAddr>,
    ev: crossbeam_channel::Sender<AppEvent>,
    signaling: SignalingHandle,
    peers: Mutex<HashMap<String, Arc<Mutex<Peer>>>>,
    endpoint_owner: Mutex<HashMap<SocketAddr, String>>,
    recent: Mutex<HashMap<u32, (Vec<u8>, Instant)>>,
    turn: Mutex<Option<Arc<TurnClient>>>,
    relay_addr: Mutex<Option<SocketAddr>>,
    srflx: Mutex<Vec<SocketAddr>>,
    muted: AtomicBool,
    deafened: AtomicBool,
    high_fidelity: AtomicBool,
    /// 音量均衡：开启后按各成员实际电平自动补偿音量
    equalize: AtomicBool,
    /// 成员单独音量（成员 ID → 增益），新对端建立时自动套用
    peer_gains: Mutex<HashMap<String, f32>>,
    stop: Arc<AtomicBool>,
    capture: Mutex<Option<Capture>>,
    playback: Mutex<Option<Playback>>,
    capture_queue: Mutex<Option<Arc<Mutex<std::collections::VecDeque<i16>>>>>,
    playback_queue: Mutex<Option<Arc<Mutex<std::collections::VecDeque<i16>>>>>,
    send_seq: AtomicU32,
    send_ts: AtomicU32,
    synthetic: bool,
    speaking: AtomicBool,
    local_level: Mutex<f32>,
    last_send: Mutex<Instant>,
    last_mix: Mutex<Instant>,
    duplicate_counter: AtomicU64,
    audio_sent: AtomicU64,
    audio_recv: AtomicU64,
    /// 解码成功且非静音的帧数 / 写入播放队列的采样数
    decoded_frames: AtomicU64,
    decoded_nonzero: AtomicU64,
    playback_pushed: AtomicU64,
    playback_active: AtomicBool,
    mic_device: Mutex<String>,
    speaker_device: Mutex<String>,
    buffer_ms: AtomicU32,
    stun_sent: Mutex<Instant>,
    turn_proto: Mutex<String>,
    stun_servers: Mutex<Vec<SocketAddr>>,
    turn_ice: Mutex<Vec<crate::protocol::IceServer>>,
    noise_enabled: AtomicBool,
    noise_level: AtomicU32,
    /// 麦克风采集增益、播放输出增益（f32 位模式存储）
    mic_gain: AtomicU32,
    playback_gain: AtomicU32,
    /// 自测用 WAV 输入（样本 + 播放位置）
    wav_input: Mutex<Option<(Vec<i16>, usize)>>,
    /// 自测用输出录制路径与已采集样本
    record_path: Mutex<Option<String>>,
    recorded: Mutex<Vec<i16>>,
}

fn create_socket() -> Result<UdpSocket, String> {
    let socket = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))
        .map_err(|err| format!("创建 UDP 套接字失败：{err}"))?;
    let _ = socket.set_only_v6(false);
    let _ = socket.set_recv_buffer_size(512 * 1024);
    let _ = socket.set_send_buffer_size(512 * 1024);
    socket
        .bind(&SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0).into())
        .map_err(|err| format!("绑定 UDP 端口失败：{err}"))?;
    let _ = socket.set_read_timeout(Some(Duration::from_millis(120)));
    Ok(socket.into())
}

fn local_hosts(port: u16) -> Vec<SocketAddr> {
    let mut result = Vec::new();
    for (probe, v6) in [
        ("8.8.8.8:80", false),
        ("[2001:4860:4860::8888]:80", true),
    ] {
        let bind = if v6 { "[::]:0" } else { "0.0.0.0:0" };
        if let Ok(socket) = UdpSocket::bind(bind) {
            if socket.connect(probe).is_ok() {
                if let Ok(addr) = socket.local_addr() {
                    if let Some(ip) = normalize_ip(addr.ip()) {
                        let candidate = SocketAddr::new(ip, port);
                        if !result.contains(&candidate) {
                            result.push(candidate);
                        }
                    }
                }
            }
        }
    }
    result
}

fn normalize_ip(ip: IpAddr) -> Option<IpAddr> {
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_unspecified() {
                None
            } else {
                Some(IpAddr::V4(v4))
            }
        }
        IpAddr::V6(v6) => {
            if v6.is_unspecified() {
                None
            } else if let Some(v4) = v6.to_ipv4_mapped() {
                Some(IpAddr::V4(v4))
            } else {
                Some(IpAddr::V6(v6))
            }
        }
    }
}

fn normalize_socket(addr: SocketAddr) -> SocketAddr {
    match addr {
        SocketAddr::V6(v6) => {
            if let Some(v4) = v6.ip().to_ipv4_mapped() {
                SocketAddr::new(IpAddr::V4(v4), v6.port())
            } else {
                addr
            }
        }
        _ => addr,
    }
}

fn ip_text(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => v6.to_string(),
    }
}

impl Shared {
    fn signal(&self, peer: &str, data: Value) {
        let _ = self.signaling.send(json!({
            "type": "signal",
            "to": peer,
            "data": data,
        }));
    }

    fn ensure_peer(&self, id: &str) -> Arc<Mutex<Peer>> {
        if let Some(peer) = self.peers.lock().unwrap().get(id) {
            return peer.clone();
        }
        let peer = Arc::new(Mutex::new(Peer::new(id.to_string())));
        self.peers
            .lock()
            .unwrap()
            .insert(id.to_string(), peer.clone());
        peer
    }

    fn peer_ids(&self) -> Vec<String> {
        self.peers.lock().unwrap().keys().cloned().collect()
    }

    /// 当前所有对端正在使用的码率档位（去重升序）；没有对端时仍按最高档编码
    fn active_tiers(&self) -> Vec<usize> {
        let peers = self.peers.lock().unwrap();
        if peers.is_empty() {
            return vec![TIER_HIGHEST];
        }
        let mut tiers: Vec<usize> = peers
            .values()
            .map(|peer| peer.lock().unwrap().tier)
            .collect();
        tiers.sort_unstable();
        tiers.dedup();
        tiers
    }

    fn add_peer(&self, id: &str) {
        let peer = self.ensure_peer(id);
        {
            let mut guard = peer.lock().unwrap();
            // 建立连接时优先高保真
            guard.tier = if self.high_fidelity.load(Ordering::Relaxed) {
                TIER_HIGHEST
            } else {
                TIER_LOWEST
            };
            guard.tier_changed = Instant::now();
            guard.bad_ticks = 0;
            guard.good_ticks = 0;
            // 套用已保存的成员单独音量
            guard.member_gain = self
                .peer_gains
                .lock()
                .unwrap()
                .get(id)
                .copied()
                .unwrap_or(1.0)
                .clamp(0.0, 2.0);
        }
        self.send_candidates(id, false);
        self.punch_peer(&peer);
    }

    fn remove_peer(&self, id: &str) {
        let removed = self.peers.lock().unwrap().remove(id);
        if let Some(peer) = removed {
            let addresses: Vec<SocketAddr> = peer.lock().unwrap().endpoints.clone();
            let mut owners = self.endpoint_owner.lock().unwrap();
            for addr in addresses {
                if owners.get(&addr).map(|owner| owner == id).unwrap_or(false) {
                    owners.remove(&addr);
                }
            }
        }
    }

    fn local_candidate_list(&self) -> Vec<(SocketAddr, &'static str)> {
        let mut list: Vec<(SocketAddr, &'static str)> = Vec::new();
        for addr in &self.local_hosts {
            list.push((*addr, "host"));
        }
        for addr in self.srflx.lock().unwrap().iter() {
            if !list.iter().any(|(a, _)| a == addr) {
                list.push((*addr, "srflx"));
            }
        }
        list
    }

    fn send_candidates(&self, peer_id: &str, with_relay: bool) {
        let items: Vec<Value> = self
            .local_candidate_list()
            .into_iter()
            .map(|(addr, kind)| {
                json!({
                    "addr": ip_text(addr.ip()),
                    "port": addr.port(),
                    "type": kind,
                })
            })
            .collect();
        if with_relay {
            if let Some(relay) = *self.relay_addr.lock().unwrap() {
                self.signal(
                    peer_id,
                    json!({
                        "kind": "candidate",
                        "addr": ip_text(relay.ip()),
                        "port": relay.port(),
                        "type": "relay",
                        "codec": "opus",
                        "proto": "udp",
                    }),
                );
            }
        }
        self.signal(
            peer_id,
            json!({
                "kind": "candidates",
                "codec": "opus",
                "items": items,
            }),
        );
        if let Some(peer) = self.peers.lock().unwrap().get(peer_id).cloned() {
            peer.lock().unwrap().candidates_sent = true;
        }
    }

    fn add_endpoint(&self, peer: &Arc<Mutex<Peer>>, addr: SocketAddr, kind: &str) {
        let addr = normalize_socket(addr);
        {
            let mut guard = peer.lock().unwrap();
            if !guard.endpoints.contains(&addr) {
                guard.endpoints.push(addr);
            }
            guard.types.insert(addr, kind.to_string());
        }
        self.endpoint_owner
            .lock()
            .unwrap()
            .insert(addr, peer.lock().unwrap().id.clone());
        self.punch_endpoint(addr, kind == "relay");
    }

    fn punch_peer(&self, peer: &Arc<Mutex<Peer>>) {
        let endpoints: Vec<(SocketAddr, bool)> = {
            let guard = peer.lock().unwrap();
            guard
                .endpoints
                .iter()
                .map(|addr| (*addr, guard.types.get(addr).map(|t| t == "relay").unwrap_or(false)))
                .collect()
        };
        for (addr, relay) in endpoints {
            self.punch_endpoint(addr, relay);
        }
    }

    fn punch_endpoint(&self, addr: SocketAddr, relay: bool) {
        let tick = now_ms() as u64;
        let mut packet = vec![2u8, 0, 0, 0, 0];
        packet.extend_from_slice(&tick.to_le_bytes());
        if relay {
            self.send_via_turn(addr, &packet);
        } else {
            send_udp(&self.socket, &packet, addr);
        }
    }

    fn send_via_turn(&self, peer: SocketAddr, data: &[u8]) {
        let turn = self.turn.lock().unwrap().clone();
        if let Some(turn) = turn {
            turn.ensure_permission(peer);
            turn.send_indication(peer, data);
        }
    }

    fn send_one(&self, addr: SocketAddr, data: &[u8], relay_endpoint: bool) {
        if relay_endpoint {
            self.send_via_turn(addr, data);
            return;
        }
        send_udp(&self.socket, data, addr);
        if !is_private_ip(&addr) {
            let turn_active = self.turn.lock().unwrap().is_some();
            if turn_active {
                let count = self.duplicate_counter.fetch_add(1, Ordering::Relaxed);
                if count % 4 == 0 {
                    self.send_via_turn(addr, data);
                }
            }
        }
    }

    fn send_to_peer(&self, peer: &Arc<Mutex<Peer>>, packet: &[u8]) {
        let (confirmed, relay_map) = {
            let guard = peer.lock().unwrap();
            let relay_map: Vec<(SocketAddr, bool)> = guard
                .endpoints
                .iter()
                .map(|addr| (*addr, guard.types.get(addr).map(|t| t == "relay").unwrap_or(false)))
                .collect();
            (guard.confirmed, relay_map)
        };
        if let Some(addr) = confirmed {
            let relay = relay_map
                .iter()
                .find(|(candidate, _)| *candidate == addr)
                .map(|(_, relay)| *relay)
                .unwrap_or(false);
            self.send_one(addr, packet, relay);
        } else {
            for (addr, relay) in relay_map {
                self.send_one(addr, packet, relay);
            }
        }
        let mut guard = peer.lock().unwrap();
        guard.sent_bytes += packet.len() as u64;
        guard.sent_packets += 1;
    }

    fn send_nack(&self, peer: &Arc<Mutex<Peer>>, seqs: &[u32]) {
        if seqs.is_empty() {
            return;
        }
        let (addr, via_turn) = {
            let guard = peer.lock().unwrap();
            (guard.confirmed, guard.via_turn)
        };
        let Some(addr) = addr else { return };
        for seq in seqs.iter().take(6) {
            let mut packet = vec![1u8];
            packet.extend_from_slice(&seq.to_be_bytes());
            packet.extend_from_slice(&[0, 0, 0, 0]);
            if via_turn {
                self.send_via_turn(addr, &packet);
            } else {
                send_udp(&self.socket, &packet, addr);
            }
        }
        peer.lock().unwrap().nack_sent += seqs.len() as u64;
    }

    fn handle_datagram(&self, from: SocketAddr, data: Vec<u8>, via_turn: bool) {
        if data.is_empty() {
            return;
        }
        if looks_like_stun(&data) {
            if let Some(message) = StunMessage::parse(&data) {
                if message.typ == BINDING_SUCCESS {
                    if let Some(value) = message.get(ATTR_XOR_MAPPED) {
                        if let Some(addr) = decode_xor_address(value, &message.tid) {
                            let addr = normalize_socket(addr);
                            let mut srflx = self.srflx.lock().unwrap();
                            if !srflx.contains(&addr) {
                                srflx.push(addr);
                                drop(srflx);
                                for id in self.peer_ids() {
                                    self.send_candidates(&id, false);
                                }
                            }
                        }
                    }
                }
            }
            return;
        }

        if data.len() < 9 {
            return;
        }
        let from = normalize_socket(from);
        match data[0] {
            0 => self.handle_audio(from, &data, via_turn),
            1 => {
                if data.len() >= 5 {
                    let seq = u32::from_be_bytes([data[1], data[2], data[3], data[4]]);
                    let cached = self.recent.lock().unwrap().get(&seq).cloned();
                    if let Some((packet, _)) = cached {
                        if let Some(peer) = self.peer_for_addr(&from) {
                            let guard = peer.lock().unwrap();
                            if let Some(addr) = guard.confirmed {
                                let relay = guard
                                    .types
                                    .get(&addr)
                                    .map(|t| t == "relay")
                                    .unwrap_or(false);
                                drop(guard);
                                self.send_one(addr, &packet, relay);
                            }
                        }
                    }
                }
            }
            2 => {
                if data.len() >= 13 {
                    // 心跳到达即说明该通道可用（空闲时也持续刷新保活状态）
                    self.mark_seen(&from, via_turn);
                    let mut pong = vec![3u8];
                    pong.extend_from_slice(&data[1..13]);
                    if via_turn {
                        self.send_via_turn(from, &pong);
                    } else {
                        send_udp(&self.socket, &pong, from);
                    }
                }
            }
            3 => {
                if data.len() >= 13 {
                    let tick = u64::from_le_bytes([
                        data[5], data[6], data[7], data[8], data[9], data[10], data[11], data[12],
                    ]);
                    // 心跳回执同样计入通道存活（直连恢复时可切回直连）
                    self.mark_seen(&from, via_turn);
                    if let Some(peer) = self.peer_for_addr(&from) {
                        let mut guard = peer.lock().unwrap();
                        if let Some(sent) = guard.pings.remove(&tick) {
                            let rtt = sent.elapsed().as_secs_f64() * 1000.0;
                            guard.rtt_ms = if guard.rtt_ms == 0.0 {
                                rtt
                            } else {
                                guard.rtt_ms * 0.8 + rtt * 0.2
                            };
                        }
                    }
                }
            }
            4 => {
                if data.len() > 10 {
                    let id_len = data[9] as usize;
                    if data.len() >= 10 + id_len {
                        let origin = String::from_utf8_lossy(&data[10..10 + id_len]).to_string();
                        if origin != self.self_id {
                            let payload = data[10 + id_len..].to_vec();
                            if payload.first() == Some(&0) {
                                if let Some(peer) = self.peer_for_id(&origin) {
                                let confirmed = peer.lock().unwrap().confirmed;
                                if let Some(addr) = confirmed {
                                    self.handle_audio_from_peer(peer, addr, &payload, true);
                                }
                            }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn peer_for_addr(&self, addr: &SocketAddr) -> Option<Arc<Mutex<Peer>>> {
        let owner = self.endpoint_owner.lock().unwrap().get(addr).cloned()?;
        self.peers.lock().unwrap().get(&owner).cloned()
    }

    fn peer_for_id(&self, id: &str) -> Option<Arc<Mutex<Peer>>> {
        self.peers.lock().unwrap().get(id).cloned()
    }

    /// 记录从某个地址收到的任意包（心跳 / 回执 / 音频），用于空闲保活与通道失效判定。
    /// 心跳也能确认通道：从未确认时用收到包的一侧建立连接，直连心跳恢复时从中继切回直连。
    fn mark_seen(&self, addr: &SocketAddr, via_turn: bool) {
        if let Some(peer) = self.peer_for_addr(addr) {
            let now = Instant::now();
            let mut guard = peer.lock().unwrap();
            guard.last_seen = now;
            if via_turn {
                guard.last_relay_rx = now;
                if guard.confirmed.is_none() {
                    guard.confirmed = Some(*addr);
                    guard.via_turn = true;
                    guard.mode = self.turn_mode();
                }
            } else {
                guard.last_direct_rx = now;
                if guard.confirmed.is_none() {
                    guard.confirmed = Some(*addr);
                    guard.via_turn = false;
                    guard.mode = "直连".to_string();
                    guard.degraded = false;
                    guard.recover_attempts = 0;
                } else {
                    let on_relay = guard
                        .confirmed
                        .map(|current| {
                            guard
                                .types
                                .get(&current)
                                .map(|kind| kind == "relay")
                                .unwrap_or(false)
                        })
                        .unwrap_or(false);
                    if on_relay {
                        guard.confirmed = Some(*addr);
                        guard.via_turn = false;
                        guard.mode = "直连".to_string();
                        guard.degraded = false;
                        guard.recover_attempts = 0;
                    }
                }
            }
        }
    }

    /// 中继通道的显示名称
    fn turn_mode(&self) -> String {
        let turn = self.turn.lock().unwrap();
        match turn.as_ref() {
            Some(client) if client.proto == "tcp" => "中继 TCP".to_string(),
            Some(_) => "中继 UDP".to_string(),
            None => "中继".to_string(),
        }
    }

    /// 直连通道失效时立即切到中继地址，保证语音不中断
    fn switch_to_relay(&self, peer: &Arc<Mutex<Peer>>) {
        let mut guard = peer.lock().unwrap();
        let relay = guard
            .types
            .iter()
            .find(|(_, kind)| kind.as_str() == "relay")
            .map(|(addr, _)| *addr);
        if let Some(addr) = relay {
            guard.confirmed = Some(addr);
            guard.via_turn = true;
            guard.mode = self.turn_mode();
        } else {
            // 没有中继候选：退回候选广播模式，继续重打洞
            guard.confirmed = None;
            guard.mode = "重连中".to_string();
        }
        guard.degraded = true;
        guard.recover_attempts = 0;
        guard.next_recover_at = Instant::now();
        // 给中继通道一个宽限期，避免在同一轮立刻再次判定失效
        guard.last_seen = Instant::now();
        guard.last_relay_rx = Instant::now();
    }

    fn handle_audio(&self, from: SocketAddr, data: &[u8], via_turn: bool) {
        let peer = match self.peer_for_addr(&from) {
            Some(peer) => peer,
            None => return,
        };
        self.handle_audio_from_peer(peer, from, data, via_turn);
    }

    fn handle_audio_from_peer(
        &self,
        peer: Arc<Mutex<Peer>>,
        from: SocketAddr,
        data: &[u8],
        via_turn: bool,
    ) {
        if data.len() <= 9 {
            return;
        }
        let seq = u32::from_be_bytes([data[1], data[2], data[3], data[4]]);
        let ts = u32::from_be_bytes([data[5], data[6], data[7], data[8]]);
        let payload = data[9..].to_vec();
        let nacks = {
            let mut guard = peer.lock().unwrap();
            // 直连优先：一旦收到直连包就切换；中继已确认后仍允许升级为直连。
            let previous_relay = guard
                .confirmed
                .map(|addr| {
                    guard
                        .types
                        .get(&addr)
                        .map(|kind| kind == "relay")
                        .unwrap_or(false)
                })
                .unwrap_or(false);
            let switch = match guard.confirmed {
                None => true,
                // 直连优先：收到直连包即可切换；中继确认后仍允许升级为直连。
                // 但若因直连失效刚切到中继，则只在直连心跳回执证明双向可用时才切回，
                // 避免单向可用时来回抖动。
                Some(addr) => addr == from || (previous_relay && !via_turn && !guard.degraded),
            };
            if switch {
                guard.confirmed = Some(from);
                guard.via_turn = via_turn;
                guard.mode = if via_turn {
                    self.turn_mode()
                } else {
                    "直连".to_string()
                };
                // 直连重新打通：退出重打洞状态并重置退避
                if !via_turn {
                    guard.degraded = false;
                    guard.recover_attempts = 0;
                }
            }
            let now = Instant::now();
            guard.last_seen = now;
            if via_turn {
                guard.last_relay_rx = now;
            } else {
                guard.last_direct_rx = now;
            }
            guard.recv_bytes += data.len() as u64;
            guard.recv_packets += 1;
            guard.last_audio_at = now;
            guard.jitter.insert(seq, ts, payload)
        };
        self.audio_recv.fetch_add(1, Ordering::Relaxed);
        if !nacks.is_empty() {
            self.send_nack(&peer, &nacks);
            peer.lock().unwrap().loss_events += 1;
        }
    }

    fn handle_signal(&self, from: String, data: Value) {
        let peer = self.ensure_peer(&from);
        let kind = data.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        match kind {
            "candidates" => {
                if let Some(items) = data.get("items").and_then(|v| v.as_array()) {
                    for item in items {
                        let addr = item.get("addr").and_then(|v| v.as_str()).unwrap_or("");
                        let port = item.get("port").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
                        let kind = item
                            .get("type")
                            .and_then(|v| v.as_str())
                            .unwrap_or("host");
                        if let Ok(ip) = addr.parse::<IpAddr>() {
                            self.add_endpoint(&peer, SocketAddr::new(ip, port), kind);
                        }
                    }
                    peer.lock().unwrap().peer_candidates += 1;
                }
            }
            "candidate" => {
                let addr = data.get("addr").and_then(|v| v.as_str()).unwrap_or("");
                let port = data.get("port").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
                let kind = data.get("type").and_then(|v| v.as_str()).unwrap_or("host");
                if let Ok(ip) = addr.parse::<IpAddr>() {
                    self.add_endpoint(&peer, SocketAddr::new(ip, port), kind);
                }
                peer.lock().unwrap().peer_candidates += 1;
            }
            "need-candidates" => {
                self.send_candidates(&from, true);
            }
            "relay-request" => {
                // 对端请求经本端中转：共享本端中继候选（按需中转的基础能力）。
                self.send_candidates(&from, true);
            }
            _ => {}
        }
    }

    fn signal_self_state(&self, speaking: bool) {
        let _ = self.signaling.send(json!({
            "type": "state",
            "muted": self.muted.load(Ordering::Relaxed),
            "speaking": speaking,
        }));
    }

    fn start_audio(&self, mic: &str, speaker: &str, buffer_ms: u32) {
        self.stop_audio();
        self.start_playback_only(speaker, buffer_ms);
        match start_capture(mic, None) {
            Ok(capture) => {
                let queue = capture.queue.clone();
                *self.capture_queue.lock().unwrap() = Some(queue);
                *self.capture.lock().unwrap() = Some(capture);
            }
            Err(err) => {
                let _ = self.ev.send(AppEvent::Media(MediaEvent::Error(format!(
                    "麦克风不可用：{err}"
                ))));
            }
        }
    }

    fn start_playback_only(&self, speaker: &str, buffer_ms: u32) {
        match start_playback(speaker, buffer_ms) {
            Ok(playback) => {
                let queue = playback.queue.clone();
                *self.playback_queue.lock().unwrap() = Some(queue);
                *self.playback.lock().unwrap() = Some(playback);
                self.playback_active.store(true, Ordering::Relaxed);
            }
            Err(err) => {
                self.playback_active.store(false, Ordering::Relaxed);
                let _ = self.ev.send(AppEvent::Media(MediaEvent::Error(format!(
                    "扬声器不可用：{err}"
                ))));
            }
        }
    }

    fn stop_audio(&self) {
        if let Some(capture) = self.capture.lock().unwrap().take() {
            capture.stop.store(true, Ordering::Relaxed);
        }
        if let Some(playback) = self.playback.lock().unwrap().take() {
            playback.stop.store(true, Ordering::Relaxed);
        }
        *self.capture_queue.lock().unwrap() = None;
        *self.playback_queue.lock().unwrap() = None;
        self.playback_active.store(false, Ordering::Relaxed);
    }

    fn send_stun_binding(&self) {
        let servers = self.stun_servers.lock().unwrap().clone();
        for server in servers {
            let request = binding_request();
            let _ = self.socket.send_to(&request.encode(None), server);
        }
        *self.stun_sent.lock().unwrap() = Instant::now();
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn send_udp(socket: &UdpSocket, data: &[u8], addr: SocketAddr) {
    let local_is_v6 = socket.local_addr().map(|a| a.is_ipv6()).unwrap_or(false);
    if local_is_v6 {
        match addr {
            SocketAddr::V4(v4) => {
                let mapped = v4.ip().to_ipv6_mapped();
                let target = SocketAddr::new(IpAddr::V6(mapped), v4.port());
                let _ = socket.send_to(data, target);
            }
            _ => {
                let _ = socket.send_to(data, addr);
            }
        }
    } else {
        let _ = socket.send_to(data, addr);
    }
}

fn stun_servers_from(ice: &[crate::protocol::IceServer]) -> Vec<SocketAddr> {
    let mut servers = Vec::new();
    for server in ice {
        for url in &server.urls {
            let lower = url.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix("stun:") {
                let host_port = rest.split('?').next().unwrap_or(rest);
                let parsed = if let Some(stripped) = host_port.strip_prefix('[') {
                    stripped
                        .find(']')
                        .map(|end| (stripped[..end].to_string(), stripped[end + 1..].trim_start_matches(':')))
                } else {
                    host_port
                        .rsplit_once(':')
                        .map(|(host, port)| (host.to_string(), port))
                };
                if let Some((host, port)) = parsed {
                    if let Ok(port) = port.parse::<u16>() {
                        if let Ok(mut addrs) = (host.as_str(), port).to_socket_addrs() {
                            if let Some(addr) = addrs.next() {
                                servers.push(normalize_socket(addr));
                            }
                        }
                    }
                }
            }
        }
    }
    servers
}

pub fn start(
    cfg: MediaConfig,
    signaling: SignalingHandle,
    ev: crossbeam_channel::Sender<AppEvent>,
) -> Result<MediaHandle, String> {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::Media::timeBeginPeriod(1);
    }
    let socket = create_socket()?;
    let local_addr = socket
        .local_addr()
        .map_err(|err| format!("读取 UDP 地址失败：{err}"))?;
    let local_hosts = local_hosts(local_addr.port());
    let (cmd_tx, cmd_rx) = make_channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stun_servers = stun_servers_from(&cfg.ice);

    let shared = Arc::new(Shared {
        self_id: cfg.self_id.clone(),
        socket,
        local_addr,
        local_hosts,
        ev: ev.clone(),
        signaling,
        peers: Mutex::new(HashMap::new()),
        endpoint_owner: Mutex::new(HashMap::new()),
        recent: Mutex::new(HashMap::new()),
        turn: Mutex::new(None),
        relay_addr: Mutex::new(None),
        srflx: Mutex::new(Vec::new()),
        muted: AtomicBool::new(cfg.muted),
        deafened: AtomicBool::new(cfg.deafened),
        high_fidelity: AtomicBool::new(cfg.high_fidelity),
        stop: stop.clone(),
        capture: Mutex::new(None),
        playback: Mutex::new(None),
        capture_queue: Mutex::new(None),
        playback_queue: Mutex::new(None),
        send_seq: AtomicU32::new(rand::random::<u16>() as u32),
        send_ts: AtomicU32::new(0),
        synthetic: cfg.synthetic,
        speaking: AtomicBool::new(false),
        local_level: Mutex::new(0.0),
        last_send: Mutex::new(Instant::now()),
        last_mix: Mutex::new(Instant::now()),
        duplicate_counter: AtomicU64::new(0),
        audio_sent: AtomicU64::new(0),
        audio_recv: AtomicU64::new(0),
        decoded_frames: AtomicU64::new(0),
        decoded_nonzero: AtomicU64::new(0),
        playback_pushed: AtomicU64::new(0),
        playback_active: AtomicBool::new(false),
        mic_device: Mutex::new(cfg.mic_device.clone()),
        speaker_device: Mutex::new(cfg.speaker_device.clone()),
        buffer_ms: AtomicU32::new(cfg.playback_buffer_ms),
        stun_sent: Mutex::new(Instant::now()),
        turn_proto: Mutex::new(String::new()),
        stun_servers: Mutex::new(stun_servers),
        turn_ice: Mutex::new(cfg.ice.clone()),
        noise_enabled: AtomicBool::new(cfg.noise_enabled),
        noise_level: AtomicU32::new(cfg.noise_level as u32),
        mic_gain: AtomicU32::new(cfg.mic_volume.clamp(0.0, 2.0).to_bits()),
        playback_gain: AtomicU32::new(cfg.playback_volume.clamp(0.0, 2.0).to_bits()),
        equalize: AtomicBool::new(cfg.equalize),
        peer_gains: Mutex::new(HashMap::new()),
        wav_input: Mutex::new(cfg.input_wav.as_deref().and_then(|path| {
            crate::audio::wav::read_wav_48k_mono(std::path::Path::new(path))
                .ok()
                .map(|samples| (samples, 0))
        })),
        record_path: Mutex::new(cfg.record_output.clone()),
        recorded: Mutex::new(Vec::new()),
    });

    for id in &cfg.peers {
        shared.ensure_peer(id);
    }
    if !cfg.synthetic {
        shared.start_audio(&cfg.mic_device, &cfg.speaker_device, cfg.playback_buffer_ms);
    } else {
        // 自测用合成音频也要有播放设备，才能真正验证输出链路
        shared.start_playback_only(&cfg.speaker_device, cfg.playback_buffer_ms);
    }

    // 接收线程
    {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("ovo-media-recv".into())
            .spawn(move || {
                let mut buffer = vec![0u8; 65_535];
                while !shared.stop.load(Ordering::Relaxed) {
                    match shared.socket.recv_from(&mut buffer) {
                        Ok((n, from)) => {
                            if n > 0 {
                                shared.handle_datagram(from, buffer[..n].to_vec(), false);
                            }
                        }
                        Err(err)
                            if err.kind() == std::io::ErrorKind::WouldBlock
                                || err.kind() == std::io::ErrorKind::TimedOut => {}
                        Err(_) => break,
                    }
                }
            })
            .ok();
    }

    // 媒体收发/解码混音线程
    {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("ovo-media-loop".into())
            .spawn(move || media_loop(shared))
            .ok();
    }

    // 统计与策略线程
    {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("ovo-media-stats".into())
            .spawn(move || stats_loop(shared))
            .ok();
    }

    // 控制线程
    {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("ovo-media-ctl".into())
            .spawn(move || control_loop(shared, cmd_rx))
            .ok();
    }

    // STUN 探测
    shared.send_stun_binding();

    // TURN 分配（UDP 优先、TCP 兜底）
    {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("ovo-media-turn".into())
            .spawn(move || {
                let turn_config = shared
                    .turn_ice
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|server| {
                        server
                            .urls
                            .iter()
                            .any(|url| url.to_ascii_lowercase().starts_with("turn:"))
                    })
                    .cloned();
                let Some(ice) = turn_config else {
                    return;
                };
                let handler_shared = shared.clone();
                let handler: Arc<dyn Fn(SocketAddr, Vec<u8>) + Send + Sync> =
                    Arc::new(move |peer, payload| {
                        handler_shared.handle_datagram(peer, payload, true);
                    });
                match TurnClient::allocate(&ice, handler) {
                    Ok(client) => {
                        if shared.stop.load(Ordering::Relaxed) {
                            client.close();
                            return;
                        }
                        if let Some(relay) = client.relay() {
                            *shared.relay_addr.lock().unwrap() = Some(relay);
                            *shared.turn_proto.lock().unwrap() = client.proto.clone();
                            *shared.turn.lock().unwrap() = Some(client);
                            let _ = shared.ev.send(AppEvent::Media(MediaEvent::Info(
                                format!(
                                    "TURN 中继已就绪（{}）",
                                    if shared.turn_proto.lock().unwrap().as_str() == "tcp" {
                                        "TCP"
                                    } else {
                                        "UDP"
                                    }
                                ),
                            )));
                            for id in shared.peer_ids() {
                                let peer = shared.ensure_peer(&id);
                                let unconfirmed = peer.lock().unwrap().confirmed.is_none();
                                if unconfirmed {
                                    shared.send_candidates(&id, true);
                                }
                            }
                        }
                    }
                    Err(err) => {
                        let _ = shared
                            .ev
                            .send(AppEvent::Media(MediaEvent::Info(format!("TURN 不可用：{err}"))));
                    }
                }
            })
            .ok();
    }

    Ok(MediaHandle {
        tx: cmd_tx,
        stop,
    })
}

fn send_audio_packet(
    shared: &Arc<Shared>,
    seq: u32,
    ts: u32,
    payload: &[u8],
    tier: usize,
) {
    let peers: Vec<Arc<Mutex<Peer>>> = shared
        .peers
        .lock()
        .unwrap()
        .values()
        .cloned()
        .collect();
    let mut packet = Vec::with_capacity(9 + payload.len());
    packet.push(0u8);
    packet.extend_from_slice(&seq.to_be_bytes());
    packet.extend_from_slice(&ts.to_be_bytes());
    packet.extend_from_slice(payload);
    {
        let mut recent = shared.recent.lock().unwrap();
        recent.insert(seq, (packet.clone(), Instant::now()));
        if recent.len() > 400 {
            let cutoff = Instant::now() - Duration::from_secs(8);
            recent.retain(|_, (_, at)| *at > cutoff);
            if recent.len() > 800 {
                recent.clear();
            }
        }
    }
    for peer in peers {
        let use_tier = {
            let guard = peer.lock().unwrap();
            guard.tier
        };
        if use_tier == tier {
            shared.send_to_peer(&peer, &packet);
        }
    }
    shared.audio_sent.fetch_add(1, Ordering::Relaxed);
}

fn soft_clip(value: f32) -> f32 {
    let x = (value * 0.9).clamp(-1.5, 1.5);
    (x * 2.0 / (1.0 + x.abs())).clamp(-1.0, 1.0)
}

/// 重打洞退避间隔：0.5 秒起逐档翻倍、16 秒封顶；
/// 叠加按对端 ID 固定的抖动，避免多个客户端同一时刻一起重连形成风暴。
fn recover_delay(attempts: u32, peer_id: &str) -> Duration {
    let shift = attempts.saturating_sub(1).min(5);
    let backoff_ms = (500u64 << shift).min(16_000);
    let jitter_ms = peer_id
        .bytes()
        .fold(0u64, |acc, byte| acc.wrapping_mul(31).wrapping_add(byte as u64))
        % 700;
    Duration::from_millis((backoff_ms + jitter_ms).min(16_700))
}

/// 根据本周期质量指标决定下一个码率档位（None 表示保持不变）。
/// 拥塞时每次只降一档，恢复后也只升一档，避免来回抖动。
fn next_tier(
    tier: usize,
    bad_ticks: u32,
    good_ticks: u32,
    since_change: Duration,
    high_desired: bool,
) -> Option<usize> {
    if !high_desired {
        return if tier == TIER_LOWEST {
            None
        } else {
            Some(TIER_LOWEST)
        };
    }
    if bad_ticks >= 2 && tier < TIER_LOWEST && since_change > Duration::from_millis(2500) {
        return Some(tier + 1);
    }
    if good_ticks >= 5 && tier > TIER_HIGHEST && since_change > Duration::from_secs(10) {
        return Some(tier - 1);
    }
    None
}

fn mix_frame(shared: &Arc<Shared>) -> Vec<f32> {
    let mut out = vec![0f32; FRAME_SAMPLES];
    let peers: Vec<(String, Arc<Mutex<Peer>>)> = shared
        .peers
        .lock()
        .unwrap()
        .iter()
        .map(|(id, peer)| (id.clone(), peer.clone()))
        .collect();
    let deafened = shared.deafened.load(Ordering::Relaxed);
    for (peer_id, peer) in peers {
        let mut guard = peer.lock().unwrap();
        let Peer {
            recv_packets,
            decoder,
            jitter,
            locally_muted,
            last_level,
            playing,
            playing_on_at,
            last_loud_at,
            ..
        } = &mut *guard;
        if *recv_packets == 0 {
            continue;
        }
        let decoder = match decoder.as_mut() {
            Some(decoder) => decoder,
            None => continue,
        };
        let mut frame = [0i16; FRAME_SAMPLES];
        let result = jitter.pull(decoder, &mut frame);
        let mut sum = 0f64;
        for sample in frame.iter() {
            let value = *sample as f64 / 32768.0;
            sum += value * value;
        }
        let rms = (sum / FRAME_SAMPLES as f64).sqrt() as f32;
        if !result.concealed {
            shared.decoded_frames.fetch_add(1, Ordering::Relaxed);
            if rms > 0.001 {
                shared.decoded_nonzero.fetch_add(1, Ordering::Relaxed);
            }
        }
        *last_level = if result.concealed { 0.0 } else { rms };
        // 本地播放电平判定说话：只要有声音在播放就点亮描边。
        // 进入阈值很低（轻说话也触发），退出阈值更低并叠加最短点亮时长，避免噪声导致描边闪动。
        let blocked = *locally_muted || deafened;
        let now = Instant::now();
        // 不设进入/退出电平阈值：只要有音频在播放（非静音帧）就点亮，静音帧不亮。
        // 1e-4 仅用于过滤浮点噪声（约 -80 dBFS），不是可调阈值。
        const SILENT_RMS: f32 = 1e-4;
        let loud = !result.concealed && rms > SILENT_RMS;
        let quiet = result.concealed || rms <= SILENT_RMS;
        if !blocked && loud {
            *last_loud_at = now;
        }
        if !*playing && !blocked && loud {
            *playing = true;
            *playing_on_at = now;
            *last_loud_at = now;
            let _ = shared.ev.send(AppEvent::Media(MediaEvent::PeerSpeaking(
                peer_id.clone(),
                true,
            )));
        } else if *playing
            && (blocked
                || (quiet
                    && now.duration_since(*playing_on_at) >= Duration::from_millis(350)
                    && now.duration_since(*last_loud_at) >= Duration::from_millis(250)))
        {
            *playing = false;
            let _ = shared.ev.send(AppEvent::Media(MediaEvent::PeerSpeaking(
                peer_id.clone(),
                false,
            )));
        }
        if blocked {
            continue;
        }
        // 成员单独音量 + 音量均衡自动增益
        let mut gain = guard.member_gain.clamp(0.0, 2.0);
        if shared.equalize.load(Ordering::Relaxed) {
            if rms > 0.01 {
                // 目标电平约 -24 dBFS；每帧缓慢逼近，避免音量跳变
                let target = 0.063;
                let desired = (target / rms).clamp(0.3, 2.2);
                guard.auto_gain += (desired - guard.auto_gain) * 0.08;
            } else {
                // 静音时缓慢回落到 1.0，避免下一句开头过冲
                guard.auto_gain += (1.0 - guard.auto_gain) * 0.01;
            }
            guard.auto_gain = guard.auto_gain.clamp(0.3, 2.2);
            gain *= guard.auto_gain;
        } else if (guard.auto_gain - 1.0).abs() > 0.001 {
            guard.auto_gain = 1.0;
        }
        for index in 0..FRAME_SAMPLES {
            out[index] += frame[index] as f32 / 32768.0 * gain;
        }
    }
    for value in out.iter_mut() {
        let gain = f32::from_bits(shared.playback_gain.load(Ordering::Relaxed));
        *value = soft_clip(*value * gain);
    }
    out
}

fn media_loop(shared: Arc<Shared>) {
    // 每个码率档位一个编码器：高保真档使用更高复杂度
    let mut encoders: Vec<Option<Encoder>> = TIERS
        .iter()
        .enumerate()
        .map(|(tier, bitrate)| {
            let complexity = match tier {
                0 => 7,
                1 => 6,
                _ => 5,
            };
            Encoder::new(*bitrate, complexity, true)
        })
        .collect();
    if encoders[TIER_HIGHEST].is_none() {
        let _ = shared
            .ev
            .send(AppEvent::Media(MediaEvent::Error("Opus 编码器初始化失败".into())));
        return;
    }
    let mut denoiser = Denoiser::new();
    let mut frame = [0i16; FRAME_SAMPLES];
    let mut packet = [0u8; 1275];
    let mut phase = 0.0f32;
    let mut speaking = false;
    let mut speak_counter = 0u32;
    let mut last_level = Instant::now() - Duration::from_millis(200);
    let mut next_tick = Instant::now();
    let mut last_mix = Instant::now();

    while !shared.stop.load(Ordering::Relaxed) {
        next_tick += Duration::from_millis(20);
        let now = Instant::now();
        if next_tick > now {
            std::thread::sleep(next_tick - now);
        } else if now.duration_since(next_tick) > Duration::from_millis(200) {
            next_tick = now;
        }

        denoiser.configure(
            shared.noise_enabled.load(Ordering::Relaxed),
            shared.noise_level.load(Ordering::Relaxed) as u8,
        );

        let mut have_frame = false;
        // 自测：优先使用 WAV 文件作为输入源（模拟真实麦克风采集）
        {
            let mut guard = shared.wav_input.lock().unwrap();
            if let Some((samples, position)) = guard.as_mut() {
                if !samples.is_empty() {
                    for sample in frame.iter_mut() {
                        *sample = samples[*position];
                        *position = if *position + 1 >= samples.len() {
                            0
                        } else {
                            *position + 1
                        };
                    }
                    have_frame = true;
                }
            }
        }
        if !have_frame && shared.synthetic {
            for sample in frame.iter_mut() {
                phase += std::f32::consts::TAU * 440.0 / 48_000.0;
                if phase > std::f32::consts::TAU {
                    phase -= std::f32::consts::TAU;
                }
                *sample = (phase.sin() * 0.22 * 32767.0) as i16;
            }
            have_frame = true;
        } else if !have_frame {
            let queue = shared.capture_queue.lock().unwrap().clone();
            if let Some(queue) = queue {
                let mut queue = queue.lock().unwrap();
                if queue.len() >= FRAME_SAMPLES {
                    for sample in frame.iter_mut() {
                        *sample = queue.pop_front().unwrap_or(0);
                    }
                    have_frame = true;
                }
            }
        }

        if have_frame {
            let rms = denoiser.process(&mut frame);
            *shared.local_level.lock().unwrap() = rms;
            // 按设置应用麦克风音量（0~200%），在编码前统一增益
            let mic_gain = f32::from_bits(shared.mic_gain.load(Ordering::Relaxed));
            if (mic_gain - 1.0).abs() > 0.001 {
                for sample in frame.iter_mut() {
                    *sample = ((*sample as f32) * mic_gain).clamp(-32768.0, 32767.0) as i16;
                }
            }
            let now_speaking = rms > 0.02;
            if now_speaking != speaking {
                speak_counter += 1;
                if speak_counter >= 2 {
                    speaking = now_speaking;
                    speak_counter = 0;
                    shared.speaking.store(speaking, Ordering::Relaxed);
                    shared.signal_self_state(speaking);
                    let _ = shared
                        .ev
                        .send(AppEvent::Media(MediaEvent::Speaking(speaking)));
                }
            } else {
                speak_counter = 0;
            }
            if last_level.elapsed() >= Duration::from_millis(100) {
                last_level = Instant::now();
                let _ = shared.ev.send(AppEvent::Media(MediaEvent::Level(rms)));
            }

            if !shared.muted.load(Ordering::Relaxed) {
                let seq = shared.send_seq.fetch_add(1, Ordering::Relaxed);
                let ts = shared.send_ts.fetch_add(FRAME_SAMPLES as u32, Ordering::Relaxed);
                // 只对当前有对端使用的档位编码，并只发给处于该档位的对端
                for tier in shared.active_tiers() {
                    let encoded = encoders
                        .get_mut(tier)
                        .and_then(|encoder| encoder.as_mut())
                        .and_then(|encoder| encoder.encode(&frame, &mut packet));
                    if let Some(len) = encoded {
                        send_audio_packet(&shared, seq, ts, &packet[..len], tier);
                    }
                }
            }
        }

        if last_mix.elapsed() >= Duration::from_millis(19) {
            last_mix = Instant::now();
            let mixed = mix_frame(&shared);
            let queue = shared.playback_queue.lock().unwrap().clone();
            if let Some(queue) = queue {
                let mut queue = queue.lock().unwrap();
                if queue.len() > 48_000 {
                    let drop_count = queue.len().saturating_sub(48_000 / 2);
                    for _ in 0..drop_count {
                        queue.pop_front();
                    }
                }
                for value in &mixed {
                    queue.push_back((value.clamp(-1.0, 1.0) * 32767.0) as i16);
                }
                shared
                    .playback_pushed
                    .fetch_add(FRAME_SAMPLES as u64, Ordering::Relaxed);
            }
            // 自测录制：保存真正写往扬声器的音频
            if shared.record_path.lock().unwrap().is_some() {
                let mut recorded = shared.recorded.lock().unwrap();
                if recorded.len() < 48_000 * 30 {
                    for value in &mixed {
                        recorded.push((value.clamp(-1.0, 1.0) * 32767.0) as i16);
                    }
                }
            }
        }
    }
    // 自测：把录到的播放音频写成 WAV，作为解码结果确实到达输出的证据
    let record = shared.record_path.lock().unwrap().clone();
    if let Some(path) = record {
        let samples = shared.recorded.lock().unwrap().clone();
        if !samples.is_empty() {
            let _ = crate::audio::wav::write_wav(std::path::Path::new(&path), &samples);
        }
    }
}

fn stats_loop(shared: Arc<Shared>) {
    let mut previous: HashMap<String, (u64, u64, u64)> = HashMap::new();
    let mut ticks: u32 = 0;
    while !shared.stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(1000));
        if shared.stop.load(Ordering::Relaxed) {
            break;
        }
        ticks += 1;
        let peer_list: Vec<(String, Arc<Mutex<Peer>>)> = shared
            .peers
            .lock()
            .unwrap()
            .iter()
            .map(|(id, peer)| (id.clone(), peer.clone()))
            .collect();
        let peer_count = peer_list.len() + 1;
        let high_desired = shared.high_fidelity.load(Ordering::Relaxed);
        let relay_ready = shared.relay_addr.lock().unwrap().is_some();
        let mut infos = Vec::new();
        let mut total_recv = 0f64;
        let mut total_sent = 0f64;
        let mut total_loss = 0f64;
        let mut total_rtt = 0f64;
        let mut rtt_count = 0f64;
        let mut jitter = 0f64;

        for (id, peer) in &peer_list {
            let mut guard = peer.lock().unwrap();
            let counters = (guard.recv_bytes, guard.sent_bytes, guard.nack_sent);
            let prev = previous.get(id).copied().unwrap_or((0, 0, 0));
            let recv_delta = counters.0.saturating_sub(prev.0);
            let sent_delta = counters.1.saturating_sub(prev.1);
            let nack_delta = counters.2.saturating_sub(prev.2);
            previous.insert(id.clone(), counters);
            let recv_kbps = recv_delta as f64 * 8.0 / 1000.0;
            let sent_kbps = sent_delta as f64 * 8.0 / 1000.0;
            let loss = if recv_delta + nack_delta > 0 {
                (nack_delta as f64 / (recv_delta + nack_delta) as f64).min(1.0)
            } else {
                0.0
            };
            let now = Instant::now();
            // ---- 空闲保活与通道失效检测 ----
            // 心跳每 2 秒一发，双方都不说话时也能持续刷新 NAT 映射；
            // 超过阈值没收到包则判定该通道失效，先切中继保底，再按退避重打洞。
            if let Some(addr) = guard.confirmed {
                let relay_path = guard
                    .types
                    .get(&addr)
                    .map(|kind| kind == "relay")
                    .unwrap_or(false);
                if !relay_path {
                    if now.duration_since(guard.last_direct_rx)
                        > Duration::from_millis(DIRECT_TIMEOUT_MS)
                    {
                        drop(guard);
                        shared.switch_to_relay(peer);
                        guard = peer.lock().unwrap();
                    }
                } else if now.duration_since(guard.last_relay_rx)
                    > Duration::from_millis(RELAY_TIMEOUT_MS)
                {
                    // 中继也不可用：清空确认，退回候选广播继续重打洞
                    guard.confirmed = None;
                    guard.mode = "重连中".to_string();
                    guard.degraded = true;
                    guard.recover_attempts = 0;
                    guard.next_recover_at = now;
                }
            }
            let confirmed = guard.confirmed.is_some();
            // 逐级自适应：连接建立时用高保真档，按丢包 / RTT / 抖动每档逐步下调，
            // 网络持续良好时再逐档升回高保真
            if confirmed {
                let peer_jitter = guard.jitter.jitter_ms;
                let congested = loss > 0.08 || guard.rtt_ms > 400.0 || peer_jitter > 60.0 || peer_count > 9;
                let healthy = loss < 0.03
                    && (guard.rtt_ms == 0.0 || guard.rtt_ms < 250.0)
                    && peer_jitter < 40.0
                    && peer_count <= 9;
                if congested {
                    guard.good_ticks = 0;
                    guard.bad_ticks = guard.bad_ticks.saturating_add(1);
                } else if healthy {
                    guard.bad_ticks = 0;
                    guard.good_ticks = guard.good_ticks.saturating_add(1);
                } else {
                    guard.bad_ticks = 0;
                    guard.good_ticks = 0;
                }
                if !high_desired {
                    if guard.tier != TIER_LOWEST {
                        guard.tier = TIER_LOWEST;
                        guard.tier_changed = now;
                    }
                } else if let Some(next) = next_tier(
                    guard.tier,
                    guard.bad_ticks,
                    guard.good_ticks,
                    guard.tier_changed.elapsed(),
                    high_desired,
                ) {
                    guard.tier = next;
                    guard.tier_changed = now;
                    guard.bad_ticks = 0;
                    guard.good_ticks = 0;
                }
            }
            total_recv += recv_kbps;
            total_sent += sent_kbps;
            total_loss += loss;
            if guard.rtt_ms > 0.0 {
                total_rtt += guard.rtt_ms;
                rtt_count += 1.0;
            }
            jitter = jitter.max(guard.jitter.jitter_ms);
            infos.push(PeerInfo {
                peer_id: id.clone(),
                mode: if confirmed {
                    guard.mode.clone()
                } else {
                    "协商中".to_string()
                },
                recv_kbps,
                sent_kbps,
                rtt_ms: guard.rtt_ms,
                loss,
                high_tier: guard.tier == TIER_HIGHEST,
                recv_level: guard.last_level,
            });

            // ---- 重打洞：按指数退避重新交换候选并打洞，避免重连风暴 ----
            let needs_recover = guard.degraded || guard.confirmed.is_none();
            if needs_recover && now >= guard.next_recover_at {
                guard.recover_attempts = guard.recover_attempts.saturating_add(1);
                guard.next_recover_at = now + recover_delay(guard.recover_attempts, id);
                let attempts = guard.recover_attempts;
                drop(guard);
                // 重新向所有已知候选打洞（含中继），并主动补发自己的候选
                shared.punch_peer(peer);
                shared.send_candidates(id, relay_ready);
                if attempts >= 2 {
                    // 从第二次尝试起再请求对端刷新候选（NAT 重绑定后需要新地址）
                    shared.signal(id, json!({"kind": "need-candidates"}));
                }
                guard = peer.lock().unwrap();
            }
        }

        // 定期发送 STUN 绑定请求，直到获得公网映射
        if ticks % 8 == 0 && shared.srflx.lock().unwrap().is_empty() {
            shared.send_stun_binding();
        }
        let ping_due = ticks % PING_INTERVAL_TICKS == 0;
        if ping_due {
            for (_, peer) in &peer_list {
                let (endpoints, confirmed) = {
                    let guard = peer.lock().unwrap();
                    (guard.endpoints.clone(), guard.confirmed)
                };
                let tick = now_ms();
                let mut packet = vec![2u8, 0, 0, 0, 0];
                packet.extend_from_slice(&tick.to_le_bytes());
                if let Some(addr) = confirmed {
                    let relay = {
                        let guard = peer.lock().unwrap();
                        guard.types.get(&addr).map(|t| t == "relay").unwrap_or(false)
                    };
                    shared.send_one(addr, &packet, relay);
                } else {
                    for addr in endpoints {
                        let relay = {
                            let guard = peer.lock().unwrap();
                            guard.types.get(&addr).map(|t| t == "relay").unwrap_or(false)
                        };
                        shared.send_one(addr, &packet, relay);
                    }
                }
                peer.lock().unwrap().pings.insert(tick, Instant::now());
            }
        }

        let turn = shared.turn.lock().unwrap();
        let stats = MediaStats {
            peers: infos,
            local_port: shared.local_addr.port(),
            turn_active: turn.is_some(),
            turn_proto: shared.turn_proto.lock().unwrap().clone(),
            uplink_kbps: total_sent,
            downlink_kbps: total_recv,
            loss: if peer_count > 1 {
                total_loss / (peer_count - 1) as f64
            } else {
                0.0
            },
            rtt_ms: if rtt_count > 0.0 { total_rtt / rtt_count } else { 0.0 },
            jitter_ms: jitter,
            mic_level: *shared.local_level.lock().unwrap(),
            codec: if high_desired {
                "Opus 自适应 96/64/48/32kbps".to_string()
            } else {
                "Opus 32kbps".to_string()
            },
            playback_underruns: shared
                .playback
                .lock()
                .unwrap()
                .as_ref()
                .map(|playback| playback.underruns.load(Ordering::Relaxed))
                .unwrap_or(0),
            decoded_frames: shared.decoded_frames.load(Ordering::Relaxed),
            decoded_nonzero: shared.decoded_nonzero.load(Ordering::Relaxed),
            playback_pushed: shared.playback_pushed.load(Ordering::Relaxed),
            playback_active: shared.playback_active.load(Ordering::Relaxed),
        };
        drop(turn);
        let _ = shared.ev.send(AppEvent::Media(MediaEvent::Stats(stats)));
    }
}

fn control_loop(shared: Arc<Shared>, rx: Receiver<MediaCmd>) {
    while !shared.stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(command) => match command {
                MediaCmd::Signal { from, data } => shared.handle_signal(from, data),
                MediaCmd::SetPeers(peers) => {
                    let existing: HashSet<String> =
                        shared.peers.lock().unwrap().keys().cloned().collect();
                    for id in &peers {
                        if !existing.contains(id) {
                            shared.ensure_peer(id);
                            shared.add_peer(id);
                        }
                    }
                    let wanted: HashSet<String> = peers.into_iter().collect();
                    for id in existing {
                        if !wanted.contains(&id) {
                            shared.remove_peer(&id);
                        }
                    }
                }
                MediaCmd::SetMuted(muted) => {
                    shared.muted.store(muted, Ordering::Relaxed);
                    let speaking = shared.speaking.load(Ordering::Relaxed);
                    shared.signal_self_state(speaking);
                }
                MediaCmd::SetDeafened(deafened) => {
                    shared.deafened.store(deafened, Ordering::Relaxed);
                }
                MediaCmd::SetPeerMuted(id, muted) => {
                    if let Some(peer) = shared.peer_for_id(&id) {
                        peer.lock().unwrap().locally_muted = muted;
                    }
                }
                MediaCmd::SetNoise(enabled, level) => {
                    shared.noise_enabled.store(enabled, Ordering::Relaxed);
                    shared.noise_level.store(level as u32, Ordering::Relaxed);
                }
                MediaCmd::SetVolume { mic, playback } => {
                    shared
                        .mic_gain
                        .store(mic.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
                    shared
                        .playback_gain
                        .store(playback.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
                }
                MediaCmd::SetHighFidelity(enabled) => {
                    shared.high_fidelity.store(enabled, Ordering::Relaxed);
                    for peer in shared.peers.lock().unwrap().values() {
                        let mut guard = peer.lock().unwrap();
                        // 关闭时直接落到最低档；重新开启时从高保真重新开始自适应
                        guard.tier = if enabled { TIER_HIGHEST } else { TIER_LOWEST };
                        guard.tier_changed = Instant::now();
                        guard.bad_ticks = 0;
                        guard.good_ticks = 0;
                    }
                }
                MediaCmd::SetDevices(mic, speaker) => {
                    *shared.mic_device.lock().unwrap() = mic.clone();
                    *shared.speaker_device.lock().unwrap() = speaker.clone();
                    let buffer = shared.buffer_ms.load(Ordering::Relaxed);
                    shared.start_audio(&mic, &speaker, buffer);
                }
                MediaCmd::SetPeerGain(peer, gain) => {
                    let clamped = gain.clamp(0.0, 2.0);
                    shared
                        .peer_gains
                        .lock()
                        .unwrap()
                        .insert(peer.clone(), clamped);
                    if let Some(handle) = shared.peer_for_id(&peer) {
                        handle.lock().unwrap().member_gain = clamped;
                    }
                }
                MediaCmd::SetEqualize(enabled) => {
                    shared.equalize.store(enabled, Ordering::Relaxed);
                    if !enabled {
                        // 关闭均衡时立即恢复手动音量
                        for peer in shared.peers.lock().unwrap().values() {
                            peer.lock().unwrap().auto_gain = 1.0;
                        }
                    }
                }
                MediaCmd::Stop => break,
            },
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }
    shared.stop.store(true, Ordering::Relaxed);
    shared.stop_audio();
    if let Some(turn) = shared.turn.lock().unwrap().take() {
        turn.close();
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_steps_one_level_at_a_time() {
        // 拥塞：每 2.5 秒最多下调一档，逐级到最低档为止
        assert_eq!(next_tier(0, 2, 0, Duration::from_secs(3), true), Some(1));
        assert_eq!(next_tier(1, 2, 0, Duration::from_secs(3), true), Some(2));
        assert_eq!(next_tier(2, 2, 0, Duration::from_secs(3), true), Some(3));
        assert_eq!(next_tier(3, 5, 0, Duration::from_secs(30), true), None);
        // 冷却期内不调整
        assert_eq!(next_tier(0, 2, 0, Duration::from_secs(1), true), None);
        // 恢复：需要连续 5 个良好周期且距上次变化超过 10 秒，才升一档
        assert_eq!(next_tier(2, 0, 5, Duration::from_secs(3), true), None);
        assert_eq!(next_tier(2, 0, 5, Duration::from_secs(11), true), Some(1));
        assert_eq!(next_tier(1, 0, 5, Duration::from_secs(11), true), Some(0));
        assert_eq!(next_tier(0, 0, 5, Duration::from_secs(30), true), None);
        // 关闭高保真：直接落到最低档
        assert_eq!(next_tier(0, 0, 0, Duration::from_secs(0), false), Some(TIER_LOWEST));
        assert_eq!(next_tier(3, 0, 0, Duration::from_secs(0), false), None);
    }
}
