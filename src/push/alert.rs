use crate::core::{i18n, logger, settings, stores::{self, WatchedRoomRecord}};
use crate::push::{gotify, notify};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

static SESSION_EXPIRED_NOTIFIED: AtomicBool = AtomicBool::new(false);

pub fn reset_session_expired_notice() {
    SESSION_EXPIRED_NOTIFIED.store(false, Ordering::SeqCst);
}

pub fn is_session_expired_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("http 401")
        || err.contains("未登录")
        || err.contains("登录已过期")
        || err.contains("登录失效")
        || err.contains("请先登录")
        || err.contains("重新登录")
        || lower.contains("unauthorized")
        || lower.contains("not login")
        || lower.contains("login expired")
}

pub fn hotel_display_name(rec: &WatchedRoomRecord) -> String {
    if !rec.hotel_name.is_empty() {
        rec.hotel_name.clone()
    } else {
        i18n::fmt("Push.AlertHotelFallback", &[&rec.hotel_id])
    }
}

pub fn dispatch_alert_channels(
    rt: &tokio::runtime::Handle,
    title: &str,
    message: &str,
    on_toast: &mut dyn FnMut(&str, &str),
) -> bool {
    let cfg = settings::get();
    let toast_on = cfg.system_notification_enabled;
    let sound_on = !cfg.alert_sound_path.is_empty() && Path::new(&cfg.alert_sound_path).exists();
    let gotify_on = cfg.gotify_notification_enabled
        && !cfg.gotify_token.is_empty()
        && gotify::try_create_message_uri(&cfg.gotify_server_url).is_some();

    if !toast_on && !sound_on && !gotify_on {
        return false;
    }

    if toast_on {
        on_toast(title, message);
    }
    if sound_on {
        notify::play_alert_sound();
    }
    if gotify_on {
        let url = cfg.gotify_server_url.clone();
        let tok = cfg.gotify_token.clone();
        let prio = cfg.gotify_priority;
        let t = title.to_string();
        let m = message.to_string();
        rt.spawn(async move {
            let _ = gotify::send_message(&url, &tok, &t, &m, prio).await;
        });
    }
    true
}

pub fn notify_session_expired(
    rt: &tokio::runtime::Handle,
    reason: &str,
    on_toast: &mut dyn FnMut(&str, &str),
) -> bool {
    if SESSION_EXPIRED_NOTIFIED.swap(true, Ordering::SeqCst) {
        return false;
    }
    logger::warn(&format!("Ctrip session expired ({reason}); notifying user."));
    let title = i18n::get("Push.SessionExpiredTitle");
    let msg = i18n::get("Push.SessionExpiredMessage");
    let cfg = settings::get();
    if cfg.system_notification_enabled {
        on_toast(title, msg);
    }
    if !cfg.alert_sound_path.is_empty() && Path::new(&cfg.alert_sound_path).exists() {
        notify::play_alert_sound();
    }
    if cfg.gotify_notification_enabled
        && !cfg.gotify_token.is_empty()
        && gotify::try_create_message_uri(&cfg.gotify_server_url).is_some()
    {
        let url = cfg.gotify_server_url.clone();
        let tok = cfg.gotify_token.clone();
        let prio = cfg.gotify_priority;
        rt.spawn(async move {
            let _ = gotify::send_message(&url, &tok, title, msg, prio).await;
        });
    }
    true
}

pub fn try_notify_price(
    rt: &tokio::runtime::Handle,
    rec: &mut WatchedRoomRecord,
    price_text: &str,
    on_toast: &mut dyn FnMut(&str, &str),
) -> bool {
    let price = stores::parse_price(price_text);
    if price <= 0.0 || rec.expected_price <= 0.0 {
        return false;
    }
    if price > rec.expected_price {
        rec.last_notified_price = 0.0;
        return false;
    }
    if (price - rec.last_notified_price).abs() < 0.005 {
        return false;
    }
    let hotel = hotel_display_name(rec);
    let not_set = i18n::get("Common.NotSet");
    let stay_in = if rec.check_in.is_empty() { not_set } else { &rec.check_in };
    let stay_out = if rec.check_out.is_empty() { not_set } else { &rec.check_out };
    let pt = price_text.trim();
    let price_disp = if pt.starts_with('¥') || pt.starts_with('￥') {
        pt.to_string()
    } else {
        format!("¥{pt}")
    };
    let exp_str = format_num(rec.expected_price);
    let msg = i18n::fmt(
        "Push.AlertMessage",
        &[&hotel, &rec.name, stay_in, stay_out, &price_disp, &exp_str],
    );
    let title = i18n::get("Push.AlertTitle");
    if !dispatch_alert_channels(rt, title, &msg, on_toast) {
        return false;
    }
    rec.last_notified_price = price;
    true
}

pub fn try_notify_availability(
    rt: &tokio::runtime::Handle,
    rec: &mut WatchedRoomRecord,
    price_text: &str,
    on_toast: &mut dyn FnMut(&str, &str),
) -> bool {
    if !rec.is_availability_alert || rec.last_notified_price > 0.0 {
        return false;
    }
    let hotel = hotel_display_name(rec);
    let pt = price_text.trim();
    let price_disp = if pt.is_empty() {
        i18n::get("Price.PriceUnavailable").to_string()
    } else if pt.starts_with('¥') || pt.starts_with('￥') {
        pt.to_string()
    } else {
        format!("¥{pt}")
    };
    let not_set = i18n::get("Common.NotSet");
    let stay_in = if rec.check_in.is_empty() { not_set } else { &rec.check_in };
    let stay_out = if rec.check_out.is_empty() { not_set } else { &rec.check_out };
    let msg = i18n::fmt(
        "Price.AvailabilityAlertMessage",
        &[&hotel, &rec.name, stay_in, stay_out, &price_disp],
    );
    let title = i18n::get("Price.AvailabilityAlertTitle");
    if !dispatch_alert_channels(rt, title, &msg, on_toast) {
        return false;
    }
    let p = stores::parse_price(price_text);
    rec.last_notified_price = if p > 0.0 { p } else { 1.0 };
    true
}

fn format_num(v: f64) -> String {
    if (v - v.round()).abs() < 0.005 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}
