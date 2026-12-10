use crate::core::{app_data_dir, atomic_write_bytes, dpapi, settings, strip_utf8_bom};
use chrono::{DateTime, NaiveDateTime, Utc};
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

const ENTROPY: &[u8] = b"HotelPriceMonitor.CookieStore.v1";
pub const COOKIE_URL: &str = "https://m.ctrip.com/";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct StoredCookie {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: String,
    #[serde(default = "default_slash")]
    pub path: String,
    #[serde(default = "default_expires")]
    pub expires: String,
    #[serde(default)]
    pub secure: bool,
    #[serde(default)]
    pub http_only: bool,
}

fn default_slash() -> String {
    "/".to_string()
}

fn default_expires() -> String {
    "0001-01-01T00:00:00".to_string()
}

impl StoredCookie {
    pub fn expires_unix(&self) -> i64 {
        if self.expires.is_empty() || self.expires.starts_with("0001-") {
            return 0;
        }
        if let Ok(dt) = DateTime::parse_from_rfc3339(&self.expires) {
            return dt.timestamp();
        }
        if let Ok(ndt) = NaiveDateTime::parse_from_str(&self.expires, "%Y-%m-%dT%H:%M:%S") {
            return ndt.and_utc().timestamp();
        }
        0
    }

    pub fn from_unix_expires(exp: f64) -> String {
        if exp <= 0.0 {
            default_expires()
        } else {
            DateTime::<Utc>::from_timestamp(exp as i64, 0)
                .map(|dt| dt.to_rfc3339())
                .unwrap_or_else(default_expires)
        }
    }

    pub fn is_expired(&self) -> bool {
        let ts = self.expires_unix();
        ts > 0 && ts <= Utc::now().timestamp()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct StoredAccount {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub avatar_url: String,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub cookies: Vec<StoredCookie>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct StoredAccountStore {
    #[serde(default)]
    active_account_id: String,
    #[serde(default)]
    accounts: Vec<StoredAccount>,
}

#[derive(Clone, Debug)]
pub struct SavedAccountInfo {
    pub id: String,
    pub nickname: String,
    pub avatar_url: String,
    pub level: String,
    pub cookie_count: usize,
    pub is_active: bool,
}

struct SessionState {
    accounts: Vec<StoredAccount>,
    active_account_id: String,
    runtime_cookies: HashMap<String, StoredCookie>,
    restored_cookie_count: usize,
    auth_signature: String,
    expired_on_load: bool,
    generation: u64,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            accounts: Vec::new(),
            active_account_id: String::new(),
            runtime_cookies: HashMap::new(),
            restored_cookie_count: 0,
            auth_signature: String::new(),
            expired_on_load: false,
            generation: 1,
        }
    }
}

static SESSION: OnceLock<RwLock<SessionState>> = OnceLock::new();

fn accounts_file() -> PathBuf {
    app_data_dir().join("ctrip-accounts.dat")
}

fn legacy_file() -> PathBuf {
    app_data_dir().join("ctrip-session.dat")
}

fn new_hex_id() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn is_auth_cookie_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("ticket")
        || lower.contains("login")
        || lower.contains("uid")
        || lower.contains("guid")
        || lower.contains("token")
        || lower.contains("auth")
}

pub fn build_auth_signature(cookies: &[StoredCookie]) -> String {
    let mut map = BTreeMap::new();
    for c in cookies {
        if is_auth_cookie_name(&c.name) {
            map.insert(format!("{}={}", c.name, c.value), ());
        }
    }
    map.into_keys().collect::<Vec<_>>().join("\n")
}

pub fn build_cookie_signature(cookies: &[StoredCookie]) -> String {
    let mut items: Vec<String> = cookies
        .iter()
        .map(|c| format!("{}={};{};{}", c.name, c.value, c.path, c.expires))
        .collect();
    items.sort();
    items.join("\n")
}

fn load_account_into_runtime(st: &mut SessionState, account: &StoredAccount) {
    st.runtime_cookies.clear();
    let mut valid_list = Vec::new();
    let mut saw_expired_ticket = false;
    for c in &account.cookies {
        if c.is_expired() {
            if c.name.eq_ignore_ascii_case("cticket") {
                saw_expired_ticket = true;
            }
            continue;
        }
        st.runtime_cookies.insert(c.name.clone(), c.clone());
        valid_list.push(c.clone());
    }
    st.restored_cookie_count = valid_list.len();
    st.auth_signature = build_auth_signature(&valid_list);
    let signed_in = st.runtime_cookies.contains_key("cticket")
        || st
            .runtime_cookies
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("cticket"));
    st.expired_on_load = saw_expired_ticket && !signed_in;
    st.generation = st.generation.wrapping_add(1);
}

fn persist_locked(st: &SessionState) -> bool {
    let acc_path = accounts_file();
    let leg_path = legacy_file();
    if st.accounts.is_empty() {
        let _ = fs::remove_file(acc_path);
        let _ = fs::remove_file(leg_path);
        return true;
    }
    let store = StoredAccountStore {
        active_account_id: st.active_account_id.clone(),
        accounts: st.accounts.clone(),
    };
    let Ok(json_bytes) = serde_json::to_vec(&store) else {
        return false;
    };
    let payload = if settings::get().encrypt_cookies {
        match dpapi::protect(&json_bytes, Some(ENTROPY)) {
            Ok(enc) => enc,
            Err(_) => return false,
        }
    } else {
        json_bytes
    };
    let ok = atomic_write_bytes(&acc_path, &payload).is_ok();
    if ok {
        let _ = fs::remove_file(leg_path);
    }
    ok
}

const LEAKABLE_TRACKING_COOKIES: &[&str] = &[
    "guid",
    "_rguid",
    "_bfa",
    "_bfs",
    "_bfi",
    "_rsg",
    "_rdg",
    "_rf1",
    "mkt_ckid",
    "mkt_pagesource",
    "union",
    "_abtest_userid",
    "ubt_vid",
    "_ubtstatus",
    "session",
];

fn sanitize_cross_account_cookies(accounts: &mut [StoredAccount]) -> bool {
    if accounts.len() < 2 {
        return false;
    }
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut changed = false;
    for acc in accounts.iter_mut() {
        let before = acc.cookies.len();
        acc.cookies.retain(|c| {
            let name_low = c.name.to_ascii_lowercase();
            let val_trim = c.value.trim();
            if val_trim.is_empty() || !LEAKABLE_TRACKING_COOKIES.contains(&name_low.as_str()) {
                return true;
            }
            seen.insert((name_low, val_trim.to_string()))
        });
        if acc.cookies.len() != before {
            changed = true;
        }
    }
    changed
}

fn init_session_state() -> SessionState {
    let mut st = SessionState::default();
    let acc_path = accounts_file();
    if let Ok(raw) = fs::read(&acc_path) {
        let trimmed = strip_utf8_bom(&raw);
        let is_plain = trimmed.first().is_some_and(|b| *b == b'{' || *b == b'[');
        let parsed = if is_plain {
            serde_json::from_slice::<StoredAccountStore>(trimmed).ok()
        } else {
            dpapi::unprotect(&raw, Some(ENTROPY))
                .ok()
                .and_then(|dec| serde_json::from_slice::<StoredAccountStore>(strip_utf8_bom(&dec)).ok())
        };
        if let Some(mut store) = parsed {
            for acc in &mut store.accounts {
                if acc.id.trim().is_empty() {
                    acc.id = new_hex_id();
                }
            }
            let sanitized = sanitize_cross_account_cookies(&mut store.accounts);
            st.accounts = store.accounts;
            let active_idx = st
                .accounts
                .iter()
                .position(|a| a.id == store.active_account_id)
                .or_else(|| if st.accounts.is_empty() { None } else { Some(0) });
            if let Some(i) = active_idx {
                st.active_account_id = st.accounts[i].id.clone();
                let active_clone = st.accounts[i].clone();
                load_account_into_runtime(&mut st, &active_clone);
            }
            if sanitized || is_plain != !settings::get().encrypt_cookies {
                persist_locked(&st);
            }
            return st;
        }
    }

    let leg_path = legacy_file();
    if let Ok(raw) = fs::read(leg_path) {
        let trimmed = strip_utf8_bom(&raw);
        let is_plain = trimmed.first().is_some_and(|b| *b == b'{' || *b == b'[');
        let cookies = if is_plain {
            serde_json::from_slice::<Vec<StoredCookie>>(trimmed).ok()
        } else {
            dpapi::unprotect(&raw, Some(ENTROPY))
                .ok()
                .and_then(|dec| serde_json::from_slice::<Vec<StoredCookie>>(strip_utf8_bom(&dec)).ok())
        };
        if let Some(cookies) = cookies {
            if !cookies.is_empty() {
                let id = new_hex_id();
                let acc = StoredAccount {
                    id: id.clone(),
                    cookies,
                    ..Default::default()
                };
                st.accounts.push(acc.clone());
                st.active_account_id = id;
                load_account_into_runtime(&mut st, &acc);
                persist_locked(&st);
            }
        }
    }
    st
}

fn lock() -> &'static RwLock<SessionState> {
    SESSION.get_or_init(|| RwLock::new(init_session_state()))
}

pub fn load() {
    drop(lock().read());
}

pub fn generation() -> u64 {
    lock().read().map(|s| s.generation).unwrap_or(1)
}

pub fn is_signed_in() -> bool {
    lock()
        .read()
        .map(|s| {
            s.runtime_cookies
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("cticket") && !v.value.trim().is_empty())
        })
        .unwrap_or(false)
}

pub fn expired_on_load() -> bool {
    lock().read().map(|s| s.expired_on_load).unwrap_or(false)
}

pub fn restored_cookie_count() -> usize {
    lock().read().map(|s| s.restored_cookie_count).unwrap_or(0)
}

pub fn active_account_id() -> String {
    lock()
        .read()
        .map(|s| s.active_account_id.clone())
        .unwrap_or_default()
}

pub fn auth_signature() -> String {
    lock()
        .read()
        .map(|s| s.auth_signature.clone())
        .unwrap_or_default()
}

pub fn get_saved_accounts() -> Vec<SavedAccountInfo> {
    let st = lock().read().unwrap();
    st.accounts
        .iter()
        .map(|a| SavedAccountInfo {
            id: a.id.clone(),
            nickname: a.nickname.clone(),
            avatar_url: a.avatar_url.clone(),
            level: a.level.clone(),
            cookie_count: a.cookies.iter().filter(|c| !c.is_expired()).count(),
            is_active: a.id == st.active_account_id,
        })
        .collect()
}

pub fn get_active_account() -> Option<SavedAccountInfo> {
    get_saved_accounts().into_iter().find(|a| a.is_active)
}

pub fn get_runtime_cookies() -> Vec<StoredCookie> {
    lock()
        .read()
        .map(|s| s.runtime_cookies.values().cloned().collect())
        .unwrap_or_default()
}

pub fn guid_cookie() -> Option<String> {
    lock().read().ok().and_then(|s| {
        s.runtime_cookies
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("GUID"))
            .map(|(_, v)| v.value.clone())
            .filter(|v| !v.trim().is_empty())
    })
}

pub fn cookie_header() -> String {
    let Ok(s) = lock().read() else {
        return String::new();
    };
    let mut pairs: Vec<(&str, &str)> = s
        .runtime_cookies
        .values()
        .filter(|c| !c.is_expired() && !c.value.is_empty())
        .map(|c| (c.name.as_str(), c.value.as_str()))
        .collect();
    pairs.sort_unstable_by(|a, b| a.0.cmp(b.0));
    pairs
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn should_accept_set_cookie(name: &str, val: &str, attrs: &str) -> bool {
    if name.is_empty() || val.is_empty() {
        return false;
    }
    for attr in attrs.split(';').map(|a| a.trim()) {
        if let Some((ak, av)) = attr.split_once('=') {
            let k_low = ak.trim().to_ascii_lowercase();
            let v_low = av.trim().to_ascii_lowercase();
            if k_low == "max-age" && v_low == "0" {
                return false;
            }
            if k_low == "expires" && v_low.contains("1970") {
                return false;
            }
            if k_low == "domain" {
                let d = v_low.trim_start_matches('.');
                if !(d == "ctrip.com" || d.ends_with(".ctrip.com")) {
                    return false;
                }
            }
        }
    }
    true
}

pub fn absorb_set_cookie_headers(headers: &[&str]) {
    let mut updates = Vec::new();
    for h in headers {
        let (nv, attrs) = h.split_once(';').unwrap_or((h, ""));
        if let Some((name, val)) = nv.split_once('=') {
            let n = name.trim();
            let v = val.trim();
            if should_accept_set_cookie(n, v, attrs) {
                updates.push((n.to_string(), v.to_string()));
            }
        }
    }
    if updates.is_empty() {
        return;
    }
    if let Ok(mut s) = lock().write() {
        let signed_in = s
            .runtime_cookies
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("cticket") && !v.value.trim().is_empty());
        let had_guid = s
            .runtime_cookies
            .iter()
            .any(|(k, cur)| k.eq_ignore_ascii_case("GUID") && !cur.value.trim().is_empty());
        let mut persist_new_guid: Option<StoredCookie> = None;

        for (n, v) in updates {
            let is_guid = n.eq_ignore_ascii_case("GUID");
            if signed_in && is_guid && had_guid {
                continue;
            }
            let sc = StoredCookie {
                name: n.clone(),
                value: v,
                path: "/".to_string(),
                expires: default_expires(),
                secure: false,
                http_only: false,
            };
            if signed_in && is_guid && !had_guid {
                persist_new_guid = Some(sc.clone());
            }
            s.runtime_cookies.insert(n, sc);
        }

        if let Some(guid_cookie) = persist_new_guid {
            let active_id = s.active_account_id.clone();
            if let Some(acc) = s.accounts.iter_mut().find(|a| a.id == active_id) {
                acc.cookies.retain(|c| !c.name.eq_ignore_ascii_case("GUID"));
                acc.cookies.push(guid_cookie);
                persist_locked(&s);
            }
        }
    }
}

fn find_matching_account(accounts: &[StoredAccount], cookies: &[StoredCookie]) -> Option<usize> {
    let uid = cookies
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("login_uid") && !c.value.trim().is_empty())
        .map(|c| c.value.as_str());
    let ticket = cookies
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("cticket") && !c.value.trim().is_empty())
        .map(|c| c.value.as_str());

    for (i, acc) in accounts.iter().enumerate() {
        if let Some(u) = uid {
            if acc
                .cookies
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case("login_uid") && c.value == u)
            {
                return Some(i);
            }
        }
        if let Some(t) = ticket {
            if acc
                .cookies
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case("cticket") && c.value == t)
            {
                return Some(i);
            }
        }
    }
    None
}

fn replace_cookies_in_state(
    s: &mut SessionState,
    cookies: Vec<StoredCookie>,
    create_new_slot: bool,
) -> (bool, bool, bool) {
    let has_ticket = cookies
        .iter()
        .any(|c| c.name.eq_ignore_ascii_case("cticket") && !c.value.trim().is_empty());
    let mut accounts_changed = false;

    if create_new_slot {
        if !has_ticket {
            return (false, false, false);
        }
        let idx = find_matching_account(&s.accounts, &cookies).unwrap_or_else(|| {
            let new_acc = StoredAccount {
                id: new_hex_id(),
                ..Default::default()
            };
            s.accounts.push(new_acc);
            s.accounts.len() - 1
        });
        s.accounts[idx].cookies = cookies.clone();
        s.active_account_id = s.accounts[idx].id.clone();
        accounts_changed = true;
    } else {
        let Some(idx) = s
            .accounts
            .iter()
            .position(|a| a.id == s.active_account_id)
            .or_else(|| {
                if !has_ticket {
                    return None;
                }
                let found = find_matching_account(&s.accounts, &cookies).unwrap_or_else(|| {
                    let new_acc = StoredAccount {
                        id: new_hex_id(),
                        ..Default::default()
                    };
                    s.accounts.push(new_acc);
                    s.accounts.len() - 1
                });
                s.active_account_id = s.accounts[found].id.clone();
                accounts_changed = true;
                Some(found)
            })
        else {
            return (false, false, false);
        };
        s.accounts[idx].cookies = cookies.clone();
    }

    s.runtime_cookies.clear();
    for c in &cookies {
        s.runtime_cookies.insert(c.name.clone(), c.clone());
    }
    s.restored_cookie_count = cookies.len();
    let saved = persist_locked(s);
    if has_ticket {
        s.expired_on_load = false;
    }
    let sig = build_auth_signature(&cookies);
    let session_changed = saved && !cookies.is_empty() && (create_new_slot || sig != s.auth_signature);
    if session_changed {
        s.auth_signature = sig;
    }
    s.generation = s.generation.wrapping_add(1);
    (saved, session_changed, accounts_changed)
}

/// Returns `(saved_ok, session_changed, accounts_changed)`
pub fn replace_cookies(cookies: Vec<StoredCookie>, create_new_slot: bool) -> (bool, bool, bool) {
    let mut s = lock().write().unwrap();
    replace_cookies_in_state(&mut s, cookies, create_new_slot)
}

pub fn switch_account(account_id: &str) -> bool {
    if account_id.trim().is_empty() {
        return false;
    }
    let mut s = lock().write().unwrap();
    if s.active_account_id == account_id {
        return false;
    }
    let Some(acc) = s.accounts.iter().find(|a| a.id == account_id).cloned() else {
        return false;
    };
    s.active_account_id = acc.id.clone();
    load_account_into_runtime(&mut s, &acc);
    persist_locked(&s);
    true
}

/// Returns `(removed, switched_to_another, cleared_all)`
pub fn remove_account(account_id: &str) -> (bool, bool, bool) {
    if account_id.trim().is_empty() {
        return (false, false, false);
    }
    let mut s = lock().write().unwrap();
    let Some(idx) = s.accounts.iter().position(|a| a.id == account_id) else {
        return (false, false, false);
    };
    let was_active = s.accounts[idx].id == s.active_account_id;
    s.accounts.remove(idx);

    let mut switched = false;
    let mut cleared = false;
    if was_active {
        if let Some(next) = s.accounts.first().cloned() {
            s.active_account_id = next.id.clone();
            load_account_into_runtime(&mut s, &next);
            switched = true;
        } else {
            s.active_account_id.clear();
            s.runtime_cookies.clear();
            s.restored_cookie_count = 0;
            s.auth_signature.clear();
            s.expired_on_load = false;
            s.generation = s.generation.wrapping_add(1);
            cleared = true;
        }
    }
    persist_locked(&s);
    (true, switched, cleared)
}

pub fn update_active_profile(nickname: &str, avatar_url: &str, level: &str) -> bool {
    let mut s = lock().write().unwrap();
    let active_id = s.active_account_id.clone();
    let Some(acc) = s.accounts.iter_mut().find(|a| a.id == active_id) else {
        return false;
    };
    if acc.nickname == nickname && acc.avatar_url == avatar_url && acc.level == level {
        return false;
    }
    acc.nickname = nickname.to_string();
    acc.avatar_url = avatar_url.to_string();
    acc.level = level.to_string();
    persist_locked(&s);
    true
}

pub fn repersist() -> bool {
    let s = lock().read().unwrap();
    persist_locked(&s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_cookie(name: &str, value: &str) -> StoredCookie {
        StoredCookie {
            name: name.to_string(),
            value: value.to_string(),
            path: "/".to_string(),
            expires: default_expires(),
            secure: false,
            http_only: false,
        }
    }

    #[test]
    fn sanitize_strips_leaked_tracking_cookies_preserving_auth_and_locale() {
        let mut accounts = vec![
            StoredAccount {
                id: "acc1".into(),
                cookies: vec![
                    mk_cookie("cticket", "ticket_1"),
                    mk_cookie("GUID", "09030000111122223333"),
                    mk_cookie("_bfa", "1.1000.1"),
                    mk_cookie("ibusite", "CN"),
                ],
                ..Default::default()
            },
            StoredAccount {
                id: "acc2".into(),
                cookies: vec![
                    mk_cookie("cticket", "ticket_2"),
                    mk_cookie("GUID", "09030000111122223333"), // leaked from acc1
                    mk_cookie("_bfa", "1.1000.1"),             // leaked from acc1
                    mk_cookie("_RGUID", "unique_rguid_2"),
                    mk_cookie("ibusite", "CN"),                // shared locale stays
                ],
                ..Default::default()
            },
        ];

        assert!(sanitize_cross_account_cookies(&mut accounts));
        assert!(accounts[0].cookies.iter().any(|c| c.name == "GUID"));
        assert!(!accounts[1].cookies.iter().any(|c| c.name == "GUID"));
        assert!(!accounts[1].cookies.iter().any(|c| c.name == "_bfa"));
        assert!(accounts[1].cookies.iter().any(|c| c.name == "_RGUID"));
        assert!(accounts[1].cookies.iter().any(|c| c.name == "cticket"));
        assert!(accounts[1].cookies.iter().any(|c| c.name == "ibusite"));
        assert!(!sanitize_cross_account_cookies(&mut accounts));
    }

    #[test]
    fn replace_cookies_ignores_anonymous_cookies_when_signed_out() {
        let mut st = SessionState::default();
        let anon_cookies = vec![
            mk_cookie("GUID", "09030000111122223333"),
            mk_cookie("ibusite", "CN"),
        ];
        assert_eq!(replace_cookies_in_state(&mut st, anon_cookies, false), (false, false, false));
        assert!(st.accounts.is_empty());
        assert!(st.runtime_cookies.is_empty());
        assert_eq!(st.restored_cookie_count, 0);
    }
}
