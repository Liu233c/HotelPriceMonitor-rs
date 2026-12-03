use crate::core::stores::HotelSuggestion;
use crate::ctrip::http;
use serde_json::Value;
use std::time::Duration;

const SEARCH_URL: &str =
    "https://m.ctrip.com/restapi/h5api/globalsearch/search?action=online&source=globalonline&keyword=";

pub async fn search_hotels(keyword: &str, max_results: usize) -> Vec<HotelSuggestion> {
    let trimmed = keyword.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let encoded: String = url::form_urlencoded::byte_serialize(trimmed.as_bytes()).collect();
    let url = format!("{SEARCH_URL}{encoded}");

    let Ok(body) = http::get_json_bytes(&url, Some(http::HOME_URL), Duration::from_secs(15)).await else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_slice::<Value>(&body) else {
        return Vec::new();
    };
    let Some(arr) = root.get("data").and_then(|d| d.as_array()) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in arr {
        if item.get("type").and_then(|v| v.as_str()) != Some("hotel") {
            continue;
        }
        let name = item.get("word").and_then(|v| v.as_str()).unwrap_or("").trim();
        let hotel_id = item
            .get("id")
            .and_then(|v| v.as_i64())
            .filter(|&id| id > 0)
            .or_else(|| {
                item.get("productId")
                    .and_then(|v| v.as_i64())
                    .filter(|&id| id > 0)
            })
            .unwrap_or(0);
        if name.is_empty() || hotel_id <= 0 {
            continue;
        }
        let city = item
            .get("cityName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        out.push(HotelSuggestion {
            name: name.to_string(),
            hotel_id,
            city_name: city,
        });
        if out.len() >= max_results {
            break;
        }
    }
    out
}
