//! Win32 原生窗口及消息循环。

use super::geometry::compute_window_size_for_aspect;
use super::input::{ChromeAction, MirrorInputHandler};
use super::renderer::WgpuMirrorRenderer;
use super::session_control::{query_protocol_video_aspect, MirrorWindowBackend};
use super::{notify_mirror_window_closed_backend, LatestFrameMailbox};
use crate::services::mirror::protocol::command_type;
use crate::services::mirror::window_ipc::KeyboardInput;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;
use tracing::warn;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER, WM_NCCALCSIZE,
    WM_NCHITTEST, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};

/// 首次打开跟随鼠标所在屏幕；旋转时保留窗口中心，并避开任务栏。
fn mirror_bounds(hwnd: Option<HWND>, aspect: f32) -> (i32, i32, u32, u32) {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut old = RECT::default();
    let mut cursor = POINT::default();
    unsafe {
        let monitor = if let Some(window) = hwnd {
            let _ = GetWindowRect(window, &mut old);
            MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST)
        } else {
            let _ = GetCursorPos(&mut cursor);
            MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return (0, 0, 360, 800);
        }
    }
    let area = info.rcWork;
    let width = (area.right - area.left).max(1) as u32;
    let height = (area.bottom - area.top).max(1) as u32;
    let (w, h) = compute_window_size_for_aspect(width, height, aspect, 1.6);
    let (w, h) = (w.min(width), h.min(height));
    let center = if old.right > old.left { old } else { area };
    let x = (center.left + center.right - w as i32) / 2;
    let y = (center.top + center.bottom - h as i32) / 2;
    (
        x.clamp(area.left, area.right - w as i32),
        y.clamp(area.top, area.bottom - h as i32),
        w,
        h,
    )
}

#[cfg(target_os = "windows")]
struct Win32WindowState {
    high_surrogate: Option<u16>,
    black_frame: bool,
    renderer: WgpuMirrorRenderer,
    input: MirrorInputHandler,
    alive: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn mirror_wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetWindowLongPtrW, PostMessageW, SetWindowPos, ShowWindow, GWLP_USERDATA,
        HTCAPTION, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SW_MINIMIZE, WM_CLOSE,
        WM_DESTROY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL,
        WM_NCLBUTTONDOWN, WM_RBUTTONDOWN, WM_SIZE,
    };

    // 创建时还没有渲染器，先让客户区覆盖整个窗口，保留自绘工具栏。
    if msg == WM_NCCALCSIZE {
        return LRESULT(0);
    }
    if msg == WM_NCHITTEST {
        use windows::Win32::UI::WindowsAndMessaging::{
            HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
            HTTOPRIGHT,
        };
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
            let x = lparam.0 as i16 as i32;
            let y = (lparam.0 >> 16) as i16 as i32;
            let left = x < rect.left + 5;
            let right = x >= rect.right - 5;
            let top = y < rect.top + 5;
            let bottom = y >= rect.bottom - 5;
            let hit = match (left, right, top, bottom) {
                (true, _, true, _) => HTTOPLEFT,
                (_, true, true, _) => HTTOPRIGHT,
                (true, _, _, true) => HTBOTTOMLEFT,
                (_, true, _, true) => HTBOTTOMRIGHT,
                (true, _, _, _) => HTLEFT,
                (_, true, _, _) => HTRIGHT,
                (_, _, true, _) => HTTOP,
                (_, _, _, true) => HTBOTTOM,
                _ => HTCLIENT,
            };
            return LRESULT(hit as isize);
        }
    }
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Win32WindowState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *state_ptr };

    let x = ((lparam.0 & 0xFFFF) as i16) as f32;
    let y = (((lparam.0 >> 16) & 0xFFFF) as i16) as f32;
    let win_w = state.renderer.surface_config.width as f32;
    let win_h = state.renderer.surface_config.height as f32;

    use windows::Win32::UI::WindowsAndMessaging::{
        LoadCursorW, SetCursor, HTCLIENT, IDC_ARROW, IDC_HAND, IDC_SIZEALL, WM_CHAR, WM_KEYDOWN,
        WM_KILLFOCUS, WM_SETCURSOR,
    };
    match msg {
        WM_SETCURSOR if lparam.0 as u16 == HTCLIENT as u16 => {
            let mut point = POINT::default();
            unsafe {
                if GetCursorPos(&mut point).is_err()
                    || !windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut point).as_bool()
                {
                    return LRESULT(0);
                }
                let (px, py) = (point.x as f32, point.y as f32);
                let rect = state.renderer.compute_video_rect();
                let hit = state.input.pointer_target(px, py, win_w, win_h, rect);
                let icon = match hit {
                    30 => IDC_SIZEALL,
                    0.. => IDC_HAND,
                    _ if px >= rect[0]
                        && px < rect[0] + rect[2]
                        && py >= rect[1]
                        && py < rect[1] + rect[3] =>
                    {
                        IDC_HAND
                    }
                    _ => IDC_ARROW,
                };
                if let Ok(cursor) = LoadCursorW(None, icon) {
                    SetCursor(Some(cursor));
                    return LRESULT(1);
                }
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            state.high_surrogate = None;
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CHAR => {
            if let Some(ch) = committed_char(&mut state.high_surrogate, wparam.0 as u16) {
                state
                    .input
                    .control
                    .send_keyboard(KeyboardInput::Text(ch.to_string()));
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == 0x7b {
                // F12 只响应首次按下，忽略系统自动重复。
                if lparam.0 & (1 << 30) == 0 {
                    state.input.control.wake_phone();
                }
                return LRESULT(0);
            }
            if let Some(code) = android_edit_key(wparam.0) {
                state.input.control.send_keyboard(KeyboardInput::Key(code));
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SIZE => {
            let nw = (lparam.0 & 0xFFFF) as u32;
            let nh = ((lparam.0 >> 16) & 0xFFFF) as u32;
            if nw > 0 && nh > 0 {
                state.renderer.resize(nw, nh);
                state.renderer.render_frame();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let rect = state.renderer.compute_video_rect();
            if state.input.on_pointer_move(x, y, win_w, win_h, rect) {
                state.renderer.hover_id = state.input.hover_id;
                state.renderer.render_frame();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDBLCLK => {
            let rect = state.renderer.compute_video_rect();
            if msg != WM_LBUTTONDOWN
                && state.black_frame
                && x >= rect[0]
                && x < rect[0] + rect[2]
                && y >= rect[1]
                && y < rect[1] + rect[3]
            {
                state.input.control.wake_phone();
                return LRESULT(0);
            }
            match state.input.on_left_down(x, y, win_w, win_h, rect) {
                ChromeAction::StartWindowDrag => unsafe {
                    let _ = ReleaseCapture();
                    let _ = PostMessageW(
                        Some(hwnd),
                        WM_NCLBUTTONDOWN,
                        WPARAM(HTCAPTION as usize),
                        LPARAM(0),
                    );
                },
                ChromeAction::Redraw => {
                    state.renderer.pressed_id = state.input.pressed_id;
                    state.renderer.render_frame();
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let rect = state.renderer.compute_video_rect();
            let act = state.input.on_left_up(x, y, win_w, win_h, rect);
            state.renderer.pressed_id = state.input.pressed_id;
            match act {
                ChromeAction::CloseWindow => {
                    state.alive.store(false, Ordering::Release);
                    state.stop_flag.store(true, Ordering::Release);
                }
                ChromeAction::MinimizeWindow => unsafe {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                },
                ChromeAction::TogglePin => unsafe {
                    state.renderer.is_pinned = !state.renderer.is_pinned;
                    let z_order = if state.renderer.is_pinned {
                        HWND_TOPMOST
                    } else {
                        HWND_NOTOPMOST
                    };
                    let _ = SetWindowPos(hwnd, Some(z_order), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                    state.renderer.render_frame();
                },
                ChromeAction::Redraw => {
                    state.renderer.render_frame();
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            state.input.control.send_android_command(command_type::BACK);
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            state.input.control.send_android_command(command_type::HOME);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            let rect = state.renderer.compute_video_rect();
            state.input.control.send_scroll_swipe(x, y, delta > 0, rect);
            LRESULT(0)
        }
        WM_CLOSE | WM_DESTROY => {
            state.alive.store(false, Ordering::Release);
            state.stop_flag.store(true, Ordering::Release);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(target_os = "windows")]
pub(super) fn run_platform_wgpu_window(
    source_ip: String,
    title: String,
    mailbox: Arc<LatestFrameMailbox>,
    alive: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    ready_tx: std::sync::mpsc::SyncSender<bool>,
    context: MirrorWindowBackend,
) {
    use raw_window_handle::{
        RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle,
    };
    use std::num::NonZeroIsize;
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, LoadImageW, PeekMessageW, RegisterClassW,
        SetWindowLongPtrW, ShowWindow, TranslateMessage, GWLP_USERDATA, HICON, IMAGE_ICON,
        LR_DEFAULTSIZE, LR_SHARED, MSG, PM_REMOVE, SW_SHOW, WINDOW_EX_STYLE, WNDCLASSW, WS_VISIBLE,
    };

    unsafe {
        let hinstance = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(_) => {
                let _ = ready_tx.send(false);
                return;
            }
        };

        // 从当前可执行文件内嵌资源序号 1 加载应用图标；携带 LR_SHARED 以便 Win32 自动派生小图标。
        let app_icon = LoadImageW(
            Some(hinstance.into()),
            PCWSTR(1 as *const u16),
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE | LR_SHARED,
        )
        .map(|handle| HICON(handle.0))
        .unwrap_or_default();

        let class_name: Vec<u16> = "XiaomiMirrorWgpuWindow\0".encode_utf16().collect();
        let wc = WNDCLASSW {
            style: windows::Win32::UI::WindowsAndMessaging::CS_DBLCLKS,
            lpfnWndProc: Some(mirror_wnd_proc),
            hIcon: app_icon,
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let initial_aspect =
            query_protocol_video_aspect(&context, &source_ip).unwrap_or(9.0 / 20.0);
        let (x, y, init_w, init_h) = mirror_bounds(None, initial_aspect);
        let title_wide: Vec<u16> = format!("{title}\0").encode_utf16().collect();
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title_wide.as_ptr()),
            WS_POPUP | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
            x,
            y,
            init_w as i32,
            init_h as i32,
            None,
            None,
            Some(hinstance.into()),
            None,
        ) {
            Ok(h) => h,
            Err(_) => {
                let _ = ready_tx.send(false);
                return;
            }
        };

        let _ = ShowWindow(hwnd, SW_SHOW);

        let Some(hwnd_nz) = NonZeroIsize::new(hwnd.0 as isize) else {
            let _ = DestroyWindow(hwnd);
            let _ = ready_tx.send(false);
            return;
        };
        let mut win_handle = Win32WindowHandle::new(hwnd_nz);
        win_handle.hinstance = NonZeroIsize::new(hinstance.0 as isize);

        let raw_display = RawDisplayHandle::Windows(WindowsDisplayHandle::new());
        let raw_window = RawWindowHandle::Win32(win_handle);

        let mut renderer = match WgpuMirrorRenderer::new(raw_display, raw_window, init_w, init_h) {
            Ok(r) => r,
            Err(err) => {
                warn!("Failed to initialize Windows wgpu mirror renderer: {err}");
                let _ = DestroyWindow(hwnd);
                let _ = ready_tx.send(false);
                return;
            }
        };

        renderer.source_ip = source_ip.clone();
        renderer.context = context.clone();
        renderer.video_aspect = initial_aspect;
        context.register_window_open(&source_ip, stop_flag.clone());
        let mut state = Box::new(Win32WindowState {
            high_surrogate: None,
            black_frame: false,
            renderer,
            input: MirrorInputHandler::new(source_ip.clone(), context.clone()),
            alive: alive.clone(),
            stop_flag: stop_flag.clone(),
        });
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (&mut *state as *mut Win32WindowState) as isize,
        );

        let _ = ready_tx.send(true);
        state.renderer.render_frame();

        let mut last_seq = 0u64;
        let mut last_window_aspect = initial_aspect;
        let mut msg = MSG::default();
        while alive.load(Ordering::Acquire) && !stop_flag.load(Ordering::Acquire) {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let mut needs_redraw = false;
            if state.input.tick_animation() {
                state.renderer.chrome_anim = state.input.chrome_anim;
                needs_redraw = true;
            }
            if let Some(frame) = mailbox.take_if_newer(&mut last_seq) {
                state.black_frame = looks_black(&frame.y_plane);
                state.renderer.stage_frame(frame);
                needs_redraw = true;
            } else {
                if let Some(proto_aspect) = query_protocol_video_aspect(&context, &source_ip) {
                    if !state.renderer.has_video
                        || (proto_aspect > 1.0) != (state.renderer.video_aspect > 1.0)
                    {
                        state.renderer.video_aspect = proto_aspect;
                    }
                }
                if state.renderer.poll_corner_radii_changed() {
                    needs_redraw = true;
                }
            }
            if (state.renderer.video_aspect - last_window_aspect).abs() > 0.06 {
                last_window_aspect = state.renderer.video_aspect;
                let (x, y, nw, nh) = mirror_bounds(Some(hwnd), last_window_aspect);
                // 由 WM_SIZE 统一同步客户区与渲染表面。
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    x,
                    y,
                    nw as i32,
                    nh as i32,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                needs_redraw = true;
            }
            if needs_redraw {
                state.renderer.render_frame();
            } else {
                mailbox.wait_for_newer(last_seq, Duration::from_millis(1));
            }
        }

        alive.store(false, Ordering::Release);
        stop_flag.store(true, Ordering::Release);
        notify_mirror_window_closed_backend(&context, &source_ip, &stop_flag);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(state);
        let _ = DestroyWindow(hwnd);
    }
}

/// 黑帧只是双击手势的判据，不代表设备已锁屏。限制采样量，避免每帧扫描整幅画面。
fn looks_black(luma: &[u8]) -> bool {
    !luma.is_empty()
        && luma
            .iter()
            .step_by((luma.len() / 2048).max(1))
            .all(|&y| y <= 20)
}

/// 仅转发窗口收到的已提交字符；控制字符由按键消息处理，避免回车等重复发送。
fn committed_char(pending: &mut Option<u16>, unit: u16) -> Option<char> {
    let high = pending.take();
    match unit {
        0xd800..=0xdbff => {
            *pending = Some(unit);
            None
        }
        0xdc00..=0xdfff => char::decode_utf16([high?, unit]).next()?.ok(),
        _ => char::from_u32(unit.into()).filter(|c| !c.is_control()),
    }
}

/// 将 Win32 编辑键和方向键映射为 Android KeyEvent 键码。
fn android_edit_key(vk: usize) -> Option<u32> {
    Some(match vk {
        0x08 => 67,
        0x09 => 61,
        0x0d => 66,
        0x1b => 111,
        0x23 => 123,
        0x24 => 122,
        0x25 => 21,
        0x26 => 19,
        0x27 => 22,
        0x28 => 20,
        0x2e => 112,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_gesture_requires_a_black_frame() {
        assert!(!looks_black(&[]));
        assert!(looks_black(&[16; 4096]));
        assert!(!looks_black(&[16, 16, 90, 16]));
    }

    #[test]
    fn windows_text_and_edit_keys_do_not_overlap() {
        let mut pending = None;
        let text: String = "中🙂a\r\t"
            .encode_utf16()
            .filter_map(|unit| committed_char(&mut pending, unit))
            .collect();
        assert_eq!(text, "中🙂a");
        assert_eq!(android_edit_key(13), Some(66));
        assert_eq!(android_edit_key(65), None);
    }
}
