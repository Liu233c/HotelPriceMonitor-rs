use crate::core::{app_data_dir, atomic_write_str, i18n, logger, strip_utf8_bom};
use serde_json::{Map, Value};
use std::fs;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

pub const MIN_INTERVAL_MINUTES: f64 = 0.01;
pub const MAX_INTERVAL_MINUTES: f64 = 1440.0;

#[derive(Clone, Debug)]
pub struct AppSettingsData {
    pub theme: String,
    pub language: String,
    pub interval_minutes: f64,
    pub random_jitter: bool,
    pub record_history: bool,
    pub chart_animation: bool,
    pub badge_notification_enabled: bool,
    pub gotify_server_url: String,
    pub gotify_token: String,
    pub gotify_priority: i32,
    pub gotify_notification_enabled: bool,
    pub system_notification_enabled: bool,
    pub alert_sound_path: String,
    pub encrypt_cookies: bool,
    pub close_to_tray: bool,
    pub close_behavior_chosen: bool,
    pub window_width: i32,
    pub window_height: i32,
    pub has_saved_window_size: bool,
    pub logging_level: String,
}

impl Default for AppSettingsData {
    fn default() -> Self {
        Self {
            theme: "Default".to_string(),
            language: "zh-CN".to_string(),
            interval_minutes: 10.0,
            random_jitter: true,
            record_history: true,
            chart_animation: true,
            badge_notification_enabled: true,
            gotify_server_url: String::new(),
            gotify_token: String::new(),
            gotify_priority: 5,
            gotify_notification_enabled: false,
            system_notification_enabled: false,
            alert_sound_path: String::new(),
            encrypt_cookies: true,
            close_to_tray: false,
            close_behavior_chosen: false,
            window_width: 1600,
            window_height: 1060,
            has_saved_window_size: false,
            logging_level: "Info".to_string(),
        }
    }
}

struct SettingsInner {
    data: AppSettingsData,
    raw: Map<String, Value>,
    path: PathBuf,
}

static SETTINGS: OnceLock<RwLock<SettingsInner>> = OnceLock::new();

fn settings_path() -> PathBuf {
    app_data_dir().join("settings.json")
}

fn consent_path() -> PathBuf {
    app_data_dir().join("privacy-consent.txt")
}

fn onboarding_path() -> PathBuf {
    app_data_dir().join("onboarding.done")
}

pub fn is_privacy_accepted() -> bool {
    consent_path().exists()
}

pub fn mark_privacy_accepted() {
    let _ = atomic_write_str(&consent_path(), "accepted");
}

pub fn is_onboarding_completed() -> bool {
    onboarding_path().exists()
}

pub fn mark_onboarding_completed() {
    let _ = atomic_write_str(&onboarding_path(), "done");
}

fn norm_theme(s: Option<&str>) -> String {
    match s {
        Some("Light") => "Light".to_string(),
        Some("Dark") => "Dark".to_string(),
        _ => "Default".to_string(),
    }
}

fn norm_lang(s: Option<&str>) -> String {
    match s {
        Some("en-US") => "en-US".to_string(),
        _ => "zh-CN".to_string(),
    }
}

fn norm_interval(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        return 10.0;
    }
    let clamped = v.clamp(MIN_INTERVAL_MINUTES, MAX_INTERVAL_MINUTES);
    (clamped * 100.0).round() / 100.0
}

fn norm_log_level(s: Option<&str>) -> String {
    match s.unwrap_or("Info") {
        "Debug" => "Debug".to_string(),
        "Warn" => "Warn".to_string(),
        "Error" => "Error".to_string(),
        "None" => "None".to_string(),
        _ => "Info".to_string(),
    }
}

fn get_str<'a>(m: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    m.get(k).and_then(|v| v.as_str())
}
fn get_bool(m: &Map<String, Value>, k: &str) -> Option<bool> {
    m.get(k).and_then(|v| v.as_bool())
}
fn get_f64(m: &Map<String, Value>, k: &str) -> Option<f64> {
    m.get(k).and_then(|v| v.as_f64())
}
fn get_i32(m: &Map<String, Value>, k: &str) -> Option<i32> {
    m.get(k)
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .map(|n| n as i32)
}

fn load_from_disk() -> SettingsInner {
    let path = settings_path();
    let mut raw = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Map<String, Value>>(strip_utf8_bom(&bytes)).ok())
        .unwrap_or_default();

    let saved_w = get_i32(&raw, "Window.Width");
    let saved_h = get_i32(&raw, "Window.Height");

    let data = AppSettingsData {
        theme: norm_theme(get_str(&raw, "Appearance.Theme")),
        language: norm_lang(get_str(&raw, "Appearance.Language")),
        interval_minutes: get_f64(&raw, "Monitoring.IntervalMinutes")
            .map(norm_interval)
            .unwrap_or(10.0),
        random_jitter: get_bool(&raw, "Monitoring.RandomJitter").unwrap_or(true),
        record_history: get_bool(&raw, "History.RecordEnabled.v2").unwrap_or(true),
        chart_animation: get_bool(&raw, "Appearance.ChartAnimation").unwrap_or(true),
        badge_notification_enabled: get_bool(&raw, "Appearance.BadgeNotification").unwrap_or(true),
        gotify_server_url: get_str(&raw, "Push.GotifyServerUrl").unwrap_or("").to_string(),
        gotify_token: get_str(&raw, "Push.GotifyToken").unwrap_or("").to_string(),
        gotify_priority: get_i32(&raw, "Push.GotifyPriority").unwrap_or(5).clamp(0, 10),
        gotify_notification_enabled: get_bool(&raw, "Push.GotifyNotificationEnabled").unwrap_or(false),
        system_notification_enabled: get_bool(&raw, "Push.SystemNotificationEnabled").unwrap_or(false),
        alert_sound_path: get_str(&raw, "Push.AlertSoundPath").unwrap_or("").to_string(),
        encrypt_cookies: get_bool(&raw, "Security.EncryptCookies").unwrap_or(true),
        close_to_tray: get_bool(&raw, "Security.CloseToTray").unwrap_or(false),
        close_behavior_chosen: get_bool(&raw, "Security.CloseBehaviorChosen").unwrap_or(false),
        has_saved_window_size: saved_w.is_some() && saved_h.is_some(),
        window_width: saved_w.unwrap_or(1600).clamp(800, 10000),
        window_height: saved_h.unwrap_or(1060).clamp(600, 10000),
        logging_level: norm_log_level(get_str(&raw, "Logging.MinimumLevel")),
    };

    let mut dirty = false;
    let defaults: &[(&str, Value)] = &[
        ("Appearance.Theme", Value::String(data.theme.clone())),
        ("Appearance.Language", Value::String(data.language.clone())),
        ("Monitoring.IntervalMinutes", Value::from(data.interval_minutes)),
        ("Monitoring.RandomJitter", Value::Bool(data.random_jitter)),
        ("History.RecordEnabled.v2", Value::Bool(data.record_history)),
        ("Appearance.ChartAnimation", Value::Bool(data.chart_animation)),
        ("Appearance.BadgeNotification", Value::Bool(data.badge_notification_enabled)),
        ("Logging.MinimumLevel", Value::String(data.logging_level.clone())),
        ("Push.GotifyServerUrl", Value::String(data.gotify_server_url.clone())),
        ("Push.GotifyToken", Value::String(data.gotify_token.clone())),
        ("Push.GotifyPriority", Value::from(data.gotify_priority)),
        ("Push.GotifyNotificationEnabled", Value::Bool(data.gotify_notification_enabled)),
        ("Security.EncryptCookies", Value::Bool(data.encrypt_cookies)),
        ("Security.CloseToTray", Value::Bool(data.close_to_tray)),
        ("Security.CloseBehaviorChosen", Value::Bool(data.close_behavior_chosen)),
        ("Push.SystemNotificationEnabled", Value::Bool(data.system_notification_enabled)),
        ("Push.AlertSoundPath", Value::String(data.alert_sound_path.clone())),
    ];
    for (k, v) in defaults {
        if !raw.contains_key(*k) {
            raw.insert((*k).to_string(), v.clone());
            dirty = true;
        }
    }
    if dirty {
        if let Ok(text) = serde_json::to_string_pretty(&raw) {
            let _ = atomic_write_str(&path, &text);
        }
    }

    i18n::set_language(&data.language);
    logger::set_level(&data.logging_level);

    SettingsInner { data, raw, path }
}

fn lock() -> &'static RwLock<SettingsInner> {
    SETTINGS.get_or_init(|| RwLock::new(load_from_disk()))
}

pub fn init() {
    let d = get();
    logger::init(&d.logging_level);
}

pub fn get() -> AppSettingsData {
    lock().read().map(|g| g.data.clone()).unwrap_or_default()
}

pub fn update(mut f: impl FnMut(&mut AppSettingsData, &mut Map<String, Value>)) {
    if let Ok(mut g) = lock().write() {
        let SettingsInner { data, raw, path } = &mut *g;
        f(data, raw);
        if let Ok(text) = serde_json::to_string_pretty(raw) {
            let _ = atomic_write_str(path, &text);
        }
    }
}

pub fn save_theme(theme: &str) {
    let t = norm_theme(Some(theme));
    update(|d, r| {
        d.theme = t.clone();
        r.insert("Appearance.Theme".into(), Value::String(t.clone()));
    });
}

pub fn save_language(lang: &str) {
    let l = norm_lang(Some(lang));
    i18n::set_language(&l);
    update(|d, r| {
        d.language = l.clone();
        r.insert("Appearance.Language".into(), Value::String(l.clone()));
    });
}

pub fn save_interval_minutes(minutes: f64) {
    let m = norm_interval(minutes);
    update(|d, r| {
        d.interval_minutes = m;
        r.insert("Monitoring.IntervalMinutes".into(), Value::from(m));
    });
}

pub fn save_random_jitter(enabled: bool) {
    update(|d, r| {
        d.random_jitter = enabled;
        r.insert("Monitoring.RandomJitter".into(), Value::Bool(enabled));
    });
}

pub fn save_record_history(enabled: bool) {
    update(|d, r| {
        d.record_history = enabled;
        r.insert("History.RecordEnabled.v2".into(), Value::Bool(enabled));
    });
}

pub fn save_chart_animation(enabled: bool) {
    update(|d, r| {
        d.chart_animation = enabled;
        r.insert("Appearance.ChartAnimation".into(), Value::Bool(enabled));
    });
}

pub fn save_badge_notification(enabled: bool) {
    update(|d, r| {
        d.badge_notification_enabled = enabled;
        r.insert("Appearance.BadgeNotification".into(), Value::Bool(enabled));
    });
}

pub fn save_gotify_url(url: &str) {
    let u = url.trim().to_string();
    update(|d, r| {
        d.gotify_server_url = u.clone();
        r.insert("Push.GotifyServerUrl".into(), Value::String(u.clone()));
    });
}

pub fn save_gotify_token(token: &str) {
    let t = token.trim().to_string();
    update(|d, r| {
        d.gotify_token = t.clone();
        r.insert("Push.GotifyToken".into(), Value::String(t.clone()));
    });
}

pub fn save_gotify_priority(priority: i32) {
    let p = priority.clamp(0, 10);
    update(|d, r| {
        d.gotify_priority = p;
        r.insert("Push.GotifyPriority".into(), Value::from(p));
    });
}

pub fn save_gotify_enabled(enabled: bool) {
    update(|d, r| {
        d.gotify_notification_enabled = enabled;
        r.insert("Push.GotifyNotificationEnabled".into(), Value::Bool(enabled));
    });
}

pub fn save_system_notification(enabled: bool) {
    update(|d, r| {
        d.system_notification_enabled = enabled;
        r.insert("Push.SystemNotificationEnabled".into(), Value::Bool(enabled));
    });
}

pub fn save_alert_sound_path(path: &str) {
    let p = path.to_string();
    update(|d, r| {
        d.alert_sound_path = p.clone();
        r.insert("Push.AlertSoundPath".into(), Value::String(p.clone()));
    });
}

pub fn save_encrypt_cookies(enabled: bool) {
    update(|d, r| {
        d.encrypt_cookies = enabled;
        r.insert("Security.EncryptCookies".into(), Value::Bool(enabled));
    });
}

pub fn save_close_behavior(minimize_to_tray: bool, remember: bool) {
    update(|d, r| {
        d.close_to_tray = minimize_to_tray;
        r.insert("Security.CloseToTray".into(), Value::Bool(minimize_to_tray));
        if remember {
            d.close_behavior_chosen = true;
            r.insert("Security.CloseBehaviorChosen".into(), Value::Bool(true));
        }
    });
}

pub fn save_close_to_tray(enabled: bool) {
    save_close_behavior(enabled, true);
}

pub fn save_window_size(width: i32, height: i32) {
    let w = width.clamp(800, 10000);
    let h = height.clamp(600, 10000);
    update(|d, r| {
        d.has_saved_window_size = true;
        d.window_width = w;
        d.window_height = h;
        r.insert("Window.Width".into(), Value::from(w));
        r.insert("Window.Height".into(), Value::from(h));
    });
}
