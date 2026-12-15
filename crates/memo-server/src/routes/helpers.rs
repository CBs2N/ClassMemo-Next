//! 路由层公用的小工具。
//!
//! 这些是"每个接口都要用一点点"的重复逻辑，集中放这里，
//! 免得 142 个路由各写一遍。

use axum::Json;
use axum::extract::FromRequest;
use axum::http::Request;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use memo_core::model::{Db, User};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::{ApiError, ApiResult};
use crate::state::SharedState;

/// 宽松的 JSON body 提取器
///
/// 旧版用 `express.json()`：body 解析失败会返回 400。
/// 这里对"body 为空"和"字段缺失"都宽容（给 `Option` 用），
/// 但类型不对时报 400。
pub struct JsonBody<T>(pub T);

impl<T, S> FromRequest<S> for JsonBody<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request<axum::body::Body>, state: &S) -> Result<Self, Self::Rejection> {
        // 手工取 body，避免 axum 的默认 body limit 与 Content-Type 限制
        let bytes = axum::body::Bytes::from_request(req, state)
            .await
            .map_err(|_| ApiError::bad_request("请求体格式错误"))?;
        if bytes.is_empty() {
            // 空 body 当成 `{}`，让必填字段的校验自己报错（文案更准）
            let empty = serde_json::from_str::<T>("{}")
                .map_err(|_| ApiError::bad_request("请求参数格式错误"))?;
            return Ok(JsonBody(empty));
        }
        let value = serde_json::from_slice::<T>(&bytes)
            .map_err(|e| ApiError::bad_request(format!("请求参数格式错误：{e}")))?;
        Ok(JsonBody(value))
    }
}

/// 读一个字符串字段（空值视作缺省）
pub fn str_field(body: &Value, key: &str) -> String {
    body.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// 读一个原始字符串字段（**不 trim**，用于密码这类）
pub fn raw_str_field(body: &Value, key: &str) -> String {
    body.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// 读一个整数字段
pub fn i64_field(body: &Value, key: &str) -> Option<i64> {
    match body.get(key) {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

/// 读一个布尔字段
pub fn bool_field(body: &Value, key: &str) -> Option<bool> {
    match body.get(key) {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::String(s)) => match s.trim() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        },
        Some(Value::Number(n)) => n.as_i64().map(|i| i != 0),
        _ => None,
    }
}

/// 读一个浮点字段
pub fn f64_field(body: &Value, key: &str) -> Option<f64> {
    match body.get(key) {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

/// 读一个字符串数组字段
pub fn str_array_field(body: &Value, key: &str) -> Vec<String> {
    body.get(key)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 读一个整型数组字段
pub fn i64_array_field(body: &Value, key: &str) -> Vec<i64> {
    body.get(key)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_i64().or_else(|| v.as_str()?.trim().parse().ok()))
                .collect()
        })
        .unwrap_or_default()
}

/// 写一条操作日志
pub fn log(state: &SharedState, actor: &str, action: &str, target: &str, detail: &str) {
    let actor = actor.to_string();
    let action = action.to_string();
    let target = target.to_string();
    let detail = detail.to_string();
    // 日志失败不该阻断主流程
    let _ = state.store.mutate(move |db| {
        let id = db.next_id("audit_log");
        db.audit_log.push(memo_core::model::AuditLog {
            id,
            actor,
            action,
            target,
            detail,
            created_at: memo_core::time::now_str(),
            extra: Default::default(),
        });
        // 写完顺手裁剪（保留 7 天）
        //
        // 注意时区：`created_at` 是**本地墙上时间**（`2026/11/15 20:41:08`），
        // 必须先按本地时区转成真实 epoch 再和 UTC 的 cutoff 比。
        // 以前这里写成 `t.and_utc()`（把本地时间当 UTC），东八区会多留 8 小时，
        // 与 `maintenance::prune_logs` 的口径不一致。
        let cutoff = memo_core::time::now_ms()
            - memo_core::maintenance::LOG_KEEP_DAYS * 86_400_000;
        db.audit_log.retain(|l| {
            match memo_core::time::parse_local_time(&l.created_at) {
                Some(t) => memo_core::time::local_naive_to_ms(t) >= cutoff,
                None => true, // 解析不了的保留，别误删
            }
        });
    });
}

/// 当前全局游标
pub fn revision_of(state: &SharedState) -> i64 {
    state.store.read().revision
}

/// 广播一个事件给所有在线连接
pub fn broadcast(state: &SharedState, event_type: &str) {
    state.ws.broadcast(&json!({ "type": event_type, "revision": revision_of(state) }));
}

/// 广播一个带额外字段的事件
pub fn broadcast_with(state: &SharedState, event_type: &str, extra: Value) {
    let mut obj = json!({ "type": event_type, "revision": revision_of(state) });
    if let (Some(dst), Some(src)) = (obj.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    state.ws.broadcast(&obj);
}

// ---------------------------------------------------------------- ETag 条件请求

/// 只读 GET 的条件请求：按响应体算弱 ETag；`If-None-Match` 命中时回 304 空 body
///
/// 304 由外层中间件照常补上安全响应头，调用方不用自己拼。
pub fn etag_json(headers: &HeaderMap, body: Value) -> Response {
    let text = serde_json::to_string(&body).unwrap_or_else(|_| "null".to_string());
    let etag = weak_etag(text.as_bytes());
    let value = HeaderValue::from_str(&etag).ok();
    if if_none_match_hit(headers, &etag) {
        let mut res = StatusCode::NOT_MODIFIED.into_response();
        if let Some(v) = value {
            res.headers_mut().insert(header::ETAG, v);
        }
        return res;
    }
    let mut res = Response::new(axum::body::Body::from(text));
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    if let Some(v) = value {
        h.insert(header::ETAG, v);
    }
    res
}

/// 响应体 → 弱 ETag（sha256 前 16 位十六进制）
fn weak_etag(payload: &[u8]) -> String {
    let digest = Sha256::digest(payload);
    format!("W/\"{}\"", hex::encode(&digest[..8]))
}

/// `If-None-Match` 是否命中（弱比较：忽略 `W/` 前缀；`*` 命中任意）
fn if_none_match_hit(headers: &HeaderMap, etag: &str) -> bool {
    let Some(raw) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let want = etag.strip_prefix("W/").unwrap_or(etag);
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(|candidate| {
            let candidate = candidate.strip_prefix("W/").unwrap_or(candidate);
            candidate == "*" || candidate == want
        })
}

/// 统一的 `{ok: true}` 响应
pub fn ok() -> Json<Value> {
    Json(json!({ "ok": true }))
}

/// 统一的 `{ok: true, ...}` 响应
pub fn ok_with(extra: Value) -> Json<Value> {
    let mut obj = json!({ "ok": true });
    if let (Some(dst), Some(src)) = (obj.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    Json(obj)
}

/// 取用户对外显示名
pub fn display_name(user: &User) -> String {
    if user.display_name.is_empty() {
        user.username.clone()
    } else {
        user.display_name.clone()
    }
}

/// 用户在某个场景下的显示名（可切换昵称）
///
/// * `where = "wall"` 看 `nicknameWall`，`where = "dm"` 看 `nicknameDM`；
/// * 开关开了且有昵称 → 用昵称，否则用真名。
pub fn display_name_at(user: &User, where_: &str) -> String {
    let use_nickname = match where_ {
        "wall" => user.nickname_wall.unwrap_or(false),
        "dm" => user.nickname_dm.unwrap_or(false),
        _ => false,
    };
    if use_nickname {
        if let Some(n) = user.nickname.as_deref().filter(|s| !s.is_empty()) {
            return n.to_string();
        }
    }
    display_name(user)
}

/// 用户头像 URL；没上传过时返回空串，前端据此回退成名字首字。
pub fn avatar_url(user: &User) -> String {
    match user.avatar.as_deref().filter(|v| !v.is_empty()) {
        Some(v) => format!("/api/avatar/{}?v={}", user.id, v),
        None => String::new(),
    }
}

/// 读库
pub fn read_db(state: &SharedState) -> std::sync::RwLockReadGuard<'_, Db> {
    state.store.read()
}

/// 改库并落盘
pub fn mutate_db<T>(
    state: &SharedState,
    f: impl FnOnce(&mut Db) -> T,
) -> ApiResult<T> {
    state.store.mutate(f).map_err(ApiError::from)
}

/// 可失败事务：业务 `Err` 与落盘错误都会回滚，避免只回滚最外层 SQLite 错误。
pub fn try_mutate_db<T>(
    state: &SharedState,
    f: impl FnOnce(&mut Db) -> ApiResult<T>,
) -> ApiResult<ApiResult<T>> {
    state.store.try_mutate(f).map_err(ApiError::from)
}

/// 上传入口的 Content-Length 预检；没有该头的 chunked 请求由流式限额继续兜底。
pub fn check_content_length(headers: &HeaderMap, limit: usize) -> ApiResult<()> {
    let mut expected = None;
    for raw in headers.get_all(header::CONTENT_LENGTH) {
        let text = raw
            .to_str()
            .map_err(|_| ApiError::bad_request("Content-Length 无效"))?
            .trim();
        let length = text
            .parse::<u64>()
            .map_err(|_| ApiError::bad_request("Content-Length 无效"))?;
        if expected.is_some_and(|old| old != length) {
            return Err(ApiError::bad_request("Content-Length 不一致"));
        }
        expected = Some(length);
    }
    if expected.is_some_and(|length| length > limit as u64) {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "上传内容过大",
        ));
    }
    Ok(())
}

/// 为 multipart 同时装上预检与真实字节流限额。`DefaultBodyLimit` 本身并不约束
/// `Multipart` 的流式读取，因此还需要 `Limited` 包住 Body，覆盖未知字段和 chunked 上传。
pub fn prepare_multipart_request(
    req: &mut Request<axum::body::Body>,
    limit: usize,
) -> ApiResult<()> {
    check_content_length(req.headers(), limit)?;
    axum::extract::DefaultBodyLimit::max(limit).apply(req);
    let body = std::mem::take(req.body_mut());
    *req.body_mut() = axum::body::Body::new(http_body_util::Limited::new(body, limit));
    Ok(())
}

/// 判断是否 `YYYY-MM-DD`
pub fn is_ymd(s: &str) -> bool {
    memo_core::time::parse_ymd(s).is_some()
}

// ---------------------------------------------------------------- 密码散列

/// 在阻塞线程池里跑 bcrypt（cost 10 单次约 50-100ms）。
///
/// 绝不能在 async handler 里同步调用：axum 默认 worker 数 ≈ CPU 核数，
/// 开学季多人同时登录时会把所有 worker 占满，其他接口一起排队。
pub async fn hash_pwd_blocking(pwd: String) -> ApiResult<String> {
    tokio::task::spawn_blocking(move || memo_core::auth::hash_pwd(&pwd))
        .await
        .map_err(|_| ApiError::internal("密码散列失败"))?
        .map_err(|_| ApiError::internal("密码散列失败"))
}

/// 在阻塞线程池里校验密码；线程池异常按"不通过"处理（fail-closed）
pub async fn verify_pwd_blocking(pwd: String, hash: String) -> bool {
    tokio::task::spawn_blocking(move || memo_core::auth::verify_pwd(&pwd, &hash))
        .await
        .unwrap_or(false)
}

/// 未知账号专用：跑一次同量级的 bcrypt，抹平登录响应时间差
pub async fn verify_pwd_dummy_blocking(pwd: String) {
    let _ = tokio::task::spawn_blocking(move || memo_core::auth::verify_pwd_dummy(&pwd)).await;
}

/// 日期是否早于今天（过期判断用）
pub fn is_past(date: &str) -> bool {
    let today = memo_core::time::today_ymd();
    date < today.as_str()
}
