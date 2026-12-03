use reqwest::Client;
use serde::Serialize;
use std::sync::OnceLock;
use std::time::Duration;

static CLIENT: OnceLock<Client> = OnceLock::new();

fn client() -> &'static Client {
    CLIENT.get_or_init(|| {
        Client::builder()
            .timeout(Duration::from_secs(15))
            .no_proxy()
            .build()
            .expect("Gotify client")
    })
}

pub fn try_create_message_uri(server_url: &str) -> Option<String> {
    let trimmed = server_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    if parsed.host_str().is_none_or(|h| h.is_empty())
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return None;
    }
    let mut base = parsed;
    let trimmed_path = base.path().trim_end_matches('/').to_string();
    base.set_path(&format!("{trimmed_path}/message"));
    base.set_query(None);
    base.set_fragment(None);
    Some(base.into())
}

#[derive(Serialize)]
struct GotifyPayload<'a> {
    message: &'a str,
    title: &'a str,
    priority: i32,
}

#[derive(Debug)]
pub enum GotifyError {
    InvalidConfig,
    Http(u16),
    Tls,
    Network,
}

impl GotifyError {
    pub fn resource_key(&self) -> &'static str {
        match self {
            Self::InvalidConfig => "Push.GotifyConfigurationInvalid",
            Self::Http(_) => "Push.GotifyHttpError",
            Self::Tls => "Push.GotifyTlsError",
            Self::Network => "Push.GotifyNetworkError",
        }
    }
}

pub async fn send_message(
    server_url: &str,
    token: &str,
    title: &str,
    message: &str,
    priority: i32,
) -> Result<(), GotifyError> {
    let uri = try_create_message_uri(server_url).ok_or(GotifyError::InvalidConfig)?;
    let tok = token.trim();
    if tok.is_empty() {
        return Err(GotifyError::InvalidConfig);
    }
    let payload = GotifyPayload {
        message,
        title,
        priority: priority.clamp(0, 10),
    };
    let resp = client()
        .post(uri)
        .header("X-Gotify-Key", tok)
        .json(&payload)
        .send()
        .await
        .map_err(|e| {
            let s = e.to_string().to_ascii_lowercase();
            if s.contains("tls") || s.contains("ssl") || s.contains("certificate") || s.contains("schannel") {
                GotifyError::Tls
            } else {
                GotifyError::Network
            }
        })?;
    if !resp.status().is_success() {
        return Err(GotifyError::Http(resp.status().as_u16()));
    }
    Ok(())
}
