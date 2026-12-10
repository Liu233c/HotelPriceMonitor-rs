use crate::core::{logger, stores};
use crate::ctrip::session;
use rand::Rng;
use reqwest::header::{
    HeaderMap, HeaderName, HeaderValue, ACCEPT, ACCEPT_LANGUAGE, COOKIE, ORIGIN, REFERER,
    SET_COOKIE, USER_AGENT,
};
use reqwest::{Client, Proxy, Response};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36 Edg/134.0.0.0";
pub const ORIGIN_URL: &str = "https://m.ctrip.com";
pub const PC_ORIGIN_URL: &str = "https://hotels.ctrip.com";
pub const HOME_URL: &str = "https://m.ctrip.com/";

static BROWSER_UA: OnceLock<RwLock<String>> = OnceLock::new();

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RequestKind {
    ApiCors,
    Navigate,
}

pub fn set_browser_user_agent(ua: &str) {
    let trimmed = ua.trim();
    if trimmed.is_empty() || !trimmed.contains("Mozilla/") {
        return;
    }
    let lock = BROWSER_UA.get_or_init(|| RwLock::new(DEFAULT_DESKTOP_UA.to_string()));
    if let Ok(mut g) = lock.write() {
        *g = trimmed.to_string();
    }
}

pub fn current_user_agent() -> String {
    BROWSER_UA
        .get()
        .and_then(|l| l.read().ok().map(|s| s.clone()))
        .unwrap_or_else(|| DEFAULT_DESKTOP_UA.to_string())
}

fn extract_major_version(ua: &str, token: &str) -> Option<String> {
    let pos = ua.find(token)?;
    let rest = &ua[pos + token.len()..];
    let major: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if major.is_empty() { None } else { Some(major) }
}

fn sec_ch_ua_for(ua: &str) -> String {
    let chrome_v = extract_major_version(ua, "Chrome/").unwrap_or_else(|| "134".into());
    let edge_v = extract_major_version(ua, "Edg/").unwrap_or_else(|| chrome_v.clone());
    format!(
        "\"Chromium\";v=\"{chrome_v}\", \"Not:A-Brand\";v=\"24\", \"Microsoft Edge\";v=\"{edge_v}\""
    )
}

fn origin_from_url(raw: &str) -> Option<String> {
    let u = url::Url::parse(raw).ok()?;
    let host = u.host_str()?;
    let port = u.port().map(|p| format!(":{p}")).unwrap_or_default();
    Some(format!("{}://{host}{port}", u.scheme()))
}

fn compute_fetch_site(target_url: &str, referrer: Option<&str>) -> &'static str {
    let Some(ref_str) = referrer else {
        return "none";
    };
    let (Ok(tu), Ok(ru)) = (url::Url::parse(target_url), url::Url::parse(ref_str)) else {
        return "same-site";
    };
    let (Some(th), Some(rh)) = (tu.host_str(), ru.host_str()) else {
        return "same-site";
    };
    if tu.scheme() == ru.scheme() && th.eq_ignore_ascii_case(rh) && tu.port_or_known_default() == ru.port_or_known_default() {
        "same-origin"
    } else if th.ends_with(".ctrip.com") && rh.ends_with(".ctrip.com") {
        "same-site"
    } else {
        "cross-site"
    }
}

struct ClientPoolState {
    generation: u64,
    clients: HashMap<String, Client>,
}

static CLIENT_POOL: OnceLock<Mutex<ClientPoolState>> = OnceLock::new();

fn build_client(node: Option<&stores::ProxyNode>, timeout: Duration) -> Result<Client, reqwest::Error> {
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(timeout)
        .pool_idle_timeout(Duration::from_secs(120))
        .gzip(true)
        .deflate(true)
        .brotli(true);

    if let Some(n) = node {
        let mut p = Proxy::all(n.endpoint())?;
        if !n.username.trim().is_empty() {
            p = p.basic_auth(n.username.trim(), &n.password());
        }
        builder = builder.proxy(p);
    } else {
        builder = builder.no_proxy();
    }
    builder.build()
}

fn get_or_create_client(node: Option<&stores::ProxyNode>) -> Result<Client, String> {
    let gen = stores::proxy_generation();
    let key = node.map(|n| n.key()).unwrap_or_default();
    let pool = CLIENT_POOL.get_or_init(|| {
        Mutex::new(ClientPoolState {
            generation: gen,
            clients: HashMap::new(),
        })
    });
    let mut g = pool.lock().unwrap();
    if g.generation != gen {
        g.clients.clear();
        g.generation = gen;
    }
    if let Some(c) = g.clients.get(&key) {
        return Ok(c.clone());
    }
    let client = build_client(node, Duration::from_secs(20)).map_err(|e| e.to_string())?;
    g.clients.insert(key, client.clone());
    Ok(client)
}

fn base_headers(target_url: &str, referrer: Option<&str>, kind: RequestKind) -> HeaderMap {
    let mut h = HeaderMap::new();
    let ua = current_user_agent();
    if let Ok(hv) = HeaderValue::from_str(&ua) {
        h.insert(USER_AGENT, hv);
    }
    if let Ok(hv) = HeaderValue::from_str(&sec_ch_ua_for(&ua)) {
        h.insert(HeaderName::from_static("sec-ch-ua"), hv);
    }
    h.insert(
        HeaderName::from_static("sec-ch-ua-mobile"),
        HeaderValue::from_static("?0"),
    );
    h.insert(
        HeaderName::from_static("sec-ch-ua-platform"),
        HeaderValue::from_static("\"Windows\""),
    );
    h.insert(
        ACCEPT_LANGUAGE,
        HeaderValue::from_static("zh-CN,zh;q=0.9,en;q=0.8"),
    );

    match kind {
        RequestKind::ApiCors => {
            h.insert(
                ACCEPT,
                HeaderValue::from_static("application/json, text/plain, */*"),
            );
            let origin = referrer
                .and_then(origin_from_url)
                .unwrap_or_else(|| ORIGIN_URL.to_string());
            if let Ok(hv) = HeaderValue::from_str(&origin) {
                h.insert(ORIGIN, hv);
            }
            h.insert(
                HeaderName::from_static("sec-fetch-mode"),
                HeaderValue::from_static("cors"),
            );
            h.insert(
                HeaderName::from_static("sec-fetch-dest"),
                HeaderValue::from_static("empty"),
            );
        }
        RequestKind::Navigate => {
            h.insert(
                ACCEPT,
                HeaderValue::from_static(
                    "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8",
                ),
            );
            h.insert(
                HeaderName::from_static("upgrade-insecure-requests"),
                HeaderValue::from_static("1"),
            );
            h.insert(
                HeaderName::from_static("sec-fetch-mode"),
                HeaderValue::from_static("navigate"),
            );
            h.insert(
                HeaderName::from_static("sec-fetch-user"),
                HeaderValue::from_static("?1"),
            );
            h.insert(
                HeaderName::from_static("sec-fetch-dest"),
                HeaderValue::from_static("document"),
            );
        }
    }
    h.insert(
        HeaderName::from_static("sec-fetch-site"),
        HeaderValue::from_static(compute_fetch_site(target_url, referrer)),
    );

    let cookie_val = session::cookie_header();
    if !cookie_val.is_empty() {
        if let Ok(hv) = HeaderValue::from_str(&cookie_val) {
            h.insert(COOKIE, hv);
        }
    }
    if let Some(r) = referrer {
        if let Ok(hv) = HeaderValue::from_str(r) {
            h.insert(REFERER, hv);
        }
    }
    h
}

fn absorb_response_cookies(resp: &Response) {
    let vals: Vec<&str> = resp
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    if !vals.is_empty() {
        session::absorb_set_cookie_headers(&vals);
    }
}

async fn get_bytes_with_kind(
    url: &str,
    referrer: Option<&str>,
    timeout: Duration,
    kind: RequestKind,
) -> Result<Vec<u8>, String> {
    execute_with_proxy(timeout, |client| {
        let headers = base_headers(url, referrer, kind);
        let url = url.to_string();
        async move {
            let resp = client.get(&url).headers(headers).timeout(timeout).send().await?;
            absorb_response_cookies(&resp);
            let status = resp.status();
            let bytes = resp.bytes().await?.to_vec();
            if !status.is_success() {
                return Err(HttpExecErr::HttpStatus(status.as_u16()));
            }
            Ok(bytes)
        }
    })
    .await
}

pub async fn get_bytes(url: &str, referrer: Option<&str>, timeout: Duration) -> Result<Vec<u8>, String> {
    get_bytes_with_kind(url, referrer, timeout, RequestKind::Navigate).await
}

pub async fn get_json_bytes(url: &str, referrer: Option<&str>, timeout: Duration) -> Result<Vec<u8>, String> {
    get_bytes_with_kind(url, referrer, timeout, RequestKind::ApiCors).await
}

pub async fn post_json_bytes(
    url: &str,
    body: Vec<u8>,
    referrer: &str,
    tag: &str,
    detail: &str,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    execute_with_proxy(timeout, |client| {
        let mut headers = base_headers(url, Some(referrer), RequestKind::ApiCors);
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        let url = url.to_string();
        let body = body.clone();
        let tag = tag.to_string();
        let detail = detail.to_string();
        async move {
            let resp = client
                .post(&url)
                .headers(headers)
                .body(body)
                .timeout(timeout)
                .send()
                .await?;
            absorb_response_cookies(&resp);
            let status = resp.status();
            let ver = resp.version();
            let bytes = resp.bytes().await?.to_vec();
            logger::info(&format!(
                "[{tag}] {:?} HTTP {}; {detail}; responseBytes={}",
                ver,
                status,
                bytes.len()
            ));
            if !status.is_success() {
                logger::warn(&format!("[{tag}] request failed; HTTP {}; {detail}", status));
                return Err(HttpExecErr::HttpStatus(status.as_u16()));
            }
            Ok(bytes)
        }
    })
    .await
}

pub enum HttpExecErr {
    Reqwest(reqwest::Error),
    HttpStatus(u16),
}

impl From<reqwest::Error> for HttpExecErr {
    fn from(e: reqwest::Error) -> Self {
        Self::Reqwest(e)
    }
}

impl HttpExecErr {
    fn to_message(&self) -> String {
        match self {
            Self::Reqwest(e) => e.to_string(),
            Self::HttpStatus(code) => format!("HTTP {code}"),
        }
    }
}

async fn execute_with_proxy<F, Fut, T>(_timeout: Duration, action: F) -> Result<T, String>
where
    F: Fn(Client) -> Fut,
    Fut: std::future::Future<Output = Result<T, HttpExecErr>>,
{
    match stores::acquire_session_proxy(session::generation()) {
        stores::ProxySelection::Disabled => {
            let direct = get_or_create_client(None)?;
            action(direct).await.map_err(|e| e.to_message())
        }
        stores::ProxySelection::Unavailable => {
            Err("代理池已启用，但当前没有可用的代理节点。".into())
        }
        stores::ProxySelection::Node(node) => {
            let client = get_or_create_client(Some(&node))?;
            match action(client).await {
                Ok(v) => {
                    stores::report_proxy_success(&node);
                    Ok(v)
                }
                Err(e) => {
                    if matches!(e, HttpExecErr::Reqwest(_)) {
                        stores::report_proxy_failure(&node);
                    }
                    Err(e.to_message())
                }
            }
        }
    }
}

pub fn build_trace_url(endpoint: &str, guid: &str) -> String {
    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let rnd: u32 = rand::thread_rng().gen_range(1_000_000..10_000_000);
    let trace_id = format!("{guid}-{ts_ms}-{rnd}");
    let g_enc: String = url::form_urlencoded::byte_serialize(guid.as_bytes()).collect();
    let t_enc: String = url::form_urlencoded::byte_serialize(trace_id.as_bytes()).collect();
    format!("{endpoint}?_fxpcqlniredt={g_enc}&x-traceID={t_enc}")
}
