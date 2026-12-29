#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use serde_json::json;
use storm_archivator_core::engine::codecs::{
    extract_archive, list_archive, pack_archive, resolve_vault_password_for_archive, test_archive,
};
use storm_archivator_core::engine::jobs::JobManager;
use storm_archivator_core::engine::scheduler::ResourceProfile;
use storm_archivator_core::engine::security::{
    filter_primary_split_volumes, strip_archive_extensions, unique_collision_safe_path,
};
use storm_archivator_core::engine::tools::run_live_benchmark;
use storm_archivator_core::engine::vrun::{RamStreamCache, VirtualRunManager};
use storm_archivator_core::engine::zip_fast::{NoopProgress, ProgressSink};
use storm_archivator_core::models::{
    clamp_rect_to_work_area, should_persist_normal_bounds, theme_bg_rgba, ExtractOptions,
    JobStatus, PackOptions, SnapMaxRect, UserEvent,
};
use storm_archivator_core::{storage, taskbar, tray, updater, web};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::WindowExtWindows;
use tao::window::{Icon, ResizeDirection, WindowBuilder};
use tokio::sync::broadcast;
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT,
    WAIT_ABANDONED, WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetStockObject, ScreenToClient, HBRUSH, NULL_BRUSH, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, ReleaseMutex, WaitForSingleObject,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, DragAcceptFiles, DragFinish, DragQueryFileW, RemoveWindowSubclass,
    SetCurrentProcessExplicitAppUserModelID, SetWindowSubclass, HDROP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
    EnumChildWindows, EnumWindows, GetClassNameW, GetClientRect, GetParent, GetWindowLongW,
    GetWindowRect, GetWindowTextW, IsIconic, IsWindow, IsZoomed, LoadCursorW, RegisterClassExW,
    SendMessageTimeoutW, SendMessageW, SetCursor, SetForegroundWindow, SetWindowLongW,
    SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW, GWL_STYLE, HTBOTTOM, HTBOTTOMLEFT,
    HTBOTTOMRIGHT, HTLEFT, HTMAXBUTTON, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_TOP,
    IDC_HAND, MSGFLT_ALLOW, SIZE_MAXIMIZED, SIZE_RESTORED, SMTO_ABORTIFHUNG, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_MAXIMIZE,
    SW_RESTORE, SW_SHOW, WM_ERASEBKGND, WM_MOVE, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK,
    WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_NCPAINT, WM_NULL,
    WM_PAINT, WM_SETCURSOR, WM_SIZE, WM_WINDOWPOSCHANGED, WNDCLASSEXW, WS_CAPTION, WS_CHILD,
    WS_CLIPSIBLINGS, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_THICKFRAME, WS_VISIBLE,
};
use wry::{DragDropEvent, WebContext, WebViewBuilder};

const ICON_PNG_BYTES: &[u8] = include_bytes!("../assets/icon_128.png");
const WM_COPYGLOBALDATA_MSG: u32 = 0x0049;
const WM_COPYDATA_MSG: u32 = 0x004A;
const WM_DROPFILES_MSG: u32 = 0x0233;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const MAIN_SUBCLASS_UID: usize = 0x5354_4F52;
const SNAP_OVERLAY_CLASS_NAME: &str = "STORM_SNAP_MAX_OVERLAY";

static SYNCING_WEBVIEW: AtomicBool = AtomicBool::new(false);
static SNAP_OVERLAY_CLASS_INIT: OnceLock<()> = OnceLock::new();
static SNAP_SUBCLASS_STATE: OnceLock<SnapSubclassState> = OnceLock::new();

struct SnapSubclassState {
    proxy: EventLoopProxy<UserEvent>,
    snap_rect: Mutex<SnapMaxRect>,
    snap_overlay_hwnd: AtomicIsize,
    snap_hovered: AtomicBool,
    snap_pressed: AtomicBool,
}

#[inline]
fn decode_lparam_screen_pt(lparam: LPARAM) -> POINT {
    POINT {
        x: (lparam as u32 & 0xFFFF) as i16 as i32,
        y: ((lparam as u32 >> 16) & 0xFFFF) as i16 as i32,
    }
}

fn emit_snap_visual_state(sc: &SnapSubclassState, state: &str) {
    let _ = sc.proxy.send_event(UserEvent::EvalJs(format!(
        "window.__stormSnapMaxState && window.__stormSnapMaxState('{state}');"
    )));
}

fn reset_snap_interaction(sc: &SnapSubclassState) {
    let was_h = sc.snap_hovered.swap(false, Ordering::Relaxed);
    let was_p = sc.snap_pressed.swap(false, Ordering::Relaxed);
    if was_h || was_p {
        emit_snap_visual_state(sc, "idle");
    }
}

unsafe fn is_screen_point_in_max_btn(root_hwnd: HWND, lparam: LPARAM) -> bool {
    let Some(sc) = SNAP_SUBCLASS_STATE.get() else {
        return false;
    };
    let rect = sc.snap_rect.lock().map(|g| *g).unwrap_or_default();
    if !rect.visible || rect.w <= 0 || rect.h <= 0 {
        return false;
    }
    let mut pt = decode_lparam_screen_pt(lparam);
    if ScreenToClient(root_hwnd, &mut pt) == 0 {
        return false;
    }
    rect.contains_client_point(pt.x, pt.y)
}

unsafe extern "system" fn snap_overlay_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let _ = BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            return 0;
        }
        WM_NCPAINT => return 0,
        WM_NCHITTEST => return HTMAXBUTTON as LRESULT,
        WM_SETCURSOR => {
            let cur = LoadCursorW(ptr::null_mut(), IDC_HAND);
            if !cur.is_null() {
                SetCursor(cur);
                return 1;
            }
        }
        WM_NCMOUSEMOVE => {
            if let Some(sc) = SNAP_SUBCLASS_STATE.get() {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_NONCLIENT | TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                if !sc.snap_hovered.swap(true, Ordering::Relaxed) {
                    emit_snap_visual_state(sc, "hover");
                }
            }
        }
        WM_NCMOUSELEAVE => {
            if let Some(sc) = SNAP_SUBCLASS_STATE.get() {
                reset_snap_interaction(sc);
            }
            return 0;
        }
        WM_NCLBUTTONDOWN => {
            if wparam == HTMAXBUTTON as usize {
                if let Some(sc) = SNAP_SUBCLASS_STATE.get() {
                    sc.snap_pressed.store(true, Ordering::Relaxed);
                    emit_snap_visual_state(sc, "active");
                }
                return 0;
            }
        }
        WM_NCLBUTTONUP => {
            if wparam == HTMAXBUTTON as usize {
                if let Some(sc) = SNAP_SUBCLASS_STATE.get() {
                    let was_pressed = sc.snap_pressed.swap(false, Ordering::Relaxed);
                    if was_pressed {
                        sc.snap_hovered.store(false, Ordering::Relaxed);
                        emit_snap_visual_state(sc, "idle");
                        let _ = sc.proxy.send_event(UserEvent::ToggleMaximize);
                    } else {
                        emit_snap_visual_state(sc, "hover");
                    }
                }
                return 0;
            }
        }
        WM_NCLBUTTONDBLCLK => {
            if wparam == HTMAXBUTTON as usize {
                if let Some(sc) = SNAP_SUBCLASS_STATE.get() {
                    reset_snap_interaction(sc);
                    let _ = sc.proxy.send_event(UserEvent::ToggleMaximize);
                }
                return 0;
            }
        }
        WM_NCDESTROY => {
            if let Some(sc) = SNAP_SUBCLASS_STATE.get() {
                let _ = sc.snap_overlay_hwnd.compare_exchange(
                    hwnd as isize,
                    0,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                );
            }
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn ensure_snap_overlay_class() {
    SNAP_OVERLAY_CLASS_INIT.get_or_init(|| unsafe {
        let class_w = to_wide(SNAP_OVERLAY_CLASS_NAME);
        let hinst = GetModuleHandleW(ptr::null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(snap_overlay_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_HAND),
            hbrBackground: GetStockObject(NULL_BRUSH) as HBRUSH,
            lpszMenuName: ptr::null(),
            lpszClassName: class_w.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        let _ = RegisterClassExW(&wc);
    });
}

fn sync_snap_overlay_hwnd(root_hwnd: isize, rect: SnapMaxRect) {
    let Some(sc) = SNAP_SUBCLASS_STATE.get() else {
        return;
    };
    let prev_rect = if let Ok(mut guard) = sc.snap_rect.lock() {
        let prev = *guard;
        *guard = rect;
        prev
    } else {
        SnapMaxRect::default()
    };

    let parent = root_hwnd as HWND;
    if parent.is_null() {
        return;
    }

    unsafe {
        let mut overlay = sc.snap_overlay_hwnd.load(Ordering::Relaxed) as HWND;
        if !overlay.is_null() && IsWindow(overlay) == 0 {
            sc.snap_overlay_hwnd.store(0, Ordering::Relaxed);
            overlay = ptr::null_mut();
        }

        if !rect.visible || rect.w <= 0 || rect.h <= 0 {
            if !overlay.is_null() {
                ShowWindow(overlay, SW_HIDE);
            }
            reset_snap_interaction(sc);
            return;
        }

        if overlay.is_null() {
            ensure_snap_overlay_class();
            let class_w = to_wide(SNAP_OVERLAY_CLASS_NAME);
            let hinst = GetModuleHandleW(ptr::null());
            overlay = CreateWindowExW(
                0,
                class_w.as_ptr(),
                ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                parent,
                ptr::null_mut(),
                hinst,
                ptr::null(),
            );
            if overlay.is_null() {
                return;
            }
            sc.snap_overlay_hwnd
                .store(overlay as isize, Ordering::Relaxed);
        }

        if (prev_rect.x - rect.x).abs() > 4 || (prev_rect.y - rect.y).abs() > 4 {
            reset_snap_interaction(sc);
        }

        SetWindowPos(
            overlay,
            HWND_TOP,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

fn raise_snap_overlay_top() {
    let Some(sc) = SNAP_SUBCLASS_STATE.get() else {
        return;
    };
    let visible = sc
        .snap_rect
        .lock()
        .map(|g| g.visible && g.w > 0 && g.h > 0)
        .unwrap_or(false);
    if !visible {
        return;
    }
    let overlay = sc.snap_overlay_hwnd.load(Ordering::Relaxed) as HWND;
    if overlay.is_null() {
        return;
    }
    unsafe {
        if IsWindow(overlay) != 0 {
            SetWindowPos(
                overlay,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

fn destroy_snap_overlay() {
    let Some(sc) = SNAP_SUBCLASS_STATE.get() else {
        return;
    };
    let overlay = sc.snap_overlay_hwnd.swap(0, Ordering::Relaxed) as HWND;
    if !overlay.is_null() {
        unsafe {
            if IsWindow(overlay) != 0 {
                let _ = DestroyWindow(overlay);
            }
        }
    }
}

#[link(name = "ole32")]
extern "system" {
    fn RevokeDragDrop(hwnd: HWND) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(
        process_handle: *mut core::ffi::c_void,
        desired_access: u32,
        token_handle: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn GetTokenInformation(
        token_handle: *mut core::ffi::c_void,
        token_information_class: u32,
        token_information: *mut core::ffi::c_void,
        token_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

fn is_process_elevated() -> bool {
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_ELEVATION_CLASS: u32 = 20;

    #[repr(C)]
    struct TokenElevation {
        token_is_elevated: u32,
    }

    let mut h_token: *mut core::ffi::c_void = ptr::null_mut();
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut h_token) };
    if ok == 0 || h_token.is_null() {
        return false;
    }
    let mut elev = TokenElevation { token_is_elevated: 0 };
    let mut ret_len: u32 = 0;
    let ok2 = unsafe {
        GetTokenInformation(
            h_token,
            TOKEN_ELEVATION_CLASS,
            &mut elev as *mut _ as *mut _,
            std::mem::size_of::<TokenElevation>() as u32,
            &mut ret_len,
        )
    };
    unsafe { CloseHandle(h_token) };
    ok2 != 0 && elev.token_is_elevated != 0
}

unsafe extern "system" fn elevated_child_dd_proc(child: HWND, _lp: LPARAM) -> BOOL {
    let _ = RevokeDragDrop(child);
    let _ = ChangeWindowMessageFilterEx(child, WM_COPYGLOBALDATA_MSG, MSGFLT_ALLOW, ptr::null_mut());
    let _ = ChangeWindowMessageFilterEx(child, WM_COPYDATA_MSG, MSGFLT_ALLOW, ptr::null_mut());
    let _ = ChangeWindowMessageFilterEx(child, WM_DROPFILES_MSG, MSGFLT_ALLOW, ptr::null_mut());
    1
}

fn apply_elevated_drop_bypass(hwnd: HWND) {
    unsafe {
        DragAcceptFiles(hwnd, 1);
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYGLOBALDATA_MSG, MSGFLT_ALLOW, ptr::null_mut());
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA_MSG, MSGFLT_ALLOW, ptr::null_mut());
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES_MSG, MSGFLT_ALLOW, ptr::null_mut());
        EnumChildWindows(hwnd, Some(elevated_child_dd_proc), 0);
    }
}

struct SubclassState {
    proxy: EventLoopProxy<UserEvent>,
}

unsafe extern "system" fn main_wnd_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    uid_subclass: usize,
    ref_data: usize,
) -> LRESULT {
    match msg {
        WM_DROPFILES_MSG => {
            let hdrop = wp as HDROP;
            let count = DragQueryFileW(hdrop, u32::MAX, ptr::null_mut(), 0);
            let mut paths = Vec::with_capacity(count as usize);
            for idx in 0..count {
                let len = DragQueryFileW(hdrop, idx, ptr::null_mut(), 0);
                if len > 0 {
                    let mut buf = vec![0u16; len as usize + 1];
                    let copied = DragQueryFileW(hdrop, idx, buf.as_mut_ptr(), len + 1);
                    if copied > 0 {
                        paths.push(String::from_utf16_lossy(&buf[..copied as usize]));
                    }
                }
            }
            DragFinish(hdrop);
            if !paths.is_empty() && ref_data != 0 {
                let state = &*(ref_data as *const SubclassState);
                let _ = state.proxy.send_event(UserEvent::FilesDropped(paths));
            }
            0
        }
        WM_NCHITTEST => {
            let mut rc: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd, &mut rc) != 0 {
                let sx = (lp & 0xFFFF) as i16 as i32;
                let sy = ((lp >> 16) & 0xFFFF) as i16 as i32;
                let dpi = GetDpiForWindow(hwnd);
                let scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };
                let zoomed = IsZoomed(hwnd) != 0;
                let border = (6.0 * scale).round() as i32;

                if !zoomed {
                    let on_left = sx >= rc.left && sx < rc.left + border;
                    let on_right = sx < rc.right && sx >= rc.right - border;
                    let on_top = sy >= rc.top && sy < rc.top + border;
                    let on_bottom = sy < rc.bottom && sy >= rc.bottom - border;
                    if on_top && on_left {
                        return HTTOPLEFT as LRESULT;
                    }
                    if on_top && on_right {
                        return HTTOPRIGHT as LRESULT;
                    }
                    if on_bottom && on_left {
                        return HTBOTTOMLEFT as LRESULT;
                    }
                    if on_bottom && on_right {
                        return HTBOTTOMRIGHT as LRESULT;
                    }
                    if on_left {
                        return HTLEFT as LRESULT;
                    }
                    if on_right {
                        return HTRIGHT as LRESULT;
                    }
                    if on_top {
                        return HTTOP as LRESULT;
                    }
                    if on_bottom {
                        return HTBOTTOM as LRESULT;
                    }
                }

                if is_screen_point_in_max_btn(hwnd, lp) {
                    return HTMAXBUTTON as LRESULT;
                }
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        WM_NCMOUSEMOVE => {
            if let Some(sc) = SNAP_SUBCLASS_STATE.get() {
                if wp == HTMAXBUTTON as usize {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_NONCLIENT | TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    if !sc.snap_hovered.swap(true, Ordering::Relaxed) {
                        emit_snap_visual_state(sc, "hover");
                    }
                } else if sc.snap_hovered.swap(false, Ordering::Relaxed) {
                    sc.snap_pressed.store(false, Ordering::Relaxed);
                    emit_snap_visual_state(sc, "idle");
                }
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        WM_NCMOUSELEAVE => {
            if let Some(sc) = SNAP_SUBCLASS_STATE.get() {
                reset_snap_interaction(sc);
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        WM_NCLBUTTONDOWN => {
            if (wp as u32) == HTMAXBUTTON {
                if let Some(sc) = SNAP_SUBCLASS_STATE.get() {
                    sc.snap_pressed.store(true, Ordering::Relaxed);
                    emit_snap_visual_state(sc, "active");
                }
                return 0;
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        WM_NCLBUTTONUP => {
            if (wp as u32) == HTMAXBUTTON {
                if let Some(sc) = SNAP_SUBCLASS_STATE.get() {
                    let was_pressed = sc.snap_pressed.swap(false, Ordering::Relaxed);
                    if was_pressed {
                        sc.snap_hovered.store(false, Ordering::Relaxed);
                        emit_snap_visual_state(sc, "idle");
                        let _ = sc.proxy.send_event(UserEvent::ToggleMaximize);
                    } else {
                        emit_snap_visual_state(sc, "hover");
                    }
                } else {
                    if IsZoomed(hwnd) != 0 {
                        ShowWindow(hwnd, SW_RESTORE);
                    } else {
                        ShowWindow(hwnd, SW_MAXIMIZE);
                    }
                    if ref_data != 0 {
                        let state = &*(ref_data as *const SubclassState);
                        let _ = state.proxy.send_event(UserEvent::SyncWindowLayout);
                    }
                }
                return 0;
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        WM_NCLBUTTONDBLCLK => {
            if (wp as u32) == HTMAXBUTTON {
                if let Some(sc) = SNAP_SUBCLASS_STATE.get() {
                    reset_snap_interaction(sc);
                    let _ = sc.proxy.send_event(UserEvent::ToggleMaximize);
                }
                return 0;
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        WM_SIZE | WM_WINDOWPOSCHANGED => {
            let res = DefSubclassProc(hwnd, msg, wp, lp);
            raise_snap_overlay_top();
            res
        }
        WM_NCDESTROY => {
            destroy_snap_overlay();
            let _ = RemoveWindowSubclass(hwnd, Some(main_wnd_subclass_proc), uid_subclass);
            if ref_data != 0 {
                drop(Box::from_raw(ref_data as *mut SubclassState));
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        _ => DefSubclassProc(hwnd, msg, wp, lp),
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn load_window_icon() -> Option<Icon> {
    let img = image::load_from_memory(ICON_PNG_BYTES).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).ok()
}

fn parse_resize_dir(s: &str) -> Option<ResizeDirection> {
    match s {
        "n" => Some(ResizeDirection::North),
        "s" => Some(ResizeDirection::South),
        "e" => Some(ResizeDirection::East),
        "w" => Some(ResizeDirection::West),
        "ne" => Some(ResizeDirection::NorthEast),
        "nw" => Some(ResizeDirection::NorthWest),
        "se" => Some(ResizeDirection::SouthEast),
        "sw" => Some(ResizeDirection::SouthWest),
        _ => None,
    }
}

fn js_escape_json(v: &serde_json::Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".to_string())
}

/// Handle pure headless CLI commands (used by benchmarks, tests, and shell scripts).
fn maybe_run_cli(args: &[String]) -> Option<i32> {
    if args.is_empty() {
        return None;
    }
    let cmd = args[0].as_str();
    match cmd {
        "--version" => {
            println!("{}", storm_archivator_core::version());
            Some(0)
        }
        "--register-shell" => {
            let mut s = storage::load_settings();
            let lang = storage::resolve_language(&s.language);
            let exts: Vec<String> = storm_archivator_core::engine::entropy::RECOMMENDED_EXTENSIONS
                .iter()
                .map(|x| x.to_string())
                .collect();
            let ctx_ok = storm_archivator_core::win_shell::set_context_menu(true, &lang).is_ok();
            let assoc_ok = storm_archivator_core::win_shell::apply_file_associations(&exts).is_ok();
            if ctx_ok {
                s.context_menu_enabled = true;
            }
            if assoc_ok {
                s.associated_extensions = exts;
            }
            let _ = storage::save_settings(&s);
            Some(if ctx_ok && assoc_ok { 0 } else { 1 })
        }
        "--unregister-shell" => {
            let mut s = storage::load_settings();
            let all_exts: Vec<String> = storm_archivator_core::engine::entropy::ALL_ASSOCIATED_EXTENSIONS
                .iter()
                .map(|x| x.to_string())
                .collect();
            let _ = storm_archivator_core::win_shell::set_context_menu(false, "en");
            let _ = storm_archivator_core::win_shell::clear_file_associations(&all_exts);
            s.context_menu_enabled = false;
            s.associated_extensions.clear();
            let _ = storage::save_settings(&s);
            Some(0)
        }
        "--cli-pack" => {
            // --cli-pack <format> <profile> <level> <output> <src1> [src2...]
            if args.len() < 6 {
                eprintln!("Usage: --cli-pack <fmt> <turbo|balanced|eco> <level> <output> <sources...>");
                return Some(2);
            }
            let fmt = args[1].clone();
            let prof = match args[2].to_ascii_lowercase().as_str() {
                "turbo" => ResourceProfile::Turbo,
                "eco" => ResourceProfile::Eco,
                _ => ResourceProfile::Balanced,
            };
            let level: u32 = args[3].parse().unwrap_or(3);
            let output_path = args[4].clone();
            let sources = args[5..].to_vec();
            let base_dir = if sources.len() == 1 && Path::new(&sources[0]).is_dir() {
                sources[0].clone()
            } else {
                String::new()
            };
            let opts = PackOptions {
                sources,
                output_path,
                format: fmt,
                level,
                method: String::new(),
                profile: prof,
                custom_threads: 0,
                ram_limit_mb: 512,
                smart_auto_store: true,
                password: String::new(),
                aes256: true,
                encrypt_headers: false,
                solid: true,
                split_mb: 0,
                comment: String::new(),
                excludes: Vec::new(),
                base_dir,
                delete_sources_after: false,
                verify_after_pack: false,
                sfx: false,
                separate_archives: false,
            };
            let t0 = std::time::Instant::now();
            match pack_archive(&opts, Arc::new(NoopProgress)) {
                Ok(sz) => {
                    println!(
                        "{{\"ok\":true,\"size\":{sz},\"ms\":{:.2}}}",
                        t0.elapsed().as_secs_f64() * 1000.0
                    );
                    Some(0)
                }
                Err(e) => {
                    eprintln!("PACK_ERR: {e}");
                    Some(1)
                }
            }
        }
        "--cli-extract" => {
            // --cli-extract <profile> <archive> <dest>
            if args.len() < 4 {
                eprintln!("Usage: --cli-extract <turbo|balanced|eco> <archive> <dest>");
                return Some(2);
            }
            let prof = match args[1].to_ascii_lowercase().as_str() {
                "turbo" => ResourceProfile::Turbo,
                "eco" => ResourceProfile::Eco,
                _ => ResourceProfile::Balanced,
            };
            let opts = ExtractOptions {
                archive_path: args[2].clone(),
                dest_dir: args[3].clone(),
                smart_extract: false,
                selected_entries: Vec::new(),
                password: String::new(),
                encoding: "auto".to_string(),
                overwrite: true,
                profile: prof,
                custom_threads: 0,
                ram_limit_mb: 512,
                preserve_timestamps: false,
                delete_archive_after: false,
            };
            let t0 = std::time::Instant::now();
            match extract_archive(&opts, Arc::new(NoopProgress)) {
                Ok((files, bytes)) => {
                    println!(
                        "{{\"ok\":true,\"files\":{files},\"bytes\":{bytes},\"ms\":{:.2}}}",
                        t0.elapsed().as_secs_f64() * 1000.0
                    );
                    Some(0)
                }
                Err(e) => {
                    eprintln!("EXTRACT_ERR: {e}");
                    Some(1)
                }
            }
        }
        "--cli-list" => {
            if args.len() < 2 {
                return Some(2);
            }
            match list_archive(Path::new(&args[1]), None, "") {
                Ok(info) => {
                    println!("{}", serde_json::to_string(&info).unwrap_or_default());
                    Some(0)
                }
                Err(e) => {
                    eprintln!("LIST_ERR: {e}");
                    Some(1)
                }
            }
        }
        "--cli-test" => {
            if args.len() < 2 {
                return Some(2);
            }
            match test_archive(Path::new(&args[1]), "", ResourceProfile::Turbo, Arc::new(NoopProgress)) {
                Ok((count, errs)) => {
                    println!("{}", json!({ "ok": errs.is_empty(), "checked": count, "errors": errs }));
                    Some(if errs.is_empty() { 0 } else { 1 })
                }
                Err(e) => {
                    eprintln!("TEST_ERR: {e}");
                    Some(1)
                }
            }
        }
        "--cli-bench" => {
            let include_ext = !args.iter().any(|a| a == "--no-external");
            match run_live_benchmark(include_ext) {
                Ok(rows) => {
                    println!("{}", serde_json::to_string_pretty(&rows).unwrap_or_default());
                    Some(0)
                }
                Err(e) => {
                    eprintln!("BENCH_ERR: {e}");
                    Some(1)
                }
            }
        }
        "--diag-export" => {
            let out_p = args
                .get(1)
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    storage::data_dir().join(format!(
                        "storm_archivator_diag_{}.zip",
                        chrono::Local::now().format("%Y%m%d_%H%M%S")
                    ))
                });
            match storage::export_diagnostics_bundle(&out_p) {
                Ok(p) => {
                    println!("{}", p.display());
                    Some(0)
                }
                Err(e) => {
                    eprintln!("DIAG_ERR: {e}");
                    Some(1)
                }
            }
        }
        "--startup-smoke-test" => Some(run_startup_smoke_test()),
        "--headless-server" => {
            let port: u16 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(18765);
            let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
            rt.block_on(async move {
                let settings = Arc::new(Mutex::new(storage::load_settings()));
                let (events_tx, _) = broadcast::channel::<String>(64);
                let jobs = JobManager::new(events_tx.clone());
                let http_client = updater::build_updater_http_client();
                let state = web::AppState {
                    settings,
                    jobs,
                    events_tx: events_tx.clone(),
                    token: "headless".to_string(),
                    on_event: None,
                    http_client,
                    last_update: Arc::new(Mutex::new(None)),
                    unlocked_passwords: Arc::new(Mutex::new(std::collections::HashMap::new())),
                    vrun: Arc::new(VirtualRunManager::new(Some(events_tx))),
                    stream_cache: Arc::new(RamStreamCache::new()),
                    headless: true,
                    bound_port: Arc::new(AtomicU16::new(0)),
                };
                let addr = web::start_server(state, port).await.expect("bind server");
                println!("HEADLESS_URL=http://{addr}/");
                loop {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                }
            });
            Some(0)
        }
        _ => None,
    }
}

fn expand_cli_paths(raw_args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::<String>::new();
    let mut push_unique = |p: String| {
        let trimmed = p.trim();
        if trimmed.is_empty() {
            return;
        }
        let key = trimmed.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(trimmed.to_string());
        }
    };
    let mut i = 0usize;
    while i < raw_args.len() {
        if raw_args[i] == "--paths-file" && i + 1 < raw_args.len() {
            let list_path = Path::new(&raw_args[i + 1]);
            if let Ok(content) = std::fs::read_to_string(list_path) {
                let content = content.strip_prefix('\u{feff}').unwrap_or(&content);
                for line in content.lines() {
                    push_unique(line.to_string());
                }
            }
            let _ = std::fs::remove_file(list_path);
            i += 2;
            continue;
        }
        push_unique(raw_args[i].clone());
        i += 1;
    }
    out
}

fn parse_cli_action(args: &[String]) -> Option<(String, Vec<String>)> {
    if args.is_empty() {
        return None;
    }
    match args[0].as_str() {
        "--extract-here" | "--extract-smart" | "--extract-to-folder" | "--extract-each"
        | "--extract-prompt" | "--test" | "--pack-zip" | "--pack-rar" | "--pack-7z"
        | "--pack-zst" | "--pack-dialog" => {
            Some((args[0].clone(), expand_cli_paths(&args[1..])))
        }
        "--paths-file" => {
            let paths = expand_cli_paths(args);
            if paths.is_empty() { None } else { Some(("--open".to_string(), paths)) }
        }
        other if Path::new(other).exists() => Some(("--open".to_string(), expand_cli_paths(args))),
        _ => None,
    }
}

fn is_coalesceable_shell_action(action: &str) -> bool {
    matches!(
        action,
        "--pack-zip"
            | "--pack-rar"
            | "--pack-7z"
            | "--pack-zst"
            | "--pack-dialog"
            | "--extract-here"
            | "--extract-smart"
            | "--extract-to-folder"
            | "--extract-each"
            | "--extract-prompt"
            | "--test"
    )
}

fn fnv1a_64_hex(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn normalize_parent_key(path: &str) -> String {
    let trimmed = path.trim_end_matches(|c| c == '\\' || c == '/');
    let p = if trimmed.ends_with(':') { Path::new(path) } else { Path::new(trimmed) };
    p.parent()
        .map(|d| d.to_string_lossy().trim_end_matches(|c| c == '\\' || c == '/').to_lowercase())
        .unwrap_or_default()
}

fn evict_stale_shell_batch_files(tmp_dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(tmp_dir) {
        for item in rd.filter_map(|e| e.ok()) {
            let name = item.file_name().to_string_lossy().to_string();
            if name.starts_with("storm_shell_batch_") {
                let stale = item
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|mt| mt.elapsed().ok())
                    .map(|age| age > Duration::from_secs(30))
                    .unwrap_or(false);
                if stale {
                    let _ = std::fs::remove_file(item.path());
                }
            }
        }
    }
}

/// Coalesce simultaneous single-file launches from Windows classic context menu
/// (where Explorer spawns one process per selected item) into a single multi-file batch.
fn coalesce_shell_invocation_with_timings(
    action: &str,
    paths: Vec<String>,
    idle_wait: Duration,
    max_wait: Duration,
) -> Option<Vec<String>> {
    if paths.len() != 1 || !is_coalesceable_shell_action(action) {
        return Some(paths);
    }
    if std::env::var_os("STORM_NO_SHELL_COALESCE").is_some() {
        return Some(paths);
    }

    let parent_key = normalize_parent_key(&paths[0]);
    let token = fnv1a_64_hex(&format!("{action}|{parent_key}"));
    let mutex_name = to_wide(&format!("Local\\STORM_SHELL_COALESCE_{token}"));
    let tmp_dir = std::env::temp_dir();
    evict_stale_shell_batch_files(&tmp_dir);
    let batch_file = tmp_dir.join(format!("storm_shell_batch_{token}.txt"));
    let open_file = tmp_dir.join(format!("storm_shell_batch_{token}.open"));

    let h_mutex = unsafe { CreateMutexW(ptr::null(), 0, mutex_name.as_ptr()) };
    if h_mutex.is_null() {
        return Some(paths);
    }

    struct MutexHandle(*mut core::ffi::c_void);
    impl Drop for MutexHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CloseHandle(self.0) };
            }
        }
    }
    let _mh = MutexHandle(h_mutex);

    struct LeaderBatchGuard {
        open_file: PathBuf,
        batch_file: PathBuf,
        active: bool,
    }
    impl Drop for LeaderBatchGuard {
        fn drop(&mut self) {
            if self.active {
                let _ = std::fs::remove_file(&self.open_file);
                let _ = std::fs::remove_file(&self.batch_file);
            }
        }
    }

    let acquire = || -> bool {
        let w = unsafe { WaitForSingleObject(h_mutex, 5000) };
        w == WAIT_OBJECT_0 || w == WAIT_ABANDONED
    };
    let release = || {
        unsafe { ReleaseMutex(h_mutex) };
    };

    if !acquire() {
        return Some(paths);
    }

    let gate_active = std::fs::metadata(&open_file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|mt| mt.elapsed().ok())
        .map(|age| age < Duration::from_secs(4))
        .unwrap_or(false);

    if gate_active {
        // Follower process: append our path to the leader's batch and exit silently.
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&batch_file) {
            use std::io::Write;
            let _ = writeln!(f, "{}", paths[0]);
            let _ = f.flush();
        }
        let _ = std::fs::write(&open_file, format!("{}", std::process::id()));
        release();
        return None;
    }

    // Leader process: initialize batch gate and wait briefly for sibling launches.
    let _leader_guard = LeaderBatchGuard {
        open_file: open_file.clone(),
        batch_file: batch_file.clone(),
        active: true,
    };
    let _ = std::fs::write(&batch_file, format!("{}\n", paths[0]));
    let _ = std::fs::write(&open_file, format!("{}", std::process::id()));
    let mut last_len = std::fs::metadata(&batch_file).map(|m| m.len()).unwrap_or(0);
    release();

    let start = std::time::Instant::now();
    let mut last_growth = std::time::Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(25));
        if acquire() {
            let cur_len = std::fs::metadata(&batch_file).map(|m| m.len()).unwrap_or(last_len);
            if cur_len > last_len {
                last_len = cur_len;
                last_growth = std::time::Instant::now();
            }
            let done = last_growth.elapsed() >= idle_wait || start.elapsed() >= max_wait;
            if done {
                let content = std::fs::read_to_string(&batch_file).unwrap_or_default();
                let _ = std::fs::remove_file(&open_file);
                let _ = std::fs::remove_file(&batch_file);
                release();
                let mut collected = Vec::new();
                let mut seen = std::collections::HashSet::<String>::new();
                for line in content.lines() {
                    let t = line.trim();
                    if !t.is_empty() && seen.insert(t.to_ascii_lowercase()) {
                        collected.push(t.to_string());
                    }
                }
                if collected.is_empty() {
                    return Some(paths);
                }
                return Some(collected);
            }
            release();
        } else if start.elapsed() >= max_wait {
            break;
        }
    }
    Some(paths)
}

fn coalesce_shell_invocation(action: &str, paths: Vec<String>) -> Option<Vec<String>> {
    coalesce_shell_invocation_with_timings(
        action,
        paths,
        Duration::from_millis(350),
        Duration::from_millis(2500),
    )
}

fn is_background_shell_action(action: &str) -> bool {
    matches!(
        action,
        "--pack-zip"
            | "--pack-rar"
            | "--pack-7z"
            | "--pack-zst"
            | "--extract-smart"
            | "--extract-here"
            | "--extract-to-folder"
            | "--extract-each"
            | "--extract-prompt"
            | "--test"
    )
}

fn fmt_size_short(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn notify_explorer_dir(dir: &Path) {
    use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_UPDATEDIR, SHCNF_PATHW};
    let w = to_wide(&dir.to_string_lossy());
    unsafe {
        SHChangeNotify(SHCNE_UPDATEDIR as i32, SHCNF_PATHW, w.as_ptr() as *const _, ptr::null());
    }
}

fn stem_for_shell_pack(first: &Path, count: usize) -> String {
    if count > 1 {
        if let Some(parent_name) = first
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return parent_name.to_string();
        }
    }
    if first.is_dir() {
        return first
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("archive")
            .to_string();
    }
    let fname = first.file_name().and_then(|n| n.to_str()).unwrap_or("archive");
    if !fname.contains('.') {
        return fname.to_string();
    }
    strip_archive_extensions(fname)
}

fn build_shell_pack_options(
    action: &str,
    paths: &[String],
    settings: &storm_archivator_core::models::AppSettings,
) -> Option<(PackOptions, PathBuf, String)> {
    if paths.is_empty() {
        return None;
    }
    let first = PathBuf::from(&paths[0]);
    let parent = first.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    let stem = stem_for_shell_pack(&first, paths.len());
    let fmt = match action {
        "--pack-rar" => "rar",
        "--pack-7z" => "7z",
        "--pack-zst" => "tar.zst",
        _ => "zip",
    };
    let mut out_name = format!("{stem}.{fmt}");
    let mut out_p = parent.join(&out_name);
    if out_p.exists() {
        for n in 2..=9999u32 {
            let cand_name = format!("{stem} ({n}).{fmt}");
            let cand_p = parent.join(&cand_name);
            if !cand_p.exists() {
                out_name = cand_name;
                out_p = cand_p;
                break;
            }
        }
    }
    let level = settings.default_level.clamp(1, 6);
    let opts = PackOptions {
        sources: paths.to_vec(),
        output_path: out_p.to_string_lossy().to_string(),
        format: fmt.to_string(),
        level,
        method: String::new(),
        profile: settings.resource_profile,
        custom_threads: settings.custom_threads,
        ram_limit_mb: settings.ram_limit_mb.max(256),
        smart_auto_store: settings.smart_auto_store,
        password: String::new(),
        aes256: settings.aes256_default,
        encrypt_headers: false,
        solid: fmt == "7z",
        split_mb: 0,
        comment: String::new(),
        excludes: Vec::new(),
        base_dir: parent.to_string_lossy().to_string(),
        delete_sources_after: false,
        verify_after_pack: false,
        sfx: false,
        separate_archives: false,
    };
    Some((opts, parent, out_name))
}

fn resolve_pw_from_settings_snapshot(
    path: &Path,
    settings: &mut storm_archivator_core::models::AppSettings,
) -> String {
    if let Some(m) = resolve_vault_password_for_archive(path, settings) {
        if let Some(entry) = settings.password_vault.iter_mut().find(|v| v.id == m.id) {
            entry.use_count = entry.use_count.saturating_add(1);
            entry.last_used_at = chrono::Utc::now().to_rfc3339();
            let _ = storage::save_settings(settings);
        }
        return m.password;
    }
    String::new()
}

/// Run Explorer context-menu shell verbs 100% silently in the background
/// (ZERO tao Window, ZERO WebView2, ZERO Axum HTTP server, ZERO focus steal).
fn run_cold_background_shell_action(action: &str, paths: &[PathBuf]) -> i32 {
    if paths.is_empty() {
        return 0;
    }
    let is_pack = matches!(action, "--pack-zip" | "--pack-rar" | "--pack-7z" | "--pack-zst");
    let work_paths = if is_pack {
        paths.to_vec()
    } else {
        filter_primary_split_volumes(paths)
    };
    if work_paths.is_empty() {
        return 0;
    }

    let prompt_dir = if action == "--extract-prompt" {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        match rfd::FileDialog::new().pick_folder() {
            Some(folder) => Some(folder),
            None => return 0,
        }
    } else {
        None
    };

    let mut settings = storage::load_settings();
    let lang = storage::resolve_language(&settings.language);
    let cancelled = Arc::new(AtomicBool::new(false));
    let paused = Arc::new((Mutex::new(false), Condvar::new()));

    let cancel_cb = cancelled.clone();
    let paused_cb = paused.clone();
    let tray = tray::spawn_tray(&settings.theme, &settings.accent, &lang, move |act| match act {
        tray::TrayAction::PauseAll => {
            if let Ok(mut g) = paused_cb.0.lock() {
                *g = true;
            }
        }
        tray::TrayAction::ResumeAll => {
            if let Ok(mut g) = paused_cb.0.lock() {
                *g = false;
                paused_cb.1.notify_all();
            }
        }
        tray::TrayAction::Exit | tray::TrayAction::SystemShutdown => {
            cancel_cb.store(true, Ordering::Relaxed);
            if let Ok(mut g) = paused_cb.0.lock() {
                *g = false;
                paused_cb.1.notify_all();
            }
        }
        _ => {}
    });

    struct BgTrayProgress {
        tray_ref: Arc<tray::TrayHandle>,
        active_name: Mutex<String>,
        last_tooltip: Mutex<String>,
        last_pct: AtomicU64,
        cancelled: Arc<AtomicBool>,
        paused: Arc<(Mutex<bool>, Condvar)>,
    }
    impl BgTrayProgress {
        fn set_item(&self, name: &str) {
            self.last_pct.store(u64::MAX, Ordering::Relaxed);
            if let Ok(mut n) = self.active_name.lock() {
                *n = name.to_string();
            }
            self.emit_tooltip_if_changed(0);
        }

        fn emit_tooltip_if_changed(&self, pct: u64) {
            let name = self.active_name.lock().map(|g| g.clone()).unwrap_or_default();
            let next_tip = if name.is_empty() {
                "STORM ARCHIVATOR".to_string()
            } else {
                format!("STORM ARCHIVATOR - {name} ({pct}%)")
            };
            if let Ok(mut last) = self.last_tooltip.lock() {
                if *last != next_tip {
                    *last = next_tip.clone();
                    self.tray_ref.update_tooltip(&next_tip);
                }
            }
        }
    }
    impl ProgressSink for BgTrayProgress {
        fn on_progress(&self, bd: u64, bt: u64, _fd: usize, _ft: usize, _cur: &str) {
            if bt > 0 {
                let pct = ((bd as f64 / bt as f64) * 100.0).clamp(0.0, 100.0) as u64;
                let prev = self.last_pct.load(Ordering::Relaxed);
                if prev == u64::MAX || pct >= prev + 5 || pct == 100 {
                    self.last_pct.store(pct, Ordering::Relaxed);
                    self.emit_tooltip_if_changed(pct);
                }
            }
        }
        fn on_output_bytes(&self, _ob: u64) {}
        fn check_control(&self) -> bool {
            if self.cancelled.load(Ordering::Relaxed) {
                return false;
            }
            if let Ok(mut g) = self.paused.0.lock() {
                while *g && !self.cancelled.load(Ordering::Relaxed) {
                    g = self.paused.1.wait(g).unwrap_or_else(|e| e.into_inner());
                }
            }
            !self.cancelled.load(Ordering::Relaxed)
        }
    }

    let tray_arc = Arc::new(tray);
    let sink = Arc::new(BgTrayProgress {
        tray_ref: tray_arc.clone(),
        active_name: Mutex::new(String::new()),
        last_tooltip: Mutex::new(String::new()),
        last_pct: AtomicU64::new(u64::MAX),
        cancelled: cancelled.clone(),
        paused: paused.clone(),
    });

    let t0 = std::time::Instant::now();
    let (code, balloon_body) = if is_pack {
        let str_paths: Vec<String> = work_paths
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        let Some((opts, parent, out_name)) = build_shell_pack_options(action, &str_paths, &settings) else {
            tray_arc.destroy();
            return 0;
        };
        sink.set_item(&out_name);
        let res = pack_archive(&opts, sink.clone());
        let elapsed_s = t0.elapsed().as_secs_f64();
        notify_explorer_dir(&parent);
        match res {
            Ok(out_sz) => {
                let body = if lang == "ru" {
                    format!("{out_name} - готово ({}, {:.2} с)", fmt_size_short(out_sz), elapsed_s)
                } else {
                    format!("{out_name} - done ({}, {:.2} s)", fmt_size_short(out_sz), elapsed_s)
                };
                (0, body)
            }
            Err(e) => (1, format!("{out_name}: {e}")),
        }
    } else if action == "--test" {
        let mut passed = 0usize;
        let mut failed = 0usize;
        let mut first_err = String::new();
        for arch in &work_paths {
            if cancelled.load(Ordering::Relaxed) {
                break;
            }
            let name = arch.file_name().and_then(|n| n.to_str()).unwrap_or("archive").to_string();
            sink.set_item(&name);
            let pw = resolve_pw_from_settings_snapshot(arch, &mut settings);
            match test_archive(arch, &pw, settings.resource_profile, sink.clone()) {
                Ok((_, errs)) if errs.is_empty() => passed += 1,
                Ok((_, errs)) => {
                    failed += 1;
                    if first_err.is_empty() {
                        first_err = format!("{name}: {}", errs.join("; "));
                    }
                }
                Err(e) => {
                    failed += 1;
                    if first_err.is_empty() {
                        first_err = format!("{name}: {e}");
                    }
                }
            }
        }
        let elapsed_s = t0.elapsed().as_secs_f64();
        if cancelled.load(Ordering::Relaxed) {
            (1, if lang == "ru" { "Проверка отменена".to_string() } else { "Test cancelled".to_string() })
        } else if failed == 0 {
            let body = if lang == "ru" {
                format!("Проверено: {passed} ОК ({elapsed_s:.2} с)")
            } else {
                format!("Tested: {passed} OK ({elapsed_s:.2} s)")
            };
            (0, body)
        } else {
            let body = if lang == "ru" {
                format!("Проверка: {passed} ОК, {failed} с ошибками ({first_err})")
            } else {
                format!("Tested: {passed} OK, {failed} failed ({first_err})")
            };
            (1, body)
        }
    } else {
        let mut ok_count = 0usize;
        let mut total_files = 0usize;
        let mut total_bytes = 0u64;
        let mut err_count = 0usize;
        let mut first_err = String::new();
        let mut touched_dirs = Vec::<PathBuf>::new();

        for arch in &work_paths {
            if cancelled.load(Ordering::Relaxed) {
                break;
            }
            let name = arch.file_name().and_then(|n| n.to_str()).unwrap_or("archive").to_string();
            sink.set_item(&name);
            let parent = arch.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
            let stem = strip_archive_extensions(&name);
            let (dest_dir, smart_extract, overwrite) = match action {
                "--extract-smart" => (parent.clone(), true, false),
                "--extract-each" | "--extract-to-folder" => {
                    (unique_collision_safe_path(&parent.join(&stem)), false, false)
                }
                "--extract-here" => (parent.clone(), false, true),
                "--extract-prompt" => (
                    prompt_dir.clone().unwrap_or_else(|| parent.clone()),
                    true,
                    false,
                ),
                _ => (parent.clone(), true, false),
            };
            let notify_dir = if action == "--extract-prompt" {
                dest_dir.clone()
            } else {
                parent.clone()
            };
            if !touched_dirs.contains(&notify_dir) {
                touched_dirs.push(notify_dir);
            }

            let pw = resolve_pw_from_settings_snapshot(arch, &mut settings);
            let opts = ExtractOptions {
                archive_path: arch.to_string_lossy().to_string(),
                dest_dir: dest_dir.to_string_lossy().to_string(),
                smart_extract,
                selected_entries: Vec::new(),
                password: pw,
                encoding: "auto".to_string(),
                overwrite,
                profile: settings.resource_profile,
                custom_threads: settings.custom_threads,
                ram_limit_mb: settings.ram_limit_mb.max(256),
                preserve_timestamps: true,
                delete_archive_after: false,
            };
            match extract_archive(&opts, sink.clone()) {
                Ok((files, bytes)) => {
                    ok_count += 1;
                    total_files = total_files.saturating_add(files);
                    total_bytes = total_bytes.saturating_add(bytes);
                }
                Err(e) => {
                    err_count += 1;
                    if first_err.is_empty() {
                        first_err = format!("{name}: {e}");
                    }
                }
            }
        }
        for dir in &touched_dirs {
            notify_explorer_dir(dir);
        }
        let elapsed_s = t0.elapsed().as_secs_f64();
        if cancelled.load(Ordering::Relaxed) {
            (1, if lang == "ru" { "Распаковка отменена".to_string() } else { "Extraction cancelled".to_string() })
        } else if err_count == 0 {
            let body = if lang == "ru" {
                format!(
                    "Распаковано: {ok_count} арх. ({total_files} файл., {}, {elapsed_s:.2} с)",
                    fmt_size_short(total_bytes)
                )
            } else {
                format!(
                    "Extracted: {ok_count} archive(s) ({total_files} files, {}, {elapsed_s:.2} s)",
                    fmt_size_short(total_bytes)
                )
            };
            (0, body)
        } else {
            let body = if lang == "ru" {
                format!("Распаковано: {ok_count}, ошибок: {err_count} ({first_err})")
            } else {
                format!("Extracted: {ok_count}, failed: {err_count} ({first_err})")
            };
            (1, body)
        }
    };

    tray_arc.show_balloon("STORM ARCHIVATOR", &balloon_body);
    for _ in 0..35 {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    tray_arc.destroy();
    code
}

fn forward_to_existing_instance(action: Option<&(String, Vec<String>)>) -> bool {
    if std::env::var_os("STORM_BYPASS_SINGLE_INSTANCE").is_some() {
        return false;
    }
    let is_bg = action.map(|(a, _)| is_background_shell_action(a)).unwrap_or(false);
    unsafe {
        let name = to_wide("Local\\STORM_ARCHIVATOR_SINGLE_INSTANCE_V1");
        let h_mutex = CreateMutexW(ptr::null(), 1, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if !h_mutex.is_null() {
                CloseHandle(h_mutex);
            }
            // Wait briefly if the primary instance is still completing startup and writing runtime_endpoint.json
            let mut ep = storage::read_runtime_endpoint_full();
            for _ in 0..8 {
                if ep.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
                ep = storage::read_runtime_endpoint_full();
            }
            let saved_hwnd = ep.as_ref().map(|(_, _, h)| *h).unwrap_or(0);
            if let Some((port, tok, _)) = ep {
                if let Some((act, paths)) = action {
                    if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                        if let Ok(c) = reqwest::Client::builder().timeout(Duration::from_secs(2)).build() {
                            let url = format!("http://127.0.0.1:{port}/api/cli-action");
                            let _ = rt.block_on(async {
                                c.post(&url)
                                    .header("X-Storm-Token", &tok)
                                    .json(&json!({ "action": act, "paths": paths }))
                                    .send()
                                    .await
                            });
                        }
                    }
                }
            }
            if is_bg {
                // Background shell pack: NEVER pop up or steal focus from Windows Explorer!
                return true;
            }
            if saved_hwnd != 0 {
                let h = saved_hwnd as HWND;
                if windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(h) != 0 {
                    if IsIconic(h) != 0 {
                        ShowWindow(h, SW_RESTORE);
                    } else {
                        ShowWindow(h, SW_SHOW);
                    }
                    SetForegroundWindow(h);
                    return true;
                }
            }
            unsafe extern "system" fn enum_proc(hwnd: HWND, _lp: LPARAM) -> BOOL {
                let mut buf = [0u16; 128];
                let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
                if len > 0 {
                    let title = String::from_utf16_lossy(&buf[..len as usize]);
                    if title.starts_with("STORM ARCHIVATOR")
                        && !title.ends_with("Tray")
                        && !title.ends_with("Menu")
                    {
                        if IsIconic(hwnd) != 0 {
                            ShowWindow(hwnd, SW_RESTORE);
                        } else {
                            ShowWindow(hwnd, SW_SHOW);
                        }
                        SetForegroundWindow(hwnd);
                        return 0;
                    }
                }
                1
            }
            EnumWindows(Some(enum_proc), 0);
            return true;
        }
        if is_bg && !h_mutex.is_null() {
            // Cold-start background pack must NOT hold the GUI single-instance mutex!
            CloseHandle(h_mutex);
        }
    }
    false
}

fn resolve_pw_from_settings(
    path: &Path,
    settings: &Arc<Mutex<storm_archivator_core::models::AppSettings>>,
) -> String {
    let snapshot = settings.lock().map(|s| s.clone()).unwrap_or_default();
    if let Some(m) = resolve_vault_password_for_archive(path, &snapshot) {
        if let Ok(mut s) = settings.lock() {
            if let Some(entry) = s.password_vault.iter_mut().find(|v| v.id == m.id) {
                entry.use_count = entry.use_count.saturating_add(1);
                entry.last_used_at = chrono::Utc::now().to_rfc3339();
                let _ = storage::save_settings(&s);
            }
        }
        return m.password;
    }
    String::new()
}

fn watch_warm_background_jobs(
    jobs: JobManager,
    job_ids: Vec<String>,
    notify_dirs: Vec<PathBuf>,
    lang: String,
    kind_label: &'static str,
    send_ev: Arc<dyn Fn(UserEvent) + Send + Sync>,
) {
    if job_ids.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let snap = jobs.snapshot();
            let mut active = false;
            let mut ok_cnt = 0usize;
            let mut fail_cnt = 0usize;
            let mut total_bytes = 0u64;
            let mut total_ms = 0u64;
            let mut first_err = String::new();
            for jid in &job_ids {
                if let Some(j) = snap.iter().find(|x| &x.id == jid) {
                    match j.status {
                        JobStatus::Queued | JobStatus::Running | JobStatus::Paused => {
                            active = true;
                        }
                        JobStatus::Completed => {
                            ok_cnt += 1;
                            total_bytes = total_bytes.saturating_add(j.output_size.max(j.bytes_done));
                            total_ms = total_ms.max(j.elapsed_ms);
                        }
                        JobStatus::Failed => {
                            fail_cnt += 1;
                            if first_err.is_empty() {
                                first_err = format!("{}: {}", j.title, j.error);
                            }
                        }
                        JobStatus::Cancelled => {}
                    }
                }
            }
            if !active {
                for dir in &notify_dirs {
                    notify_explorer_dir(dir);
                }
                if ok_cnt + fail_cnt > 0 {
                    let secs = total_ms as f64 / 1000.0;
                    let body = if fail_cnt == 0 {
                        if lang == "ru" {
                            format!("{kind_label}: {ok_cnt} готово ({}, {secs:.2} с)", fmt_size_short(total_bytes))
                        } else {
                            format!("{kind_label}: {ok_cnt} done ({}, {secs:.2} s)", fmt_size_short(total_bytes))
                        }
                    } else if lang == "ru" {
                        format!("{kind_label}: {ok_cnt} ОК, {fail_cnt} с ошибкой ({first_err})")
                    } else {
                        format!("{kind_label}: {ok_cnt} OK, {fail_cnt} failed ({first_err})")
                    };
                    send_ev(UserEvent::TrayBalloon("STORM ARCHIVATOR".to_string(), body));
                }
                break;
            }
        }
    });
}

fn dispatch_shell_action(action: &str, paths: &[String], jobs: &JobManager, settings: &Arc<Mutex<storm_archivator_core::models::AppSettings>>, send_ev: impl Fn(UserEvent) + Send + Sync + 'static) {
    let send_arc: Arc<dyn Fn(UserEvent) + Send + Sync> = Arc::new(send_ev);
    let eval_tx = |js: String| send_arc(UserEvent::EvalJs(js));
    if paths.is_empty() {
        return;
    }
    let profile = settings.lock().map(|s| s.resource_profile).unwrap_or(ResourceProfile::Balanced);
    let ram_limit = settings.lock().map(|s| s.ram_limit_mb.max(256)).unwrap_or(256);
    let custom_threads = settings.lock().map(|s| s.custom_threads).unwrap_or(0);
    let lang = settings
        .lock()
        .map(|s| storage::resolve_language(&s.language))
        .unwrap_or_else(|_| "en".to_string());

    match action {
        "--open" => {
            if paths.len() > 1 {
                if let Ok(mut s) = settings.lock() {
                    for p in paths[1..].iter().rev() {
                        storage::push_recent(&mut s, Path::new(p));
                    }
                    let _ = storage::save_settings(&s);
                }
                eval_tx(format!(
                    "if (window.__stormOpenArchives) {{ window.__stormOpenArchives({}); }} else if (window.__stormOpenArchive) {{ window.__stormOpenArchive({}); }}",
                    js_escape_json(&json!(paths)),
                    js_escape_json(&json!(paths[0]))
                ));
            } else {
                eval_tx(format!("window.__stormOpenArchive && window.__stormOpenArchive({})", js_escape_json(&json!(paths[0]))));
            }
        }
        "--extract-smart" | "--extract-here" | "--extract-to-folder" | "--extract-each" => {
            let path_bufs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            let filtered = filter_primary_split_volumes(&path_bufs);
            let mut job_ids = Vec::new();
            let mut notify_dirs = Vec::new();

            for p in filtered {
                let parent = p.parent().map(|x| x.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
                if !notify_dirs.contains(&parent) {
                    notify_dirs.push(parent.clone());
                }
                let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("archive");
                let stem = strip_archive_extensions(fname);
                let (dest_dir, smart_extract, overwrite) = match action {
                    "--extract-smart" => (parent.clone(), true, false),
                    "--extract-each" | "--extract-to-folder" => {
                        (unique_collision_safe_path(&parent.join(&stem)), false, false)
                    }
                    _ => (parent.clone(), false, true),
                };
                let pw = resolve_pw_from_settings(&p, settings);
                let jid = jobs.spawn_extract(ExtractOptions {
                    archive_path: p.to_string_lossy().to_string(),
                    dest_dir: dest_dir.to_string_lossy().to_string(),
                    smart_extract,
                    selected_entries: Vec::new(),
                    password: pw,
                    encoding: "auto".to_string(),
                    overwrite,
                    profile,
                    custom_threads,
                    ram_limit_mb: ram_limit,
                    preserve_timestamps: true,
                    delete_archive_after: false,
                });
                job_ids.push(jid);
            }
            let label = if lang == "ru" { "Распаковка" } else { "Extraction" };
            watch_warm_background_jobs(jobs.clone(), job_ids, notify_dirs, lang, label, send_arc);
        }
        "--extract-prompt" => {
            let path_bufs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            let filtered = filter_primary_split_volumes(&path_bufs);
            let jobs_c = jobs.clone();
            let settings_c = settings.clone();
            let send_c = send_arc.clone();
            std::thread::spawn(move || {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    let dest = folder.to_string_lossy().to_string();
                    let mut job_ids = Vec::new();
                    for p in filtered {
                        let pw = resolve_pw_from_settings(&p, &settings_c);
                        let jid = jobs_c.spawn_extract(ExtractOptions {
                            archive_path: p.to_string_lossy().to_string(),
                            dest_dir: dest.clone(),
                            smart_extract: true,
                            selected_entries: Vec::new(),
                            password: pw,
                            encoding: "auto".to_string(),
                            overwrite: false,
                            profile,
                            custom_threads,
                            ram_limit_mb: ram_limit,
                            preserve_timestamps: true,
                            delete_archive_after: false,
                        });
                        job_ids.push(jid);
                    }
                    let label = if lang == "ru" { "Распаковка" } else { "Extraction" };
                    watch_warm_background_jobs(jobs_c, job_ids, vec![folder], lang, label, send_c);
                }
            });
        }
        "--test" => {
            let path_bufs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            let filtered = filter_primary_split_volumes(&path_bufs);
            let mut job_ids = Vec::new();
            for p in filtered {
                let pw = resolve_pw_from_settings(&p, settings);
                let jid = jobs.spawn_test(p.to_string_lossy().to_string(), pw, profile);
                job_ids.push(jid);
            }
            let label = if lang == "ru" { "Проверка" } else { "Test" };
            watch_warm_background_jobs(jobs.clone(), job_ids, Vec::new(), lang, label, send_arc);
        }
        "--pack-dialog" => {
            eval_tx(format!(
                "window.__stormSwitchView && window.__stormSwitchView('pack'); window.__stormAddPackSources && window.__stormAddPackSources({})",
                js_escape_json(&json!(paths))
            ));
        }
        "--pack-zip" | "--pack-rar" | "--pack-7z" | "--pack-zst" => {
            let snap = settings.lock().map(|s| s.clone()).unwrap_or_default();
            if let Some((opts, parent, out_name)) = build_shell_pack_options(action, paths, &snap) {
                let job_id = jobs.spawn_pack(opts);
                let jobs_w = jobs.clone();
                let send_c = send_arc.clone();
                std::thread::spawn(move || {
                    loop {
                        std::thread::sleep(Duration::from_millis(250));
                        let done_snap = jobs_w.snapshot().into_iter().find(|j| j.id == job_id);
                        if let Some(j) = done_snap {
                            match j.status {
                                JobStatus::Completed => {
                                    notify_explorer_dir(&parent);
                                    let secs = j.elapsed_ms as f64 / 1000.0;
                                    let body = if lang == "ru" {
                                        format!("{out_name} - готово ({}, {:.2} с)", fmt_size_short(j.output_size), secs)
                                    } else {
                                        format!("{out_name} - done ({}, {:.2} s)", fmt_size_short(j.output_size), secs)
                                    };
                                    send_c(UserEvent::TrayBalloon("STORM ARCHIVATOR".to_string(), body));
                                    break;
                                }
                                JobStatus::Failed => {
                                    send_c(UserEvent::TrayBalloon("STORM ARCHIVATOR".to_string(), format!("{out_name}: {}", j.error)));
                                    break;
                                }
                                JobStatus::Cancelled => break,
                                _ => {}
                            }
                        } else {
                            break;
                        }
                    }
                });
            }
            // Silent background execution: do NOT force-switch views or show window!
        }
        _ => {}
    }
}

fn is_rect_visible_on_any_monitor(x: i32, y: i32, w: i32, h: i32) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONULL};
    let rc = RECT {
        left: x,
        top: y,
        right: x.saturating_add(w.max(200)),
        bottom: y.saturating_add(h.max(200)),
    };
    unsafe { !MonitorFromRect(&rc, MONITOR_DEFAULTTONULL).is_null() }
}

unsafe fn resolve_work_area_for_rect(rc: RECT) -> RECT {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let mon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        rcWork: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        dwFlags: 0,
    };
    if !mon.is_null() && GetMonitorInfoW(mon, &mut mi) != 0 {
        mi.rcWork
    } else {
        RECT { left: 0, top: 0, right: 1920, bottom: 1032 }
    }
}

struct WebViewChildSync {
    parent: HWND,
    w: i32,
    h: i32,
}

unsafe extern "system" fn sync_wry_webview_child_proc(child: HWND, lp: LPARAM) -> BOOL {
    let info = &*(lp as *const WebViewChildSync);
    if GetParent(child) == info.parent {
        let mut cls = [0u16; 64];
        let len = GetClassNameW(child, cls.as_mut_ptr(), cls.len() as i32);
        if len > 0 {
            let name = String::from_utf16_lossy(&cls[..len as usize]);
            if name == "WRY_WEBVIEW" {
                let _ = SetWindowPos(
                    child,
                    ptr::null_mut(),
                    0,
                    0,
                    info.w,
                    info.h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }
    1
}

unsafe fn sync_wry_webview_child_only(hwnd: HWND) {
    if SYNCING_WEBVIEW.load(Ordering::Acquire) || IsIconic(hwnd) != 0 {
        return;
    }
    let mut cr: RECT = std::mem::zeroed();
    if GetClientRect(hwnd, &mut cr) != 0 {
        let cw = cr.right - cr.left;
        let ch = cr.bottom - cr.top;
        if cw > 0 && ch > 0 {
            let sync_info = WebViewChildSync { parent: hwnd, w: cw, h: ch };
            EnumChildWindows(
                hwnd,
                Some(sync_wry_webview_child_proc),
                &sync_info as *const WebViewChildSync as LPARAM,
            );
            raise_snap_overlay_top();
        }
    }
}

unsafe fn sync_webview_to_client_rect(hwnd: HWND) {
    if SYNCING_WEBVIEW.swap(true, Ordering::AcqRel) {
        return;
    }
    struct SyncGuard;
    impl Drop for SyncGuard {
        fn drop(&mut self) {
            SYNCING_WEBVIEW.store(false, Ordering::Release);
        }
    }
    let _guard = SyncGuard;

    let style = GetWindowLongW(hwnd, GWL_STYLE);
    let needed = (WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_CAPTION) as i32;
    if (style & needed) != needed {
        SetWindowLongW(hwnd, GWL_STYLE, style | needed);
    }
    let _ = SetWindowPos(
        hwnd,
        ptr::null_mut(),
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
    );
    if IsIconic(hwnd) != 0 {
        return;
    }
    let mut cr: RECT = std::mem::zeroed();
    if GetClientRect(hwnd, &mut cr) != 0 {
        let cw = cr.right - cr.left;
        let ch = cr.bottom - cr.top;
        if cw > 0 && ch > 0 {
            let size_wp = if IsZoomed(hwnd) != 0 {
                SIZE_MAXIMIZED as WPARAM
            } else {
                SIZE_RESTORED as WPARAM
            };
            let lparam = (((ch as usize & 0xFFFF) << 16) | (cw as usize & 0xFFFF)) as LPARAM;
            let _ = SendMessageW(hwnd, WM_SIZE, size_wp, lparam);
            let _ = SendMessageW(hwnd, WM_MOVE, 0, 0);
            let sync_info = WebViewChildSync { parent: hwnd, w: cw, h: ch };
            EnumChildWindows(
                hwnd,
                Some(sync_wry_webview_child_proc),
                &sync_info as *const WebViewChildSync as LPARAM,
            );
            raise_snap_overlay_top();
        }
    }
}

fn capture_placement_into_settings(
    window: &tao::window::Window,
    settings: &Arc<Mutex<storm_archivator_core::models::AppSettings>>,
    startup_instant: std::time::Instant,
) -> Option<storm_archivator_core::models::AppSettings> {
    if startup_instant.elapsed() < Duration::from_millis(600) {
        return None;
    }
    if !window.is_visible() || window.is_minimized() || window.fullscreen().is_some() {
        return None;
    }
    let hwnd = window.hwnd() as HWND;
    let is_max = window.is_maximized() || unsafe { IsZoomed(hwnd) != 0 };
    let mut s = settings.lock().ok()?;
    let mut changed = false;
    if !s.compact_mode && s.window_maximized != is_max {
        s.window_maximized = is_max;
        changed = true;
    }
    if !is_max && !s.compact_mode {
        if let Ok(pos) = window.outer_position() {
            let sz = window.inner_size();
            let rc = RECT {
                left: pos.x,
                top: pos.y,
                right: pos.x.saturating_add(sz.width as i32),
                bottom: pos.y.saturating_add(sz.height as i32),
            };
            let work_rc = unsafe { resolve_work_area_for_rect(rc) };
            if should_persist_normal_bounds(
                is_max,
                sz.width,
                sz.height,
                work_rc.right - work_rc.left,
                work_rc.bottom - work_rc.top,
            ) && (s.window_x != Some(pos.x)
                || s.window_y != Some(pos.y)
                || s.window_w != Some(sz.width)
                || s.window_h != Some(sz.height))
            {
                s.window_x = Some(pos.x);
                s.window_y = Some(pos.y);
                s.window_w = Some(sz.width);
                s.window_h = Some(sz.height);
                changed = true;
            }
        }
    }
    if changed {
        Some(s.clone())
    } else {
        None
    }
}

fn persist_window_placement(
    window: &tao::window::Window,
    settings: &Arc<Mutex<storm_archivator_core::models::AppSettings>>,
    startup_instant: std::time::Instant,
) {
    if let Some(snapshot) = capture_placement_into_settings(window, settings, startup_instant) {
        let _ = storage::save_settings(&snapshot);
    }
}

fn schedule_debounced_placement_save(
    window: &tao::window::Window,
    settings: &Arc<Mutex<storm_archivator_core::models::AppSettings>>,
    startup_instant: std::time::Instant,
    resize_save_gen: &Arc<AtomicU64>,
    rt_handle: &tokio::runtime::Handle,
) {
    if capture_placement_into_settings(window, settings, startup_instant).is_some() {
        let my_gen = resize_save_gen.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        let gen_ref = Arc::clone(resize_save_gen);
        let settings_ref = Arc::clone(settings);
        rt_handle.spawn(async move {
            tokio::time::sleep(Duration::from_millis(600)).await;
            if gen_ref.load(Ordering::SeqCst) == my_gen {
                let snapshot = settings_ref.lock().ok().map(|s| s.clone());
                if let Some(snap) = snapshot {
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = storage::save_settings(&snap);
                    })
                    .await;
                }
            }
        });
    }
}

fn emit_maximized_state(webview: &wry::WebView, is_max: bool) {
    let _ = webview.evaluate_script(&format!(
        "window.__stormSetMaximized && window.__stormSetMaximized({is_max});window.__stormWindowState && window.__stormWindowState({{ maximized: {is_max} }});"
    ));
}

fn apply_compact_mode(
    window: &tao::window::Window,
    webview: &wry::WebView,
    settings: &Arc<Mutex<storm_archivator_core::models::AppSettings>>,
    target: Option<bool>,
) {
    let (next_compact, saved_w, saved_h, saved_x, saved_y) = {
        let mut s = settings.lock().unwrap_or_else(|e| e.into_inner());
        let next = target.unwrap_or(!s.compact_mode);
        s.compact_mode = next;
        let _ = storage::save_settings(&s);
        (
            next,
            s.window_w.unwrap_or(1400).max(420) as i32,
            s.window_h.unwrap_or(860).max(500) as i32,
            s.window_x,
            s.window_y,
        )
    };
    if next_compact {
        window.set_maximized(false);
        window.set_always_on_top(true);
        window.set_min_inner_size(Some(LogicalSize::new(380.0, 480.0)));
        window.set_inner_size(LogicalSize::new(440.0, 680.0));
    } else {
        window.set_always_on_top(false);
        window.set_min_inner_size(Some(LogicalSize::new(420.0, 500.0)));
        let hwnd = window.hwnd() as HWND;
        let probe_rc = RECT {
            left: saved_x.unwrap_or(0),
            top: saved_y.unwrap_or(0),
            right: saved_x.unwrap_or(0).saturating_add(saved_w),
            bottom: saved_y.unwrap_or(0).saturating_add(saved_h),
        };
        let work_rc = unsafe { resolve_work_area_for_rect(probe_rc) };
        let (cx, cy, cw, ch) = clamp_rect_to_work_area(
            saved_x,
            saved_y,
            saved_w,
            saved_h,
            work_rc.left,
            work_rc.top,
            work_rc.right,
            work_rc.bottom,
        );
        window.set_inner_size(tao::dpi::PhysicalSize::new(cw as u32, ch as u32));
        window.set_outer_position(tao::dpi::PhysicalPosition::new(cx, cy));
        let _ = hwnd;
    }
    unsafe {
        sync_webview_to_client_rect(window.hwnd() as HWND);
    }
    let _ = webview.evaluate_script(&format!(
        "window.__stormSetCompact && window.__stormSetCompact({next_compact});"
    ));
    emit_maximized_state(webview, window.is_maximized());
}

unsafe fn check_wry_webview_matches_client(hwnd: HWND) -> bool {
    struct CheckCtx {
        parent: HWND,
        cw: i32,
        ch: i32,
        matched: bool,
    }
    unsafe extern "system" fn check_proc(child: HWND, lp: LPARAM) -> BOOL {
        let ctx = &mut *(lp as *mut CheckCtx);
        if GetParent(child) == ctx.parent {
            let mut cls = [0u16; 64];
            let len = GetClassNameW(child, cls.as_mut_ptr(), cls.len() as i32);
            if len > 0 && String::from_utf16_lossy(&cls[..len as usize]) == "WRY_WEBVIEW" {
                let mut child_rc: RECT = std::mem::zeroed();
                if GetClientRect(child, &mut child_rc) != 0 {
                    let w = child_rc.right - child_rc.left;
                    let h = child_rc.bottom - child_rc.top;
                    if (w - ctx.cw).abs() <= 2 && (h - ctx.ch).abs() <= 2 {
                        ctx.matched = true;
                    }
                }
                return 0;
            }
        }
        1
    }
    let mut cr: RECT = std::mem::zeroed();
    if GetClientRect(hwnd, &mut cr) == 0 {
        return false;
    }
    let cw = cr.right - cr.left;
    let ch = cr.bottom - cr.top;
    if cw <= 0 || ch <= 0 {
        return false;
    }
    let mut ctx = CheckCtx {
        parent: hwnd,
        cw,
        ch,
        matched: false,
    };
    EnumChildWindows(hwnd, Some(check_proc), &mut ctx as *mut CheckCtx as LPARAM);
    ctx.matched
}

fn handle_ipc_message(
    body: &str,
    proxy: &EventLoopProxy<UserEvent>,
    ui_ready: &Arc<AtomicBool>,
) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return;
    };
    let Some(cmd) = v.get("cmd").and_then(|x| x.as_str()) else {
        return;
    };
    match cmd {
        "ui_ready" => {
            ui_ready.store(true, Ordering::SeqCst);
            let _ = proxy.send_event(UserEvent::UiReady);
        }
        "window_minimize" => {
            let _ = proxy.send_event(UserEvent::MinimizeWindow);
        }
        "window_toggle_maximize" => {
            let _ = proxy.send_event(UserEvent::ToggleMaximize);
        }
        "window_toggle_fullscreen" => {
            let _ = proxy.send_event(UserEvent::ToggleFullscreen);
        }
        "window_exit_fullscreen" => {
            let _ = proxy.send_event(UserEvent::ExitFullscreen);
        }
        "window_request_close" => {
            let _ = proxy.send_event(UserEvent::RequestClose);
        }
        "confirm_exit" | "window_exit" => {
            let _ = proxy.send_event(UserEvent::ExitApp);
        }
        "window_drag" => {
            let _ = proxy.send_event(UserEvent::DragWindow);
        }
        "window_resize" => {
            if let Some(dir) = v
                .get("dir")
                .or_else(|| v.get("direction"))
                .and_then(|x| x.as_str())
            {
                if parse_resize_dir(dir).is_some() {
                    let _ = proxy.send_event(UserEvent::DragResizeWindow(dir.to_string()));
                }
            }
        }
        "window_toggle_compact" => {
            let compact_opt = v.get("compact").and_then(|x| x.as_bool());
            let _ = proxy.send_event(UserEvent::ToggleCompact(compact_opt));
        }
        "set_max_btn_rect" => {
            let visible = v.get("visible").and_then(|x| x.as_bool()).unwrap_or(false);
            let x = v.get("x").and_then(|x| x.as_i64()).unwrap_or(0).clamp(-32768, 32767) as i32;
            let y = v.get("y").and_then(|x| x.as_i64()).unwrap_or(0).clamp(-32768, 32767) as i32;
            let w = v.get("w").and_then(|x| x.as_i64()).unwrap_or(0).clamp(0, 4096) as i32;
            let h = v.get("h").and_then(|x| x.as_i64()).unwrap_or(0).clamp(0, 4096) as i32;
            let _ = proxy.send_event(UserEvent::UpdateSnapOverlay(SnapMaxRect {
                visible,
                x,
                y,
                w,
                h,
            }));
        }
        "modal_state" => {
            if v.get("open").and_then(|x| x.as_bool()) == Some(true) {
                let _ = proxy.send_event(UserEvent::UpdateSnapOverlay(SnapMaxRect::default()));
            }
        }
        _ => {}
    }
}

fn run_startup_smoke_test() -> i32 {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let settings = Arc::new(Mutex::new(storage::load_settings()));
    let (events_tx, _) = broadcast::channel::<String>(64);
    let jobs = JobManager::new(events_tx.clone());
    let token = web::generate_token();
    let http_client = updater::build_updater_http_client();
    let last_update = Arc::new(Mutex::new(None));
    let mut rt_opt = Some(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let rt_handle = rt_opt.as_ref().unwrap().handle().clone();
    let vrun = Arc::new(VirtualRunManager::new(Some(events_tx.clone())));
    let stream_cache = Arc::new(RamStreamCache::new());

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let cb_proxy = proxy.clone();
    let state = web::AppState {
        settings: settings.clone(),
        jobs: jobs.clone(),
        events_tx: events_tx.clone(),
        token,
        on_event: Some(Arc::new(move |ev| {
            let _ = cb_proxy.send_event(ev);
        })),
        http_client,
        last_update,
        unlocked_passwords: Arc::new(Mutex::new(std::collections::HashMap::new())),
        vrun: vrun.clone(),
        stream_cache,
        headless: false,
        bound_port: Arc::new(AtomicU16::new(0)),
    };
    let bound_port = rt_handle
        .block_on(async { web::start_server(state, 0).await })
        .expect("Failed to bind smoke test server")
        .port();

    let init_theme = settings
        .lock()
        .map(|s| s.theme.clone())
        .unwrap_or_else(|_| "day".to_string());
    let window = WindowBuilder::new()
        .with_title("STORM ARCHIVATOR Smoke")
        .with_decorations(false)
        .with_resizable(true)
        .with_transparent(false)
        .with_visible(false)
        .with_min_inner_size(LogicalSize::new(420.0, 500.0))
        .with_inner_size(LogicalSize::new(1280.0, 720.0))
        .build(&event_loop)
        .expect("Failed to build smoke window");
    let hwnd = window.hwnd() as HWND;
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE);
        let needed = (WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_CAPTION) as i32;
        if (style & needed) != needed {
            SetWindowLongW(hwnd, GWL_STYLE, style | needed);
        }
        let _ = SetWindowPos(
            hwnd,
            ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }

    let ui_ready = Arc::new(AtomicBool::new(false));
    let wv_data = storage::data_dir().join("webview2_smoke");
    let mut web_ctx = WebContext::new(Some(wv_data));
    let url = format!("http://127.0.0.1:{bound_port}/");
    let ipc_proxy = proxy.clone();
    let ipc_ready = Arc::clone(&ui_ready);
    let _webview = WebViewBuilder::new_with_web_context(&mut web_ctx)
        .with_url(&url)
        .with_background_color(theme_bg_rgba(&init_theme))
        .with_ipc_handler(move |req| {
            handle_ipc_message(req.body(), &ipc_proxy, &ipc_ready);
        })
        .build(&window)
        .expect("Failed to build smoke WebView2");

    unsafe {
        sync_webview_to_client_rect(hwnd);
    }

    let wd_proxy = proxy.clone();
    let wd_ready = Arc::clone(&ui_ready);
    rt_handle.spawn(async move {
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        while std::time::Instant::now() < deadline {
            if wd_ready.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = wd_proxy.send_event(UserEvent::ExitApp);
    });

    let hwnd_raw = hwnd as isize;
    let mut resized_count: usize = 0;
    let mut finalized = false;

    event_loop.run(move |event, _, control_flow| {
        let _ = &web_ctx;
        let _ = &window;
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => {
                resized_count = resized_count.saturating_add(1);
                unsafe {
                    sync_wry_webview_child_only(hwnd_raw as HWND);
                }
            }
            Event::UserEvent(UserEvent::UiReady | UserEvent::ExitApp) if !finalized => {
                finalized = true;
                let mut msg_res: usize = 0;
                let wm_null_ok = unsafe {
                    SendMessageTimeoutW(
                        hwnd_raw as HWND,
                        WM_NULL,
                        0,
                        0,
                        SMTO_ABORTIFHUNG,
                        1000,
                        &mut msg_res,
                    ) != 0
                };
                let webview_match = unsafe { check_wry_webview_matches_client(hwnd_raw as HWND) };
                let ready = ui_ready.load(Ordering::SeqCst);
                let passed = wm_null_ok && resized_count <= 64 && webview_match;
                let payload = json!({
                    "status": if passed { "STARTUP_SMOKE_PASS" } else { "STARTUP_SMOKE_FAIL" },
                    "ui_ready": ready,
                    "wm_null_ok": wm_null_ok,
                    "resized_count": resized_count,
                    "webview_match": webview_match,
                });
                println!("{payload}");
                jobs.cancel_all();
                vrun.cleanup_all_fast();
                destroy_snap_overlay();
                storage::clear_runtime_endpoint();
                if let Some(rt) = rt_opt.take() {
                    rt.shutdown_background();
                }
                *control_flow = ControlFlow::Exit;
                std::process::exit(if passed { 0 } else { 1 });
            }
            _ => {}
        }
    });
}

fn main() {
    storage::install_panic_hook();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = maybe_run_cli(&args) {
        std::process::exit(code);
    }

    let init_action = match parse_cli_action(&args) {
        Some((act, paths)) => match coalesce_shell_invocation(&act, paths) {
            Some(merged) if !merged.is_empty() => Some((act, merged)),
            _ => return,
        },
        None => None,
    };
    // If another instance is already running, hand off silently for background shell actions or bring window to front for interactive ones.
    if let Some((ref act, ref paths)) = init_action {
        if is_background_shell_action(act) {
            if forward_to_existing_instance(init_action.as_ref()) {
                return;
            }
            // Cold-start Explorer background action: run 100% silently in background (zero GUI window)!
            let path_bufs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            std::process::exit(run_cold_background_shell_action(act, &path_bufs));
        }
    }
    if forward_to_existing_instance(init_action.as_ref()) {
        return;
    }

    VirtualRunManager::cleanup_orphaned_dirs();

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let aumid = to_wide("STORM.ARCHIVATOR");
        let _ = SetCurrentProcessExplicitAppUserModelID(aumid.as_ptr());
    }

    let settings = Arc::new(Mutex::new(storage::load_settings()));
    let (events_tx, _) = broadcast::channel::<String>(128);
    let jobs = JobManager::new(events_tx.clone());
    if let Ok(s) = settings.lock() {
        jobs.set_max_concurrent(s.max_concurrent_jobs);
    }
    let token = web::generate_token();
    let http_client = updater::build_updater_http_client();
    let last_update = Arc::new(Mutex::new(None));

    let mut rt_opt = Some(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let rt_handle = rt_opt.as_ref().unwrap().handle().clone();
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let vrun = Arc::new(VirtualRunManager::new(Some(events_tx.clone())));
    let stream_cache = Arc::new(RamStreamCache::new());
    let cb_proxy = proxy.clone();
    let state = web::AppState {
        settings: settings.clone(),
        jobs: jobs.clone(),
        events_tx: events_tx.clone(),
        token: token.clone(),
        on_event: Some(Arc::new(move |ev| {
            let _ = cb_proxy.send_event(ev);
        })),
        http_client: http_client.clone(),
        last_update: last_update.clone(),
        unlocked_passwords: Arc::new(Mutex::new(std::collections::HashMap::new())),
        vrun: vrun.clone(),
        stream_cache,
        headless: false,
        bound_port: Arc::new(AtomicU16::new(0)),
    };

    let bound_port = rt_handle
        .block_on(async { web::start_server(state.clone(), 0).await })
        .expect("Failed to start local UI server")
        .port();

    let (saved_pos, saved_sz, saved_max, init_compact) = settings
        .lock()
        .map(|s| {
            let sz = match (s.window_w, s.window_h) {
                (Some(w), Some(h)) if w >= 420 && h >= 480 && w <= 7680 && h <= 4320 => Some((w, h)),
                _ => None,
            };
            let pos = match (s.window_x, s.window_y) {
                (Some(x), Some(y)) => {
                    let (rw, rh) = sz.map(|(w, h)| (w as i32, h as i32)).unwrap_or((1400, 860));
                    if is_rect_visible_on_any_monitor(x, y, rw, rh) { Some((x, y)) } else { None }
                }
                _ => None,
            };
            (pos, sz, s.window_maximized, s.compact_mode)
        })
        .unwrap_or((None, None, false, false));

    let (init_theme, init_accent, init_lang) = settings
        .lock()
        .map(|s| (s.theme.clone(), s.accent.clone(), storage::resolve_language(&s.language)))
        .unwrap_or_else(|_| ("day".to_string(), "#8b5cf6".to_string(), "en".to_string()));

    let title = format!("STORM ARCHIVATOR {}", env!("CARGO_PKG_VERSION"));
    let (min_w, min_h) = if init_compact { (380.0, 480.0) } else { (420.0, 500.0) };
    let window = WindowBuilder::new()
        .with_title(&title)
        .with_decorations(false)
        .with_resizable(true)
        .with_transparent(false)
        .with_visible(false)
        .with_always_on_top(init_compact)
        .with_min_inner_size(tao::dpi::LogicalSize::new(min_w, min_h))
        .with_window_icon(load_window_icon())
        .build(&event_loop)
        .expect("Failed to create window");

    let hwnd = window.hwnd() as HWND;
    let scale = window.scale_factor().max(1.0);
    let raw_w = saved_sz
        .map(|(w, _)| w as i32)
        .unwrap_or_else(|| (1400.0 * scale).round() as i32);
    let raw_h = saved_sz
        .map(|(_, h)| h as i32)
        .unwrap_or_else(|| (860.0 * scale).round() as i32);
    let probe_rc = if let Some((px, py)) = saved_pos {
        RECT {
            left: px,
            top: py,
            right: px.saturating_add(raw_w.max(200)),
            bottom: py.saturating_add(raw_h.max(200)),
        }
    } else {
        let mut wr: RECT = unsafe { std::mem::zeroed() };
        if unsafe { GetWindowRect(hwnd, &mut wr) } != 0
            && wr.right > wr.left
            && wr.bottom > wr.top
        {
            wr
        } else {
            RECT {
                left: 0,
                top: 0,
                right: raw_w.max(200),
                bottom: raw_h.max(200),
            }
        }
    };
    let work_rc = unsafe { resolve_work_area_for_rect(probe_rc) };
    let (cx, cy, cw, ch) = clamp_rect_to_work_area(
        saved_pos.map(|(x, _)| x),
        saved_pos.map(|(_, y)| y),
        raw_w,
        raw_h,
        work_rc.left,
        work_rc.top,
        work_rc.right,
        work_rc.bottom,
    );
    if init_compact {
        window.set_inner_size(LogicalSize::new(440.0, 680.0));
    } else {
        window.set_inner_size(tao::dpi::PhysicalSize::new(cw as u32, ch as u32));
        window.set_outer_position(tao::dpi::PhysicalPosition::new(cx, cy));
    }

    storage::write_runtime_endpoint_with_hwnd(bound_port, &token, hwnd as isize);
    let elevated = is_process_elevated();
    let _ = SNAP_SUBCLASS_STATE.set(SnapSubclassState {
        proxy: proxy.clone(),
        snap_rect: Mutex::new(SnapMaxRect::default()),
        snap_overlay_hwnd: AtomicIsize::new(0),
        snap_hovered: AtomicBool::new(false),
        snap_pressed: AtomicBool::new(false),
    });
    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as *const _, 4);
        let style = GetWindowLongW(hwnd, GWL_STYLE);
        let needed = (WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_CAPTION) as i32;
        if (style & needed) != needed {
            SetWindowLongW(hwnd, GWL_STYLE, style | needed);
        }
        let _ = SetWindowPos(
            hwnd,
            ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        // Bypass UIPI so Explorer Drag-and-Drop always works even when elevated
        DragAcceptFiles(hwnd, 1);
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYGLOBALDATA_MSG, MSGFLT_ALLOW, ptr::null_mut());
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA_MSG, MSGFLT_ALLOW, ptr::null_mut());
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES_MSG, MSGFLT_ALLOW, ptr::null_mut());
        let sub_state = Box::into_raw(Box::new(SubclassState { proxy: proxy.clone() })) as usize;
        let _ = SetWindowSubclass(hwnd, Some(main_wnd_subclass_proc), MAIN_SUBCLASS_UID, sub_state);
    }

    let ui_ready = Arc::new(AtomicBool::new(false));
    let resize_save_gen = Arc::new(AtomicU64::new(0));
    let is_quitting_from_tray = Arc::new(AtomicBool::new(false));
    let wv_data = storage::data_dir().join("webview2");
    let mut web_ctx = WebContext::new(Some(wv_data));
    let url = format!("http://127.0.0.1:{bound_port}/");
    let ipc_proxy = proxy.clone();
    let ipc_ready = Arc::clone(&ui_ready);
    let mut wv_builder = WebViewBuilder::new_with_web_context(&mut web_ctx)
        .with_url(&url)
        .with_background_color(theme_bg_rgba(&init_theme))
        .with_ipc_handler(move |req| {
            handle_ipc_message(req.body(), &ipc_proxy, &ipc_ready);
        });
    if !elevated {
        let dd_proxy = proxy.clone();
        wv_builder = wv_builder.with_drag_drop_handler(move |ev| {
            if let DragDropEvent::Drop { paths, .. } = ev {
                let list: Vec<String> = paths.into_iter().map(|p| p.to_string_lossy().to_string()).collect();
                if !list.is_empty() {
                    let _ = dd_proxy.send_event(UserEvent::FilesDropped(list));
                }
            }
            true
        });
    }
    let webview = wv_builder.build(&window).expect("Failed to create WebView2");

    if saved_max && !init_compact {
        window.set_visible(true);
        window.set_maximized(true);
    } else {
        window.set_visible(true);
    }
    unsafe {
        sync_webview_to_client_rect(hwnd);
    }
    emit_maximized_state(&webview, window.is_maximized());
    {
        let sync_proxy = proxy.clone();
        rt_handle.spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            let _ = sync_proxy.send_event(UserEvent::SyncWindowLayout);
            tokio::time::sleep(Duration::from_millis(330)).await;
            let _ = sync_proxy.send_event(UserEvent::SyncWindowLayout);
        });
    }

    if elevated {
        apply_elevated_drop_bypass(hwnd);
        let p_dd = proxy.clone();
        rt_handle.spawn(async move {
            tokio::time::sleep(Duration::from_millis(800)).await;
            let _ = p_dd.send_event(UserEvent::RefreshElevatedDrop);
        });
    }

    let tray_proxy = proxy.clone();
    let tray_jobs = jobs.clone();
    let tray_quitting = Arc::clone(&is_quitting_from_tray);
    let tray = tray::spawn_tray(&init_theme, &init_accent, &init_lang, move |act| match act {
        tray::TrayAction::ShowWindow => { let _ = tray_proxy.send_event(UserEvent::ShowWindow); }
        tray::TrayAction::NewArchive => {
            let _ = tray_proxy.send_event(UserEvent::ShowWindow);
            let _ = tray_proxy.send_event(UserEvent::EvalJs("window.__stormSwitchView && window.__stormSwitchView('pack')".to_string()));
        }
        tray::TrayAction::ExtractArchive => {
            let _ = tray_proxy.send_event(UserEvent::ShowWindow);
            let _ = tray_proxy.send_event(UserEvent::PickArchive);
        }
        tray::TrayAction::PauseAll => {
            tray_jobs.pause_all();
        }
        tray::TrayAction::ResumeAll => {
            tray_jobs.resume_all();
        }
        tray::TrayAction::SystemShutdown | tray::TrayAction::Exit => {
            tray_quitting.store(true, Ordering::SeqCst);
            let _ = tray_proxy.send_event(UserEvent::ExitApp);
        }
    });

    let taskbar_ctrl = taskbar::TaskbarController::new();

    // Ensure Win11 modern top-level context menu Sparse Package is registered when enabled
    let (ctx_enabled, ctx_lang) = settings
        .lock()
        .map(|s| (s.context_menu_enabled, storage::resolve_language(&s.language)))
        .unwrap_or((false, "en".to_string()));
    if ctx_enabled {
        std::thread::spawn(move || {
            let _ = storm_archivator_core::win_shell::ensure_win11_sparse_package(&ctx_lang);
        });
    }

    // Background silent update check on startup
    let auto_check_upd = settings.lock().map(|s| s.auto_check_updates).unwrap_or(true);
    if auto_check_upd {
        let client_u = http_client.clone();
        let last_u = last_update.clone();
        let up_proxy = proxy.clone();
        rt_handle.spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            let info = updater::check_for_updates(&client_u).await;
            if info.has_update {
                if let Ok(mut g) = last_u.lock() {
                    *g = Some(info.clone());
                }
                let _ = up_proxy.send_event(UserEvent::EvalJs(format!(
                    "window.__stormOnUpdateAvailable && window.__stormOnUpdateAvailable({})",
                    js_escape_json(&serde_json::to_value(&info).unwrap_or_default())
                )));
            }
        });
    }

    // Periodic taskbar progress + tray tooltip mirror (emit only on change)
    {
        let jobs_m = jobs.clone();
        let tb_proxy = proxy.clone();
        rt_handle.spawn(async move {
            let mut last_tooltip = String::new();
            let mut last_tb: Option<(u64, u64)> = None;
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let (done, total) = jobs_m.overall_progress();
                if last_tb != Some((done, total)) {
                    last_tb = Some((done, total));
                    let _ = tb_proxy.send_event(UserEvent::TaskbarProgress(done, total));
                }
                let next_tip = if total > 0 {
                    let snap = jobs_m.snapshot();
                    let active_title = snap
                        .iter()
                        .find(|j| matches!(j.status, JobStatus::Running | JobStatus::Paused))
                        .map(|j| j.title.trim())
                        .filter(|s| !s.is_empty());
                    if let Some(title) = active_title {
                        format!("STORM ARCHIVATOR - {title} ({done}%)")
                    } else {
                        format!("STORM ARCHIVATOR - {done}%")
                    }
                } else {
                    "STORM ARCHIVATOR".to_string()
                };
                if next_tip != last_tooltip {
                    last_tooltip = next_tip.clone();
                    let _ = tb_proxy.send_event(UserEvent::TrayTooltip(next_tip));
                }
            }
        });
    }

    // Execute initial CLI / Explorer double-click action after short UI load delay
    if let Some((act, paths)) = init_action {
        let p_act = proxy.clone();
        rt_handle.spawn(async move {
            tokio::time::sleep(Duration::from_millis(900)).await;
            let _ = p_act.send_event(UserEvent::CliAction(act, paths));
        });
    }

    let hwnd_raw = hwnd as isize;
    let startup_instant = std::time::Instant::now();
    let mut was_maximized_before_fs = false;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                let to_tray = settings.lock().map(|s| s.close_to_tray).unwrap_or(false);
                if !is_quitting_from_tray.load(Ordering::SeqCst) && to_tray {
                    sync_snap_overlay_hwnd(hwnd_raw, SnapMaxRect::default());
                    persist_window_placement(&window, &settings, startup_instant);
                    window.set_visible(false);
                } else {
                    persist_window_placement(&window, &settings, startup_instant);
                    jobs.cancel_all();
                    vrun.cleanup_all_fast();
                    destroy_snap_overlay();
                    tray.destroy();
                    storage::clear_runtime_endpoint();
                    if let Some(rt) = rt_opt.take() {
                        rt.shutdown_background();
                    }
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => {
                unsafe { sync_wry_webview_child_only(hwnd_raw as HWND); }
                emit_maximized_state(&webview, window.is_maximized());
                schedule_debounced_placement_save(
                    &window,
                    &settings,
                    startup_instant,
                    &resize_save_gen,
                    &rt_handle,
                );
            }
            Event::WindowEvent { event: WindowEvent::Moved(_), .. } => {
                schedule_debounced_placement_save(
                    &window,
                    &settings,
                    startup_instant,
                    &resize_save_gen,
                    &rt_handle,
                );
            }
            Event::WindowEvent { event: WindowEvent::ScaleFactorChanged { .. }, .. } => {
                unsafe { sync_webview_to_client_rect(hwnd_raw as HWND); }
                let _ = proxy.send_event(UserEvent::SyncWindowLayout);
                schedule_debounced_placement_save(
                    &window,
                    &settings,
                    startup_instant,
                    &resize_save_gen,
                    &rt_handle,
                );
            }
            Event::UserEvent(ev) => match ev {
                UserEvent::UiReady => {
                    ui_ready.store(true, Ordering::SeqCst);
                    if !window.is_visible() {
                        window.set_visible(true);
                    }
                    unsafe { sync_webview_to_client_rect(hwnd_raw as HWND); }
                    emit_maximized_state(&webview, window.is_maximized());
                    let is_compact = settings.lock().map(|s| s.compact_mode).unwrap_or(false);
                    if is_compact {
                        let _ = webview.evaluate_script(
                            "window.__stormSetCompact && window.__stormSetCompact(true);",
                        );
                    }
                }
                UserEvent::ShowWindow => {
                    window.set_visible(true);
                    window.set_minimized(false);
                    window.set_focus();
                    unsafe {
                        SetForegroundWindow(hwnd_raw as HWND);
                        sync_webview_to_client_rect(hwnd_raw as HWND);
                    }
                    emit_maximized_state(&webview, window.is_maximized());
                }
                UserEvent::HideToTray => {
                    sync_snap_overlay_hwnd(hwnd_raw, SnapMaxRect::default());
                    persist_window_placement(&window, &settings, startup_instant);
                    window.set_visible(false);
                }
                UserEvent::MinimizeWindow => window.set_minimized(true),
                UserEvent::ToggleMaximize => {
                    if window.fullscreen().is_some() {
                        window.set_fullscreen(None);
                        let _ = webview.evaluate_script(
                            "window.__stormSetFullscreen && window.__stormSetFullscreen(false);",
                        );
                    }
                    let next = !window.is_maximized();
                    window.set_maximized(next);
                    unsafe { sync_webview_to_client_rect(hwnd_raw as HWND); }
                    emit_maximized_state(&webview, next);
                    persist_window_placement(&window, &settings, startup_instant);
                }
                UserEvent::ToggleFullscreen => {
                    if window.fullscreen().is_none() {
                        was_maximized_before_fs = window.is_maximized();
                        sync_snap_overlay_hwnd(hwnd_raw, SnapMaxRect::default());
                        window.set_fullscreen(Some(tao::window::Fullscreen::Borderless(None)));
                        unsafe { sync_webview_to_client_rect(hwnd_raw as HWND); }
                        let _ = webview.evaluate_script(
                            "window.__stormSetFullscreen && window.__stormSetFullscreen(true);",
                        );
                    } else {
                        window.set_fullscreen(None);
                        if was_maximized_before_fs {
                            window.set_maximized(true);
                        }
                        unsafe { sync_webview_to_client_rect(hwnd_raw as HWND); }
                        emit_maximized_state(&webview, window.is_maximized());
                        let _ = webview.evaluate_script(
                            "window.__stormSetFullscreen && window.__stormSetFullscreen(false);",
                        );
                    }
                }
                UserEvent::ExitFullscreen => {
                    if window.fullscreen().is_some() {
                        window.set_fullscreen(None);
                        if was_maximized_before_fs {
                            window.set_maximized(true);
                        }
                        unsafe { sync_webview_to_client_rect(hwnd_raw as HWND); }
                        emit_maximized_state(&webview, window.is_maximized());
                        let _ = webview.evaluate_script(
                            "window.__stormSetFullscreen && window.__stormSetFullscreen(false);",
                        );
                    }
                }
                UserEvent::RequestClose => {
                    let to_tray = settings.lock().map(|s| s.close_to_tray).unwrap_or(false);
                    if !is_quitting_from_tray.load(Ordering::SeqCst) && to_tray {
                        sync_snap_overlay_hwnd(hwnd_raw, SnapMaxRect::default());
                        persist_window_placement(&window, &settings, startup_instant);
                        window.set_visible(false);
                    } else {
                        persist_window_placement(&window, &settings, startup_instant);
                        jobs.cancel_all();
                        vrun.cleanup_all_fast();
                        destroy_snap_overlay();
                        tray.destroy();
                        storage::clear_runtime_endpoint();
                        if let Some(rt) = rt_opt.take() {
                            rt.shutdown_background();
                        }
                        *control_flow = ControlFlow::Exit;
                    }
                }
                UserEvent::ToggleCompact(opt) => {
                    apply_compact_mode(&window, &webview, &settings, opt);
                }
                UserEvent::UpdateSnapOverlay(rect) => {
                    sync_snap_overlay_hwnd(hwnd_raw, rect);
                }
                UserEvent::SyncWindowLayout => {
                    unsafe { sync_webview_to_client_rect(hwnd_raw as HWND); }
                }
                UserEvent::DragWindow => { let _ = window.drag_window(); }
                UserEvent::DragResizeWindow(dir_s) => {
                    if let Some(d) = parse_resize_dir(&dir_s) {
                        let _ = window.drag_resize_window(d);
                    }
                }
                UserEvent::ExitApp => {
                    is_quitting_from_tray.store(true, Ordering::SeqCst);
                    persist_window_placement(&window, &settings, startup_instant);
                    jobs.cancel_all();
                    vrun.cleanup_all_fast();
                    destroy_snap_overlay();
                    tray.destroy();
                    storage::clear_runtime_endpoint();
                    if let Some(rt) = rt_opt.take() {
                        rt.shutdown_background();
                    }
                    *control_flow = ControlFlow::Exit;
                }
                UserEvent::TrayThemeChanged(t, a) => tray.update_theme(&t, &a),
                UserEvent::TrayLangChanged(l) => tray.update_language(&l),
                UserEvent::TrayTooltip(tip) => tray.update_tooltip(&tip),
                UserEvent::TrayBalloon(t, b) => tray.show_balloon(&t, &b),
                UserEvent::TaskbarProgress(d, t) => taskbar_ctrl.set_progress(hwnd_raw, d, t),
                UserEvent::EvalJs(js) => { let _ = webview.evaluate_script(&js); }
                UserEvent::FilesDropped(paths) => {
                    let js = format!("window.__stormOnFilesDropped && window.__stormOnFilesDropped({})", js_escape_json(&json!(paths)));
                    let _ = webview.evaluate_script(&js);
                }
                UserEvent::CliAction(act, paths) => {
                    let ev_p = proxy.clone();
                    dispatch_shell_action(&act, &paths, &jobs, &settings, move |ev| {
                        let _ = ev_p.send_event(ev);
                    });
                }
                UserEvent::PickArchive => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        if let Some(f) = rfd::FileDialog::new()
                            .add_filter("Archives", storm_archivator_core::engine::entropy::ALL_ASSOCIATED_EXTENSIONS)
                            .add_filter("All files", &["*"])
                            .pick_file()
                        {
                            let s = f.to_string_lossy().to_string();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormOpenArchive && window.__stormOpenArchive({})",
                                js_escape_json(&json!(s))
                            )));
                        }
                    });
                }
                UserEvent::PickFilesToAddToArchive(arch_path) => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        if let Some(files) = rfd::FileDialog::new().pick_files() {
                            let list: Vec<String> = files.into_iter().map(|p| p.to_string_lossy().to_string()).collect();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormOnAddToArchivePicked && window.__stormOnAddToArchivePicked({}, {})",
                                js_escape_json(&json!(arch_path)),
                                js_escape_json(&json!(list))
                            )));
                        }
                    });
                }
                UserEvent::PickFileForInput(target_id) => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        if target_id == "convOutDir" || target_id == "batchExtOutDir" {
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                let s = folder.to_string_lossy().to_string();
                                let _ = p2.send_event(UserEvent::EvalJs(format!(
                                    "window.__stormOnFileInputPicked && window.__stormOnFileInputPicked({}, {})",
                                    js_escape_json(&json!(target_id)),
                                    js_escape_json(&json!(s))
                                )));
                            }
                        } else if target_id == "convPaths" || target_id == "batchExtPaths" {
                            if let Some(files) = rfd::FileDialog::new().pick_files() {
                                let list: Vec<String> = files.into_iter().map(|p| p.to_string_lossy().to_string()).collect();
                                let _ = p2.send_event(UserEvent::EvalJs(format!(
                                    "window.__stormOnFileInputPicked && window.__stormOnFileInputPicked({}, {})",
                                    js_escape_json(&json!(target_id)),
                                    js_escape_json(&json!(list.join("\n")))
                                )));
                            }
                        } else if let Some(file) = rfd::FileDialog::new().pick_file() {
                            let s = file.to_string_lossy().to_string();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormOnFileInputPicked && window.__stormOnFileInputPicked({}, {})",
                                js_escape_json(&json!(target_id)),
                                js_escape_json(&json!(s))
                            )));
                        }
                    });
                }
                UserEvent::PickFilesToPack => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        if let Some(files) = rfd::FileDialog::new().pick_files() {
                            let list: Vec<String> = files.into_iter().map(|p| p.to_string_lossy().to_string()).collect();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormAddPackSources && window.__stormAddPackSources({})",
                                js_escape_json(&json!(list))
                            )));
                        }
                    });
                }
                UserEvent::PickFolderToPack => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            let s = folder.to_string_lossy().to_string();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormAddPackSources && window.__stormAddPackSources({})",
                                js_escape_json(&json!([s]))
                            )));
                        }
                    });
                }
                UserEvent::PickExtractDir(arch_path) => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            let dest = folder.to_string_lossy().to_string();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormOnExtractDirPicked && window.__stormOnExtractDirPicked({}, {})",
                                js_escape_json(&json!(arch_path)),
                                js_escape_json(&json!(dest))
                            )));
                        }
                    });
                }
                UserEvent::PickOutputArchive(default_name, ext) => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        let e = ext.trim_start_matches('.').to_string();
                        if let Some(file) = rfd::FileDialog::new()
                            .set_file_name(&default_name)
                            .add_filter(&e.to_uppercase(), &[&e])
                            .save_file()
                        {
                            let s = file.to_string_lossy().to_string();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormOnOutputPicked && window.__stormOnOutputPicked({})",
                                js_escape_json(&json!(s))
                            )));
                        }
                    });
                }
                UserEvent::ShowInExplorer(p) => {
                    let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{p}")).spawn();
                }
                UserEvent::LaunchUpdate(installer_path) => {
                    if storage::is_portable() {
                        let _ = std::fs::remove_file(&installer_path);
                        let rel_url = last_update
                            .lock()
                            .ok()
                            .and_then(|g| g.as_ref().map(|u| u.release_url.clone()))
                            .filter(|u| u.starts_with("https://"))
                            .unwrap_or_else(|| "https://stormgamesworld.ru/programs?repo=STORM_ARCHIVATOR".to_string());
                        let _ = open::that(&rel_url);
                    } else {
                        jobs.cancel_all();
                        vrun.cleanup_all_fast();
                        let _ = std::process::Command::new(&installer_path)
                            .args(["--silent", "--auto"])
                            .spawn();
                        destroy_snap_overlay();
                        tray.destroy();
                        storage::clear_runtime_endpoint();
                        if let Some(rt) = rt_opt.take() {
                            rt.shutdown_background();
                        }
                        *control_flow = ControlFlow::Exit;
                    }
                }
                UserEvent::RefreshElevatedDrop => {
                    if elevated {
                        apply_elevated_drop_bypass(hwnd_raw as HWND);
                    }
                }
                UserEvent::CheckUpdateNow => {
                    let c = http_client.clone();
                    let lu = last_update.clone();
                    let p2 = proxy.clone();
                    rt_handle.spawn(async move {
                        let info = updater::check_for_updates(&c).await;
                        if let Ok(mut g) = lu.lock() { *g = Some(info.clone()); }
                        let _ = p2.send_event(UserEvent::EvalJs(format!(
                            "window.__stormOnUpdateResult && window.__stormOnUpdateResult({})",
                            js_escape_json(&serde_json::to_value(&info).unwrap_or_default())
                        )));
                    });
                }
            },
            _ => {}
        }
    });
}

#[cfg(test)]
mod shell_multi_select_tests {
    use super::*;

    #[test]
    fn expand_paths_file_reads_utf8_and_deduplicates() {
        let dir = std::env::temp_dir().join(format!("storm_pf_test_{}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let list_file = dir.join("paths.txt");
        let p1 = dir.join("файл_1.txt");
        let p2 = dir.join("папка_данных");
        std::fs::write(
            &list_file,
            format!("\u{feff}{}\r\n{}\r\n{}\r\n", p1.display(), p2.display(), p1.display()),
        )
        .unwrap();

        let args = vec![
            "--pack-zip".to_string(),
            "--paths-file".to_string(),
            list_file.to_string_lossy().to_string(),
        ];
        let parsed = parse_cli_action(&args).expect("parsed action");
        assert_eq!(parsed.0, "--pack-zip");
        assert_eq!(parsed.1.len(), 2);
        assert_eq!(parsed.1[0], p1.to_string_lossy());
        assert_eq!(parsed.1[1], p2.to_string_lossy());
        assert!(!list_file.exists(), "temp paths file must be cleaned up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_classic_shell_invocations_coalesce_into_single_archive_batch() {
        let dir = std::env::temp_dir().join(format!("storm_coalesce_test_{}", rand::random::<u64>()));
        std::fs::create_dir_all(dir.join("sub_folder")).unwrap();
        let files: Vec<String> = (1..=5)
            .map(|i| {
                let p = dir.join(format!("file_{i}.txt"));
                std::fs::write(&p, format!("hello {i}")).unwrap();
                p.to_string_lossy().to_string()
            })
            .chain(std::iter::once(dir.join("sub_folder").to_string_lossy().to_string()))
            .collect();

        std::fs::write(dir.join("sub_folder").join("nested.txt"), "nested data").unwrap();

        let barrier = Arc::new(std::sync::Barrier::new(files.len()));
        let mut handles = Vec::new();
        for f in files.clone() {
            let b = barrier.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                coalesce_shell_invocation_with_timings(
                    "--pack-zip",
                    vec![f],
                    Duration::from_millis(180),
                    Duration::from_millis(1500),
                )
            }));
        }

        let mut leaders = Vec::new();
        let mut followers = 0usize;
        for h in handles {
            match h.join().unwrap() {
                Some(batch) => leaders.push(batch),
                None => followers += 1,
            }
        }

        assert_eq!(leaders.len(), 1, "exactly one leader must win the batch");
        assert_eq!(followers, files.len() - 1, "all sibling invocations must merge as followers");
        let merged = &leaders[0];
        assert_eq!(merged.len(), files.len(), "leader batch must contain every selected file and folder");

        let settings = storm_archivator_core::models::AppSettings::default();
        let expected_dir_name = dir.file_name().unwrap().to_string_lossy().to_string();
        for (flag, ext) in [
            ("--pack-zip", "zip"),
            ("--pack-7z", "7z"),
            ("--pack-rar", "rar"),
            ("--pack-zst", "tar.zst"),
        ] {
            let (opts, parent, out_name) = build_shell_pack_options(flag, merged, &settings).unwrap();
            assert!(!opts.separate_archives);
            assert_eq!(opts.sources.len(), files.len());
            assert_eq!(parent, dir);
            assert_eq!(out_name, format!("{expected_dir_name}.{ext}"));

            let out_sz = pack_archive(&opts, Arc::new(NoopProgress))
                .unwrap_or_else(|e| panic!("pack multi-select {ext} failed: {e}"));
            assert!(out_sz > 0, "{ext} output size must be > 0");
            let listed = list_archive(Path::new(&opts.output_path), None, "")
                .unwrap_or_else(|e| panic!("list packed {ext} failed: {e}"));
            let names: Vec<String> = listed.entries.iter().map(|e| e.path.replace('\\', "/")).collect();
            for i in 1..=5 {
                assert!(
                    names.iter().any(|n| n.ends_with(&format!("file_{i}.txt"))),
                    "[{ext}] missing file_{i}.txt in single combined archive: {names:?}"
                );
            }
            assert!(
                names.iter().any(|n| n.ends_with("sub_folder/nested.txt")),
                "[{ext}] missing nested folder file in single combined archive: {names:?}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}

