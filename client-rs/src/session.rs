use crate::protocol::{GuildState, GuildSummary, IceServer, Incoming, Member, RuntimeInfo};
use crate::settings::Settings;
use serde_json::Value;

pub const MAX_CHANNELS: usize = 6;

#[derive(Debug, Clone, Default)]
pub struct GuildItem {
    pub id: String,
    pub name: String,
    pub code: String,
    pub header: String,
    pub header_version: u64,
    pub owner_id: String,
    pub locked: bool,
    pub channel_count: i32,
    pub member_count: i32,
    pub is_owner: bool,
    pub is_current: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ChannelItem {
    pub id: String,
    pub name: String,
    pub member_count: i32,
    pub is_joined: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MemberItem {
    pub id: String,
    pub name: String,
    pub muted: bool,
    pub speaking: bool,
    pub avatar: String,
    pub avatar_version: u64,
    pub locally_muted: bool,
    pub can_kick: bool,
    pub connection_mode: String,
    pub recv_kbps: f64,
}

#[derive(Debug, Clone)]
pub enum Effect {
    AuthOk,
    PasswordRequired(String),
    EnteredChannel,
    ChannelReset,
    MemberListChanged,
    GuildChanged,
    Kicked,
    GuildDissolved,
    GuildRemoved,
    Signal { from: String, data: Value },
    JoinGuild(String),
    Toast(String),
    StopMedia,
}

#[derive(Default)]
pub struct Session {
    pub connected: bool,
    pub authenticated: bool,
    pub my_id: String,
    pub connection_id: String,
    pub my_name: String,
    pub my_avatar: String,
    pub account_username: String,
    pub account_name: String,
    pub token: String,
    pub last_auth_error: String,
    pub status: String,
    pub http_base: String,
    pub server_url: String,
    pub ice_servers: Vec<IceServer>,
    /// 服务端运行参数（/api/runtime）：端口、中继范围、IPv6 支持等，由服务端下发
    pub runtime: Option<RuntimeInfo>,

    pub guilds: Vec<GuildItem>,
    pub my_guilds: Vec<GuildItem>,
    pub channels: Vec<ChannelItem>,
    pub members: Vec<MemberItem>,

    pub current_guild_id: Option<String>,
    pub current_guild_name: String,
    pub current_guild_code: String,
    pub guild_owner_id: String,
    pub is_guild_locked: bool,
    pub current_channel_id: Option<String>,
    pub current_channel_name: String,
    pub is_in_channel: bool,
    pub is_muted: bool,
    pub is_receive_muted: bool,
    pub online_count: i32,
    pub channel_count: i32,

    pub header_key: String,
    pub header_version: u64,
    pub avatar_version: u64,

    pub last_guild_id: String,
    pub remembered_guild_id: String,
    pub last_join_code: String,
    pub local_level: f32,
    pub speaking: bool,

    auto_entry_done: bool,
    pending_password_code: Option<String>,
}

impl Session {
    pub fn new(settings: &Settings) -> Self {
        let mut session = Self::default();
        session.remembered_guild_id = settings.last_guild_id.clone();
        session.status = "未连接".to_string();
        session.is_receive_muted = false;
        session
    }

    pub fn is_connected(&self) -> bool {
        self.connected
    }

    pub fn is_guild_owner(&self) -> bool {
        !self.guild_owner_id.is_empty()
            && (self.guild_owner_id == self.my_id || self.guild_owner_id == self.connection_id)
    }

    pub fn is_self_id(&self, id: &str) -> bool {
        !id.is_empty() && (id == self.my_id || id == self.connection_id)
    }

    pub fn can_create_channel(&self) -> bool {
        self.is_guild_owner() && (self.channel_count as usize) < MAX_CHANNELS
    }

    pub fn channel_people_count(&self) -> usize {
        self.members.len() + if self.is_in_channel { 1 } else { 0 }
    }

    pub fn set_local_level(&mut self, level: f32) {
        self.local_level = level.clamp(0.0, 1.0);
    }

    pub fn http_base_of(url: &str) -> String {
        let mut base = url.trim().to_string();
        if let Some(rest) = base.strip_prefix("ws://") {
            base = format!("http://{rest}");
        } else if let Some(rest) = base.strip_prefix("wss://") {
            base = format!("https://{rest}");
        }
        if let Some(index) = base.find("/ws") {
            base.truncate(index);
        }
        base.trim_end_matches('/').to_string()
    }

    pub fn avatar_url(&self, id: &str, key: &str) -> String {
        self.avatar_url_at(id, key, self.avatar_version)
    }

    /// 按指定版本拼接头像地址：其他成员用服务端下发的版本，自己的头像用本机版本。
    pub fn avatar_url_at(&self, id: &str, key: &str, version: u64) -> String {
        if self.http_base.is_empty() || key.is_empty() {
            return String::new();
        }
        if key == "custom" {
            format!(
                "{}/api/avatars/{}.jpg?v={}",
                self.http_base, id, version
            )
        } else {
            format!("{}/api/avatar/{}.jpg", self.http_base, key)
        }
    }

    pub fn header_url(&self, guild_id: &str, key: &str) -> String {
        self.header_url_at(guild_id, key, self.header_version)
    }

    /// 按指定版本拼接房间头图地址。
    pub fn header_url_at(&self, guild_id: &str, key: &str, version: u64) -> String {
        if self.http_base.is_empty() || key.is_empty() {
            return String::new();
        }
        if key == "custom" {
            format!(
                "{}/api/guilds/{}/header?v={}",
                self.http_base, guild_id, version
            )
        } else {
            format!("{}/api/header/{}.jpg", self.http_base, key)
        }
    }

    pub fn my_avatar_url(&self) -> String {
        self.avatar_url(&self.my_id, &self.my_avatar)
    }

    pub fn apply_runtime(&mut self, info: RuntimeInfo) {
        self.runtime = Some(info);
    }

    /// 在服务端下发的 ICE 列表上补充自动探测到的 IPv6 STUN 地址，用于 IPv6 打洞。
    pub fn effective_ice_servers(&self) -> Vec<IceServer> {
        let mut list = self.ice_servers.clone();
        if let Some(runtime) = &self.runtime {
            if runtime.ipv6.supported && !runtime.ipv6.address.is_empty() {
                let port = if runtime.turn.udp_port > 0 {
                    runtime.turn.udp_port
                } else {
                    3478
                };
                let host = runtime
                    .ipv6
                    .address
                    .trim()
                    .trim_start_matches('[')
                    .trim_end_matches(']');
                let url = format!("stun:[{host}]:{port}");
                let exists = list
                    .iter()
                    .any(|server| server.urls.iter().any(|item| item.eq_ignore_ascii_case(&url)));
                if !exists {
                    list.push(IceServer {
                        urls: vec![url],
                        username: None,
                        credential: None,
                    });
                }
            }
        }
        list
    }

    pub fn apply_settings_order(&mut self, settings: &Settings) {
        let order = settings.guild_order_map();
        let mut items = self.my_guilds.clone();
        items.sort_by_key(|item| {
            (
                order.get(&item.id).copied().unwrap_or(usize::MAX),
                item.name.clone(),
            )
        });
        self.my_guilds = items;
    }

    fn upsert_guild_item(&mut self, guild: &GuildState, mark_current: bool) {
        let is_owner = self.is_self_id(guild.owner_id.as_deref().unwrap_or(""));
        for list in [&mut self.my_guilds, &mut self.guilds] {
            if let Some(item) = list.iter_mut().find(|item| item.id == guild.id) {
                item.name = guild.name.clone();
                item.code = guild.code.clone().unwrap_or_default();
                item.header = guild.header.clone().unwrap_or_default();
                item.header_version = item.header_version.max(guild.header_version);
                item.owner_id = guild.owner_id.clone().unwrap_or_default();
                item.locked = guild.locked;
                item.channel_count = guild.channels.len() as i32;
                item.member_count = guild.members.len() as i32;
                item.is_owner = is_owner;
                if mark_current {
                    item.is_current = true;
                }
            }
        }
    }

    pub fn handle(&mut self, message: Incoming) -> Vec<Effect> {
        let mut effects = Vec::new();
        match message.kind.as_str() {
            "welcome" => {
                // welcome.id 是连接 ID；已登录时不要覆盖账号 ID（头像与账号资源依赖它）
                let connection = message.id.clone().unwrap_or_default();
                if !self.authenticated || self.my_id.is_empty() {
                    self.my_id = connection.clone();
                }
                self.connection_id = connection;
                if let Some(name) = &message.name {
                    if !name.is_empty() {
                        self.my_name = name.clone();
                    }
                }
                self.ice_servers = message.ice_servers.clone().unwrap_or_default();
                self.connected = true;
                if !self.authenticated {
                    self.status = format!("已连接 · {}", self.my_name);
                }
            }
            "auth_ok" => {
                if let Some(user) = &message.user {
                    self.my_id = user.id.clone();
                    self.account_username = user.username.clone();
                    self.account_name = user.name.clone();
                    self.my_name = user.name.clone();
                    self.my_avatar = user.avatar.clone().unwrap_or_default();
                }
                if let Some(token) = &message.token {
                    if !token.is_empty() {
                        self.token = token.clone();
                    }
                }
                if let Some(servers) = &message.ice_servers {
                    self.ice_servers = servers.clone();
                }
                self.last_guild_id = message
                    .last_guild_id
                    .clone()
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| self.remembered_guild_id.clone());
                self.auto_entry_done = false;
                self.authenticated = true;
                self.last_auth_error.clear();
                self.status = format!("已登录 · {}", self.account_name);
                effects.push(Effect::AuthOk);
            }
            "logout_ok" => {
                self.token.clear();
                self.authenticated = false;
            }
            "my_guilds" => {
                self.apply_my_guilds(message.guilds.clone().unwrap_or_default());
                effects.extend(self.maybe_auto_enter());
            }
            "guild_list" => {
                self.apply_guild_list(message.guilds.clone().unwrap_or_default());
            }
            "guild_state" => {
                if let Some(guild) = &message.guild {
                    effects.extend(self.apply_guild_state(guild, false));
                }
            }
            "guild_updated" => {
                if let Some(guild) = &message.guild {
                    effects.extend(self.apply_guild_state(guild, true));
                }
            }
            "channel_state" => {
                effects.extend(self.apply_channel_state(&message));
            }
            "channel_member_joined" => {
                if let Some(member) = &message.member {
                    self.upsert_member(member);
                    self.update_channel_count(message.channel_id.as_deref(), 1);
                    effects.push(Effect::MemberListChanged);
                }
            }
            "channel_member_left" => {
                self.remove_member(message.id.as_deref());
                self.update_channel_count(message.channel_id.as_deref(), -1);
                effects.push(Effect::MemberListChanged);
            }
            "guild_member_joined" => {
                if message.member.is_some() {
                    self.online_count += 1;
                }
            }
            "guild_member_left" => {
                if message.id.is_some() {
                    self.online_count = (self.online_count - 1).max(0);
                }
            }
            "member_updated" => {
                if let Some(member) = &message.member {
                    self.apply_member_update(member);
                    effects.push(Effect::MemberListChanged);
                }
            }
            "guild_dissolved" => {
                self.reset_guild();
                self.auto_entry_done = false;
                self.status = "房间已被房主解散".to_string();
                effects.push(Effect::GuildDissolved);
            }
            "guild_kicked" => {
                self.reset_guild();
                self.auto_entry_done = true;
                self.last_guild_id.clear();
                self.remembered_guild_id.clear();
                self.status = "你已被房主移出房间".to_string();
                effects.push(Effect::Kicked);
            }
            "guild_removed" => {
                let guild_id = message.guild_id.clone().unwrap_or_default();
                if self.current_guild_id.as_deref() == Some(guild_id.as_str()) {
                    self.reset_guild();
                    self.status = "已从房间列表移除".to_string();
                }
                if self.last_guild_id == guild_id {
                    self.last_guild_id.clear();
                    self.remembered_guild_id.clear();
                }
                effects.push(Effect::GuildRemoved);
            }
            "signal" => {
                if let (Some(from), Some(data)) = (message.from.clone(), message.data.clone()) {
                    effects.push(Effect::Signal { from, data });
                }
            }
            "error" => {
                effects.extend(self.handle_error(&message));
            }
            _ => {}
        }
        effects
    }

    fn apply_my_guilds(&mut self, summaries: Vec<GuildSummary>) {
        let mut items = Vec::with_capacity(summaries.len());
        for (index, summary) in summaries.iter().enumerate() {
            items.push(GuildItem {
                id: summary.id.clone(),
                name: summary.name.clone(),
                code: summary.code.clone().unwrap_or_default(),
                header: summary.header.clone().unwrap_or_default(),
                header_version: summary.header_version,
                owner_id: summary.owner_id.clone().unwrap_or_default(),
                locked: summary.locked,
                channel_count: summary.channel_count,
                member_count: summary.member_count,
                is_owner: self.is_self_id(summary.owner_id.as_deref().unwrap_or("")),
                is_current: self.current_guild_id.as_deref() == Some(summary.id.as_str()),
            });
            let _ = index;
        }
        self.my_guilds = items;
    }

    pub fn maybe_auto_enter(&mut self) -> Vec<Effect> {
        if self.auto_entry_done || self.current_guild_id.is_some() {
            return Vec::new();
        }
        self.auto_entry_done = true;
        // 未加入任何房间时，默认进入自己创建的房间（优先上次所在的自己的房间）
        let mut target: Option<String> = None;
        if !self.last_guild_id.is_empty() {
            if let Some(item) = self
                .my_guilds
                .iter()
                .find(|item| item.id == self.last_guild_id)
            {
                if self.is_self_id(&item.owner_id) {
                    target = Some(item.id.clone());
                }
            }
        }
        if target.is_none() {
            target = self
                .my_guilds
                .iter()
                .find(|item| self.is_self_id(&item.owner_id))
                .map(|item| item.id.clone());
        }
        if target.is_none() && !self.last_guild_id.is_empty() {
            if self
                .my_guilds
                .iter()
                .any(|item| item.id == self.last_guild_id)
            {
                target = Some(self.last_guild_id.clone());
            } else {
                // 旧版服务端不下发账号房间列表时，直接尝试本地记住的房间
                return vec![Effect::JoinGuild(self.last_guild_id.clone())];
            }
        }
        match target {
            Some(id) => vec![Effect::JoinGuild(id)],
            None => {
                self.status = "点击左侧 + 创建房间，或在标题栏输入房间号加入".to_string();
                Vec::new()
            }
        }
    }

    fn handle_error(&mut self, message: &Incoming) -> Vec<Effect> {
        let code = message.kind.as_str();
        let _ = code;
        let error_code = message.code.clone().unwrap_or_default();
        match error_code.as_str() {
            "auth_failed" | "auth_expired" => {
                self.last_auth_error = error_code;
                self.status = message
                    .message
                    .clone()
                    .unwrap_or_else(|| "登录失败".to_string());
                Vec::new()
            }
            "need_password" | "bad_password" => {
                let code = self
                    .pending_password_code
                    .clone()
                    .or_else(|| {
                        if self.last_join_code.is_empty() {
                            None
                        } else {
                            Some(self.last_join_code.clone())
                        }
                    })
                    .unwrap_or_default();
                if code.is_empty() {
                    self.status = message.message.clone().unwrap_or_default();
                    Vec::new()
                } else {
                    self.status = if error_code == "bad_password" {
                        "房间密码不正确".to_string()
                    } else {
                        format!("房间 {code} 需要密码")
                    };
                    vec![Effect::PasswordRequired(code)]
                }
            }
            _ => {
                self.status = format!(
                    "服务器提示：{}",
                    message.message.clone().unwrap_or_else(|| "未知错误".to_string())
                );
                Vec::new()
            }
        }
    }

    fn apply_guild_list(&mut self, summaries: Vec<GuildSummary>) {
        self.guilds = summaries
            .iter()
            .map(|summary| GuildItem {
                id: summary.id.clone(),
                name: summary.name.clone(),
                code: summary.code.clone().unwrap_or_default(),
                header: summary.header.clone().unwrap_or_default(),
                header_version: summary.header_version,
                owner_id: summary.owner_id.clone().unwrap_or_default(),
                locked: summary.locked,
                channel_count: summary.channel_count,
                member_count: summary.member_count,
                is_owner: false,
                is_current: self.current_guild_id.as_deref() == Some(summary.id.as_str()),
            })
            .collect();
    }

    fn apply_guild_state(&mut self, guild: &GuildState, _updated: bool) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.current_guild_id = Some(guild.id.clone());
        self.current_guild_name = guild.name.clone();
        self.current_guild_code = guild.code.clone().unwrap_or_default();
        self.is_guild_locked = guild.locked;
        self.guild_owner_id = guild.owner_id.clone().unwrap_or_default();
        // 版本号由服务端维护（更换头图时更新为时间戳），取较大值保证本地上传后不被回退
        self.header_version = self.header_version.max(guild.header_version);
        self.header_key = guild.header.clone().unwrap_or_default();
        self.upsert_guild_item(guild, false);
        let header_version = self.header_version;
        for item in self.my_guilds.iter_mut().chain(self.guilds.iter_mut()) {
            if item.id == guild.id {
                item.is_current = true;
                item.header_version = header_version;
            }
        }
        self.last_join_code.clear();
        self.pending_password_code = None;
        self.channel_count = guild.channels.len() as i32;
        self.online_count = guild.members.len() as i32;
        for member in &guild.members {
            if self.is_self_id(&member.id) {
                self.my_avatar = member.avatar.clone().unwrap_or_default();
            }
        }

        let previous_channel = self.current_channel_id.clone();
        self.channels = guild
            .channels
            .iter()
            .map(|channel| ChannelItem {
                id: channel.id.clone(),
                name: channel.name.clone(),
                member_count: channel.member_count,
                is_joined: previous_channel.as_deref() == Some(channel.id.as_str()),
            })
            .collect();
        if self.current_channel_id.is_none() {
            self.status = if guild.channels.is_empty() {
                "房间还没有语音频道".to_string()
            } else {
                "已进入房间".to_string()
            };
        }

        if !guild.channels.is_empty()
            && previous_channel.is_some()
            && !guild
                .channels
                .iter()
                .any(|channel| Some(channel.id.as_str()) == previous_channel.as_deref())
        {
            self.reset_channel();
            effects.push(Effect::ChannelReset);
        }
        effects.push(Effect::GuildChanged);
        effects
    }

    fn apply_channel_state(&mut self, message: &Incoming) -> Vec<Effect> {
        let channel_id = message.channel_id.clone().unwrap_or_default();
        self.current_channel_id = Some(channel_id.clone());
        self.current_channel_name = self
            .channels
            .iter()
            .find(|channel| channel.id == channel_id)
            .map(|channel| channel.name.clone())
            .unwrap_or_else(|| "语音频道".to_string());
        self.is_in_channel = true;
        for channel in self.channels.iter_mut() {
            channel.is_joined = channel.id == channel_id;
        }
        if let Some(channel) = self.channels.iter_mut().find(|c| c.id == channel_id) {
            channel.member_count = message.members.as_ref().map(|m| m.len() as i32).unwrap_or(0);
        }
        self.members.clear();
        if let Some(members) = &message.members {
            for member in members {
                if self.is_self_id(&member.id) {
                    self.is_muted = member.muted;
                    self.my_avatar = member.avatar.clone().unwrap_or_default();
                    self.avatar_version = self.avatar_version.max(member.avatar_version);
                    continue;
                }
                self.members.push(MemberItem {
                    id: member.id.clone(),
                    name: member.name.clone(),
                    muted: member.muted,
                    speaking: member.speaking,
                    avatar: member.avatar.clone().unwrap_or_default(),
                    avatar_version: member.avatar_version,
                    can_kick: self.is_guild_owner(),
                    ..Default::default()
                });
            }
        }
        self.status = format!("已加入 {}", self.current_channel_name);
        vec![Effect::EnteredChannel, Effect::MemberListChanged]
    }

    fn apply_member_update(&mut self, member: &Member) {
        // 注意：说话/静音等状态变化也会走这里，不能因此刷新头像版本，
        // 否则头像 URL 会变化，导致重新请求、解码并闪烁。
        if self.is_self_id(&member.id) {
            self.is_muted = member.muted;
            self.my_name = member.name.clone();
            if let Some(avatar) = member.avatar.as_deref().filter(|key| !key.is_empty()) {
                self.my_avatar = avatar.to_string();
            }
            self.avatar_version = self.avatar_version.max(member.avatar_version);
            self.speaking = member.speaking;
            return;
        }
        if let Some(item) = self.members.iter_mut().find(|item| item.id == member.id) {
            item.muted = member.muted;
            item.speaking = member.speaking;
            if let Some(avatar) = member.avatar.as_deref().filter(|key| !key.is_empty()) {
                item.avatar = avatar.to_string();
            }
            item.avatar_version = member.avatar_version.max(item.avatar_version);
        }
    }

    fn upsert_member(&mut self, member: &Member) {
        if self.is_self_id(&member.id) {
            self.is_muted = member.muted;
            if let Some(avatar) = member.avatar.as_deref().filter(|key| !key.is_empty()) {
                self.my_avatar = avatar.to_string();
            }
            self.avatar_version = self.avatar_version.max(member.avatar_version);
            return;
        }
        if let Some(item) = self.members.iter_mut().find(|item| item.id == member.id) {
            item.muted = member.muted;
            item.speaking = member.speaking;
            if let Some(avatar) = member.avatar.as_deref().filter(|key| !key.is_empty()) {
                item.avatar = avatar.to_string();
            }
            item.avatar_version = member.avatar_version.max(item.avatar_version);
            return;
        }
        self.members.push(MemberItem {
            id: member.id.clone(),
            name: member.name.clone(),
            muted: member.muted,
            speaking: member.speaking,
            avatar: member.avatar.clone().unwrap_or_default(),
            avatar_version: member.avatar_version,
            can_kick: self.is_guild_owner(),
            ..Default::default()
        });
    }

    fn remove_member(&mut self, id: Option<&str>) {
        if let Some(id) = id {
            self.members.retain(|member| member.id != id);
        }
    }

    fn update_channel_count(&mut self, channel_id: Option<&str>, delta: i32) {
        if let Some(channel_id) = channel_id {
            if let Some(channel) = self.channels.iter_mut().find(|c| c.id == channel_id) {
                channel.member_count = (channel.member_count + delta).max(0);
            }
        }
    }

    pub fn refresh_owner_permissions(&mut self) {
        let owner = self.is_guild_owner();
        let my_id = self.my_id.clone();
        let connection_id = self.connection_id.clone();
        for member in self.members.iter_mut() {
            let is_self = member.id == my_id || member.id == connection_id;
            member.can_kick = owner && !is_self;
        }
    }

    pub fn reset_guild(&mut self) {
        self.current_guild_id = None;
        self.current_guild_name.clear();
        self.current_guild_code.clear();
        self.guild_owner_id.clear();
        self.is_guild_locked = false;
        self.channel_count = 0;
        self.online_count = 0;
        self.my_avatar.clear();
        self.last_join_code.clear();
        self.channels.clear();
        self.reset_channel();
        for guild in self.my_guilds.iter_mut().chain(self.guilds.iter_mut()) {
            guild.is_current = false;
        }
    }

    pub fn reset_channel(&mut self) {
        self.current_channel_id = None;
        self.current_channel_name.clear();
        self.is_in_channel = false;
        self.members.clear();
        for channel in self.channels.iter_mut() {
            channel.is_joined = false;
        }
    }

    pub fn set_join_code(&mut self, code: String) {
        self.pending_password_code = Some(code.clone());
        self.last_join_code = code;
    }

    pub fn clear_join_code(&mut self) {
        self.pending_password_code = None;
        self.last_join_code.clear();
    }

    pub fn apply_media_stats(&mut self, stats: &crate::media::MediaStats) {
        for member in self.members.iter_mut() {
            if let Some(info) = stats.peers.iter().find(|info| info.peer_id == member.id) {
                member.connection_mode = info.mode.clone();
                member.recv_kbps = info.recv_kbps;
            } else {
                member.connection_mode.clear();
                member.recv_kbps = 0.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer_member(speaking: bool, muted: bool, avatar: Option<&str>) -> Member {
        Member {
            id: "u-peer".into(),
            name: "Peer".into(),
            muted,
            speaking,
            avatar: avatar.map(|key| key.to_string()),
            avatar_version: 0,
            channel_id: None,
        }
    }

    fn session_with_peer() -> Session {
        let mut session = Session::default();
        session.http_base = "http://127.0.0.1:8126".into();
        session.my_id = "u-self".into();
        session.connection_id = "c-self".into();
        session.members.push(MemberItem {
            id: "u-peer".into(),
            name: "Peer".into(),
            avatar: "custom".into(),
            ..Default::default()
        });
        session
    }

    #[test]
    fn speaking_update_keeps_avatar_url() {
        let mut session = session_with_peer();
        let before = session.avatar_url("u-peer", &session.members[0].avatar);

        session.apply_member_update(&peer_member(true, false, Some("custom")));
        let after = session.avatar_url("u-peer", &session.members[0].avatar);
        assert_eq!(before, after, "说话状态变化不能改变头像 URL（否则会重新加载闪烁）");
        assert!(session.members[0].speaking);

        session.apply_member_update(&peer_member(false, true, Some("custom")));
        assert_eq!(
            before,
            session.avatar_url("u-peer", &session.members[0].avatar)
        );
    }

    #[test]
    fn update_without_avatar_keeps_cached_key() {
        let mut session = session_with_peer();
        session.apply_member_update(&peer_member(true, false, None));
        assert_eq!(session.members[0].avatar, "custom");
    }
}
