use std::collections::VecDeque;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetMonitorInfoW,
    InvalidateRect, LineTo, MonitorFromPoint, MoveToEx, SelectObject, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_LEFT,
    DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL, HFONT, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_NOSOUND, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos,
    GetMessageW, GetWindowLongPtrW, KillTimer, LoadCursorW, LoadIconW, LoadImageW, PostMessageW,
    PostQuitMessage, RegisterClassW, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TranslateMessage, CW_USEDEFAULT, GWLP_USERDATA, HICON, HWND_TOPMOST,
    IDC_ARROW, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE, LR_LOADFROMFILE, LR_SHARED, MSG,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW, WA_INACTIVE, WM_ACTIVATE, WM_APP,
    WM_CONTEXTMENU, WM_DESTROY, WM_ENDSESSION, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_QUERYENDSESSION, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSW, WS_CLIPSIBLINGS, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::models::{theme_tray_colors, TrayThemeColors};

const WM_TRAY_ICON: u32 = WM_APP + 42;
const WM_UPDATE_TOOLTIP: u32 = WM_APP + 43;
const WM_DESTROY_TRAY: u32 = WM_APP + 44;
const WM_REFRESH_MENU: u32 = WM_APP + 45;
const WM_SHOW_BALLOON: u32 = WM_APP + 46;
const BALLOON_TIMER_ID: usize = 1;
const BALLOON_PACING_MS: u32 = 3500;
const BALLOON_QUEUE_CAP: usize = 64;
const NIN_BALLOONTIMEOUT: u32 = 0x0404;
const NIN_BALLOONUSERCLICK: u32 = 0x0405;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TME_LEAVE: u32 = 0x0000_0002;
const VK_ESCAPE: u16 = 0x001B;

#[repr(C)]
#[allow(non_snake_case)]
struct TRACKMOUSEEVENT {
    cbSize: u32,
    dwFlags: u32,
    hwndTrack: HWND,
    dwHoverTime: u32,
}

#[link(name = "user32")]
extern "system" {
    fn TrackMouseEvent(lp_event_track: *mut TRACKMOUSEEVENT) -> i32;
}

const MENU_WIDTH: i32 = 276;
const ITEM_HEIGHT: i32 = 34;
const SEP_HEIGHT: i32 = 9;
const PAD_V: i32 = 5;
const MENU_HEIGHT: i32 = PAD_V * 2 + ITEM_HEIGHT * 6 + SEP_HEIGHT;

const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWCP_DONOTROUND: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowWindow,
    NewArchive,
    ExtractArchive,
    PauseAll,
    ResumeAll,
    SystemShutdown,
    Exit,
}

#[derive(Clone)]
struct TraySharedState {
    colors: TrayThemeColors,
    language: String,
    tooltip: String,
    balloon_queue: VecDeque<(String, String, bool)>,
}

fn push_balloon_queued(queue: &mut VecDeque<(String, String, bool)>, title: String, body: String, silent: bool) {
    if queue.len() >= BALLOON_QUEUE_CAP {
        queue.pop_front();
    }
    queue.push_back((title, body, silent));
}

pub struct TrayHandle {
    hwnd: isize,
    shared: Arc<Mutex<TraySharedState>>,
    destroyed: Arc<AtomicBool>,
    join_handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl TrayHandle {
    pub fn update_theme(&self, theme: &str, accent: &str) {
        if let Ok(mut s) = self.shared.lock() {
            s.colors = theme_tray_colors(theme, accent);
        }
        if self.hwnd != 0 {
            unsafe { PostMessageW(self.hwnd as HWND, WM_REFRESH_MENU, 0, 0); }
        }
    }

    pub fn update_language(&self, lang: &str) {
        if let Ok(mut s) = self.shared.lock() {
            s.language = lang.to_string();
        }
        if self.hwnd != 0 {
            unsafe { PostMessageW(self.hwnd as HWND, WM_REFRESH_MENU, 0, 0); }
        }
    }

    pub fn update_tooltip(&self, text: &str) {
        if let Ok(mut s) = self.shared.lock() {
            s.tooltip = text.to_string();
        }
        if self.hwnd != 0 {
            unsafe { PostMessageW(self.hwnd as HWND, WM_UPDATE_TOOLTIP, 0, 0); }
        }
    }

    pub fn show_balloon(&self, title: &str, body: &str) {
        if let Ok(mut s) = self.shared.lock() {
            push_balloon_queued(&mut s.balloon_queue, title.to_string(), body.to_string(), true);
        }
        if self.hwnd != 0 {
            unsafe { PostMessageW(self.hwnd as HWND, WM_SHOW_BALLOON, 0, 0); }
        }
    }

    pub fn destroy(&self) {
        if self.hwnd != 0 && !self.destroyed.load(Ordering::Acquire) {
            unsafe { PostMessageW(self.hwnd as HWND, WM_DESTROY_TRAY, 0, 0); }
            for _ in 0..30 {
                if self.destroyed.load(Ordering::Acquire) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        if let Ok(mut guard) = self.join_handle.lock() {
            if let Some(jh) = guard.take() {
                for _ in 0..30 {
                    if jh.is_finished() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                if jh.is_finished() || self.destroyed.load(Ordering::Acquire) {
                    let _ = jh.join();
                }
            }
        }
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        self.destroy();
    }
}

struct ThreadCtx {
    on_action: Box<dyn Fn(TrayAction) + Send + Sync>,
    shared: Arc<Mutex<TraySharedState>>,
    destroyed: Arc<AtomicBool>,
    nid: NOTIFYICONDATAW,
    menu_hwnd: HWND,
    hovered_idx: i32,
    tracking_mouse: bool,
    balloon_active: bool,
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// Strictly pure text labels (zero icons, zero emojis) for all 16 STORM languages.
fn menu_labels(lang: &str) -> (&'static str, &'static str, &'static str, &'static str, &'static str, &'static str) {
    match lang {
        "ru" => ("Развернуть STORM ARCHIVATOR", "Создать архив (.zip)...", "Распаковать архив...", "Приостановить все задачи", "Возобновить все задачи", "Выход"),
        "uk" => ("Розгорнути STORM ARCHIVATOR", "Створити архів (.zip)...", "Розпакувати архів...", "Призупинити всі задачі", "Відновити всі задачі", "Вихід"),
        "be" => ("Разгарнуць STORM ARCHIVATOR", "Стварыць архіў (.zip)...", "Распакаваць архіў...", "Прыпыніць усе задачы", "Аднавіць усе задачы", "Выхад"),
        "de" => ("STORM ARCHIVATOR öffnen", "Neues Archiv (.zip)...", "Archiv entpacken...", "Alle pausieren", "Alle fortsetzen", "Beenden"),
        "es" => ("Abrir STORM ARCHIVATOR", "Nuevo archivo (.zip)...", "Extraer archivo...", "Pausar todo", "Reanudar todo", "Salir"),
        "fr" => ("Ouvrir STORM ARCHIVATOR", "Nouvelle archive (.zip)...", "Extraire l'archive...", "Tout suspendre", "Tout reprendre", "Quitter"),
        "it" => ("Apri STORM ARCHIVATOR", "Nuovo archivio (.zip)...", "Estrai archivio...", "Sospendi tutto", "Riprendi tutto", "Esci"),
        "pt-BR" => ("Abrir STORM ARCHIVATOR", "Novo arquivo (.zip)...", "Extrair arquivo...", "Pausar tudo", "Retomar tudo", "Sair"),
        "vi" => ("Mở STORM ARCHIVATOR", "Tạo lưu trữ (.zip)...", "Giải nén...", "Tạm dừng tất cả", "Tiếp tục tất cả", "Thoát"),
        "ar" => ("فتح STORM ARCHIVATOR", "أرشيف جديد (.zip)...", "استخراج أرشيف...", "إيقاف الكل مؤقتًا", "استئناف الكل", "خروج"),
        "ur" => ("STORM ARCHIVATOR کھولیں", "نیا آرکائیو (.zip)...", "آرکائیو نکالیں...", "سب روکیں", "سب جاری رکھیں", "باہر نکلیں"),
        "hi" => ("STORM ARCHIVATOR खोलें", "नया आर्काइव (.zip)...", "आर्काइव निकालें...", "सभी रोकें", "सभी जारी रखें", "बाहर निकलें"),
        "bn" => ("STORM ARCHIVATOR খুলুন", "নতুন আর্কাইভ (.zip)...", "আর্কাইভ এক্সট্র্যাক্ট...", "সব বিরতি দিন", "সব পুনরায় চালু", "প্রস্থান"),
        "ja" => ("STORM ARCHIVATOR を開く", "新規アーカイブ (.zip)...", "アーカイブを展開...", "すべて一時停止", "すべて再開", "終了"),
        "zh" => ("打开 STORM ARCHIVATOR", "新建压缩包 (.zip)...", "解压压缩包...", "全部暂停", "全部恢复", "退出"),
        _ => ("Open STORM ARCHIVATOR", "New Archive (.zip)...", "Extract Archive...", "Pause All Tasks", "Resume All Tasks", "Exit"),
    }
}

fn item_rect(idx: i32) -> RECT {
    let y = if idx < 5 {
        PAD_V + idx * ITEM_HEIGHT
    } else {
        PAD_V + 5 * ITEM_HEIGHT + SEP_HEIGHT
    };
    RECT { left: 4, top: y, right: MENU_WIDTH - 4, bottom: y + ITEM_HEIGHT }
}

fn hit_test(y: i32) -> i32 {
    for i in 0..6 {
        let r = item_rect(i);
        if y >= r.top && y < r.bottom {
            return i;
        }
    }
    -1
}

unsafe fn show_menu(ctx: &mut ThreadCtx) {
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        rcWork: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        dwFlags: 0,
    };
    let work = if GetMonitorInfoW(mon, &mut mi) != 0 {
        mi.rcWork
    } else {
        RECT { left: 0, top: 0, right: 1920, bottom: 1080 }
    };
    let x = if pt.x + MENU_WIDTH > work.right { work.right - MENU_WIDTH - 4 } else { pt.x };
    let y = if pt.y - MENU_HEIGHT >= work.top { pt.y - MENU_HEIGHT - 4 } else { pt.y + 4 };
    ctx.hovered_idx = -1;
    let colors = ctx.shared.lock().map(|s| s.colors.clone()).unwrap_or_else(|_| theme_tray_colors("midnight", "#8b5cf6"));
    let corner = DWMWCP_DONOTROUND;
    let _ = DwmSetWindowAttribute(ctx.menu_hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as *const _, 4);
    let _ = DwmSetWindowAttribute(ctx.menu_hwnd, DWMWA_BORDER_COLOR, &colors.border as *const _ as *const _, 4);
    SetWindowPos(ctx.menu_hwnd, HWND_TOPMOST, x, y, MENU_WIDTH, MENU_HEIGHT, SWP_SHOWWINDOW | SWP_NOACTIVATE);
    ShowWindow(ctx.menu_hwnd, SW_SHOW);
    SetForegroundWindow(ctx.menu_hwnd);
    InvalidateRect(ctx.menu_hwnd, ptr::null(), 1);
}

unsafe fn paint_menu(hwnd: HWND, ctx: &ThreadCtx) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    let mem_dc = CreateCompatibleDC(hdc);
    let mem_bm = CreateCompatibleBitmap(hdc, w, h);
    let old_bm = SelectObject(mem_dc, mem_bm as _);

    let (colors, lang) = ctx
        .shared
        .lock()
        .map(|s| (s.colors.clone(), s.language.clone()))
        .unwrap_or_else(|_| (theme_tray_colors("midnight", "#8b5cf6"), "en".to_string()));

    let bg_brush = CreateSolidBrush(colors.bg);
    FillRect(mem_dc, &rc, bg_brush);
    DeleteObject(bg_brush as _);

    let border_pen = CreatePen(PS_SOLID, 1, colors.border);
    let old_pen = SelectObject(mem_dc, border_pen as _);
    MoveToEx(mem_dc, 0, 0, ptr::null_mut());
    LineTo(mem_dc, w - 1, 0);
    LineTo(mem_dc, w - 1, h - 1);
    LineTo(mem_dc, 0, h - 1);
    LineTo(mem_dc, 0, 0);
    SelectObject(mem_dc, old_pen);
    DeleteObject(border_pen as _);

    let sep_y = PAD_V + 5 * ITEM_HEIGHT + SEP_HEIGHT / 2;
    let sep_pen = CreatePen(PS_SOLID, 1, colors.sep);
    let old_p2 = SelectObject(mem_dc, sep_pen as _);
    MoveToEx(mem_dc, 12, sep_y, ptr::null_mut());
    LineTo(mem_dc, w - 12, sep_y);
    SelectObject(mem_dc, old_p2);
    DeleteObject(sep_pen as _);

    let face = to_wide("Segoe UI");
    let font_reg: HFONT = CreateFontW(-12, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32, (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr());
    let font_bold: HFONT = CreateFontW(-12, 0, 0, 0, FW_BOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32, (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr());
    SetBkMode(mem_dc, TRANSPARENT as i32);

    let resolved_lang = crate::storage::resolve_language(&lang);
    let is_rtl = matches!(resolved_lang.as_str(), "ar" | "ur");
    let labels = menu_labels(&resolved_lang);
    let items = [labels.0, labels.1, labels.2, labels.3, labels.4, labels.5];
    const DT_RIGHT_FLAG: u32 = 0x0000_0002;
    const DT_RTLREADING_FLAG: u32 = 0x0002_0000;
    let draw_flags = if is_rtl {
        DT_RIGHT_FLAG | DT_RTLREADING_FLAG | DT_VCENTER | DT_SINGLELINE
    } else {
        DT_LEFT | DT_VCENTER | DT_SINGLELINE
    };
    for (idx, text) in items.iter().enumerate() {
        let mut r = item_rect(idx as i32);
        if ctx.hovered_idx == idx as i32 {
            let hb = CreateSolidBrush(colors.hover);
            FillRect(mem_dc, &r, hb);
            DeleteObject(hb as _);
        }
        r.left += 14;
        r.right -= 14;
        let old_f = SelectObject(mem_dc, (if idx == 0 { font_bold } else { font_reg }) as _);
        SetTextColor(mem_dc, colors.text);
        let wide = to_wide(text);
        DrawTextW(mem_dc, wide.as_ptr(), -1, &mut r, draw_flags);
        SelectObject(mem_dc, old_f);
    }

    DeleteObject(font_reg as _);
    DeleteObject(font_bold as _);
    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bm);
    DeleteObject(mem_bm as _);
    DeleteDC(mem_dc);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn menu_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ThreadCtx;
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            if !ptr.is_null() {
                paint_menu(hwnd, &*ptr);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_MOUSEMOVE => {
            if !ptr.is_null() {
                let ctx = &mut *ptr;
                if !ctx.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut tme);
                    ctx.tracking_mouse = true;
                }
                let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
                let hit = hit_test(y);
                if hit != ctx.hovered_idx {
                    ctx.hovered_idx = hit;
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
            }
            0
        }
        WM_MOUSELEAVE => {
            if !ptr.is_null() {
                let ctx = &mut *ptr;
                ctx.tracking_mouse = false;
                ctx.hovered_idx = -1;
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            if !ptr.is_null() {
                let ctx = &mut *ptr;
                let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
                let hit = hit_test(y);
                ShowWindow(hwnd, SW_HIDE);
                let action = match hit {
                    0 => Some(TrayAction::ShowWindow),
                    1 => Some(TrayAction::NewArchive),
                    2 => Some(TrayAction::ExtractArchive),
                    3 => Some(TrayAction::PauseAll),
                    4 => Some(TrayAction::ResumeAll),
                    5 => Some(TrayAction::Exit),
                    _ => None,
                };
                if let Some(a) = action {
                    (ctx.on_action)(a);
                }
            }
            0
        }
        WM_KEYDOWN => {
            if (wp & 0xFFFF) as u16 == VK_ESCAPE {
                ShowWindow(hwnd, SW_HIDE);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_KILLFOCUS => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_ACTIVATE => {
            if (wp & 0xFFFF) as u32 == WA_INACTIVE {
                ShowWindow(hwnd, SW_HIDE);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn try_show_next_balloon(hwnd: HWND, ctx: &mut ThreadCtx) {
    if ctx.balloon_active {
        return;
    }
    let next = ctx
        .shared
        .lock()
        .ok()
        .and_then(|mut s| s.balloon_queue.pop_front());
    let Some((title, body, silent)) = next else {
        return;
    };
    let t_w = to_wide(&title);
    let b_w = to_wide(&body);
    ctx.nid.szInfoTitle.fill(0);
    ctx.nid.szInfo.fill(0);
    let tn = t_w.len().min(ctx.nid.szInfoTitle.len() - 1);
    let bn = b_w.len().min(ctx.nid.szInfo.len() - 1);
    ctx.nid.szInfoTitle[..tn].copy_from_slice(&t_w[..tn]);
    ctx.nid.szInfo[..bn].copy_from_slice(&b_w[..bn]);
    ctx.nid.dwInfoFlags = if silent { NIIF_INFO | NIIF_NOSOUND } else { NIIF_INFO };
    ctx.nid.uFlags = NIF_INFO;
    Shell_NotifyIconW(NIM_MODIFY, &ctx.nid);
    ctx.balloon_active = true;
    SetTimer(hwnd, BALLOON_TIMER_ID, BALLOON_PACING_MS, None);
}

unsafe extern "system" fn tray_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ThreadCtx;
    match msg {
        WM_TRAY_ICON => {
            if !ptr.is_null() {
                let ctx = &mut *ptr;
                let event = (lp & 0xFFFF) as u32;
                if event == WM_LBUTTONUP || event == WM_LBUTTONDBLCLK {
                    (ctx.on_action)(TrayAction::ShowWindow);
                } else if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
                    show_menu(ctx);
                } else if event == NIN_BALLOONTIMEOUT || event == NIN_BALLOONUSERCLICK {
                    KillTimer(hwnd, BALLOON_TIMER_ID);
                    ctx.balloon_active = false;
                    try_show_next_balloon(hwnd, ctx);
                }
            }
            0
        }
        WM_UPDATE_TOOLTIP => {
            if !ptr.is_null() {
                let ctx = &mut *ptr;
                if let Ok(s) = ctx.shared.lock() {
                    let tip = to_wide(&s.tooltip);
                    ctx.nid.szTip.fill(0);
                    let n = tip.len().min(ctx.nid.szTip.len() - 1);
                    ctx.nid.szTip[..n].copy_from_slice(&tip[..n]);
                    ctx.nid.uFlags = NIF_TIP;
                    Shell_NotifyIconW(NIM_MODIFY, &ctx.nid);
                }
            }
            0
        }
        WM_SHOW_BALLOON => {
            if !ptr.is_null() {
                try_show_next_balloon(hwnd, &mut *ptr);
            }
            0
        }
        WM_TIMER => {
            if !ptr.is_null() && wp == BALLOON_TIMER_ID {
                let ctx = &mut *ptr;
                KillTimer(hwnd, BALLOON_TIMER_ID);
                ctx.balloon_active = false;
                try_show_next_balloon(hwnd, ctx);
            }
            0
        }
        WM_REFRESH_MENU => {
            if !ptr.is_null() {
                InvalidateRect((*ptr).menu_hwnd, ptr::null(), 1);
            }
            0
        }
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            if wp != 0 && !ptr.is_null() {
                ((*ptr).on_action)(TrayAction::SystemShutdown);
            }
            0
        }
        WM_DESTROY_TRAY => {
            if !ptr.is_null() {
                let ctx = &mut *ptr;
                KillTimer(hwnd, BALLOON_TIMER_ID);
                if let Ok(mut s) = ctx.shared.lock() {
                    s.balloon_queue.clear();
                }
                Shell_NotifyIconW(NIM_DELETE, &ctx.nid);
                ctx.destroyed.store(true, Ordering::Release);
                DestroyWindow(ctx.menu_hwnd);
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            if !ptr.is_null() {
                (*ptr).destroyed.store(true, Ordering::Release);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn spawn_tray<F>(theme: &str, accent: &str, lang: &str, on_action: F) -> TrayHandle
where
    F: Fn(TrayAction) + Send + Sync + 'static,
{
    let shared = Arc::new(Mutex::new(TraySharedState {
        colors: theme_tray_colors(theme, accent),
        language: lang.to_string(),
        tooltip: "STORM ARCHIVATOR".to_string(),
        balloon_queue: VecDeque::new(),
    }));
    let destroyed = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel::<isize>();
    let shared_t = shared.clone();
    let destroyed_t = destroyed.clone();

    let join_handle = std::thread::spawn(move || unsafe {
        let hinst = GetModuleHandleW(ptr::null());
        let cls_main = to_wide("STORM_ARCHIVATOR_TrayHost");
        let cls_menu = to_wide("STORM_ARCHIVATOR_TrayMenu");

        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinst,
            lpszClassName: cls_main.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);

        let wc_m = WNDCLASSW {
            lpfnWndProc: Some(menu_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            lpszClassName: cls_menu.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc_m);

        let hwnd = CreateWindowExW(0, cls_main.as_ptr(), to_wide("STORM ARCHIVATOR Tray").as_ptr(), 0, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0, ptr::null_mut(), ptr::null_mut(), hinst, ptr::null_mut());
        let menu_hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls_menu.as_ptr(),
            to_wide("STORM ARCHIVATOR Menu").as_ptr(),
            WS_POPUP | WS_CLIPSIBLINGS,
            0, 0, MENU_WIDTH, MENU_HEIGHT,
            ptr::null_mut(), ptr::null_mut(), hinst, ptr::null_mut(),
        );

        let icon_path = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("assets").join("AppIcon.ico")));
        let mut hicon: HICON = ptr::null_mut();
        if let Some(ip) = icon_path {
            if ip.exists() {
                let w = to_wide(&ip.to_string_lossy());
                hicon = LoadImageW(ptr::null_mut(), w.as_ptr(), IMAGE_ICON, 16, 16, LR_LOADFROMFILE);
            }
        }
        if hicon.is_null() {
            hicon = LoadIconW(hinst, 1usize as *const u16);
        }
        if hicon.is_null() {
            hicon = LoadImageW(ptr::null_mut(), IDI_APPLICATION, IMAGE_ICON, 0, 0, LR_DEFAULTSIZE | LR_SHARED);
        }

        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_ICON;
        nid.hIcon = hicon;
        let tip = to_wide("STORM ARCHIVATOR");
        let n = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..n].copy_from_slice(&tip[..n]);
        Shell_NotifyIconW(NIM_ADD, &nid);

        let ctx = Box::new(ThreadCtx {
            on_action: Box::new(on_action),
            shared: shared_t,
            destroyed: destroyed_t,
            nid,
            menu_hwnd,
            hovered_idx: -1,
            tracking_mouse: false,
            balloon_active: false,
        });
        let raw_ctx = Box::into_raw(ctx);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ctx as isize);
        SetWindowLongPtrW(menu_hwnd, GWLP_USERDATA, raw_ctx as isize);

        let _ = tx.send(hwnd as isize);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        drop(Box::from_raw(raw_ctx));
    });

    let hwnd = rx.recv().unwrap_or(0);
    TrayHandle {
        hwnd,
        shared,
        destroyed,
        join_handle: Mutex::new(Some(join_handle)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_balloon_queue_fifo_and_cap() {
        let mut q = VecDeque::new();
        push_balloon_queued(&mut q, "T1".into(), "B1".into(), true);
        push_balloon_queued(&mut q, "T2".into(), "B2".into(), false);
        assert_eq!(q.pop_front(), Some(("T1".into(), "B1".into(), true)));
        assert_eq!(q.pop_front(), Some(("T2".into(), "B2".into(), false)));
        assert_eq!(q.pop_front(), None);

        for i in 0..70 {
            push_balloon_queued(&mut q, format!("T{i}"), format!("B{i}"), true);
        }
        assert_eq!(q.len(), BALLOON_QUEUE_CAP);
        assert_eq!(q.front().map(|x| x.0.as_str()), Some("T6"));
    }

    #[test]
    fn test_tray_menu_labels_all_16_languages() {
        for lang in [
            "ru", "en", "de", "es", "fr", "it", "pt-BR", "vi",
            "be", "uk", "ur", "ar", "hi", "bn", "ja", "zh",
        ] {
            let (a, b, c, d, e, f) = menu_labels(lang);
            for s in [a, b, c, d, e, f] {
                assert!(!s.trim().is_empty(), "empty tray label in {lang}");
                assert!(!s.contains('\u{2013}') && !s.contains('\u{2014}'), "em/en dash in {lang}: {s}");
            }
        }
    }
}
