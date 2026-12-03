use crate::core::{logger, stores};
use crate::ctrip::session;
use rand::Rng;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ACCEPT_LANGUAGE, COOKIE, ORIGIN, REFERER, SET_COOKIE, USER_AGENT};
use reqwest::{Client, Proxy, Response};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const USER_AGENT_VAL: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Mobile Safari/537.36";
pub const ORIGIN_URL: &str = "https://m.ctrip.com";
pub const HOME_URL: &str = "https://m.ctrip.com/";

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
        .deflate(true);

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

fn base_headers(referrer: Option<&str>) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VAL));
    h.insert(ACCEPT, HeaderValue::from_static("application/json"));
    h.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("zh-CN,zh;q=0.9"));
    h.insert(ORIGIN, HeaderValue::from_static(ORIGIN_URL));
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

pub async fn get_bytes(url: &str, referrer: Option<&str>, timeout: Duration) -> Result<Vec<u8>, String> {
    execute_with_proxy(timeout, |client| {
        let headers = base_headers(referrer);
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

pub async fn post_json_bytes(
    url: &str,
    body: Vec<u8>,
    referrer: &str,
    tag: &str,
    detail: &str,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    execute_with_proxy(timeout, |client| {
        let mut headers = base_headers(Some(referrer));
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
            let bytes = resp.bytes().await?.to_vec();
            logger::info(&format!("[{tag}] HTTP {}; {detail}; responseBytes={}", status, bytes.len()));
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
    let avail = stores::available_proxy_count();
    let attempts = if avail > 0 { avail.clamp(1, 3) } else { 0 };
    let mut tried = HashSet::new();

    for _ in 0..attempts {
        let Some(node) = stores::acquire_proxy(&tried) else {
            break;
        };
        tried.insert(node.key());
        if let Ok(client) = get_or_create_client(Some(&node)) {
            match action(client).await {
                Ok(v) => {
                    stores::report_proxy_success(&node);
                    return Ok(v);
                }
                Err(_) => {
                    stores::report_proxy_failure(&node);
                }
            }
        }
    }

    let direct = get_or_create_client(None)?;
    action(direct).await.map_err(|e| e.to_message())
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
