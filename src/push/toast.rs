use crate::core::{app_data_dir, i18n, settings};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Once, OnceLock};
use std::time::Duration;
use windows::core::{IInspectable, HSTRING, PCWSTR};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_TOAST_ACTIVATED: u32 = WM_APP + 25;
const AUMID: &str = "Liu233c.HotelPriceMonitor";
static INIT_ONCE: Once = Once::new();
static APP_ICON_BYTES: &[u8] = include_bytes!("../../assets/AppIcon.ico");
static HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn http_client() -> &'static reqwest::Client {
    HTTP_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .connect_timeout(Duration::from_secs(2))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

pub fn prewarm_registration() {
    ensure_registered();
}

fn ensure_registered() {
    INIT_ONCE.call_once(|| {
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(AUMID));
        }

        let icon_path = app_data_dir().join("AppIcon.ico");
        if !icon_path.exists() {
            let _ = fs::create_dir_all(app_data_dir());
            let _ = fs::write(&icon_path, APP_ICON_BYTES);
        }

        let subkey = format!("Software\\Classes\\AppUserModelId\\{AUMID}");
        let subkey_w = HSTRING::from(&subkey);
        let mut hkey = HKEY::default();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey_w.as_ptr()),
                Some(0),
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hkey,
                None,
            )
        };
        if rc.is_ok() {
            set_reg_sz(hkey, "DisplayName", i18n::get("MainWindow.Title"));
            if icon_path.exists() {
                set_reg_sz(hkey, "IconUri", &icon_path.to_string_lossy());
            }
            unsafe {
                let _ = RegCloseKey(hkey);
            }
        }
    });
}

fn set_reg_sz(hkey: HKEY, name: &str, value: &str) {
    let name_w = HSTRING::from(name);
    let mut wide: Vec<u16> = value.encode_utf16().collect();
    wide.push(0);
    let bytes = unsafe {
        std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2)
    };
    unsafe {
        let _ = RegSetValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            Some(0),
            REG_SZ,
            Some(bytes),
        );
    }
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn cache_path_for_url(url: &str) -> PathBuf {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in url.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    let lower = url.to_ascii_lowercase();
    let ext = if lower.contains(".png") {
        "png"
    } else if lower.contains(".webp") {
        "webp"
    } else {
        "jpg"
    };
    app_data_dir().join("toast_cache").join(format!("{h:016x}.{ext}"))
}

pub fn cached_image_path(image_url: &str) -> Option<PathBuf> {
    let trimmed = image_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let direct = Path::new(trimmed);
    if direct.exists() {
        return Some(direct.to_path_buf());
    }
    let p = cache_path_for_url(trimmed);
    if p.exists() {
        Some(p)
    } else {
        None
    }
}

pub async fn fetch_and_cache_image(image_url: &str) -> Option<PathBuf> {
    let trimmed = image_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(p) = cached_image_path(trimmed) {
        return Some(p);
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return None;
    }
    let p = cache_path_for_url(trimmed);
    let resp = http_client().get(trimmed).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.is_empty() {
        return None;
    }
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(&p, &bytes).ok()?;
    Some(p)
}

pub fn send_toast(
    hwnd: HWND,
    title: &str,
    message: &str,
    image_path: Option<&Path>,
    action_label: &str,
    open_account: bool,
) -> bool {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let res = send_toast_inner(hwnd, title, message, image_path, action_label, open_account);
    if com_ok {
        unsafe {
            CoUninitialize();
        }
    }
    res
}

fn send_toast_inner(
    hwnd: HWND,
    title: &str,
    message: &str,
    image_path: Option<&Path>,
    action_label: &str,
    open_account: bool,
) -> bool {
    ensure_registered();

    let hero_xml = match image_path.filter(|p| p.exists()) {
        Some(p) => {
            let uri = format!(
                "file:///{}",
                p.to_string_lossy().replace('\\', "/")
            );
            format!(r#"<image placement="hero" src="{}"/>"#, escape_xml(&uri))
        }
        None => String::new(),
    };

    let launch_arg = if open_account {
        "action=OpenAccount"
    } else {
        "action=OpenApp"
    };
    let sound_path = settings::get().alert_sound_path;
    let audio_xml = if !sound_path.is_empty() && Path::new(&sound_path).exists() {
        r#"<audio silent="true"/>"#
    } else {
        ""
    };

    let xml_str = format!(
        r#"<toast launch="{launch_arg}">
  <visual>
    <binding template="ToastGeneric">
      {hero_xml}
      <text>{title}</text>
      <text>{message}</text>
    </binding>
  </visual>
  <actions>
    <action content="{action_label}" arguments="{launch_arg}" activationType="foreground"/>
  </actions>
  {audio_xml}
</toast>"#,
        launch_arg = launch_arg,
        hero_xml = hero_xml,
        title = escape_xml(title),
        message = escape_xml(message),
        action_label = escape_xml(action_label),
        audio_xml = audio_xml,
    );

    let Ok(doc) = XmlDocument::new() else {
        return false;
    };
    if doc.LoadXml(&HSTRING::from(&xml_str)).is_err() {
        return false;
    }
    let Ok(toast) = ToastNotification::CreateToastNotification(&doc) else {
        return false;
    };

    let hwnd_raw = hwnd.0 as isize;
    let wp = WPARAM(if open_account { 1 } else { 0 });
    let _ = toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
        move |_, _| {
            let h = HWND(hwnd_raw as *mut std::ffi::c_void);
            unsafe {
                let _ = PostMessageW(Some(h), WM_TOAST_ACTIVATED, wp, LPARAM(0));
            }
            Ok(())
        },
    ));

    let Ok(notifier) = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))
    else {
        return false;
    };
    notifier.Show(&toast).is_ok()
}
