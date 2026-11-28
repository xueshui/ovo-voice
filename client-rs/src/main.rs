#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use ovo_client::app::App;
use ovo_client::settings::Settings;

fn main() -> eframe::Result<()> {
    // 单实例：已有实例在运行时，唤起它的窗口（含托盘恢复）后退出。
    // 互斥量句柄必须存活到进程结束，这里显式泄漏，进程退出时由系统回收。
    let Some(single_instance) = ovo_client::platform::single_instance() else {
        ovo_client::platform::activate_existing_window();
        return Ok(());
    };
    std::mem::forget(single_instance);
    let settings = Settings::load();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("OVO")
        .with_decorations(false)
        .with_transparent(true)
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([980.0, 660.0]);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        vsync: true,
        ..Default::default()
    };
    eframe::run_native(
        "OVO",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, settings)))),
    )
}

/// 窗口/任务栏图标：复用品牌资源 assets/ovo-256.png
fn window_icon() -> Option<egui::IconData> {
    let image = image::load_from_memory(include_bytes!("../assets/ovo-256.png")).ok()?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}
