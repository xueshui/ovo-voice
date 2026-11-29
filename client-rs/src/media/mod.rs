use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crossbeam_channel::{unbounded, Sender};
use serde_json::Value;

use crate::events::AppEvent;
use crate::protocol::IceServer;
use crate::settings::Settings;
use crate::signaling::SignalingHandle;

pub mod engine;
pub mod stun;
pub mod turn;

pub use engine::start;

#[derive(Clone, Debug, Default)]
pub struct PeerInfo {
    pub peer_id: String,
    pub mode: String,
    pub recv_kbps: f64,
    pub sent_kbps: f64,
    pub rtt_ms: f64,
    pub loss: f64,
    pub high_tier: bool,
    pub recv_level: f32,
}

#[derive(Clone, Debug, Default)]
pub struct MediaStats {
    pub peers: Vec<PeerInfo>,
    pub local_port: u16,
    pub turn_active: bool,
    pub turn_proto: String,
    pub uplink_kbps: f64,
    pub downlink_kbps: f64,
    pub loss: f64,
    pub rtt_ms: f64,
    pub jitter_ms: f64,
    pub mic_level: f32,
    pub codec: String,
    pub playback_underruns: u64,
    /// 解码出的语音帧数（不含 PLC 丢帧补偿）
    pub decoded_frames: u64,
    /// 解码出且非静音的帧数（用于确认收到的包真的进了 Opus 解码）
    pub decoded_nonzero: u64,
    /// 写入扬声器播放队列的采样数（用于确认解码结果真的进了输出）
    pub playback_pushed: u64,
    /// 播放设备是否已成功打开
    pub playback_active: bool,
}

#[derive(Debug, Clone)]
pub enum MediaEvent {
    Info(String),
    Error(String),
    Speaking(bool),
    /// 某个对端的本地播放电平判定出的说话状态（带迟滞与最短点亮时长）
    PeerSpeaking(String, bool),
    Level(f32),
    Stats(MediaStats),
    AudioFrame,
}

#[derive(Clone)]
pub struct MediaConfig {
    pub self_id: String,
    pub peers: Vec<String>,
    pub ice: Vec<IceServer>,
    pub noise_enabled: bool,
    pub noise_level: u8,
    pub high_fidelity: bool,
    pub mic_device: String,
    pub speaker_device: String,
    pub playback_buffer_ms: u32,
    pub synthetic: bool,
    pub muted: bool,
    pub deafened: bool,
    pub mic_volume: f32,
    pub playback_volume: f32,
    /// 音量均衡开关
    pub equalize: bool,
    /// 自测：用 WAV 文件代替麦克风采集
    pub input_wav: Option<String>,
    /// 自测：把解码后写入播放队列的音频另存为 WAV，作为“确实出声”的证据
    pub record_output: Option<String>,
}

impl MediaConfig {
    pub fn from_settings(self_id: String, peers: Vec<String>, ice: Vec<IceServer>, settings: &Settings) -> Self {
        Self {
            self_id,
            peers,
            ice,
            noise_enabled: settings.noise_suppression_enabled,
            noise_level: settings.noise_suppression_level,
            high_fidelity: settings.high_fidelity_enabled,
            mic_device: settings.mic_device_id.clone(),
            speaker_device: settings.speaker_device_id.clone(),
            playback_buffer_ms: settings.playback_buffer_ms,
            synthetic: false,
            muted: false,
            deafened: false,
            mic_volume: settings.mic_volume,
            playback_volume: settings.playback_volume,
            equalize: settings.volume_equalize,
            input_wav: None,
            record_output: None,
        }
    }
}

pub enum MediaCmd {
    Signal { from: String, data: Value },
    SetPeers(Vec<String>),
    SetMuted(bool),
    SetDeafened(bool),
    SetPeerMuted(String, bool),
    SetNoise(bool, u8),
    SetHighFidelity(bool),
    SetDevices(String, String),
    SetVolume { mic: f32, playback: f32 },
    /// 设置某个成员的单独播放音量
    SetPeerGain(String, f32),
    /// 开关音量均衡
    SetEqualize(bool),
    Stop,
}

pub struct MediaHandle {
    tx: Sender<MediaCmd>,
    stop: Arc<AtomicBool>,
}

impl MediaHandle {
    pub fn signal(&self, from: String, data: Value) {
        let _ = self.tx.send(MediaCmd::Signal { from, data });
    }
    pub fn set_peers(&self, peers: Vec<String>) {
        let _ = self.tx.send(MediaCmd::SetPeers(peers));
    }
    pub fn set_muted(&self, muted: bool) {
        let _ = self.tx.send(MediaCmd::SetMuted(muted));
    }
    pub fn set_deafened(&self, deafened: bool) {
        let _ = self.tx.send(MediaCmd::SetDeafened(deafened));
    }
    pub fn set_peer_muted(&self, peer: String, muted: bool) {
        let _ = self.tx.send(MediaCmd::SetPeerMuted(peer, muted));
    }
    pub fn set_noise(&self, enabled: bool, level: u8) {
        let _ = self.tx.send(MediaCmd::SetNoise(enabled, level));
    }
    pub fn set_high_fidelity(&self, enabled: bool) {
        let _ = self.tx.send(MediaCmd::SetHighFidelity(enabled));
    }
    pub fn set_devices(&self, mic: String, speaker: String) {
        let _ = self.tx.send(MediaCmd::SetDevices(mic, speaker));
    }
    pub fn set_volume(&self, mic: f32, playback: f32) {
        let _ = self.tx.send(MediaCmd::SetVolume { mic, playback });
    }
    /// 设置成员单独音量（0.0 ~ 2.0）
    pub fn set_peer_gain(&self, peer: String, gain: f32) {
        let _ = self.tx.send(MediaCmd::SetPeerGain(peer, gain));
    }
    /// 开关音量均衡
    pub fn set_equalize(&self, enabled: bool) {
        let _ = self.tx.send(MediaCmd::SetEqualize(enabled));
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.tx.send(MediaCmd::Stop);
    }
}

impl Drop for MediaHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct StartContext {
    pub ev: Sender<AppEvent>,
    pub signaling: SignalingHandle,
}

pub fn make_channel() -> (Sender<MediaCmd>, crossbeam_channel::Receiver<MediaCmd>) {
    unbounded()
}
