use crate::core::i18n;
use crate::ctrip::{http, session};
use serde_json::Value;
use std::time::Duration;

const USERS_URL: &str = "https://m.ctrip.com/restapi/soa2/11838/selectUsersInfo.json";
const LEVEL_URL: &str = "https://m.ctrip.com/restapi/soa2/10258/GetUserLevelInfo.json";
const ACCOUNTS_REFERRER: &str = "https://m.ctrip.com/webapp/h5myinfo/accounts";
const USER_BODY: &[u8] = br#"{"parameterList":[{"Key":"BizType","Value":"BASE"}],"queryConditionList":[{"Key":"NeedBindInfo","Value":"1"},{"Key":"self","Value":"1"}]}"#;
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug)]
pub struct CtripUserProfile {
    pub nickname: String,
    pub avatar_url: String,
    pub level: String,
}

async fn post_profile_endpoint(endpoint: &str, body: &'static [u8], guid: &str) -> Result<Value, String> {
    let url = http::build_trace_url(endpoint, guid);
    let bytes = http::post_json_bytes(
        &url,
        body.to_vec(),
        ACCOUNTS_REFERRER,
        "CtripProfileClient",
        endpoint,
        TIMEOUT,
    )
    .await?;

    let doc: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if let Some(res) = doc.get("result") {
        if let Some(code) = res.get("resultCode").and_then(|v| v.as_i64()) {
            if code != 0 {
                let err = res
                    .get("errMessage")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                return Err(if err.is_empty() {
                    format!("携程接口业务错误：{code}")
                } else {
                    err.to_string()
                });
            }
        }
    }
    Ok(doc)
}

pub async fn get_profile() -> Result<Option<CtripUserProfile>, String> {
    if session::guid_cookie().is_none() {
        let _ = http::get_bytes(http::HOME_URL, None, TIMEOUT).await;
    }
    let guid = session::guid_cookie().ok_or_else(|| i18n::get("Account.MissingGuid").to_string())?;
    let (level_res, user_res) = tokio::join!(
        post_profile_endpoint(LEVEL_URL, b"{}", &guid),
        post_profile_endpoint(USERS_URL, USER_BODY, &guid)
    );
    let level_doc = level_res?;
    let user_doc = user_res?;

    let level_name = level_doc
        .get("LevelInfoItems")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|v| v.get("CurLevelName"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if level_name.is_empty() {
        return Ok(None);
    }

    let Some(user) = user_doc
        .get("userInfos")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
    else {
        return Ok(None);
    };

    let nickname = user
        .get("multilingualUserinfoList")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|v| v.get("nickname"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| user.get("nickName").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
        .or_else(|| user.get("username").and_then(|v| v.as_str()))
        .unwrap_or("")
        .trim()
        .to_string();

    let avatar_path = user
        .get("avatarPictureURL")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .trim_start_matches('/');
    let avatar_url = if avatar_path.is_empty() {
        String::new()
    } else {
        format!("https://dimg04.c-ctrip.com/images/{avatar_path}")
    };

    let profile = CtripUserProfile {
        nickname,
        avatar_url,
        level: level_name,
    };
    session::update_active_profile(&profile.nickname, &profile.avatar_url, &profile.level);
    Ok(Some(profile))
}
