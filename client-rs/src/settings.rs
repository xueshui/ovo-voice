use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// 内置信令服务器地址（未填写自定义地址时使用）。
pub const DEFAULT_SERVER_URL: &str = "ws://[2409:8c85:1:53a6:96b6:2122:2935:45d6]:81/ws";

fn default_volume() -> f32 {
    1.0
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    /// 当前生效的服务器地址（由 custom_server_url 计算，不直接持久化语义）
    pub server_url: String,
    /// 用户自定义服务器地址，留空表示使用内置地址
    pub custom_server_url: String,
    pub nickname: String,
    pub background_key: String,
    pub background_image_path: Option<String>,
    pub overlay_enabled: bool,
    pub overlay_speaking_only: bool,
    pub overlay_opacity: f32,
    pub close_to_tray: bool,
    pub dred_enabled: bool,
    pub avatar_key: String,

    pub noise_suppression_enabled: bool,
    pub noise_suppression_level: u8,
    pub high_fidelity_enabled: bool,

    pub account_username: String,
    pub account_token: String,
    pub account_name: String,
    pub auto_login_enabled: bool,
    pub auto_start: bool,

    pub mic_device_id: String,
    pub speaker_device_id: String,
    pub playback_buffer_ms: u32,
    /// 麦克风采集音量（0.0 ~ 2.0，1.0 为原始音量）
    #[serde(default = "default_volume")]
    pub mic_volume: f32,
    /// 播放（输出）音量（0.0 ~ 2.0，1.0 为原始音量）
    #[serde(default = "default_volume")]
    pub playback_volume: f32,
    /// 成员单独音量（成员 ID → 0.0 ~ 2.0）
    #[serde(default)]
    pub member_volumes: HashMap<String, f32>,
    /// 音量均衡：开启后自动把各成员音量拉到接近一致
    #[serde(default)]
    pub volume_equalize: bool,

    pub last_guild_id: String,
    pub guild_order: Vec<String>,

    pub sound_mic_mute: bool,
    pub sound_mic_unmute: bool,
    pub sound_headset_mute: bool,
    pub sound_headset_unmute: bool,
    pub sound_join_channel: bool,
    pub sound_leave_channel: bool,
    pub sound_user_join: bool,
    pub sound_user_leave: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            server_url: DEFAULT_SERVER_URL.to_string(),
            custom_server_url: String::new(),
            nickname: String::new(),
            background_key: "deep".to_string(),
            background_image_path: None,
            overlay_enabled: false,
            overlay_speaking_only: true,
            overlay_opacity: 0.92,
            close_to_tray: true,
            dred_enabled: false,
            avatar_key: String::new(),
            noise_suppression_enabled: true,
            noise_suppression_level: 1,
            high_fidelity_enabled: true,
            account_username: String::new(),
            account_token: String::new(),
            account_name: String::new(),
            auto_login_enabled: true,
            auto_start: false,
            mic_device_id: String::new(),
            speaker_device_id: String::new(),
            playback_buffer_ms: 60,
            mic_volume: 1.0,
            playback_volume: 1.0,
            member_volumes: HashMap::new(),
            volume_equalize: false,
            last_guild_id: String::new(),
            guild_order: Vec::new(),
            sound_mic_mute: true,
            sound_mic_unmute: true,
            sound_headset_mute: true,
            sound_headset_unmute: true,
            sound_join_channel: true,
            sound_leave_channel: true,
            sound_user_join: true,
            sound_user_leave: true,
        }
    }
}

impl Settings {
    pub fn data_dir() -> PathBuf {
        if let Ok(dir) = std::env::var("OVO_DATA_DIR") {
            if !dir.trim().is_empty() {
                return PathBuf::from(dir);
            }
        }
        let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(base).join("OVO")
    }

    pub fn path() -> PathBuf {
        Self::data_dir().join("client-rs.json")
    }

    pub fn cache_dir() -> PathBuf {
        let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(base).join("OVO").join("cache")
    }

    pub fn log_dir() -> PathBuf {
        Self::data_dir().join("logs")
    }

    pub fn load() -> Self {
        let mut settings = fs::read_to_string(Self::path())
            .ok()
            .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
            .unwrap_or_default();
        // 服务器地址：默认内置，用户自定义优先
        settings.normalize();
        settings
    }

    /// 根据自定义地址计算实际生效地址
    pub fn apply_server(&mut self) {
        let custom = self.custom_server_url.trim();
        self.server_url = if custom.is_empty() {
            DEFAULT_SERVER_URL.to_string()
        } else {
            custom.to_string()
        };
    }

    /// 规整用户输入的服务器地址：允许直接填写 `127.0.0.1:81`、`[IPv6]:81`、
    /// `http://[IPv6]:81/` 等形式，自动补全 ws:// 与 /ws 路径。
    pub fn normalize_server_input(raw: &str) -> Result<String, String> {
        let mut value = raw.trim().to_string();
        if value.is_empty() {
            return Ok(String::new());
        }
        // 浏览器地址直接粘贴：http:// 自动转为 ws://
        if let Some(rest) = value.strip_prefix("http://") {
            value = format!("ws://{rest}");
        } else if value.starts_with("https://") {
            return Err("仅支持 ws:// 地址（服务端未启用 TLS）".to_string());
        }
        if value.starts_with("wss://") {
            return Err("暂不支持 wss://，请使用 ws://".to_string());
        }
        if !value.starts_with("ws://") {
            value = format!("ws://{value}");
        }
        let rest = &value["ws://".len()..];
        if rest.is_empty() {
            return Err("请填写服务器地址".to_string());
        }
        if rest.contains(char::is_whitespace) {
            return Err("服务器地址不能包含空格".to_string());
        }
        // 拆分主机与路径（IPv6 方括号内的 ':' 不影响）
        let (authority, path) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, ""),
        };
        if authority.is_empty() {
            return Err("请填写服务器地址".to_string());
        }
        // 校验主机：IPv6 必须带方括号；非方括号写法按 host[:port] 校验端口
        if let Some(stripped) = authority.strip_prefix('[') {
            let end = stripped.find(']').ok_or_else(|| "IPv6 地址缺少 ]".to_string())?;
            if stripped[..end].is_empty() {
                return Err("IPv6 地址不能为空".to_string());
            }
            let port_text = stripped[end + 1..].trim_start_matches(':');
            if !port_text.is_empty() && port_text.parse::<u16>().is_err() {
                return Err("端口无效".to_string());
            }
        } else if let Some((host, port_text)) = authority.rsplit_once(':') {
            if host.is_empty() {
                return Err("服务器地址缺少主机".to_string());
            }
            if !port_text.is_empty() && port_text.parse::<u16>().is_err() {
                return Err("端口无效".to_string());
            }
        }
        // 只填了根路径（如 http://host:81/）时补全为 /ws
        let path = path.trim_end_matches('/');
        let path = if path.is_empty() { "/ws" } else { path };
        Ok(format!("ws://{authority}{path}"))
    }

    pub fn normalize(&mut self) {
        self.custom_server_url = self.custom_server_url.trim().to_string();
        self.apply_server();
        if self.background_key.trim().is_empty() {
            self.background_key = "deep".to_string();
        }
        self.noise_suppression_level = self.noise_suppression_level.clamp(1, 3);
        self.playback_buffer_ms = self.playback_buffer_ms.clamp(40, 200);
        self.overlay_opacity = self.overlay_opacity.clamp(0.35, 1.0);
        if !self.mic_volume.is_finite() {
            self.mic_volume = 1.0;
        }
        if !self.playback_volume.is_finite() {
            self.playback_volume = 1.0;
        }
        self.mic_volume = self.mic_volume.clamp(0.0, 2.0);
        self.playback_volume = self.playback_volume.clamp(0.0, 2.0);
        // 成员音量：过滤非法值并限制到 0~2
        self.member_volumes
            .retain(|id, volume| !id.is_empty() && volume.is_finite());
        for volume in self.member_volumes.values_mut() {
            *volume = volume.clamp(0.0, 2.0);
        }
    }

    pub fn save(&self) {
        let _ = fs::create_dir_all(Self::data_dir());
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let path = Self::path();
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, text).is_ok() {
                let _ = fs::rename(tmp, path);
            }
        }
    }

    pub fn guild_order_map(&self) -> HashMap<String, usize> {
        self.guild_order
            .iter()
            .enumerate()
            .map(|(index, id)| (id.clone(), index))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;

    #[test]
    fn normalize_server_input_accepts_common_forms() {
        let cases = [
            ("127.0.0.1:81", "ws://127.0.0.1:81/ws"),
            ("http://127.0.0.1:81/", "ws://127.0.0.1:81/ws"),
            (
                "[2409:8c85:1:53a6:96b6:2122:2935:45d6]:81",
                "ws://[2409:8c85:1:53a6:96b6:2122:2935:45d6]:81/ws",
            ),
            (
                "http://[2409:8c85:1:53a6:96b6:2122:2935:45d6]:81/",
                "ws://[2409:8c85:1:53a6:96b6:2122:2935:45d6]:81/ws",
            ),
            ("ws://example.com:8126/ws", "ws://example.com:8126/ws"),
            ("example.com", "ws://example.com/ws"),
        ];
        for (input, want) in cases {
            assert_eq!(
                Settings::normalize_server_input(input).unwrap(),
                want,
                "输入 {input}"
            );
        }
        assert!(Settings::normalize_server_input("[::1:81").is_err());
        assert!(Settings::normalize_server_input("host:abc").is_err());
        assert!(Settings::normalize_server_input("https://example.com").is_err());
    }
}
