use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};
use eframe::egui;
use egui::{Color32, Pos2, TextureHandle, ViewportCommand, ViewportId};
use serde_json::{json, Value};

use crate::audio;
use crate::events::{AppEvent, TrayEvent, UiAction};
use crate::images::{start_worker, ImageStore};
use crate::media::{self, MediaConfig, MediaEvent, MediaHandle, MediaStats};
use crate::platform::TrayHandle;
use crate::protocol::Incoming;
use crate::session::{Effect, Session};
use crate::settings::Settings;
use crate::signaling::{self, SignalingHandle};
use crate::sound::{self, SoundKind};
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    Login,
    Register,
}

pub struct AuthForm {
    pub mode: AuthMode,
    pub username: String,
    pub password: String,
    pub nickname: String,
    pub error: String,
    pub busy: bool,
    /// 注册时选择的本地头像文件
    pub avatar_path: Option<String>,
    pub avatar_preview: Option<(String, TextureHandle)>,
    /// 登录/注册页顶部的 OVO 品牌图标
    pub brand_logo: Option<TextureHandle>,
}

impl Default for AuthForm {
    fn default() -> Self {
        Self {
            mode: AuthMode::Login,
            username: String::new(),
            password: String::new(),
            nickname: String::new(),
            error: String::new(),
            busy: false,
            avatar_path: None,
            avatar_preview: None,
            brand_logo: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Account,
    Voice,
    Interface,
    Sounds,
    Overlay,
    System,
}

#[derive(Clone)]
pub struct OverlayMember {
    pub id: String,
    pub name: String,
    pub avatar_url: String,
    pub speaking: bool,
    pub muted: bool,
    pub level: f32,
}

#[derive(Default, Clone)]
pub struct OverlayData {
    pub visible: bool,
    pub opacity: f32,
    pub speaking_only: bool,
    pub room_name: String,
    pub members: Vec<OverlayMember>,
}

#[derive(Clone)]
pub enum ConfirmKind {
    DissolveGuild,
    Kick(String),
}

pub struct ConfirmDialog {
    pub title: String,
    pub message: String,
    pub kind: ConfirmKind,
}

pub struct CreateRoomForm {
    pub name: String,
    pub header: String,
    pub custom_path: Option<String>,
    pub password: String,
}

pub struct PasswordDialog {
    pub code: String,
    pub input: String,
    pub error: String,
}

#[derive(Clone, PartialEq, Eq)]
pub enum UploadKind {
    Avatar,
    /// 携带上传目标房间 ID，避免上传过程中切换房间导致头图版本更新到错误的房间
    Header(String),
}

pub struct App {
    pub settings: Settings,
    pub session: Session,
    pub ev_tx: Sender<AppEvent>,
    pub ev_rx: Receiver<AppEvent>,
    pub sig: Option<SignalingHandle>,
    /// 连接代次：每次新建连接自增，旧连接迟到的断开事件按代次丢弃
    pub sig_generation: u64,
    /// 本次连接开始时间，用于连接阶段超时兜底
    pub connect_started: Instant,
    pub media: Option<MediaHandle>,
    pub pending_signals: Vec<(String, Value)>,
    pub images: Arc<Mutex<ImageStore>>,
    pub image_jobs: Sender<crate::images::ImageJob>,
    pub background_texture: Option<TextureHandle>,
    pub background_loaded: String,
    pub background_check: Instant,

    pub auth: AuthForm,
    pub connecting: bool,
    pub auto_login_done: bool,
    pub toast: Option<(String, Instant)>,
    /// 自定义服务器地址保存时的提示
    pub server_notice: String,
    /// 连接失败时弹出的服务器地址输入框：(输入内容, 错误提示)
    pub server_dialog: Option<(String, String)>,

    pub settings_open: bool,
    pub settings_tab: SettingsTab,
    pub create_room: Option<CreateRoomForm>,
    pub password_dialog: Option<PasswordDialog>,
    pub channel_dialog: Option<String>,
    pub nickname_dialog: Option<String>,
    pub room_password_dialog: Option<(bool, String)>,
    pub confirm: Option<ConfirmDialog>,
    pub pending_custom_header: Option<String>,

    pub search: String,
    pub search_focus: bool,
    pub guild_menu_open: bool,
    pub guild_menu_pos: Pos2,
    pub guild_menu_target: Option<String>,
    pub room_menu_open: bool,
    pub room_menu_pos: Pos2,
    pub own_menu_open: bool,
    pub own_menu_pos: Pos2,
    pub member_menu: Option<(String, Pos2)>,
    pub guild_press: Option<(String, Instant)>,
    pub dragging_guild: Option<String>,
    pub drag_order: Vec<String>,

    pub stats: Option<MediaStats>,
    /// 由本地播放电平判定的成员说话状态（用于点亮描边）
    pub peer_speaking: HashMap<String, bool>,
    pub media_info: String,
    pub mic_devices: Vec<String>,
    pub speaker_devices: Vec<String>,
    pub devices_loaded: bool,
    pub uploading: bool,
    pub upload_kind: Option<UploadKind>,
    /// 注册成功后待上传的头像（本地路径）
    pub pending_avatar_upload: Option<String>,

    pub overlay: Arc<Mutex<OverlayData>>,
    pub overlay_open: bool,
    pub tray: Option<TrayHandle>,
    pub force_exit: bool,
    /// 正在退出：窗口与托盘图标已立即隐藏，后台线程正在收尾
    pub exiting: bool,
    /// 上次应用圆角时的窗口尺寸（Windows 10 用窗口区域裁切，需要在尺寸变化后重做）
    pub round_size: Option<[f32; 2]>,
    pub last_frame: Instant,
    pub fps: f32,
    pub started_at: Instant,
    pub usage_mem_mb: f32,
    pub usage_cpu: f32,
    pub usage_check: Instant,
    pub usage_cpu_prev: Option<(Instant, f64)>,
    pub overlay_probe: Instant,
    /// 主窗口已“关闭到托盘”：窗口移到屏幕外保持存活，保证事件循环与托盘菜单可用
    pub tray_hidden_window: bool,
    pub hidden_outer_pos: Option<Pos2>,
    /// 启动时已校正窗口位置（避免上次隐藏到托盘时把屏幕外坐标持久化）
    pub position_fixed: bool,
}

pub const OVERLAY_TITLE: &str = "OVO 悬浮窗";

pub fn overlay_viewport_id() -> ViewportId {
    ViewportId::from_hash_of("ovo-overlay")
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, settings: Settings) -> Self {
        let ctx = &cc.egui_ctx;
        theme::install_fonts(ctx);
        theme::install_style(ctx);
        let (ev_tx, ev_rx) = unbounded::<AppEvent>();
        let images = Arc::new(Mutex::new(ImageStore::default()));
        let image_jobs = start_worker(ev_tx.clone());
        let mut session = Session::new(&settings);
        session.http_base = Session::http_base_of(&settings.server_url);
        session.server_url = settings.server_url.clone();
        let overlay = Arc::new(Mutex::new(OverlayData {
            opacity: settings.overlay_opacity,
            speaking_only: settings.overlay_speaking_only,
            ..Default::default()
        }));
        let tray = crate::platform::spawn_tray(
            ev_tx.clone(),
            cc.egui_ctx.clone(),
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        )
        .ok();
        let (mic_devices, speaker_devices) = audio::io::list_devices();
        let mut app = Self {
            settings,
            session,
            ev_tx,
            ev_rx,
            sig: None,
            media: None,
            pending_signals: Vec::new(),
            images,
            image_jobs,
            background_texture: None,
            background_loaded: String::new(),
            background_check: Instant::now(),
            auth: AuthForm::default(),
            server_notice: String::new(),
            server_dialog: None,
            connecting: false,
            sig_generation: 0,
            connect_started: Instant::now(),
            auto_login_done: false,
            toast: None,
            settings_open: false,
            settings_tab: SettingsTab::Account,
            create_room: None,
            password_dialog: None,
            channel_dialog: None,
            nickname_dialog: None,
            room_password_dialog: None,
            confirm: None,
            pending_custom_header: None,
            search: String::new(),
            search_focus: false,
            guild_menu_open: false,
            guild_menu_pos: Pos2::ZERO,
            guild_menu_target: None,
            room_menu_open: false,
            room_menu_pos: Pos2::ZERO,
            own_menu_open: false,
            own_menu_pos: Pos2::ZERO,
            member_menu: None,
            guild_press: None,
            dragging_guild: None,
            drag_order: Vec::new(),
            stats: None,
            peer_speaking: HashMap::new(),
            media_info: String::new(),
            mic_devices,
            speaker_devices,
            devices_loaded: true,
            uploading: false,
            upload_kind: None,
            pending_avatar_upload: None,
            overlay,
            overlay_open: false,
            tray,
            force_exit: false,
            exiting: false,
            round_size: None,
            last_frame: Instant::now(),
            fps: 60.0,
            started_at: Instant::now(),
            usage_mem_mb: 0.0,
            usage_cpu: 0.0,
            usage_check: Instant::now(),
            usage_cpu_prev: None,
            overlay_probe: Instant::now(),
            tray_hidden_window: false,
            hidden_outer_pos: None,
            position_fixed: false,
        };
        app.auth.username = app.settings.account_username.clone();
        app.background_loaded = app.settings.background_image_path.clone().unwrap_or_default();
        app.overlay_open = app.settings.overlay_enabled;
        app.load_background(ctx);
        app
    }

    pub fn toast(&mut self, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now()));
    }

    /// 毫秒时间戳：作为本地图片版本号，保证每次上传都能让图片 URL 变化从而刷新缓存。
    fn upload_stamp() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(1)
    }

    pub fn load_background(&mut self, ctx: &egui::Context) {
        let path = self.settings.background_image_path.clone().unwrap_or_default();
        if path == self.background_loaded && self.background_texture.is_some() {
            return;
        }
        self.background_loaded = path.clone();
        self.background_texture = None;
        if path.is_empty() {
            return;
        }
        if let Ok(img) = image::open(&path) {
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let color =
                egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            self.background_texture =
                Some(ctx.load_texture("ovo-background", color, egui::TextureOptions::LINEAR));
        }
    }

    pub fn save_settings(&self) {
        self.settings.save();
    }

    fn sample_usage(&mut self) {
        if self.usage_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.usage_check = Instant::now();
        if let Some((memory, cpu_seconds)) = crate::platform::process_usage() {
            self.usage_mem_mb = memory as f32;
            if let Some((previous_at, previous_cpu)) = self.usage_cpu_prev {
                let elapsed = previous_at.elapsed().as_secs_f64();
                if elapsed > 0.2 {
                    let usage = ((cpu_seconds - previous_cpu).max(0.0) / elapsed) * 100.0;
                    self.usage_cpu = self.usage_cpu * 0.6 + usage as f32 * 0.4;
                }
            }
            self.usage_cpu_prev = Some((Instant::now(), cpu_seconds));
        }
    }

    /// 界面只展示简洁的连接状态
    pub fn connection_text(&self) -> &'static str {
        if self.session.authenticated && self.session.connected {
            "已连接"
        } else if self.connecting || self.sig.is_some() {
            "连接中"
        } else {
            "未连接"
        }
    }

    /// 保存自定义服务器地址并立即重连
    pub fn save_server_and_reconnect(&mut self) {
        match crate::settings::Settings::normalize_server_input(&self.settings.custom_server_url) {
            Ok(value) => {
                self.settings.custom_server_url = value;
                self.settings.apply_server();
                self.save_settings();
                self.restart_connection();
            }
            Err(err) => self.server_notice = err,
        }
    }

    pub fn restart_connection(&mut self) {
        self.session.http_base = Session::http_base_of(&self.settings.server_url);
        self.session.server_url = self.settings.server_url.clone();
        self.auth.error.clear();
        self.connecting = false;
        self.auth.busy = false;
        self.stop_media();
        self.session.connected = false;
        self.session.authenticated = false;
        self.session.status = "未连接".to_string();
        self.server_notice = if self.resume_payload().is_some() {
            "已保存，正在重连…".to_string()
        } else {
            "已保存，请登录".to_string()
        };
        // 只有存在登录令牌时才自动恢复会话；否则保持登录页，不建立空连接。
        // 空连接无法认证，又会让登录按钮被 connect() 忽略，界面会永久停在“正在连接服务器…”。
        if let Some(initial) = self.resume_payload() {
            self.connect(initial);
        } else if let Some(sig) = self.sig.take() {
            // 主动关闭旧连接：代次自增，避免其断开事件又弹出“服务器连接失败”窗口
            self.sig_generation += 1;
            sig.close();
        }
    }

    /// 用保存的令牌构造恢复会话的首包；没有令牌时返回 None。
    fn resume_payload(&self) -> Option<Value> {
        let token = self.settings.account_token.trim();
        if token.is_empty() {
            None
        } else {
            Some(json!({ "type": "auth.token", "token": token }))
        }
    }

    pub fn connect(&mut self, initial: Value) {
        if !self.settings.server_url.starts_with("ws://") {
            self.auth.error = "仅支持 ws:// 服务器地址".to_string();
            return;
        }
        // 旧连接（切换服务器或上次残留）先关闭；代次自增后其断开事件会被忽略。
        if let Some(old) = self.sig.take() {
            old.close();
            self.stop_media();
            self.session.connected = false;
            self.session.authenticated = false;
        }
        self.connecting = true;
        self.connect_started = Instant::now();
        self.auth.busy = true;
        self.auth.error.clear();
        // 先向服务端获取运行参数（TURN 端口、中继端口范围、IPv6 公网地址），
        // 端口全部由服务端下发，客户端不写死；旧服务端无此接口时静默忽略。
        let base = Session::http_base_of(&self.settings.server_url);
        if !base.is_empty() {
            let tx = self.ev_tx.clone();
            std::thread::spawn(move || {
                let result = crate::http::fetch(&format!("{base}/api/runtime"))
                    .ok()
                    .and_then(|bytes| {
                        serde_json::from_slice::<crate::protocol::RuntimeInfo>(&bytes).ok()
                    })
                    .ok_or_else(|| "服务端未提供运行参数接口".to_string());
                let _ = tx.send(AppEvent::RuntimeLoaded(result));
            });
        }
        self.sig_generation += 1;
        self.sig = Some(signaling::spawn(
            self.settings.server_url.clone(),
            Some(initial),
            self.sig_generation,
            self.ev_tx.clone(),
        ));
    }

    pub fn login(&mut self) {
        let username = self.auth.username.trim().to_string();
        let password = self.auth.password.clone();
        if username.is_empty() || password.is_empty() {
            self.auth.error = "请输入账号和密码".to_string();
            return;
        }
        let payload = match self.auth.mode {
            AuthMode::Login => json!({
                "type": "auth.login",
                "username": username,
                "password": password,
            }),
            AuthMode::Register => {
                let nickname = if self.auth.nickname.trim().is_empty() {
                    username.clone()
                } else {
                    self.auth.nickname.trim().to_string()
                };
                // 注册成功后自动上传所选头像，使头像立即生效
                self.pending_avatar_upload = self.auth.avatar_path.clone();
                json!({
                    "type": "auth.register",
                    "username": username,
                    "password": password,
                    "name": nickname,
                })
            }
        };
        self.connect(payload);
    }

    pub fn auto_login(&mut self) {
        if self.auto_login_done {
            return;
        }
        self.auto_login_done = true;
        if self.settings.auto_login_enabled && !self.settings.account_token.is_empty() {
            self.connecting = true;
            self.auth.busy = true;
            self.connect(json!({
                "type": "auth.token",
                "token": self.settings.account_token,
            }));
        }
    }

    pub fn send(&self, value: Value) {
        if let Some(sig) = &self.sig {
            sig.send(value);
        }
    }

    pub fn send_error_if_offline(&mut self) -> bool {
        if self.sig.is_none() {
            self.toast("尚未连接服务器");
            return true;
        }
        false
    }

    pub fn logout(&mut self, disconnect: bool) {
        self.send(json!({"type": "logout"}));
        if let Some(sig) = self.sig.take() {
            self.sig_generation += 1;
            sig.close();
        }
        self.stop_media();
        self.session = Session::new(&self.settings);
        self.session.status = "未连接".to_string();
        self.settings.account_token.clear();
        self.settings.last_guild_id.clear();
        self.save_settings();
        self.auth.mode = AuthMode::Login;
        self.auth.password.clear();
        self.auth.busy = false;
        self.connecting = false;
        self.settings_open = false;
        if disconnect {
            self.toast("已退出登录");
        }
    }

    pub fn join_guild(&mut self, guild_id: &str) {
        if self.send_error_if_offline() {
            return;
        }
        self.send(json!({"type": "guild.join", "guildId": guild_id}));
        self.session.status = "正在进入房间…".to_string();
    }

    pub fn join_by_code(&mut self, code: &str, password: Option<&str>) {
        let code = code.trim().to_string();
        if code.is_empty() {
            return;
        }
        if self.send_error_if_offline() {
            return;
        }
        self.session.set_join_code(code.clone());
        let mut payload = json!({"type": "guild.join", "code": code});
        if let Some(password) = password {
            payload["password"] = json!(password);
        }
        self.send(payload);
        self.session.status = "正在加入房间…".to_string();
    }

    pub fn join_channel(&mut self, channel_id: &str) {
        if self.send_error_if_offline() {
            return;
        }
        self.send(json!({"type": "channel.join", "channelId": channel_id}));
    }

    pub fn leave_channel(&mut self) {
        self.send(json!({"type": "channel.leave"}));
        self.session.reset_channel();
        self.stop_media();
        sound::play(&self.settings, SoundKind::LeaveChannel);
    }

    pub fn leave_guild(&mut self) {
        self.send(json!({"type": "guild.leave"}));
        self.stop_media();
        self.session.reset_guild();
        self.session.status = "已离开房间".to_string();
    }

    pub fn start_media(&mut self) {
        if !self.session.is_in_channel {
            return;
        }
        let Some(sig) = self.sig.clone() else {
            return;
        };
        if self.media.is_some() {
            return;
        }
        let peers = self
            .session
            .members
            .iter()
            .map(|member| member.id.clone())
            .collect::<Vec<_>>();
        let cfg = MediaConfig::from_settings(
            self.session.connection_id.clone(),
            peers,
            self.session.effective_ice_servers(),
            &self.settings,
        );
        match media::start(cfg, sig, self.ev_tx.clone()) {
            Ok(handle) => {
                self.media = Some(handle);
                self.media_info = "媒体已启动".to_string();
                // 恢复各成员的单独音量与音量均衡开关
                if let Some(media) = &self.media {
                    for (member, volume) in &self.settings.member_volumes {
                        media.set_peer_gain(member.clone(), *volume);
                    }
                    media.set_equalize(self.settings.volume_equalize);
                }
                for (from, data) in self.pending_signals.drain(..) {
                    if let Some(media) = &self.media {
                        media.signal(from, data);
                    }
                }
                if self.session.is_muted {
                    if let Some(media) = &self.media {
                        media.set_muted(true);
                    }
                }
                if self.session.is_receive_muted {
                    if let Some(media) = &self.media {
                        media.set_deafened(true);
                    }
                }
            }
            Err(err) => {
                self.toast(format!("语音引擎启动失败：{err}"));
            }
        }
    }

    pub fn stop_media(&mut self) {
        self.media = None;
        self.pending_signals.clear();
        self.stats = None;
    }

    pub fn sync_peers(&mut self) {
        if !self.session.is_in_channel {
            return;
        }
        if self.media.is_none() {
            self.start_media();
            return;
        }
        let peers = self
            .session
            .members
            .iter()
            .map(|member| member.id.clone())
            .collect::<Vec<_>>();
        if let Some(media) = &self.media {
            media.set_peers(peers);
        }
    }

    pub fn toggle_mute(&mut self) {
        self.session.is_muted = !self.session.is_muted;
        let muted = self.session.is_muted;
        if let Some(media) = &self.media {
            media.set_muted(muted);
        }
        self.send(json!({
            "type": "state",
            "muted": muted,
            "speaking": false,
        }));
        sound::play(
            &self.settings,
            if muted {
                SoundKind::MicMute
            } else {
                SoundKind::MicUnmute
            },
        );
    }

    pub fn toggle_deafen(&mut self) {
        self.session.is_receive_muted = !self.session.is_receive_muted;
        let deafened = self.session.is_receive_muted;
        if let Some(media) = &self.media {
            media.set_deafened(deafened);
        }
        sound::play(
            &self.settings,
            if deafened {
                SoundKind::HeadsetMute
            } else {
                SoundKind::HeadsetUnmute
            },
        );
    }

    pub fn toggle_member_mute(&mut self, member_id: &str) {
        if let Some(member) = self
            .session
            .members
            .iter_mut()
            .find(|member| member.id == member_id)
        {
            member.locally_muted = !member.locally_muted;
            let muted = member.locally_muted;
            if let Some(media) = &self.media {
                media.set_peer_muted(member_id.to_string(), muted);
            }
        }
    }

    pub fn apply_effect(&mut self, ctx: &egui::Context, effect: Effect) {
        match effect {
            Effect::AuthOk => {
                self.connecting = false;
                self.auth.busy = false;
                self.auth.error.clear();
                self.settings.account_token = self.session.token.clone();
                self.settings.account_username = self.session.account_username.clone();
                self.settings.account_name = self.session.account_name.clone();
                self.save_settings();
            }
            Effect::PasswordRequired(code) => {
                self.password_dialog = Some(PasswordDialog {
                    code,
                    input: String::new(),
                    error: String::new(),
                });
            }
            Effect::EnteredChannel => {
                self.start_media();
                self.sync_peers();
                sound::play(&self.settings, SoundKind::JoinChannel);
                if let Some(guild_id) = self.session.current_guild_id.clone() {
                    if self.settings.last_guild_id != guild_id {
                        self.settings.last_guild_id = guild_id;
                        self.save_settings();
                    }
                }
            }
            Effect::ChannelReset => {
                self.stop_media();
            }
            Effect::MemberListChanged => {
                self.sync_peers();
                self.session.refresh_owner_permissions();
            }
            Effect::GuildChanged => {
                self.session.refresh_owner_permissions();
                if let Some(guild_id) = self.session.current_guild_id.clone() {
                    if self.settings.last_guild_id != guild_id {
                        self.settings.last_guild_id = guild_id.clone();
                        self.save_settings();
                    }
                    self.session.apply_settings_order(&self.settings);
                    // 新建房间后补传自定义头图
                    if let Some(path) = self.pending_custom_header.clone() {
                        if self.session.is_guild_owner() {
                            self.pending_custom_header = None;
                            self.upload_header(&guild_id, &path);
                        }
                    }
                }
                ctx.request_repaint();
            }
            Effect::Kicked => {
                self.stop_media();
                self.settings.last_guild_id.clear();
                self.save_settings();
                self.toast("你已被房主移出房间");
            }
            Effect::GuildDissolved => {
                self.stop_media();
                self.settings.last_guild_id.clear();
                self.save_settings();
                self.toast("房间已被房主解散");
            }
            Effect::GuildRemoved => {
                self.stop_media();
                self.settings.last_guild_id.clear();
                self.save_settings();
                self.toast("已从房间列表移除");
            }
            Effect::Signal { from, data } => {
                if let Some(media) = &self.media {
                    media.signal(from, data);
                } else {
                    self.pending_signals.push((from, data));
                }
            }
            Effect::JoinGuild(id) => {
                self.join_guild(&id);
            }
            Effect::Toast(message) => {
                self.toast(message);
            }
            Effect::StopMedia => self.stop_media(),
        }
    }

    pub fn on_message(&mut self, ctx: &egui::Context, message: Incoming) {
        match message.kind.as_str() {
            "auth_ok" => {
                if let Some(token) = &message.token {
                    self.settings.account_token = token.clone();
                }
                if let Some(path) = self.pending_avatar_upload.take() {
                    self.upload_avatar(path);
                }
            }
            "error" => {
                let code = message.code.clone().unwrap_or_default();
                // unknown_type 说明对端不是兼容的 OVO 服务端，这条连接无法完成认证
                let auth_failure = code == "auth_failed" || code == "auth_expired";
                if auth_failure || (code == "unknown_type" && self.connecting) {
                    self.pending_avatar_upload = None;
                    self.connecting = false;
                    self.auth.busy = false;
                    self.auth.error = message
                        .message
                        .clone()
                        .unwrap_or_else(|| "登录已过期".to_string());
                    self.sig_generation += 1;
                    if let Some(sig) = self.sig.take() {
                        sig.close();
                    }
                    self.settings.account_token.clear();
                    self.save_settings();
                }
            }
            _ => {}
        }
        let effects = self.session.handle(message);
        for effect in effects {
            self.apply_effect(ctx, effect);
        }
        ctx.request_repaint();
    }

    pub fn on_media(&mut self, ctx: &egui::Context, event: MediaEvent) {
        match event {
            MediaEvent::Stats(stats) => {
                self.session.apply_media_stats(&stats);
                self.peer_speaking
                    .retain(|id, _| stats.peers.iter().any(|peer| &peer.peer_id == id));
                self.stats = Some(stats);
                ctx.request_repaint_after(Duration::from_millis(500));
            }
            MediaEvent::Info(message) => {
                self.media_info = message;
                ctx.request_repaint();
            }
            MediaEvent::Error(message) => {
                self.media_info = message.clone();
                self.toast(message);
                ctx.request_repaint();
            }
            MediaEvent::Speaking(speaking) => {
                self.session.speaking = speaking;
                ctx.request_repaint();
            }
            MediaEvent::PeerSpeaking(id, speaking) => {
                self.peer_speaking.insert(id, speaking);
                ctx.request_repaint();
            }
            MediaEvent::Level(level) => {
                self.session.set_local_level(level);
                ctx.request_repaint_after(Duration::from_millis(60));
            }
            MediaEvent::AudioFrame => {}
        }
    }

    /// 关闭到托盘：把主窗口移到屏幕外而不是隐藏，保持事件循环与自绘托盘菜单存活
    pub fn hide_to_tray(&mut self, ctx: &egui::Context) {
        if self.tray_hidden_window {
            return;
        }
        self.tray_hidden_window = true;
        if let Some(rect) = ctx.input(|input| input.viewport().outer_rect) {
            self.hidden_outer_pos = Some(rect.min);
        }
        crate::platform::set_taskbar_hidden("OVO", true);
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(-30000.0, -30000.0)));
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.request_repaint();
    }

    /// 从托盘恢复主窗口
    pub fn show_from_tray(&mut self, ctx: &egui::Context) {
        self.tray_hidden_window = false;
        crate::platform::set_taskbar_hidden("OVO", false);
        let pos = self
            .hidden_outer_pos
            .unwrap_or_else(|| Pos2::new(120.0, 120.0));
        self.hidden_outer_pos = None;
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }

    pub fn on_tray(&mut self, ctx: &egui::Context, event: TrayEvent) {
        match event {
            TrayEvent::ShowWindow => {
                self.show_from_tray(ctx);
            }
            TrayEvent::ToggleMute => {
                self.toggle_mute();
            }
        }
    }

    pub fn on_ui_action(&mut self, ctx: &egui::Context, action: UiAction) {
        match action {
            UiAction::ToggleOverlay(enabled) => {
                self.settings.overlay_enabled = enabled;
                self.overlay_open = enabled;
                self.save_settings();
            }
            UiAction::ShowWindow => {
                self.show_from_tray(ctx);
            }
            UiAction::Exit => {
                self.begin_exit(ctx);
            }
        }
        ctx.request_repaint();
    }

    /// 退出：先把所有窗口和托盘图标立即隐藏（视觉上秒退），
    /// 再回到后台线程关闭音频、断开连接、保存状态，完成后退出进程。
    pub fn begin_exit(&mut self, ctx: &egui::Context) {
        if self.exiting {
            return;
        }
        self.exiting = true;
        self.force_exit = true;

        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        // 直接同步隐藏各窗口（视口命令要等下一帧才生效，退出后不再绘制会来不及处理）
        crate::platform::hide_all_windows();
        ctx.send_viewport_cmd_to(overlay_viewport_id(), ViewportCommand::Visible(false));
        // TrayHandle 的 Drop 会立即 NIM_DELETE 移除托盘图标
        self.tray = None;

        let settings = self.settings.clone();
        let media = self.media.take();
        let sig = self.sig.take();
        std::thread::spawn(move || {
            if let Some(media) = &media {
                media.stop();
            }
            drop(media);
            if let Some(sig) = &sig {
                sig.close();
            }
            drop(sig);
            settings.save();
            // 给音频/网络线程一点时间完成收尾（用户已看不到任何窗口）
            std::thread::sleep(Duration::from_millis(200));
            std::process::exit(0);
        });
    }

    pub fn cleanup(&mut self) {
        self.save_settings();
        self.stop_media();
        if let Some(sig) = self.sig.take() {
            sig.close();
        }
        self.tray = None;
    }

    pub fn poll_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.ev_rx.try_recv() {
            match event {
                AppEvent::SignalConnected => {
                    self.connecting = true;
                    self.session.status = "已连接，正在验证…".to_string();
                }
                AppEvent::SignalMessage(message) => self.on_message(ctx, message),
                AppEvent::SignalDisconnected { generation, reason } => {
                    // 旧连接（已切换服务器或已重新登录）的迟到事件直接丢弃
                    if generation != self.sig_generation {
                        continue;
                    }
                    let was_authenticated = self.session.authenticated;
                    self.connecting = false;
                    self.auth.busy = false;
                    self.sig = None;
                    self.session.connected = false;
                    self.session.authenticated = false;
                    self.stop_media();
                    self.session.status = "未连接".to_string();
                    // 未登录状态下连接失败：弹出服务器地址输入框
                    if !was_authenticated && self.server_dialog.is_none() {
                        self.server_dialog = Some((
                            self.settings.custom_server_url.clone(),
                            String::new(),
                        ));
                    }
                    if self.auth.error.is_empty() {
                        self.auth.error = reason;
                    }
                }
                AppEvent::Media(event) => self.on_media(ctx, event),
                AppEvent::ImageReady { key, data } => {
                    self.images.lock().unwrap().insert(ctx, &key, data);
                    ctx.request_repaint();
                }
                AppEvent::UploadDone { ok, message } => {
                    self.uploading = false;
                    if ok {
                        let stamp = Self::upload_stamp();
                        match self.upload_kind.take() {
                            Some(UploadKind::Avatar) => {
                                self.session.my_avatar = "custom".to_string();
                                self.session.avatar_version =
                                    self.session.avatar_version.max(stamp);
                            }
                            Some(UploadKind::Header(guild_id)) => {
                                self.session.header_key = "custom".to_string();
                                self.session.header_version =
                                    self.session.header_version.max(stamp);
                                // 同步房间列表项，让左侧房间栏与标题栏立即换成新头图
                                let version = self.session.header_version;
                                for item in self
                                    .session
                                    .my_guilds
                                    .iter_mut()
                                    .chain(self.session.guilds.iter_mut())
                                {
                                    if item.id == guild_id {
                                        item.header = "custom".to_string();
                                        item.header_version = version;
                                    }
                                }
                            }
                            None => {}
                        }
                        self.toast("图片已更新");
                    } else {
                        self.upload_kind = None;
                        self.toast(message);
                    }
                    ctx.request_repaint();
                }
                AppEvent::RuntimeLoaded(result) => {
                    if let Ok(info) = result {
                        self.session.apply_runtime(info);
                        ctx.request_repaint();
                    }
                }
                AppEvent::Tray(event) => self.on_tray(ctx, event),
                AppEvent::Ui(action) => self.on_ui_action(ctx, action),
            }
        }
        // 连接阶段兜底：认证请求发出后迟迟没有结果时复位状态，
        // 避免界面永久停在“正在连接服务器…”且无法重新登录。
        if self.connecting && self.connect_started.elapsed() > Duration::from_secs(20) {
            self.connecting = false;
            self.auth.busy = false;
            self.sig_generation += 1;
            if let Some(sig) = self.sig.take() {
                sig.close();
            }
            self.stop_media();
            self.session.connected = false;
            self.session.authenticated = false;
            self.session.status = "未连接".to_string();
            if self.auth.error.is_empty() {
                self.auth.error = "连接服务器超时，请检查服务器地址与网络后重试".to_string();
            }
        }
        if self.auto_login_done
            && !self.session.authenticated
            && self.settings.auto_login_enabled
            && !self.settings.account_token.is_empty()
        {
            self.auto_login();
        }
    }

    pub fn avatar_texture(
        &self,
        ctx: &egui::Context,
        id: &str,
        key: &str,
    ) -> Option<TextureHandle> {
        self.avatar_texture_at(ctx, id, key, self.session.avatar_version)
    }

    /// 按指定版本取头像纹理：其他成员必须用其自身版本，否则更换头像后 URL 不变。
    pub fn avatar_texture_at(
        &self,
        ctx: &egui::Context,
        id: &str,
        key: &str,
        version: u64,
    ) -> Option<TextureHandle> {
        if id.is_empty() || key.is_empty() {
            return None;
        }
        let url = self.session.avatar_url_at(id, key, version);
        let mut store = self.images.lock().unwrap();
        store.texture_for(ctx, id, &url, &self.image_jobs)
    }

    pub fn header_texture(
        &self,
        ctx: &egui::Context,
        guild_id: &str,
        key: &str,
        version: u64,
    ) -> Option<TextureHandle> {
        if guild_id.is_empty() || key.is_empty() {
            return None;
        }
        let url = self.session.header_url_at(guild_id, key, version);
        let mut store = self.images.lock().unwrap();
        store.texture_for(ctx, guild_id, &url, &self.image_jobs)
    }

    pub fn upload_avatar(&mut self, path: String) {
        if self.uploading {
            return;
        }
        let base = self.session.http_base.clone();
        let client_id = self.session.connection_id.clone();
        if base.is_empty() || client_id.is_empty() {
            self.toast("尚未连接服务器");
            return;
        }
        self.uploading = true;
        self.upload_kind = Some(UploadKind::Avatar);
        crate::images::hint_upload_worker(
            self.ev_tx.clone(),
            base,
            client_id,
            "/api/avatars".to_string(),
            path,
            60,
        );
    }

    pub fn upload_header(&mut self, guild_id: &str, path: &str) {
        if self.uploading {
            return;
        }
        let base = self.session.http_base.clone();
        let client_id = self.session.connection_id.clone();
        if base.is_empty() || client_id.is_empty() {
            self.toast("尚未连接服务器");
            return;
        }
        self.uploading = true;
        self.upload_kind = Some(UploadKind::Header(guild_id.to_string()));
        crate::images::hint_upload_worker(
            self.ev_tx.clone(),
            base,
            client_id,
            format!("/api/guilds/{guild_id}/header"),
            path.to_string(),
            100,
        );
    }

    pub fn upload_avatar_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("图片", &["png", "jpg", "jpeg"])
            .pick_file()
        {
            self.upload_avatar(path.display().to_string());
        }
    }

    pub fn upload_header_dialog(&mut self) {
        let Some(guild_id) = self.session.current_guild_id.clone() else {
            self.toast("请先进入一个房间");
            return;
        };
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("图片", &["png", "jpg", "jpeg"])
            .pick_file()
        {
            self.upload_header(&guild_id, &path.display().to_string());
        }
    }

    pub fn pick_background_dialog(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("图片", &["png", "jpg", "jpeg"])
            .pick_file()
        {
            self.settings.background_image_path = Some(path.display().to_string());
            self.settings.background_key = "custom".to_string();
            self.save_settings();
            self.load_background(ctx);
        }
    }

    pub fn update_overlay_data(&self) {
        let mut data = self.overlay.lock().unwrap();
        data.visible = self.settings.overlay_enabled;
        data.opacity = self.settings.overlay_opacity;
        data.speaking_only = self.settings.overlay_speaking_only;
        data.room_name = if self.session.current_channel_name.is_empty() {
            self.session.current_guild_name.clone()
        } else {
            format!("{} · {}", self.session.current_guild_name, self.session.current_channel_name)
        };
        data.members.clear();
        if self.session.authenticated && self.session.current_guild_id.is_some() {
            let my_url = self
                .session
                .avatar_url(&self.session.my_id, &self.session.my_avatar);
            // 与主界面成员卡片使用完全相同的判定与数据源
            let local_level = self.session.local_level;
            data.members.push(OverlayMember {
                id: self.session.my_id.clone(),
                name: format!("{}（我）", self.session.my_name),
                avatar_url: my_url,
                speaking: local_level > 0.03 && !self.session.is_muted,
                muted: self.session.is_muted,
                level: local_level,
            });
            for member in &self.session.members {
                let url = self.session.avatar_url_at(
                    &member.id,
                    &member.avatar,
                    member.avatar_version,
                );
                let level = self
                    .stats
                    .as_ref()
                    .and_then(|stats| {
                        stats
                            .peers
                            .iter()
                            .find(|peer| peer.peer_id == member.id)
                            .map(|peer| peer.recv_level)
                    })
                    .unwrap_or(0.0);
                data.members.push(OverlayMember {
                    id: member.id.clone(),
                    name: member.name.clone(),
                    avatar_url: url,
                    speaking: (member.speaking
                        || self.peer_speaking.get(&member.id).copied().unwrap_or(false))
                        && !(member.muted || member.locally_muted),
                    muted: member.muted || member.locally_muted,
                    level,
                });
            }
        }
    }

    /// 同步麦克风静音状态给托盘线程，系统菜单据此显示勾选与文案
    pub fn update_tray_state(&self) {
        if let Some(tray) = &self.tray {
            tray.set_muted(self.session.is_muted);
        }
    }

    pub fn draw_viewports(&mut self, ctx: &egui::Context) {
        self.update_overlay_data();
        self.update_tray_state();

        // 悬浮窗窗口常驻：内容是否显示由 draw_overlay 判断，这里只控制窗口本身
        let overlay_max_name = {
            let data = self.overlay.lock().unwrap();
            data.members
                .iter()
                .map(|member| member.name.chars().count())
                .max()
                .unwrap_or(0)
        };
        // 悬浮窗宽度按「头像 50 + 间距 + 昵称」自适应（按频道内全部成员计算，避免说话时宽度跳变）
        let overlay_width =
            (30.0 + 50.0 + 10.0 + overlay_max_name as f32 * 15.0 + 24.0).clamp(110.0, 460.0);
        let overlay_visible = self.settings.overlay_enabled;
        let overlay_data = self.overlay.clone();
        // 主界面数据（说话电平/成员变化）更新时才通知悬浮窗重绘，静止时悬浮窗不自行刷新
        if overlay_visible {
            ctx.request_repaint_of(overlay_viewport_id());
        }
        let images = self.images.clone();
        let jobs = self.image_jobs.clone();
        let screen_height = ctx
            .input(|input| input.viewport().monitor_size)
            .map(|size| size.y)
            .unwrap_or(1080.0);
        let builder = egui::ViewportBuilder::default()
            .with_title(OVERLAY_TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_inner_size([overlay_width, screen_height])
            .with_position([0.0, 0.0])
            .with_visible(overlay_visible);
        ctx.show_viewport_deferred(overlay_viewport_id(), builder, move |ctx, _class| {
            crate::ui_misc::draw_overlay(ctx, &overlay_data, &images, &jobs);
        });
        // 分层窗口 + 纯黑颜色键：窗口一出现就持续应用，保证无人说话时常驻窗口完全透明且不拦截鼠标
        if overlay_visible
            && (self.started_at.elapsed() < Duration::from_secs(2)
                || self.overlay_probe.elapsed() > Duration::from_millis(120))
        {
            self.overlay_probe = Instant::now();
            crate::platform::make_overlay_click_through(OVERLAY_TITLE);
        }

    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.viewport_id() == overlay_viewport_id() {
            return;
        }
        // 退出中：窗口已隐藏，不再绘制，等待后台收尾线程结束进程
        if self.exiting {
            return;
        }
        // 界面帧率上限 60：过快时稍等再绘制当前帧（不能跳过绘制，否则分层窗口会出现空白帧 → 闪烁）
        let frame_min = Duration::from_secs_f32(1.0 / 60.0);
        let since_last = self.last_frame.elapsed();
        if since_last < frame_min {
            std::thread::sleep(frame_min - since_last);
        }
        // 圆角：Windows 11 走 DWM；Windows 10 用窗口区域裁切，故窗口尺寸变化后需要重做
        if let Some(rect) = ctx.input(|input| input.viewport().outer_rect) {
            let size = [rect.width(), rect.height()];
            if self.round_size != Some(size) {
                self.round_size = Some(size);
                crate::platform::show_window_title_round("OVO");
            }
        }
        // 上次关闭到托盘时窗口被移到屏幕外并被系统记住：启动时拉回可见区域
        if !self.position_fixed {
            if let Some(rect) = ctx.input(|input| input.viewport().outer_rect) {
                self.position_fixed = true;
                if rect.min.x < -5000.0 || rect.min.y < -5000.0 || rect.min.x > 20000.0 {
                    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(120.0, 120.0)));
                }
            }
        }
        let now = Instant::now();
        let delta = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        if delta > 0.0 {
            self.fps = self.fps * 0.9 + (1.0 / delta) * 0.1;
        }
        self.sample_usage();

        self.poll_events(ctx);
        self.auto_login();
        self.load_background(ctx);

        if ctx.input(|input| input.viewport().close_requested()) {
            if self.settings.close_to_tray && self.tray.is_some() && !self.force_exit {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.hide_to_tray(ctx);
            } else {
                self.begin_exit(ctx);
            }
        }

        theme::paint_window_background(
            ctx,
            &self.settings,
            self.background_texture.as_ref(),
        );
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                self.draw_titlebar(ui, ctx);
                if !self.session.authenticated {
                    self.draw_login(ui, ctx);
                } else {
                    self.draw_main(ui, ctx);
                    if self.settings_open {
                        self.draw_settings(ui, ctx);
                    }
                }
            });
        self.draw_dialogs(ctx);
        self.draw_toast(ctx);
        self.draw_viewports(ctx);

        // 按需重绘：静止时不安排刷新；仅托盘常驻、连接中、提示消失这类需要时才定时重绘
        if self.tray_hidden_window {
            ctx.request_repaint_after(Duration::from_millis(150));
        } else if self.connecting {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.toast.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.cleanup();
    }
}
