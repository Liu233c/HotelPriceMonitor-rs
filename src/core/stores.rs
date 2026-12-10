use crate::core::{app_data_dir, atomic_write_str, dpapi, i18n, settings, strip_utf8_bom};
use chrono::{DateTime, FixedOffset, Local, NaiveDate};
use rand::Rng;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_SAMPLES_PER_ROOM: usize = 2000;
const MAX_DROPS: usize = 5000;
const MAX_RECENT_SEARCHES: usize = 3;

fn onboarding_done_path() -> PathBuf {
    app_data_dir().join("onboarding.done")
}

pub fn is_onboarding_completed() -> bool {
    onboarding_done_path().exists()
}

pub fn mark_onboarding_completed() {
    let p = onboarding_done_path();
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let ts = Local::now().to_rfc3339();
    let _ = fs::write(p, ts);
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct HotelRoom {
    pub name: String,
    pub price: String,
    pub image_url: String,
    pub details: String,
    #[serde(default)]
    pub image_urls: Vec<String>,
    #[serde(default)]
    pub is_sold_out: bool,
    #[serde(default)]
    pub room_specs: String,
    #[serde(default)]
    pub feature_tags: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct HotelSuggestion {
    pub name: String,
    pub hotel_id: i64,
    #[serde(default)]
    pub city_name: String,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PriceSample {
    pub timestamp: DateTime<FixedOffset>,
    #[serde(default)]
    pub price: f64,
    #[serde(default)]
    pub pushed: bool,
    #[serde(default = "default_true")]
    pub is_available: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WatchedRoomRecord {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub is_availability_alert: bool,
    #[serde(default)]
    pub hotel_id: String,
    #[serde(default)]
    pub hotel_name: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub details: String,
    #[serde(default)]
    pub image_url: String,
    #[serde(default)]
    pub price: String,
    #[serde(default)]
    pub expected_price: f64,
    #[serde(default)]
    pub last_notified_price: f64,
    pub added_at: DateTime<FixedOffset>,
    #[serde(default)]
    pub check_in: String,
    #[serde(default)]
    pub check_out: String,
    #[serde(default)]
    pub samples: Vec<PriceSample>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PriceDropRecord {
    #[serde(default)]
    pub hotel_id: String,
    #[serde(default)]
    pub hotel_name: String,
    #[serde(default)]
    pub room_name: String,
    #[serde(default)]
    pub check_in: String,
    #[serde(default)]
    pub check_out: String,
    #[serde(default)]
    pub old_price: f64,
    #[serde(default)]
    pub new_price: f64,
    #[serde(default)]
    pub pushed: bool,
    pub timestamp: DateTime<FixedOffset>,
}

pub fn parse_price(price_text: &str) -> f64 {
    let mut buf = String::with_capacity(32);
    let mut has_dot = false;
    for ch in price_text.chars() {
        if ch.is_ascii_digit() {
            if buf.len() < 32 {
                buf.push(ch);
            }
        } else if ch == '.' && !has_dot && !buf.is_empty() {
            has_dot = true;
            if buf.len() < 32 {
                buf.push(ch);
            }
        }
    }
    if buf.is_empty() {
        0.0
    } else {
        buf.parse::<f64>().unwrap_or(0.0)
    }
}

pub fn room_key(hotel_id: &str, check_in: &str, check_out: &str, name: &str, details: &str) -> String {
    format!(
        "{}\n{}\n{}\n{}\n{}",
        hotel_id.trim(),
        check_in.trim(),
        check_out.trim(),
        name,
        details
    )
}

pub fn availability_room_key(hotel_id: &str, check_in: &str, check_out: &str, name: &str) -> String {
    format!(
        "{}\n{}\n{}\n{}\n__AVAILABILITY__",
        hotel_id.trim(),
        check_in.trim(),
        check_out.trim(),
        name
    )
}

pub fn canonical_record_key(r: &WatchedRoomRecord) -> String {
    if r.is_availability_alert {
        availability_room_key(&r.hotel_id, &r.check_in, &r.check_out, &r.name)
    } else {
        room_key(&r.hotel_id, &r.check_in, &r.check_out, &r.name, &r.details)
    }
}

// ---------------- WatchedRoomStore ----------------

static WATCHED_GATE: OnceLock<Mutex<Vec<WatchedRoomRecord>>> = OnceLock::new();

fn watched_path() -> PathBuf {
    app_data_dir().join("watched-rooms.json")
}

fn watched_lock() -> &'static Mutex<Vec<WatchedRoomRecord>> {
    WATCHED_GATE.get_or_init(|| Mutex::new(read_watched_from_disk()))
}

fn read_watched_from_disk() -> Vec<WatchedRoomRecord> {
    let Ok(bytes) = fs::read(watched_path()) else {
        return Vec::new();
    };
    let Ok(mut rooms) = serde_json::from_slice::<Vec<WatchedRoomRecord>>(strip_utf8_bom(&bytes)) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut cleaned = Vec::with_capacity(rooms.len());
    for mut r in rooms.drain(..) {
        r.key = canonical_record_key(&r);
        if r.key.is_empty() || !seen.insert(r.key.clone()) {
            continue;
        }
        r.samples.sort_by_key(|s| s.timestamp);
        cleaned.push(r);
    }
    cleaned
}

fn save_watched_locked(rooms: &[WatchedRoomRecord]) {
    if let Ok(text) = serde_json::to_string_pretty(rooms) {
        let _ = atomic_write_str(&watched_path(), &text);
    }
}

pub fn load_watched_rooms() {
    let mut g = watched_lock().lock().unwrap();
    *g = read_watched_from_disk();
}

pub fn get_watched_rooms() -> Vec<WatchedRoomRecord> {
    watched_lock().lock().unwrap().clone()
}

pub fn get_watched_keys() -> HashSet<String> {
    watched_lock()
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.key.clone())
        .collect()
}

pub fn get_watched_by_key(key: &str) -> Option<WatchedRoomRecord> {
    watched_lock()
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.key == key)
        .cloned()
}

pub fn add_watched_room(
    room: &HotelRoom,
    hotel_id: &str,
    hotel_name: &str,
    check_in: NaiveDate,
    check_out: NaiveDate,
) -> WatchedRoomRecord {
    let hid = hotel_id.trim().to_string();
    let hname = hotel_name.trim().to_string();
    let cin = check_in.format("%Y-%m-%d").to_string();
    let cout = check_out.format("%Y-%m-%d").to_string();
    let key = room_key(&hid, &cin, &cout, &room.name, &room.details);

    let mut g = watched_lock().lock().unwrap();
    if let Some(existing) = g.iter_mut().find(|r| r.key == key) {
        let mut changed = false;
        if existing.hotel_name.is_empty() && !hname.is_empty() {
            existing.hotel_name = hname;
            changed = true;
        }
        if existing.check_in.is_empty() || existing.check_out.is_empty() {
            existing.check_in = cin;
            existing.check_out = cout;
            existing.key = canonical_record_key(existing);
            changed = true;
        }
        let cloned = existing.clone();
        if changed {
            save_watched_locked(&g);
        }
        return cloned;
    }

    let now: DateTime<FixedOffset> = Local::now().into();
    let mut samples = Vec::new();
    let parsed = parse_price(&room.price);
    if parsed > 0.0 {
        samples.push(PriceSample {
            timestamp: now,
            price: parsed,
            pushed: false,
            is_available: true,
        });
    }
    let def_expected = if parsed > 0.0 {
        (parsed - 10.0).max(0.0)
    } else {
        0.0
    };
    let rec = WatchedRoomRecord {
        key,
        is_availability_alert: false,
        hotel_id: hid,
        hotel_name: hname,
        name: room.name.clone(),
        details: room.details.clone(),
        image_url: room.image_url.clone(),
        price: room.price.clone(),
        expected_price: def_expected,
        last_notified_price: 0.0,
        added_at: now,
        check_in: cin,
        check_out: cout,
        samples,
    };
    g.push(rec.clone());
    save_watched_locked(&g);
    rec
}

pub fn add_availability_alert(
    room_name: &str,
    details: &str,
    image_url: &str,
    hotel_id: &str,
    hotel_name: &str,
    check_in: NaiveDate,
    check_out: NaiveDate,
) -> WatchedRoomRecord {
    let hid = hotel_id.trim().to_string();
    let hname = hotel_name.trim().to_string();
    let cin = check_in.format("%Y-%m-%d").to_string();
    let cout = check_out.format("%Y-%m-%d").to_string();
    let key = availability_room_key(&hid, &cin, &cout, room_name);

    let mut g = watched_lock().lock().unwrap();
    if let Some(existing) = g.iter_mut().find(|r| r.key == key) {
        let mut changed = false;
        if existing.hotel_name.is_empty() && !hname.is_empty() {
            existing.hotel_name = hname;
            changed = true;
        }
        let cloned = existing.clone();
        if changed {
            save_watched_locked(&g);
        }
        return cloned;
    }

    let now: DateTime<FixedOffset> = Local::now().into();
    let rec = WatchedRoomRecord {
        key,
        is_availability_alert: true,
        hotel_id: hid,
        hotel_name: hname,
        name: room_name.to_string(),
        details: details.to_string(),
        image_url: image_url.to_string(),
        price: String::new(),
        expected_price: 0.0,
        last_notified_price: 0.0,
        added_at: now,
        check_in: cin,
        check_out: cout,
        samples: vec![PriceSample {
            timestamp: now,
            price: 0.0,
            pushed: false,
            is_available: false,
        }],
    };
    g.push(rec.clone());
    save_watched_locked(&g);
    rec
}

pub fn remove_watched_room(key: &str) -> bool {
    let mut g = watched_lock().lock().unwrap();
    let prev = g.len();
    g.retain(|r| r.key != key);
    if g.len() != prev {
        save_watched_locked(&g);
        true
    } else {
        false
    }
}

pub fn update_watched_room<F: FnOnce(&mut WatchedRoomRecord)>(key: &str, f: F) -> Option<WatchedRoomRecord> {
    let mut g = watched_lock().lock().unwrap();
    let rec = g.iter_mut().find(|r| r.key == key)?;
    f(rec);
    if rec.samples.len() > MAX_SAMPLES_PER_ROOM {
        let excess = rec.samples.len() - MAX_SAMPLES_PER_ROOM;
        rec.samples.drain(0..excess);
    }
    let out = rec.clone();
    save_watched_locked(&g);
    Some(out)
}

pub fn convert_to_price_monitor(old_key: &str, offer: &HotelRoom) -> Option<(WatchedRoomRecord, bool)> {
    let mut g = watched_lock().lock().unwrap();
    let idx = g.iter().position(|r| r.key == old_key)?;
    let hid = g[idx].hotel_id.clone();
    let cin = g[idx].check_in.clone();
    let cout = g[idx].check_out.clone();
    let target_key = room_key(&hid, &cin, &cout, &offer.name, &offer.details);
    let parsed_price = parse_price(&offer.price);
    let now: DateTime<FixedOffset> = Local::now().into();
    let record_hist = settings::get().record_history;

    if let Some(existing_idx) = g.iter().position(|r| r.key == target_key && r.key != old_key) {
        g[existing_idx].price = offer.price.clone();
        if !offer.image_url.is_empty() && g[existing_idx].image_url.is_empty() {
            g[existing_idx].image_url = offer.image_url.clone();
        }
        if record_hist && parsed_price > 0.0 {
            g[existing_idx].samples.push(PriceSample {
                timestamp: now,
                price: parsed_price,
                pushed: false,
                is_available: true,
            });
            if g[existing_idx].samples.len() > MAX_SAMPLES_PER_ROOM {
                let ex = g[existing_idx].samples.len() - MAX_SAMPLES_PER_ROOM;
                g[existing_idx].samples.drain(0..ex);
            }
        }
        let cloned = g[existing_idx].clone();
        g.remove(idx);
        save_watched_locked(&g);
        return Some((cloned, true));
    }

    let r = &mut g[idx];
    r.is_availability_alert = false;
    r.name = offer.name.clone();
    r.details = offer.details.clone();
    if !offer.image_url.is_empty() {
        r.image_url = offer.image_url.clone();
    }
    r.price = offer.price.clone();
    r.expected_price = 0.0;
    r.last_notified_price = 0.0;
    r.key = target_key;
    if parsed_price > 0.0 {
        let already = r
            .samples
            .last()
            .is_some_and(|s| s.is_available && (s.price - parsed_price).abs() < 0.01);
        if !already && (record_hist || r.samples.iter().all(|s| s.price <= 0.0)) {
            r.samples.push(PriceSample {
                timestamp: now,
                price: parsed_price,
                pushed: false,
                is_available: true,
            });
            if r.samples.len() > MAX_SAMPLES_PER_ROOM {
                let ex = r.samples.len() - MAX_SAMPLES_PER_ROOM;
                r.samples.drain(0..ex);
            }
        }
    }
    let out = r.clone();
    save_watched_locked(&g);
    Some((out, false))
}

pub fn convert_to_availability_alert(old_key: &str) -> Option<(WatchedRoomRecord, bool)> {
    let mut g = watched_lock().lock().unwrap();
    let idx = g.iter().position(|r| r.key == old_key)?;
    let target_key = availability_room_key(
        &g[idx].hotel_id,
        &g[idx].check_in,
        &g[idx].check_out,
        &g[idx].name,
    );
    let now: DateTime<FixedOffset> = Local::now().into();
    let record_hist = settings::get().record_history;

    if let Some(existing_idx) = g.iter().position(|r| r.key == target_key && r.key != old_key) {
        g[existing_idx].price.clear();
        g[existing_idx].last_notified_price = 0.0;
        if record_hist || g[existing_idx].samples.is_empty() {
            g[existing_idx].samples.push(PriceSample {
                timestamp: now,
                price: 0.0,
                pushed: false,
                is_available: false,
            });
        }
        let cloned = g[existing_idx].clone();
        g.remove(idx);
        save_watched_locked(&g);
        return Some((cloned, true));
    }

    let r = &mut g[idx];
    r.is_availability_alert = true;
    r.price.clear();
    r.expected_price = 0.0;
    r.last_notified_price = 0.0;
    r.key = target_key;
    if record_hist || r.samples.is_empty() {
        r.samples.push(PriceSample {
            timestamp: now,
            price: 0.0,
            pushed: false,
            is_available: false,
        });
        if r.samples.len() > MAX_SAMPLES_PER_ROOM {
            let ex = r.samples.len() - MAX_SAMPLES_PER_ROOM;
            r.samples.drain(0..ex);
        }
    }
    let out = r.clone();
    save_watched_locked(&g);
    Some((out, false))
}

pub fn remove_expired_watched_rooms(today: NaiveDate) -> Vec<WatchedRoomRecord> {
    let mut g = watched_lock().lock().unwrap();
    let mut expired = Vec::new();
    let mut kept = Vec::with_capacity(g.len());
    for r in g.drain(..) {
        let is_exp = NaiveDate::parse_from_str(&r.check_in, "%Y-%m-%d")
            .map(|d| d < today)
            .unwrap_or(false);
        if is_exp {
            expired.push(r);
        } else {
            kept.push(r);
        }
    }
    *g = kept;
    if !expired.is_empty() {
        save_watched_locked(&g);
    }
    expired
}

pub fn clear_room_samples(key: &str) {
    let _ = update_watched_room(key, |r| r.samples.clear());
}

pub fn clear_all_samples() {
    let mut g = watched_lock().lock().unwrap();
    for r in g.iter_mut() {
        r.samples.clear();
    }
    save_watched_locked(&g);
}

// ---------------- PriceDropStore ----------------

static DROPS_GATE: OnceLock<Mutex<Vec<PriceDropRecord>>> = OnceLock::new();

fn drops_path() -> PathBuf {
    app_data_dir().join("price-drops.json")
}

fn drops_lock() -> &'static Mutex<Vec<PriceDropRecord>> {
    DROPS_GATE.get_or_init(|| Mutex::new(read_drops_from_disk()))
}

fn read_drops_from_disk() -> Vec<PriceDropRecord> {
    let Ok(bytes) = fs::read(drops_path()) else {
        return Vec::new();
    };
    let Ok(loaded) = serde_json::from_slice::<Vec<PriceDropRecord>>(strip_utf8_bom(&bytes)) else {
        return Vec::new();
    };
    let orig_len = loaded.len();
    let mut filtered: Vec<PriceDropRecord> = loaded
        .into_iter()
        .filter(|item| !item.hotel_id.starts_with("demo-"))
        .collect();
    filtered.sort_by_key(|item| item.timestamp);
    if filtered.len() > MAX_DROPS {
        let ex = filtered.len() - MAX_DROPS;
        filtered.drain(0..ex);
    }
    if filtered.len() != orig_len {
        save_drops_locked(&filtered);
    }
    filtered
}

fn save_drops_locked(drops: &[PriceDropRecord]) {
    if let Ok(text) = serde_json::to_string_pretty(drops) {
        let _ = atomic_write_str(&drops_path(), &text);
    }
}

pub fn get_price_drops() -> Vec<PriceDropRecord> {
    drops_lock().lock().unwrap().clone()
}

pub fn add_price_drop(drop: PriceDropRecord) {
    let mut g = drops_lock().lock().unwrap();
    g.push(drop);
    if g.len() > MAX_DROPS {
        let ex = g.len() - MAX_DROPS;
        g.drain(0..ex);
    }
    save_drops_locked(&g);
}

pub fn clear_price_drops() {
    let mut g = drops_lock().lock().unwrap();
    g.clear();
    save_drops_locked(&g);
}

// ---------------- RecentHotelSearchStore ----------------

static RECENT_GATE: OnceLock<Mutex<Vec<HotelSuggestion>>> = OnceLock::new();

fn recent_path() -> PathBuf {
    app_data_dir().join("recent-hotel-searches.json")
}

fn recent_lock() -> &'static Mutex<Vec<HotelSuggestion>> {
    RECENT_GATE.get_or_init(|| Mutex::new(read_recent_from_disk()))
}

fn read_recent_from_disk() -> Vec<HotelSuggestion> {
    let Ok(bytes) = fs::read(recent_path()) else {
        return Vec::new();
    };
    let Ok(loaded) = serde_json::from_slice::<Vec<HotelSuggestion>>(strip_utf8_bom(&bytes)) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in loaded {
        let name = item.name.trim().to_string();
        if item.hotel_id <= 0 || name.is_empty() || !seen.insert(item.hotel_id) {
            continue;
        }
        out.push(HotelSuggestion {
            name,
            hotel_id: item.hotel_id,
            city_name: item.city_name.trim().to_string(),
        });
        if out.len() >= MAX_RECENT_SEARCHES {
            break;
        }
    }
    out
}

fn save_recent_locked(list: &[HotelSuggestion]) {
    let p = recent_path();
    if list.is_empty() {
        let _ = fs::remove_file(p);
    } else if let Ok(text) = serde_json::to_string_pretty(list) {
        let _ = atomic_write_str(&p, &text);
    }
}

pub fn get_recent_searches() -> Vec<HotelSuggestion> {
    recent_lock().lock().unwrap().clone()
}

pub fn add_recent_search(item: &HotelSuggestion) {
    if item.hotel_id <= 0 || item.name.trim().is_empty() {
        return;
    }
    let mut g = recent_lock().lock().unwrap();
    g.retain(|x| x.hotel_id != item.hotel_id);
    g.insert(
        0,
        HotelSuggestion {
            name: item.name.trim().to_string(),
            hotel_id: item.hotel_id,
            city_name: item.city_name.trim().to_string(),
        },
    );
    if g.len() > MAX_RECENT_SEARCHES {
        g.truncate(MAX_RECENT_SEARCHES);
    }
    save_recent_locked(&g);
}

pub fn remove_recent_search(hotel_id: i64) {
    let mut g = recent_lock().lock().unwrap();
    let prev = g.len();
    g.retain(|x| x.hotel_id != hotel_id);
    if g.len() != prev {
        save_recent_locked(&g);
    }
}

pub fn clear_recent_searches() {
    let mut g = recent_lock().lock().unwrap();
    if !g.is_empty() {
        g.clear();
        save_recent_locked(&g);
    }
}

// ---------------- ProxyPool ----------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ProxyScheme {
    #[default]
    Http = 0,
    Https = 1,
}

impl Serialize for ProxyScheme {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for ProxyScheme {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        match v {
            serde_json::Value::Number(n) if n.as_u64() == Some(1) => Ok(Self::Https),
            serde_json::Value::String(s) if s.eq_ignore_ascii_case("https") => Ok(Self::Https),
            _ => Ok(Self::Http),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ProxyStrategy {
    #[default]
    RoundRobin = 0,
    Random = 1,
    Failover = 2,
}

impl Serialize for ProxyStrategy {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for ProxyStrategy {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        match v {
            serde_json::Value::Number(n) if n.as_u64() == Some(1) => Ok(Self::Random),
            serde_json::Value::Number(n) if n.as_u64() == Some(2) => Ok(Self::Failover),
            serde_json::Value::String(s) if s.eq_ignore_ascii_case("random") => Ok(Self::Random),
            serde_json::Value::String(s) if s.eq_ignore_ascii_case("failover") => Ok(Self::Failover),
            _ => Ok(Self::RoundRobin),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ProxyNode {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub scheme: ProxyScheme,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password_protected: String,
}

impl ProxyNode {
    pub fn password(&self) -> String {
        dpapi::unprotect_string(&self.password_protected, None)
    }

    pub fn set_password(&mut self, plain: &str) {
        self.password_protected = dpapi::protect_string(plain, None);
    }

    pub fn normalize_host(host: &str) -> String {
        let t = host.trim();
        if t.starts_with('[') && t.ends_with(']') && t.len() >= 2 {
            t[1..t.len() - 1].trim().to_string()
        } else {
            t.to_string()
        }
    }

    pub fn is_valid_host(host: &str) -> bool {
        let t = host.trim();
        if t.is_empty()
            || t.contains("://")
            || t.chars()
                .any(|c| matches!(c, ' ' | '\t' | '\r' | '\n' | '/' | '\\' | '@' | '?' | '#'))
        {
            return false;
        }
        let clean = Self::normalize_host(t);
        if clean.is_empty() {
            return false;
        }
        if clean.parse::<IpAddr>().is_ok() {
            return true;
        }
        if clean.contains(':') {
            return false;
        }
        clean
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    }

    pub fn endpoint(&self) -> String {
        let scheme = match self.scheme {
            ProxyScheme::Http => "http",
            ProxyScheme::Https => "https",
        };
        let norm = Self::normalize_host(&self.host);
        let formatted_host = if matches!(norm.parse::<IpAddr>(), Ok(IpAddr::V6(_))) {
            format!("[{norm}]")
        } else {
            norm
        };
        format!("{scheme}://{formatted_host}:{}", self.port)
    }

    pub fn is_valid(&self) -> bool {
        self.validate(None, false).is_none()
    }

    pub fn validate(&self, raw_port: Option<&str>, has_pending_pass: bool) -> Option<&'static str> {
        if self.host.trim().is_empty() {
            return Some("ProxyDialog.MissingHost");
        }
        if !Self::is_valid_host(&self.host) {
            return Some("ProxyDialog.InvalidHost");
        }
        if let Some(rp) = raw_port {
            let t = rp.trim();
            if t.is_empty() {
                return Some("ProxyDialog.MissingPort");
            }
            let Ok(p) = t.parse::<u32>() else {
                return Some("ProxyDialog.InvalidPort");
            };
            if !(1..=65535).contains(&p) {
                return Some("ProxyDialog.InvalidPort");
            }
        } else if self.port == 0 {
            return Some("ProxyDialog.MissingPort");
        }
        if self.username.trim().is_empty() && (!self.password_protected.is_empty() || has_pending_pass)
        {
            return Some("ProxyDialog.PasswordWithoutUsername");
        }
        None
    }

    pub fn display_name(&self) -> String {
        let n = self.name.trim();
        if self.is_valid() {
            let ep = self.endpoint();
            if n.is_empty() {
                ep
            } else {
                format!("{n} · {ep}")
            }
        } else if !n.is_empty() {
            n.to_string()
        } else {
            let h = Self::normalize_host(&self.host);
            if !h.is_empty() {
                if self.port > 0 {
                    format!("{h}:{}", self.port)
                } else {
                    h
                }
            } else {
                i18n::get("ProxyDialog.DraftNode").to_string()
            }
        }
    }

    pub fn key(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.scheme as u8,
            Self::normalize_host(&self.host).to_ascii_lowercase(),
            self.port,
            self.username.trim()
        )
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ProxyConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub strategy: ProxyStrategy,
    #[serde(default)]
    pub nodes: Vec<ProxyNode>,
}

#[derive(Clone, Debug)]
pub enum ProxySelection {
    Disabled,
    Node(ProxyNode),
    Unavailable,
}

struct ProxyPoolState {
    config: ProxyConfig,
    cursor: usize,
    health: HashMap<String, (u32, Instant)>,
    generation: u64,
    pinned_key: Option<String>,
    pinned_session_gen: u64,
}

static PROXY_GATE: OnceLock<Mutex<ProxyPoolState>> = OnceLock::new();

fn proxies_path() -> PathBuf {
    app_data_dir().join("proxies.json")
}

fn proxy_lock() -> &'static Mutex<ProxyPoolState> {
    PROXY_GATE.get_or_init(|| {
        let cfg = fs::read(proxies_path())
            .ok()
            .and_then(|b| serde_json::from_slice::<ProxyConfig>(strip_utf8_bom(&b)).ok())
            .unwrap_or_default();
        Mutex::new(ProxyPoolState {
            config: cfg,
            cursor: 0,
            health: HashMap::new(),
            generation: 1,
            pinned_key: None,
            pinned_session_gen: 0,
        })
    })
}

fn save_proxy_locked(cfg: &ProxyConfig) {
    if let Ok(text) = serde_json::to_string_pretty(cfg) {
        let _ = atomic_write_str(&proxies_path(), &text);
    }
}

pub fn get_proxy_config() -> ProxyConfig {
    proxy_lock().lock().unwrap().config.clone()
}

pub fn proxy_generation() -> u64 {
    proxy_lock().lock().unwrap().generation
}

pub fn save_proxy_config(cfg: ProxyConfig) {
    let mut g = proxy_lock().lock().unwrap();
    g.config = cfg;
    g.health.clear();
    g.cursor = 0;
    g.pinned_key = None;
    g.generation = g.generation.wrapping_add(1);
    save_proxy_locked(&g.config);
}

pub fn set_proxy_enabled(enabled: bool) {
    let mut g = proxy_lock().lock().unwrap();
    g.config.enabled = enabled;
    g.pinned_key = None;
    g.generation = g.generation.wrapping_add(1);
    save_proxy_locked(&g.config);
}

pub fn set_proxy_strategy(strategy: ProxyStrategy) {
    let mut g = proxy_lock().lock().unwrap();
    g.config.strategy = strategy;
    g.pinned_key = None;
    g.generation = g.generation.wrapping_add(1);
    save_proxy_locked(&g.config);
}

fn select_session_proxy(g: &mut ProxyPoolState, session_gen: u64, now: Instant) -> ProxySelection {
    if !g.config.enabled {
        return ProxySelection::Disabled;
    }
    if g.pinned_session_gen != session_gen {
        g.pinned_key = None;
        g.pinned_session_gen = session_gen;
    }
    let usable: Vec<ProxyNode> = g
        .config
        .nodes
        .iter()
        .filter(|n| n.is_valid())
        .filter(|n| {
            g.health
                .get(&n.key())
                .is_none_or(|&(fails, until)| fails < 2 || until <= now)
        })
        .cloned()
        .collect();
    if usable.is_empty() {
        g.pinned_key = None;
        return ProxySelection::Unavailable;
    }
    if let Some(ref pk) = g.pinned_key {
        if let Some(existing) = usable.iter().find(|n| n.key() == *pk) {
            return ProxySelection::Node(existing.clone());
        }
    }
    let chosen = match g.config.strategy {
        ProxyStrategy::Random => {
            let idx = rand::thread_rng().gen_range(0..usable.len());
            usable[idx].clone()
        }
        ProxyStrategy::Failover => usable[0].clone(),
        ProxyStrategy::RoundRobin => {
            let idx = g.cursor % usable.len();
            g.cursor = (g.cursor + 1) % usable.len().max(1);
            usable[idx].clone()
        }
    };
    g.pinned_key = Some(chosen.key());
    ProxySelection::Node(chosen)
}

pub fn acquire_session_proxy(session_gen: u64) -> ProxySelection {
    let mut g = proxy_lock().lock().unwrap();
    select_session_proxy(&mut g, session_gen, Instant::now())
}

pub fn report_proxy_success(node: &ProxyNode) {
    let mut g = proxy_lock().lock().unwrap();
    g.health.remove(&node.key());
}

pub fn report_proxy_failure(node: &ProxyNode) {
    let mut g = proxy_lock().lock().unwrap();
    let key = node.key();
    let becomes_unhealthy = {
        let entry = g.health.entry(key.clone()).or_insert((0, Instant::now()));
        entry.0 = entry.0.saturating_add(1);
        if entry.0 >= 2 {
            entry.1 = Instant::now() + Duration::from_secs(180);
            true
        } else {
            false
        }
    };
    if becomes_unhealthy && g.pinned_key.as_deref() == Some(key.as_str()) {
        g.pinned_key = None;
    }
}

pub fn test_proxy_tcp(node: &ProxyNode) -> Result<u128, String> {
    if !node.is_valid() {
        return Err("Invalid proxy configuration".into());
    }
    let addr_str = format!("{}:{}", ProxyNode::normalize_host(&node.host), node.port);
    let start = Instant::now();
    let addrs: Vec<_> = addr_str
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .collect();
    let Some(first) = addrs.into_iter().next() else {
        return Err("Host resolved to no addresses".into());
    };
    TcpStream::connect_timeout(&first, Duration::from_secs(5)).map_err(|e| e.to_string())?;
    Ok(start.elapsed().as_millis())
}

// ---------------- HistoryExporter ----------------

pub struct HistoryCsvRow {
    pub hotel_id: String,
    pub hotel_name: String,
    pub room_name: String,
    pub price: f64,
    pub currency: &'static str,
    pub recorded_at: String,
    pub details: String,
    pub pushed: bool,
}

pub fn build_history_export_rows() -> Vec<HistoryCsvRow> {
    let mut rows = Vec::new();
    for rec in get_watched_rooms() {
        for sample in &rec.samples {
            rows.push(HistoryCsvRow {
                hotel_id: rec.hotel_id.clone(),
                hotel_name: rec.hotel_name.clone(),
                room_name: rec.name.clone(),
                price: sample.price,
                currency: "CNY",
                recorded_at: sample
                    .timestamp
                    .with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string(),
                details: rec.details.clone(),
                pushed: sample.pushed,
            });
        }
    }
    rows.sort_by(|a, b| b.recorded_at.cmp(&a.recorded_at));
    rows
}

fn csv_escape(value: &str) -> String {
    if value.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

pub fn export_history_csv_bytes(rows: &[HistoryCsvRow]) -> Vec<u8> {
    let mut text = String::from("HotelId,HotelName,RoomName,Price,Currency,RecordedAt,Details,Pushed\r\n");
    for r in rows {
        let price_str = if (r.price - r.price.round()).abs() < 1e-6 {
            format!("{}", r.price.round() as i64)
        } else {
            format!("{:.2}", r.price)
        };
        text.push_str(&format!(
            "{},{},{},{},{},{},{},{}\r\n",
            csv_escape(&r.hotel_id),
            csv_escape(&r.hotel_name),
            csv_escape(&r.room_name),
            price_str,
            r.currency,
            csv_escape(&r.recorded_at),
            csv_escape(&r.details),
            if r.pushed { "1" } else { "0" }
        ));
    }
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_node(host: &str, port: u16) -> ProxyNode {
        ProxyNode {
            name: host.to_string(),
            scheme: ProxyScheme::Http,
            host: host.to_string(),
            port,
            username: String::new(),
            password_protected: String::new(),
        }
    }

    #[test]
    fn session_proxy_pins_per_generation_and_never_falls_back_direct() {
        let now = Instant::now();
        let n1 = mk_node("127.0.0.1", 8001);
        let n2 = mk_node("127.0.0.1", 8002);
        let mut st = ProxyPoolState {
            config: ProxyConfig {
                enabled: false,
                strategy: ProxyStrategy::RoundRobin,
                nodes: vec![n1.clone(), n2.clone()],
            },
            cursor: 0,
            health: HashMap::new(),
            generation: 1,
            pinned_key: None,
            pinned_session_gen: 0,
        };
        assert!(matches!(select_session_proxy(&mut st, 1, now), ProxySelection::Disabled));

        st.config.enabled = true;
        let first = match select_session_proxy(&mut st, 1, now) {
            ProxySelection::Node(n) => n,
            other => panic!("expected Node, got {other:?}"),
        };
        assert_eq!(first.port, 8001);
        // Same session generation keeps pinned node even under RoundRobin
        match select_session_proxy(&mut st, 1, now) {
            ProxySelection::Node(n) => assert_eq!(n.port, 8001),
            other => panic!("expected pinned Node, got {other:?}"),
        }
        // New session generation clears pin and rotates
        match select_session_proxy(&mut st, 2, now) {
            ProxySelection::Node(n) => assert_eq!(n.port, 8002),
            other => panic!("expected rotated Node, got {other:?}"),
        }
        // When no usable nodes exist and proxy pool is enabled, returns Unavailable (never Disabled/direct)
        st.health.insert(n1.key(), (2, now + Duration::from_secs(60)));
        st.health.insert(n2.key(), (2, now + Duration::from_secs(60)));
        assert!(matches!(select_session_proxy(&mut st, 2, now), ProxySelection::Unavailable));
    }
}
