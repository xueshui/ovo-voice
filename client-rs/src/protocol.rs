use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Incoming {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: Option<String>,
    pub name: Option<String>,
    pub code: Option<String>,
    pub message: Option<String>,
    pub guild_id: Option<String>,
    pub channel_id: Option<String>,
    pub from: Option<String>,
    pub muted: Option<bool>,
    pub avatar: Option<String>,
    pub header: Option<String>,
    pub member: Option<Member>,
    pub guild: Option<GuildState>,
    pub guilds: Option<Vec<GuildSummary>>,
    pub token: Option<String>,
    pub user: Option<User>,
    pub members: Option<Vec<Member>>,
    pub ice_servers: Option<Vec<IceServer>>,
    pub data: Option<serde_json::Value>,
    pub server_time: Option<i64>,
    pub last_guild_id: Option<String>,
    pub target_id: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct User {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub name: String,
    pub avatar: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub speaking: bool,
    pub avatar: Option<String>,
    #[serde(default)]
    pub avatar_version: u64,
    pub channel_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ChannelInfo {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub member_count: i32,
    #[serde(default)]
    pub members: Vec<Member>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GuildState {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub code: Option<String>,
    pub header: Option<String>,
    #[serde(default)]
    pub header_version: u64,
    pub owner_id: Option<String>,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub channels: Vec<ChannelInfo>,
    #[serde(default)]
    pub members: Vec<Member>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GuildSummary {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub code: Option<String>,
    pub header: Option<String>,
    #[serde(default)]
    pub header_version: u64,
    pub owner_id: Option<String>,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub channel_count: i32,
    #[serde(default)]
    pub member_count: i32,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct IceServer {
    #[serde(default)]
    pub urls: Vec<String>,
    pub username: Option<String>,
    pub credential: Option<String>,
}

/// 服务端下发的运行参数（GET /api/runtime），客户端据此建立中继/打洞，无需写死端口。
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    #[serde(default)]
    pub turn: RuntimeTurn,
    #[serde(default)]
    pub ipv4: RuntimeAddr,
    #[serde(default)]
    pub ipv6: RuntimeAddr,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeTurn {
    #[serde(default)]
    pub realm: String,
    #[serde(default)]
    pub udp_port: u16,
    #[serde(default)]
    pub tcp_port: u16,
    #[serde(default)]
    pub relay_port_range: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeAddr {
    #[serde(default)]
    pub supported: bool,
    #[serde(default)]
    pub address: String,
}

impl Incoming {
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str::<Incoming>(text).ok()
    }
}
