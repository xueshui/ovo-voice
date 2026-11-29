//! OVO Rust 客户端自测：直接驱动信令 / 会话 / 媒体模块，对本地服务端做端到端验证。
//! 运行： $env:OVO_SERVER="ws://127.0.0.1:8126/ws"; cargo run --release --bin selftest

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};
use serde_json::{json, Value};

use ovo_client::audio::denoise::Denoiser;
use ovo_client::audio::jitter::JitterBuffer;
use ovo_client::audio::opus::{Decoder, Encoder};
use ovo_client::events::AppEvent;
use ovo_client::media::{self, MediaConfig, MediaEvent, MediaHandle, MediaStats};
use ovo_client::protocol::Incoming;
use ovo_client::session::{Effect, Session};
use ovo_client::settings::Settings;
use ovo_client::signaling::{self, SignalingHandle};

struct Ctx {
    ev_tx: Sender<AppEvent>,
    ev_rx: Receiver<AppEvent>,
    sig: SignalingHandle,
    session: Session,
    pending_signals: Vec<(String, Value)>,
    password_required: Option<String>,
    last_error: Option<String>,
    stats: Vec<MediaStats>,
    infos: Vec<String>,
    media: Option<MediaHandle>,
    record_path: Option<String>,
    /// 本地播放电平判定出的“开始说话 / 结束说话”次数
    speaking_on: u32,
    speaking_off: u32,
}

impl Ctx {
    fn connect(url: &str) -> Self {
        let (ev_tx, ev_rx) = unbounded();
        let sig = signaling::spawn(url.to_string(), None, 0, ev_tx.clone());
        let mut session = Session::default();
        session.server_url = url.to_string();
        session.http_base = Session::http_base_of(url);
        Self {
            ev_tx,
            ev_rx,
            sig,
            session,
            pending_signals: Vec::new(),
            password_required: None,
            last_error: None,
            stats: Vec::new(),
            infos: Vec::new(),
            media: None,
            record_path: None,
            speaking_on: 0,
            speaking_off: 0,
        }
    }

    fn poll(&mut self, duration: Duration) {
        let end = Instant::now() + duration;
        loop {
            let now = Instant::now();
            if now >= end {
                break;
            }
            let remaining = end - now;
            match self.ev_rx.recv_timeout(remaining.min(Duration::from_millis(40))) {
                Ok(event) => self.handle(event),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    fn wait_until(&mut self, timeout: Duration, predicate: impl Fn(&Ctx) -> bool) -> bool {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if predicate(self) {
                return true;
            }
            self.poll(Duration::from_millis(40));
        }
        predicate(self)
    }

    fn handle(&mut self, event: AppEvent) {
        if std::env::var("OVO_TRACE").is_ok() {
            match &event {
                AppEvent::SignalMessage(message) => println!(
                    "[trace {}ms] <- {}",
                    START.with(|start| start.elapsed().as_millis()),
                    message.kind
                ),
                AppEvent::SignalDisconnected { reason, .. } => {
                    println!("[trace] disconnected {reason}")
                }
                AppEvent::Media(_) => {}
                _ => {}
            }
        }
        match event {
            AppEvent::SignalMessage(message) => {
                if message.kind == "signal" {
                    if let (Some(from), Some(data)) = (message.from.clone(), message.data.clone()) {
                        if let Some(media) = &self.media {
                            media.signal(from, data);
                        } else {
                            self.pending_signals.push((from, data));
                        }
                    }
                }
                if message.kind == "guild_state" || message.kind == "guild_updated" {
                    if let Some(guild) = &message.guild {
                        println!(
                            "[trace] {} guild={} members={:?}",
                            message.kind,
                            guild.id,
                            guild
                                .members
                                .iter()
                                .map(|member| member.id.clone())
                                .collect::<Vec<_>>()
                        );
                    }
                }
                if message.kind == "error" {
                    println!(
                        "[error] code={:?} message={:?}",
                        message.code, message.message
                    );
                    self.last_error = message.code.clone();
                }
                let effects = self.session.handle(message);
                for effect in effects {
                    self.apply(effect);
                }
            }
            AppEvent::SignalDisconnected { reason, .. } => {
                println!("[warn] 信令断开：{reason}");
            }
            AppEvent::Media(event) => match event {
                MediaEvent::Stats(stats) => self.stats.push(stats),
                MediaEvent::Info(info) => self.infos.push(info),
                MediaEvent::Error(error) => self.infos.push(format!("错误：{error}")),
                MediaEvent::PeerSpeaking(_, speaking) => {
                    if speaking {
                        self.speaking_on += 1;
                    } else {
                        self.speaking_off += 1;
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn apply(&mut self, effect: Effect) {
        match effect {
            Effect::PasswordRequired(code) => self.password_required = Some(code),
            Effect::Signal { from, data } => {
                if let Some(media) = &self.media {
                    media.signal(from, data);
                } else {
                    self.pending_signals.push((from, data));
                }
            }
            Effect::JoinGuild(id) => {
                self.sig.send(json!({"type": "guild.join", "guildId": id}));
            }
            Effect::Toast(message) => println!("[toast] {message}"),
            _ => {}
        }
    }

    fn send(&self, value: Value) {
        self.sig.send(value);
    }

    fn register(&mut self, username: &str, name: &str) {
        self.send(json!({
            "type": "auth.register",
            "username": username,
            "password": "selftest123",
            "name": name,
        }));
        let ok = self.wait_until(Duration::from_secs(6), |ctx| ctx.session.authenticated);
        if !ok {
            println!("[warn] 注册/登录未完成，状态：{}", self.session.status);
        }
    }

    fn join_code(&mut self, code: &str, password: Option<&str>) {
        self.session.set_join_code(code.to_string());
        let mut payload = json!({"type": "guild.join", "code": code});
        if let Some(password) = password {
            payload["password"] = json!(password);
        }
        self.send(payload);
    }

    fn start_media(&mut self) {
        let peers: Vec<String> = self
            .session
            .members
            .iter()
            .map(|member| member.id.clone())
            .collect();
        let settings = Settings::default();
        let mut cfg = MediaConfig::from_settings(
            self.session.connection_id.clone(),
            Vec::new(),
            self.session.ice_servers.clone(),
            &settings,
        );
        // 优先用真实录音文件作为输入源；没有时退回 440Hz 合成音
        if let Ok(wav) = std::env::var("OVO_TEST_WAV") {
            if !wav.trim().is_empty() {
                cfg.input_wav = Some(wav);
            } else {
                cfg.synthetic = true;
            }
        } else {
            cfg.synthetic = true;
        }
        if let Ok(dir) = std::env::var("OVO_TEST_RECORD_DIR") {
            let path = std::path::Path::new(&dir)
                .join(format!("playback-{}.wav", self.session.connection_id));
            cfg.record_output = Some(path.display().to_string());
            self.record_path = cfg.record_output.clone();
        }
        // 空闲保活测试：双方都不发语音，只保留心跳
        if std::env::var("OVO_TEST_IDLE").is_ok() {
            cfg.muted = true;
            cfg.synthetic = false;
            cfg.input_wav = None;
        }
        match media::start(cfg, self.sig.clone(), self.ev_tx.clone()) {
            Ok(handle) => {
                handle.set_peers(peers);
                for (from, data) in self.pending_signals.drain(..) {
                    handle.signal(from, data);
                }
                self.media = Some(handle);
            }
            Err(error) => println!("[warn] 媒体启动失败：{error}"),
        }
    }

    fn best_recv(&self) -> f64 {
        let mut best: f64 = 0.0;
        for stats in &self.stats {
            for peer in &stats.peers {
                if peer.recv_kbps > best {
                    best = peer.recv_kbps;
                }
            }
        }
        best
    }

    fn best_mode(&self) -> String {
        for stats in self.stats.iter().rev() {
            for peer in &stats.peers {
                if peer.recv_kbps > 1.0 {
                    return peer.mode.clone();
                }
            }
        }
        "未连接".to_string()
    }

    fn best_rtt(&self) -> f64 {
        let mut best = f64::MAX;
        for stats in &self.stats {
            for peer in &stats.peers {
                if peer.rtt_ms > 0.0 && peer.rtt_ms < best {
                    best = peer.rtt_ms;
                }
            }
        }
        if best == f64::MAX {
            0.0
        } else {
            best
        }
    }
}

fn rms_of(samples: &[i16]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples
        .iter()
        .map(|sample| {
            let value = *sample as f64 / 32768.0;
            value * value
        })
        .sum();
    (sum / samples.len() as f64).sqrt()
}

fn check(pass: bool, name: &str, detail: &str) {
    println!("{} {name} {detail}", if pass { "[PASS]" } else { "[FAIL]" });
    if !pass {
        FAILED.store(FAILED.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
    }
    PASSED.store(PASSED.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
}

static PASSED: AtomicUsize = AtomicUsize::new(0);
static FAILED: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static START: Instant = Instant::now();
}

fn main() {
    let url = std::env::var("OVO_SERVER").unwrap_or_else(|_| "ws://127.0.0.1:8126/ws".to_string());
    let http_base = Session::http_base_of(&url);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or(0);
    println!("服务端：{url}  HTTP：{http_base}");

    if !std::net::TcpStream::connect_timeout(
        &"127.0.0.1:8126".parse().unwrap(),
        Duration::from_secs(2),
    )
    .is_ok()
    {
        println!("[FAIL] 本地服务端未启动（127.0.0.1:8126）");
        std::process::exit(2);
    }

    // 1. 账号
    let mut alice = Ctx::connect(&url);
    let mut bob = Ctx::connect(&url);
    alice.register(&format!("rs_a_{stamp}"), "自测甲");
    bob.register(&format!("rs_b_{stamp}"), "自测乙");
    check(
        alice.session.authenticated && bob.session.authenticated,
        "注册登录",
        &format!(
            "甲={} 乙={}",
            alice.session.account_name, bob.session.account_name
        ),
    );
    if std::env::var("OVO_SEED_SETTINGS").is_ok() {
        let mut settings = Settings::load();
        settings.server_url = url.clone();
        settings.account_username = format!("rs_a_{stamp}");
        settings.account_name = alice.session.account_name.clone();
        settings.account_token = alice.session.token.clone();
        settings.auto_login_enabled = true;
        settings.save();
        println!("[info] 已写入自动登录设置：{}", Settings::path().display());
    }
    check(
        alice.session.ice_servers.iter().any(|server| {
            server
                .urls
                .iter()
                .any(|url| url.to_ascii_lowercase().starts_with("turn:"))
        }),
        "ICE/TURN 凭证",
        &format!("{} 组 ICE 服务器", alice.session.ice_servers.len()),
    );

    // 2. 建房 / 房间号
    alice.send(json!({"type": "guild.create", "name": "Rust 自测房", "header": "aurora"}));
    let created = alice.wait_until(Duration::from_secs(6), |ctx| {
        ctx.session.current_guild_id.is_some()
    });
    let guild_id = alice.session.current_guild_id.clone().unwrap_or_default();
    let code = alice.session.current_guild_code.clone();
    let default_channel_ok = alice.session.channels.len() == 1
        && alice.session.channels[0].name == "频道1";
    check(
        created
            && code.len() == 6
            && code.chars().all(|ch| ch.is_ascii_digit())
            && default_channel_ok,
        "创建房间 / 6 位房间号 / 默认频道1",
        &format!("code={code} 初始频道={}", alice.session.channels.len()),
    );

    // 3. 按房间号加入
    bob.join_code(&code, None);
    let joined = bob.wait_until(Duration::from_secs(6), |ctx| {
        ctx.session.current_guild_id.as_deref() == Some(guild_id.as_str())
    });
    check(joined, "按房间号加入", &format!("成员={}", bob.session.online_count));

    // 4. 频道上限 6（新房间默认带一个「频道1」）
    for index in 2..=6 {
        alice.send(json!({"type": "guild.addChannel", "name": format!("频道{index}")}));
        let expected = index;
        alice.wait_until(Duration::from_secs(4), |ctx| {
            ctx.session.channels.len() >= expected
        });
        println!(
            "[info] 添加频道 {index} 后：{} 个（{:?}）",
            alice.session.channels.len(),
            alice
                .session
                .channels
                .iter()
                .map(|channel| channel.name.clone())
                .collect::<Vec<_>>()
        );
    }
    alice.send(json!({"type": "guild.addChannel", "name": "溢出频道"}));
    alice.poll(Duration::from_millis(1200));
    check(
        alice.session.channels.len() == 6,
        "每房间最多 6 个频道",
        &format!("当前 {} 个，第 7 个被拒绝", alice.session.channels.len()),
    );

    // 5. 进入密码
    alice.send(json!({"type": "guild.setPassword", "password": "1234"}));
    let locked = alice.wait_until(Duration::from_secs(4), |ctx| ctx.session.is_guild_locked);
    bob.send(json!({"type": "guild.leave"}));
    bob.wait_until(Duration::from_secs(4), |ctx| ctx.session.current_guild_id.is_none());
    bob.password_required = None;
    bob.join_code(&code, None);
    let ask = bob.wait_until(Duration::from_secs(4), |ctx| {
        ctx.password_required.is_some()
    });
    bob.last_error = None;
    bob.join_code(&code, Some("9999"));
    let wrong = bob.wait_until(Duration::from_secs(4), |ctx| {
        ctx.last_error.as_deref() == Some("bad_password")
    });
    bob.join_code(&code, Some("1234"));
    let entered = bob.wait_until(Duration::from_secs(5), |ctx| {
        ctx.session.current_guild_id.as_deref() == Some(guild_id.as_str())
    });
    check(
        locked && ask && wrong && entered,
        "房主设置进入密码",
        &format!("需要密码={ask} 错误密码拒绝={wrong} 正确密码进入={entered}"),
    );

    // 6. 踢人
    let bob_id = bob.session.connection_id.clone();
    println!(
        "[info] 踢人前：甲房间={:?} 甲连接={} 乙连接={bob_id} 乙房间={:?} 乙成员数={}",
        alice.session.current_guild_id,
        alice.session.connection_id,
        bob.session.current_guild_id,
        bob.session.members.len()
    );
    alice.send(json!({"type": "guild.kick", "targetId": bob_id}));
    let kicked = bob.wait_until(Duration::from_secs(5), |ctx| {
        ctx.session.current_guild_id.is_none()
    });
    check(kicked, "房主踢人", "被踢成员已退出房间");
    bob.join_code(&code, Some("1234"));
    bob.wait_until(Duration::from_secs(5), |ctx| {
        ctx.session.current_guild_id.as_deref() == Some(guild_id.as_str())
    });

    // 7. 解散房间
    alice.send(json!({"type": "guild.dissolve"}));
    let dissolved = bob.wait_until(Duration::from_secs(5), |ctx| {
        ctx.session.current_guild_id.is_none()
    });
    check(dissolved, "房主解散房间", "所有成员已退出");
    alice.wait_until(Duration::from_secs(4), |ctx| {
        ctx.session.current_guild_id.is_none()
    });

    // 8. 头像 / 头图压缩与缓存
    alice.send(json!({"type": "guild.create", "name": "上传自测房", "header": "ocean"}));
    alice.wait_until(Duration::from_secs(6), |ctx| {
        ctx.session.current_guild_id.is_some()
    });
    let upload_guild = alice.session.current_guild_id.clone().unwrap_or_default();

    let image_path = std::env::temp_dir().join(format!("ovo-selftest-{stamp}.png"));
    let image = image::RgbImage::from_fn(240, 150, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 160])
    });
    let image_ok = image.save(&image_path).is_ok();
    let avatar_result = image_ok.then(|| {
        ovo_client::http::upload_image(
            &http_base,
            "/api/avatars",
            &alice.session.my_id,
            &image_path.display().to_string(),
            60,
        )
    });
    let header_result = image_ok.then(|| {
        ovo_client::http::upload_image(
            &http_base,
            &format!("/api/guilds/{upload_guild}/header"),
            &alice.session.my_id,
            &image_path.display().to_string(),
            100,
        )
    });
    println!(
        "[info] 头像上传={:?} 头图上传={:?} guild={upload_guild}",
        avatar_result.as_ref().map(|value| value.is_ok()),
        header_result.as_ref().map(|value| value.clone().err())
    );
    let avatar_ok = avatar_result.map(|value| value.is_ok()).unwrap_or(false);
    let header_ok = header_result.map(|value| value.is_ok()).unwrap_or(false);
    let avatar_size = ovo_client::http::fetch(&format!(
        "{http_base}/api/avatars/{}.jpg",
        alice.session.my_id
    ))
    .ok()
    .and_then(|data| image::load_from_memory(&data).ok())
    .map(|img| (img.width(), img.height()));
    let header_size = ovo_client::http::fetch(&format!("{http_base}/api/guilds/{upload_guild}/header"))
        .ok()
        .and_then(|data| image::load_from_memory(&data).ok())
        .map(|img| (img.width(), img.height()));
    check(
        avatar_ok && header_ok && avatar_size == Some((60, 60)) && header_size == Some((100, 100)),
        "头像 60×60 / 头图 100×100",
        &format!("头像={avatar_size:?} 头图={header_size:?}"),
    );

    // 9. 媒体端到端（合成音源，UDP 打洞 / TURN）
    bob.join_code(&alice.session.current_guild_code.clone(), None);
    bob.wait_until(Duration::from_secs(6), |ctx| {
        ctx.session.current_guild_id.as_deref() == Some(upload_guild.as_str())
    });
    let channel_id = alice
        .session
        .channels
        .first()
        .map(|channel| channel.id.clone())
        .unwrap_or_default();
    alice.send(json!({"type": "channel.join", "channelId": channel_id}));
    alice.wait_until(Duration::from_secs(5), |ctx| ctx.session.is_in_channel);
    bob.send(json!({"type": "channel.join", "channelId": channel_id}));
    bob.wait_until(Duration::from_secs(5), |ctx| ctx.session.is_in_channel);
    alice.poll(Duration::from_millis(800));
    bob.poll(Duration::from_millis(800));
    println!(
        "[info] 频道成员：甲看到 {} 人，乙看到 {} 人",
        alice.session.members.len(),
        bob.session.members.len()
    );

    alice.start_media();
    bob.start_media();
    // 复现“静默一段时间后再说话”：乙先停止发送 8 秒，甲收不到任何音频包；
    // 再恢复发送，甲必须能重新同步抖动缓冲、解码并出声。
    let resume = std::env::var("OVO_TEST_RESUME").is_ok();
    if resume {
        if let Some(media) = &bob.media {
            media.set_muted(true);
        }
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until {
            alice.poll(Duration::from_millis(50));
            bob.poll(Duration::from_millis(50));
        }
        let base_decoded = alice.stats.last().map(|stats| stats.decoded_frames).unwrap_or(0);
        let base_speaking = alice.speaking_on;
        if let Some(media) = &bob.media {
            media.set_muted(false);
        }
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until {
            alice.poll(Duration::from_millis(50));
            bob.poll(Duration::from_millis(50));
        }
        let after_decoded = alice.stats.last().map(|stats| stats.decoded_frames).unwrap_or(0);
        check(
            after_decoded > base_decoded + 50,
            "静默后恢复解码",
            &format!("恢复前解码帧={base_decoded} 恢复后={after_decoded}"),
        );
        check(
            alice.speaking_on > base_speaking,
            "静默后恢复点亮描边",
            &format!("恢复前={base_speaking} 恢复后={}", alice.speaking_on),
        );
    }
    // 固定观察 8 秒，确保采集到 RTT 探测与统计。
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        alice.poll(Duration::from_millis(50));
        bob.poll(Duration::from_millis(50));
    }
    let idle = std::env::var("OVO_TEST_IDLE").is_ok();
    let alice_stats = alice.stats.last().cloned();
    let bob_stats = bob.stats.last().cloned();
    if idle {
        // 空闲保活：双方都不发语音，只靠心跳维持 NAT 映射；观察 8 秒后仍应保持直连
        let modes = |ctx: &Ctx| -> Vec<String> {
            ctx.stats
                .last()
                .map(|stats| stats.peers.iter().map(|peer| peer.mode.clone()).collect())
                .unwrap_or_default()
        };
        let alice_modes = modes(&alice);
        let bob_modes = modes(&bob);
        let all_direct = !alice_modes.is_empty()
            && !bob_modes.is_empty()
            && alice_modes.iter().all(|mode| mode == "直连")
            && bob_modes.iter().all(|mode| mode == "直连");
        check(
            all_direct,
            "空闲心跳保活直连",
            &format!("甲={alice_modes:?} 乙={bob_modes:?}"),
        );
        let alice_rtt = alice.best_rtt();
        let bob_rtt = bob.best_rtt();
        check(
            alice_rtt > 0.0 && bob_rtt > 0.0,
            "空闲心跳回执",
            &format!("甲 RTT {alice_rtt:.1} ms 乙 RTT {bob_rtt:.1} ms"),
        );
        alice.media = None;
        bob.media = None;
        std::thread::sleep(Duration::from_millis(300));
    } else {
        let alice_recv = alice.best_recv();
        let bob_recv = bob.best_recv();
        check(
            alice_recv > 5.0 && bob_recv > 5.0,
            "媒体双向收发",
            &format!("甲收到 {alice_recv:.0} kbps，乙收到 {bob_recv:.0} kbps"),
        );
        let alice_mode = alice.best_mode();
        let bob_mode = bob.best_mode();
        check(
            alice_mode != "未连接" && bob_mode != "未连接",
            "UDP 打洞 / TURN 选路",
            &format!("甲={alice_mode} 乙={bob_mode}"),
        );
        let alice_decoded = alice_stats.as_ref().map(|s| s.decoded_nonzero).unwrap_or(0);
        let bob_decoded = bob_stats.as_ref().map(|s| s.decoded_nonzero).unwrap_or(0);
        let alice_pushed = alice_stats.as_ref().map(|s| s.playback_pushed).unwrap_or(0);
        let bob_pushed = bob_stats.as_ref().map(|s| s.playback_pushed).unwrap_or(0);
        let alice_speaker = alice_stats.as_ref().map(|s| s.playback_active).unwrap_or(false);
        let bob_speaker = bob_stats.as_ref().map(|s| s.playback_active).unwrap_or(false);
        check(
            alice_decoded > 0 && bob_decoded > 0,
            "接收包进入 Opus 解码",
            &format!("甲解码非静音帧={alice_decoded} 乙={bob_decoded}"),
        );
        check(
            alice_pushed > 0 && bob_pushed > 0,
            "解码结果写入扬声器输出",
            &format!(
                "甲推送采样={alice_pushed}（设备={alice_speaker}）乙推送采样={bob_pushed}（设备={bob_speaker}）"
            ),
        );
        // 播放电平驱动的说话描边：只要有声音在播放就应上报 speaking=true
        check(
            alice.speaking_on > 0 && bob.speaking_on > 0,
            "播放电平触发说话描边",
            &format!(
                "甲 开/关={}/{} 乙 开/关={}/{}",
                alice.speaking_on, alice.speaking_off, bob.speaking_on, bob.speaking_off
            ),
        );
        let alice_high = alice_stats
            .as_ref()
            .map(|s| s.peers.iter().any(|peer| peer.high_tier))
            .unwrap_or(false);
        let bob_high = bob_stats
            .as_ref()
            .map(|s| s.peers.iter().any(|peer| peer.high_tier))
            .unwrap_or(false);
        check(
            alice_high && bob_high,
            "连接使用高保真码率档",
            &format!(
                "甲档位={} 乙档位={}",
                if alice_high { "96k" } else { "已下调" },
                if bob_high { "96k" } else { "已下调" }
            ),
        );

        // 停掉媒体，等待播放录制文件落盘，验证输出确实是非静音的真实声音
        alice.media = None;
        bob.media = None;
        std::thread::sleep(Duration::from_millis(1500));
        if let Ok(source) = std::env::var("OVO_TEST_WAV") {
            if let Ok(samples) =
                ovo_client::audio::wav::read_wav_48k_mono(std::path::Path::new(&source))
            {
                let rms = rms_of(&samples);
                println!(
                    "[info] 输入源 {} 采样（{:.1}s），RMS={rms:.4}",
                    samples.len(),
                    samples.len() as f64 / 48_000.0
                );
            }
        }
        for (name, ctx) in [("甲", &alice), ("乙", &bob)] {
            let Some(path) = ctx.record_path.clone() else {
                continue;
            };
            let samples = ovo_client::audio::wav::read_wav_48k_mono(std::path::Path::new(&path))
                .unwrap_or_default();
            let rms = rms_of(&samples);
            println!(
                "[info] {name} 播放录制：{} 采样（{:.1}s），RMS={rms:.4}，文件={path}",
                samples.len(),
                samples.len() as f64 / 48_000.0
            );
            check(
                samples.len() > 48_000 && rms > 0.01,
                &format!("{name} 扬声器输出为真实非静音声音"),
                &format!("RMS={rms:.4} 时长={:.1}s", samples.len() as f64 / 48_000.0),
            );
            if resume && name == "甲" {
                // 末 5 秒必须是对端恢复说话后的真实声音（证明静默后确实恢复播放）
                let tail = &samples[samples.len().saturating_sub(48_000 * 5)..];
                let tail_rms = rms_of(tail);
                check(
                    tail_rms > 0.01,
                    "静默后恢复播放声音",
                    &format!("末 5 秒 RMS={tail_rms:.4}"),
                );
            }
        }
    }
    let rtt = alice.best_rtt().max(bob.best_rtt());
    let jitter = alice
        .stats
        .last()
        .map(|stats| stats.jitter_ms)
        .unwrap_or(0.0);
    check(
        rtt > 0.0 && rtt < 200.0,
        "端到端 RTT < 200 ms",
        &format!("RTT {rtt:.1} ms，抖动 {jitter:.1} ms"),
    );
    let turn_info = alice
        .infos
        .iter()
        .chain(bob.infos.iter())
        .find(|line| line.contains("TURN"))
        .cloned()
        .unwrap_or_else(|| "未建立 TURN（本次走 P2P）".to_string());
    println!("[info] {turn_info}");
    let turn_active = alice.stats.iter().any(|stats| stats.turn_active)
        || bob.stats.iter().any(|stats| stats.turn_active);
    check(turn_active, "TURN 中继可用", "TURN 分配成功（UDP 优先）");

    // 10. Opus 双档 / NACK / PLC / FEC / 降噪单元测试
    let mut encoder_low = Encoder::new(32_000, 5, true).expect("32k 编码器");
    let mut encoder_high = Encoder::new(96_000, 10, true).expect("96k 编码器");
    let mut decoder = Decoder::new().expect("解码器");
    let mut pcm = vec![0i16; 960];
    for (index, sample) in pcm.iter_mut().enumerate() {
        let t = index as f32 / 48_000.0;
        *sample = ((t * 440.0 * std::f32::consts::TAU).sin() * 9000.0) as i16;
    }
    let mut low = vec![0u8; 1275];
    let mut high = vec![0u8; 1275];
    let low_len = encoder_low.encode(&pcm, &mut low).unwrap_or(0);
    let high_len = encoder_high.encode(&pcm, &mut high).unwrap_or(0);
    let mut decoded = vec![0i16; 960];
    let decoded_samples = decoder.decode(&high[..high_len], &mut decoded).unwrap_or(0);
    let mut conceal = vec![0i16; 960];
    let concealed = decoder.conceal(&mut conceal);
    check(
        low_len > 0 && high_len > low_len && decoded_samples == 960 && concealed == 960,
        "Opus 双档码率 96/32 kbps",
        &format!("32k={low_len}B 96k={high_len}B 解码={decoded_samples} PLC={concealed}"),
    );

    let mut jitter_buffer = JitterBuffer::default();
    let mut nacks = Vec::new();
    let packet = high[..high_len].to_vec();
    nacks.extend(jitter_buffer.insert(1, 0, packet.clone()));
    nacks.extend(jitter_buffer.insert(3, 1920, packet.clone()));
    nacks.extend(jitter_buffer.insert(2, 960, packet.clone()));
    let mut out = vec![0i16; 960];
    let first = jitter_buffer.pull(&mut decoder, &mut out);
    let second = jitter_buffer.pull(&mut decoder, &mut out);
    let third = jitter_buffer.pull(&mut decoder, &mut out);
    check(
        nacks == vec![2] && !first.concealed && !second.concealed && !third.concealed,
        "抖动缓冲 / NACK 乱序重排",
        &format!("NACK 请求={nacks:?} 依次输出 3 帧"),
    );

    let mut denoiser = Denoiser::new();
    denoiser.configure(true, 3);
    let mut noise: Vec<i16> = (0..960).map(|index| ((index * 37 % 200) as i16 - 100) * 12).collect();
    let level = denoiser.process(&mut noise);
    check(
        level.is_finite() && noise.iter().any(|sample| *sample != 0),
        "降噪处理",
        &format!("输出 RMS={level:.4}"),
    );

    alice.sig.close();
    bob.sig.close();

    let passed = PASSED.load(Ordering::Relaxed);
    let failed = FAILED.load(Ordering::Relaxed);
    println!("\n==== 自测完成：{passed} 项通过，{failed} 项失败 ====");
    std::process::exit(if failed > 0 { 1 } else { 0 });
}
