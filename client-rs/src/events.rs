use serde_json::Value;

/// 来自独立线程（信令 / 媒体 / 图片 / 托盘）的事件，统一由 UI 线程消费。
#[derive(Debug, Clone)]
pub enum AppEvent {
    SignalConnected,
    SignalMessage(crate::protocol::Incoming),
    SignalDisconnected { generation: u64, reason: String },
    Media(crate::media::MediaEvent),
    ImageReady { key: String, data: Vec<u8> },
    UploadDone { ok: bool, message: String },
    /// 服务端运行参数（连接后自动获取，旧服务端可能没有该接口）
    RuntimeLoaded(Result<crate::protocol::RuntimeInfo, String>),
    Tray(TrayEvent),
    Ui(UiAction),
}

#[derive(Debug, Clone)]
pub enum TrayEvent {
    ShowWindow,
    ToggleMute,
}

#[derive(Debug, Clone)]
pub enum UiAction {
    ToggleOverlay(bool),
    Exit,
    ShowWindow,
}
