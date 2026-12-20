//! 其它零散接口：倒计时、学期、主页布局、技术支持页、天气、
//! 客户端下载、每日推送、备份、作业附件。
//!
//! 契约见 `docs/api-contract.md` §3.4 / §3.5 / §3.17 / §3.18 / §3.20 /
//! §3.22 / §3.25。

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use axum::extract::{FromRequest, Multipart, Path as AxPath, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use memo_core::model::{Attachment, HomeBlock, HomeLayout, Memo};
use memo_core::positions;
use memo_core::time;
use serde_json::{json, Value};

use crate::auth::{RequireElecAdmin, RequireLevel, RequireUser};
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::state::SharedState;

// ---------------------------------------------------------------- 倒计时

/// `GET /api/countdown`
///
/// `settings.countdowns` 是**对象** `{enabled, items}`（不是数组）——
/// 这里读成对象，但数组也兼容，别再写错一次。
pub async fn get_countdown(State(state): State<SharedState>) -> ApiResult<Response> {
    let db = read_db(&state);
    let raw = db.settings.countdowns.clone();
    let (enabled, items) = match raw.as_ref().and_then(|v| v.as_object()) {
        Some(o) => (
            truthy(o.get("enabled")),
            o.get("items")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default(),
        ),
        None => (
            false,
            raw.as_ref()
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default(),
        ),
    };
    let today = time::today_ymd();
    let items: Vec<Value> = items
        .iter()
        .map(|it| {
            let label = it
                .get("label")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let date = it
                .get("date")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            // 日期不合法时给 null（前端显示"--"），别给个假数字
            let days_left = time::diff_days(&date, &today)
                .map(Value::from)
                .unwrap_or(Value::Null);
            json!({ "label": label, "date": date, "daysLeft": days_left })
        })
        .collect();
    Ok(Json(json!({ "enabled": enabled, "items": items, "today": today })).into_response())
}

/// `PUT /api/countdown`
pub async fn set_countdown(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let enabled = truthy(body.get("enabled"));
    let raw_items = body
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut clean: Vec<Value> = Vec::new();
    for it in &raw_items {
        let label: String = it
            .get("label")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .chars()
            .take(30)
            .collect();
        let date = it
            .get("date")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        // 没写标签或日期不合法的一律丢掉（不报错，前端可能先存半条）
        if !label.is_empty() && is_ymd(&date) {
            clean.push(json!({ "label": label, "date": date }));
        }
    }
    if clean.len() > 10 {
        return Err(ApiError::bad_request("倒计时最多 10 个"));
    }
    let cfg = json!({ "enabled": enabled, "items": clean });
    mutate_db(&state, |db| {
        db.settings.countdowns = Some(cfg.clone());
    })?;
    log(
        &state,
        &me.username,
        "set_countdown",
        "",
        &format!("enabled={enabled}, n={}", clean.len()),
    );
    broadcast(&state, "countdown");
    Ok(Json(json!({ "ok": true })).into_response())
}

// ---------------------------------------------------------------- 学期

/// `GET /api/term`
pub async fn get_term(State(state): State<SharedState>) -> ApiResult<Response> {
    let db = read_db(&state);
    Ok(Json(json!({
        "academicYear": db.settings.academic_year.clone().unwrap_or_default(),
        "termStart": db.settings.term_start.clone().unwrap_or_default(),
        "termEnd": db.settings.term_end.clone().unwrap_or_default(),
    }))
    .into_response())
}

/// `PUT /api/term`
pub async fn set_term(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let academic_year = str_field(&body, "academicYear");
    let term_start = str_field(&body, "termStart");
    let term_end = str_field(&body, "termEnd");
    if !term_start.is_empty() && !is_ymd(&term_start) {
        return Err(ApiError::bad_request("开学日格式错误"));
    }
    if !term_end.is_empty() && !is_ymd(&term_end) {
        return Err(ApiError::bad_request("学年最后一天格式错误"));
    }
    if !term_start.is_empty() && !term_end.is_empty() && term_end < term_start {
        return Err(ApiError::bad_request("学年最后一天不能早于开学日"));
    }
    mutate_db(&state, |db| {
        db.settings.academic_year = Some(academic_year.clone());
        db.settings.term_start = Some(term_start.clone());
        db.settings.term_end = Some(term_end.clone());
    })?;
    log(
        &state,
        &me.username,
        "set_term",
        "",
        &format!("{academic_year} {term_start}~{term_end}"),
    );
    Ok(Json(json!({ "ok": true })).into_response())
}

// ---------------------------------------------------------------- 主页布局

/// `GET /api/home-layout`
pub async fn get_home_layout(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let db = read_db(&state);
    let (blocks, updated_at, updated_by) = match db.settings.home_layout.as_ref() {
        Some(l) => (
            l.blocks
                .iter()
                .map(|b| serde_json::to_value(b).unwrap_or(Value::Null))
                .collect::<Vec<Value>>(),
            l.updated_at.clone(),
            l.updated_by.clone(),
        ),
        None => (
            memo_core::maintenance::default_home_blocks()
                .iter()
                .map(|b| serde_json::to_value(b).unwrap_or(Value::Null))
                .collect::<Vec<Value>>(),
            String::new(),
            String::new(),
        ),
    };
    // canEdit 只是"要不要显示编辑按钮"，真正的权限在 PUT 上再判一次
    let can_edit = memo_core::auth::has_position(&user, "电教委员");
    let class_title = db
        .settings
        .extra
        .get("classTitle")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    Ok(Json(json!({
        "blocks": blocks,
        "canEdit": can_edit,
        "updatedAt": updated_at,
        "updatedBy": updated_by,
        "classTitle": class_title,
    }))
    .into_response())
}

/// `PUT /api/home-layout`
///
/// 校验一律 400 报错，不做"悄悄修正"：前端把用户排好的东西发上来，
/// 服务器偷偷去重/丢块，用户会以为存成功了，刷新一看少了一块，很难查。
pub async fn set_home_layout(
    State(state): State<SharedState>,
    RequireElecAdmin(_, me): RequireElecAdmin,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let raw = body
        .get("blocks")
        .and_then(|v| v.as_array())
        .cloned()
        .ok_or_else(|| ApiError::bad_request("参数不对"))?;
    if raw.len() > 40 {
        return Err(ApiError::bad_request("内容块最多 40 个"));
    }
    let blocks = parse_home_blocks(&raw)?;

    let updated_at = time::now_str();
    let updated_by = me.display_name.clone();
    let saved = blocks.clone();
    // 班级标题（侧边栏大标题）：随布局一起保存，空串表示用默认文案
    let class_title = body
        .get("classTitle")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    mutate_db(&state, |db| {
        db.settings.home_layout = Some(HomeLayout {
            blocks: saved.clone(),
            updated_at: updated_at.clone(),
            updated_by: updated_by.clone(),
            extra: Default::default(),
        });
        match &class_title {
            Some(t) => {
                db.settings.extra.insert("classTitle".to_string(), Value::String(t.clone()));
            }
            None => {
                db.settings.extra.remove("classTitle");
            }
        }
    })?;
    log(
        &state,
        &me.username,
        "set_home_layout",
        "",
        &format!("共 {} 个块", blocks.len()),
    );
    // 主页是所有人都会看的，改完让大家的页面自己刷新
    broadcast(&state, "home-layout");
    Ok(Json(json!({
        "ok": true,
        "blocks": blocks,
        "updatedAt": updated_at,
        "updatedBy": updated_by,
        "classTitle": class_title.unwrap_or_default(),
    }))
    .into_response())
}

/// 校验并整理主页内容块
fn parse_home_blocks(raw: &[Value]) -> ApiResult<Vec<HomeBlock>> {
    let mut blocks: Vec<HomeBlock> = Vec::with_capacity(raw.len());
    let mut used_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut used_keys: std::collections::HashSet<String> = std::collections::HashSet::new();

    for (i, b) in raw.iter().enumerate() {
        let kind = b
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if !["builtin", "text", "link"].contains(&kind.as_str()) {
            return Err(ApiError::bad_request(format!(
                "第 {} 个内容块的类型不对",
                i + 1
            )));
        }
        // id 由前端生成（拖动排序靠它认块）。没给或撞了才补一个 ——
        // 补 id 不会丢内容，所以这里不报错，免得因为一个 id 让用户白排一遍
        let mut id: String = b
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .chars()
            .take(32)
            .collect();
        if id.is_empty() || used_ids.contains(&id) {
            id = format!("b{}", i + 1);
            let mut n = 1;
            while used_ids.contains(&id) {
                n += 1;
                id = format!("b{}-{n}", i + 1);
            }
        }
        used_ids.insert(id.clone());

        let mut block = HomeBlock {
            id,
            kind: kind.clone(),
            hidden: truthy(b.get("hidden")),
            key: None,
            title: None,
            text: None,
            url: None,
            desc: None,
            extra: Default::default(),
        };
        match kind.as_str() {
            "builtin" => {
                let key = b
                    .get("key")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if !memo_core::maintenance::HOME_BUILTIN_KEYS.contains(&key.as_str()) {
                    return Err(ApiError::bad_request(format!(
                        "内置板块「{key}」不在允许列表里"
                    )));
                }
                if used_keys.contains(&key) {
                    return Err(ApiError::bad_request(format!("内置板块「{key}」重复了")));
                }
                used_keys.insert(key.clone());
                block.key = Some(key);
            }
            "text" => {
                block.title = Some(take_str(b.get("title"), 30, true));
                block.text = Some(take_str(b.get("text"), 500, false));
            }
            _ => {
                let url = b
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                // 只收 http/https：前端拿它当链接渲染，javascript:/data: 这类必须挡在入口
                let lower = url.to_ascii_lowercase();
                if !lower.starts_with("http://") && !lower.starts_with("https://") {
                    return Err(ApiError::bad_request(
                        "链接地址必须以 http:// 或 https:// 开头",
                    ));
                }
                block.title = Some(take_str(b.get("title"), 30, true));
                block.url = Some(url.chars().take(500).collect());
                block.desc = Some(take_str(b.get("desc"), 200, false));
            }
        }
        blocks.push(block);
    }
    Ok(blocks)
}

// ---------------------------------------------------------------- 天气

/// 天气默认城市（本平台用上海市校历）
const WEATHER_DEFAULT_CITY: &str = "上海";
const WEATHER_DEFAULT_LAT: f64 = 31.2205;
const WEATHER_DEFAULT_LON: f64 = 121.4245;
/// 正常缓存 10 分钟
const WEATHER_TTL: i64 = 10 * 60 * 1000;
/// 外网挂了最多回退 6 小时前的数据
const WEATHER_STALE_MAX: i64 = 6 * 60 * 60 * 1000;

/// 天气设置
#[derive(Debug, Clone)]
struct WeatherSettings {
    city: String,
    lat: f64,
    lon: f64,
    enabled: bool,
}

/// 天气缓存（进程内，全班共用一份）
struct WeatherCache {
    at: i64,
    city: String,
    payload: Option<Value>,
}

static WEATHER_CACHE: once_cell::sync::Lazy<parking_lot::Mutex<WeatherCache>> =
    once_cell::sync::Lazy::new(|| {
        parking_lot::Mutex::new(WeatherCache {
            at: 0,
            city: String::new(),
            payload: None,
        })
    });

/// 读天气设置（坐标越界就回落默认）
fn weather_settings_of(state: &SharedState) -> WeatherSettings {
    let db = read_db(&state);
    let raw = db
        .settings
        .weather
        .as_ref()
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();
    let city: String = raw
        .get("city")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .chars()
        .take(20)
        .collect();
    let city = if city.is_empty() {
        WEATHER_DEFAULT_CITY.to_string()
    } else {
        city
    };
    let lat = num_of(raw.get("lat"))
        .filter(|v| (-90.0..=90.0).contains(v))
        .unwrap_or(WEATHER_DEFAULT_LAT);
    let lon = num_of(raw.get("lon"))
        .filter(|v| (-180.0..=180.0).contains(v))
        .unwrap_or(WEATHER_DEFAULT_LON);
    // 默认开：只有显式写成 false 才关
    let enabled = raw
        .get("enabled")
        .map(|v| v != &Value::Bool(false))
        .unwrap_or(true);
    WeatherSettings {
        city,
        lat,
        lon,
        enabled,
    }
}

/// `GET /api/weather`
///
/// **恒返回 200**：天气失败用 `ok:false` + `error` 表达，
/// 不走 HTTP 错误码 —— 首页那块天气不该因为外网抽风就报错。
pub async fn weather(
    State(state): State<SharedState>,
    RequireUser(_): RequireUser,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let s = weather_settings_of(&state);
    if !s.enabled {
        return Ok(Json(json!({
            "ok": false,
            "error": "天气功能已关闭",
            "city": s.city,
            "lat": s.lat,
            "lon": s.lon,
        }))
        .into_response());
    }
    let force = q.get("refresh").map(|v| v == "1").unwrap_or(false);
    match load_weather(&state, &s, force).await {
        Ok((payload, cached)) => {
            Ok(Json(weather_body(&s, &payload, cached, false)).into_response())
        }
        Err(msg) => {
            // 外网抽风时宁可给一份旧数据，也别让首页空一块
            let cache = WEATHER_CACHE.lock();
            if let Some(p) = cache.payload.as_ref() {
                if time::now_ms() - cache.at < WEATHER_STALE_MAX {
                    let city = if cache.city.is_empty() {
                        s.city.clone()
                    } else {
                        cache.city.clone()
                    };
                    let mut body = weather_body(&s, p, true, true);
                    if let Some(map) = body.as_object_mut() {
                        map.insert("city".into(), json!(city));
                    }
                    return Ok(Json(body).into_response());
                }
            }
            drop(cache);
            Ok(Json(json!({
                "ok": false,
                "error": format!("天气获取失败：{msg}"),
                "city": s.city,
                "lat": s.lat,
                "lon": s.lon,
            }))
            .into_response())
        }
    }
}

/// 天气响应体（键的顺序跟旧版一致：ok → city/lat/lon → 载荷 → cached/stale）
fn weather_body(s: &WeatherSettings, payload: &Value, cached: bool, stale: bool) -> Value {
    let mut body = json!({ "ok": true, "city": s.city, "lat": s.lat, "lon": s.lon });
    if let (Some(dst), Some(src)) = (body.as_object_mut(), payload.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    if let Some(map) = body.as_object_mut() {
        map.insert("cached".into(), json!(cached));
        map.insert("stale".into(), json!(stale));
    }
    body
}

/// `GET /api/weather/settings`
pub async fn weather_settings(
    State(state): State<SharedState>,
    RequireUser(_): RequireUser,
) -> ApiResult<Response> {
    let s = weather_settings_of(&state);
    Ok(Json(json!({
        "ok": true,
        "settings": { "city": s.city, "lat": s.lat, "lon": s.lon, "enabled": s.enabled },
    }))
    .into_response())
}

/// `PUT /api/weather/settings`
///
/// 只传 city 时服务端自己查坐标；查不到就保留旧坐标只改名字，
/// 避免"改个错别字把定位也弄丢"。
pub async fn set_weather_settings(
    State(state): State<SharedState>,
    RequireElecAdmin(_, me): RequireElecAdmin,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let mut next = weather_settings_of(&state);
    if let Some(v) = body.get("enabled") {
        next.enabled = truthy(Some(v));
    }
    if let Some(v) = body.get("city").and_then(|v| v.as_str()) {
        let city: String = v.trim().chars().take(20).collect();
        if city.is_empty() {
            return Err(ApiError::bad_request("城市名不能为空"));
        }
        let lat = num_of(body.get("lat"));
        let lon = num_of(body.get("lon"));
        match (lat, lon) {
            (Some(la), Some(lo))
                if (-90.0..=90.0).contains(&la) && (-180.0..=180.0).contains(&lo) =>
            {
                next.city = city;
                next.lat = la;
                next.lon = lo;
            }
            _ => match geocode_city(&state, &city).await {
                Ok((la, lo)) => {
                    next.city = city;
                    next.lat = la;
                    next.lon = lo;
                }
                Err(_) => {
                    next.city = city; // 保留旧坐标，至少名字先改过来
                }
            },
        }
    }

    let saved = json!({
        "city": next.city,
        "lat": next.lat,
        "lon": next.lon,
        "enabled": next.enabled,
    });
    mutate_db(&state, |db| {
        db.settings.weather = Some(saved.clone());
    })?;
    // 改完立刻失效，别让旧城市的数据再被端上来
    clear_weather_cache();
    log(
        &state,
        &me.username,
        "set_weather",
        &next.city,
        if next.enabled { "开启" } else { "关闭" },
    );
    Ok(Json(json!({ "ok": true, "settings": saved })).into_response())
}

/// 带缓存的天气读取（10 分钟内复用；`force` 强制刷新）
///
/// 返回 `(载荷, 是否命中缓存)` —— 命中时要告诉前端 `cached: true`。
async fn load_weather(
    state: &SharedState,
    s: &WeatherSettings,
    force: bool,
) -> Result<(Value, bool), String> {
    {
        let cache = WEATHER_CACHE.lock();
        if !force {
            if let Some(p) = cache.payload.as_ref() {
                if time::now_ms() - cache.at < WEATHER_TTL && cache.city == s.city {
                    return Ok((p.clone(), true));
                }
            }
        }
    }
    let payload = fetch_weather(state, s).await?;
    {
        let mut cache = WEATHER_CACHE.lock();
        cache.at = time::now_ms();
        cache.city = s.city.clone();
        cache.payload = Some(payload.clone());
    }
    Ok((payload, false))
}

/// 清空天气缓存（改城市后调用）
fn clear_weather_cache() {
    let mut cache = WEATHER_CACHE.lock();
    cache.at = 0;
    cache.city.clear();
    cache.payload = None;
}

/// 拉一份天气并整理成前端要的形状
async fn fetch_weather(state: &SharedState, s: &WeatherSettings) -> Result<Value, String> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast\
?latitude={lat}&longitude={lon}\
&current=temperature_2m,relative_humidity_2m,apparent_temperature,precipitation,weather_code,wind_speed_10m,wind_direction_10m\
&hourly=temperature_2m,weather_code,precipitation_probability\
&daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,precipitation_probability_max\
&timezone=Asia/Shanghai&forecast_days=7",
        lat = s.lat,
        lon = s.lon
    );
    // 12 秒不是随手写的：冷启动（首次 DNS + TLS）一次要 4~5 秒
    let resp = state
        .http
        .get(&url)
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let raw: Value = resp.json().await.map_err(|e| e.to_string())?;
    Ok(shape_weather(&raw))
}

/// 城市名 → 坐标
async fn geocode_city(state: &SharedState, city: &str) -> Result<(f64, f64), String> {
    let encoded =
        percent_encoding::utf8_percent_encode(city, percent_encoding::NON_ALPHANUMERIC).to_string();
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?count=1&language=zh&format=json&name={encoded}"
    );
    let resp = state
        .http
        .get(&url)
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let raw: Value = resp.json().await.map_err(|e| e.to_string())?;
    let hit = raw
        .get("results")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .ok_or("没找到这个城市")?;
    let lat = hit
        .get("latitude")
        .and_then(|v| v.as_f64())
        .ok_or("没找到这个城市")?;
    let lon = hit
        .get("longitude")
        .and_then(|v| v.as_f64())
        .ok_or("没找到这个城市")?;
    Ok((lat, lon))
}

/// 把 Open-Meteo 的原始响应整理成前端要的形状
///
/// 所有时间都是**北京时间**（接口按 timezone 参数直接给本地时间串），
/// 服务端和浏览器都不再做时区换算 —— 这个班只在一个时区。
fn shape_weather(j: &Value) -> Value {
    let cur = j.get("current").cloned().unwrap_or(Value::Null);
    let daily = j.get("daily").cloned().unwrap_or(Value::Null);
    let hourly = j.get("hourly").cloned().unwrap_or(Value::Null);

    let d_time = arr_of(&daily, "time");
    let d_code = arr_of(&daily, "weather_code");
    let d_min = arr_of(&daily, "temperature_2m_min");
    let d_max = arr_of(&daily, "temperature_2m_max");
    let d_pop = arr_of(&daily, "precipitation_probability_max");
    let d_sunrise = arr_of(&daily, "sunrise");
    let d_sunset = arr_of(&daily, "sunset");

    let day_at = |i: usize| -> Value {
        let date = d_time
            .get(i)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let code = d_code.get(i).and_then(|v| v.as_i64());
        json!({
            "date": date,
            "min": r0(d_min.get(i).and_then(|v| v.as_f64())),
            "max": r0(d_max.get(i).and_then(|v| v.as_f64())),
            "code": code,
            "text": wmo_text(code),
            "icon": wmo_icon(code),
            "precipProb": r0(d_pop.get(i).and_then(|v| v.as_f64())),
            "sunrise": hhmm(d_sunrise.get(i)),
            "sunset": hhmm(d_sunset.get(i)),
        })
    };

    // 星期：第 0 天是"今天"，第 1 天是"明天"，其余按日历算
    const WEEK: [&str; 7] = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
    let days: Vec<Value> = d_time
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let mut row = day_at(i);
            let weekday = if i == 0 {
                "今天".to_string()
            } else if i == 1 {
                "明天".to_string()
            } else {
                let date = d_time.get(i).and_then(|v| v.as_str()).unwrap_or("");
                match time::parse_ymd(date) {
                    // iso_weekday：周一=1 … 周日=7；WEEK 是"周日开头"，所以取模
                    Some(d) => WEEK[(time::iso_weekday(d) % 7) as usize].to_string(),
                    None => String::new(),
                }
            };
            if let Some(map) = row.as_object_mut() {
                map.insert("weekday".into(), json!(weekday));
            }
            row
        })
        .collect();

    // 逐小时只给"从当前整点起的 24 小时"
    let h_time = arr_of(&hourly, "time");
    let h_temp = arr_of(&hourly, "temperature_2m");
    let h_code = arr_of(&hourly, "weather_code");
    let h_pop = arr_of(&hourly, "precipitation_probability");
    let cur_time = cur.get("time").and_then(|v| v.as_str()).unwrap_or("");
    let now_key = &cur_time[..cur_time.len().min(13)];
    let start = h_time
        .iter()
        .position(|t| t.as_str().unwrap_or("").get(..13).unwrap_or("") >= now_key)
        .unwrap_or(0);
    let hourly: Vec<Value> = h_time
        .iter()
        .skip(start)
        .take(24)
        .enumerate()
        .map(|(k, t)| {
            let i = start + k;
            let at = t.as_str().unwrap_or("");
            let code = h_code.get(i).and_then(|v| v.as_i64());
            json!({
                "time": at.get(11..16).unwrap_or("").to_string(),
                "at": at,
                "temp": r0(h_temp.get(i).and_then(|v| v.as_f64())),
                "code": code,
                "text": wmo_text(code),
                "icon": wmo_icon(code),
                "precipProb": r0(h_pop.get(i).and_then(|v| v.as_f64())),
            })
        })
        .collect();

    let cur_code = cur.get("weather_code").and_then(|v| v.as_i64());
    json!({
        "updatedAt": time::now_str(),
        "current": {
            "time": cur_time,
            "temp": r0(cur.get("temperature_2m").and_then(|v| v.as_f64())),
            "feels": r0(cur.get("apparent_temperature").and_then(|v| v.as_f64())),
            "code": cur_code,
            "text": wmo_text(cur_code),
            "icon": wmo_icon(cur_code),
            "humidity": r0(cur.get("relative_humidity_2m").and_then(|v| v.as_f64())),
            "windSpeed": r1(cur.get("wind_speed_10m").and_then(|v| v.as_f64())),
            "windDir": wind_dir_text(cur.get("wind_direction_10m").and_then(|v| v.as_f64())),
            "precip": r1(cur.get("precipitation").and_then(|v| v.as_f64())),
        },
        "today": day_at(0),
        "days": days,
        "hourly": hourly,
    })
}

/// WMO 天气码 → 中文
fn wmo_text(code: Option<i64>) -> &'static str {
    match code {
        Some(0) => "晴",
        Some(1) => "晴间多云",
        Some(2) => "多云",
        Some(3) => "阴",
        Some(45) => "雾",
        Some(48) => "雾凇",
        Some(51) => "毛毛雨",
        Some(53) => "小雨",
        Some(55) => "中雨",
        Some(56) => "冻雨",
        Some(57) => "冻雨",
        Some(61) => "小雨",
        Some(63) => "中雨",
        Some(65) => "大雨",
        Some(66) => "冻雨",
        Some(67) => "冻雨",
        Some(71) => "小雪",
        Some(73) => "中雪",
        Some(75) => "大雪",
        Some(77) => "雪粒",
        Some(80) => "阵雨",
        Some(81) => "强阵雨",
        Some(82) => "暴雨",
        Some(85) => "阵雪",
        Some(86) => "强阵雪",
        Some(95) => "雷阵雨",
        Some(96) => "雷阵雨伴冰雹",
        Some(99) => "雷阵雨伴冰雹",
        _ => "未知",
    }
}

/// WMO 天气码 → 图标
fn wmo_icon(code: Option<i64>) -> &'static str {
    match code {
        Some(0) => "☀️",
        Some(1) => "🌤️",
        Some(2) => "⛅",
        Some(3) => "☁️",
        Some(45) => "🌫️",
        Some(48) => "🌫️",
        Some(51) => "🌦️",
        Some(53) => "🌦️",
        Some(55) => "🌧️",
        Some(56) => "🌧️",
        Some(57) => "🌧️",
        Some(61) => "🌧️",
        Some(63) => "🌧️",
        Some(65) => "🌧️",
        Some(66) => "🌧️",
        Some(67) => "🌧️",
        Some(71) => "🌨️",
        Some(73) => "🌨️",
        Some(75) => "❄️",
        Some(77) => "❄️",
        Some(80) => "🌦️",
        Some(81) => "🌧️",
        Some(82) => "⛈️",
        Some(85) => "🌨️",
        Some(86) => "❄️",
        Some(95) => "⛈️",
        Some(96) => "⛈️",
        Some(99) => "⛈️",
        _ => "🌡️",
    }
}

/// 风向（度数 → 中文）
fn wind_dir_text(deg: Option<f64>) -> &'static str {
    const DIRS: [&str; 8] = ["北", "东北", "东", "东南", "南", "西南", "西", "西北"];
    let Some(d) = deg else { return "" };
    if !d.is_finite() {
        return "";
    }
    let idx = ((((d % 360.0) + 360.0) % 360.0) / 45.0).round() as i64 % 8;
    DIRS[idx as usize]
}

/// 保留 1 位小数
fn r1(v: Option<f64>) -> Value {
    match v {
        Some(n) if n.is_finite() => json!((n * 10.0).round() / 10.0),
        _ => Value::Null,
    }
}

/// 取整
fn r0(v: Option<f64>) -> Value {
    match v {
        Some(n) if n.is_finite() => json!(n.round()),
        _ => Value::Null,
    }
}

/// 取数组里某一项
fn arr_of(v: &Value, key: &str) -> Vec<Value> {
    v.get(key)
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default()
}

/// `2026-01-02T03:04` → `03:04`
fn hhmm(v: Option<&Value>) -> String {
    let s = v.and_then(|x| x.as_str()).unwrap_or("");
    if s.len() < 16 {
        return String::new();
    }
    s[11..16].to_string()
}

// ---------------------------------------------------------------- 客户端下载

/// 客户端下载配置的字段与长度上限
const DL_FIELDS: [(&str, usize); 13] = [
    ("version", 32),
    ("date", 10),
    ("installerUrl", 500),
    ("installerSize", 24),
    ("installerCode", 32),
    // 安装包 SHA-256（64 位小写 hex）。桌面端 / 安卓端下载后必须与它一致才允许安装；
    // 为空表示服务端没下发校验值，客户端会拒绝自动更新（fail-closed）。
    ("installerSha256", 64),
    ("portableUrl", 500),
    ("portableSize", 24),
    ("portableCode", 32),
    ("portableSha256", 64),
    ("notes", 1000),
    ("updatedAt", 40),
    ("updatedBy", 40),
];

/// 客户端可写字段数（DL_FIELDS 末尾的 updatedAt / updatedBy 由服务端生成）
const DL_WRITABLE: usize = DL_FIELDS.len() - 2;

/// 校验一个 SHA-256 字段：空串放行（表示不下发校验值），否则必须是 64 位 hex。
fn ok_sha256(s: &str) -> bool {
    s.is_empty()
        || (s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()))
}

/// 客户端下载信息里的校验值。
///
/// 管理员没填时由服务端按「实际下发的那个文件」现算 —— 客户端拿到的哈希永远与它
/// 下载到的字节一致，不依赖人工填写；文件不在 `dist/downloads/` 下就留空，
/// 客户端会据此拒绝自动更新（fail-closed）。
fn resolve_sha256(public_dir: &std::path::Path, raw_url: &str, configured: &str) -> String {
    let configured = configured.trim().to_ascii_lowercase();
    if !configured.is_empty() {
        return configured;
    }
    let name = raw_url
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("");
    // 只认纯文件名：挡掉目录穿越与绝对路径
    if !download_filename(name) {
        return String::new();
    }
    let path = public_dir.join("downloads").join(name);
    let Ok(meta) = std::fs::metadata(&path) else {
        return String::new();
    };
    if !meta.is_file() {
        return String::new();
    }
    let mtime = meta.modified().ok();

    // 部署目录之间可能同名，秒级时间戳也无法区分短时间内替换的同大小包。
    type DownloadCache = HashMap<std::path::PathBuf, (u64, std::time::SystemTime, String)>;
    static CACHE: once_cell::sync::Lazy<parking_lot::Mutex<DownloadCache>> =
        once_cell::sync::Lazy::new(|| parking_lot::Mutex::new(HashMap::new()));
    if let Some(hit) = CACHE.lock().get(&path) {
        if hit.0 == meta.len() && Some(hit.1) == mtime {
            return hit.2.clone();
        }
    }
    let Ok(mut file) = std::fs::File::open(&path) else {
        return String::new();
    };
    let mut hasher = sha2::Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match std::io::Read::read(&mut file, &mut buf) {
            Ok(0) => break,
            Ok(n) => {
                use sha2::Digest as _;
                hasher.update(&buf[..n]);
            }
            Err(_) => return String::new(),
        }
    }
    use sha2::Digest as _;
    let hash = hex::encode(hasher.finalize());
    if let Some(modified) = mtime {
        CACHE.lock().insert(path, (meta.len(), modified, hash.clone()));
    }
    hash
}

/// 读客户端下载配置（各字段 trim + 长度截断）
fn download_info(state: &SharedState) -> Value {
    let db = read_db(&state);
    let raw = db
        .settings
        .client_download
        .as_ref()
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();
    let mut out = serde_json::Map::new();
    for (k, n) in DL_FIELDS {
        out.insert(k.to_string(), json!(take_str(raw.get(k), n, true)));
    }
    drop(db);
    // 校验值：管理员留空时按实际文件现算（见 resolve_sha256）
    let public_dir = state.config.public_dir.clone();
    for (url_key, sha_key) in [
        ("installerUrl", "installerSha256"),
        ("portableUrl", "portableSha256"),
    ] {
        let url = out
            .get(url_key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let configured = out
            .get(sha_key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        out.insert(
            sha_key.to_string(),
            json!(resolve_sha256(&public_dir, &url, &configured)),
        );
    }
    Value::Object(out)
}

/// `GET /api/client-download`
pub async fn get_client_download(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Response> {
    let user = crate::auth::current_user_from_headers(&state, &headers).await;
    let can_edit = user
        .as_ref()
        .map(|u| memo_core::auth::has_position(u, "电教委员"))
        .unwrap_or(false);
    Ok(Json(json!({ "info": download_info(&state), "canEdit": can_edit })).into_response())
}

/// `PUT /api/client-download`
pub async fn set_client_download(
    State(state): State<SharedState>,
    RequireElecAdmin(_, me): RequireElecAdmin,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    // 前端可能发 {info:{...}}，也可能直接发 {...}
    let b = body
        .get("info")
        .cloned()
        .filter(|v| v.is_object())
        .unwrap_or_else(|| body.clone());

    let mut next = serde_json::Map::new();
    for (k, n) in DL_FIELDS.iter().take(DL_WRITABLE) {
        next.insert(k.to_string(), json!(take_str(b.get(k), *n, true)));
    }
    next.insert(
        "updatedAt".into(),
        json!(time::iso_utc_from_ms(time::now_ms())),
    );
    next.insert("updatedBy".into(), json!(me.username.clone()));

    let date = next
        .get("date")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if !date.is_empty() && !is_ymd(&date) {
        return Err(ApiError::bad_request("发布日期格式应为 2026-09-18 这样"));
    }
    let installer = next
        .get("installerUrl")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if !ok_url(&installer, ".exe") {
        return Err(ApiError::bad_request(
            "安装版链接应为 /downloads/ 下的 .exe 文件或 HTTP(S) 地址",
        ));
    }
    let portable = next
        .get("portableUrl")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if !ok_url(&portable, ".zip") {
        return Err(ApiError::bad_request(
            "免安装版链接应为 /downloads/ 下的 .zip 文件或 HTTP(S) 地址",
        ));
    }
    // 校验值必须是 64 位 hex 或留空；留空时桌面 / 安卓端会拒绝自动更新
    for key in ["installerSha256", "portableSha256"] {
        let v = next
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !ok_sha256(&v) {
            return Err(ApiError::bad_request(
                "SHA-256 校验值应为 64 位十六进制，或留空",
            ));
        }
        next.insert(key.to_string(), json!(v));
    }

    let saved = Value::Object(next);
    mutate_db(&state, |db| {
        db.settings.client_download = Some(saved.clone());
    })?;
    log(
        &state,
        &me.username,
        "set_client_download",
        "",
        &format!(
            "版本={} 日期={}",
            saved
                .get("version")
                .and_then(|v| v.as_str())
                .unwrap_or("未填"),
            saved.get("date").and_then(|v| v.as_str()).unwrap_or("未填")
        ),
    );
    Ok(Json(json!({ "ok": true, "info": download_info(&state) })).into_response())
}

/// `GET /api/client-endpoint`
///
/// 桌面客户端定期问这个接口，发现地址变了就自动切过去。
/// 没显式配置就按当前访问的 Host 推 —— 但 `explicit:false`，
/// 客户端不会擅自改地址。
pub async fn client_endpoint(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Response> {
    let db = read_db(&state);
    let configured = db
        .settings
        .client_endpoint
        .clone()
        .unwrap_or_default()
        .trim()
        .to_string();
    let explicit = configured.to_ascii_lowercase().starts_with("http://")
        || configured.to_ascii_lowercase().starts_with("https://");
    let server_url = if explicit {
        configured.trim_end_matches('/').to_string()
    } else {
        let raw_proto = headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("http")
            .split(',')
            .next()
            .unwrap_or("http")
            .trim()
            .to_ascii_lowercase();
        // 协议也是请求头，同样别照抄
        let proto = if raw_proto == "https" {
            "https"
        } else {
            "http"
        };
        let host = headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .trim()
            .to_string();
        /* Host 头是客户端能随便写的：只放行主机名/IP 真正需要的字符。
         * 不校验的话，一个 `evil.com/#@` 就能拼出误导客户端跳转的地址。 */
        let host_ok = !host.is_empty()
            && host.len() <= 100
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
        if host_ok {
            format!("{proto}://{host}")
        } else {
            // 推不出来就给空串：客户端拿到空值会保持原地址，比给个坏地址安全
            String::new()
        }
    };
    Ok(Json(json!({
        "serverUrl": server_url,
        "explicit": explicit,
        "siteVersion": state.config.version,
        "sessionDays": state.config.session_days,
    }))
    .into_response())
}

/// `GET /downloads/latest.json`
///
/// 兼容旧客户端（1.1.1 及以前读的是这个静态文件）。
/// 这条路由**必须注册在静态资源之前**，否则静态目录里残留的旧
/// latest.json 会先被吐出去，旧客户端永远收不到更新提示。
pub async fn downloads_latest_json(State(state): State<SharedState>) -> ApiResult<Response> {
    let info = download_info(&state);
    let get = |k: &str| -> String {
        info.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    let notes: Vec<String> = get("notes")
        .split('\n')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let body = json!({
        "version": get("version"),
        "date": get("date"),
        "installer": get("installerUrl"),
        "portable": get("portableUrl"),
        "installerSize": get("installerSize"),
        "portableSize": get("portableSize"),
        "notes": notes,
    });
    let mut resp = Json(body).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(resp)
}

// ---------------------------------------------------------------- 每日推送

/// 校验 Webhook 地址：只允许公网 http/https。
///
/// 服务器会**真的**去请求这个地址，所以不能让管理页面把内网地址填进来 ——
/// 否则等于给了对方一个内网探针（SSRF）：`http://127.0.0.1:8080/api/...`
/// 这种请求会带着本机身份打到内网服务上。
///
/// 挡的东西：非 http(s)、空主机、环回/私有/链路本地/组播/未指定 IP
/// （含 IPv4-mapped IPv6）、`localhost` / `*.local` / `*.internal`。
fn validate_webhook_url(raw: &str) -> Result<String, ApiError> {
    /// IPv4 里的"内网侧"地址
    fn v4_blocked(v4: std::net::Ipv4Addr) -> bool {
        v4.is_loopback()
            || v4.is_private()
            || v4.is_link_local()
            || v4.is_multicast()
            || v4.is_unspecified()
    }

    let s = raw.trim();
    let parsed = reqwest::Url::parse(s).map_err(|_| {
        ApiError::bad_request("Webhook 地址格式不对，应形如 https://example.com/hook")
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ApiError::bad_request(
            "Webhook 地址只支持 http:// 或 https://",
        ));
    }
    let host = parsed.host_str().unwrap_or("").trim().to_string();
    if host.is_empty() {
        return Err(ApiError::bad_request("Webhook 地址缺少主机名"));
    }
    // IPv6 字面量在 URL 里带方括号，解析前先摘掉
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        let blocked = match ip {
            std::net::IpAddr::V4(v4) => v4_blocked(v4),
            std::net::IpAddr::V6(v6) => {
                let seg = v6.segments();
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    // fc00::/7 唯一本地地址
                    || (seg[0] & 0xfe00) == 0xfc00
                    // fe80::/10 链路本地
                    || (seg[0] & 0xffc0) == 0xfe80
                    // ::ffff:a.b.c.d 映射进来的 IPv4 也得按 IPv4 规则判一遍
                    || v6.to_ipv4_mapped().map(v4_blocked).unwrap_or(false)
            }
        };
        if blocked {
            return Err(ApiError::bad_request("Webhook 地址不能指向本机或内网地址"));
        }
    } else {
        // 域名：本机名和内部域一律拒绝（末尾的点是合法写法，先去掉再比）
        let name = bare.trim_end_matches('.').to_ascii_lowercase();
        if name == "localhost"
            || name.ends_with(".localhost")
            || name.ends_with(".local")
            || name.ends_with(".internal")
        {
            return Err(ApiError::bad_request("Webhook 地址不能指向本机或内网域名"));
        }
    }
    Ok(s.to_string())
}

/// `GET /api/push`
pub async fn get_push(
    State(state): State<SharedState>,
    RequireLevel(_): RequireLevel<2>,
) -> ApiResult<Response> {
    let cfg = crate::jobs::push_config(&state);
    Ok(Json(json!({
        "push": {
            "enabled": cfg.enabled,
            "url": cfg.url,
            "time": cfg.time,
            "format": cfg.format,
            "method": cfg.method,
        }
    }))
    .into_response())
}

/// `PUT /api/push`
pub async fn set_push(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let p = body.get("push").cloned().unwrap_or(json!({}));
    let enabled = truthy(p.get("enabled"));
    let mut url: String = take_str(p.get("url"), 500, true);
    if !url.is_empty() {
        // 存之前就校验：脏地址一旦存进 settings，jobs 里每次到点都会往外打一次
        url = validate_webhook_url(&url)?;
    }
    let raw_time = take_str(p.get("time"), 8, true);
    // 规范化补零：jobs 用字符串比较触发，`"8:00"` 会导致当天永不推送
    let time = normalize_push_time(&raw_time).unwrap_or_else(|| "08:00".to_string());
    let raw_format = take_str(p.get("format"), 16, true);
    let format = if ["text", "markdown", "feishu"].contains(&raw_format.as_str()) {
        raw_format
    } else {
        "text".to_string()
    };
    let raw_method = take_str(p.get("method"), 8, true);
    let method = if raw_method == "GET" { "GET" } else { "POST" }.to_string();

    if enabled && url.is_empty() {
        return Err(ApiError::bad_request("启用推送需要填写 Webhook 地址"));
    }
    let cfg = json!({
        "enabled": enabled,
        "url": url,
        "time": time,
        "format": format,
        "method": method,
    });
    mutate_db(&state, |db| {
        db.settings.push = Some(cfg.clone());
    })?;
    log(
        &state,
        &me.username,
        "set_push",
        "",
        &format!("enabled={enabled}, time={time}"),
    );
    Ok(Json(json!({ "ok": true, "push": cfg })).into_response())
}

/// `POST /api/push/test`
pub async fn test_push(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
) -> ApiResult<Response> {
    let cfg = crate::jobs::push_config(&state);
    if !cfg.enabled || cfg.url.is_empty() {
        return Ok(Json(json!({ "ok": false, "error": "未启用或未配置地址" })).into_response());
    }
    // 历史配置里可能躺着改成内网地址的旧值 —— 发之前再拦一道
    validate_webhook_url(&cfg.url)?;
    let content = crate::jobs::build_daily_digest(&state);
    let result = crate::jobs::send_push(&state, &content).await;
    let body = match result {
        /* 只回"成了没有、状态码、回了多少字节"。
         * 上游响应体可能带着 webhook 令牌或回显内容，不该再塞回管理页面。 */
        Ok((status, text)) => json!({ "ok": true, "status": status, "bytes": text.len() }),
        Err(e) => json!({ "ok": false, "error": e }),
    };
    log(
        &state,
        &me.username,
        "test_push",
        "",
        if body.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            "ok"
        } else {
            body.get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("failed")
        },
    );
    Ok(Json(body).into_response())
}

/// 推送时间：解析并规范化成 `HH:MM`（实现见 `jobs::normalize_hhmm`，读写共用一份）
fn normalize_push_time(t: &str) -> Option<String> {
    crate::jobs::normalize_hhmm(t)
}

// ---------------------------------------------------------------- 备份

/// `GET /api/backups`
pub async fn backups(
    State(state): State<SharedState>,
    RequireLevel(_): RequireLevel<2>,
) -> ApiResult<Response> {
    let dir = state.config.backup_dir();
    let mut list: Vec<Value> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut files: Vec<std::path::PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| is_backup_file(p))
            .collect();
        // 按修改时间倒序：手工备份名是 `classmemo-manual-<时间戳>`，
        // 纯文件名排序会让它永远压在最前面，看不出真实新旧。
        files.sort_by_key(|p| {
            std::cmp::Reverse(std::fs::metadata(p).ok().and_then(|m| m.modified().ok()))
        });
        for p in files {
            let Ok(meta) = std::fs::metadata(&p) else {
                continue;
            };
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let time = meta
                .modified()
                .ok()
                .map(|t| {
                    chrono::DateTime::<chrono::Utc>::from(t)
                        .with_timezone(&chrono::Local)
                        .naive_local()
                })
                .map(fmt_local)
                .unwrap_or_default();
            list.push(json!({ "file": name, "size": meta.len(), "time": time }));
        }
    }
    Ok(Json(json!({ "backups": list, "dir": dir.to_string_lossy() })).into_response())
}

/// `POST /api/backups/run`
pub async fn run_backup(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
) -> ApiResult<Response> {
    match crate::jobs::run_backup(&state) {
        Ok(path) => {
            log(&state, &me.username, "run_backup", "", "ok");
            Ok(Json(json!({
                "ok": true,
                "path": path.to_string_lossy(),
            }))
            .into_response())
        }
        Err(e) => {
            log(&state, &me.username, "run_backup", "", "failed");
            Err(ApiError::internal(format!("备份失败：{e}")))
        }
    }
}

/// 备份文件名：自动 `classmemo-YYYY-MM-DD.sqlite3`，手工 `classmemo-manual-<时间戳>.sqlite3`
///
/// 存储层换成 SQLite 之后备份不再是 `store-YYYY-MM-DD.json`，
/// 这里按新命名放行两种，其它文件一律不当备份列出来（避免把临时文件 / 半截文件当成品）。
fn is_backup_file(p: &Path) -> bool {
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !(name.starts_with("classmemo-") && name.ends_with(".sqlite3")) {
        return false;
    }
    let mid = &name["classmemo-".len()..name.len() - ".sqlite3".len()];
    // 自动：YYYY-MM-DD；手工：manual-<任意非空>
    time::parse_ymd(mid).is_some() || (mid.starts_with("manual-") && mid.len() > "manual-".len())
}

/// 本地时间格式：与 `now_str()` 一致（月日不补零）
fn fmt_local(t: chrono::NaiveDateTime) -> String {
    use chrono::{Datelike, Timelike};
    format!(
        "{}/{}/{} {:02}:{:02}:{:02}",
        t.year(),
        t.month(),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

// ---------------------------------------------------------------- 作业附件

/// 附件类型表（按扩展名小写匹配）
const ATT_IMAGE: &[(&str, &str)] = &[
    (".jpg", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".png", "image/png"),
    (".gif", "image/gif"),
    (".webp", "image/webp"),
    (".bmp", "image/bmp"),
];
const ATT_DOC: &[(&str, &str)] = &[
    (".pdf", "application/pdf"),
    (".doc", "application/msword"),
    (
        ".docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    (".xls", "application/vnd.ms-excel"),
    (
        ".xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    (".ppt", "application/vnd.ms-powerpoint"),
    (
        ".pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    (".rtf", "application/rtf"),
    (".txt", "text/plain"),
    (".md", "text/markdown"),
    (".csv", "text/csv"),
];
const ATT_ARCHIVE: &[(&str, &str)] = &[
    (".zip", "application/zip"),
    (".7z", "application/x-7z-compressed"),
    (".rar", "application/x-rar-compressed"),
];

/// 图片 10MB，文档 / 压缩包 100MB
const ATT_IMAGE_MAX: i64 = 10 * 1024 * 1024;
const ATT_OTHER_MAX: i64 = 100 * 1024 * 1024;
/// 默认到期：上传日起 3 天
const ATT_DEFAULT_DAYS: i64 = 3;

/// 附件类型信息
pub(crate) struct AttType {
    pub(crate) kind: &'static str,
    pub(crate) ext: &'static str,
    pub(crate) mime: &'static str,
    pub(crate) max: i64,
    pub(crate) label: &'static str,
}

/// 按文件名判断附件类型（不认识的类型返回 `None`）
pub(crate) fn att_kind_of(filename: &str) -> Option<AttType> {
    let ext = Path::new(filename)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_ascii_lowercase()))
        .unwrap_or_default();
    let groups: [(&'static str, &'static [(&str, &str)], i64, &'static str); 3] = [
        ("image", ATT_IMAGE, ATT_IMAGE_MAX, "图片"),
        ("doc", ATT_DOC, ATT_OTHER_MAX, "文档"),
        ("other", ATT_ARCHIVE, ATT_OTHER_MAX, "压缩包"),
    ];
    for (kind, exts, max, label) in groups {
        for (e, mime) in exts {
            if *e == ext {
                return Some(AttType {
                    kind,
                    ext: e,
                    mime,
                    max,
                    label,
                });
            }
        }
    }
    None
}

// ---------------------------------------------------------------- 上传安全（内容魔数 / 流式限额）

/// 整个 multipart 请求体上限：100MB 文件 + 10MB 表单开销
pub(crate) const UPLOAD_BODY_MAX: usize = 110 * 1024 * 1024;
/// 普通表单字段（date / subject / name）的上限
const FIELD_TEXT_MAX: usize = 64 * 1024;
/// 旧版 base64 通道的上限（10MB 图片 base64 后约 13.4MB，留一倍余量）
const BASE64_BODY_MAX: usize = 24 * 1024 * 1024;
/// 纯文本附件检查 NUL 字节的窗口
const TEXT_SNIFF_WINDOW: usize = 8192;

/// 附件内容校验：按**文件内容魔数**再过一遍白名单，未识别即拒绝（400）
///
/// 与扩展名白名单取交集 —— 两者都通过才放行。
pub(crate) fn verify_attachment_content(ext: &str, data: &[u8]) -> ApiResult<()> {
    sniff_content(ext, data)
        .map_err(|why| ApiError::bad_request(format!("文件内容与类型不符（{why}）")))
}

/// 按扩展名对应的签名检查内容。`Ok` = 内容与类型相符。
fn sniff_content(ext: &str, data: &[u8]) -> Result<(), &'static str> {
    let ext = ext.to_ascii_lowercase();
    // SVG 可内联脚本：扩展名与内容两侧都拒绝。
    if ext == ".svg" || looks_like_svg(data) {
        return Err("SVG 文件不允许上传，可能内联脚本");
    }

    // OOXML 不只要有 Content_Types，还要有与扩展名一致的主文档；
    // 否则把 xlsx 改名为 docx 也能通过，扩展名约束就失效了。
    let office_entries: Option<&[&[u8]]> = match ext.as_str() {
        ".docx" => Some(&[b"[Content_Types].xml", b"word/document.xml"]),
        ".xlsx" => Some(&[b"[Content_Types].xml", b"xl/workbook.xml"]),
        ".pptx" => Some(&[b"[Content_Types].xml", b"ppt/presentation.xml"]),
        _ => None,
    };
    let ok = if let Some(entries) = office_entries {
        data.starts_with(b"PK\x03\x04") && zip_has_entries(data, entries)
    } else {
        match ext.as_str() {
            ".png" => data.starts_with(b"\x89PNG\r\n\x1a\n"),
            ".jpg" | ".jpeg" => data.starts_with(b"\xff\xd8\xff"),
            ".gif" => data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a"),
            ".webp" => data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP",
            ".bmp" => data.starts_with(b"BM"),
            ".pdf" => data.starts_with(b"%PDF-"),
            ".doc" | ".xls" | ".ppt" => {
                data.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1])
            }
            ".rtf" => data.starts_with(b"{\\rtf"),
            ".txt" | ".csv" | ".md" => {
                // 不强制 UTF-8：GBK 文本仍是合法附件；只拦典型二进制 NUL。
                let head = &data[..data.len().min(TEXT_SNIFF_WINDOW)];
                !head.contains(&0)
            }
            ".zip" => {
                data.starts_with(b"PK\x03\x04")
                    || data.starts_with(b"PK\x05\x06")
                    || data.starts_with(b"PK\x07\x08")
            }
            ".7z" => data.starts_with(b"7z\xbc\xaf\x27\x1c"),
            ".rar" => data.starts_with(b"Rar!\x1a\x07"),
            _ => return Err("未识别的文件类型"),
        }
    };
    if ok {
        Ok(())
    } else {
        Err("文件头或容器内容不是该类型")
    }
}

/// 识别 SVG 根元素，并跳过合法的 BOM、XML 声明、注释和 DOCTYPE。
/// 普通文章里提到 `<svg` 不会因此被误判；只有文档根确实是 SVG 才拒绝。
fn looks_like_svg(data: &[u8]) -> bool {
    let head = &data[..data.len().min(TEXT_SNIFF_WINDOW)];
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    let mut rest = text.as_str();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        if let Some(after) = rest.strip_prefix("<svg") {
            return after
                .as_bytes()
                .first()
                .is_none_or(|b| b.is_ascii_whitespace() || matches!(*b, b'>' | b'/' | b':'));
        }
        if rest.starts_with("<?") {
            let Some(end) = rest.find("?>") else { return false };
            rest = &rest[end + 2..];
            continue;
        }
        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { return false };
            rest = &rest[end + 3..];
            continue;
        }
        if rest.starts_with("<!doctype") {
            let Some(end) = rest.find('>') else { return false };
            if rest[..end].split_whitespace().any(|part| part == "svg") {
                return true;
            }
            rest = &rest[end + 1..];
            continue;
        }
        return false;
    }
}

/// 在 ZIP 中央目录中同时查找所有指定条目。支持普通 ZIP 与 ZIP64；
/// 不解压文件内容，避免上传时的压缩炸弹在中央目录检查阶段就被放大。
fn zip_has_entries(data: &[u8], needles: &[&[u8]]) -> bool {
    fn u16_at(data: &[u8], at: usize) -> Option<u16> {
        Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
    }
    fn u32_at(data: &[u8], at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
    }
    fn u64_at(data: &[u8], at: usize) -> Option<u64> {
        Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?))
    }
    fn usize_of(v: u64) -> Option<usize> {
        usize::try_from(v).ok()
    }

    if data.len() < 22 {
        return false;
    }
    // EOCD 必须用自己的注释长度正好落到 EOF，避免注释里伪造的 PK\x05\x06 误伤合法 ZIP。
    let first = data.len().saturating_sub(22 + 0xFFFF);
    let mut cursor = data.len() - 22;
    let eocd = loop {
        if data.get(cursor..cursor + 4) == Some(b"PK\x05\x06") {
            let comment = u16_at(data, cursor + 20).map(usize::from);
            if comment == Some(data.len() - cursor - 22) {
                break cursor;
            }
        }
        if cursor == first {
            return false;
        }
        cursor -= 1;
    };

    let normal_entries = u16_at(data, eocd + 10).map(u64::from);
    let normal_size = u32_at(data, eocd + 12).map(u64::from);
    let normal_offset = u32_at(data, eocd + 16).map(u64::from);
    let zip64 = matches!(normal_entries, Some(0xFFFF))
        || matches!(normal_size, Some(0xFFFF_FFFF))
        || matches!(normal_offset, Some(0xFFFF_FFFF));
    let (entries, cd_size, cd_offset) = if zip64 {
        // ZIP64 locator 紧邻 EOCD，定位真正的 ZIP64 EOCD。
        let Some(locator) = eocd.checked_sub(20) else { return false };
        if data.get(locator..locator + 4) != Some(b"PK\x06\x07") {
            return false;
        }
        let Some(z64) = u64_at(data, locator + 8).and_then(usize_of) else {
            return false;
        };
        if data.get(z64..z64 + 4) != Some(b"PK\x06\x06") {
            return false;
        }
        let (Some(entries), Some(size), Some(offset)) = (
            u64_at(data, z64 + 32),
            u64_at(data, z64 + 40),
            u64_at(data, z64 + 48),
        ) else {
            return false;
        };
        (entries, size, offset)
    } else {
        let (Some(entries), Some(size), Some(offset)) =
            (normal_entries, normal_size, normal_offset)
        else {
            return false;
        };
        (entries, size, offset)
    };
    let (Some(cd_size), Some(cd_offset), Some(cd_end)) = (
        usize_of(cd_size),
        usize_of(cd_offset),
        usize_of(cd_offset).and_then(|v| v.checked_add(usize_of(cd_size)?)),
    ) else {
        return false;
    };
    // 每条中央目录至少 46 字节，这个上界也阻止伪造 ZIP64 条目数造成忙循环。
    if cd_end > data.len() || entries > (cd_size / 46) as u64 {
        return false;
    }

    let mut found = vec![false; needles.len()];
    let mut p = cd_offset;
    for _ in 0..entries {
        if p.checked_add(46).is_none_or(|end| end > cd_end)
            || data.get(p..p + 4) != Some(b"PK\x01\x02")
        {
            return false;
        }
        let (Some(name_len), Some(extra_len), Some(comment_len)) = (
            u16_at(data, p + 28).map(usize::from),
            u16_at(data, p + 30).map(usize::from),
            u16_at(data, p + 32).map(usize::from),
        ) else {
            return false;
        };
        let Some(name_start) = p.checked_add(46) else { return false };
        let Some(name_end) = name_start.checked_add(name_len) else {
            return false;
        };
        let Some(next) = name_end
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(comment_len))
        else {
            return false;
        };
        if next > cd_end {
            return false;
        }
        let name = &data[name_start..name_end];
        for (i, needle) in needles.iter().enumerate() {
            if name == *needle {
                found[i] = true;
            }
        }
        p = next;
    }
    found.into_iter().all(|hit| hit)
}

/// 流式读请求体：边收边累计，超过 `limit` 立刻中断并返回 413
///
/// 不把超限的 body 读进内存 —— chunked 传输（没有 Content-Length）同样拦得住。
pub(crate) async fn read_body_limited(
    body: axum::body::Body,
    limit: usize,
    too_large: &str,
) -> ApiResult<bytes::Bytes> {
    use futures_util::StreamExt;
    let mut stream = body.into_data_stream();
    let mut buf = bytes::BytesMut::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| ApiError::bad_request("请求体格式错误"))?;
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, too_large));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf.freeze())
}

/// 流式读一个 multipart 字段：边收边累计，超过 `limit` 立刻中断并返回 413
pub(crate) async fn read_field_limited(
    mut field: axum::extract::multipart::Field<'_>,
    limit: usize,
    too_large: &str,
) -> ApiResult<bytes::Bytes> {
    let mut buf = bytes::BytesMut::new();
    while let Some(chunk) = field.chunk().await.map_err(multipart_error)? {
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, too_large));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf.freeze())
}

/// 流式读一个 multipart 文本字段
pub(crate) async fn read_field_text(
    field: axum::extract::multipart::Field<'_>,
    limit: usize,
) -> ApiResult<String> {
    let data = read_field_limited(field, limit, "表单字段过长").await?;
    Ok(String::from_utf8_lossy(&data).into_owned())
}

/// multipart 解析错误 → API 错误
///
/// 请求体超限时**必须保留 413**，不能一律降级成 400。
pub(crate) fn multipart_error(e: axum::extract::multipart::MultipartError) -> ApiError {
    let mut source = std::error::Error::source(&e);
    let mut stream_too_large = false;
    while let Some(error) = source {
        if error.downcast_ref::<http_body_util::LengthLimitError>().is_some() {
            stream_too_large = true;
            break;
        }
        source = error.source();
    }
    if e.status() == StatusCode::PAYLOAD_TOO_LARGE || stream_too_large {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "文件过大（图片 ≤10MB，文档/压缩包 ≤100MB）",
        )
    } else {
        ApiError::bad_request("上传数据格式错误")
    }
}

/// `POST /api/attachments`
///
/// 上传作业附件。两种来源都支持：
/// * multipart 的 `file` 字段（现在的页面走这条）；
/// * 旧版页面的 base64 JSON（`dataUrl`，灰度期兼容）。
pub async fn upload_attachment(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<1>,
    req: axum::extract::Request,
) -> ApiResult<Response> {
    let content_type = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if content_type
        .to_ascii_lowercase()
        .starts_with("multipart/form-data")
    {
        upload_from_multipart(&state, &me, req).await
    } else {
        upload_from_base64(&state, &me, req).await
    }
}

/// multipart 上传
async fn upload_from_multipart(
    state: &SharedState,
    me: &memo_core::model::User,
    mut req: axum::extract::Request,
) -> ApiResult<Response> {
    // Content-Length 预检 + Body 总流量限额 + 单文件限额；无 Content-Length 也绕不过。
    prepare_multipart_request(&mut req, UPLOAD_BODY_MAX)?;
    let mut mp = Multipart::from_request(req, &())
        .await
        .map_err(|_| ApiError::bad_request("上传数据格式错误"))?;

    let mut date = String::new();
    let mut subject = String::new();
    let mut name = String::new();
    let mut data_url = String::new();
    let mut file: Option<(String, bytes::Bytes)> = None;
    while let Some(field) = mp.next_field().await.map_err(multipart_error)? {
        let field_name = field.name().unwrap_or("").to_string();
        match field_name.as_str() {
            "date" => date = read_field_text(field, FIELD_TEXT_MAX).await?,
            "subject" => subject = read_field_text(field, FIELD_TEXT_MAX).await?,
            "name" => name = read_field_text(field, FIELD_TEXT_MAX).await?,
            "dataUrl" => data_url = read_field_text(field, BASE64_BODY_MAX).await?,
            "file" => {
                let filename = field.file_name().unwrap_or("").to_string();
                // 先按扩展名定类型与限额，再边收边量：超限立刻中断，不必先收完再判断。
                let Some(info) = att_kind_of(&filename) else {
                    return Err(ApiError::bad_request(
                        "不支持的文件类型（图片 jpg/png/gif/webp，文档 pdf/word/excel/ppt/txt/md，压缩包 zip/7z/rar）",
                    ));
                };
                let too_large = format!(
                    "{}不能超过 {}MB",
                    info.label,
                    info.max / 1024 / 1024
                );
                // 保留 `Bytes` 本体、不再 `to_vec()`：100MB 上传时少复制一份整包
                let data = read_field_limited(field, info.max as usize, &too_large).await?;
                file = Some((filename, data));
            }
            _ => {}
        }
    }

    let (date, subject) = check_upload_target(&date, &subject)?;
    let Some((filename, data)) = file else {
        // 没有文件字段 → 走旧版 base64 兼容通道
        if data_url.is_empty() {
            return Err(ApiError::bad_request("没有收到文件"));
        }
        return save_base64_attachment(state, me, &date, &subject, &name, &data_url);
    };
    let Some(info) = att_kind_of(&filename) else {
        return Err(ApiError::bad_request(
            "不支持的文件类型（图片 jpg/png/gif/webp，文档 pdf/word/excel/ppt/txt/md，压缩包 zip/7z/rar）",
        ));
    };
    // 内容魔数二次校验：扩展名白名单 + 内容签名，两者都过才放行
    verify_attachment_content(info.ext, &data)?;
    let display = if filename.trim().is_empty() {
        name
    } else {
        filename
    };
    save_attachment(
        state,
        me,
        &date,
        &subject,
        &display,
        data.as_ref(),
        info.kind,
        info.mime,
        info.ext,
    )
}

/// 旧版 base64 上传（兼容 b2.0 及以前的页面）
async fn upload_from_base64(
    state: &SharedState,
    me: &memo_core::model::User,
    req: axum::extract::Request,
) -> ApiResult<Response> {
    check_content_length(req.headers(), BASE64_BODY_MAX)?;
    let bytes = read_body_limited(
        req.into_body(),
        BASE64_BODY_MAX,
        "文件过大（图片 ≤10MB，文档/压缩包 ≤100MB）",
    )
    .await?;
    let body: Value =
        serde_json::from_slice(&bytes).map_err(|_| ApiError::bad_request("请求参数格式错误"))?;

    let (date, subject) =
        check_upload_target(&str_field(&body, "date"), &str_field(&body, "subject"))?;
    let data_url = raw_str_field(&body, "dataUrl");
    save_base64_attachment(
        state,
        me,
        &date,
        &subject,
        &raw_str_field(&body, "name"),
        &data_url,
    )
}

/// 旧版 base64 上传的落库逻辑（仅支持图片）
fn save_base64_attachment(
    state: &SharedState,
    me: &memo_core::model::User,
    date: &str,
    subject: &str,
    name: &str,
    data_url: &str,
) -> ApiResult<Response> {
    let Some((mime, b64)) = parse_data_url(data_url) else {
        return Err(ApiError::bad_request("仅支持图片文件"));
    };
    let Some(ext) = img_mime_to_ext(&mime) else {
        return Err(ApiError::bad_request("仅支持 jpg / png / gif / webp"));
    };
    let data = decode_base64(b64).ok_or_else(|| ApiError::bad_request("文件内容无效"))?;
    if data.len() as i64 > ATT_IMAGE_MAX {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "图片不能超过 10MB",
        ));
    }
    // 声明的 mime 与真实内容对不上 → 拒绝（改扩展名绕过不了）
    verify_attachment_content(ext, &data)?;
    let mut name = name.chars().take(80).collect::<String>();
    if name.is_empty() {
        name = format!("图片{ext}");
    }
    save_attachment(state, me, date, subject, &name, &data, "image", &mime, ext)
}

/// 校验上传目标（日期 + 学科）
fn check_upload_target(date: &str, subject: &str) -> ApiResult<(String, String)> {
    if !is_ymd(date) {
        return Err(ApiError::bad_request("日期格式错误"));
    }
    if !positions::SUBJECTS.contains(&subject) {
        return Err(ApiError::bad_request("学科无效"));
    }
    Ok((date.to_string(), subject.to_string()))
}

/// 删除上传目录中的单个普通文件。元数据若被污染成绝对路径或 `../`，宁可留下孤儿也不越界删除。
pub(crate) fn remove_attachment_file(upload_dir: &Path, file: &str) -> std::io::Result<()> {
    let mut components = Path::new(file).components();
    let valid = matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none();
    if !valid {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "附件文件名不是普通文件名",
        ));
    }
    match std::fs::remove_file(upload_dir.join(file)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// 补偿性清理：删除上传文件失败时只记日志，不掩盖主流程已经返回的错误。
///
/// 主错误（写库失败 / 记录不存在）照常向上传播，这里只保证「静默失败」不会发生。
pub(crate) fn remove_attachment_file_logged(upload_dir: &Path, file: &str) {
    if let Err(e) = remove_attachment_file(upload_dir, file) {
        tracing::warn!(file, error = %e, "[attachments] 清理上传文件失败");
    }
}

/// 各上传入口共用：排他创建，写入或同步失败只清理本次创建的残片。
pub(crate) fn write_upload(dir: &Path, file: &str, data: &[u8]) -> ApiResult<()> {
    use std::io::Write;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(file))
        .map_err(|_| ApiError::internal("文件保存失败"))?;
    if output.write_all(data).and_then(|_| output.sync_all()).is_err() {
        drop(output);
        remove_attachment_file_logged(dir, file);
        return Err(ApiError::internal("文件保存失败"));
    }
    Ok(())
}

/// 落盘 + 写库 + 广播
fn save_attachment(
    state: &SharedState,
    me: &memo_core::model::User,
    date: &str,
    subject: &str,
    name: &str,
    data: &[u8],
    kind: &str,
    mime: &str,
    ext: &str,
) -> ApiResult<Response> {
    let upload_dir = state.config.upload_dir();
    std::fs::create_dir_all(&upload_dir).map_err(|_| ApiError::internal("上传目录不可写"))?;
    let id = gen_attachment_id();
    let file = format!("{id}{ext}");
    write_upload(&upload_dir, &file, data)?;

    let att = Attachment {
        id: id.clone(),
        file,
        kind: kind.to_string(),
        mime: mime.to_string(),
        name: name.chars().take(80).collect(),
        size: data.len() as i64,
        by: display_name(me),
        at: time::now_str(),
        expires_at: memo_core::domain::shift_days(&time::today_ymd(), ATT_DEFAULT_DAYS),
        extra: Default::default(),
    };
    if let Err(e) = mutate_db(&state, |db| {
        add_attachment(db, date, subject, att.clone());
    }) {
        if let Err(cleanup) = remove_attachment_file(&upload_dir, &att.file) {
            tracing::warn!("[attachments] 写库失败后清理文件失败：{cleanup}");
        }
        return Err(e);
    }
    log(
        state,
        &me.username,
        "add_attachment",
        &format!("{date}/{subject}"),
        &att.name,
    );
    broadcast_with(
        state,
        "memo-update",
        json!({ "date": date, "subject": subject, "by": me.username }),
    );
    Ok(Json(json!({ "ok": true, "attachment": att })).into_response())
}

/// 把附件挂到某天某科的作业记录上（没有就建一条空的）
fn add_attachment(db: &mut memo_core::model::Db, date: &str, subject: &str, att: Attachment) {
    if !db
        .memos
        .iter()
        .any(|m| m.date == date && m.subject == subject)
    {
        let id = db.next_id("memos");
        db.memos.push(Memo {
            id,
            date: date.to_string(),
            subject: subject.to_string(),
            content: String::new(),
            last_editor: String::new(),
            last_edit_time: String::new(),
            attachments: Some(Vec::new()),
            history: Some(Vec::new()),
            rev: 0,
            extra: Default::default(),
        });
    }
    if let Some(m) = db
        .memos
        .iter_mut()
        .find(|m| m.date == date && m.subject == subject)
    {
        m.attachments.get_or_insert_with(Vec::new).push(att);
    }
}

/// 附件 id：base36 时间戳 + 5 位随机
fn gen_attachment_id() -> String {
    let ts = time::now_ms();
    let mut id = base36(ts);
    id.push_str(&uuid::Uuid::new_v4().simple().to_string()[..5]);
    id
}

/// 十进制转 36 进制
fn base36(mut n: i64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n <= 0 {
        return "0".to_string();
    }
    let mut out: Vec<u8> = Vec::new();
    while n > 0 {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8_lossy(&out).into_owned()
}

/// `GET /api/attachments/:date/:subject/:id`
///
/// 图片直接预览；文档 / 压缩包弹下载。
pub async fn download_attachment(
    State(state): State<SharedState>,
    RequireUser(_): RequireUser,
    AxPath((date, subject, id)): AxPath<(String, String, String)>,
) -> ApiResult<Response> {
    let att = {
        let db = read_db(&state);
        find_attachment(&db, &date, &subject, &id)
    };
    let Some(att) = att else {
        return Err(ApiError::not_found("附件不存在"));
    };
    let upload_dir = state.config.upload_dir();
    let path = upload_dir.join(&att.file);
    // 目录穿越防护：解析后的路径必须还在上传目录里
    let Ok(dir) = upload_dir.canonicalize() else {
        return Err(ApiError::not_found("文件已丢失"));
    };
    let Ok(real) = path.canonicalize() else {
        return Err(ApiError::not_found("文件已丢失"));
    };
    if !real.starts_with(&dir) {
        return Err(ApiError::not_found("文件已丢失"));
    }
    let data = tokio::fs::read(&real)
        .await
        .map_err(|_| ApiError::not_found("文件已丢失"))?;

    let mime = if !att.mime.is_empty() {
        att.mime.clone()
    } else {
        att_kind_of(&att.file)
            .map(|i| i.mime.to_string())
            .or_else(|| att_kind_of(&att.name).map(|i| i.mime.to_string()))
            .unwrap_or_else(|| "application/octet-stream".to_string())
    };
    let is_image = att.kind.is_empty() || att.kind == "image";
    let ext = Path::new(&att.file)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    // 中文文件名用 RFC5987 编码（裸中文写 header 会出错）
    let disposition = format!(
        "{}; filename=\"download{ext}\"; filename*=UTF-8''{}",
        if is_image { "inline" } else { "attachment" },
        encode_uri_component(&att.name)
    );
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&mime)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition).unwrap_or(HeaderValue::from_static(
            "attachment; filename=\"download\"",
        )),
    );
    Ok((StatusCode::OK, headers, data).into_response())
}

/// `PATCH /api/attachments/:date/:subject/:id`
///
/// 调整到期时间（`YYYY-MM-DD` 或 `never`）。
pub async fn update_attachment(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    AxPath((date, subject, id)): AxPath<(String, String, String)>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let v = raw_str_field(&body, "expiresAt").trim().to_string();
    if v != "never" && !is_ymd(&v) {
        return Err(ApiError::bad_request("到期格式应为 YYYY-MM-DD 或 never"));
    }
    let updated = mutate_db(&state, |db| {
        let Some(a) = db
            .memos
            .iter_mut()
            .find(|m| m.date == date && m.subject == subject)
            .and_then(|m| {
                m.attachments
                    .as_mut()
                    .and_then(|list| list.iter_mut().find(|a| a.id == id))
            })
        else {
            return None;
        };
        a.expires_at = v.clone();
        Some(a.clone())
    })?;
    let Some(att) = updated else {
        return Err(ApiError::not_found("附件不存在"));
    };
    log(
        &state,
        &me.username,
        "set_att_expiry",
        &format!("{date}/{subject}"),
        &format!(
            "{} → {}",
            att.name,
            if v == "never" {
                "永久".to_string()
            } else {
                v.clone()
            }
        ),
    );
    Ok(Json(json!({ "ok": true, "attachment": att })).into_response())
}

/// `DELETE /api/attachments/:date/:subject/:id`
pub async fn delete_attachment(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    AxPath((date, subject, id)): AxPath<(String, String, String)>,
) -> ApiResult<Response> {
    let att = {
        let db = read_db(&state);
        find_attachment(&db, &date, &subject, &id)
    };
    if let Some(att) = att {
        // 先提交元数据，避免写库失败时留下“记录还在、文件却没了”的坏链。
        mutate_db(&state, |db| {
            if let Some(m) = db
                .memos
                .iter_mut()
                .find(|m| m.date == date && m.subject == subject)
            {
                if let Some(list) = m.attachments.as_mut() {
                    list.retain(|a| a.id != id);
                }
            }
        })?;
        if let Err(e) = remove_attachment_file(&state.config.upload_dir(), &att.file) {
            tracing::warn!("[attachments] 元数据已删除，文件清理失败：{e}");
        }
        log(
            &state,
            &me.username,
            "del_attachment",
            &format!("{date}/{subject}"),
            &att.name,
        );
    }
    Ok(Json(json!({ "ok": true })).into_response())
}

/// 找一条附件
fn find_attachment(
    db: &memo_core::model::Db,
    date: &str,
    subject: &str,
    id: &str,
) -> Option<Attachment> {
    db.memos
        .iter()
        .find(|m| m.date == date && m.subject == subject)
        .and_then(|m| m.attachments.as_ref())
        .and_then(|list| list.iter().find(|a| a.id == id))
        .cloned()
}

// ---------------------------------------------------------------- 小工具

/// 读一个字符串字段并截断（`trim` 决定要不要去空白）
fn take_str(v: Option<&Value>, max: usize, trim: bool) -> String {
    let raw = match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    };
    let s = if trim { raw.trim().to_string() } else { raw };
    s.chars().take(max).collect()
}

fn download_filename(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains("..")
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
}

/// 兼容站内打包脚本生成的相对路径以及外部 HTTP(S) 下载页。
fn ok_url(v: &str, extension: &str) -> bool {
    if let Some(name) = v.strip_prefix("/downloads/") {
        return download_filename(name) && name.ends_with(extension);
    }
    v.is_empty() || reqwest::Url::parse(v).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https") && url.host_str().is_some()
    })
}

/// JSON 值的真假（前端可能传 true / 1 / "true"）
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// 读一个数值（数字或数字字符串）
fn num_of(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// `data:image/png;base64,....` → `(mime, base64)`
fn parse_data_url(s: &str) -> Option<(String, &str)> {
    let s = s.trim();
    let rest = s.get(..5).filter(|_| s.len() > 5)?;
    if !rest.eq_ignore_ascii_case("data:") {
        return None;
    }
    let rest = &s[5..];
    let (mime, b64) = rest.split_once(";base64,")?;
    let mime = mime.to_ascii_lowercase();
    let sub = mime.strip_prefix("image/")?;
    if sub.is_empty() || !sub.chars().all(|c| c.is_ascii_lowercase() || c == '+') {
        return None;
    }
    if b64.is_empty() {
        return None;
    }
    Some((mime, b64))
}

/// 图片 mime → 扩展名
fn img_mime_to_ext(mime: &str) -> Option<&'static str> {
    match mime {
        "image/jpeg" => Some(".jpg"),
        "image/png" => Some(".png"),
        "image/gif" => Some(".gif"),
        "image/webp" => Some(".webp"),
        _ => None,
    }
}

/// base64 解码
fn decode_base64(s: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(s.trim())
        .ok()
}

/// `encodeURIComponent`（RFC5987 的 filename* 用它）
fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        let c = *b as char;
        if c.is_ascii_alphanumeric() || "-_.!~*'()".contains(c) {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    // ---- A1：内容魔数 ----

    /// 拼一个最小 ZIP（本地文件头 + 中央目录 + EOCD），只用来验证中央目录解析。
    fn mini_zip(entry: &[u8]) -> Vec<u8> {
        mini_zip_many(&[entry])
    }

    fn mini_zip_many(entries: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for entry in entries {
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&[0u8; 26]);
            out.extend_from_slice(entry);
        }
        let cd_offset = out.len();
        for entry in entries {
            let mut cd = vec![0u8; 46];
            cd[0..4].copy_from_slice(b"PK\x01\x02");
            cd[28..30].copy_from_slice(&(entry.len() as u16).to_le_bytes());
            out.extend_from_slice(&cd);
            out.extend_from_slice(entry);
        }
        let cd_size = out.len() - cd_offset;
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0u8; 4]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(cd_size as u32).to_le_bytes());
        out.extend_from_slice(&(cd_offset as u32).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn real_signatures_are_accepted() {
        assert!(sniff_content(".png", b"\x89PNG\r\n\x1a\n....").is_ok());
        assert!(sniff_content(".jpg", b"\xff\xd8\xff\xe0....").is_ok());
        assert!(sniff_content(".jpeg", b"\xff\xd8\xff\xe0....").is_ok());
        assert!(sniff_content(".gif", b"GIF89a....").is_ok());
        assert!(sniff_content(".gif", b"GIF87a....").is_ok());
        assert!(sniff_content(".webp", b"RIFF\x00\x00\x00\x00WEBPVP8 ").is_ok());
        assert!(sniff_content(".bmp", b"BM\x00\x00").is_ok());
        assert!(sniff_content(".pdf", b"%PDF-1.7").is_ok());
        assert!(sniff_content(".rtf", b"{\\rtf1\\ansi").is_ok());
        assert!(sniff_content(".txt", "作业内容".as_bytes()).is_ok());
        assert!(sniff_content(".md", b"# title").is_ok());
        assert!(sniff_content(".csv", b"a,b,c\n1,2,3").is_ok());
        assert!(sniff_content(".zip", b"PK\x03\x04....").is_ok());
        assert!(sniff_content(".7z", b"7z\xbc\xaf\x27\x1c....").is_ok());
        assert!(sniff_content(".rar", b"Rar!\x1a\x07\x00").is_ok());
        assert!(sniff_content(
            ".doc",
            &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0]
        )
        .is_ok());
    }

    #[test]
    fn mismatched_content_is_rejected() {
        // 改扩展名伪装：内容是文本，扩展名是图片 / PDF
        assert!(sniff_content(".png", b"just some text").is_err());
        assert!(sniff_content(".jpg", b"\x89PNG\r\n\x1a\n").is_err());
        assert!(sniff_content(".pdf", b"%PDX-1.7").is_err());
        // WEBP 必须是 RIFF....WEBP
        assert!(sniff_content(".webp", b"RIFF\x00\x00\x00\x00WAVEfmt ").is_err());
        // 纯文本里不许有 NUL
        assert!(sniff_content(".txt", b"abc\0def").is_err());
        // 白名单之外的扩展名一律拒绝
        assert!(sniff_content(".exe", b"MZ\x90\x00").is_err());
        assert!(sniff_content(".html", b"<html></html>").is_err());
        // SVG 一律拒绝（可内联脚本），换成别的扩展名也不行
        assert!(sniff_content(".svg", b"<svg xmlns=\"x\"></svg>").is_err());
        assert!(sniff_content(".png", b"<svg xmlns=\"x\"></svg>").is_err());
        assert!(sniff_content(".txt", b"<?xml version=\"1.0\"?><svg></svg>").is_err());
    }

    #[test]
    fn zip_container_needs_content_types_xml() {
        // OOXML 必须同时含 [Content_Types].xml 和与扩展名匹配的主文档
        assert!(sniff_content(
            ".docx",
            &mini_zip_many(&[b"[Content_Types].xml", b"word/document.xml"])
        )
        .is_ok());
        assert!(sniff_content(
            ".xlsx",
            &mini_zip_many(&[b"[Content_Types].xml", b"xl/workbook.xml"])
        )
        .is_ok());
        assert!(sniff_content(
            ".pptx",
            &mini_zip_many(&[b"[Content_Types].xml", b"ppt/presentation.xml"])
        )
        .is_ok());
        // 只 [Content_Types].xml 而没有对应主文档 → 拒绝
        assert!(sniff_content(".docx", &mini_zip(b"[Content_Types].xml")).is_err());
        assert!(sniff_content(".xlsx", &mini_zip(b"[Content_Types].xml")).is_err());
        // 只是个普通 ZIP（没有 [Content_Types].xml）→ 拒绝
        assert!(sniff_content(".docx", &mini_zip(b"word/document.xml")).is_err());
        // 改扩展名伪装：xlsx 的内容改名成 docx → 拒绝
        assert!(sniff_content(
            ".docx",
            &mini_zip_many(&[b"[Content_Types].xml", b"xl/workbook.xml"])
        )
        .is_err());
        // 半截 ZIP（有本地文件头、没有中央目录）→ 拒绝
        assert!(sniff_content(".pptx", b"PK\x03\x04 truncated").is_err());
        // 只有 4 字节的"ZIP 头"同样不算 ZIP 容器
        assert!(sniff_content(".docx", b"PK\x03\x04").is_err());
        // 根本不是 ZIP
        assert!(sniff_content(".docx", b"%PDF-1.7").is_err());
    }

    #[test]
    fn verify_returns_400_with_reason() {
        let err = verify_attachment_content(".png", b"not a png").unwrap_err();
        assert_eq!(err.status, StatusCode::BAD_REQUEST);
        assert!(
            err.message.contains("文件内容与类型不符"),
            "{}",
            err.message
        );
    }

    // ---- A2：流式累计超限 → 413 ----

    #[tokio::test]
    async fn body_limited_aborts_with_413() {
        let body = Body::from(vec![0u8; 4096]);
        let err = read_body_limited(body, 1024, "太大了").await.unwrap_err();
        assert_eq!(err.status, StatusCode::PAYLOAD_TOO_LARGE);
        // 正好等于限额是放行的
        let body = Body::from(vec![0u8; 1024]);
        let ok = read_body_limited(body, 1024, "太大了").await.unwrap();
        assert_eq!(ok.len(), 1024);
    }

    // ---- 端到端：真的打一遍上传路由 ----

    /// 起一个带管理员账号的应用，并拿到会话 cookie
    async fn test_app() -> (axum::Router, tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("store.json");
        let store = memo_core::store::Store::open(&db_path).unwrap();
        let hash = memo_core::auth::hash_pwd("test1234").unwrap();
        store
            .mutate(|db| {
                let user: memo_core::model::User = serde_json::from_value(json!({
                    "id": 1,
                    "username": "admin01",
                    "display_name": "管理员",
                    "password_hash": hash,
                    "role_level": 2,
                    "position": "班主任",
                    "first_login": 0,
                    "created_at": "2026/1/1 00:00:00"
                }))
                .unwrap();
                db.users.push(user);
            })
            .unwrap();
        let mut config = memo_core::config::Config::from_env();
        config.db_path = db_path;
        config.public_dir = dir.path().join("public");
        let state = std::sync::Arc::new(crate::state::AppState::new(store, config));
        let app = crate::build_app(state);

        let req = Request::builder()
            .method("POST")
            .uri("/api/login")
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::to_vec(&json!({
                    "username": "admin01",
                    "password": "test1234"
                }))
                .unwrap(),
            ))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "登录失败");
        let cookie = resp
            .headers()
            .get("set-cookie")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .to_string();
        (app, dir, cookie)
    }

    /// 拼一个 multipart 请求体（`file` 字段 + date / subject）
    fn multipart(date: &str, subject: &str, filename: &str, data: &[u8]) -> (String, Vec<u8>) {
        let boundary = "----classmemoTestBoundary";
        let mut body = Vec::new();
        for (name, value) in [("date", date), ("subject", subject)] {
            body.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
                )
                .as_bytes(),
            );
        }
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        (
            format!("multipart/form-data; boundary={boundary}"),
            body,
        )
    }

    async fn post_upload(
        app: &axum::Router,
        cookie: &str,
        content_type: String,
        body: Vec<u8>,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method("POST")
            .uri("/api/attachments")
            .header("content-type", content_type)
            .header("cookie", cookie)
            .body(Body::from(body))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn upload_rejects_fake_png() {
        let (app, _dir, cookie) = test_app().await;
        let (ct, body) = multipart("2026-12-13", "语文", "fake.png", b"this is not a png");
        let (status, value) = post_upload(&app, &cookie, ct, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
        assert!(
            value["error"]
                .as_str()
                .unwrap_or_default()
                .contains("文件内容与类型不符"),
            "{value}"
        );
    }

    #[tokio::test]
    async fn upload_accepts_real_png() {
        let (app, _dir, cookie) = test_app().await;
        let mut data = b"\x89PNG\r\n\x1a\n".to_vec();
        data.extend_from_slice(&[0u8; 32]);
        let (ct, body) = multipart("2026-12-13", "语文", "ok.png", &data);
        let (status, value) = post_upload(&app, &cookie, ct, body).await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert_eq!(value["attachment"]["mime"], "image/png");
    }

    #[tokio::test]
    async fn upload_over_limit_returns_413() {
        let (app, _dir, cookie) = test_app().await;
        // 图片上限 10MB：超限必须在读取过程中就中断，而不是收完再判断
        let mut data = b"\x89PNG\r\n\x1a\n".to_vec();
        data.resize(10 * 1024 * 1024 + 1, 0);
        let (ct, body) = multipart("2026-12-13", "语文", "big.png", &data);
        let (status, value) = post_upload(&app, &cookie, ct, body).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{value}");
    }
}
