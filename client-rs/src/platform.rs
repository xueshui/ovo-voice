use crate::events::{AppEvent, TrayEvent, UiAction};

pub fn set_clipboard(text: &str) -> bool {
    #[cfg(windows)]
    unsafe {
        use std::ptr;
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
        };
        use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
        if OpenClipboard(ptr::null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * 2;
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if handle.is_null() {
            CloseClipboard();
            return false;
        }
        let locked = GlobalLock(handle);
        if locked.is_null() {
            CloseClipboard();
            return false;
        }
        ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, locked as *mut u8, bytes);
        GlobalUnlock(handle);
        // CF_UNICODETEXT = 13
        SetClipboardData(13, handle);
        CloseClipboard();
        true
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        false
    }
}

pub fn set_autostart(enabled: bool) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let exe = std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        let mut command = std::process::Command::new("reg");
        if enabled {
            command.args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "OVO",
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{exe}\""),
                "/f",
            ]);
        } else {
            command.args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "OVO",
                "/f",
            ]);
        }
        command.creation_flags(0x0800_0000);
        let _ = command.status();
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
    }
}

pub fn beep(kind: crate::sound::SoundKind) {
    #[cfg(windows)]
    unsafe {
        let (freq, ms) = match kind {
            crate::sound::SoundKind::MicMute => (620, 90),
            crate::sound::SoundKind::MicUnmute => (880, 90),
            crate::sound::SoundKind::HeadsetMute => (520, 90),
            crate::sound::SoundKind::HeadsetUnmute => (760, 90),
            crate::sound::SoundKind::JoinChannel => (940, 120),
            crate::sound::SoundKind::LeaveChannel => (480, 130),
            crate::sound::SoundKind::UserJoin => (1040, 70),
            crate::sound::SoundKind::UserLeave => (560, 80),
        };
        std::thread::spawn(move || unsafe {
            windows_sys::Win32::System::Diagnostics::Debug::Beep(freq, ms);
        });
    }
    #[cfg(not(windows))]
    {
        let _ = kind;
    }
}

#[cfg(windows)]
mod tray_icon {
    use super::*;
    use std::sync::mpsc::channel;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
        DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, LoadCursorW, LoadImageW,
        PostMessageW, RegisterClassW, SetForegroundWindow, SetWindowLongPtrW, TrackPopupMenu,
        TranslateMessage, MSG, WNDCLASSW, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP, WM_NULL,
        WM_RBUTTONUP, IMAGE_ICON, LR_DEFAULTSIZE, LR_LOADFROMFILE, MF_CHECKED, MF_SEPARATOR,
        MF_STRING, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, TPM_RETURNCMD,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::ptr;

    const WM_TRAY: u32 = WM_APP + 1;

    /// 托盘线程与 UI 线程的共享数据：事件通道 + egui 上下文（用于唤醒 UI 帧）。
    struct TrayWake {
        sender: crossbeam_channel::Sender<AppEvent>,
        ctx: egui::Context,
        muted: Arc<AtomicBool>,
    }

    pub struct TrayHandle {
        hwnd: HWND,
        muted: Arc<AtomicBool>,
    }

    unsafe impl Send for TrayHandle {}

    impl TrayHandle {
        /// 同步麦克风静音状态，供系统菜单显示正确的勾选与文案
        pub fn set_muted(&self, muted: bool) {
            self.muted.store(muted, Ordering::Relaxed);
        }
    }

    impl Drop for TrayHandle {
        fn drop(&mut self) {
            unsafe {
                let mut data: NOTIFYICONDATAW = std::mem::zeroed();
                data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                data.hWnd = self.hwnd;
                data.uID = 1;
                Shell_NotifyIconW(NIM_DELETE, &data);
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            }
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_TRAY => {
                let event = (lparam as u32) & 0xFFFF;
                let wake_ptr = GetWindowLongPtrW(hwnd, -21) as *const TrayWake;
                if !wake_ptr.is_null() {
                    let wake = &*wake_ptr;
                    match event {
                        WM_LBUTTONUP => {
                            let _ = wake.sender.send(AppEvent::Tray(TrayEvent::ShowWindow));
                        }
                        WM_RBUTTONUP => {
                            // 系统原生托盘菜单：不再自绘，Windows 10/11 都是原生外观
                            let mut point = POINT { x: 0, y: 0 };
                            let _ = GetCursorPos(&mut point);
                            let menu = CreatePopupMenu();
                            if !menu.is_null() {
                                let muted = wake.muted.load(Ordering::Relaxed);
                                AppendMenuW(menu, MF_STRING, 1, wide("显示主界面").as_ptr());
                                let flags = MF_STRING | if muted { MF_CHECKED } else { 0 };
                                let label = if muted { "取消静音" } else { "静音麦克风" };
                                AppendMenuW(menu, flags, 2, wide(label).as_ptr());
                                AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
                                AppendMenuW(menu, MF_STRING, 3, wide("退出 OVO").as_ptr());
                                SetForegroundWindow(hwnd);
                                let cmd = TrackPopupMenu(
                                    menu,
                                    TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                                    point.x,
                                    point.y,
                                    0,
                                    hwnd,
                                    ptr::null(),
                                );
                                DestroyMenu(menu);
                                // 官方托盘规范：菜单关闭后补一条空消息，确保点击别处能正常关闭
                                PostMessageW(hwnd, WM_NULL, 0, 0);
                                match cmd {
                                    1 => {
                                        let _ = wake.sender.send(AppEvent::Tray(TrayEvent::ShowWindow));
                                    }
                                    2 => {
                                        let _ = wake.sender.send(AppEvent::Tray(TrayEvent::ToggleMute));
                                    }
                                    3 => {
                                        let _ = wake
                                        .sender
                                        .send(AppEvent::Ui(UiAction::Exit));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        _ => {}
                    }
                    // 主窗口空闲时 egui 不会自行重绘，必须由托盘线程唤醒，否则右键菜单要等到下次输入才出现
                    wake.ctx.request_repaint();
                }
                0
            }
            WM_DESTROY => {
                let wake_ptr = GetWindowLongPtrW(hwnd, -21) as *mut TrayWake;
                if !wake_ptr.is_null() {
                    drop(Box::from_raw(wake_ptr));
                }
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// OVO 品牌图标（与 exe/窗口图标一致）
    const OVO_ICON: &[u8] = include_bytes!("../assets/ovo.ico");

    fn build_icon_file() -> Option<String> {
        let path = std::env::temp_dir().join("ovo-tray.ico");
        std::fs::write(&path, OVO_ICON).ok()?;
        Some(path.display().to_string())
    }

    pub fn spawn(
        sender: crossbeam_channel::Sender<AppEvent>,
        ctx: egui::Context,
        muted: Arc<AtomicBool>,
    ) -> Result<TrayHandle, String> {
        let muted_shared = muted.clone();
        let (tx, rx) = channel::<Result<TrayHandle, String>>();
        std::thread::Builder::new()
            .name("ovo-tray".into())
            .spawn(move || unsafe {
                let instance = GetModuleHandleW(ptr::null());
                let class_name = wide("OvoTrayWindow");
                let window_class = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(window_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: instance,
                    hIcon: ptr::null_mut(),
                    hCursor: LoadCursorW(ptr::null_mut(), 32512 as *const u16),
                    hbrBackground: ptr::null_mut(),
                    lpszMenuName: ptr::null(),
                    lpszClassName: class_name.as_ptr(),
                };
                RegisterClassW(&window_class);
                let hwnd = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    wide("OVO 托盘").as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    instance,
                    ptr::null_mut(),
                );
                if hwnd.is_null() {
                    let _ = tx.send(Err("创建托盘窗口失败".to_string()));
                    return;
                }
                let boxed = Box::into_raw(Box::new(TrayWake { sender, ctx, muted }));
                SetWindowLongPtrW(hwnd, -21, boxed as isize);

                let icon_path = build_icon_file();
                let mut hicon = ptr::null_mut();
                if let Some(path) = &icon_path {
                    let path_wide = wide(path);
                    hicon = LoadImageW(
                        instance,
                        path_wide.as_ptr(),
                        IMAGE_ICON,
                        0,
                        0,
                        LR_LOADFROMFILE | LR_DEFAULTSIZE,
                    );
                }
                let mut data: NOTIFYICONDATAW = std::mem::zeroed();
                data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                data.hWnd = hwnd;
                data.uID = 1;
                data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
                data.uCallbackMessage = WM_TRAY;
                data.hIcon = hicon;
                let tip = wide("OVO 语音");
                for (index, unit) in tip.iter().take(127).enumerate() {
                    data.szTip[index] = *unit;
                }
                if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                    let _ = tx.send(Err("添加托盘图标失败".to_string()));
                    DestroyWindow(hwnd);
                    return;
                }
                let _ = tx.send(Ok(TrayHandle { hwnd, muted: muted_shared }));

                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            })
            .map_err(|err| format!("启动托盘线程失败：{err}"))?;
        rx.recv_timeout(std::time::Duration::from_secs(3))
            .map_err(|_| "托盘启动超时".to_string())?
    }
}

#[cfg(windows)]
pub use tray_icon::{spawn as spawn_tray, TrayHandle};

#[cfg(not(windows))]
pub struct TrayHandle;

#[cfg(not(windows))]
pub fn spawn_tray(
    _sender: crossbeam_channel::Sender<AppEvent>,
    _ctx: egui::Context,
    _muted: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<TrayHandle, String> {
    Err("当前平台不支持托盘".to_string())
}

/// 单实例守卫：持有命名互斥量直到进程退出。
#[cfg(windows)]
pub struct SingleInstance {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for SingleInstance {}

#[cfg(windows)]
impl Drop for SingleInstance {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(not(windows))]
pub struct SingleInstance;

/// 尝试成为唯一实例：已有实例在运行时返回 None。
/// 互斥量放在 Global 命名空间，跨登录会话（如管理员与其他用户）也唯一。
pub fn single_instance() -> Option<SingleInstance> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        // 先尝试全局命名空间；极少数环境无权限创建 Global 对象时退回会话内命名空间
        for name_text in ["Global\\OVO-SingleInstance", "OVO-SingleInstance"] {
            let name: Vec<u16> = name_text.encode_utf16().chain(std::iter::once(0)).collect();
            let handle = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
            if handle.is_null() {
                continue;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                windows_sys::Win32::Foundation::CloseHandle(handle);
                return None;
            }
            return Some(SingleInstance { handle });
        }
        // 全部创建失败时不做限制，避免误阻止正常启动
        Some(SingleInstance {
            handle: std::ptr::null_mut(),
        })
    }
    #[cfg(not(windows))]
    {
        Some(SingleInstance)
    }
}

/// 唤起已运行实例的主窗口：托盘隐藏时通过托盘窗口消息恢复，最小化时还原并置前。
pub fn activate_existing_window() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, GetWindowRect, IsIconic, PostMessageW, SetForegroundWindow, ShowWindow,
            SW_RESTORE, SW_SHOW,
        };
        const WM_TRAY: u32 = 0x8000 + 1; // 与托盘窗口的 WM_APP + 1 一致
        const WM_LBUTTONUP: isize = 0x0202;
        let main_title: Vec<u16> = "OVO\0".encode_utf16().collect();
        let tray_class: Vec<u16> = "OvoTrayWindow\0".encode_utf16().collect();

        // 已有实例可能仍在启动中，短暂重试等待主窗口出现
        for _ in 0..20 {
            let hwnd = FindWindowW(std::ptr::null(), main_title.as_ptr());
            if !hwnd.is_null() {
                let mut rect: RECT = std::mem::zeroed();
                let off_screen = GetWindowRect(hwnd, &mut rect) != 0 && rect.left < -10_000;
                if off_screen {
                    // 关闭到托盘时窗口被移到屏幕外，交给托盘逻辑按记录的坐标恢复
                    let tray = FindWindowW(tray_class.as_ptr(), std::ptr::null());
                    if !tray.is_null() {
                        PostMessageW(tray, WM_TRAY, 0, WM_LBUTTONUP);
                    } else {
                        ShowWindow(hwnd, SW_SHOW);
                    }
                } else {
                    if IsIconic(hwnd) != 0 {
                        ShowWindow(hwnd, SW_RESTORE);
                    } else {
                        ShowWindow(hwnd, SW_SHOW);
                    }
                    SetForegroundWindow(hwnd);
                }
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let tray = FindWindowW(tray_class.as_ptr(), std::ptr::null());
        if !tray.is_null() {
            PostMessageW(tray, WM_TRAY, 0, WM_LBUTTONUP);
        }
    }
}

/// 主窗口圆角：Windows 11 用 DWM 原生圆角；Windows 10 用窗口区域裁切实现同样的圆角效果。
pub fn show_window_title_round(title: &str) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, GetWindowRect, IsZoomed,
        };
        let title_wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let hwnd = FindWindowW(std::ptr::null(), title_wide.as_ptr());
        if hwnd.is_null() {
            return;
        }
        // DWMWA_WINDOW_CORNER_PREFERENCE = 33，仅 Windows 11 支持，失败时返回负值
        let preference: i32 = 2;
        let hr = windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            hwnd,
            33,
            &preference as *const i32 as *const _,
            4,
        );
        if hr >= 0 {
            return;
        }
        // Windows 10 回退：最大化时不裁切，普通窗口按当前尺寸做圆角区域
        if IsZoomed(hwnd) != 0 {
            SetWindowRgn(hwnd, std::ptr::null_mut(), 1);
            return;
        }
        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return;
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 {
            return;
        }
        let radius = 12;
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, radius * 2, radius * 2);
        if !region.is_null() {
            // SetWindowRgn 接管 region 的所有权，无需手动删除
            SetWindowRgn(hwnd, region, 1);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = title;
    }
}

pub fn make_overlay_click_through(title: &str) -> bool {
    #[cfg(windows)]
    {
        return apply_window_key_transparency(title, true);
    }
    #[cfg(not(windows))]
    {
        let _ = title;
        false
    }
}

/// 托盘菜单等自绘圆角窗口：黑色键控透明，让圆角外侧真正透出桌面（不穿透点击）。
pub fn make_menu_transparent(title: &str) -> bool {
    #[cfg(windows)]
    {
        return apply_window_key_transparency(title, false);
    }
    #[cfg(not(windows))]
    {
        let _ = title;
        false
    }
}

/// 退出时立即同步隐藏全部窗口：直接调用 Win32，不依赖 egui 下一帧处理视口命令。
pub fn hide_all_windows() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, ShowWindow, SW_HIDE};
        for title in ["OVO", "OVO 悬浮窗", "OVO 菜单"] {
            let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            let hwnd = FindWindowW(std::ptr::null(), wide.as_ptr());
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}

#[cfg(windows)]
fn apply_window_key_transparency(title: &str, click_through: bool) -> bool {
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, GetWindowLongW, SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos,
            GWL_EXSTYLE, HWND_TOPMOST, LWA_COLORKEY, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
        };
        let title_wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let hwnd = FindWindowW(std::ptr::null(), title_wide.as_ptr());
        if hwnd.is_null() {
            return false;
        }
        let mut style = GetWindowLongW(hwnd, GWL_EXSTYLE);
        // 保留分层窗口（颜色键透明需要），并置顶
        style |= (WS_EX_LAYERED | WS_EX_TOOLWINDOW) as i32;
        if click_through {
            style |= (WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as i32;
        }
        SetWindowLongW(hwnd, GWL_EXSTYLE, style);
        // 分层窗口下 GL 画布的透明通道不参与合成，改用纯黑色键实现完全透明背景
        SetLayeredWindowAttributes(hwnd, 0x00000000, 0, LWA_COLORKEY);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        true
    }
}

/// 关闭到托盘时隐藏主窗口的任务栏按钮（窗口本身保留，保证事件循环与托盘菜单可用）。
pub fn set_taskbar_hidden(title: &str, hidden: bool) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE,
            SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_APPWINDOW,
            WS_EX_TOOLWINDOW,
        };
        let title_wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let hwnd = FindWindowW(std::ptr::null(), title_wide.as_ptr());
        if hwnd.is_null() {
            return;
        }
        let mut style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as i32;
        if hidden {
            style = (style | WS_EX_TOOLWINDOW as i32) & !(WS_EX_APPWINDOW as i32);
        } else {
            style = (style & !(WS_EX_TOOLWINDOW as i32)) | WS_EX_APPWINDOW as i32;
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style as isize);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
    #[cfg(not(windows))]
    {
        let _ = (title, hidden);
    }
}

/// 返回（工作集内存 MB，进程累计 CPU 秒数），用于界面展示资源占用。
pub fn process_usage() -> Option<(f64, f64)> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

        let handle = GetCurrentProcess();
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(handle, &mut counters, counters.cb) == 0 {
            return None;
        }
        let memory = counters.WorkingSetSize as f64 / 1_048_576.0;

        let mut creation: FILETIME = std::mem::zeroed();
        let mut exit: FILETIME = std::mem::zeroed();
        let mut kernel: FILETIME = std::mem::zeroed();
        let mut user: FILETIME = std::mem::zeroed();
        if GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) == 0 {
            return None;
        }
        let to_seconds = |time: &FILETIME| -> f64 {
            (((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64) as f64 / 10_000_000.0
        };
        Some((memory, to_seconds(&kernel) + to_seconds(&user)))
    }
    #[cfg(not(windows))]
    {
        None
    }
}
