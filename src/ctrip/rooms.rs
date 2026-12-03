use crate::core::{i18n, stores::{self, HotelRoom}};
use crate::ctrip::{http, session};
use chrono::NaiveDate;
use rand::Rng;
use serde::Serialize;
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering as AtomicOrd},
    Mutex, OnceLock,
};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as AsyncMutex, Semaphore};

const API_URL: &str = "https://m.ctrip.com/restapi/soa2/33278/getHotelRoomListInland";
const REFERRER_PREFIX: &str = "https://hotels.ctrip.com/hotels/";
const MAX_TITLE_SCAN_BYTES: usize = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(18);

static FOREGROUND_GATE: Semaphore = Semaphore::const_new(3);
static BACKGROUND_GATE: Semaphore = Semaphore::const_new(1);
static PACING_GATE: AsyncMutex<()> = AsyncMutex::const_new(());
static SESSION_GATE: AsyncMutex<()> = AsyncMutex::const_new(());
static SESSION_INIT: AtomicBool = AtomicBool::new(false);
static START_TIME: OnceLock<Instant> = OnceLock::new();
static NEXT_ALLOWED_MS: AtomicU64 = AtomicU64::new(0);
static RATE_LIMIT_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static BACKOFF_STREAK: AtomicU32 = AtomicU32::new(0);
static HOTEL_NAME_CACHE: OnceLock<Mutex<HashMap<String, (String, Instant)>>> = OnceLock::new();

fn elapsed_ms() -> u64 {
    START_TIME.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn detail_url(hotel_id: &str) -> String {
    format!("{REFERRER_PREFIX}{}.html", hotel_id.trim())
}

fn fallback_device_cid() -> &'static str {
    static DEVICE_CID: OnceLock<String> = OnceLock::new();
    DEVICE_CID
        .get_or_init(|| {
            let tail: u64 = rand::thread_rng().gen_range(1_000_000_000_000_000..10_000_000_000_000_000);
            format!("0903{tail}")
        })
        .as_str()
}

fn record_rate_limit_hit() {
    let prev = BACKOFF_STREAK.fetch_add(1, AtomicOrd::AcqRel);
    let exp = prev.min(4);
    let base_sec = 20u64.saturating_mul(1u64 << exp).min(300);
    let jitter_pct = rand::thread_rng().gen_range(85..=115) as u64;
    let wait_ms = (base_sec * 1000 * jitter_pct) / 100;
    let until = elapsed_ms().saturating_add(wait_ms);
    let cur = RATE_LIMIT_UNTIL_MS.load(AtomicOrd::Acquire);
    if until > cur {
        RATE_LIMIT_UNTIL_MS.store(until, AtomicOrd::Release);
    }
}

fn reset_rate_limit() {
    if BACKOFF_STREAK.load(AtomicOrd::Relaxed) != 0 {
        BACKOFF_STREAK.store(0, AtomicOrd::Release);
    }
    RATE_LIMIT_UNTIL_MS.store(0, AtomicOrd::Release);
}

#[derive(Serialize)]
struct RoomRequest<'a> {
    head: RequestHead<'a>,
    search: RequestSearch<'a>,
}

#[derive(Serialize)]
struct RequestHead<'a> {
    cid: &'a str,
    cver: &'static str,
    lang: &'static str,
    sid: &'static str,
    syscode: &'static str,
    extension: [&'static str; 0],
    platform: &'static str,
    aid: &'static str,
    locale: &'static str,
    currency: &'static str,
    timezone: &'static str,
    guid: &'a str,
    group: &'static str,
    bu: &'static str,
}

#[derive(Serialize)]
struct RequestSearch<'a> {
    #[serde(rename = "hotelId")]
    hotel_id: i64,
    #[serde(rename = "checkIn")]
    check_in: &'a str,
    #[serde(rename = "checkOut")]
    check_out: &'a str,
}

async fn ensure_session(force: bool) {
    if !force && SESSION_INIT.load(AtomicOrd::Relaxed) && session::guid_cookie().is_some() {
        return;
    }
    let _guard = SESSION_GATE.lock().await;
    if !force && SESSION_INIT.load(AtomicOrd::Relaxed) && session::guid_cookie().is_some() {
        return;
    }
    if session::guid_cookie().is_none() || force {
        let _ = http::get_bytes(http::HOME_URL, None, TIMEOUT).await;
    }
    SESSION_INIT.store(true, AtomicOrd::Relaxed);
}

async fn wait_for_launch_slot(background: bool) {
    let now = elapsed_ms();
    let rate_limited = now < RATE_LIMIT_UNTIL_MS.load(AtomicOrd::Acquire);
    let multi_proxy = stores::available_proxy_count() >= 2;
    let (min_gap, max_gap) = if rate_limited {
        if background {
            (1800, 3200)
        } else {
            (1100, 1700)
        }
    } else if background {
        if multi_proxy {
            (280, 550)
        } else {
            (750, 1600)
        }
    } else if multi_proxy {
        (90, 160)
    } else {
        (240, 420)
    };
    let gap = rand::thread_rng().gen_range(min_gap..=max_gap) as u64;
    let slot = {
        let _g = PACING_GATE.lock().await;
        let cur = elapsed_ms();
        let next = cur.max(NEXT_ALLOWED_MS.load(AtomicOrd::Relaxed));
        NEXT_ALLOWED_MS.store(next + gap, AtomicOrd::Relaxed);
        next
    };
    let wait = slot.saturating_sub(elapsed_ms());
    if wait > 0 {
        tokio::time::sleep(Duration::from_millis(wait)).await;
    }
}

pub async fn get_hotel_name(hotel_id: &str) -> String {
    let cache = HOTEL_NAME_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let g = cache.lock().unwrap();
        if let Some((name, ts)) = g.get(hotel_id) {
            if !name.is_empty() || ts.elapsed() < Duration::from_secs(300) {
                return name.clone();
            }
        }
    }

    let url = detail_url(hotel_id);
    let mut name = String::new();
    if let Ok(bytes) = http::get_bytes(&url, Some(http::PC_ORIGIN_URL), TIMEOUT).await {
        let slice = &bytes[..bytes.len().min(MAX_TITLE_SCAN_BYTES)];
        let html = String::from_utf8_lossy(slice);
        name = extract_hotel_name(&html);
    }

    cache
        .lock()
        .unwrap()
        .insert(hotel_id.to_string(), (name.clone(), Instant::now()));
    name
}

fn extract_hotel_name(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let Some(s) = lower.find("<title>") else {
        return String::new();
    };
    let after_open = s + "<title>".len();
    let Some(rel_end) = lower[after_open..].find("</title>") else {
        return String::new();
    };
    let raw = &html[after_open..after_open + rel_end];
    let decoded = raw
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    let text = decoded.trim();
    const H5_PREFIX: &str = "携程酒店-";
    if let Some(idx) = text.find(H5_PREFIX) {
        let rest = &text[idx + H5_PREFIX.len()..];
        let trimmed = rest
            .find("预订")
            .filter(|&end| end > 0)
            .map(|end| &rest[..end])
            .unwrap_or(rest);
        return trimmed.trim().to_string();
    }
    if let Some(end) = text.find("预订").filter(|&end| end > 0) {
        return text[..end].trim().to_string();
    }
    if let Some(end) = text.find("【携程酒店】").filter(|&end| end > 0) {
        return text[..end].trim().to_string();
    }
    String::new()
}

pub async fn get_rooms(
    hotel_id: &str,
    check_in: NaiveDate,
    check_out: NaiveDate,
    include_images: bool,
) -> Result<Vec<HotelRoom>, String> {
    get_rooms_inner(hotel_id, check_in, check_out, include_images, false).await
}

pub async fn get_rooms_for_monitor(
    hotel_id: &str,
    check_in: NaiveDate,
    check_out: NaiveDate,
    include_images: bool,
) -> Result<Vec<HotelRoom>, String> {
    get_rooms_inner(hotel_id, check_in, check_out, include_images, true).await
}

async fn get_rooms_inner(
    hotel_id: &str,
    check_in: NaiveDate,
    check_out: NaiveDate,
    include_images: bool,
    background: bool,
) -> Result<Vec<HotelRoom>, String> {
    ensure_session(false).await;
    let gate = if background {
        &BACKGROUND_GATE
    } else {
        &FOREGROUND_GATE
    };
    let _permit = gate.acquire().await.map_err(|e| e.to_string())?;
    wait_for_launch_slot(background).await;

    let res = query_rooms(hotel_id, check_in, check_out, include_images).await;
    match res {
        Ok((rooms, has_data)) => {
            if !rooms.is_empty() || has_data {
                reset_rate_limit();
                return Ok(rooms);
            }
            record_rate_limit_hit();
            if background {
                return Ok(rooms);
            }
            let delay = rand::thread_rng().gen_range(700..=1200);
            tokio::time::sleep(Duration::from_millis(delay)).await;
            if !session::is_signed_in() {
                ensure_session(true).await;
            }
            let (retry_rooms, retry_has_data) =
                query_rooms(hotel_id, check_in, check_out, include_images).await?;
            if !retry_rooms.is_empty() || retry_has_data {
                reset_rate_limit();
            }
            Ok(retry_rooms)
        }
        Err(e) => {
            if e.contains("HTTP 403") || e.contains("HTTP 429") {
                record_rate_limit_hit();
            }
            Err(e)
        }
    }
}

async fn query_rooms(
    hotel_id: &str,
    check_in: NaiveDate,
    check_out: NaiveDate,
    include_images: bool,
) -> Result<(Vec<HotelRoom>, bool), String> {
    let parsed_id: i64 = hotel_id
        .trim()
        .parse()
        .ok()
        .filter(|&v| v > 0)
        .ok_or_else(|| format!("无效的酒店 ID：{hotel_id}"))?;

    let guid = session::guid_cookie().unwrap_or_default();
    let cid = if !guid.is_empty() {
        guid.as_str()
    } else {
        fallback_device_cid()
    };
    let trace_guid = if !guid.is_empty() { guid.as_str() } else { cid };
    let check_in_s = check_in.format("%Y%m%d").to_string();
    let check_out_s = check_out.format("%Y%m%d").to_string();
    let payload = RoomRequest {
        head: RequestHead {
            cid,
            cver: "999999",
            lang: "01",
            sid: "2611971",
            syscode: "09",
            extension: [],
            platform: "PC",
            aid: "4899",
            locale: "zh-CN",
            currency: "CNY",
            timezone: "8",
            guid: &guid,
            group: "ctrip",
            bu: "HBU",
        },
        search: RequestSearch {
            hotel_id: parsed_id,
            check_in: &check_in_s,
            check_out: &check_out_s,
        },
    };
    let req_bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    let referrer = detail_url(hotel_id);
    let url = http::build_trace_url(API_URL, trace_guid);

    let body = http::post_json_bytes(
        &url,
        req_bytes,
        &referrer,
        "CtripHotelRoomClient",
        &format!("hotelId={hotel_id}"),
        TIMEOUT,
    )
    .await?;

    let root: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    parse_rooms(&root, include_images)
}

fn json_val_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn json_get_val(obj: &Value, key: &str) -> String {
    obj.get(key).map(json_val_str).unwrap_or_default()
}

fn json_nested_val(obj: &Value, k1: &str, k2: &str) -> String {
    obj.get(k1)
        .and_then(|v| v.get(k2))
        .map(json_val_str)
        .unwrap_or_default()
}

fn parse_rooms(root: &Value, include_images: bool) -> Result<(Vec<HotelRoom>, bool), String> {
    if let Some(rs) = root.get("ResponseStatus") {
        if let Some(ack) = rs.get("Ack").and_then(|v| v.as_str()) {
            if !ack.eq_ignore_ascii_case("Success") {
                let msg = rs
                    .get("Errors")
                    .and_then(|e| e.as_array())
                    .and_then(|a| a.first())
                    .map(|e| json_get_val(e, "Message"))
                    .unwrap_or_default();
                return Err(if msg.is_empty() {
                    "携程未返回成功状态。".into()
                } else {
                    msg
                });
            }
        }
    }

    let Some(data) = root.get("data") else {
        return Err("携程返回的数据中缺少 data 字段。".into());
    };

    let physic_map = read_physical_rooms(data, include_images);
    let has_physical = !physic_map.is_empty()
        || data
            .get("physicRoomMap")
            .and_then(|v| v.as_object())
            .is_some_and(|o| !o.is_empty());

    let Some(sale_map) = data.get("saleRoomMap").and_then(|v| v.as_object()) else {
        return Ok((Vec::new(), has_physical));
    };

    // Preserve Ctrip's recommended order from filterRooms.roomList when available, then append any extras.
    let mut ordered_sales: Vec<&Value> = Vec::with_capacity(sale_map.len());
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut by_sroom_id: HashMap<String, (&str, &Value)> = HashMap::new();
    for (k, v) in sale_map {
        let sid = json_get_val(v, "id");
        if !sid.is_empty() {
            by_sroom_id.insert(sid, (k.as_str(), v));
        }
    }
    if let Some(room_list) = data
        .get("filterRooms")
        .and_then(|f| f.get("roomList"))
        .and_then(|a| a.as_array())
    {
        for group in room_list {
            if let Some(subs) = group.get("subRoomList").and_then(|a| a.as_array()) {
                for sub in subs {
                    let skey = json_get_val(sub, "skey");
                    let matched = if !skey.is_empty() {
                        sale_map.get(&skey).map(|v| (skey.as_str(), v))
                    } else {
                        None
                    }
                    .or_else(|| {
                        let srid = json_get_val(sub, "sRoomId");
                        by_sroom_id.get(&srid).copied()
                    });
                    if let Some((k, v)) = matched {
                        if seen_keys.insert(k.to_string()) {
                            ordered_sales.push(v);
                        }
                    }
                }
            }
        }
    }
    for (k, v) in sale_map {
        if seen_keys.insert(k.clone()) {
            ordered_sales.push(v);
        }
    }

    let mut out = Vec::new();
    let has_sale = !sale_map.is_empty();
    for room in ordered_sales {
        let bsi = room.get("bookingStatusInfo");
        let is_sold_out = bsi.and_then(|b| b.get("isBooking")).and_then(|v| v.as_bool()) == Some(false)
            || bsi.and_then(|b| b.get("isFullRoom")).and_then(|v| v.as_bool()) == Some(true);

        let mut price = String::new();
        if let Some(price_info) = room.get("price") {
            price = json_get_val(price_info, "roomAvgPriceText");
            if price.is_empty() {
                price = json_get_val(price_info, "roomPriceText");
            }
            let currency = json_get_val(price_info, "priceCurrencyText");
            if !price.is_empty() && !currency.is_empty() {
                price = format!("{currency}{price}");
            }
        } else if let Some(pi) = room.get("priceInfo") {
            let num_price = json_get_val(pi, "price");
            let disp = json_get_val(pi, "displayPrice");
            if !num_price.is_empty() && num_price != "0" {
                let sym = disp
                    .chars()
                    .find(|c| *c == '¥' || *c == '￥' || *c == '$')
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "¥".to_string());
                price = format!("{sym}{num_price}");
            } else if !disp.is_empty() {
                price = disp.replace(',', "");
            }
        } else if !is_sold_out {
            continue;
        }

        let pid = json_get_val(room, "physicalRoomId");
        let pmeta = physic_map.get(&pid);
        let mut name = json_get_val(room, "name");
        if name.is_empty() {
            if let Some(pm) = pmeta {
                name = pm.name.clone();
            }
        }
        if name.is_empty() {
            continue;
        }

        let image_urls = if include_images {
            pmeta.map(|pm| pm.images.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let occupancy = extract_occupancy(room, pmeta);
        let room_specs = build_physic_room_specs(room, pmeta, &occupancy);
        let feature_tags = collect_feature_tags(room, pmeta);

        out.push(HotelRoom {
            name,
            price,
            image_url: image_urls.first().cloned().unwrap_or_default(),
            details: get_room_details(room, pmeta, &occupancy),
            image_urls,
            is_sold_out,
            room_specs,
            feature_tags,
        });
    }

    Ok((out, has_sale || has_physical))
}

#[derive(Clone, Default)]
struct PhysicRoomMeta {
    name: String,
    images: Vec<String>,
    bed: String,
    area: String,
    floor: String,
    window: String,
    smoke: String,
    live: String,
    feature_tags: Vec<String>,
}

fn normalize_area(raw: String) -> String {
    raw.trim().replace("平方米", "㎡")
}

fn push_unique_tag(out: &mut Vec<String>, raw: &str, max_len: usize) {
    if out.len() >= max_len {
        return;
    }
    let t = raw.trim();
    if t.is_empty() || out.iter().any(|x| x == t) {
        return;
    }
    out.push(t.to_string());
}

const STANDOUT_FACILITY_KEYWORDS: &[&str] = &[
    "浴缸",
    "智能马桶",
    "行政酒廊",
    "阳台",
    "露台",
    "花园",
    "庭院",
    "私汤",
    "温泉",
    "泳池",
    "桑拿",
    "干湿分离",
    "双台盆",
    "复式",
    "阁楼",
    "投影",
    "厨房",
    "洗衣机",
    "烘干机",
    "麻将",
];

fn normalize_facility_tag(raw: &str) -> Option<&'static str> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    for &kw in STANDOUT_FACILITY_KEYWORDS {
        if t.contains(kw) {
            return Some(kw);
        }
    }
    None
}

fn extract_physic_feature_tags(room: &Value) -> Vec<String> {
    let mut tags = Vec::new();
    const MAX_TAGS: usize = 5;

    // 1. Scenery / View tags (城景, 江/河景, 地标景, 海景, 湖景, 山景, 园景, etc.)
    let landscape = json_nested_val(room, "outdoorLandscapeInfo", "title");
    push_unique_tag(&mut tags, &landscape, MAX_TAGS);
    for key in ["encourageTag", "sinkEncorageTag"] {
        if let Some(arr) = room.get(key).and_then(|a| a.as_array()) {
            for item in arr {
                let kind = json_get_val(item, "type");
                let title = json_get_val(item, "title");
                if kind == "SCENERY" || title.contains('景') {
                    push_unique_tag(&mut tags, &title, MAX_TAGS);
                }
            }
        }
    }

    // 2. Highlight facilities from faciltityInfo (qualityFacilityIds first, then full list)
    if let Some(fi) = room.get("faciltityInfo") {
        let mut by_id: HashMap<i64, String> = HashMap::new();
        let mut all_titles: Vec<String> = Vec::new();
        if let Some(cats) = fi.get("list").and_then(|a| a.as_array()) {
            for cat in cats {
                if let Some(subs) = cat.get("subList").and_then(|a| a.as_array()) {
                    for sub in subs {
                        let title = json_get_val(sub, "title");
                        if !title.is_empty() {
                            if let Some(id) = sub.get("id").and_then(|v| v.as_i64()) {
                                by_id.insert(id, title.clone());
                            }
                            all_titles.push(title);
                        }
                    }
                }
            }
        }
        if let Some(qids) = fi.get("qualityFacilityIds").and_then(|a| a.as_array()) {
            for id_val in qids {
                if let Some(id) = id_val.as_i64() {
                    if let Some(raw_title) = by_id.get(&id) {
                        if raw_title.contains('景') {
                            push_unique_tag(&mut tags, raw_title, MAX_TAGS);
                        } else if let Some(short) = normalize_facility_tag(raw_title) {
                            push_unique_tag(&mut tags, short, MAX_TAGS);
                        }
                    }
                }
            }
        }
        for raw_title in &all_titles {
            if let Some(short) = normalize_facility_tag(raw_title) {
                push_unique_tag(&mut tags, short, MAX_TAGS);
            }
        }
        for pop_key in ["topPopularFacility", "allPopularFacility"] {
            if let Some(arr) = fi.get(pop_key).and_then(|a| a.as_array()) {
                for item in arr {
                    let t = json_get_val(item, "title");
                    if let Some(short) = normalize_facility_tag(&t) {
                        push_unique_tag(&mut tags, short, MAX_TAGS);
                    }
                }
            }
        }
    }

    // 3. Fallback imageBrowserModel facilityTags (H5)
    if let Some(arr) = room
        .get("roomPhotoBrowseModel")
        .and_then(|m| m.get("imageBrowserModel"))
        .and_then(|b| b.get("facilityTags"))
        .and_then(|a| a.as_array())
    {
        for item in arr {
            let t = json_val_str(item);
            if t.contains('景') {
                push_unique_tag(&mut tags, &t, MAX_TAGS);
            } else if let Some(short) = normalize_facility_tag(&t) {
                push_unique_tag(&mut tags, short, MAX_TAGS);
            }
        }
    }

    // Fallback: if neither scenery nor standout facilities exist, surface smoke badge if present.
    if tags.is_empty() {
        let smoke = json_nested_val(room, "smokeInfo", "title");
        push_unique_tag(&mut tags, &smoke, MAX_TAGS);
    }

    tags
}

fn read_physical_rooms(data: &Value, include_images: bool) -> HashMap<String, PhysicRoomMeta> {
    let mut map = HashMap::new();
    let Some(phys) = data.get("physicRoomMap").and_then(|v| v.as_object()) else {
        return map;
    };
    for (k, val) in phys {
        let mut id = json_get_val(val, "id");
        if id.is_empty() {
            id = k.clone();
        }
        let meta = PhysicRoomMeta {
            name: json_get_val(val, "name"),
            images: if include_images {
                get_room_image_urls(val)
            } else {
                Vec::new()
            },
            bed: json_nested_val(val, "bedInfo", "title"),
            area: normalize_area(json_nested_val(val, "areaInfo", "title")),
            floor: json_nested_val(val, "floorInfo", "title"),
            window: json_nested_val(val, "windowInfo", "title"),
            smoke: json_nested_val(val, "smokeInfo", "title"),
            live: json_nested_val(val, "liveInfo", "title"),
            feature_tags: extract_physic_feature_tags(val),
        };
        if !id.is_empty() {
            map.insert(id, meta.clone());
        }
        if !k.is_empty() {
            map.entry(k.clone()).or_insert(meta);
        }
    }
    map
}

fn build_full_image_url(raw: &str) -> String {
    let Ok(uri) = url::Url::parse(raw) else {
        return raw.to_string();
    };
    let path = uri.path();
    let last_slash = path.rfind('/');
    let mut file_name = last_slash.map(|i| &path[i + 1..]).unwrap_or(path);
    if let Some(ext) = file_name.rfind('.') {
        file_name = &file_name[..ext];
    }
    if let Some(variant) = file_name.find('_') {
        file_name = &file_name[..variant];
    }
    if file_name.is_empty() {
        return raw.to_string();
    }
    let dir = last_slash.map(|i| &path[..=i]).unwrap_or("/");
    let port_part = uri.port().map(|p| format!(":{p}")).unwrap_or_default();
    let host = uri.host_str().unwrap_or("");
    format!("{}://{host}{port_part}{dir}{file_name}_W_1280_0.jpg", uri.scheme())
}

fn push_room_url(urls: &mut Vec<String>, raw: &str) {
    let t = raw.trim();
    if t.is_empty() || urls.len() >= 6 {
        return;
    }
    let full = build_full_image_url(t);
    if !full.is_empty() && !urls.contains(&full) {
        urls.push(full);
    }
}

fn get_room_image_urls(room: &Value) -> Vec<String> {
    let mut urls = Vec::new();

    if let Some(items) = room
        .get("roomPhotoBrowseModel")
        .and_then(|m| m.get("imageItemList"))
        .and_then(|a| a.as_array())
    {
        for item in items {
            let mut u = json_get_val(item, "originalImageUrl");
            if u.is_empty() {
                u = json_get_val(item, "imageUrl");
            }
            push_room_url(&mut urls, &u);
            if urls.len() >= 6 {
                return urls;
            }
        }
    }

    if urls.is_empty() {
        if let Some(arr) = room.get("largePictureInfo").and_then(|a| a.as_array()) {
            for p in arr {
                push_room_url(&mut urls, &json_get_val(p, "url"));
            }
        }
    }
    if urls.is_empty() {
        if let Some(arr) = room.get("pictureInfo").and_then(|a| a.as_array()) {
            for p in arr {
                push_room_url(&mut urls, &json_get_val(p, "url"));
            }
        }
    }
    urls
}

const POLICY_KEYWORDS: &[&str] = &[
    "入住", "早餐", "取消", "赠", "安检", "粥", "担保", "押金", "预付", "等待确认", "代理", "特惠",
];

fn add_detail(details: &mut Vec<String>, val: String) {
    let t = val.trim();
    if !t.is_empty() && !details.iter().any(|x| x == t) {
        details.push(t.to_string());
    }
}

fn extract_occupancy(room: &Value, pmeta: Option<&PhysicRoomMeta>) -> String {
    let live = json_nested_val(room, "liveInfo", "title");
    if !live.is_empty() {
        return live;
    }
    if let Some(n) = room
        .get("guestCountInfo")
        .and_then(|g| g.get("guestCount"))
        .and_then(|v| v.as_i64())
    {
        if n > 0 {
            return format!("{n}人入住");
        }
    }
    pmeta.map(|p| p.live.clone()).unwrap_or_default()
}

fn build_physic_room_specs(
    room: &Value,
    pmeta: Option<&PhysicRoomMeta>,
    occupancy: &str,
) -> String {
    let mut parts = Vec::with_capacity(5);
    let mut push_part = |s: &str| {
        let t = s.trim();
        if !t.is_empty() && !parts.iter().any(|x| x == t) {
            parts.push(t.to_string());
        }
    };

    if let Some(pm) = pmeta {
        push_part(&pm.bed);
        push_part(&pm.area);
        push_part(&pm.floor);
        push_part(&pm.window);
    }
    let sale_bed = json_nested_val(room, "bedInfo", "title");
    let sale_area = normalize_area(json_nested_val(room, "areaInfo", "title"));
    let sale_floor = json_nested_val(room, "floorInfo", "title");
    let sale_win = json_nested_val(room, "windowInfo", "title");
    push_part(&sale_bed);
    push_part(&sale_area);
    push_part(&sale_floor);
    push_part(&sale_win);
    push_part(occupancy);

    parts.join(" · ")
}

fn collect_feature_tags(room: &Value, pmeta: Option<&PhysicRoomMeta>) -> Vec<String> {
    let mut tags = pmeta.map(|p| p.feature_tags.clone()).unwrap_or_default();
    if let Some(items) = room
        .get("viewInfo")
        .and_then(|v| v.get("viewInfoItems"))
        .and_then(|a| a.as_array())
    {
        for item in items {
            let vd = json_get_val(item, "viewDesc");
            if vd.contains('景') {
                push_unique_tag(&mut tags, &vd, 5);
            }
        }
    }
    tags
}

fn get_room_details(room: &Value, pmeta: Option<&PhysicRoomMeta>, occupancy: &str) -> String {
    let mut details = Vec::new();
    add_detail(&mut details, occupancy.to_string());
    if let Some(pm) = pmeta {
        add_detail(&mut details, pm.bed.clone());
        add_detail(&mut details, pm.area.clone());
        add_detail(&mut details, pm.floor.clone());
        add_detail(&mut details, pm.window.clone());
        if !pm.smoke.is_empty() {
            add_detail(&mut details, pm.smoke.clone());
        }
    }
    add_detail(&mut details, json_nested_val(room, "bedInfo", "title"));
    add_detail(&mut details, normalize_area(json_nested_val(room, "areaInfo", "title")));
    add_detail(&mut details, json_nested_val(room, "windowInfo", "title"));
    add_detail(&mut details, json_nested_val(room, "mealInfo", "title"));
    add_detail(&mut details, json_nested_val(room, "cancelInfo", "title"));
    add_detail(&mut details, json_nested_val(room, "confirmInfo", "title"));

    if let Some(items) = room
        .get("viewInfo")
        .and_then(|v| v.get("viewInfoItems"))
        .and_then(|a| a.as_array())
    {
        for item in items {
            add_detail(&mut details, json_get_val(item, "viewDesc"));
        }
    }
    if let Some(pi) = room.get("paymentInfo") {
        add_detail(&mut details, json_get_val(pi, "paymentTitleNew"));
        add_detail(&mut details, json_get_val(pi, "guaranteeTip"));
    }

    for prop in ["tagInfoList", "serviceTagList"] {
        if let Some(tags) = room.get(prop).and_then(|a| a.as_array()) {
            for tag in tags {
                let title = json_get_val(tag, "tagTitle");
                let desc = json_get_val(tag, "tagDesc");
                if !POLICY_KEYWORDS.iter().any(|k| title.contains(k) || desc.contains(k)) {
                    continue;
                }
                if desc.is_empty() {
                    add_detail(&mut details, title);
                } else {
                    add_detail(&mut details, format!("{title}：{desc}"));
                }
            }
        }
    }
    details.join("  ·  ")
}

// ---------------- Grouped Room Card Model ----------------

#[derive(Clone, Debug)]
pub struct RoomOfferItem {
    pub room: HotelRoom,
    pub key: String,
    pub details: String,
    pub is_watched: bool,
}

#[derive(Clone, Debug)]
pub struct RoomGroupItem {
    pub name: String,
    pub summary: String,
    pub feature_tags: Vec<String>,
    pub price: String,
    pub has_price_range: bool,
    pub is_sold_out: bool,
    pub availability_key: String,
    pub is_availability_watched: bool,
    pub image_urls: Vec<String>,
    pub current_image_idx: usize,
    pub offers: Vec<RoomOfferItem>,
    pub expanded: bool,
}

const OFFER_POLICY_MARKERS: &[&str] = &[
    "在线付", "到店付", "预付", "现付", "担保", "押金", "早餐", "含早", "无早", "不含早",
    "取消", "等待确认", "立即确认", "代理", "特惠", "闪住",
];

fn build_room_specs_summary(offers: &[RoomOfferItem]) -> String {
    let raw = offers
        .iter()
        .map(|o| o.details.as_str())
        .find(|s| !s.trim().is_empty())
        .unwrap_or("");
    if raw.is_empty() {
        return String::new();
    }
    let mut specs = Vec::with_capacity(4);
    for part in raw.split('·').map(|p| p.trim()).filter(|p| !p.is_empty()) {
        if part.contains('：') || part.contains(':') {
            continue;
        }
        if OFFER_POLICY_MARKERS.iter().any(|m| part.contains(m)) {
            continue;
        }
        if !specs.iter().any(|e| e == part) {
            specs.push(part.to_string());
            if specs.len() >= 4 {
                break;
            }
        }
    }
    specs.join(" · ")
}

pub fn group_rooms(
    rooms: &[HotelRoom],
    hotel_id: &str,
    check_in: NaiveDate,
    check_out: NaiveDate,
    watched_keys: &HashSet<String>,
) -> Vec<RoomGroupItem> {
    let cin = check_in.format("%Y-%m-%d").to_string();
    let cout = check_out.format("%Y-%m-%d").to_string();
    let unknown = i18n::get("Price.UnknownRoom");
    let unavailable = i18n::get("Price.PriceUnavailable");

    let mut order: Vec<String> = Vec::new();
    let mut by_name: HashMap<String, Vec<HotelRoom>> = HashMap::new();
    for r in rooms {
        let gname = if r.name.trim().is_empty() {
            unknown.to_string()
        } else {
            r.name.clone()
        };
        if !by_name.contains_key(&gname) {
            order.push(gname.clone());
        }
        by_name.entry(gname).or_default().push(r.clone());
    }

    let mut groups = Vec::with_capacity(order.len());
    for gname in order {
        let raw_list = by_name.remove(&gname).unwrap_or_default();
        let mut offers: Vec<RoomOfferItem> = raw_list
            .into_iter()
            .map(|r| {
                let k = stores::room_key(hotel_id, &cin, &cout, &r.name, &r.details);
                let watched = watched_keys.contains(&k);
                let det = if r.details.trim().is_empty() {
                    unavailable.to_string()
                } else {
                    r.details.clone()
                };
                RoomOfferItem {
                    room: r,
                    key: k,
                    details: det,
                    is_watched: watched,
                }
            })
            .collect();

        offers.sort_by(|a, b| {
            let sa = if a.room.is_sold_out { 1 } else { 0 };
            let sb = if b.room.is_sold_out { 1 } else { 0 };
            match sa.cmp(&sb) {
                Ordering::Equal => {
                    let pa = stores::parse_price(&a.room.price);
                    let pb = stores::parse_price(&b.room.price);
                    let pa = if pa > 0.0 { pa } else { f64::MAX };
                    let pb = if pb > 0.0 { pb } else { f64::MAX };
                    pa.partial_cmp(&pb).unwrap_or(Ordering::Equal)
                }
                other => other,
            }
        });

        let is_sold_out = offers.iter().all(|o| o.room.is_sold_out);
        let summary = offers
            .iter()
            .map(|o| o.room.room_specs.trim())
            .find(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| build_room_specs_summary(&offers));
        let mut feature_tags: Vec<String> = Vec::new();
        for o in &offers {
            for t in &o.room.feature_tags {
                push_unique_tag(&mut feature_tags, t, 5);
            }
        }
        let price = offers
            .iter()
            .filter(|o| !o.room.is_sold_out && !o.room.price.trim().is_empty() && o.room.price != unavailable)
            .map(|o| o.room.price.clone())
            .next()
            .or_else(|| {
                offers
                    .iter()
                    .filter(|o| !o.room.price.trim().is_empty() && o.room.price != unavailable)
                    .map(|o| o.room.price.clone())
                    .next()
            })
            .unwrap_or_default();

        let has_price_range = {
            let mut first: Option<f64> = None;
            let mut range = false;
            for o in offers.iter().filter(|o| is_sold_out || !o.room.is_sold_out) {
                let p = stores::parse_price(&o.room.price);
                if p <= 0.0 {
                    continue;
                }
                match first {
                    None => first = Some(p),
                    Some(f) if (p - f).abs() >= 0.01 => {
                        range = true;
                        break;
                    }
                    _ => {}
                }
            }
            range
        };

        let mut images = Vec::new();
        for o in &offers {
            for u in &o.room.image_urls {
                if !u.trim().is_empty() && !images.contains(u) {
                    images.push(u.clone());
                }
            }
            if !o.room.image_url.trim().is_empty() && !images.contains(&o.room.image_url) {
                images.push(o.room.image_url.clone());
            }
        }

        let availability_key = stores::availability_room_key(hotel_id, &cin, &cout, &gname);
        let is_availability_watched = watched_keys.contains(&availability_key);
        groups.push(RoomGroupItem {
            name: gname,
            summary,
            feature_tags,
            price,
            has_price_range,
            is_sold_out,
            availability_key,
            is_availability_watched,
            image_urls: images,
            current_image_idx: 0,
            offers,
            expanded: false,
        });
    }

    groups.sort_by_key(|g| if g.is_sold_out { 1 } else { 0 });
    groups
}
