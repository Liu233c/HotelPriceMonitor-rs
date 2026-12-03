use crate::core::{i18n, settings};
use crate::ui::theme::{palette, rgba, ThemePalette};
use std::cell::RefCell;
use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Brush, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_DEBUG_LEVEL_NONE, D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW,
    MonitorFromPoint, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, CLSCTX_INPROC_SERVER};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog, ITaskbarList3,
    Shell_NotifyIconW, TaskbarList, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST,
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    GetCursorPos, GetWindowLongPtrW, LoadImageW, MoveWindow, PostMessageW, RegisterClassW,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, GWLP_USERDATA, HICON, ICONINFO,
    IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, SWP_NOACTIVATE, SW_HIDE, SW_SHOWNA, WA_INACTIVE,
    WM_ACTIVATE, WM_APP, WM_COMMAND, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
    WM_RBUTTONUP, WNDCLASSW, WS_CLIPSIBLINGS, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_numerics::Matrix3x2;

pub const WM_TRAY_CALLBACK: u32 = WM_APP + 20;
pub const CMD_TRAY_SHOW: usize = 5001;
pub const CMD_TRAY_TOGGLE_MONITOR: usize = 5002;
pub const CMD_TRAY_REFRESH: usize = 5003;
pub const CMD_TRAY_EXIT: usize = 5004;
pub const CMD_TRAY_TOGGLE_SYS_NOTIFY: usize = 5005;
pub const CMD_TRAY_TOGGLE_GOTIFY_NOTIFY: usize = 5006;

pub struct TrayManager {
    hwnd: HWND,
    nid: NOTIFYICONDATAW,
    added: bool,
    taskbar: Option<ITaskbarList3>,
    badge_icon: Option<HICON>,
    unread_pushes: u32,
    menu_popup: Box<RefCell<TrayMenuState>>,
}

impl TrayManager {
    pub fn new(hwnd: HWND) -> Self {
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uCallbackMessage = WM_TRAY_CALLBACK;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;

        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            if let Ok(h) = LoadImageW(Some(hinst.into()), PCWSTR(1 as _), IMAGE_ICON, 0, 0, LR_DEFAULTSIZE | LR_SHARED) {
                nid.hIcon = HICON(h.0);
            }
        }
        write_wstr(&mut nid.szTip, i18n::get("MainWindow.Title"));
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };

        let taskbar: Option<ITaskbarList3> = unsafe {
            CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok()
        };
        if let Some(ref tb) = taskbar {
            unsafe {
                let _ = tb.HrInit();
            }
        }

        let menu_popup = Box::new(RefCell::new(TrayMenuState::new(hwnd)));

        Self {
            hwnd,
            nid,
            added,
            taskbar,
            badge_icon: None,
            unread_pushes: 0,
            menu_popup,
        }
    }

    pub fn update_tooltip(&mut self, monitoring: bool, room_count: usize) {
        if !self.added {
            return;
        }
        let title = i18n::get("MainWindow.Title");
        let tip = if monitoring {
            let cnt = room_count.to_string();
            let status = i18n::fmt("Price.TrayMonitoringStatus", &[&cnt]);
            if status.is_empty() {
                format!("{title} - 监控中 ({cnt})")
            } else {
                format!("{title}\n{status}")
            }
        } else {
            title.to_string()
        };
        self.nid.uFlags = NIF_TIP;
        write_wstr(&mut self.nid.szTip, &tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &self.nid);
        }
    }

    pub fn show_toast(&mut self, title: &str, msg: &str) {
        if !self.added {
            return;
        }
        self.nid.uFlags = NIF_INFO;
        self.nid.dwInfoFlags = NIIF_INFO;
        write_wstr(&mut self.nid.szInfoTitle, title);
        write_wstr(&mut self.nid.szInfo, msg);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &self.nid);
        }
    }

    pub fn show_context_menu(&mut self, is_dark: bool, monitoring: bool, signed_in: bool, dpi: f32) {
        let ptr = &*self.menu_popup as *const RefCell<TrayMenuState> as isize;
        let mut st = self.menu_popup.borrow_mut();
        st.open(ptr, is_dark, monitoring, signed_in, dpi);
    }

    pub fn on_push_sent(&mut self, window_focused: bool, monitoring: bool) {
        if !window_focused {
            self.unread_pushes = self.unread_pushes.saturating_add(1);
        }
        self.refresh_taskbar_badge(monitoring);
    }

    pub fn on_window_activated(&mut self, monitoring: bool) {
        if self.unread_pushes > 0 {
            self.unread_pushes = 0;
            self.refresh_taskbar_badge(monitoring);
        }
    }

    pub fn refresh_taskbar_badge(&mut self, monitoring: bool) {
        let Some(ref tb) = self.taskbar else { return };
        if !settings::get().badge_notification_enabled {
            unsafe {
                let _ = tb.SetOverlayIcon(self.hwnd, HICON::default(), PCWSTR::null());
            }
            return;
        }
        if let Some(old) = self.badge_icon.take() {
            unsafe {
                let _ = DestroyIcon(old);
            }
        }
        if self.unread_pushes > 0 {
            if let Some(ico) = create_glyph_badge_icon(true) {
                let desc = HSTRING::from("Unread notifications");
                unsafe {
                    let _ = tb.SetOverlayIcon(self.hwnd, ico, &desc);
                }
                self.badge_icon = Some(ico);
                return;
            }
        } else if monitoring {
            if let Some(ico) = create_glyph_badge_icon(false) {
                let desc = HSTRING::from("Monitoring active");
                unsafe {
                    let _ = tb.SetOverlayIcon(self.hwnd, ico, &desc);
                }
                self.badge_icon = Some(ico);
                return;
            }
        }
        unsafe {
            let _ = tb.SetOverlayIcon(self.hwnd, HICON::default(), PCWSTR::null());
        }
    }
}

impl Drop for TrayManager {
    fn drop(&mut self) {
        {
            let mut st = self.menu_popup.borrow_mut();
            st.destroy();
        }
        if let Some(old) = self.badge_icon.take() {
            unsafe {
                let _ = DestroyIcon(old);
            }
        }
        if self.added {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.nid);
            }
        }
    }
}

// ---------------- WinUI 3 Tray Context Menu Popup & Submenu ----------------

#[derive(Clone)]
enum TrayItem {
    Command {
        id: usize,
        glyph: Option<char>,
        checked: bool,
        text: String,
        enabled: bool,
        has_sub: bool,
    },
    Separator,
}

struct TraySurface {
    hwnd: HWND,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    w_px: u32,
    h_px: u32,
}

impl Default for TraySurface {
    fn default() -> Self {
        Self {
            hwnd: HWND::default(),
            rt: None,
            brush: None,
            w_px: 0,
            h_px: 0,
        }
    }
}

struct TrayMenuState {
    owner_hwnd: HWND,
    d2d: Option<ID2D1Factory>,
    dwrite: Option<IDWriteFactory>,
    text_fmt: Option<IDWriteTextFormat>,
    icon_fmt: Option<IDWriteTextFormat>,
    main: TraySurface,
    sub: TraySurface,
    main_items: Vec<TrayItem>,
    sub_items: Vec<TrayItem>,
    main_rect_px: RECT,
    main_hover: Option<usize>,
    sub_hover: Option<usize>,
    main_visible: bool,
    sub_visible: bool,
    is_dark: bool,
    dpi: f32,
}

impl TrayMenuState {
    fn new(owner_hwnd: HWND) -> Self {
        Self {
            owner_hwnd,
            d2d: None,
            dwrite: None,
            text_fmt: None,
            icon_fmt: None,
            main: TraySurface::default(),
            sub: TraySurface::default(),
            main_items: Vec::new(),
            sub_items: Vec::new(),
            main_rect_px: RECT::default(),
            main_hover: None,
            sub_hover: None,
            main_visible: false,
            sub_visible: false,
            is_dark: true,
            dpi: 96.0,
        }
    }

    fn ensure_gfx(&mut self) -> bool {
        if self.d2d.is_none() {
            let opts = D2D1_FACTORY_OPTIONS {
                debugLevel: D2D1_DEBUG_LEVEL_NONE,
            };
            self.d2d = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, Some(&opts)).ok() };
        }
        if self.dwrite.is_none() {
            self.dwrite = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok() };
        }
        if let Some(ref dw) = self.dwrite {
            if self.text_fmt.is_none() {
                let fam = HSTRING::from("Microsoft YaHei UI");
                let loc = HSTRING::from("zh-CN");
                if let Ok(f) = unsafe {
                    dw.CreateTextFormat(
                        &fam,
                        None,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        14.0,
                        &loc,
                    )
                } {
                    unsafe {
                        let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    }
                    self.text_fmt = Some(f);
                }
            }
            if self.icon_fmt.is_none() {
                let fam = HSTRING::from("Segoe Fluent Icons");
                let loc = HSTRING::from("en-US");
                if let Ok(f) = unsafe {
                    dw.CreateTextFormat(
                        &fam,
                        None,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        15.0,
                        &loc,
                    )
                } {
                    unsafe {
                        let _ = f.SetTextAlignment(windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER);
                        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    }
                    self.icon_fmt = Some(f);
                }
            }
        }
        self.d2d.is_some() && self.text_fmt.is_some() && self.icon_fmt.is_some()
    }

    fn ensure_windows(&mut self, self_ptr: isize) {
        if !self.main.hwnd.0.is_null() && !self.sub.hwnd.0.is_null() {
            return;
        }
        let cls = HSTRING::from("HotelPriceMonitorTrayMenuPopup");
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        let wc = WNDCLASSW {
            lpszClassName: PCWSTR(cls.as_ptr()),
            lpfnWndProc: Some(tray_popup_wnd_proc),
            hInstance: hinst.into(),
            ..Default::default()
        };
        unsafe {
            RegisterClassW(&wc);
        }
        let title = HSTRING::from("");
        for slot in [&mut self.main, &mut self.sub] {
            if slot.hwnd.0.is_null() {
                if let Ok(hw) = unsafe {
                    CreateWindowExW(
                        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                        &cls,
                        &title,
                        WS_POPUP | WS_CLIPSIBLINGS,
                        0,
                        0,
                        100,
                        100,
                        Some(self.owner_hwnd),
                        None,
                        Some(hinst.into()),
                        None,
                    )
                } {
                    unsafe {
                        SetWindowLongPtrW(hw, GWLP_USERDATA, self_ptr);
                        let corner = DWMWCP_ROUND.0 as u32;
                        let _ = DwmSetWindowAttribute(
                            hw,
                            DWMWA_WINDOW_CORNER_PREFERENCE,
                            &corner as *const _ as *const _,
                            4,
                        );
                    }
                    slot.hwnd = hw;
                }
            }
        }
    }

    fn rebuild_items(&mut self, monitoring: bool, signed_in: bool) {
        let cfg = settings::get();
        let toggle_key = if monitoring {
            "Tray.StopMonitoring"
        } else {
            "Tray.StartMonitoring"
        };
        self.main_items = vec![
            TrayItem::Command {
                id: CMD_TRAY_SHOW,
                glyph: Some('\u{E8A7}'),
                checked: false,
                text: i18n::get("Tray.OpenWindow").to_string(),
                enabled: true,
                has_sub: false,
            },
            TrayItem::Command {
                id: CMD_TRAY_TOGGLE_MONITOR,
                glyph: Some('\u{E768}'),
                checked: false,
                text: i18n::get(toggle_key).to_string(),
                enabled: signed_in || monitoring,
                has_sub: false,
            },
            TrayItem::Command {
                id: 0,
                glyph: Some('\u{EA8F}'),
                checked: false,
                text: i18n::get("Tray.Notifications").to_string(),
                enabled: true,
                has_sub: true,
            },
            TrayItem::Separator,
            TrayItem::Command {
                id: CMD_TRAY_EXIT,
                glyph: Some('\u{E7E8}'),
                checked: false,
                text: i18n::get("Tray.Exit").to_string(),
                enabled: true,
                has_sub: false,
            },
        ];
        self.sub_items = vec![
            TrayItem::Command {
                id: CMD_TRAY_TOGGLE_SYS_NOTIFY,
                glyph: None,
                checked: cfg.system_notification_enabled,
                text: i18n::get("Tray.WindowsNotifications").to_string(),
                enabled: true,
                has_sub: false,
            },
            TrayItem::Command {
                id: CMD_TRAY_TOGGLE_GOTIFY_NOTIFY,
                glyph: None,
                checked: cfg.gotify_notification_enabled,
                text: i18n::get("Tray.GotifyNotifications").to_string(),
                enabled: true,
                has_sub: false,
            },
        ];
    }

    fn measure_menu_dip(items: &[TrayItem], has_submenu_col: bool) -> (f32, f32) {
        let w = if has_submenu_col { 156.0f32 } else { 154.0f32 };
        let mut h = 8.0f32;
        for it in items {
            h += match it {
                TrayItem::Command { .. } => 36.0,
                TrayItem::Separator => 9.0,
            };
        }
        (w, h)
    }

    fn item_rect_dip(items: &[TrayItem], idx: usize, menu_w: f32) -> (f32, f32) {
        let _ = menu_w;
        let mut y = 4.0f32;
        for (i, it) in items.iter().enumerate() {
            let ih = match it {
                TrayItem::Command { .. } => 36.0,
                TrayItem::Separator => 9.0,
            };
            if i == idx {
                return (y, ih);
            }
            y += ih;
        }
        (4.0, 36.0)
    }

    fn hit_test_dip(items: &[TrayItem], _lx: f32, ly: f32) -> Option<usize> {
        let mut y = 4.0f32;
        for (i, it) in items.iter().enumerate() {
            match it {
                TrayItem::Command { enabled, .. } => {
                    if ly >= y && ly < y + 36.0 && *enabled {
                        return Some(i);
                    }
                    y += 36.0;
                }
                TrayItem::Separator => y += 9.0,
            }
        }
        None
    }

    fn apply_dwm_theme(hwnd: HWND, is_dark: bool) {
        let dark_val: u32 = if is_dark { 1 } else { 0 };
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_val as *const _ as *const _,
                4,
            );
        }
    }

    fn open(&mut self, self_ptr: isize, is_dark: bool, monitoring: bool, signed_in: bool, dpi: f32) {
        if !self.ensure_gfx() {
            return;
        }
        self.ensure_windows(self_ptr);
        if self.main.hwnd.0.is_null() {
            return;
        }
        self.is_dark = is_dark;
        self.dpi = dpi.max(96.0);
        self.main_hover = None;
        self.sub_hover = None;
        self.hide_sub();
        self.rebuild_items(monitoring, signed_in);

        let scale = self.dpi / 96.0;
        let (mw_dip, mh_dip) = Self::measure_menu_dip(&self.main_items, true);
        let mw_px = (mw_dip * scale).round() as i32;
        let mh_px = (mh_dip * scale).round() as i32;

        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        let work = unsafe {
            let hm = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hm, &mut mi).as_bool() {
                mi.rcWork
            } else {
                RECT { left: 0, top: 0, right: 1920, bottom: 1080 }
            }
        };
        let x = (pt.x).min(work.right - mw_px - 4).max(work.left + 4);
        let y = if pt.y - mh_px - 4 >= work.top + 4 {
            pt.y - mh_px - 4
        } else {
            (pt.y + 4).min(work.bottom - mh_px - 4).max(work.top + 4)
        };
        self.main_rect_px = RECT {
            left: x,
            top: y,
            right: x + mw_px,
            bottom: y + mh_px,
        };

        Self::apply_dwm_theme(self.main.hwnd, is_dark);
        Self::apply_dwm_theme(self.sub.hwnd, is_dark);

        unsafe {
            let _ = MoveWindow(self.main.hwnd, x, y, mw_px, mh_px, false);
            let _ = SetForegroundWindow(self.main.hwnd);
            let _ = ShowWindow(self.main.hwnd, SW_SHOWNA);
        }
        self.main_visible = true;
        self.paint_surface(false);
    }

    fn show_sub(&mut self, row_idx: usize) {
        if self.sub.hwnd.0.is_null() {
            return;
        }
        let scale = self.dpi / 96.0;
        let (mw_dip, _) = Self::measure_menu_dip(&self.main_items, true);
        let (sw_dip, sh_dip) = Self::measure_menu_dip(&self.sub_items, false);
        let sw_px = (sw_dip * scale).round() as i32;
        let sh_px = (sh_dip * scale).round() as i32;
        let (row_y_dip, _) = Self::item_rect_dip(&self.main_items, row_idx, mw_dip);
        let anchor_y_px = self.main_rect_px.top + ((row_y_dip - 4.0) * scale).round() as i32;

        let mid_pt = POINT {
            x: self.main_rect_px.left,
            y: self.main_rect_px.top,
        };
        let work = unsafe {
            let hm = MonitorFromPoint(mid_pt, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hm, &mut mi).as_bool() {
                mi.rcWork
            } else {
                RECT { left: 0, top: 0, right: 1920, bottom: 1080 }
            }
        };
        let sx = if self.main_rect_px.right + 2 + sw_px <= work.right - 4 {
            self.main_rect_px.right + 2
        } else {
            (self.main_rect_px.left - sw_px - 2).max(work.left + 4)
        };
        let sy = anchor_y_px.min(work.bottom - sh_px - 4).max(work.top + 4);

        Self::apply_dwm_theme(self.sub.hwnd, self.is_dark);
        unsafe {
            let _ = MoveWindow(self.sub.hwnd, sx, sy, sw_px, sh_px, false);
            let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
                self.sub.hwnd,
                Some(windows::Win32::UI::WindowsAndMessaging::HWND_TOPMOST),
                sx,
                sy,
                sw_px,
                sh_px,
                SWP_NOACTIVATE,
            );
            let _ = ShowWindow(self.sub.hwnd, SW_SHOWNA);
        }
        self.sub_visible = true;
        self.paint_surface(true);
    }

    fn hide_sub(&mut self) {
        if self.sub_visible && !self.sub.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.sub.hwnd, SW_HIDE);
            }
        }
        self.sub_visible = false;
        self.sub_hover = None;
    }

    fn close_all(&mut self) {
        self.hide_sub();
        if self.main_visible && !self.main.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.main.hwnd, SW_HIDE);
            }
        }
        self.main_visible = false;
        self.main_hover = None;
    }

    fn paint_surface(&mut self, is_sub: bool) {
        let Some(ref d2d) = self.d2d else { return };
        let Some(ref text_fmt) = self.text_fmt else { return };
        let Some(ref icon_fmt) = self.icon_fmt else { return };

        let pal: ThemePalette = palette(self.is_dark);
        let items = if is_sub {
            self.sub_items.clone()
        } else {
            self.main_items.clone()
        };
        let hover_idx = if is_sub { self.sub_hover } else { self.main_hover };
        let (w_dip, h_dip) = Self::measure_menu_dip(&items, !is_sub);
        let scale = self.dpi / 96.0;
        let w_px = (w_dip * scale).round().max(1.0) as u32;
        let h_px = (h_dip * scale).round().max(1.0) as u32;

        let surf = if is_sub { &mut self.sub } else { &mut self.main };
        if surf.hwnd.0.is_null() {
            return;
        }
        if surf.rt.is_none() {
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: self.dpi,
                dpiY: self.dpi,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                ..Default::default()
            };
            let hprops = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd: surf.hwnd,
                pixelSize: D2D_SIZE_U { width: w_px, height: h_px },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            if let Ok(rt) = unsafe { d2d.CreateHwndRenderTarget(&props, &hprops) } {
                let black = D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
                let brush = unsafe { rt.CreateSolidColorBrush(&black, None).ok() };
                surf.rt = Some(rt);
                surf.brush = brush;
                surf.w_px = w_px;
                surf.h_px = h_px;
            }
        } else if surf.w_px != w_px || surf.h_px != h_px {
            if let Some(ref rt) = surf.rt {
                unsafe {
                    rt.SetDpi(self.dpi, self.dpi);
                    let _ = rt.Resize(&D2D_SIZE_U { width: w_px, height: h_px });
                }
                surf.w_px = w_px;
                surf.h_px = h_px;
            }
        }
        let (Some(ref rt), Some(ref brush)) = (surf.rt.as_ref(), surf.brush.as_ref()) else {
            return;
        };

        let bg = if pal.is_dark {
            rgba(0x2C, 0x2C, 0x2C, 0xFF)
        } else {
            rgba(0xFC, 0xFC, 0xFC, 0xFF)
        };
        let border = pal.flyout_border;
        let hov_bg = pal.subtle_hover;
        let Ok(brush_iface) = brush.cast::<ID2D1Brush>() else {
            return;
        };

        unsafe {
            rt.BeginDraw();
            rt.SetTransform(&Matrix3x2::identity());
            rt.Clear(Some(&bg));

            let mut y = 4.0f32;
            for (i, it) in items.iter().enumerate() {
                match it {
                    TrayItem::Command {
                        glyph,
                        checked,
                        text,
                        enabled,
                        has_sub,
                        ..
                    } => {
                        if hover_idx == Some(i) && *enabled {
                            brush.SetColor(&hov_bg);
                            let hr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: 4.0,
                                    top: y + 1.0,
                                    right: w_dip - 4.0,
                                    bottom: y + 35.0,
                                },
                                radiusX: 4.0,
                                radiusY: 4.0,
                            };
                            rt.FillRoundedRectangle(&hr, &brush_iface);
                        }
                        let fg = if *enabled {
                            pal.text_primary
                        } else {
                            pal.text_tertiary
                        };
                        brush.SetColor(&fg);

                        if is_sub {
                            if *checked {
                                let g_w = HSTRING::from("\u{E73E}");
                                let gr = D2D_RECT_F {
                                    left: 12.0,
                                    top: y,
                                    right: 30.0,
                                    bottom: y + 36.0,
                                };
                                rt.DrawText(
                                    &g_w,
                                    icon_fmt,
                                    &gr,
                                    &brush_iface,
                                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                        } else if let Some(ch) = glyph {
                            let mut buf = [0u16; 2];
                            let s = ch.encode_utf16(&mut buf);
                            let gr = D2D_RECT_F {
                                left: 12.0,
                                top: y,
                                right: 32.0,
                                bottom: y + 36.0,
                            };
                            rt.DrawText(
                                s,
                                icon_fmt,
                                &gr,
                                &brush_iface,
                                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }

                        let text_left = if is_sub { 36.0 } else { 42.0 };
                        let text_right = if *has_sub { w_dip - 26.0 } else { w_dip - 12.0 };
                        let tr = D2D_RECT_F {
                            left: text_left,
                            top: y,
                            right: text_right,
                            bottom: y + 36.0,
                        };
                        let t_w = HSTRING::from(text.as_str());
                        rt.DrawText(
                            &t_w,
                            text_fmt,
                            &tr,
                            &brush_iface,
                            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                        );

                        if *has_sub {
                            let ch_w = HSTRING::from("\u{E76C}");
                            let cr = D2D_RECT_F {
                                left: w_dip - 24.0,
                                top: y,
                                right: w_dip - 10.0,
                                bottom: y + 36.0,
                            };
                            rt.DrawText(
                                &ch_w,
                                icon_fmt,
                                &cr,
                                &brush_iface,
                                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                        y += 36.0;
                    }
                    TrayItem::Separator => {
                        brush.SetColor(&pal.divider);
                        let sy = y + 4.5;
                        rt.DrawLine(
                            windows_numerics::Vector2 { X: 1.0, Y: sy },
                            windows_numerics::Vector2 { X: w_dip - 1.0, Y: sy },
                            &brush_iface,
                            1.0,
                            None,
                        );
                        y += 9.0;
                    }
                }
            }

            // Outer 1px crisp rounded border matching Fig 1
            brush.SetColor(&border);
            let outer = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: 0.5,
                    top: 0.5,
                    right: w_dip - 0.5,
                    bottom: h_dip - 0.5,
                },
                radiusX: 7.5,
                radiusY: 7.5,
            };
            rt.DrawRoundedRectangle(&outer, &brush_iface, 1.0, None);

            let _ = rt.EndDraw(None, None);
        }
    }

    fn destroy(&mut self) {
        self.close_all();
        self.main.rt = None;
        self.main.brush = None;
        self.sub.rt = None;
        self.sub.brush = None;
        for slot in [&mut self.main, &mut self.sub] {
            if !slot.hwnd.0.is_null() {
                unsafe {
                    let _ = DestroyWindow(slot.hwnd);
                }
                slot.hwnd = HWND::default();
            }
        }
    }
}

unsafe extern "system" fn tray_popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<TrayMenuState>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let cell = &*ptr;
    match msg {
        WM_PAINT => {
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            let _ = windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps);
            let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
            if let Ok(mut st) = cell.try_borrow_mut() {
                let is_sub = hwnd == st.sub.hwnd;
                st.paint_surface(is_sub);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Ok(mut st) = cell.try_borrow_mut() {
                let is_sub = hwnd == st.sub.hwnd;
                let scale = st.dpi / 96.0;
                let lx = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);

                if is_sub {
                    let hov = TrayMenuState::hit_test_dip(&st.sub_items, lx, ly);
                    if st.sub_hover != hov {
                        st.sub_hover = hov;
                        st.paint_surface(true);
                    }
                } else {
                    let hov = TrayMenuState::hit_test_dip(&st.main_items, lx, ly);
                    if st.main_hover != hov {
                        st.main_hover = hov;
                        if let Some(i) = hov {
                            let is_notifs = matches!(
                                st.main_items.get(i),
                                Some(TrayItem::Command { has_sub: true, .. })
                            );
                            if is_notifs {
                                st.show_sub(i);
                            } else {
                                st.hide_sub();
                            }
                        } else {
                            st.hide_sub();
                        }
                        st.paint_surface(false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut st) = cell.try_borrow_mut() {
                let is_sub = hwnd == st.sub.hwnd;
                if is_sub {
                    if st.sub_hover.take().is_some() {
                        st.paint_surface(true);
                    }
                } else if !st.sub_visible && st.main_hover.take().is_some() {
                    st.paint_surface(false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            if let Ok(mut st) = cell.try_borrow_mut() {
                let is_sub = hwnd == st.sub.hwnd;
                let scale = st.dpi / 96.0;
                let lx = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                let items = if is_sub { &st.sub_items } else { &st.main_items };
                if let Some(idx) = TrayMenuState::hit_test_dip(items, lx, ly) {
                    if let Some(TrayItem::Command { id, has_sub, .. }) = items.get(idx).cloned() {
                        if has_sub {
                            st.show_sub(idx);
                            return LRESULT(0);
                        }
                        if id != 0 {
                            let owner = st.owner_hwnd;
                            st.close_all();
                            let _ = PostMessageW(Some(owner), WM_COMMAND, WPARAM(id), LPARAM(0));
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE.0 as usize {
                if let Ok(mut st) = cell.try_borrow_mut() {
                    st.close_all();
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let code = (wparam.0 & 0xFFFF) as u32;
            if code == WA_INACTIVE {
                let next_hw = HWND(lparam.0 as *mut _);
                if let Ok(mut st) = cell.try_borrow_mut() {
                    if next_hw != st.main.hwnd && next_hw != st.sub.hwnd {
                        st.close_all();
                    }
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn write_wstr(dst: &mut [u16], src: &str) {
    dst.fill(0);
    let max_chars = dst.len().saturating_sub(1);
    for (i, u) in src.encode_utf16().take(max_chars).enumerate() {
        dst[i] = u;
    }
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let len_sq = abx * abx + aby * aby;
    let t = if len_sq > 0.0 {
        (((px - ax) * abx + (py - ay) * aby) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (px - (ax + abx * t)).hypot(py - (ay + aby * t))
}

fn sdf_alert_bell_glyph(px: f32, py: f32) -> f32 {
    // Crisp Fluent outline bell: top handle, dome+flared body, bottom rim bar, and clapper dot
    let half_w = 1.05f32;
    // Top loop dot at (16, 8.6)
    let top_knob = (px - 16.0).hypot(py - 8.6) - 1.25;
    // Dome arc + side walls: left wall (11.5, 13.8)->(10.0, 19.2), right wall (20.5, 13.8)->(22.0, 19.2), top curve via 3 segments
    let s1 = dist_to_segment(px, py, 11.5, 14.0, 10.0, 19.0) - half_w;
    let s2 = dist_to_segment(px, py, 20.5, 14.0, 22.0, 19.0) - half_w;
    let d_arc = ((px - 16.0).hypot(py - 14.0) - 4.5).abs() - half_w;
    let arc = if py <= 14.2 { d_arc } else { 99.0 };
    // Base horizontal bar (9.2, 19.2) -> (22.8, 19.2)
    let base = dist_to_segment(px, py, 9.2, 19.2, 22.8, 19.2) - half_w;
    // Bottom clapper dot at (16, 22.4)
    let clapper = (px - 16.0).hypot(py - 22.4) - 1.5;

    top_knob.min(s1.min(s2.min(arc.min(base.min(clapper)))))
}

fn sdf_monitoring_pulse_glyph(px: f32, py: f32) -> f32 {
    // Live price-monitoring pulse waveform (bold crisp rounded strokes)
    let r = 1.20f32;
    let pts = [
        (7.5f32, 16.8f32),
        (11.2, 16.8),
        (14.0, 10.4),
        (17.4, 21.8),
        (20.2, 14.6),
        (24.5, 14.6),
    ];
    let mut best = 999.0f32;
    for w in pts.windows(2) {
        best = best.min(dist_to_segment(px, py, w[0].0, w[0].1, w[1].0, w[1].1) - r);
    }
    best
}

fn create_glyph_badge_icon(is_new_message: bool) -> Option<HICON> {
    const SIZE: usize = 32;
    const SUB: usize = 4;
    const INV_SUB: f32 = 1.0 / SUB as f32;
    const INV_CNT: f32 = 1.0 / (SUB * SUB) as f32;

    unsafe {
        let hdc = CreateCompatibleDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE as i32,
                biHeight: -(SIZE as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbm_color = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let _old = SelectObject(hdc, hbm_color.into());
        if !bits.is_null() {
            let slice = std::slice::from_raw_parts_mut(bits as *mut u32, SIZE * SIZE);
            // Gradient Fluent palette: Emerald Green for Monitoring Pulse; Warm Coral-Orange for Unread Alert Bell
            let (top_rgb, bot_rgb) = if is_new_message {
                ((251.0f32 / 255.0, 113.0f32 / 255.0, 36.0f32 / 255.0),
                 (220.0f32 / 255.0, 76.0f32 / 255.0, 14.0f32 / 255.0))
            } else {
                ((34.0f32 / 255.0, 197.0f32 / 255.0, 94.0f32 / 255.0),
                 (16.0f32 / 255.0, 137.0f32 / 255.0, 62.0f32 / 255.0))
            };
            let center = SIZE as f32 / 2.0;
            let radius = 14.5f32;
            for y in 0..SIZE {
                for x in 0..SIZE {
                    let (mut acc_r, mut acc_g, mut acc_b, mut acc_a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                    for sy in 0..SUB {
                        let py = y as f32 + (sy as f32 + 0.5) * INV_SUB;
                        let grad_t = ((py - (center - radius)) / (radius * 2.0)).clamp(0.0, 1.0);
                        let bg_r = top_rgb.0 + (bot_rgb.0 - top_rgb.0) * grad_t;
                        let bg_g = top_rgb.1 + (bot_rgb.1 - top_rgb.1) * grad_t;
                        let bg_b = top_rgb.2 + (bot_rgb.2 - top_rgb.2) * grad_t;
                        for sx in 0..SUB {
                            let px = x as f32 + (sx as f32 + 0.5) * INV_SUB;
                            let radial = (px - center).hypot(py - center);
                            let dist_c = radial - radius;
                            let bg_cov = (0.5 - dist_c * 2.0).clamp(0.0, 1.0);
                            let mut sr = bg_r * bg_cov;
                            let mut sg = bg_g * bg_cov;
                            let mut sb = bg_b * bg_cov;
                            let mut sa = bg_cov;

                            // Subtle 1px dark outer separation rim + 1px soft white top highlight so it pops cleanly on white bubble & taskbar
                            let dist_rim = (radial - (radius - 0.65)).abs() - 0.65;
                            let rim_cov = (0.5 - dist_rim * 2.0).clamp(0.0, 1.0) * 0.22;
                            if rim_cov > 0.0 {
                                let inv = 1.0 - rim_cov;
                                sr = rim_cov + sr * inv;
                                sg = rim_cov + sg * inv;
                                sb = rim_cov + sb * inv;
                                sa = rim_cov + sa * inv;
                            }

                            let dist_g = if is_new_message {
                                sdf_alert_bell_glyph(px, py)
                            } else {
                                sdf_monitoring_pulse_glyph(px, py)
                            };
                            let glyph_cov = (0.5 - dist_g * 2.0).clamp(0.0, 1.0);
                            if glyph_cov > 0.0 {
                                let inv = 1.0 - glyph_cov;
                                sr = glyph_cov + sr * inv;
                                sg = glyph_cov + sg * inv;
                                sb = glyph_cov + sb * inv;
                                sa = glyph_cov + sa * inv;
                            }
                            acc_r += sr;
                            acc_g += sg;
                            acc_b += sb;
                            acc_a += sa;
                        }
                    }
                    let out_r = (acc_r * INV_CNT * 255.0).round().clamp(0.0, 255.0) as u32;
                    let out_g = (acc_g * INV_CNT * 255.0).round().clamp(0.0, 255.0) as u32;
                    let out_b = (acc_b * INV_CNT * 255.0).round().clamp(0.0, 255.0) as u32;
                    let out_a = (acc_a * INV_CNT * 255.0).round().clamp(0.0, 255.0) as u32;
                    slice[y * SIZE + x] = (out_a << 24) | (out_r << 16) | (out_g << 8) | out_b;
                }
            }
        }
        let hbm_mask = CreateBitmap(SIZE as i32, SIZE as i32, 1, 1, None);
        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&ii).ok();
        let _ = DeleteObject(hbm_color.into());
        let _ = DeleteObject(hbm_mask.into());
        let _ = DeleteDC(hdc);
        icon
    }
}

pub fn pick_audio_file(owner: HWND) -> Option<String> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        dlg.SetOptions(FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST).ok()?;
        let n1 = HSTRING::from("Audio Files (*.wav;*.mp3;*.m4a;*.wma)");
        let p1 = HSTRING::from("*.wav;*.mp3;*.m4a;*.wma");
        let spec = [COMDLG_FILTERSPEC {
            pszName: PCWSTR(n1.as_ptr()),
            pszSpec: PCWSTR(p1.as_ptr()),
        }];
        let _ = dlg.SetFileTypes(&spec);
        if dlg.Show(Some(owner)).is_err() {
            return None;
        }
        let item = dlg.GetResult().ok()?;
        let pw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = pw.to_string().ok();
        CoTaskMemFree(Some(pw.0 as _));
        s
    }
}

pub fn pick_save_csv_file(owner: HWND, default_name: &str) -> Option<String> {
    unsafe {
        let dlg: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL).ok()?;
        dlg.SetOptions(FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT).ok()?;
        let n1 = HSTRING::from("CSV (*.csv)");
        let p1 = HSTRING::from("*.csv");
        let spec = [COMDLG_FILTERSPEC {
            pszName: PCWSTR(n1.as_ptr()),
            pszSpec: PCWSTR(p1.as_ptr()),
        }];
        let _ = dlg.SetFileTypes(&spec);
        let def_w = HSTRING::from(default_name);
        let _ = dlg.SetFileName(&def_w);
        let ext_w = HSTRING::from("csv");
        let _ = dlg.SetDefaultExtension(&ext_w);
        if dlg.Show(Some(owner)).is_err() {
            return None;
        }
        let item = dlg.GetResult().ok()?;
        let pw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = pw.to_string().ok();
        CoTaskMemFree(Some(pw.0 as _));
        s
    }
}
