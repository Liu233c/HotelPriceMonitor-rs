use crate::core::{app_data_dir, i18n, logger, settings, stores::{self, PriceDropRecord, ProxyNode, ProxyScheme, ProxyStrategy}};
use crate::ctrip::{profile, rooms, search, session};
use crate::push::{alert, gotify, notify, toast};
use crate::tray::{
    pick_audio_file, pick_save_csv_file, TrayManager, CMD_TRAY_EXIT, CMD_TRAY_REFRESH,
    CMD_TRAY_SHOW, CMD_TRAY_TOGGLE_GOTIFY_NOTIFY, CMD_TRAY_TOGGLE_MONITOR,
    CMD_TRAY_TOGGLE_SYS_NOTIFY, WM_TRAY_CALLBACK,
};
use crate::ui::anim::{is_stagger_active, Curve, GrowlKind, Tween};
use crate::ui::gfx::{fetch_and_decode_image, FontKind, Gfx, Rect, TextAlign, VAlign};
use crate::ui::overlays;
use crate::ui::pages::{accounts, history, price_monitor, push, settings as settings_page};
use crate::ui::state::{
    format_compact_num, Action, AppEvent, AppState, ComboKind, ConversionPromptItem, HitRegistry,
    ModalKind, MonitorGroupResult, MonitorSubView, NavPage, RoomImgAnim, SearchDropMode,
    SettingToggleKind, TeachingTipKind, TeachingTipPlacement,
};
use crate::ui::text_input::{InputId, NativeEditHost, WM_EDIT_BLUR, WM_EDIT_REDRAW, WM_EDIT_SPECIAL_KEY};
use crate::ui::theme::{palette, resolve_is_dark, with_alpha, ThemePalette};
use crate::webview::{
    self, WebViewHost, WM_WEBVIEW_EVENT, WV_EVT_COOKIES_READY, WV_EVT_FAILED, WV_EVT_NAV_DONE,
    WV_EVT_READY, WV_EVT_SNAPSHOT_READY, WvCookiesPayload, WvSnapshotPayload,
};
use chrono::{Datelike, Local, NaiveDate};
use rand::seq::SliceRandom;
use rand::Rng;
use std::collections::BTreeSet;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{self as tokio_mpsc, UnboundedReceiver};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmFlush, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE,
    DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, FillRect, GetMonitorInfoW, GetStockObject, MonitorFromWindow,
    UpdateWindow, BLACK_BRUSH, HBRUSH, HDC, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN,
    VK_ESCAPE, VK_RETURN, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_APP_EVENT: u32 = WM_APP + 1;
pub const WM_VSYNC_TICK: u32 = WM_APP + 4;
const IDT_PERIODIC: usize = 2;
const IDT_SEARCH_DEBOUNCE: usize = 3;
const IDT_CARET_BLINK: usize = 7;

struct VsyncPacer {
    active: Arc<(Mutex<bool>, Condvar)>,
    tick_pending: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl VsyncPacer {
    fn new(hwnd_raw: usize) -> Self {
        let active = Arc::new((Mutex::new(false), Condvar::new()));
        let tick_pending = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));

        let act_c = Arc::clone(&active);
        let pend_c = Arc::clone(&tick_pending);
        let stop_c = Arc::clone(&stop);

        let thread = std::thread::Builder::new()
            .name("dwm-vsync-pacer".into())
            .spawn(move || {
                while !stop_c.load(Ordering::Acquire) {
                    {
                        let (lk, cvar) = &*act_c;
                        let mut g = lk.lock().unwrap();
                        while !*g && !stop_c.load(Ordering::Acquire) {
                            g = cvar.wait(g).unwrap();
                        }
                    }
                    if stop_c.load(Ordering::Acquire) {
                        break;
                    }
                    let flushed = unsafe { DwmFlush().is_ok() };
                    if !flushed {
                        std::thread::sleep(Duration::from_millis(8));
                    }
                    if stop_c.load(Ordering::Acquire) {
                        break;
                    }
                    if !pend_c.swap(true, Ordering::AcqRel) {
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(hwnd_raw as _)),
                                WM_VSYNC_TICK,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
            })
            .ok();

        Self {
            active,
            tick_pending,
            stop,
            thread,
        }
    }

    fn set_active(&self, on: bool) {
        let (lk, cvar) = &*self.active;
        let mut g = lk.lock().unwrap();
        if *g != on {
            *g = on;
            if on {
                cvar.notify_one();
            }
        }
    }

    fn ack_tick(&self) {
        self.tick_pending.store(false, Ordering::Release);
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        {
            let (lk, cvar) = &*self.active;
            let mut g = lk.lock().unwrap();
            *g = false;
            cvar.notify_all();
        }
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

const WND_CLASS: &str = "HotelPriceMonitorRustWnd";
const TITLEBAR_H: f32 = 48.0;

#[inline]
fn search_popup_h(mode: SearchDropMode, recents: usize, results: usize) -> f32 {
    match mode {
        SearchDropMode::Hidden | SearchDropMode::Prompt | SearchDropMode::Searching | SearchDropMode::Empty => 52.0,
        SearchDropMode::Recent => 32.0 + (recents.clamp(1, 3) as f32) * 42.0 + 8.0,
        SearchDropMode::Results => (results.clamp(1, 6) as f32) * 42.0 + 8.0,
    }
}

fn post_event(tx: &Sender<AppEvent>, hwnd_raw: usize, ev: AppEvent) {
    let _ = tx.send(ev);
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd_raw as _)), WM_APP_EVENT, WPARAM(0), LPARAM(0));
    }
}

fn loword_i16(lp: LPARAM) -> i16 {
    (lp.0 & 0xFFFF) as u16 as i16
}

fn hiword_i16(lp: LPARAM) -> i16 {
    ((lp.0 >> 16) & 0xFFFF) as u16 as i16
}

pub struct MainWindow {
    hwnd: HWND,
    gfx: Gfx,
    st: AppState,
    evt_rx: Receiver<AppEvent>,
    hits: HitRegistry,
    edit_host: NativeEditHost,
    webview: WebViewHost,
    tray: TrayManager,
    vsync: VsyncPacer,
    dpi: f32,
    dirty: bool,
    last_render_at: Instant,
    last_anim_tick: Instant,
    anim_burst_frames: u32,
    anim_burst_start: Instant,
    anim_draw_sum_ms: f64,
    was_animating: bool,
    tracking_leave: bool,
    mouse_down_action: Option<Action>,
    close_confirmed: bool,
    cloaked: bool,
    mica_enabled: bool,
    last_pane_auto_w: f32,
    cookie_poll_tick: u32,
}

impl MainWindow {
    pub fn run(rt: tokio::runtime::Handle) -> windows::core::Result<()> {
        let cls_name = HSTRING::from(WND_CLASS);
        let hinst = unsafe { GetModuleHandleW(None)? };
        let hicon = unsafe {
            LoadImageW(Some(hinst.into()), PCWSTR(1 as _), IMAGE_ICON, 0, 0, LR_DEFAULTSIZE | LR_SHARED)
                .ok()
                .map(|h| HICON(h.0))
                .unwrap_or_default()
        };

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(Self::wnd_proc),
            hInstance: hinst.into(),
            hIcon: hicon,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            hbrBackground: unsafe { HBRUSH(GetStockObject(BLACK_BRUSH).0) },
            lpszClassName: PCWSTR(cls_name.as_ptr()),
            hIconSm: hicon,
            ..Default::default()
        };
        unsafe {
            RegisterClassExW(&wc);
        }

        let cfg = settings::get();
        let sys_dpi = unsafe { GetDpiForSystem() as f32 }.max(96.0);
        let sys_scale = sys_dpi / 96.0;
        let mut wa = RECT::default();
        unsafe {
            let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as *mut _), Default::default());
        }
        let max_w = (wa.right - wa.left).max(800);
        let max_h = (wa.bottom - wa.top).max(600);
        let (req_w, req_h) = if cfg.has_saved_window_size {
            (cfg.window_width.clamp(800, max_w), cfg.window_height.clamp(600, max_h))
        } else {
            (
                ((1280.0 * sys_scale).round() as i32).clamp(900, max_w),
                ((820.0 * sys_scale).round() as i32).clamp(640, max_h),
            )
        };
        let sx = wa.left + ((wa.right - wa.left - req_w) / 2).max(0);
        let sy = wa.top + ((wa.bottom - wa.top - req_h) / 2).max(0);

        let title = HSTRING::from(i18n::get("MainWindow.Title"));
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                &cls_name,
                &title,
                WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0),
                sx,
                sy,
                req_w,
                req_h,
                None,
                None,
                Some(hinst.into()),
                None,
            )?
        };

        // Cloak briefly until the first Direct2D frame is presented cleanly (zero white flash)
        let cloak_val: u32 = 1;
        let mica_enabled = unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(13), // DWMWA_CLOAK
                &cloak_val as *const _ as *const _,
                4,
            );
            let corner_pref: u32 = 2; // DWMWCP_ROUND
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(33), // DWMWA_WINDOW_CORNER_PREFERENCE
                &corner_pref as *const _ as *const _,
                4,
            );
            let margins = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
            let backdrop: u32 = 2; // DWMSBT_MAINWINDOW (Windows 11 System Mica)
            let mut mica_enabled = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(38), // DWMWA_SYSTEMBACKDROP_TYPE
                &backdrop as *const _ as *const _,
                4,
            )
            .is_ok();
            if !mica_enabled {
                let legacy_mica: u32 = 1; // DWMWA_MICA_EFFECT (Win11 21H2)
                mica_enabled = DwmSetWindowAttribute(
                    hwnd,
                    DWMWINDOWATTRIBUTE(1029),
                    &legacy_mica as *const _ as *const _,
                    4,
                )
                .is_ok();
            }
            logger::info(if mica_enabled {
                "System backdrop: Mica (DWMWA_SYSTEMBACKDROP_TYPE)"
            } else {
                "System backdrop: solid fallback"
            });
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            mica_enabled
        };

        let dpi = unsafe { GetDpiForWindow(hwnd) as f32 }.max(96.0);
        let gfx = Gfx::new(hwnd, dpi)?;
        let (evt_tx, evt_rx) = mpsc::channel();
        let mut st = AppState::new(rt, evt_tx, hwnd);
        st.is_dark = resolve_is_dark();

        let pal = palette(st.is_dark);
        let edit_host = NativeEditHost::new(hwnd, dpi, &pal);
        let valid_ids: Vec<String> = session::get_saved_accounts()
            .into_iter()
            .map(|a| a.id)
            .collect();
        webview::cleanup_unused_profiles(&valid_ids);
        let init_profile = {
            let aid = session::active_account_id();
            if aid.is_empty() {
                webview::new_ephemeral_profile_key()
            } else {
                aid
            }
        };
        let webview = WebViewHost::new(hwnd, init_profile);
        let tray = TrayManager::new(hwnd);
        st.rt.spawn_blocking(|| {
            toast::prewarm_registration();
        });

        let dark_val: u32 = if st.is_dark { 1 } else { 0 };
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_val as *const _ as *const _,
                4,
            );
        }

        let now = Instant::now();
        let mut app = Box::new(Self {
            hwnd,
            gfx,
            st,
            evt_rx,
            hits: HitRegistry::default(),
            edit_host,
            webview,
            tray,
            vsync: VsyncPacer::new(hwnd.0 as usize),
            dpi,
            dirty: false,
            last_render_at: now - Duration::from_secs(1),
            last_anim_tick: now,
            anim_burst_frames: 0,
            anim_burst_start: now,
            anim_draw_sum_ms: 0.0,
            was_animating: false,
            tracking_leave: false,
            mouse_down_action: None,
            close_confirmed: false,
            cloaked: true,
            mica_enabled,
            last_pane_auto_w: req_w as f32,
            cookie_poll_tick: 0,
        });

        app.startup_init();

        let raw_ptr = Box::into_raw(app);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);
            SetTimer(Some(hwnd), IDT_PERIODIC, 1000, None);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = UpdateWindow(hwnd);
            (&mut *raw_ptr).render();
        }

        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(raw_ptr));
        }
        Ok(())
    }

    fn startup_init(&mut self) {
        if !settings::is_privacy_accepted() {
            self.st.show_modal(ModalKind::PrivacyConsent);
        } else {
            self.check_expired_rooms();
            self.maybe_schedule_onboarding();
        }

        if session::is_signed_in() {
            self.start_load_profile();
        }
        if !self.st.watched_rooms.is_empty() && settings::is_privacy_accepted() {
            // Do not auto-toggle monitoring on unless user clicks start, or mirror saved state cleanly
            self.tray.update_tooltip(false, self.st.watched_rooms.len());
        }
    }

    fn maybe_schedule_onboarding(&mut self) {
        if !stores::is_onboarding_completed() && !self.st.onboarding_active && self.st.onboarding_pending_start.is_none() {
            self.st.onboarding_pending_start = Some(Instant::now() + Duration::from_millis(800));
        }
    }

    fn open_onboarding_step(&mut self, step: u8) {
        if !self.st.onboarding_active {
            return;
        }
        if step >= 7 {
            self.complete_onboarding();
            return;
        }
        self.st.onboarding_step = step as i32;
        if step >= 5 {
            if self.st.active_page != NavPage::Monitor {
                self.st.navigate_to(NavPage::Monitor, false);
            }
            if self.st.monitor_subview != MonitorSubView::Monitoring {
                self.st.switch_subview(MonitorSubView::Monitoring, false);
                self.st.onboarding_step_delay = Some((step, Instant::now() + Duration::from_millis(320)));
                return;
            }
        } else {
            if self.st.active_page != NavPage::Monitor {
                self.st.navigate_to(NavPage::Monitor, false);
            }
            if self.st.monitor_subview != MonitorSubView::Query {
                self.st.switch_subview(MonitorSubView::Query, false);
                self.st.onboarding_step_delay = Some((step, Instant::now() + Duration::from_millis(240)));
                return;
            }
        }
        let (anchor, placement) = match step {
            0 => (self.st.nav_accounts_anchor, TeachingTipPlacement::Right),
            1 => (self.st.search_popup.anchor, TeachingTipPlacement::Bottom),
            2 => (self.st.checkin_anchor, TeachingTipPlacement::Bottom),
            3 => (self.st.fetch_btn_anchor, TeachingTipPlacement::Bottom),
            4 => (self.st.monitor_tab_anchor, TeachingTipPlacement::Bottom),
            5 => (self.st.expected_price_anchor, TeachingTipPlacement::Bottom),
            _ => (self.st.monitor_toggle_anchor, TeachingTipPlacement::Top),
        };
        if anchor.w <= 0.0 || anchor.h <= 0.0 {
            self.complete_onboarding();
            return;
        }
        self.st.teaching_tip.open(TeachingTipKind::Onboarding(step), anchor, placement);
    }

    fn complete_onboarding(&mut self) {
        self.st.onboarding_active = false;
        self.st.onboarding_step = -1;
        self.st.onboarding_pending_start = None;
        self.st.onboarding_step_delay = None;
        if matches!(self.st.teaching_tip.active, Some(TeachingTipKind::Onboarding(_))) {
            self.st.teaching_tip.close();
        }
        stores::mark_onboarding_completed();
    }

    fn check_expired_rooms(&mut self) {
        let today = Local::now().date_naive();
        let removed = stores::remove_expired_watched_rooms(today);
        if !removed.is_empty() {
            self.st.reload_watched_and_select(None);
            let names: Vec<String> = removed
                .iter()
                .map(|r| format!("· {} ({})", r.name, r.check_in))
                .collect();
            let summary = format!(
                "{}\n{}",
                i18n::fmt("Price.ExpiredRoomsCleanedMessage", &[&removed.len().to_string()]),
                names.join("\n")
            );
            if self.st.modal.is_none() {
                self.st.show_modal(ModalKind::ExpiredRoomsCleaned { summary });
            }
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCALCSIZE && wparam.0 != 0 && lparam.0 != 0 {
            let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
            if IsZoomed(hwnd).as_bool() {
                let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                    params.rgrc[0] = mi.rcWork;
                }
            }
            return LRESULT(0);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Self;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let this = &mut *ptr;
        this.handle_msg(hwnd, msg, wparam, lparam)
    }

    fn client_logical_rect(&self) -> Rect {
        let (w, h) = self.gfx.logical_size();
        Rect::new(0.0, 0.0, w, h)
    }

    fn title_caption_rects(&self, w: f32) -> (Rect, Rect, Rect) {
        let bw = 46.0;
        let close_r = Rect::new(w - bw, 0.0, bw, TITLEBAR_H);
        let max_r = Rect::new(w - bw * 2.0, 0.0, bw, TITLEBAR_H);
        let min_r = Rect::new(w - bw * 3.0, 0.0, bw, TITLEBAR_H);
        (min_r, max_r, close_r)
    }

    fn handle_msg(&mut self, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_NCCALCSIZE => {
                    if wparam.0 != 0 && lparam.0 != 0 {
                        let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                        if IsZoomed(hwnd).as_bool() {
                            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                            let mut mi = MONITORINFO {
                                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                                ..Default::default()
                            };
                            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                                params.rgrc[0] = mi.rcWork;
                            }
                        }
                        return LRESULT(0);
                    }
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
                WM_NCHITTEST => {
                    let pt_screen = POINT {
                        x: loword_i16(lparam) as i32,
                        y: hiword_i16(lparam) as i32,
                    };
                    let mut pt_client = pt_screen;
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt_client);
                    let scale = self.dpi / 96.0;
                    let lx = pt_client.x as f32 / scale;
                    let ly = pt_client.y as f32 / scale;
                    let (w, h) = self.gfx.logical_size();

                    if !IsZoomed(hwnd).as_bool() {
                        let b = 6.0f32;
                        let left = lx < b;
                        let right = lx >= w - b;
                        let top = ly < 4.0;
                        let bottom = ly >= h - b;
                        if top && left {
                            return LRESULT(HTTOPLEFT as isize);
                        }
                        if top && right {
                            return LRESULT(HTTOPRIGHT as isize);
                        }
                        if bottom && left {
                            return LRESULT(HTBOTTOMLEFT as isize);
                        }
                        if bottom && right {
                            return LRESULT(HTBOTTOMRIGHT as isize);
                        }
                        if left {
                            return LRESULT(HTLEFT as isize);
                        }
                        if right {
                            return LRESULT(HTRIGHT as isize);
                        }
                        if top {
                            return LRESULT(HTTOP as isize);
                        }
                        if bottom {
                            return LRESULT(HTBOTTOM as isize);
                        }
                    }

                    if ly >= 0.0 && ly < TITLEBAR_H {
                        let back_r = Rect::new(6.0, 6.0, 36.0, 36.0);
                        let pane_r = Rect::new(46.0, 6.0, 36.0, 36.0);
                        let (min_r, max_r, close_r) = self.title_caption_rects(w);
                        if back_r.contains(lx, ly)
                            || pane_r.contains(lx, ly)
                            || min_r.contains(lx, ly)
                            || max_r.contains(lx, ly)
                            || close_r.contains(lx, ly)
                            || self.st.modal.is_some()
                        {
                            return LRESULT(HTCLIENT as isize);
                        }
                        return LRESULT(HTCAPTION as isize);
                    }
                    LRESULT(HTCLIENT as isize)
                }
                WM_SIZE => {
                    let nw = (lparam.0 & 0xFFFF) as u32;
                    let nh = ((lparam.0 >> 16) & 0xFFFF) as u32;
                    if nw > 0 && nh > 0 && wparam.0 != SIZE_MINIMIZED as usize {
                        let _ = self.gfx.resize(nw, nh, self.dpi);
                        let lw = nw as f32 / (self.dpi / 96.0);
                        if lw < 900.0 && self.last_pane_auto_w >= 900.0 && self.st.pane_open {
                            self.st.start_pane_anim(false);
                        } else if lw >= 900.0 && self.last_pane_auto_w < 900.0 && !self.st.pane_open {
                            self.st.start_pane_anim(true);
                        }
                        self.last_pane_auto_w = lw;
                        if !IsZoomed(hwnd).as_bool() {
                            settings::save_window_size(nw as i32, nh as i32);
                        }
                        self.render();
                    }
                    LRESULT(0)
                }
                WM_DPICHANGED => {
                    let new_dpi = (wparam.0 & 0xFFFF) as f32;
                    self.dpi = new_dpi.max(96.0);
                    let suggested = &*(lparam.0 as *const RECT);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    self.gfx.dpi = self.dpi;
                    let pal = palette(self.st.is_dark);
                    self.edit_host.apply_theme(self.dpi, &pal);
                    self.render();
                    LRESULT(0)
                }
                WM_SETTINGCHANGE => {
                    if settings::get().theme == "Default" {
                        self.apply_theme_to_window();
                        self.render();
                    }
                    LRESULT(0)
                }
                WM_ACTIVATE => {
                    let active = (wparam.0 & 0xFFFF) != WA_INACTIVE as usize;
                    if active {
                        self.tray.on_window_activated(self.st.monitoring);
                    }
                    if self.st.window_active != active {
                        self.st.window_active = active;
                        self.schedule_render();
                    }
                    LRESULT(0)
                }
                WM_ERASEBKGND => LRESULT(1),
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let hdc = BeginPaint(hwnd, &mut ps);
                    let _ = FillRect(hdc, &ps.rcPaint, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                    let _ = EndPaint(hwnd, &ps);
                    self.render();
                    LRESULT(0)
                }
                WM_MOUSEMOVE | WM_NCMOUSEMOVE => {
                    if msg == WM_NCMOUSEMOVE {
                        self.st.pointer_x = -1000.0;
                        self.st.pointer_y = -1000.0;
                        self.st.mouse_pos = None;
                    }
                    let (lx, ly) = if msg == WM_MOUSEMOVE {
                        let scale = self.dpi / 96.0;
                        let p = (loword_i16(lparam) as f32 / scale, hiword_i16(lparam) as f32 / scale);
                        self.st.mouse_pos = Some(p);
                        p
                    } else {
                        (-1000.0, -1000.0)
                    };
                    self.st.pointer_x = lx;
                    self.st.pointer_y = ly;
                    if msg == WM_MOUSEMOVE && !self.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        self.tracking_leave = TrackMouseEvent(&mut tme).is_ok();
                    }

                    let mut dirty = false;
                    if self.st.chart.dragging {
                        if self.st.chart.drag_move(lx) {
                            dirty = true;
                        }
                    } else if self.st.active_page == NavPage::Monitor
                        && self.st.monitor_subview == MonitorSubView::Monitoring
                        && !self.st.has_blocking_overlay()
                    {
                        if self.st.chart.update_hover(lx, ly) {
                            dirty = true;
                        }
                    }

                    let new_hov = self.hits.hit_test(lx, ly).cloned();
                    if new_hov != self.st.hover_action {
                        let now = Instant::now();
                        match &new_hov {
                            Some(Action::Nav(page)) => {
                                if self.st.nav_icon_hover_page != Some(*page) {
                                    self.st.nav_icon_hover_page = Some(*page);
                                    self.st.nav_icon_anims.insert(*page, now);
                                }
                            }
                            _ => {
                                self.st.nav_icon_hover_page = None;
                            }
                        }
                        self.st.set_hover_action(new_hov, now);
                        dirty = true;
                    }
                    if dirty {
                        self.schedule_render();
                    }
                    LRESULT(0)
                }
                WM_MOUSELEAVE => {
                    self.tracking_leave = false;
                    self.st.set_hover_action(None, Instant::now());
                    self.st.nav_icon_hover_page = None;
                    self.st.pointer_x = -1000.0;
                    self.st.pointer_y = -1000.0;
                    self.st.mouse_pos = None;
                    self.schedule_render();
                    LRESULT(0)
                }
                WM_LBUTTONDOWN => {
                    let scale = self.dpi / 96.0;
                    let lx = loword_i16(lparam) as f32 / scale;
                    let ly = hiword_i16(lparam) as f32 / scale;
                    self.st.pointer_x = lx;
                    self.st.pointer_y = ly;

                    if self.st.search_popup.anim.open
                        && !self.st.search_popup.anchor.contains(lx, ly)
                        && !self.st.search_popup.last_card_rect.contains(lx, ly)
                    {
                        self.st.search_popup.set_mode(SearchDropMode::Hidden, 56.0);
                    }

                    if let Some(plot) = self.hits.chart_plot_rect {
                        if plot.contains(lx, ly)
                            && !self.st.has_blocking_overlay()
                            && self.st.chart.begin_drag(lx, ly)
                        {
                            SetCapture(hwnd);
                            return LRESULT(0);
                        }
                    }

                    self.mouse_down_action = self.hits.hit_test(lx, ly).cloned();
                    self.st.pressed_action = self.mouse_down_action.clone();
                    let now_down = Instant::now();
                    match self.mouse_down_action {
                        Some(Action::TitleBack) if !self.st.back_stack.is_empty() => {
                            let cur = self.st.title_back_squeeze.value(now_down);
                            self.st.title_back_squeeze = Tween::new(cur, 1.0, 0, 160, Curve::EaseInOut);
                        }
                        Some(Action::TogglePane) => {
                            let cur = self.st.title_pane_sx.value(now_down);
                            self.st.title_pane_sx = Tween::new(cur, 0.52, 0, 160, Curve::EaseInOut);
                        }
                        _ => {}
                    }
                    let keep_focus = matches!(
                        self.mouse_down_action,
                        Some(Action::FocusInput(_) | Action::StepExpectedPrice(_))
                    ) || matches!(
                        (&self.mouse_down_action, self.edit_host.active),
                        (Some(Action::ClearInput(cid)), Some(aid)) if *cid == aid
                    ) || (self.mouse_down_action == Some(Action::Noop)
                        && self.edit_host.active == Some(InputId::ExpectedPrice));
                    if !keep_focus && self.edit_host.active.is_some() {
                        if self.st.teaching_tip.active == Some(TeachingTipKind::IntervalRisk) {
                            self.st.teaching_tip.close();
                        }
                        self.st.set_expected_spin_open(false);
                        self.edit_host.clear_focus_to_parent();
                    }
                    if self.st.teaching_tip.active.is_some()
                        && self.st.teaching_tip.is_light_dismiss()
                        && !self.st.teaching_tip.last_card_rect.contains(lx, ly)
                    {
                        self.st.teaching_tip.close();
                    }
                    self.render();
                    LRESULT(0)
                }
                WM_LBUTTONUP => {
                    if self.st.chart.dragging {
                        self.st.chart.end_drag();
                        let _ = ReleaseCapture();
                        self.render();
                        return LRESULT(0);
                    }
                    let scale = self.dpi / 96.0;
                    let lx = loword_i16(lparam) as f32 / scale;
                    let ly = hiword_i16(lparam) as f32 / scale;
                    let up_act = self.hits.hit_test(lx, ly).cloned();
                    let down_act = self.mouse_down_action.take();
                    self.st.pressed_action = None;
                    let now_up = Instant::now();
                    if down_act.is_some() && down_act == up_act {
                        if let Some(act) = up_act {
                            self.execute_action(act);
                        }
                    } else {
                        if self.st.title_back_squeeze.to > 0.01 {
                            let cur = self.st.title_back_squeeze.value(now_up);
                            self.st.title_back_squeeze = Tween::new(cur, 0.0, 0, 320, Curve::EaseInOut);
                        }
                        if self.st.title_pane_sx.to < 0.99 {
                            let cur = self.st.title_pane_sx.value(now_up);
                            self.st.title_pane_sx = Tween::new(cur, 1.0, 0, 320, Curve::EaseInOut);
                        }
                    }
                    self.render();
                    LRESULT(0)
                }
                WM_XBUTTONDOWN => {
                    let xb = (wparam.0 >> 16) & 0xFFFF;
                    if xb == XBUTTON1 as usize {
                        self.execute_action(Action::TitleBack);
                        self.render();
                        return LRESULT(1);
                    } else if xb == XBUTTON2 as usize {
                        self.execute_action(Action::TitleForward);
                        self.render();
                        return LRESULT(1);
                    }
                    LRESULT(0)
                }
                WM_MOUSEWHEEL => {
                    let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                    let mut dirty = false;
                    if self.st.active_page == NavPage::Monitor
                        && self.st.monitor_subview == MonitorSubView::Monitoring
                        && !self.st.has_blocking_overlay()
                    {
                        if let Some(plot) = self.hits.chart_plot_rect {
                            if plot.contains(self.st.pointer_x, self.st.pointer_y) {
                                dirty = self.st.chart.handle_wheel(delta, self.st.pointer_x);
                                if dirty {
                                    self.schedule_render();
                                    return LRESULT(0);
                                }
                            }
                        }
                    }

                    if !self.st.has_blocking_overlay() {
                        let step = -(delta as f32 / 120.0) * 84.0;
                        match self.st.active_page {
                            NavPage::Monitor => match self.st.monitor_subview {
                                MonitorSubView::Query => {
                                    let prev = self.st.query_scroll_target;
                                    self.st.query_scroll_target = (prev + step).clamp(0.0, self.st.query_scroll_max);
                                    dirty = (self.st.query_scroll_target - self.st.query_scroll).abs() > 0.1;
                                }
                                MonitorSubView::Monitoring => {
                                    let (w, _) = self.gfx.logical_size();
                                    if self.st.pointer_x >= w - 370.0 {
                                        let prev = self.st.monitor_settings_scroll_target;
                                        self.st.monitor_settings_scroll_target = (prev + step).clamp(0.0, self.st.monitor_settings_scroll_max);
                                        dirty = (self.st.monitor_settings_scroll_target - self.st.monitor_settings_scroll).abs() > 0.1;
                                    } else {
                                        let prev = self.st.watch_scroll_target;
                                        self.st.watch_scroll_target = (prev + step).clamp(0.0, self.st.watch_scroll_max);
                                        dirty = (self.st.watch_scroll_target - self.st.watch_scroll).abs() > 0.1;
                                    }
                                }
                            },
                            NavPage::Push => {
                                let prev = self.st.push_scroll_target;
                                self.st.push_scroll_target = (prev + step).clamp(0.0, self.st.push_scroll_max);
                                dirty = (self.st.push_scroll_target - self.st.push_scroll).abs() > 0.1;
                            }
                            NavPage::History => {
                                let prev = self.st.history_scroll_target;
                                self.st.history_scroll_target = (prev + step).clamp(0.0, self.st.history_scroll_max);
                                dirty = (self.st.history_scroll_target - self.st.history_scroll).abs() > 0.1;
                            }
                            NavPage::Settings => {
                                let prev = self.st.settings_scroll_target;
                                self.st.settings_scroll_target = (prev + step).clamp(0.0, self.st.settings_scroll_max);
                                dirty = (self.st.settings_scroll_target - self.st.settings_scroll).abs() > 0.1;
                            }
                            NavPage::Accounts => {
                                if session::is_signed_in() && !self.st.adding_account {
                                    let prev = self.st.accounts_scroll_target;
                                    self.st.accounts_scroll_target =
                                        (prev + step).clamp(0.0, self.st.accounts_scroll_max);
                                    dirty = (self.st.accounts_scroll_target
                                        - self.st.accounts_overflow_scroll)
                                        .abs()
                                        > 0.1;
                                }
                            }
                        }
                    }
                    if dirty {
                        self.schedule_render();
                    }
                    LRESULT(0)
                }
                WM_CTLCOLOREDIT => self.edit_host.handle_ctl_color_edit(HDC(wparam.0 as _)),
                WM_COMMAND => {
                    let hi = ((wparam.0 >> 16) & 0xFFFF) as u32;
                    let lo = wparam.0 & 0xFFFF;
                    if lparam.0 == self.edit_host.edit_hwnd.0 as isize && hi == EN_CHANGE {
                        if !self.edit_host.is_suppressed() {
                            self.edit_host.reset_caret_blink();
                            self.on_edit_text_changed();
                            self.render();
                        }
                        return LRESULT(0);
                    }
                    if hi == 0 {
                        match lo {
                            CMD_TRAY_SHOW => self.restore_from_tray(),
                            CMD_TRAY_TOGGLE_MONITOR => {
                                self.toggle_monitoring();
                                self.render();
                            }
                            CMD_TRAY_REFRESH => {
                                self.trigger_manual_refresh();
                                self.render();
                            }
                            CMD_TRAY_TOGGLE_SYS_NOTIFY => {
                                let next = !settings::get().system_notification_enabled;
                                settings::save_system_notification(next);
                                self.render();
                            }
                            CMD_TRAY_TOGGLE_GOTIFY_NOTIFY => {
                                let next = !settings::get().gotify_notification_enabled;
                                settings::save_gotify_enabled(next);
                                self.render();
                            }
                            CMD_TRAY_EXIT => {
                                self.close_confirmed = true;
                                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                            }
                            _ => {}
                        }
                    }
                    LRESULT(0)
                }
                WM_EDIT_REDRAW => {
                    if self.edit_host.active.is_some() {
                        self.edit_host.reset_caret_blink();
                        self.render();
                    }
                    LRESULT(0)
                }
                WM_EDIT_SPECIAL_KEY => {
                    self.handle_edit_special_key(wparam.0 as u16);
                    self.render();
                    LRESULT(0)
                }
                WM_EDIT_BLUR => {
                    if let Some(id) = self.edit_host.active {
                        if id == InputId::ExpectedPrice {
                            self.commit_expected_price_input();
                        } else if id == InputId::Interval {
                            self.commit_interval_input();
                        }
                    }
                    if self.st.teaching_tip.active == Some(TeachingTipKind::IntervalRisk) {
                        self.st.teaching_tip.close();
                    }
                    self.st.set_expected_spin_open(false);
                    let _ = KillTimer(Some(hwnd), IDT_CARET_BLINK);
                    self.edit_host.hide();
                    self.render();
                    LRESULT(0)
                }
                WM_APP_EVENT => {
                    self.drain_app_events();
                    self.schedule_render();
                    LRESULT(0)
                }
                WM_VSYNC_TICK => {
                    self.render();
                    self.vsync.ack_tick();
                    LRESULT(0)
                }
                WM_WEBVIEW_EVENT => {
                    match wparam.0 {
                        WV_EVT_READY => {
                            let restore = session::is_signed_in() && !self.st.adding_account;
                            self.webview.attach_controller(lparam.0, restore);
                        }
                        WV_EVT_FAILED => {}
                        WV_EVT_NAV_DONE => {
                            if lparam.0 as u64 == self.webview.env_generation {
                                self.webview.nav_completed = true;
                                if self.webview.visible && !self.st.has_blocking_overlay() {
                                    self.webview.capture_snapshot();
                                }
                                if !self.st.adding_account && session::is_signed_in() {
                                    self.webview.poll_cookies();
                                } else if self.st.adding_account {
                                    self.webview.poll_cookies();
                                }
                            }
                        }
                        WV_EVT_COOKIES_READY => {
                            if lparam.0 != 0 {
                                let boxed = Box::from_raw(lparam.0 as *mut WvCookiesPayload);
                                if boxed.gen == self.webview.env_generation {
                                    self.on_webview_cookies(boxed.cookies);
                                }
                            }
                        }
                        WV_EVT_SNAPSHOT_READY => {
                            if lparam.0 != 0 {
                                let boxed = Box::from_raw(lparam.0 as *mut WvSnapshotPayload);
                                if boxed.gen == self.webview.env_generation {
                                    self.webview.snapshot_in_flight = false;
                                    if !boxed.png.is_empty() {
                                        self.st.webview_snapshot = self.gfx.decode_bitmap_from_bytes(&boxed.png);
                                    }
                                    if let Some((modal, _)) = self.st.pending_modal_after_snapshot.take() {
                                        self.st.show_modal(modal);
                                    }
                                }
                            } else {
                                self.webview.snapshot_in_flight = false;
                            }
                        }
                        _ => {}
                    }
                    self.render();
                    LRESULT(0)
                }
                WM_TRAY_CALLBACK => {
                    let ev = (lparam.0 & 0xFFFF) as u32;
                    match ev {
                        WM_LBUTTONUP | WM_LBUTTONDBLCLK => self.restore_from_tray(),
                        WM_RBUTTONUP => {
                            self.tray.show_context_menu(self.st.is_dark, self.st.monitoring, session::is_signed_in(), self.dpi);
                        }
                        _ => {}
                    }
                    LRESULT(0)
                }
                x if x == toast::WM_TOAST_ACTIVATED => {
                    self.restore_from_tray();
                    if wparam.0 == 1 {
                        self.st.navigate_to(NavPage::Accounts, true);
                        self.schedule_render();
                    }
                    LRESULT(0)
                }
                WM_TIMER => {
                    match wparam.0 {
                        IDT_PERIODIC => {
                            self.on_periodic_tick();
                        }
                        IDT_SEARCH_DEBOUNCE => {
                            let _ = KillTimer(Some(hwnd), IDT_SEARCH_DEBOUNCE);
                            self.launch_hotel_search();
                            self.render();
                        }
                        IDT_CARET_BLINK => {
                            if self.edit_host.active.is_none() {
                                let _ = KillTimer(Some(hwnd), IDT_CARET_BLINK);
                            } else if self.edit_host.last_caret_reset.elapsed() >= Duration::from_millis(480) {
                                self.edit_host.caret_visible = !self.edit_host.caret_visible;
                                self.render();
                            }
                        }
                        _ => {}
                    }
                    LRESULT(0)
                }
                WM_CLOSE => {
                    let cfg = settings::get();
                    if !self.close_confirmed {
                        if !cfg.close_behavior_chosen {
                            self.st.show_modal(ModalKind::CloseBehavior { remember: true });
                            self.render();
                            return LRESULT(0);
                        }
                        if cfg.close_to_tray {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                            self.edit_host.hide();
                            return LRESULT(0);
                        }
                    }
                    self.shutdown();
                    DestroyWindow(hwnd).ok();
                    LRESULT(0)
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
    }

    fn restore_from_tray(&mut self) {
        unsafe {
            if !IsWindowVisible(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_SHOW);
            }
            if IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.tray.on_window_activated(self.st.monitoring);
        self.render();
    }

    fn shutdown(&mut self) {
        self.vsync.shutdown();
        unsafe {
            let _ = KillTimer(Some(self.hwnd), IDT_PERIODIC);
            let _ = KillTimer(Some(self.hwnd), IDT_SEARCH_DEBOUNCE);
        }
        self.st.monitoring = false;
        if let Some(ref tx) = self.st.monitor_wake_tx {
            let _ = tx.send(());
        }
        self.webview.close();
        self.edit_host.destroy();
    }

    fn apply_theme_to_window(&mut self) {
        self.st.is_dark = resolve_is_dark();
        let pal = palette(self.st.is_dark);
        self.edit_host.apply_theme(self.dpi, &pal);
        let dark_val: u32 = if self.st.is_dark { 1 } else { 0 };
        unsafe {
            let _ = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_val as *const _ as *const _,
                4,
            );
        }
    }

    fn on_periodic_tick(&mut self) {
        let now = Instant::now();
        let prev_len = self.st.growl.items.len();
        let growl_anim = self.st.growl.tick(now, self.st.mouse_pos);

        self.cookie_poll_tick = self.cookie_poll_tick.wrapping_add(1);
        if self.st.active_page == NavPage::Accounts
            && self.webview.ready
            && self.webview.nav_completed
            && self.cookie_poll_tick % 2 == 0
        {
            self.webview.poll_cookies();
            if self.webview.visible && !self.st.has_blocking_overlay() {
                self.webview.capture_snapshot();
            }
        }

        if self.st.teaching_tip.active == Some(TeachingTipKind::QueryRateLimit)
            && self
                .st
                .last_room_query_at
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
        {
            self.st.teaching_tip.close();
        }

        if self.st.monitoring
            || self.st.teaching_tip.active == Some(TeachingTipKind::QueryRateLimit)
            || growl_anim
            || self.st.growl.items.len() != prev_len
            || self.st.pending_modal_after_snapshot.is_some()
            || self.st.onboarding_pending_start.is_some()
            || self.st.onboarding_step_delay.is_some()
        {
            self.render();
        }
    }

    fn schedule_render(&mut self) {
        self.dirty = true;
        self.vsync.set_active(true);
        if self.last_render_at.elapsed() >= Duration::from_millis(12) {
            self.render();
        }
    }

    fn render(&mut self) {
        let now = Instant::now();
        let draw_t0 = now;
        let dt = now.saturating_duration_since(self.last_anim_tick).as_secs_f32();
        self.last_anim_tick = now;
        self.dirty = false;
        self.last_render_at = now;

        let scroll_anim = self.st.step_smooth_scroll(dt);

        // Check if staggered room-card exit finished
        if self.st.exiting_cards && now.saturating_duration_since(self.st.exit_start) >= Duration::from_millis(240) {
            self.st.exiting_cards = false;
            if let Some((ver, hid, cin, cout, res)) = self.st.exit_pending_rooms.take() {
                self.finish_rooms_fetched(ver, hid, cin, cout, res);
            } else if self.st.fetching_rooms {
                self.st.ring_opacity = Tween::new(self.st.ring_opacity.value(now), 1.0, 0, 300, Curve::EaseInOut);
                self.st.ring_scale = Tween::new(0.86, 1.0, 0, 300, Curve::EaseInOut);
            }
        }
        if self.st.card_enter_active && now.saturating_duration_since(self.st.card_enter_start) >= Duration::from_millis(550) {
            self.st.card_enter_active = false;
        }
        if let Some((_, t0)) = self.st.pending_modal_after_snapshot {
            if now.saturating_duration_since(t0) >= Duration::from_millis(120) {
                if let Some((modal, _)) = self.st.pending_modal_after_snapshot.take() {
                    self.st.show_modal(modal);
                }
            }
        }
        if let Some(t_start) = self.st.onboarding_pending_start {
            if now >= t_start {
                self.st.onboarding_pending_start = None;
                if !stores::is_onboarding_completed() && self.st.modal.is_none() {
                    self.st.onboarding_active = true;
                    self.open_onboarding_step(0);
                }
            }
        }
        if let Some((step, t_at)) = self.st.onboarding_step_delay {
            if now >= t_at {
                self.st.onboarding_step_delay = None;
                if self.st.onboarding_active {
                    self.open_onboarding_step(step);
                }
            }
        }
        let _ = self.st.growl.tick(now, self.st.mouse_pos);

        let pal = palette(self.st.is_dark);

        self.hits.clear();
        self.st.prune_settled_hover_tweens(now);
        self.hits.sync_hover_factors(&self.st.hover_tweens, now);
        let client = self.client_logical_rect();
        let pane_w = self.st.pane_width.value(now);

        self.gfx.ensure_shadows(self.st.is_dark);
        self.gfx.begin_draw();
        unsafe {
            let clear_col = if self.mica_enabled {
                crate::ui::theme::rgba(0, 0, 0, 0)
            } else {
                pal.bg_fallback
            };
            self.gfx.dc.Clear(Some(&clear_col));
        }

        // 1. Custom 48px TitleBar
        self.draw_titlebar(&pal, client.w, pane_w, now);

        // 2. Navigation Pane
        self.draw_nav_pane(&pal, client, pane_w, now);

        // 3. Content area (WinUI 3 NavigationView rounded LayerFillColorDefault backdrop over Mica)
        let content = Rect::new(
            pane_w,
            TITLEBAR_H,
            (client.w - pane_w).max(200.0),
            (client.h - TITLEBAR_H).max(200.0),
        );
        self.gfx.fill_top_left_rounded(content, 8.0, pal.layer_bg);
        self.gfx.stroke_top_left_rounded_edge(content, 8.0, pal.nav_content_border);
        let page_y = self.st.page_enter_y.value(now);
        let page_alpha = self.st.page_enter_alpha.value(now);
        self.gfx.push_clip(content);
        let page_guard = self
            .gfx
            .push_transform_opacity(content, 0.0, page_y, 1.0, 1.0, content.x, content.y, page_alpha);
        match self.st.active_page {
            NavPage::Monitor => price_monitor::draw(&mut self.gfx, &mut self.st, &mut self.hits, &mut self.edit_host, &pal, content, now),
            NavPage::Accounts => {
                if !self.webview.init_started && (!session::is_signed_in() || self.st.adding_account) {
                    self.webview.ensure_started();
                }
                accounts::draw(&mut self.gfx, &mut self.st, &mut self.hits, &pal, &self.webview, content, now);
            }
            NavPage::Push => push::draw(&mut self.gfx, &mut self.st, &mut self.hits, &mut self.edit_host, &pal, content, now),
            NavPage::History => history::draw(&mut self.gfx, &mut self.st, &mut self.hits, &pal, content, now),
            NavPage::Settings => settings_page::draw(&mut self.gfx, &mut self.st, &mut self.hits, &pal, content, now),
        }
        self.gfx.pop_transform_opacity(page_guard);
        self.gfx.pop_clip();

        // 4. Overlays (Popups, Modals, Growls)
        overlays::draw(&mut self.gfx, &mut self.st, &mut self.hits, &mut self.edit_host, &pal, client, now);

        let _ = self.gfx.end_draw();

        // Sync WebView2 bounds (always hidden when away from Accounts, transitioning pages, or overlay is blocking!)
        let show_wv = self.st.active_page == NavPage::Accounts
            && !self.st.page_enter_y.is_active(now)
            && !self.st.has_blocking_overlay()
            && self.webview.ready
            && self.webview.nav_completed
            && (!session::is_signed_in() || self.st.adding_account);
        if show_wv {
            if let Some(vp) = self.hits.webview_rect {
                let scale = self.dpi / 96.0;
                let px = RECT {
                    left: (vp.x * scale).round() as i32,
                    top: (vp.y * scale).round() as i32,
                    right: (vp.right() * scale).round() as i32,
                    bottom: (vp.bottom() * scale).round() as i32,
                };
                self.webview.set_bounds(px, true);
            } else {
                self.webview.set_bounds(self.webview.last_rect, false);
            }
        } else {
            self.webview.set_bounds(self.webview.last_rect, false);
        }

        // Hide NativeEditHost if active input is not visible in this frame or popup/modal covers it
        if let Some(active_id) = self.edit_host.active {
            if !self.hits.input_rects.contains_key(&active_id) {
                self.edit_host.hide();
            }
        }

        // Uncloak after first frame + Windows.UI.Composition smooth GPU reveal & staggered startup controls entrance
        if self.cloaked {
            self.cloaked = false;
            self.gfx.play_reveal_animation();
            let t_rev = Instant::now();
            self.st.startup_anim_start = Some(t_rev);
            self.st.page_stagger_start = t_rev;
            self.st.page_enter_y = Tween::new(14.0, 0.0, 20, 300, Curve::FluentEaseOut);
            self.st.page_enter_alpha = Tween::new(0.0, 1.0, 20, 220, Curve::FluentEaseOut);
            let zero: u32 = 0;
            unsafe {
                let _ = DwmSetWindowAttribute(self.hwnd, DWMWINDOWATTRIBUTE(13), &zero as *const _ as *const _, 4);
            }
        }

        let draw_ms = draw_t0.elapsed().as_secs_f64() * 1000.0;

        // Drive monitor-native DWM VSync cadence whenever animations/scrolls/pending repaints are active
        let animating = scroll_anim
            || self.dirty
            || self.st.pane_width.is_active(now)
            || self.st.subview_indicator.is_active(now)
            || self.st.subview_hover_q.is_active(now)
            || self.st.subview_hover_m.is_active(now)
            || self.st.subview_enter_x.is_active(now)
            || self.st.subview_enter_alpha.is_active(now)
            || self.st.page_enter_y.is_active(now)
            || self.st.page_enter_alpha.is_active(now)
            || is_stagger_active(now, self.st.page_stagger_start)
            || self.st.nav_pill_top.is_active(now)
            || self.st.nav_pill_bottom.is_active(now)
            || self.st.any_nav_icon_animating(now)
            || self.st.any_hover_animating(now)
            || self.st.any_account_row_animating(now)
            || self.st.any_startup_animating(now)
            || self.st.calendar_popup.month_slide.is_active(now)
            || self.st.title_back_squeeze.is_active(now)
            || self.st.title_back_pulse.is_active(now)
            || self.st.title_pane_sx.is_active(now)
            || self.st.title_pane_pulse.is_active(now)
            || self.st.accounts_expand_anim.is_active(now)
            || self.st.ring_opacity.is_active(now)
            || self.st.ring_scale.is_active(now)
            || self.st.fetching_rooms
            || self.st.exiting_cards
            || self.st.card_enter_active
            || self.st.refreshing_monitor
            || self.st.refresh_btn_mix.is_active(now)
            || self.st.search_popup.mode == SearchDropMode::Searching
            || self.st.search_popup.anim.is_animating(now)
            || self.st.search_popup.height_tween.is_active(now)
            || self.st.calendar_popup.anim.is_animating(now)
            || self.st.combo_popup.anim.is_animating(now)
            || self.st.profile_flyout.anim.is_animating(now)
            || self.st.modal_anim.is_animating(now)
            || self.st.teaching_tip.anim.is_animating(now)
            || self.st.onboarding_pending_start.is_some()
            || self.st.onboarding_step_delay.is_some()
            || self.st.pending_modal_after_snapshot.is_some()
            || self.st.expected_spin_anim.is_animating(now)
            || self.st.any_room_card_animating(now)
            || self.st.any_toggle_animating(now)
            || (self.st.active_page == NavPage::Accounts && (!self.webview.ready || !self.webview.nav_completed) && (!session::is_signed_in() || self.st.adding_account))
            || self.st.growl.is_animating(now)
            || self.st.chart.is_animating(now);

        self.vsync.set_active(animating);

        if animating {
            if !self.was_animating {
                self.anim_burst_frames = 0;
                self.anim_burst_start = now;
                self.anim_draw_sum_ms = 0.0;
            }
            self.anim_burst_frames += 1;
            self.anim_draw_sum_ms += draw_ms;
            let elapsed = now.saturating_duration_since(self.anim_burst_start).as_secs_f64();
            if self.anim_burst_frames >= 20 && elapsed >= 0.8 {
                let fps = self.anim_burst_frames as f64 / elapsed;
                let avg_ms = self.anim_draw_sum_ms / self.anim_burst_frames as f64;
                logger::info(&format!(
                    "[Perf] gpu=\"{}\" hw={} compositor=\"Windows.UI.Composition\" anim_fps={:.1} avg_draw_ms={:.2} frames={}",
                    self.gfx.gpu_name, self.gfx.is_hardware, fps, avg_ms, self.anim_burst_frames
                ));
                self.anim_burst_frames = 0;
                self.anim_burst_start = now;
                self.anim_draw_sum_ms = 0.0;
            }
        } else if self.was_animating && self.anim_burst_frames >= 12 {
            let elapsed = now.saturating_duration_since(self.anim_burst_start).as_secs_f64().max(0.001);
            let fps = self.anim_burst_frames as f64 / elapsed;
            let avg_ms = self.anim_draw_sum_ms / self.anim_burst_frames as f64;
            logger::info(&format!(
                "[Perf] gpu=\"{}\" hw={} compositor=\"Windows.UI.Composition\" anim_fps={:.1} avg_draw_ms={:.2} frames={}",
                self.gfx.gpu_name, self.gfx.is_hardware, fps, avg_ms, self.anim_burst_frames
            ));
            self.anim_burst_frames = 0;
            self.anim_draw_sum_ms = 0.0;
        }
        self.was_animating = animating;
    }

    fn draw_titlebar(&mut self, pal: &ThemePalette, w: f32, pane_w: f32, now: Instant) {
        let back_r = Rect::new(6.0, 6.0, 36.0, 36.0);
        let can_back = !self.st.back_stack.is_empty();
        let back_prs = can_back && self.st.pressed_action.as_ref() == Some(&Action::TitleBack);
        if can_back {
            let b_ht = self.hits.hover_factor(self.st.hover_action.as_ref(), &Action::TitleBack);
            if back_prs {
                self.gfx.fill_round(back_r, 4.0, pal.subtle_pressed);
            } else if b_ht > 0.005 {
                self.gfx.fill_round(back_r, 4.0, with_alpha(pal.subtle_hover, b_ht));
            }
        }
        // WinUI 3 NavigationViewBackButton: sleek 11px 1px-stroke arrow; squeezes right + shortens shaft on press, rebounds left on release
        let (sq, bounce_dx) = if self.st.title_back_pulse.is_active(now) {
            let p = self.st.title_back_pulse.value(now).clamp(0.0, 1.0);
            if p < 0.28 {
                let u = crate::ui::anim::eval_curve(p / 0.28, Curve::EaseInOut);
                (u, 0.0f32)
            } else {
                let u = (p - 0.28) / 0.72;
                let back = crate::ui::anim::eval_curve(u, Curve::EaseInOut);
                let kick = -2.4 * (std::f32::consts::PI * u).sin() * (1.0 - u);
                ((1.0 - back).clamp(0.0, 1.0), kick)
            }
        } else {
            (self.st.title_back_squeeze.value(now).clamp(0.0, 1.0), 0.0f32)
        };
        let dx = 1.4 * sq + bounce_dx;
        let cx = back_r.cx() + dx;
        let cy = back_r.cy();
        let x_tip = cx - 5.5 + 2.0 * sq;
        let x_arm = x_tip + 4.4;
        let x_end = cx + 5.5 - 2.0 * sq;
        let back_fg = if can_back { pal.text_primary } else { pal.text_disabled };
        self.gfx.draw_line_round((x_tip + 0.7, cy), (x_end, cy), 1.05, back_fg);
        self.gfx.draw_line_round((x_tip, cy), (x_arm, cy - 4.4), 1.05, back_fg);
        self.gfx.draw_line_round((x_tip, cy), (x_arm, cy + 4.4), 1.05, back_fg);
        if can_back {
            self.hits.push(back_r, Action::TitleBack);
        }

        let pane_r = Rect::new(46.0, 6.0, 36.0, 36.0);
        let pane_prs = self.st.pressed_action.as_ref() == Some(&Action::TogglePane);
        let pane_ht = self.hits.hover_factor(self.st.hover_action.as_ref(), &Action::TogglePane);
        if pane_prs {
            self.gfx.fill_round(pane_r, 4.0, pal.subtle_pressed);
        } else if pane_ht > 0.005 {
            self.gfx.fill_round(pane_r, 4.0, with_alpha(pal.subtle_hover, pane_ht));
        }
        // WinUI 3 AnimatedGlobalNavigationButton: sleek 13px 1px-stroke bars, full compression-and-rebound over 460ms
        let sx = if self.st.title_pane_pulse.is_active(now) {
            let p = self.st.title_pane_pulse.value(now).clamp(0.0, 1.0);
            if p < 0.28 {
                let u = crate::ui::anim::eval_curve(p / 0.28, Curve::EaseInOut);
                1.0 - 0.48 * u
            } else {
                let u = crate::ui::anim::eval_curve((p - 0.28) / 0.72, Curve::EaseInOut);
                0.52 + 0.48 * u
            }
        } else {
            self.st.title_pane_sx.value(now).clamp(0.45, 1.1)
        };
        let hw = 6.5 * sx;
        let px = pane_r.cx();
        let py = pane_r.cy();
        for dy in [-4.0f32, 0.0, 4.0] {
            self.gfx.draw_line_round((px - hw, py + dy), (px + hw, py + dy), 1.05, pal.text_primary);
        }
        self.hits.push(pane_r, Action::TogglePane);

        // App title + subtle version (dims when window is inactive, matching WinUI 3)
        let active = self.st.window_active;
        let title_x = 92.0f32.max(pane_w.min(92.0));
        let app_title = i18n::get("MainWindow.Title");
        let title_w = self.gfx.measure_text(app_title, FontKind::Caption, Some(12.0), 200.0, false).0;
        let title_fg = if active { pal.text_primary } else { pal.text_disabled };
        let ver_fg = if active {
            pal.text_tertiary
        } else {
            with_alpha(pal.text_disabled, 0.75)
        };
        self.gfx.draw_text(
            app_title,
            Rect::new(title_x, 0.0, (w - 280.0).max(120.0), TITLEBAR_H),
            FontKind::Caption,
            Some(12.0),
            title_fg,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
        self.gfx.draw_text(
            env!("CARGO_PKG_VERSION"),
            Rect::new(title_x + title_w + 8.0, 0.5, 80.0, TITLEBAR_H),
            FontKind::Caption,
            Some(11.0),
            ver_fg,
            TextAlign::Left,
            VAlign::Center,
            false,
            false,
        );

        let (min_r, max_r, close_r) = self.title_caption_rects(w);
        let cap_rest_fg = if active { pal.text_primary } else { pal.text_disabled };
        for (r, act, ch, is_close) in [
            (min_r, Action::TitleMin, '\u{E921}', false),
            (
                max_r,
                Action::TitleMax,
                if unsafe { IsZoomed(self.hwnd).as_bool() } { '\u{E923}' } else { '\u{E922}' },
                false,
            ),
            (close_r, Action::TitleClose, '\u{E8BB}', true),
        ] {
            let ht = self.hits.hover_factor(self.st.hover_action.as_ref(), &act);
            let prs = self.st.pressed_action.as_ref() == Some(&act);
            let (bg, fg) = if is_close {
                if prs {
                    (
                        crate::ui::theme::rgba(196, 43, 28, 220),
                        crate::ui::theme::rgba(255, 255, 255, 255),
                    )
                } else {
                    (
                        crate::ui::theme::rgba(196, 43, 28, (255.0 * ht).round() as u8),
                        crate::ui::theme::lerp_color(
                            cap_rest_fg,
                            crate::ui::theme::rgba(255, 255, 255, 255),
                            ht,
                        ),
                    )
                }
            } else if prs {
                (pal.subtle_pressed, pal.text_primary)
            } else {
                (
                    with_alpha(pal.subtle_hover, ht),
                    crate::ui::theme::lerp_color(cap_rest_fg, pal.text_primary, ht),
                )
            };
            if bg.a > 0.005 {
                self.gfx.fill_rect(r, bg);
            }
            self.gfx.draw_glyph(ch, r, 10.0, fg);
            self.hits.push(r, act);
        }
    }

    fn draw_nav_pane(&mut self, pal: &ThemePalette, client: Rect, pane_w: f32, now: Instant) {
        let pane_r = Rect::new(0.0, TITLEBAR_H, pane_w, (client.h - TITLEBAR_H).max(100.0));
        if !self.mica_enabled {
            self.gfx.fill_rect(pane_r, pal.bg_fallback);
        }

        let compact = pane_w < 120.0;
        let top_items = [
            (NavPage::Monitor, '\u{EDE4}', i18n::get("MonitorMenu.Content")),
            (NavPage::Accounts, '\u{E77B}', i18n::get("AccountMenu.Content")),
            (NavPage::Push, '\u{E724}', i18n::get("PushMenu.Content")),
            (NavPage::History, '\u{E81C}', i18n::get("HistoryMenu.Content")),
        ];

        self.gfx.push_clip(pane_r);
        let mut y = pane_r.y + 6.0;
        let mut active_row_y = pane_r.y + 6.0;
        for (idx, (page, icon, label)) in top_items.into_iter().enumerate() {
            let active = self.st.active_page == page;
            if active {
                active_row_y = y;
            }
            let item_r = Rect::new(4.0, y, pane_w - 8.0, 36.0);
            if page == NavPage::Accounts {
                self.st.nav_accounts_anchor = item_r;
            }
            let (s_dx, s_al) = self.st.startup_stagger_h(now, idx);
            let ng = self.gfx.push_transform_opacity(item_r, s_dx, 0.0, 1.0, 1.0, item_r.x, item_r.y, s_al);
            self.draw_nav_item(pal, item_r, icon, label, active, compact, Action::Nav(page), now);
            self.gfx.pop_transform_opacity(ng);
            y += 40.0;
        }

        // Footer items (Profile + Settings)
        let foot_set_r = Rect::new(4.0, pane_r.bottom() - 42.0, pane_w - 8.0, 36.0);
        let foot_prof_r = Rect::new(4.0, pane_r.bottom() - 82.0, pane_w - 8.0, 36.0);
        if self.st.active_page == NavPage::Settings {
            active_row_y = foot_set_r.y;
        }
        self.gfx.draw_line(
            (10.0, foot_prof_r.y - 6.0),
            (pane_w - 10.0, foot_prof_r.y - 6.0),
            1.0,
            pal.divider,
            false,
        );

        let prof_label = self
            .st
            .profile
            .as_ref()
            .map(|p| {
                if p.nickname.trim().is_empty() {
                    i18n::get("Account.NameNotSet").to_string()
                } else {
                    p.nickname.clone()
                }
            })
            .unwrap_or_else(|| {
                if session::is_signed_in() {
                    i18n::get("Account.ProfileHeader").to_string()
                } else {
                    i18n::get("Account.NotSignedIn").to_string()
                }
            });
        self.st.nav_profile_anchor = foot_prof_r;
        let footer_avatar = self
            .st
            .profile
            .as_ref()
            .and_then(|p| {
                if !p.avatar_url.is_empty() {
                    self.st.images.get(&p.avatar_url).cloned()
                } else {
                    None
                }
            });
        let (fp_dx, fp_al) = self.st.startup_stagger_h(now, 4);
        let fpg = self.gfx.push_transform_opacity(foot_prof_r, fp_dx, 0.0, 1.0, 1.0, foot_prof_r.x, foot_prof_r.y, fp_al);
        if let Some(bmp) = footer_avatar {
            let ht = self.hits.hover_factor(self.st.hover_action.as_ref(), &Action::NavProfile);
            if ht > 0.005 {
                self.gfx.fill_round(foot_prof_r, 4.0, with_alpha(pal.subtle_hover, ht));
            }
            let av_r = Rect::new(foot_prof_r.x + 10.0, foot_prof_r.y + 8.0, 20.0, 20.0);
            self.gfx.draw_bitmap_cover_rounded(&bmp, av_r, 10.0, 1.0);
            if !compact {
                self.gfx.draw_text(
                    &prof_label,
                    Rect::new(foot_prof_r.x + 40.0, foot_prof_r.y, (foot_prof_r.w - 48.0).max(10.0), foot_prof_r.h),
                    FontKind::Body,
                    None,
                    pal.text_primary,
                    TextAlign::Left,
                    VAlign::Center,
                    false,
                    true,
                );
            }
            self.hits.push(foot_prof_r, Action::NavProfile);
        } else {
            self.draw_nav_item(pal, foot_prof_r, '\u{E77B}', &prof_label, false, compact, Action::NavProfile, now);
        }
        self.gfx.pop_transform_opacity(fpg);
        let (fs_dx, fs_al) = self.st.startup_stagger_h(now, 5);
        let fsg = self.gfx.push_transform_opacity(foot_set_r, fs_dx, 0.0, 1.0, 1.0, foot_set_r.x, foot_set_r.y, fs_al);
        self.draw_nav_item(pal, foot_set_r, '\u{E713}', i18n::get("SettingsItem.Content"), self.st.active_page == NavPage::Settings, compact, Action::Nav(NavPage::Settings), now);
        self.gfx.pop_transform_opacity(fsg);

        // WinUI NavigationView elastic stretch-slide selection indicator (16px tall, clipped when jumping across gap to/from Settings)
        let target_top = active_row_y + 10.0;
        let target_bottom = active_row_y + 26.0;
        let now_in_footer = self.st.active_page == NavPage::Settings;
        let top_group_clip = Rect::new(0.0, pane_r.y + 6.0, 14.0, 4.0 * 40.0);
        let footer_clip = Rect::new(0.0, foot_set_r.y, 14.0, foot_set_r.h);
        if !self.st.nav_pill_initialized {
            self.st.nav_pill_top = Tween::settled(target_top);
            self.st.nav_pill_bottom = Tween::settled(target_bottom);
            self.st.nav_pill_in_footer = now_in_footer;
            self.st.nav_pill_initialized = true;
        } else if (self.st.nav_pill_top.to - target_top).abs() > 0.5
            || (self.st.nav_pill_bottom.to - target_bottom).abs() > 0.5
        {
            if self.st.nav_pill_in_footer != now_in_footer {
                // Crossing the gap between top items and bottom Settings: seed near destination item edge
                self.st.nav_pill_in_footer = now_in_footer;
                if now_in_footer {
                    let s_top = foot_set_r.y - 6.0;
                    let s_bot = foot_set_r.y + 4.0;
                    self.st.nav_pill_bottom = Tween::new(s_bot, target_bottom, 0, 180, Curve::FluentEaseOut);
                    self.st.nav_pill_top = Tween::new(s_top, target_top, 45, 180, Curve::FluentEaseOut);
                } else {
                    let s_top = active_row_y + 32.0;
                    let s_bot = active_row_y + 42.0;
                    self.st.nav_pill_top = Tween::new(s_top, target_top, 0, 180, Curve::FluentEaseOut);
                    self.st.nav_pill_bottom = Tween::new(s_bot, target_bottom, 45, 180, Curve::FluentEaseOut);
                }
            } else {
                let cur_top = self.st.nav_pill_top.value(now);
                let cur_bottom = self.st.nav_pill_bottom.value(now);
                if (self.st.nav_pill_top.to - target_top).abs() > 25.0 {
                    if target_top > cur_top {
                        self.st.nav_pill_bottom = Tween::new(cur_bottom, target_bottom, 0, 220, Curve::FluentEaseOut);
                        self.st.nav_pill_top = Tween::new(cur_top, target_top, 55, 220, Curve::FluentEaseOut);
                    } else {
                        self.st.nav_pill_top = Tween::new(cur_top, target_top, 0, 220, Curve::FluentEaseOut);
                        self.st.nav_pill_bottom = Tween::new(cur_bottom, target_bottom, 55, 220, Curve::FluentEaseOut);
                    }
                } else {
                    self.st.nav_pill_top = Tween::settled(target_top);
                    self.st.nav_pill_bottom = Tween::settled(target_bottom);
                }
            }
        }
        let pill_top = self.st.nav_pill_top.value(now);
        let pill_bottom = self.st.nav_pill_bottom.value(now);
        let pill_y = pill_top.min(pill_bottom);
        let pill_h = (pill_bottom - pill_top).abs().max(6.0);
        let (p_dx, p_al) = self.st.startup_stagger_h(now, 0);
        self.gfx.push_clip(if now_in_footer { footer_clip } else { top_group_clip });
        self.gfx.fill_round(Rect::new(5.0 + p_dx, pill_y, 3.0, pill_h), 1.5, with_alpha(pal.accent, p_al));
        self.gfx.pop_clip();

        self.gfx.pop_clip();
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_nav_item(
        &mut self,
        pal: &ThemePalette,
        r: Rect,
        icon: char,
        label: &str,
        active: bool,
        compact: bool,
        act: Action,
        now: Instant,
    ) {
        let ht = if active {
            1.0
        } else {
            self.hits.hover_factor(self.st.hover_action.as_ref(), &act)
        };
        let prs = self.st.pressed_action.as_ref() == Some(&act);
        if prs {
            self.gfx.fill_round(r, 4.0, pal.subtle_pressed);
        } else if ht > 0.005 {
            self.gfx.fill_round(r, 4.0, with_alpha(pal.subtle_hover, ht));
        }
        let icon_fg = pal.text_primary;
        let ico_r = Rect::new(r.x + 8.0, r.y, 24.0, r.h);

        let (mut dx, mut dy, mut scale, mut deg) = (0.0f32, 0.0f32, 1.0f32, 0.0f32);
        if let Action::Nav(page) = act {
            if let Some(&t0) = self.st.nav_icon_anims.get(&page) {
                let ms = now.saturating_duration_since(t0).as_secs_f32() * 1000.0;
                // Scale pulse (340ms: 1.0 -> 1.14 @ 0.4 -> 1.0)
                if ms < 340.0 {
                    let t = (ms / 340.0).clamp(0.0, 1.0);
                    if t <= 0.4 {
                        let k = crate::ui::anim::eval_curve(t / 0.4, Curve::FluentEaseOut);
                        scale = 1.0 + 0.14 * k;
                    } else {
                        let k = crate::ui::anim::eval_curve((t - 0.4) / 0.6, Curve::FluentEaseOut);
                        scale = 1.14 - 0.14 * k;
                    }
                }
                match page {
                    NavPage::Monitor if ms < 360.0 => {
                        let t = (ms / 360.0).clamp(0.0, 1.0);
                        if t <= 0.35 {
                            let k = crate::ui::anim::eval_curve(t / 0.35, Curve::FluentEaseOut);
                            deg = -10.0 * k;
                        } else if t <= 0.70 {
                            let k = crate::ui::anim::eval_curve((t - 0.35) / 0.35, Curve::FluentEaseOut);
                            deg = -10.0 + 16.0 * k;
                        } else {
                            let k = crate::ui::anim::eval_curve((t - 0.70) / 0.30, Curve::FluentEaseOut);
                            deg = 6.0 * (1.0 - k);
                        }
                    }
                    NavPage::Accounts if ms < 320.0 => {
                        let t = (ms / 320.0).clamp(0.0, 1.0);
                        if t <= 0.4 {
                            let k = crate::ui::anim::eval_curve(t / 0.4, Curve::FluentEaseOut);
                            dy = -2.2 * k;
                        } else {
                            let k = crate::ui::anim::eval_curve((t - 0.4) / 0.6, Curve::FluentEaseOut);
                            dy = -2.2 * (1.0 - k);
                        }
                    }
                    NavPage::Push if ms < 340.0 => {
                        let t = (ms / 340.0).clamp(0.0, 1.0);
                        if t <= 0.4 {
                            let k = crate::ui::anim::eval_curve(t / 0.4, Curve::FluentEaseOut);
                            dx = 3.0 * k;
                        } else {
                            let k = crate::ui::anim::eval_curve((t - 0.4) / 0.6, Curve::FluentEaseOut);
                            dx = 3.0 * (1.0 - k);
                        }
                    }
                    NavPage::History if ms < 360.0 => {
                        let t = (ms / 360.0).clamp(0.0, 1.0);
                        if t <= 0.4 {
                            let k = crate::ui::anim::eval_curve(t / 0.4, Curve::FluentEaseOut);
                            deg = -30.0 * k;
                        } else {
                            let k = crate::ui::anim::eval_curve((t - 0.4) / 0.6, Curve::FluentEaseOut);
                            deg = -30.0 * (1.0 - k);
                        }
                    }
                    NavPage::Settings if ms < 360.0 => {
                        let t = (ms / 360.0).clamp(0.0, 1.0);
                        if t <= 0.45 {
                            let k = crate::ui::anim::eval_curve(t / 0.45, Curve::FluentEaseOut);
                            deg = 55.0 * k;
                        } else {
                            let k = crate::ui::anim::eval_curve((t - 0.45) / 0.55, Curve::FluentEaseOut);
                            deg = 55.0 * (1.0 - k);
                        }
                    }
                    _ => {}
                }
            }
        }
        if prs {
            scale *= 0.90;
        }
        self.gfx.draw_glyph_transformed(icon, ico_r, 15.0, dx, dy, scale, deg, icon_fg);
        if !compact {
            self.gfx.draw_text(
                label,
                Rect::new(r.x + 40.0, r.y, (r.w - 48.0).max(10.0), r.h),
                FontKind::Body,
                None,
                pal.text_primary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
        }
        self.hits.push(r, act);
    }

    fn execute_action(&mut self, act: Action) {
        match act {
            Action::Noop => {}
            Action::BackdropDismiss => {
                self.st.close_popups();
                self.edit_host.clear_focus_to_parent();
            }
            Action::TitleBack => {
                if let Some(prev) = self.st.back_stack.pop() {
                    self.st.title_back_squeeze = Tween::settled(0.0);
                    self.st.title_back_pulse = Tween::new(0.0, 1.0, 0, 460, Curve::Linear);
                    self.st.forward_stack.push(crate::ui::state::BackStep {
                        page: self.st.active_page,
                        subview: self.st.monitor_subview,
                    });
                    self.st.navigate_to(prev.page, false);
                    if prev.page == NavPage::Monitor {
                        self.st.switch_subview(prev.subview, false);
                    }
                }
            }
            Action::TitleForward => {
                if let Some(next) = self.st.forward_stack.pop() {
                    self.st.back_stack.push(crate::ui::state::BackStep {
                        page: self.st.active_page,
                        subview: self.st.monitor_subview,
                    });
                    self.st.navigate_to(next.page, false);
                    if next.page == NavPage::Monitor {
                        self.st.switch_subview(next.subview, false);
                    }
                }
            }
            Action::TogglePane => {
                self.st.title_pane_sx = Tween::settled(1.0);
                self.st.title_pane_pulse = Tween::new(0.0, 1.0, 0, 460, Curve::Linear);
                self.st.start_pane_anim(!self.st.pane_open);
            }
            Action::TitleMin => unsafe {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            Action::TitleMax => unsafe {
                let _ = ShowWindow(self.hwnd, if IsZoomed(self.hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
            },
            Action::TitleClose => unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            Action::Nav(page) => {
                self.edit_host.clear_focus_to_parent();
                self.st.navigate_to(page, true);
            }
            Action::NavProfile => {
                self.edit_host.clear_focus_to_parent();
                if session::is_signed_in() {
                    let closing = self.st.profile_flyout.open && self.st.profile_flyout.from_bottom;
                    if closing {
                        self.st.profile_flyout.set_open(false);
                    } else {
                        self.st.search_popup.set_mode(SearchDropMode::Hidden, 56.0);
                        self.st.calendar_popup.set_open(false);
                        self.st.combo_popup.set_open(None);
                        self.st.profile_flyout.from_bottom = true;
                        self.st.profile_flyout.anchor = self.st.nav_profile_anchor;
                        self.st.profile_flyout.set_open(true);
                    }
                } else {
                    self.st.navigate_to(NavPage::Accounts, true);
                }
            }
            Action::SubView(sv) => {
                self.edit_host.clear_focus_to_parent();
                self.st.switch_subview(sv, true);
            }
            Action::ProfileLoginBtn => {
                if session::is_signed_in() {
                    let closing = self.st.profile_flyout.open && !self.st.profile_flyout.from_bottom;
                    if closing {
                        self.st.profile_flyout.set_open(false);
                    } else {
                        self.st.search_popup.set_mode(SearchDropMode::Hidden, 56.0);
                        self.st.calendar_popup.set_open(false);
                        self.st.combo_popup.set_open(None);
                        self.st.profile_flyout.from_bottom = false;
                        self.st.profile_flyout.anchor = self.st.top_profile_anchor;
                        self.st.profile_flyout.set_open(true);
                    }
                } else {
                    self.st.navigate_to(NavPage::Accounts, true);
                }
            }
            Action::FocusInput(id) => {
                if let Some(rect) = self.hits.input_rects.get(&id).copied() {
                    let text = self.get_input_text(id);
                    let masked = match id {
                        InputId::GotifyToken => self.st.gotify_token_masked,
                        InputId::ProxyPass => matches!(&self.st.modal, Some(ModalKind::ProxyEditor(pe)) if pe.pass_masked),
                        _ => false,
                    };
                    self.edit_host.focus_input(id, &text, rect, masked);
                    unsafe {
                        SetTimer(Some(self.hwnd), IDT_CARET_BLINK, 530, None);
                    }
                    if id == InputId::Interval {
                        self.st.teaching_tip.open(
                            TeachingTipKind::IntervalRisk,
                            rect,
                            TeachingTipPlacement::Bottom,
                        );
                    } else if self.st.teaching_tip.active == Some(TeachingTipKind::IntervalRisk) {
                        self.st.teaching_tip.close();
                    }
                    self.st.set_expected_spin_open(id == InputId::ExpectedPrice);
                    if id == InputId::HotelSearch {
                        self.update_search_popup_for_focus();
                    } else {
                        self.st.calendar_popup.set_open(false);
                        self.st.combo_popup.set_open(None);
                        self.st.profile_flyout.set_open(false);
                    }
                }
            }
            Action::ClearInput(id) => {
                self.set_input_text(id, "");
                if self.edit_host.active == Some(id) {
                    self.edit_host.set_text_silently("");
                }
                if id == InputId::HotelSearch {
                    self.st.selected_hotel_id.clear();
                    self.st.selected_hotel_name.clear();
                    self.st.search_popup.version = self.st.search_popup.version.wrapping_add(1);
                    self.st.search_popup.results.clear();
                    self.st.search_popup.selected_idx = None;
                    self.update_search_popup_for_focus();
                } else if id == InputId::ExpectedPrice {
                    self.st.expected_price_text.clear();
                }
            }
            Action::OpenCalendar(is_ci) => {
                self.st.search_popup.set_mode(SearchDropMode::Hidden, 56.0);
                self.st.combo_popup.set_open(None);
                self.st.profile_flyout.set_open(false);
                if self.st.calendar_popup.open && self.st.calendar_popup.is_check_in == is_ci {
                    self.st.calendar_popup.set_open(false);
                } else {
                    let base = if is_ci { self.st.check_in } else { self.st.check_out };
                    self.st.calendar_popup.is_check_in = is_ci;
                    self.st.calendar_popup.view_year = base.year();
                    self.st.calendar_popup.view_month = base.month();
                    self.st.calendar_popup.set_open(true);
                }
            }
            Action::CalPrevMonth => {
                self.st.calendar_popup.prev_year = self.st.calendar_popup.view_year;
                self.st.calendar_popup.prev_month = self.st.calendar_popup.view_month;
                self.st.calendar_popup.month_dir = -1.0;
                self.st.calendar_popup.month_slide = Tween::new(0.0, 1.0, 0, 240, Curve::FluentEaseOut);
                if self.st.calendar_popup.view_month <= 1 {
                    self.st.calendar_popup.view_year -= 1;
                    self.st.calendar_popup.view_month = 12;
                } else {
                    self.st.calendar_popup.view_month -= 1;
                }
            }
            Action::CalNextMonth => {
                self.st.calendar_popup.prev_year = self.st.calendar_popup.view_year;
                self.st.calendar_popup.prev_month = self.st.calendar_popup.view_month;
                self.st.calendar_popup.month_dir = 1.0;
                self.st.calendar_popup.month_slide = Tween::new(0.0, 1.0, 0, 240, Curve::FluentEaseOut);
                if self.st.calendar_popup.view_month >= 12 {
                    self.st.calendar_popup.view_year += 1;
                    self.st.calendar_popup.view_month = 1;
                } else {
                    self.st.calendar_popup.view_month += 1;
                }
            }
            Action::CalSelectDate(y, m, d) => {
                let prev_ci = self.st.check_in;
                let prev_co = self.st.check_out;
                if let Some(date) = NaiveDate::from_ymd_opt(y, m, d) {
                    if self.st.calendar_popup.is_check_in {
                        self.st.check_in = date;
                        if self.st.check_out <= date {
                            self.st.check_out = date.succ_opt().unwrap_or(date);
                        }
                    } else if date > self.st.check_in {
                        self.st.check_out = date;
                    }
                }
                self.st.calendar_popup.set_open(false);
                if (prev_ci, prev_co) != (self.st.check_in, self.st.check_out)
                    && session::is_signed_in()
                {
                    let hid = self.st.hotel_id_text.trim().to_string();
                    if crate::core::is_digits_only(&hid)
                        && hid.parse::<i64>().unwrap_or(0) > 0
                        && (self.st.queried_hotel_id != hid
                            || self.st.queried_check_in != self.st.check_in
                            || self.st.queried_check_out != self.st.check_out
                            || self.st.group_items.is_empty())
                    {
                        self.start_fetch_rooms_ex(true);
                    }
                }
            }
            Action::FetchRooms => self.start_fetch_rooms(),
            Action::ToggleMonitoring => self.toggle_monitoring(),
            Action::HoverRoomImg(_) => {}
            Action::SwitchRoomImg(g_idx, delta) => {
                let mut urgent_urls = Vec::new();
                if let Some(g) = self.st.group_items.get_mut(g_idx) {
                    if !g.image_urls.is_empty() {
                        let len = g.image_urls.len() as isize;
                        let prev = g.current_image_idx;
                        let next = (prev as isize + delta).rem_euclid(len) as usize;
                        if next != prev {
                            g.current_image_idx = next;
                            let entry = self
                                .st
                                .room_img_anims
                                .entry(g_idx)
                                .or_insert_with(RoomImgAnim::default);
                            entry.prev_idx = prev;
                            entry.dir = if delta >= 0 { 1.0 } else { -1.0 };
                            entry.slide = Tween::new(0.0, 1.0, 0, 280, Curve::Linear);
                            if let Some(u) = g.image_urls.get(next) {
                                if self.st.images.needs_fetch(u) {
                                    urgent_urls.push(u.clone());
                                }
                            }
                            let lookahead = (next as isize + delta).rem_euclid(len) as usize;
                            if let Some(u) = g.image_urls.get(lookahead) {
                                if self.st.images.needs_fetch(u) && !urgent_urls.contains(u) {
                                    urgent_urls.push(u.clone());
                                }
                            }
                        }
                    }
                }
                for url in urgent_urls {
                    self.st.images.mark_loading(&url);
                    let tx = self.st.evt_tx.clone();
                    let hwnd = self.hwnd.0 as usize;
                    self.st.rt.spawn(async move {
                        match fetch_and_decode_image(&url).await {
                            Ok(img) => post_event(&tx, hwnd, AppEvent::ImageReady(img)),
                            Err(_) => post_event(&tx, hwnd, AppEvent::ImageFailed(url)),
                        }
                    });
                }
            }
            Action::ToggleExpandRoom(g_idx) => {
                if let Some(g) = self.st.group_items.get_mut(g_idx) {
                    g.expanded = !g.expanded;
                    let now = Instant::now();
                    let cur = self
                        .st
                        .room_expand_anims
                        .get(&g_idx)
                        .map(|t| t.value(now))
                        .unwrap_or(if g.expanded { 0.0 } else { 1.0 });
                    self.st.room_expand_anims.insert(
                        g_idx,
                        Tween::new(
                            cur,
                            if g.expanded { 1.0 } else { 0.0 },
                            0,
                            if g.expanded { 285 } else { 240 },
                            Curve::FluentEaseOut,
                        ),
                    );
                }
            }
            Action::AddRoomMonitor(g_idx, o_idx) => self.add_room_to_monitor(g_idx, o_idx),
            Action::AddAvailabilityAlert(g_idx) => self.add_availability_to_monitor(g_idx),
            Action::SearchRecentSelect(id) => {
                if let Some(item) = stores::get_recent_searches().into_iter().find(|r| r.hotel_id == id) {
                    self.select_hotel_suggestion(&item);
                }
            }
            Action::SearchRecentDelete(id) => {
                stores::remove_recent_search(id);
                let rem = stores::get_recent_searches().len();
                if rem == 0 {
                    self.st.search_popup.set_mode(SearchDropMode::Prompt, 56.0);
                } else {
                    let th = search_popup_h(SearchDropMode::Recent, rem, 0);
                    self.st.search_popup.set_mode(SearchDropMode::Recent, th);
                }
            }
            Action::SearchRecentClear => {
                stores::clear_recent_searches();
                self.st.search_popup.set_mode(SearchDropMode::Prompt, 56.0);
            }
            Action::SearchResultSelect(id) => {
                if let Some(item) = self.st.search_popup.results.iter().find(|r| r.hotel_id == id).cloned() {
                    self.select_hotel_suggestion(&item);
                }
            }
            Action::SelectWatched(idx) => {
                if idx < self.st.watched_rooms.len() {
                    self.st.selected_watched_idx = Some(idx);
                    self.st.expected_price_text = self
                        .st
                        .selected_watched()
                        .filter(|r| !r.is_availability_alert && r.expected_price > 0.0)
                        .map(|r| format_compact_num(r.expected_price))
                        .unwrap_or_default();
                    self.st.ensure_selected_expected_price_default();
                    self.st.sync_chart_to_selected();
                }
            }
            Action::RefreshNow => self.trigger_manual_refresh(),
            Action::ClearWatchedData => {
                if !self.st.watched_rooms.is_empty() {
                    self.st.show_modal(ModalKind::ClearWatchedConfirm);
                }
            }
            Action::RemoveWatched => {
                if let Some(rec) = self.st.selected_watched().cloned() {
                    stores::remove_watched_room(&rec.key);
                    self.st.reload_watched_and_select(None);
                    self.sync_room_group_watch_flags();
                    if self.st.watched_rooms.is_empty() && self.st.monitoring {
                        self.toggle_monitoring();
                    }
                }
            }
            Action::StepExpectedPrice(delta) => {
                let cur = self.st.expected_price_text.trim().parse::<f64>().unwrap_or(0.0);
                let next = (cur + delta as f64).max(0.0);
                self.commit_expected_price_value(next);
                if self.edit_host.active == Some(InputId::ExpectedPrice) {
                    let s = self.st.expected_price_text.clone();
                    self.edit_host.set_text_silently(&s);
                }
            }
            Action::NavToPushSettings => self.st.navigate_to(NavPage::Push, true),
            Action::ToggleJitter => {
                let next = !settings::get().random_jitter;
                settings::save_random_jitter(next);
            }
            Action::AccountsAddToggle => {
                if !self.st.adding_account {
                    self.begin_add_account();
                } else {
                    self.st.adding_account = false;
                    self.st.add_account_started_at = None;
                    self.st.webview_snapshot = None;
                    if session::is_signed_in() {
                        let aid = session::active_account_id();
                        self.webview.switch_profile(&aid, false);
                    } else {
                        self.webview.switch_profile(&webview::new_ephemeral_profile_key(), true);
                    }
                }
            }
            Action::AccountsOverflowToggle => {
                self.st.accounts_expanded = !self.st.accounts_expanded;
                let now = Instant::now();
                let cur = self.st.accounts_expand_anim.value(now);
                self.st.accounts_expand_anim = Tween::new(
                    cur,
                    if self.st.accounts_expanded { 1.0 } else { 0.0 },
                    0,
                    240,
                    Curve::FluentEaseOut,
                );
            }
            Action::AccountSwitch(id) | Action::ProfileFlyoutSwitch(id) => {
                self.st.profile_flyout.set_open(false);
                if session::switch_account(&id) {
                    self.st.consecutive_fetch_failures = 0;
                    self.webview.switch_profile(&id, false);
                    self.start_load_profile();
                    let label = session::get_active_account()
                        .map(|a| if a.nickname.is_empty() { a.id } else { a.nickname })
                        .unwrap_or_default();
                    self.st.growl.push(
                        GrowlKind::Info,
                        i18n::get("Account.SwitchedTitle"),
                        &i18n::fmt("Account.SwitchedMessage", &[&label]),
                    );
                }
            }
            Action::AccountRemove(id) => {
                let lbl = session::get_saved_accounts()
                    .into_iter()
                    .find(|a| a.id == id)
                    .map(|a| if a.nickname.is_empty() { id.clone() } else { a.nickname })
                    .unwrap_or_else(|| id.clone());
                self.show_modal_preserving_webview(ModalKind::RemoveAccountConfirm { id, label: lbl });
            }
            Action::PushToggleSystem => {
                let next = !settings::get().system_notification_enabled;
                settings::save_system_notification(next);
            }
            Action::PushPickSound => {
                if let Some(path) = pick_audio_file(self.hwnd) {
                    settings::save_alert_sound_path(&path);
                }
            }
            Action::PushResetSound => settings::save_alert_sound_path(""),
            Action::PushToggleGotify => {
                let next = !settings::get().gotify_notification_enabled;
                settings::save_gotify_enabled(next);
                if next && (self.st.gotify_url.trim().is_empty() || self.st.gotify_token.trim().is_empty()) {
                    self.st.growl.push(
                        GrowlKind::Warning,
                        i18n::get("Push.GotifyNotConfiguredTitle"),
                        i18n::get("Push.GotifyNotConfiguredMessage"),
                    );
                }
            }
            Action::PushToggleTokenPeek => {
                self.st.gotify_token_masked = !self.st.gotify_token_masked;
                self.edit_host.set_password_masked(self.st.gotify_token_masked);
            }
            Action::PushTestLocal => {
                notify::play_alert_sound();
                self.send_windows_toast(
                    i18n::get("Push.WindowsTestTitle"),
                    i18n::get("Push.WindowsTestMessage"),
                    "",
                    false,
                );
                self.st.growl.push(
                    GrowlKind::Success,
                    i18n::get("Push.WindowsTestTitle"),
                    i18n::get("Push.WindowsTestSuccess"),
                );
            }
            Action::PushTestGotify => self.start_test_gotify(),
            Action::HistoryClear => {
                if !self.st.price_drops.is_empty() {
                    self.st.show_modal(ModalKind::ClearPriceDropsConfirm);
                }
            }
            Action::OpenCombo(kind) => {
                self.st.search_popup.set_mode(SearchDropMode::Hidden, 56.0);
                self.st.calendar_popup.set_open(false);
                self.st.profile_flyout.set_open(false);
                let next = if self.st.combo_popup.open == Some(kind) { None } else { Some(kind) };
                self.st.combo_popup.set_open(next);
            }
            Action::SelectCombo(kind, idx) => {
                self.st.combo_popup.set_open(None);
                match kind {
                    ComboKind::Priority => settings::save_gotify_priority(idx as i32),
                    ComboKind::Theme => {
                        let t = match idx {
                            1 => "Light",
                            2 => "Dark",
                            _ => "Default",
                        };
                        settings::save_theme(t);
                        self.apply_theme_to_window();
                    }
                    ComboKind::Language => {
                        let l = if idx == 1 { "en-US" } else { "zh-CN" };
                        settings::save_language(l);
                        let title = HSTRING::from(i18n::get("MainWindow.Title"));
                        unsafe {
                            let _ = SetWindowTextW(self.hwnd, &title);
                        }
                        self.tray.update_tooltip(self.st.monitoring, self.st.watched_rooms.len());
                    }
                    ComboKind::ProxyStrategy => {
                        let s = match idx {
                            1 => ProxyStrategy::Random,
                            2 => ProxyStrategy::Failover,
                            _ => ProxyStrategy::RoundRobin,
                        };
                        stores::set_proxy_strategy(s);
                    }
                }
            }
            Action::SettingToggle(kind) => match kind {
                SettingToggleKind::ChartAnimation => settings::save_chart_animation(!settings::get().chart_animation),
                SettingToggleKind::BadgeNotification => {
                    settings::save_badge_notification(!settings::get().badge_notification_enabled);
                    self.tray.refresh_taskbar_badge(self.st.monitoring);
                }
                SettingToggleKind::RecordHistory => settings::save_record_history(!settings::get().record_history),
                SettingToggleKind::EncryptCookies => {
                    let next = !settings::get().encrypt_cookies;
                    settings::save_encrypt_cookies(next);
                    session::repersist();
                }
                SettingToggleKind::CloseToTray => settings::save_close_to_tray(!settings::get().close_to_tray),
                SettingToggleKind::ProxyEnabled => {
                    let next = !stores::get_proxy_config().enabled;
                    stores::set_proxy_enabled(next);
                    if next && stores::get_proxy_config().nodes.is_empty() {
                        self.st.growl.push(
                            GrowlKind::Warning,
                            i18n::get("ProxyPoolCard.NeedNodesTitle"),
                            i18n::get("ProxyPoolCard.NeedNodesMessage"),
                        );
                    }
                }
            },
            Action::SettingClearHistory => self.st.show_modal(ModalKind::ClearHistoryConfirm),
            Action::SettingExportHistory => self.export_history(),
            Action::SettingManageProxies => self.st.open_proxy_editor(),
            Action::SettingOpenPrivacy => self.open_url("https://github.com/Liu233c/HotelPriceMonitor/blob/main/PRIVACY.md"),
            Action::SettingOpenRepo => self.open_url("https://github.com/Liu233c/HotelPriceMonitor"),
            Action::SettingOpenLogs => {
                let dir = app_data_dir().join("Logs");
                let _ = fs::create_dir_all(&dir);
                self.open_url(&dir.to_string_lossy());
            }
            Action::DialogToggleCheck => {
                if let Some(ModalKind::CloseBehavior { remember }) = &mut self.st.modal {
                    *remember = !*remember;
                }
            }
            Action::DialogPrimary => self.handle_dialog_primary(),
            Action::DialogSecondary => self.handle_dialog_secondary(),
            Action::DialogClose => self.handle_dialog_close(),
            Action::ProxyListSelect(i) => {
                if let Some(ModalKind::ProxyEditor(pe)) = &mut self.st.modal {
                    if i < pe.nodes.len() {
                        pe.selected = Some(i);
                        pe.load_selected_into_draft();
                        self.edit_host.clear_focus_to_parent();
                    }
                }
            }
            Action::ProxyAddNew => {
                if let Some(ModalKind::ProxyEditor(pe)) = &mut self.st.modal {
                    pe.selected = None;
                    pe.load_selected_into_draft();
                    self.edit_host.clear_focus_to_parent();
                }
            }
            Action::ProxyDeleteSelected => {
                if let Some(ModalKind::ProxyEditor(pe)) = &mut self.st.modal {
                    if let Some(idx) = pe.selected {
                        if idx < pe.nodes.len() {
                            pe.nodes.remove(idx);
                            pe.selected = if pe.nodes.is_empty() { None } else { Some(idx.min(pe.nodes.len() - 1)) };
                            pe.load_selected_into_draft();
                            self.edit_host.clear_focus_to_parent();
                        }
                    }
                }
            }
            Action::ProxyScheme(v) => {
                if let Some(ModalKind::ProxyEditor(pe)) = &mut self.st.modal {
                    pe.draft_scheme = if v == 1 { ProxyScheme::Https } else { ProxyScheme::Http };
                }
            }
            Action::ProxyTogglePassPeek => {
                if let Some(ModalKind::ProxyEditor(pe)) = &mut self.st.modal {
                    pe.pass_masked = !pe.pass_masked;
                    self.edit_host.set_password_masked(pe.pass_masked);
                }
            }
            Action::ProxyTestSelected => self.start_proxy_test(),
            Action::ProfileFlyoutAdd => {
                self.st.profile_flyout.set_open(false);
                self.st.navigate_to(NavPage::Accounts, true);
                self.begin_add_account();
            }
            Action::ProfileFlyoutManage => {
                self.st.profile_flyout.set_open(false);
                self.st.navigate_to(NavPage::Accounts, true);
            }
            Action::ProfileFlyoutSignOut => {
                self.st.profile_flyout.set_open(false);
                self.show_modal_preserving_webview(ModalKind::SignOutConfirm);
            }
            Action::GrowlDismiss(id) => self.st.growl.dismiss(id),
            Action::QueryCardNeedLogin => {
                if !session::is_signed_in() {
                    self.st.teaching_tip.open(
                        TeachingTipKind::LoginPrompt,
                        self.st.query_card_anchor,
                        TeachingTipPlacement::Bottom,
                    );
                }
            }
            Action::TeachingTipAction => match self.st.teaching_tip.active {
                Some(TeachingTipKind::Onboarding(step)) => {
                    if step >= 6 {
                        self.complete_onboarding();
                    } else {
                        self.st.teaching_tip.close();
                        self.st.onboarding_step_delay = Some((step + 1, Instant::now() + Duration::from_millis(180)));
                    }
                }
                Some(TeachingTipKind::LoginPrompt) => {
                    self.st.teaching_tip.close();
                    self.st.navigate_to(NavPage::Accounts, true);
                }
                _ => self.st.teaching_tip.close(),
            },
            Action::TeachingTipClose => match self.st.teaching_tip.active {
                Some(TeachingTipKind::Onboarding(_)) => self.complete_onboarding(),
                Some(TeachingTipKind::IntervalRisk) => {
                    self.st.teaching_tip.close();
                    if self.edit_host.active == Some(InputId::Interval) {
                        self.edit_host.clear_focus_to_parent();
                    }
                }
                _ => self.st.teaching_tip.close(),
            },
        }
    }

    fn handle_dialog_primary(&mut self) {
        let Some(modal) = self.st.take_and_close_modal() else { return };
        match modal {
            ModalKind::PrivacyConsent => {
                settings::mark_privacy_accepted();
                self.check_expired_rooms();
                self.maybe_schedule_onboarding();
            }
            ModalKind::CloseBehavior { remember } => {
                settings::save_close_behavior(true, remember);
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.edit_host.hide();
            }
            ModalKind::SignOutConfirm => {
                let active_id = session::active_account_id();
                if !active_id.is_empty() {
                    self.st.consecutive_fetch_failures = 0;
                    self.webview.close();
                    webview::remove_profile_dir(&active_id);
                    let (_rm, switched, cleared) = session::remove_account(&active_id);
                    if switched {
                        let next_id = session::active_account_id();
                        self.webview.switch_profile(&next_id, false);
                        self.start_load_profile();
                    } else if cleared {
                        if self.st.monitoring {
                            self.stop_monitoring();
                        }
                        self.st.profile = None;
                        self.webview.switch_profile(
                            &webview::new_ephemeral_profile_key(),
                            self.st.active_page == NavPage::Accounts,
                        );
                    }
                }
            }
            ModalKind::RemoveAccountConfirm { id, .. } => {
                if self.webview.active_profile_key == id {
                    self.webview.close();
                }
                webview::remove_profile_dir(&id);
                let (rm, switched, cleared) = session::remove_account(&id);
                if rm {
                    if switched {
                        self.st.consecutive_fetch_failures = 0;
                        let next_id = session::active_account_id();
                        self.webview.switch_profile(&next_id, false);
                        self.start_load_profile();
                    } else if cleared {
                        if self.st.monitoring {
                            self.stop_monitoring();
                        }
                        self.st.consecutive_fetch_failures = 0;
                        self.st.profile = None;
                        self.webview.switch_profile(
                            &webview::new_ephemeral_profile_key(),
                            self.st.active_page == NavPage::Accounts,
                        );
                    }
                }
            }
            ModalKind::ClearWatchedConfirm => {
                stores::clear_all_samples();
                self.st.reload_watched_and_select(None);
            }
            ModalKind::ClearHistoryConfirm => {
                stores::clear_all_samples();
                self.st.reload_watched_and_select(None);
            }
            ModalKind::ClearPriceDropsConfirm => {
                stores::clear_price_drops();
                self.st.price_drops.clear();
            }
            ModalKind::SessionExpired | ModalKind::FetchFailureWarning { .. } => {
                self.st.navigate_to(NavPage::Accounts, true);
            }
            ModalKind::ConvertToPrice { key, offer, .. } => {
                if let Some((rec, _)) = stores::convert_to_price_monitor(&key, &offer) {
                    self.st.reload_watched_and_select(Some(&rec.key));
                    self.sync_room_group_watch_flags();
                    self.st.growl.push(
                        GrowlKind::Success,
                        i18n::get("Price.ConvertedToPriceTitle"),
                        &i18n::fmt("Price.ConvertedToPriceMessage", &[&rec.name]),
                    );
                }
                self.pop_next_conversion_modal();
            }
            ModalKind::ConvertToAvailability { key, .. } => {
                if let Some((rec, _)) = stores::convert_to_availability_alert(&key) {
                    self.st.reload_watched_and_select(Some(&rec.key));
                    self.sync_room_group_watch_flags();
                    self.st.growl.push(
                        GrowlKind::Info,
                        i18n::get("Price.ConvertedToAvailabilityTitle"),
                        &i18n::fmt("Price.ConvertedToAvailabilityMessage", &[&rec.name]),
                    );
                }
                self.pop_next_conversion_modal();
            }
            ModalKind::ProxyEditor(mut pe) => {
                if !pe.draft_host.trim().is_empty() || !pe.draft_port.trim().is_empty() || !pe.draft_name.trim().is_empty() {
                    if let Err(err_key) = pe.commit_draft_to_selected() {
                        pe.status_msg = i18n::get(err_key).to_string();
                        pe.status_is_err = true;
                        let show_tip = matches!(err_key, "ProxyDialog.MissingHost" | "ProxyDialog.MissingPort");
                        self.st.show_modal(ModalKind::ProxyEditor(pe));
                        if show_tip {
                            self.st.teaching_tip.open(
                                TeachingTipKind::ProxyIncomplete,
                                self.st.proxy_host_anchor,
                                TeachingTipPlacement::Top,
                            );
                        }
                        return;
                    }
                }
                let mut cfg = stores::get_proxy_config();
                cfg.nodes = pe.nodes;
                stores::save_proxy_config(cfg);
                self.edit_host.clear_focus_to_parent();
            }
            ModalKind::ExpiredRoomsCleaned { .. } => {}
        }
    }

    fn handle_dialog_secondary(&mut self) {
        let Some(modal) = self.st.take_and_close_modal() else { return };
        match modal {
            ModalKind::CloseBehavior { remember } => {
                settings::save_close_behavior(false, remember);
                self.close_confirmed = true;
                unsafe {
                    let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            ModalKind::ConvertToPrice { key, .. } | ModalKind::ConvertToAvailability { key, .. } => {
                stores::remove_watched_room(&key);
                self.st.reload_watched_and_select(None);
                self.sync_room_group_watch_flags();
                self.pop_next_conversion_modal();
            }
            _ => {}
        }
    }

    fn handle_dialog_close(&mut self) {
        let Some(modal) = self.st.take_and_close_modal() else { return };
        match modal {
            ModalKind::PrivacyConsent => {
                self.close_confirmed = true;
                unsafe {
                    let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            ModalKind::ConvertToPrice { key, .. } | ModalKind::ConvertToAvailability { key, .. } => {
                self.st.dismissed_conversion_keys.insert(key);
                self.pop_next_conversion_modal();
            }
            ModalKind::ProxyEditor(_) => self.edit_host.clear_focus_to_parent(),
            _ => {}
        }
    }

    fn get_input_text(&self, id: InputId) -> String {
        match id {
            InputId::HotelSearch => self.st.hotel_search_text.clone(),
            InputId::HotelId => self.st.hotel_id_text.clone(),
            InputId::ExpectedPrice => self.st.expected_price_text.clone(),
            InputId::Interval => self.st.interval_text.clone(),
            InputId::GotifyUrl => self.st.gotify_url.clone(),
            InputId::GotifyToken => self.st.gotify_token.clone(),
            InputId::ProxyName => match &self.st.modal {
                Some(ModalKind::ProxyEditor(pe)) => pe.draft_name.clone(),
                _ => String::new(),
            },
            InputId::ProxyHost => match &self.st.modal {
                Some(ModalKind::ProxyEditor(pe)) => pe.draft_host.clone(),
                _ => String::new(),
            },
            InputId::ProxyPort => match &self.st.modal {
                Some(ModalKind::ProxyEditor(pe)) => pe.draft_port.clone(),
                _ => String::new(),
            },
            InputId::ProxyUser => match &self.st.modal {
                Some(ModalKind::ProxyEditor(pe)) => pe.draft_user.clone(),
                _ => String::new(),
            },
            InputId::ProxyPass => match &self.st.modal {
                Some(ModalKind::ProxyEditor(pe)) => pe.draft_pass.clone(),
                _ => String::new(),
            },
        }
    }

    fn set_input_text(&mut self, id: InputId, val: &str) {
        match id {
            InputId::HotelSearch => self.st.hotel_search_text = val.to_string(),
            InputId::HotelId => self.st.hotel_id_text = val.to_string(),
            InputId::ExpectedPrice => self.st.expected_price_text = val.to_string(),
            InputId::Interval => self.st.interval_text = val.to_string(),
            InputId::GotifyUrl => {
                self.st.gotify_url = val.to_string();
                settings::save_gotify_url(val);
            }
            InputId::GotifyToken => {
                self.st.gotify_token = val.to_string();
                settings::save_gotify_token(val);
            }
            InputId::ProxyName | InputId::ProxyHost | InputId::ProxyPort | InputId::ProxyUser | InputId::ProxyPass => {
                if let Some(ModalKind::ProxyEditor(pe)) = &mut self.st.modal {
                    match id {
                        InputId::ProxyName => pe.draft_name = val.to_string(),
                        InputId::ProxyHost => pe.draft_host = val.to_string(),
                        InputId::ProxyPort => pe.draft_port = val.to_string(),
                        InputId::ProxyUser => pe.draft_user = val.to_string(),
                        InputId::ProxyPass => pe.draft_pass = val.to_string(),
                        _ => {}
                    }
                }
            }
        }
    }

    fn on_edit_text_changed(&mut self) {
        let Some(id) = self.edit_host.active else { return };
        let mut txt = self.edit_host.get_text();
        if id.is_digits_only() {
            let filtered: String = txt.chars().filter(|c| c.is_ascii_digit()).collect();
            if filtered != txt {
                txt = filtered;
                self.edit_host.set_text_silently(&txt);
            }
        }
        self.set_input_text(id, &txt);

        match id {
            InputId::HotelSearch => {
                if txt.trim() != self.st.selected_hotel_name {
                    self.st.selected_hotel_id.clear();
                    self.st.selected_hotel_name.clear();
                }
                self.st.search_popup.version = self.st.search_popup.version.wrapping_add(1);
                if txt.trim().is_empty() {
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), IDT_SEARCH_DEBOUNCE);
                    }
                    self.st.search_popup.results.clear();
                    self.st.search_popup.selected_idx = None;
                    self.update_search_popup_for_focus();
                } else {
                    self.st.search_popup.set_mode(SearchDropMode::Searching, 56.0);
                    unsafe {
                        SetTimer(Some(self.hwnd), IDT_SEARCH_DEBOUNCE, 260, None);
                    }
                }
            }
            InputId::ExpectedPrice => {
                if let Ok(v) = txt.trim().parse::<f64>() {
                    self.commit_expected_price_value(v.max(0.0));
                }
            }
            InputId::Interval => {
                if let Ok(v) = txt.trim().parse::<f64>() {
                    if v > 0.0 {
                        let clamped = v.clamp(settings::MIN_INTERVAL_MINUTES, settings::MAX_INTERVAL_MINUTES);
                        settings::save_interval_minutes(clamped);
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_edit_special_key(&mut self, vk: u16) {
        let Some(id) = self.edit_host.active else { return };
        if vk == VK_ESCAPE.0 {
            self.st.close_popups();
            self.edit_host.clear_focus_to_parent();
            return;
        }
        if vk == VK_DOWN.0 && id == InputId::HotelSearch && self.st.search_popup.mode == SearchDropMode::Results {
            let n = self.st.search_popup.results.len().min(6);
            if n > 0 {
                self.st.search_popup.selected_idx = Some(match self.st.search_popup.selected_idx {
                    Some(i) => (i + 1) % n,
                    None => 0,
                });
            }
            return;
        }
        if vk == VK_UP.0 && id == InputId::HotelSearch && self.st.search_popup.mode == SearchDropMode::Results {
            let n = self.st.search_popup.results.len().min(6);
            if n > 0 {
                self.st.search_popup.selected_idx = Some(match self.st.search_popup.selected_idx {
                    Some(0) | None => n - 1,
                    Some(i) => i - 1,
                });
            }
            return;
        }
        if vk == VK_RETURN.0 {
            if id == InputId::HotelSearch {
                if self.st.search_popup.mode == SearchDropMode::Results {
                    let pick = self.st.search_popup.selected_idx.unwrap_or(0);
                    if let Some(item) = self.st.search_popup.results.get(pick).cloned() {
                        self.select_hotel_suggestion(&item);
                        return;
                    }
                }
                self.launch_hotel_search();
            } else if id == InputId::HotelId {
                self.edit_host.clear_focus_to_parent();
                self.start_fetch_rooms();
            } else if id == InputId::ExpectedPrice {
                self.commit_expected_price_input();
                self.edit_host.clear_focus_to_parent();
            } else if id == InputId::Interval {
                self.commit_interval_input();
                self.edit_host.clear_focus_to_parent();
            }
        }
        if vk == VK_TAB.0 {
            self.edit_host.clear_focus_to_parent();
        }
    }

    fn update_search_popup_for_focus(&mut self) {
        self.st.calendar_popup.set_open(false);
        self.st.combo_popup.set_open(None);
        self.st.profile_flyout.set_open(false);
        if self.st.hotel_search_text.trim().is_empty() {
            let recents = stores::get_recent_searches();
            if recents.is_empty() {
                self.st.search_popup.set_mode(SearchDropMode::Prompt, 56.0);
            } else {
                let th = search_popup_h(SearchDropMode::Recent, recents.len(), 0);
                self.st.search_popup.set_mode(SearchDropMode::Recent, th);
            }
        } else if !self.st.search_popup.results.is_empty() {
            let th = search_popup_h(SearchDropMode::Results, 0, self.st.search_popup.results.len());
            self.st.search_popup.set_mode(SearchDropMode::Results, th);
        } else {
            self.st.search_popup.set_mode(SearchDropMode::Prompt, 56.0);
        }
    }

    fn select_hotel_suggestion(&mut self, item: &stores::HotelSuggestion) {
        stores::add_recent_search(item);
        let id_str = item.hotel_id.to_string();
        self.st.hotel_search_text = item.name.clone();
        self.st.hotel_id_text = id_str.clone();
        self.st.selected_hotel_id = id_str;
        self.st.selected_hotel_name = item.name.clone();
        self.st.search_popup.set_mode(SearchDropMode::Hidden, 56.0);
        self.edit_host.clear_focus_to_parent();
        if session::is_signed_in() {
            self.start_fetch_rooms_ex(true);
        }
    }

    fn launch_hotel_search(&mut self) {
        let kw = self.st.hotel_search_text.trim().to_string();
        if kw.is_empty() {
            self.update_search_popup_for_focus();
            return;
        }
        self.st.search_popup.version = self.st.search_popup.version.wrapping_add(1);
        let ver = self.st.search_popup.version;
        self.st.search_popup.set_mode(SearchDropMode::Searching, 56.0);
        let tx = self.st.evt_tx.clone();
        let hwnd = self.hwnd.0 as usize;
        self.st.rt.spawn(async move {
            let items = search::search_hotels(&kw, 12).await;
            post_event(&tx, hwnd, AppEvent::HotelSearchDone { version: ver, keyword: kw, items });
        });
    }

    fn start_fetch_rooms(&mut self) {
        self.start_fetch_rooms_ex(false);
    }

    fn start_fetch_rooms_ex(&mut self, supersede: bool) {
        let hid = self.st.hotel_id_text.trim().to_string();
        if !crate::core::is_digits_only(&hid) || hid.parse::<i64>().unwrap_or(0) <= 0 {
            self.st.status_key = "Price.InvalidHotelId".to_string();
            self.st.status_count = None;
            self.st.status_detail.clear();
            return;
        }
        if self.st.check_in < Local::now().date_naive() {
            self.st.status_key = "Price.CheckInInPast".to_string();
            return;
        }
        if self.st.check_out <= self.st.check_in {
            self.st.status_key = "Price.InvalidDateRange".to_string();
            return;
        }
        if let Some(last) = self.st.last_room_query_at {
            if last.elapsed() < Duration::from_secs(30) {
                self.st.close_popups();
                let anchor = if self.st.fetch_btn_anchor.w > 0.0 {
                    self.st.fetch_btn_anchor
                } else {
                    self.st.query_card_anchor
                };
                self.st.teaching_tip.open(
                    TeachingTipKind::QueryRateLimit,
                    anchor,
                    TeachingTipPlacement::Bottom,
                );
                return;
            }
        }
        if self.st.fetching_rooms && !supersede {
            return;
        }

        self.st.close_popups();
        self.st.last_room_query_at = Some(Instant::now());
        self.st.query_version = self.st.query_version.wrapping_add(1);
        let ver = self.st.query_version;
        let cin = self.st.check_in;
        let cout = self.st.check_out;

        let had_cards = !self.st.group_items.is_empty();
        self.st.fetching_rooms = true;
        self.st.exit_pending_rooms = None;
        self.st.status_key = "Price.Loading".to_string();
        self.st.status_count = None;
        self.st.status_detail.clear();

        if had_cards {
            self.st.exiting_cards = true;
            self.st.exit_start = Instant::now();
            self.st.ring_opacity = Tween::settled(0.0);
            self.st.ring_scale = Tween::settled(0.86);
        } else {
            self.st.exiting_cards = false;
            self.st.ring_opacity = Tween::new(0.0, 1.0, 0, 300, Curve::EaseInOut);
            self.st.ring_scale = Tween::new(0.86, 1.0, 0, 300, Curve::EaseInOut);
        }

        let tx = self.st.evt_tx.clone();
        let hwnd = self.hwnd.0 as usize;
        let hid_for_rooms = hid.clone();
        self.st.rt.spawn(async move {
            let res = rooms::get_rooms(&hid_for_rooms, cin, cout, true).await;
            post_event(&tx, hwnd, AppEvent::RoomsFetched { version: ver, hotel_id: hid_for_rooms, cin, cout, res });
        });

        if self.st.selected_hotel_id != hid || self.st.selected_hotel_name.is_empty() {
            let tx2 = self.st.evt_tx.clone();
            let hid2 = hid;
            self.st.rt.spawn(async move {
                let name = rooms::get_hotel_name(&hid2).await;
                if !name.is_empty() {
                    post_event(&tx2, hwnd, AppEvent::HotelNameFetched { version: ver, hotel_id: hid2, name });
                }
            });
        }
    }

    fn finish_rooms_fetched(
        &mut self,
        ver: u64,
        hotel_id: String,
        cin: NaiveDate,
        cout: NaiveDate,
        res: Result<Vec<stores::HotelRoom>, String>,
    ) {
        if ver != self.st.query_version {
            return;
        }
        self.st.fetching_rooms = false;
        self.st.exiting_cards = false;
        self.st.ring_opacity = Tween::settled(0.0);
        self.st.ring_scale = Tween::settled(0.86);

        match res {
            Ok(raw) => {
                self.st.queried_hotel_id = hotel_id.clone();
                self.st.queried_check_in = cin;
                self.st.queried_check_out = cout;
                let watched_keys = stores::get_watched_keys();
                self.st.room_img_anims.clear();
                self.st.room_expand_anims.clear();
                self.st.room_pos_anims.clear();
                self.st.offer_layout_cache.clear();
                self.st.last_room_cols = 0;
                self.st.group_items = rooms::group_rooms(&raw, &hotel_id, cin, cout, &watched_keys);
                self.st.raw_rooms = raw;
                self.st.query_scroll = 0.0;
                self.st.query_scroll_target = 0.0;
                if self.st.group_items.is_empty() {
                    self.st.status_key = "Price.NoResults".to_string();
                    self.st.status_count = None;
                    self.st.card_enter_active = false;
                    self.record_fetch_outcome(false, None);
                } else {
                    self.st.status_key = "Price.ResultsCount".to_string();
                    self.st.status_count = Some(self.st.group_items.len());
                    self.st.card_enter_start = Instant::now();
                    self.st.card_enter_active = true;
                    self.record_fetch_outcome(true, None);
                    self.trigger_image_fetches();
                }
            }
            Err(err) => {
                self.st.group_items.clear();
                self.st.offer_layout_cache.clear();
                self.st.raw_rooms.clear();
                self.st.status_key = "Price.RequestFailed".to_string();
                self.st.status_count = None;
                self.st.status_detail = err.clone();
                if alert::is_session_expired_error(&err) && self.st.modal.is_none() {
                    let mut toast_payload: Option<(String, String)> = None;
                    if alert::notify_session_expired(&self.st.rt, &err, &mut |t, m| {
                        toast_payload = Some((t.to_string(), m.to_string()));
                    }) {
                        if let Some((t, m)) = toast_payload {
                            self.send_windows_toast(&t, &m, "", true);
                        }
                        self.st.show_modal(ModalKind::SessionExpired);
                    }
                } else if !alert::is_session_expired_error(&err) {
                    self.record_fetch_outcome(false, Some(&err));
                }
            }
        }
    }

    fn fetch_avatar_images(&mut self) {
        let mut urls = Vec::new();
        if let Some(ref prof) = self.st.profile {
            if self.st.images.needs_fetch(&prof.avatar_url) {
                self.st.images.mark_loading(&prof.avatar_url);
                urls.push(prof.avatar_url.clone());
            }
        }
        for acc in session::get_saved_accounts() {
            if self.st.images.needs_fetch(&acc.avatar_url) {
                self.st.images.mark_loading(&acc.avatar_url);
                urls.push(acc.avatar_url);
            }
        }
        for url in urls {
            let tx = self.st.evt_tx.clone();
            let hwnd = self.hwnd.0 as usize;
            self.st.rt.spawn(async move {
                match fetch_and_decode_image(&url).await {
                    Ok(img) => post_event(&tx, hwnd, AppEvent::ImageReady(img)),
                    Err(_) => post_event(&tx, hwnd, AppEvent::ImageFailed(url)),
                }
            });
        }
    }

    fn trigger_image_fetches(&mut self) {
        let gen_id = self.st.room_img_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let mut stage1_urls: Vec<String> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

        // Stage 1: prioritize EVERY room group's first image (index 0 / current) + user avatars first
        for g in &self.st.group_items {
            let idx = if g.current_image_idx < g.image_urls.len() {
                g.current_image_idx
            } else {
                0
            };
            if let Some(url) = g.image_urls.get(idx) {
                if self.st.images.needs_fetch(url) && seen.insert(url.clone()) {
                    self.st.images.mark_loading(url);
                    stage1_urls.push(url.clone());
                }
            }
        }
        if let Some(ref prof) = self.st.profile {
            if self.st.images.needs_fetch(&prof.avatar_url) && seen.insert(prof.avatar_url.clone()) {
                self.st.images.mark_loading(&prof.avatar_url);
                stage1_urls.push(prof.avatar_url.clone());
            }
        }
        for acc in session::get_saved_accounts() {
            if self.st.images.needs_fetch(&acc.avatar_url) && seen.insert(acc.avatar_url.clone()) {
                self.st.images.mark_loading(&acc.avatar_url);
                stage1_urls.push(acc.avatar_url);
            }
        }

        // Stage 2: round-robin carousel prefetch (all rooms' 2nd photo, then 3rd, etc.)
        let max_imgs = self
            .st
            .group_items
            .iter()
            .map(|g| g.image_urls.len())
            .max()
            .unwrap_or(0);
        let mut stage2_urls: Vec<String> = Vec::new();
        for round in 0..max_imgs {
            for g in &self.st.group_items {
                if let Some(url) = g.image_urls.get(round) {
                    if self.st.images.needs_fetch(url) && seen.insert(url.clone()) {
                        self.st.images.mark_loading(url);
                        stage2_urls.push(url.clone());
                    }
                }
            }
        }

        if stage1_urls.is_empty() && stage2_urls.is_empty() {
            return;
        }

        let tx = self.st.evt_tx.clone();
        let hwnd = self.hwnd.0 as usize;
        let gen_ref = self.st.room_img_gen.clone();
        self.st.rt.spawn(async move {
            // Stage 1: fetch all rooms' primary image concurrently (capped at 10 sockets) before starting carousel prefetch
            if !stage1_urls.is_empty() {
                let sem1 = Arc::new(tokio::sync::Semaphore::new(10));
                let mut handles = Vec::with_capacity(stage1_urls.len());
                for url in stage1_urls {
                    let tx_c = tx.clone();
                    let sem_c = sem1.clone();
                    handles.push(tokio::spawn(async move {
                        let _permit = sem_c.acquire_owned().await;
                        match fetch_and_decode_image(&url).await {
                            Ok(img) => post_event(&tx_c, hwnd, AppEvent::ImageReady(img)),
                            Err(_) => post_event(&tx_c, hwnd, AppEvent::ImageFailed(url)),
                        }
                    }));
                }
                let _ = tokio::time::timeout(Duration::from_millis(2000), async {
                    for h in handles {
                        let _ = h.await;
                    }
                })
                .await;
            }

            if gen_ref.load(Ordering::SeqCst) != gen_id || stage2_urls.is_empty() {
                return;
            }

            // Stage 2: background round-robin carousel prefetch (capped at 4 sockets, aborts if query changed)
            let sem2 = Arc::new(tokio::sync::Semaphore::new(4));
            for url in stage2_urls {
                if gen_ref.load(Ordering::SeqCst) != gen_id {
                    break;
                }
                let Ok(permit) = sem2.clone().acquire_owned().await else {
                    break;
                };
                let tx_c = tx.clone();
                let gen_c = gen_ref.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    if gen_c.load(Ordering::SeqCst) != gen_id {
                        return;
                    }
                    match fetch_and_decode_image(&url).await {
                        Ok(img) => post_event(&tx_c, hwnd, AppEvent::ImageReady(img)),
                        Err(_) => post_event(&tx_c, hwnd, AppEvent::ImageFailed(url)),
                    }
                });
            }
        });
    }

    fn add_room_to_monitor(&mut self, g_idx: usize, o_idx: usize) {
        let Some(g) = self.st.group_items.get(g_idx) else { return };
        let Some(o) = g.offers.get(o_idx) else { return };
        let hid = self.st.queried_hotel_id.clone();
        let hname = if self.st.selected_hotel_id == hid && !self.st.selected_hotel_name.is_empty() {
            self.st.selected_hotel_name.clone()
        } else {
            hid.clone()
        };
        let rec = stores::add_watched_room(
            &o.room,
            &hid,
            &hname,
            self.st.queried_check_in,
            self.st.queried_check_out,
        );
        if !rec.image_url.trim().is_empty() {
            let img_url = rec.image_url.clone();
            self.st.rt.spawn(async move {
                let _ = toast::fetch_and_cache_image(&img_url).await;
            });
        }
        self.st.reload_watched_and_select(Some(&rec.key));
        self.sync_room_group_watch_flags();
        self.st.growl.push(
            GrowlKind::Success,
            i18n::get("Price.RoomAddedTitle"),
            &i18n::fmt("Price.RoomAddedMessage", &[&rec.name]),
        );
    }

    fn add_availability_to_monitor(&mut self, g_idx: usize) {
        let Some(g) = self.st.group_items.get(g_idx) else { return };
        let hid = self.st.queried_hotel_id.clone();
        let hname = if self.st.selected_hotel_id == hid && !self.st.selected_hotel_name.is_empty() {
            self.st.selected_hotel_name.clone()
        } else {
            hid.clone()
        };
        let img = g.image_urls.first().cloned().unwrap_or_default();
        let rec = stores::add_availability_alert(
            &g.name,
            &g.summary,
            &img,
            &hid,
            &hname,
            self.st.queried_check_in,
            self.st.queried_check_out,
        );
        if !rec.image_url.trim().is_empty() {
            let img_url = rec.image_url.clone();
            self.st.rt.spawn(async move {
                let _ = toast::fetch_and_cache_image(&img_url).await;
            });
        }
        self.st.reload_watched_and_select(Some(&rec.key));
        self.sync_room_group_watch_flags();
        self.st.growl.push(
            GrowlKind::Success,
            i18n::get("Price.RoomAddedTitle"),
            &i18n::fmt("Price.AvailabilityAddedMessage", &[&rec.name]),
        );
    }

    fn sync_room_group_watch_flags(&mut self) {
        let keys = stores::get_watched_keys();
        self.st.offer_layout_cache.clear();
        for g in &mut self.st.group_items {
            g.is_availability_watched = keys.contains(&g.availability_key);
            for o in &mut g.offers {
                o.is_watched = keys.contains(&o.key);
            }
        }
    }

    fn commit_expected_price_input(&mut self) {
        let v = self.st.expected_price_text.trim().parse::<f64>().unwrap_or(0.0).max(0.0);
        self.commit_expected_price_value(v);
    }

    fn commit_expected_price_value(&mut self, val: f64) {
        let Some(rec) = self.st.selected_watched().cloned() else { return };
        if rec.is_availability_alert {
            return;
        }
        stores::update_watched_room(&rec.key, |r| {
            r.expected_price = val;
            r.last_notified_price = 0.0;
        });
        self.st.reload_watched_and_select(Some(&rec.key));
    }

    fn commit_interval_input(&mut self) {
        let v = self.st.interval_text.trim().parse::<f64>().unwrap_or(10.0);
        settings::save_interval_minutes(v);
        let saved = settings::get().interval_minutes;
        self.st.interval_text = format_compact_num(saved);
    }

    fn start_load_profile(&mut self) {
        self.st.profile_version = self.st.profile_version.wrapping_add(1);
        let ver = self.st.profile_version;
        self.st.profile_loading = true;
        let tx = self.st.evt_tx.clone();
        let hwnd = self.hwnd.0 as usize;
        self.st.rt.spawn(async move {
            let res = profile::get_profile().await;
            post_event(&tx, hwnd, AppEvent::ProfileFetched { version: ver, res });
        });
    }

    fn begin_add_account(&mut self) {
        self.st.adding_account = true;
        self.st.add_account_started_at = Some(Instant::now());
        self.st.add_account_old_sig = session::auth_signature();
        self.st.webview_snapshot = None;
        self.webview.switch_profile(&webview::new_ephemeral_profile_key(), true);
    }

    fn show_modal_preserving_webview(&mut self, modal: ModalKind) {
        if self.st.active_page == NavPage::Accounts
            && self.webview.visible
            && self.webview.ready
            && self.webview.nav_completed
        {
            self.webview.capture_snapshot();
            self.st.pending_modal_after_snapshot = Some((modal, Instant::now()));
        } else {
            self.st.show_modal(modal);
        }
    }

    fn on_webview_cookies(&mut self, cookies: Vec<session::StoredCookie>) {
        if cookies.is_empty() {
            return;
        }
        if self.st.adding_account {
            if !self.webview.nav_completed {
                return;
            }
            let incoming_sig = session::build_auth_signature(&cookies);
            if !self.st.add_account_old_sig.is_empty()
                && incoming_sig == self.st.add_account_old_sig
                && self
                    .st
                    .add_account_started_at
                    .is_some_and(|t0| t0.elapsed() < Duration::from_secs(3))
            {
                self.webview.clear_cookies();
                return;
            }
        }
        let sig_pre = session::auth_signature();
        let (saved, changed, added_slot) = session::replace_cookies(cookies.clone(), self.st.adding_account);
        if self.st.adding_account && added_slot {
            self.st.adding_account = false;
            self.st.add_account_started_at = None;
            self.st.webview_snapshot = None;
            self.st.consecutive_fetch_failures = 0;
            self.webview.adopt_pending_profile(&session::active_account_id());
            self.st.growl.push(
                GrowlKind::Success,
                i18n::get("Account.AddedTitle"),
                i18n::get("Account.AddedMessage"),
            );
            self.start_load_profile();
        } else if !self.st.adding_account
            && (changed || sig_pre != session::auth_signature())
            && session::is_signed_in()
        {
            if added_slot {
                self.st.consecutive_fetch_failures = 0;
                self.webview.adopt_pending_profile(&session::active_account_id());
            }
            if !saved {
                self.st.growl.push(
                    GrowlKind::Warning,
                    i18n::get("Account.ProfileHeader"),
                    i18n::get("Account.CookieSaveFailed"),
                );
            } else {
                self.st.growl.push(
                    GrowlKind::Success,
                    i18n::get("Account.ProfileHeader"),
                    &i18n::fmt("Account.SavedCookies", &[&cookies.len().to_string()]),
                );
            }
            self.start_load_profile();
        }
    }

    fn start_test_gotify(&mut self) {
        self.st.gotify_test_version = self.st.gotify_test_version.wrapping_add(1);
        let ver = self.st.gotify_test_version;
        self.st.gotify_testing = true;
        self.st.gotify_status_msg.clear();
        let cfg = settings::get();
        let tx = self.st.evt_tx.clone();
        let hwnd = self.hwnd.0 as usize;
        self.st.rt.spawn(async move {
            let res = gotify::send_message(
                &cfg.gotify_server_url,
                &cfg.gotify_token,
                i18n::get("Push.GotifyTestTitle"),
                i18n::get("Push.GotifyTestMessage"),
                cfg.gotify_priority,
            )
            .await;
            post_event(&tx, hwnd, AppEvent::GotifyTestFinished { version: ver, res });
        });
    }

    fn start_proxy_test(&mut self) {
        let Some(ModalKind::ProxyEditor(pe)) = &mut self.st.modal else { return };
        let node = ProxyNode {
            name: pe.draft_name.trim().to_string(),
            scheme: pe.draft_scheme,
            host: ProxyNode::normalize_host(&pe.draft_host),
            port: pe.draft_port.trim().parse::<u16>().unwrap_or(0),
            username: pe.draft_user.trim().to_string(),
            password_protected: String::new(),
        };
        if let Some(err_key) = node.validate(Some(&pe.draft_port), !pe.draft_pass.is_empty()) {
            pe.status_msg = i18n::get(err_key).to_string();
            pe.status_is_err = true;
            if matches!(err_key, "ProxyDialog.MissingHost" | "ProxyDialog.MissingPort") {
                self.st.teaching_tip.open(
                    TeachingTipKind::ProxyIncomplete,
                    self.st.proxy_host_anchor,
                    TeachingTipPlacement::Top,
                );
            }
            return;
        }
        pe.status_msg = i18n::get("ProxyDialog.Testing").to_string();
        pe.status_is_err = false;
        let idx = pe.selected.unwrap_or(usize::MAX);
        let tx = self.st.evt_tx.clone();
        let hwnd = self.hwnd.0 as usize;
        self.st.rt.spawn_blocking(move || {
            let res = stores::test_proxy_tcp(&node);
            post_event(&tx, hwnd, AppEvent::ProxyTestDone { index: idx, res });
        });
    }

    fn export_history(&mut self) {
        let rows = stores::build_history_export_rows();
        if rows.is_empty() {
            self.st.growl.push(
                GrowlKind::Info,
                i18n::get("ExportHistory.EmptyTitle"),
                i18n::get("ExportHistory.EmptyMessage"),
            );
            return;
        }
        let default_name = format!("hotel_price_history_{}.csv", Local::now().format("%Y%m%d_%H%M%S"));
        if let Some(path) = pick_save_csv_file(self.hwnd, &default_name) {
            let bytes = stores::export_history_csv_bytes(&rows);
            if fs::write(&path, &bytes).is_ok() {
                self.st.growl.push(
                    GrowlKind::Success,
                    i18n::get("ExportHistory.SuccessTitle"),
                    &i18n::fmt("ExportHistory.SuccessMessage", &[&rows.len().to_string()]),
                );
            }
        }
    }

    fn stop_monitoring(&mut self) {
        self.st.monitoring = false;
        self.st.monitor_version = self.st.monitor_version.wrapping_add(1);
        if let Some(tx) = self.st.monitor_wake_tx.take() {
            let _ = tx.send(());
        }
        self.tray.update_tooltip(false, self.st.watched_rooms.len());
        self.tray.refresh_taskbar_badge(false);
    }

    fn toggle_monitoring(&mut self) {
        if self.st.monitoring {
            self.stop_monitoring();
            self.st.growl.push(
                GrowlKind::Info,
                i18n::get("Monitor.StoppedTitle"),
                i18n::get("Monitor.StoppedMessage"),
            );
            return;
        }
        if !session::is_signed_in() {
            let (anchor, placement) = if self.st.active_page == NavPage::Monitor
                && self.st.monitor_subview == MonitorSubView::Monitoring
                && self.st.monitor_toggle_anchor.w > 0.0
            {
                (self.st.monitor_toggle_anchor, TeachingTipPlacement::Top)
            } else if self.st.query_card_anchor.w > 0.0 {
                (self.st.query_card_anchor, TeachingTipPlacement::Bottom)
            } else {
                (self.st.nav_accounts_anchor, TeachingTipPlacement::Right)
            };
            self.st.teaching_tip.open(TeachingTipKind::LoginPrompt, anchor, placement);
            return;
        }
        if self.st.watched_rooms.is_empty() {
            self.st.growl.push(
                GrowlKind::Warning,
                i18n::get("Monitor.NeedRoomsTitle"),
                i18n::get("Monitor.NeedRoomsMessage"),
            );
            return;
        }

        self.st.monitoring = true;
        self.st.monitor_version = self.st.monitor_version.wrapping_add(1);
        let ver = self.st.monitor_version;
        let (wake_tx, wake_rx) = tokio_mpsc::unbounded_channel();
        self.st.monitor_wake_tx = Some(wake_tx);
        self.spawn_monitor_loop(ver, wake_rx);
        self.tray.update_tooltip(true, self.st.watched_rooms.len());
        self.tray.refresh_taskbar_badge(true);

        let iv = format_compact_num(settings::get().interval_minutes);
        self.st.growl.push(
            GrowlKind::Success,
            i18n::get("Monitor.StartedTitle"),
            &i18n::fmt("Monitor.StartedMessage", &[&iv]),
        );
    }

    fn trigger_manual_refresh(&mut self) {
        if !session::is_signed_in() {
            let anchor = if self.st.refresh_btn_anchor.w > 0.0 {
                self.st.refresh_btn_anchor
            } else if self.st.monitor_toggle_anchor.w > 0.0 {
                self.st.monitor_toggle_anchor
            } else {
                self.st.nav_accounts_anchor
            };
            self.st.teaching_tip.open(
                TeachingTipKind::LoginPrompt,
                anchor,
                TeachingTipPlacement::Bottom,
            );
            return;
        }
        if self.st.refreshing_monitor || self.st.watched_rooms.is_empty() {
            return;
        }
        self.st.refreshing_monitor = true;
        let ver = self.st.monitor_version;
        let tx = self.st.evt_tx.clone();
        let hwnd = self.hwnd.0 as usize;
        let rooms_snapshot = stores::get_watched_rooms();
        self.st.rt.spawn(async move {
            let results = execute_monitor_batch(&rooms_snapshot).await;
            post_event(&tx, hwnd, AppEvent::MonitorRefreshDone { version: ver, results, next_delay: None });
        });
    }

    fn spawn_monitor_loop(&mut self, ver: u64, mut wake_rx: UnboundedReceiver<()>) {
        let tx = self.st.evt_tx.clone();
        let hwnd = self.hwnd.0 as usize;
        self.st.next_refresh_at = Instant::now();
        self.st.rt.spawn(async move {
            let today = Local::now().date_naive();
            loop {
                let rooms_snapshot = stores::get_watched_rooms();
                if rooms_snapshot.is_empty() {
                    let d = compute_next_delay();
                    tokio::select! {
                        _ = tokio::time::sleep(d) => {}
                        _ = wake_rx.recv() => { return; }
                    }
                    continue;
                }
                let groups = collect_shuffled_monitor_groups(&rooms_snapshot);
                let n = groups.len().max(1);
                let cycle_ms = compute_next_delay().as_millis() as u64;
                let base_slot = (cycle_ms / n as u64).max(500);
                for (hid, cin_s, cout_s) in groups {
                    let cin = NaiveDate::parse_from_str(&cin_s, "%Y-%m-%d").unwrap_or(today);
                    let cout = NaiveDate::parse_from_str(&cout_s, "%Y-%m-%d")
                        .unwrap_or_else(|_| cin.succ_opt().unwrap_or(today));
                    let res = rooms::get_rooms_for_monitor(&hid, cin, cout, false).await;
                    let gap_ms = if n <= 1 {
                        compute_next_delay().as_millis() as u64
                    } else {
                        let low = (base_slot * 75 / 100).max(500);
                        let high = (base_slot * 125 / 100).max(low);
                        rand::thread_rng().gen_range(low..=high)
                    };
                    let gap = Duration::from_millis(gap_ms);
                    post_event(
                        &tx,
                        hwnd,
                        AppEvent::MonitorRefreshDone {
                            version: ver,
                            results: vec![MonitorGroupResult {
                                hotel_id: hid,
                                check_in: cin_s,
                                check_out: cout_s,
                                res,
                            }],
                            next_delay: Some(gap),
                        },
                    );
                    tokio::select! {
                        _ = tokio::time::sleep(gap) => {}
                        _ = wake_rx.recv() => { return; }
                    }
                }
            }
        });
    }

    fn drain_app_events(&mut self) {
        while let Ok(ev) = self.evt_rx.try_recv() {
            match ev {
                AppEvent::HotelSearchDone { version, keyword: _, items } => {
                    if version == self.st.search_popup.version && self.st.search_popup.mode != SearchDropMode::Hidden {
                        self.st.search_popup.selected_idx = if items.is_empty() { None } else { Some(0) };
                        let next_mode = if items.is_empty() {
                            SearchDropMode::Empty
                        } else {
                            SearchDropMode::Results
                        };
                        let th = search_popup_h(next_mode, 0, items.len());
                        self.st.search_popup.results = items;
                        self.st.search_popup.set_mode(next_mode, th);
                    }
                }
                AppEvent::RoomsFetched { version, hotel_id, cin, cout, res } => {
                    if version != self.st.query_version {
                        continue;
                    }
                    if self.st.exiting_cards {
                        self.st.exit_pending_rooms = Some((version, hotel_id, cin, cout, res));
                    } else {
                        self.finish_rooms_fetched(version, hotel_id, cin, cout, res);
                    }
                }
                AppEvent::HotelNameFetched { version, hotel_id, name } => {
                    if version == self.st.query_version && self.st.hotel_id_text.trim() == hotel_id {
                        self.st.selected_hotel_id = hotel_id;
                        self.st.selected_hotel_name = name;
                    }
                }
                AppEvent::ProfileFetched { version, res } => {
                    if version == self.st.profile_version {
                        self.st.profile_loading = false;
                        if let Ok(opt) = res {
                            self.st.profile = opt;
                            self.fetch_avatar_images();
                        }
                    }
                }
                AppEvent::ImageReady(img) => {
                    self.st.images.insert_decoded(&self.gfx, img);
                }
                AppEvent::ImageFailed(url) => {
                    self.st.images.mark_failed(&url);
                }
                AppEvent::ToastFallback { title, msg } => {
                    self.tray.show_toast(&title, &msg);
                }
                AppEvent::GotifyTestFinished { version, res } => {
                    if version == self.st.gotify_test_version {
                        self.st.gotify_testing = false;
                        match res {
                            Ok(()) => {
                                self.st.gotify_status_msg = i18n::get("Push.GotifyTestSuccess").to_string();
                                self.st.gotify_status_is_err = false;
                                self.st.growl.push(
                                    GrowlKind::Success,
                                    i18n::get("Push.GotifyTestTitle"),
                                    i18n::get("Push.GotifyTestSuccess"),
                                );
                            }
                            Err(e) => {
                                let msg = match e {
                                    gotify::GotifyError::Http(code) => {
                                        i18n::fmt(e.resource_key(), &[&code.to_string()])
                                    }
                                    _ => i18n::get(e.resource_key()).to_string(),
                                };
                                self.st.gotify_status_msg = msg.clone();
                                self.st.gotify_status_is_err = true;
                                self.st.growl.push(GrowlKind::Error, i18n::get("Push.GotifyTestTitle"), &msg);
                            }
                        }
                    }
                }
                AppEvent::ProxyTestDone { index, res } => {
                    if let Some(ModalKind::ProxyEditor(pe)) = &mut self.st.modal {
                        if index == pe.selected.unwrap_or(usize::MAX) {
                            match res {
                                Ok(ms) => {
                                    pe.status_msg = i18n::fmt("ProxyDialog.TestOk", &[&format!("{ms} ms")]);
                                    pe.status_is_err = false;
                                }
                                Err(err) => {
                                    pe.status_msg = i18n::fmt("ProxyDialog.TestFail", &[&err]);
                                    pe.status_is_err = true;
                                }
                            }
                        }
                    }
                }
                AppEvent::MonitorRefreshDone { version, results, next_delay } => {
                    if next_delay.is_none() {
                        self.st.refreshing_monitor = false;
                    } else if version != self.st.monitor_version {
                        continue;
                    }
                    if self.st.monitoring && version == self.st.monitor_version {
                        if let Some(d) = next_delay {
                            self.st.next_refresh_at = Instant::now() + d;
                        }
                    }
                    self.process_monitor_results(results);
                }
            }
        }
    }

    fn record_fetch_outcome(&mut self, got_data: bool, err_detail: Option<&str>) {
        if got_data {
            self.st.consecutive_fetch_failures = 0;
            return;
        }
        self.st.consecutive_fetch_failures = self.st.consecutive_fetch_failures.saturating_add(1);
        if self.st.consecutive_fetch_failures >= 3 {
            let count = self.st.consecutive_fetch_failures;
            self.st.consecutive_fetch_failures = 0;
            let paused_monitor = if self.st.monitoring {
                self.stop_monitoring();
                true
            } else {
                false
            };
            if paused_monitor {
                logger::warn("Monitoring auto-paused after 3 consecutive fetch failures.");
                let title = i18n::get("FetchWarning.NotifyTitle");
                let msg = i18n::fmt("FetchWarning.NotifyMessage", &[&count.to_string()]);
                self.st.growl.push(GrowlKind::Warning, title, &msg);
                let mut toast_payload: Option<(String, String)> = None;
                alert::dispatch_alert_channels(&self.st.rt, title, &msg, &mut |t, m| {
                    toast_payload = Some((t.to_string(), m.to_string()));
                });
                if let Some((t, m)) = toast_payload {
                    self.send_windows_toast(&t, &m, "", false);
                }
            }
            if self.st.modal.is_none() {
                self.show_modal_preserving_webview(ModalKind::FetchFailureWarning {
                    count,
                    detail: err_detail.unwrap_or("").to_string(),
                    paused_monitor,
                });
            }
        }
    }

    fn process_monitor_results(&mut self, results: Vec<MonitorGroupResult>) {
        let now_dt = Local::now().into();
        let rec_hist = settings::get().record_history;
        let sel_key = self.st.selected_watched().map(|r| r.key.clone());
        let focused = unsafe { GetForegroundWindow() == self.hwnd };
        let mut any_push = false;
        let mut session_err: Option<String> = None;

        for grp in results {
            match grp.res {
                Err(e) => {
                    if alert::is_session_expired_error(&e) {
                        if session_err.is_none() {
                            session_err = Some(e);
                        }
                    } else {
                        self.record_fetch_outcome(false, Some(&e));
                    }
                }
                Ok(raw_rooms) => {
                    self.record_fetch_outcome(!raw_rooms.is_empty(), None);
                    let watched = stores::get_watched_rooms();
                    for mut rec in watched.into_iter().filter(|r| {
                        r.hotel_id == grp.hotel_id && r.check_in == grp.check_in && r.check_out == grp.check_out
                    }) {
                        if rec.is_availability_alert {
                            let avail_offer = raw_rooms
                                .iter()
                                .filter(|o| !o.is_sold_out && o.name == rec.name)
                                .min_by(|a, b| {
                                    let pa = stores::parse_price(&a.price);
                                    let pb = stores::parse_price(&b.price);
                                    let pa = if pa > 0.0 { pa } else { f64::MAX };
                                    let pb = if pb > 0.0 { pb } else { f64::MAX };
                                    pa.partial_cmp(&pb).unwrap_or(std::cmp::Ordering::Equal)
                                })
                                .cloned();

                            if let Some(offer) = avail_offer {
                                let p = stores::parse_price(&offer.price);
                                let img_url = if !rec.image_url.trim().is_empty() {
                                    rec.image_url.clone()
                                } else {
                                    offer.image_url.clone()
                                };
                                let mut pushed = false;
                                let mut toast_payload: Option<(String, String)> = None;
                                if alert::try_notify_availability(&self.st.rt, &mut rec, &offer.price, &mut |t, m| {
                                    toast_payload = Some((t.to_string(), m.to_string()));
                                }) {
                                    pushed = true;
                                    any_push = true;
                                    if let Some((t, m)) = toast_payload {
                                        self.send_windows_toast(&t, &m, &img_url, false);
                                    }
                                }
                                stores::update_watched_room(&rec.key, |w| {
                                    w.last_notified_price = rec.last_notified_price;
                                    w.price = offer.price.clone();
                                    if w.image_url.trim().is_empty() && !offer.image_url.trim().is_empty() {
                                        w.image_url = offer.image_url.clone();
                                    }
                                    if rec_hist || w.samples.is_empty() {
                                        w.samples.push(stores::PriceSample {
                                            timestamp: now_dt,
                                            price: p,
                                            pushed,
                                            is_available: true,
                                        });
                                    }
                                });
                                if !self.st.dismissed_conversion_keys.contains(&rec.key)
                                    && !self.st.pending_conversions.iter().any(|c| c.key == rec.key)
                                {
                                    let trimmed = offer.price.trim();
                                    let disp_p = if trimmed.starts_with('¥') || trimmed.starts_with('￥') {
                                        trimmed.to_string()
                                    } else {
                                        format!("¥{trimmed}")
                                    };
                                    self.st.pending_conversions.push(ConversionPromptItem {
                                        is_to_price: true,
                                        key: rec.key.clone(),
                                        hotel: alert::hotel_display_name(&rec),
                                        room: rec.name.clone(),
                                        stay: format!("{} ~ {}", rec.check_in, rec.check_out),
                                        price: disp_p,
                                        offer_details: offer.details.clone(),
                                        offer: Some(offer),
                                    });
                                }
                            } else if rec_hist {
                                stores::update_watched_room(&rec.key, |w| {
                                    w.last_notified_price = 0.0;
                                    w.samples.push(stores::PriceSample {
                                        timestamp: now_dt,
                                        price: 0.0,
                                        pushed: false,
                                        is_available: false,
                                    });
                                });
                            }
                        } else {
                            let matched = raw_rooms
                                .iter()
                                .find(|o| stores::room_key(&rec.hotel_id, &rec.check_in, &rec.check_out, &o.name, &o.details) == rec.key)
                                .cloned();
                            if let Some(offer) = matched {
                                if offer.is_sold_out {
                                    if !self.st.dismissed_conversion_keys.contains(&rec.key)
                                        && !self.st.pending_conversions.iter().any(|c| c.key == rec.key)
                                    {
                                        self.st.pending_conversions.push(ConversionPromptItem {
                                            is_to_price: false,
                                            key: rec.key.clone(),
                                            hotel: alert::hotel_display_name(&rec),
                                            room: rec.name.clone(),
                                            stay: format!("{} ~ {}", rec.check_in, rec.check_out),
                                            price: String::new(),
                                            offer_details: String::new(),
                                            offer: None,
                                        });
                                    }
                                    continue;
                                }
                                let p = stores::parse_price(&offer.price);
                                if p <= 0.0 {
                                    continue;
                                }
                                let prev_price = rec.samples.iter().rev().find(|s| s.price > 0.0).map(|s| s.price).unwrap_or(0.0);
                                let img_url = if !rec.image_url.trim().is_empty() {
                                    rec.image_url.clone()
                                } else {
                                    offer.image_url.clone()
                                };
                                let mut pushed = false;
                                let mut toast_payload: Option<(String, String)> = None;
                                if alert::try_notify_price(&self.st.rt, &mut rec, &offer.price, &mut |t, m| {
                                    toast_payload = Some((t.to_string(), m.to_string()));
                                }) {
                                    pushed = true;
                                    any_push = true;
                                    if let Some((t, m)) = toast_payload {
                                        self.send_windows_toast(&t, &m, &img_url, false);
                                    }
                                }
                                if prev_price > 0.0 && p < prev_price - 0.01 {
                                    let drop = PriceDropRecord {
                                        hotel_id: rec.hotel_id.clone(),
                                        hotel_name: alert::hotel_display_name(&rec),
                                        room_name: rec.name.clone(),
                                        old_price: prev_price,
                                        new_price: p,
                                        check_in: rec.check_in.clone(),
                                        check_out: rec.check_out.clone(),
                                        pushed,
                                        timestamp: now_dt,
                                    };
                                    stores::add_price_drop(drop);
                                    self.st.price_drops = stores::get_price_drops();
                                }
                                stores::update_watched_room(&rec.key, |w| {
                                    w.last_notified_price = rec.last_notified_price;
                                    w.price = offer.price.clone();
                                    if w.image_url.trim().is_empty() && !offer.image_url.trim().is_empty() {
                                        w.image_url = offer.image_url.clone();
                                    }
                                    if rec_hist || w.samples.is_empty() {
                                        w.samples.push(stores::PriceSample {
                                            timestamp: now_dt,
                                            price: p,
                                            pushed,
                                            is_available: true,
                                        });
                                    }
                                });
                            }
                        }
                    }
                }
            }
        }

        if any_push {
            self.tray.on_push_sent(focused, self.st.monitoring);
        }
        if let Some(err) = session_err {
            let mut toast_payload: Option<(String, String)> = None;
            if alert::notify_session_expired(&self.st.rt, &err, &mut |t, m| {
                toast_payload = Some((t.to_string(), m.to_string()));
            }) {
                if let Some((t, m)) = toast_payload {
                    self.send_windows_toast(&t, &m, "", true);
                }
                if self.st.modal.is_none() {
                    self.st.show_modal(ModalKind::SessionExpired);
                }
            }
        }
        self.st.reload_watched_and_select(sel_key.as_deref());
        if self.st.modal.is_none() {
            self.pop_next_conversion_modal();
        }
    }

    fn pop_next_conversion_modal(&mut self) {
        if self.st.modal.is_some() {
            return;
        }
        if let Some(item) = self.st.pending_conversions.pop() {
            if item.is_to_price {
                if let Some(offer) = item.offer {
                    self.st.show_modal(ModalKind::ConvertToPrice {
                        key: item.key,
                        hotel: item.hotel,
                        room: item.room,
                        stay: item.stay,
                        price: item.price,
                        offer_details: item.offer_details,
                        offer,
                    });
                }
            } else {
                self.st.show_modal(ModalKind::ConvertToAvailability {
                    key: item.key,
                    hotel: item.hotel,
                    room: item.room,
                    stay: item.stay,
                });
            }
        }
    }

    fn send_windows_toast(&mut self, title: &str, msg: &str, image_url: &str, open_account: bool) {
        let act_lbl = i18n::get(if open_account {
            "Push.SessionExpiredAction"
        } else {
            "Push.NotificationOpen"
        })
        .to_string();
        let tx = self.st.evt_tx.clone();
        let hwnd_raw = self.hwnd.0 as usize;
        let t = title.to_string();
        let m = msg.to_string();
        let url = image_url.trim().to_string();
        self.st.rt.spawn(async move {
            let image_path = if url.is_empty() {
                None
            } else if let Some(cached) = toast::cached_image_path(&url) {
                Some(cached)
            } else {
                toast::fetch_and_cache_image(&url).await
            };
            let t_cl = t.clone();
            let m_cl = m.clone();
            let ok = tokio::task::spawn_blocking(move || {
                let h = HWND(hwnd_raw as *mut std::ffi::c_void);
                toast::send_toast(h, &t_cl, &m_cl, image_path.as_deref(), &act_lbl, open_account)
            })
            .await
            .unwrap_or(false);
            if !ok {
                post_event(&tx, hwnd_raw, AppEvent::ToastFallback { title: t, msg: m });
            }
        });
    }

    fn open_url(&self, target: &str) {
        let verb = HSTRING::from("open");
        let file = HSTRING::from(target);
        unsafe {
            let _ = ShellExecuteW(
                Some(self.hwnd),
                &verb,
                &file,
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

fn compute_next_delay() -> Duration {
    let cfg = settings::get();
    let base_ms = (cfg.interval_minutes * 60_000.0).max(500.0);
    let ms = if cfg.random_jitter {
        let factor = rand::thread_rng().gen_range(0.9..=1.1);
        (base_ms * factor).round() as u64
    } else {
        base_ms.round() as u64
    };
    Duration::from_millis(ms.max(500))
}

fn collect_shuffled_monitor_groups(rooms_snapshot: &[stores::WatchedRoomRecord]) -> Vec<(String, String, String)> {
    let mut set: BTreeSet<(String, String, String)> = BTreeSet::new();
    for r in rooms_snapshot {
        set.insert((r.hotel_id.clone(), r.check_in.clone(), r.check_out.clone()));
    }
    let mut groups: Vec<_> = set.into_iter().collect();
    groups.shuffle(&mut rand::thread_rng());
    groups
}

async fn execute_monitor_batch(rooms_snapshot: &[stores::WatchedRoomRecord]) -> Vec<MonitorGroupResult> {
    let groups = collect_shuffled_monitor_groups(rooms_snapshot);
    let today = Local::now().date_naive();
    let mut out = Vec::with_capacity(groups.len());
    for (idx, (hid, cin_s, cout_s)) in groups.into_iter().enumerate() {
        if idx > 0 {
            let pause_ms = rand::thread_rng().gen_range(450..=950);
            tokio::time::sleep(Duration::from_millis(pause_ms)).await;
        }
        let cin = NaiveDate::parse_from_str(&cin_s, "%Y-%m-%d").unwrap_or(today);
        let cout = NaiveDate::parse_from_str(&cout_s, "%Y-%m-%d")
            .unwrap_or_else(|_| cin.succ_opt().unwrap_or(today));
        let res = rooms::get_rooms_for_monitor(&hid, cin, cout, false).await;
        out.push(MonitorGroupResult {
            hotel_id: hid,
            check_in: cin_s,
            check_out: cout_s,
            res,
        });
    }
    out
}
