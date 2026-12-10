use crate::core::{app_data_dir, logger};
use crate::ctrip::session::{self, StoredCookie};
use rand::Rng;
use std::collections::HashMap;
use std::path::PathBuf;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller,
    ICoreWebView2Environment, ICoreWebView2Settings2, ICoreWebView2_2,
    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
};
use webview2_com::{
    CapturePreviewCompletedHandler, CoTaskMemPWSTR, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, GetCookiesCompletedHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
};
use windows::core::{Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::STREAM_SEEK_SET;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, MoveWindow, PostMessageW, RegisterClassW, ShowWindow, SW_HIDE,
    SW_SHOWNA, WM_APP, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN,
};

unsafe extern "system" fn wv_host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub const WM_WEBVIEW_EVENT: u32 = WM_APP + 11;
pub const WV_EVT_READY: usize = 1;
pub const WV_EVT_FAILED: usize = 2;
pub const WV_EVT_NAV_DONE: usize = 3;
pub const WV_EVT_COOKIES_READY: usize = 4;
pub const WV_EVT_SNAPSHOT_READY: usize = 5;

const ACCOUNT_URL: &str = "https://m.ctrip.com/webapp/h5myinfo/accounts";
const HIDE_SCROLLBAR_JS: &str = r#"(function(){const id='__ctrip_hide_outer_scrollbar';const apply=()=>{if(!document.documentElement||document.getElementById(id))return;const s=document.createElement('style');s.id=id;s.textContent='html,body{scrollbar-width:none!important;}html::-webkit-scrollbar,body::-webkit-scrollbar{display:none!important;width:0!important;height:0!important;}';(document.head||document.documentElement).appendChild(s);};apply();document.addEventListener('DOMContentLoaded',apply,{once:true});})();"#;

pub struct WvReadyPayload {
    pub gen: u64,
    pub ctrl: ICoreWebView2Controller,
}

pub struct WvCookiesPayload {
    pub gen: u64,
    pub cookies: Vec<StoredCookie>,
}

pub struct WvSnapshotPayload {
    pub gen: u64,
    pub png: Vec<u8>,
}

fn profiles_root() -> PathBuf {
    app_data_dir().join("WebView2").join("profiles")
}

fn is_safe_profile_segment(key: &str) -> bool {
    !key.is_empty()
        && !key.contains('/')
        && !key.contains('\\')
        && !key.contains("..")
}

pub fn new_ephemeral_profile_key() -> String {
    let mut bytes = [0u8; 6];
    rand::thread_rng().fill(&mut bytes);
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("pending_{hex}")
}

pub fn remove_profile_dir(profile_key: &str) {
    let key = profile_key.trim();
    if !is_safe_profile_segment(key) {
        return;
    }
    let _ = std::fs::remove_dir_all(profiles_root().join(key));
}

pub fn cleanup_unused_profiles(valid_account_ids: &[String]) {
    let root = profiles_root();
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for ent in entries.flatten() {
        let path = ent.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with("pending_") || !valid_account_ids.iter().any(|id| id == name) {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

pub struct WebViewHost {
    parent_hwnd: HWND,
    pub host_hwnd: HWND,
    pub env: Option<ICoreWebView2Environment>,
    pub controller: Option<ICoreWebView2Controller>,
    pub webview: Option<ICoreWebView2>,
    pub init_started: bool,
    pub ready: bool,
    pub failed_msg: Option<String>,
    pub nav_completed: bool,
    pub visible: bool,
    pub last_rect: RECT,
    pub pending_cookies: Option<Vec<StoredCookie>>,
    pub snapshot_in_flight: bool,
    pub active_profile_key: String,
    pub env_generation: u64,
}

impl WebViewHost {
    pub fn new(parent_hwnd: HWND, initial_profile_key: String) -> Self {
        let cls = HSTRING::from("HotelPriceMonitorWebViewHost");
        let wc = WNDCLASSW {
            lpszClassName: PCWSTR(cls.as_ptr()),
            lpfnWndProc: Some(wv_host_wnd_proc),
            hInstance: unsafe { GetModuleHandleW(None).unwrap_or_default().into() },
            ..Default::default()
        };
        unsafe {
            RegisterClassW(&wc);
        }
        let empty = HSTRING::from("");
        let host_hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                &cls,
                &empty,
                WS_CHILD | WS_CLIPCHILDREN,
                0,
                0,
                10,
                10,
                Some(parent_hwnd),
                None,
                None,
                None,
            )
            .unwrap_or_default()
        };
        let profile_key = if initial_profile_key.trim().is_empty() {
            new_ephemeral_profile_key()
        } else {
            initial_profile_key
        };
        Self {
            parent_hwnd,
            host_hwnd,
            env: None,
            controller: None,
            webview: None,
            init_started: false,
            ready: false,
            failed_msg: None,
            nav_completed: false,
            visible: false,
            last_rect: RECT::default(),
            pending_cookies: None,
            snapshot_in_flight: false,
            active_profile_key: profile_key,
            env_generation: 1,
        }
    }

    pub fn ensure_started(&mut self) {
        if self.init_started || self.host_hwnd.is_invalid() {
            return;
        }
        if !is_safe_profile_segment(self.active_profile_key.trim()) {
            self.active_profile_key = new_ephemeral_profile_key();
        }
        self.init_started = true;
        let user_data = profiles_root().join(&self.active_profile_key);
        let _ = std::fs::create_dir_all(&user_data);
        let ud_w = HSTRING::from(user_data.to_string_lossy().as_ref());
        let parent_main = self.parent_hwnd;
        let host_hwnd = self.host_hwnd;
        let gen = self.env_generation;

        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |err, env| {
                if let Err(e) = err {
                    logger::warn(&format!("WebView2 env failed: {e}"));
                    unsafe {
                        let _ = PostMessageW(Some(parent_main), WM_WEBVIEW_EVENT, WPARAM(WV_EVT_FAILED), LPARAM(0));
                    }
                    return Ok(());
                }
                let Some(env) = env else {
                    unsafe {
                        let _ = PostMessageW(Some(parent_main), WM_WEBVIEW_EVENT, WPARAM(WV_EVT_FAILED), LPARAM(0));
                    }
                    return Ok(());
                };
                let ctrl_handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                    move |err2, ctrl| {
                        if let Err(e) = err2 {
                            logger::warn(&format!("WebView2 controller failed: {e}"));
                            unsafe {
                                let _ = PostMessageW(
                                    Some(parent_main),
                                    WM_WEBVIEW_EVENT,
                                    WPARAM(WV_EVT_FAILED),
                                    LPARAM(0),
                                );
                            }
                            return Ok(());
                        }
                        if let Some(ctrl) = ctrl {
                            let boxed = Box::new(WvReadyPayload { gen, ctrl });
                            let ptr = Box::into_raw(boxed) as isize;
                            unsafe {
                                let _ = PostMessageW(
                                    Some(parent_main),
                                    WM_WEBVIEW_EVENT,
                                    WPARAM(WV_EVT_READY),
                                    LPARAM(ptr),
                                );
                            }
                        }
                        Ok(())
                    },
                ));
                unsafe {
                    let _ = env.CreateCoreWebView2Controller(host_hwnd, &ctrl_handler);
                }
                Ok(())
            },
        ));

        let res = unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                PCWSTR(ud_w.as_ptr()),
                None,
                &handler,
            )
        };
        if let Err(e) = res {
            self.failed_msg = Some(e.to_string());
            unsafe {
                let _ = PostMessageW(
                    Some(self.parent_hwnd),
                    WM_WEBVIEW_EVENT,
                    WPARAM(WV_EVT_FAILED),
                    LPARAM(0),
                );
            }
        }
    }

    pub fn attach_controller(&mut self, ptr: isize, restore_cookies: bool) {
        if ptr == 0 {
            return;
        }
        let payload = unsafe { *Box::from_raw(ptr as *mut WvReadyPayload) };
        if payload.gen != self.env_generation {
            unsafe {
                let _ = payload.ctrl.Close();
            }
            return;
        }
        let ctrl = payload.ctrl;
        let Ok(wv) = (unsafe { ctrl.CoreWebView2() }) else {
            self.failed_msg = Some("CoreWebView2 unavailable".into());
            return;
        };
        let parent_main = self.parent_hwnd;
        let gen = self.env_generation;
        unsafe {
            let mut tok1 = 0i64;
            let _ = wv.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_s, args| {
                    if let Some(a) = args {
                        let mut u = PWSTR::null();
                        if a.Uri(&mut u).is_ok() {
                            let s = CoTaskMemPWSTR::from(u).to_string();
                            if !(s.starts_with("https://") || s.starts_with("http://") || s.starts_with("about:")) {
                                let _ = a.SetCancel(true);
                            }
                        }
                    }
                    Ok(())
                })),
                &mut tok1,
            );

            let mut tok2 = 0i64;
            let _ = wv.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |sender, _args| {
                    if let Some(wv2) = sender {
                        let js = HSTRING::from(HIDE_SCROLLBAR_JS);
                        let _ = wv2.ExecuteScript(&js, None);
                    }
                    let _ = PostMessageW(
                        Some(parent_main),
                        WM_WEBVIEW_EVENT,
                        WPARAM(WV_EVT_NAV_DONE),
                        LPARAM(gen as isize),
                    );
                    Ok(())
                })),
                &mut tok2,
            );
        }

        self.controller = Some(ctrl);
        if let Ok(settings) = unsafe { wv.Settings() } {
            if let Ok(settings2) = settings.cast::<ICoreWebView2Settings2>() {
                let mut ua_ptr = PWSTR::null();
                if unsafe { settings2.UserAgent(&mut ua_ptr) }.is_ok() {
                    let ua = CoTaskMemPWSTR::from(ua_ptr).to_string();
                    crate::ctrip::http::set_browser_user_agent(&ua);
                }
            }
        }
        self.webview = Some(wv);
        self.ready = true;
        self.apply_bounds(self.last_rect);
        self.set_visible(self.visible);
        if restore_cookies {
            self.restore_session_cookies();
        } else {
            self.clear_cookies();
        }
        self.navigate_accounts();
    }

    pub fn navigate_accounts(&mut self) {
        if let Some(ref wv) = self.webview {
            self.nav_completed = false;
            let u = HSTRING::from(ACCOUNT_URL);
            unsafe {
                let _ = wv.Navigate(&u);
            }
        }
    }

    pub fn capture_snapshot(&mut self) {
        if self.snapshot_in_flight || !self.ready || !self.nav_completed {
            return;
        }
        let Some(ref wv) = self.webview else { return };
        let Some(stream) = (unsafe { SHCreateMemStream(None) }) else {
            return;
        };
        self.snapshot_in_flight = true;
        let parent_main = self.parent_hwnd;
        let gen = self.env_generation;
        let stream_for_cb = stream.clone();
        let handler = CapturePreviewCompletedHandler::create(Box::new(move |err| {
            let mut png_bytes = Vec::new();
            if err.is_ok() {
                unsafe {
                    if stream_for_cb.Seek(0, STREAM_SEEK_SET, None).is_ok() {
                        let mut buf = [0u8; 8192];
                        loop {
                            let mut read = 0u32;
                            let hr = stream_for_cb.Read(
                                buf.as_mut_ptr() as *mut _,
                                buf.len() as u32,
                                Some(&mut read),
                            );
                            if hr.is_err() || read == 0 {
                                break;
                            }
                            png_bytes.extend_from_slice(&buf[..read as usize]);
                        }
                    }
                }
            }
            let ptr = Box::into_raw(Box::new(WvSnapshotPayload {
                gen,
                png: png_bytes,
            })) as isize;
            unsafe {
                let _ = PostMessageW(
                    Some(parent_main),
                    WM_WEBVIEW_EVENT,
                    WPARAM(WV_EVT_SNAPSHOT_READY),
                    LPARAM(ptr),
                );
            }
            Ok(())
        }));
        if unsafe { wv.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &handler) }.is_err() {
            self.snapshot_in_flight = false;
        }
    }

    pub fn restore_session_cookies(&self) {
        let Some(ref wv) = self.webview else { return };
        let Ok(wv2) = wv.cast::<ICoreWebView2_2>() else { return };
        let Ok(mgr) = (unsafe { wv2.CookieManager() }) else { return };
        unsafe {
            let _ = mgr.DeleteAllCookies();
        }
        for c in session::get_runtime_cookies() {
            let n = HSTRING::from(&c.name);
            let v = HSTRING::from(&c.value);
            let dom = HSTRING::from(".ctrip.com");
            let path = HSTRING::from(if c.path.is_empty() { "/" } else { &c.path });
            unsafe {
                if let Ok(ck) = mgr.CreateCookie(&n, &v, &dom, &path) {
                    let _ = ck.SetIsHttpOnly(c.http_only);
                    let _ = ck.SetIsSecure(c.secure);
                    let exp = c.expires_unix();
                    if exp > 0 {
                        let _ = ck.SetExpires(exp as f64);
                    }
                    let _ = mgr.AddOrUpdateCookie(&ck);
                }
            }
        }
    }

    pub fn clear_cookies(&self) {
        let Some(ref wv) = self.webview else { return };
        let Ok(wv2) = wv.cast::<ICoreWebView2_2>() else { return };
        let Ok(mgr) = (unsafe { wv2.CookieManager() }) else { return };
        unsafe {
            let _ = mgr.DeleteAllCookies();
        }
    }

    pub fn poll_cookies(&self) {
        let Some(ref wv) = self.webview else { return };
        let Ok(wv2) = wv.cast::<ICoreWebView2_2>() else { return };
        let Ok(mgr) = (unsafe { wv2.CookieManager() }) else { return };
        let url_w = HSTRING::from("");
        let parent_main = self.parent_hwnd;
        let gen = self.env_generation;
        let handler = GetCookiesCompletedHandler::create(Box::new(move |err, list| {
            if err.is_err() {
                return Ok(());
            }
            let Some(list) = list else {
                return Ok(());
            };
            let mut count = 0u32;
            unsafe {
                if list.Count(&mut count).is_err() {
                    return Ok(());
                }
            }
            let mut out: HashMap<(String, String), StoredCookie> = HashMap::new();
            for i in 0..count {
                unsafe {
                    let Ok(c) = list.GetValueAtIndex(i) else { continue };
                    let mut dom_ptr = PWSTR::null();
                    if c.Domain(&mut dom_ptr).is_ok() {
                        let dom = CoTaskMemPWSTR::from(dom_ptr).to_string().to_ascii_lowercase();
                        let clean_dom = dom.trim_start_matches('.');
                        if !(clean_dom == "ctrip.com" || clean_dom.ends_with(".ctrip.com")) {
                            continue;
                        }
                    }
                    let mut n_ptr = PWSTR::null();
                    let mut v_ptr = PWSTR::null();
                    let mut p_ptr = PWSTR::null();
                    if c.Name(&mut n_ptr).is_err() || c.Value(&mut v_ptr).is_err() {
                        continue;
                    }
                    let name = CoTaskMemPWSTR::from(n_ptr).to_string();
                    let value = CoTaskMemPWSTR::from(v_ptr).to_string();
                    let path = if c.Path(&mut p_ptr).is_ok() {
                        CoTaskMemPWSTR::from(p_ptr).to_string()
                    } else {
                        "/".to_string()
                    };
                    let mut exp = 0.0f64;
                    let _ = c.Expires(&mut exp);
                    if exp > 0.0 && exp <= chrono::Utc::now().timestamp() as f64 {
                        continue;
                    }
                    let mut sec = BOOL(0);
                    let mut http_only = BOOL(0);
                    let _ = c.IsSecure(&mut sec);
                    let _ = c.IsHttpOnly(&mut http_only);
                    let sc = StoredCookie {
                        name: name.clone(),
                        value,
                        path: if path.is_empty() { "/".into() } else { path },
                        expires: StoredCookie::from_unix_expires(exp),
                        secure: sec.as_bool(),
                        http_only: http_only.as_bool(),
                    };
                    out.insert((name, sc.path.clone()), sc);
                }
            }
            let vec_cookies: Vec<StoredCookie> = out.into_values().collect();
            let ptr = Box::into_raw(Box::new(WvCookiesPayload {
                gen,
                cookies: vec_cookies,
            })) as isize;
            unsafe {
                let _ = PostMessageW(
                    Some(parent_main),
                    WM_WEBVIEW_EVENT,
                    WPARAM(WV_EVT_COOKIES_READY),
                    LPARAM(ptr),
                );
            }
            Ok(())
        }));
        unsafe {
            let _ = mgr.GetCookies(&url_w, &handler);
        }
    }

    pub fn set_bounds(&mut self, rect_px: RECT, visible: bool) {
        self.last_rect = rect_px;
        self.visible = visible;
        self.apply_bounds(rect_px);
        self.set_visible(visible);
    }

    fn apply_bounds(&self, rect_px: RECT) {
        let w = (rect_px.right - rect_px.left).max(1);
        let h = (rect_px.bottom - rect_px.top).max(1);
        unsafe {
            let _ = MoveWindow(self.host_hwnd, rect_px.left, rect_px.top, w, h, true);
            if let Some(ref ctrl) = self.controller {
                let _ = ctrl.SetBounds(RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                });
            }
        }
    }

    fn set_visible(&self, visible: bool) {
        unsafe {
            let _ = ShowWindow(self.host_hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
            if let Some(ref ctrl) = self.controller {
                let _ = ctrl.SetIsVisible(visible);
            }
        }
    }

    pub fn switch_profile(&mut self, profile_key: &str, start_immediately: bool) {
        let key = if profile_key.trim().is_empty() {
            new_ephemeral_profile_key()
        } else {
            profile_key.trim().to_string()
        };
        if self.active_profile_key == key && (self.init_started || self.ready) {
            if !start_immediately {
                self.close();
            }
            return;
        }
        self.close();
        self.active_profile_key = key;
        if start_immediately {
            self.ensure_started();
        }
    }

    pub fn adopt_pending_profile(&mut self, new_account_id: &str) {
        let old_key = self.active_profile_key.clone();
        self.close();
        if !new_account_id.trim().is_empty() {
            self.active_profile_key = new_account_id.trim().to_string();
            if old_key.starts_with("pending_") && is_safe_profile_segment(&self.active_profile_key) {
                let src = profiles_root().join(&old_key);
                let dst = profiles_root().join(&self.active_profile_key);
                if src.exists() && !dst.exists() {
                    let _ = std::fs::rename(&src, &dst);
                }
            }
        } else {
            self.active_profile_key = new_ephemeral_profile_key();
        }
    }

    pub fn close(&mut self) {
        self.env_generation = self.env_generation.wrapping_add(1);
        self.init_started = false;
        self.ready = false;
        self.nav_completed = false;
        self.snapshot_in_flight = false;
        self.failed_msg = None;
        if let Some(ctrl) = self.controller.take() {
            unsafe {
                let _ = ctrl.Close();
            }
        }
        self.webview = None;
        self.env = None;
    }
}
