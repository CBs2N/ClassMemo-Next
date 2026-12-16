//! 统一的错误类型。
//!
//! 旧版所有错误响应都是 `{"error": "<中文文案>"}`，
//! 只有两处例外（登录门禁的 `needLogin`、日志维护中的 `maintenance`）。
//! 这里用一个 `ApiError` 把这些情况都表达出来，渲染时保证形状一致。

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

/// API 错误
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: String,
    /// 附加字段（如 `needLogin` / `maintenance`）
    pub extra: Option<Value>,
    /// 额外的响应头（如 `Retry-After`）
    pub headers: Vec<(axum::http::HeaderName, String)>,
}

impl ApiError {
    /// 构造一个错误
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        ApiError {
            status,
            message: message.into(),
            extra: None,
            headers: Vec::new(),
        }
    }

    /// 附加一个字段
    pub fn with_extra(mut self, key: &str, value: Value) -> Self {
        let mut extra = self.extra.take().unwrap_or_else(|| json!({}));
        if let Some(map) = extra.as_object_mut() {
            map.insert(key.to_string(), value);
        }
        self.extra = Some(extra);
        self
    }

    /// 附加一个响应头
    pub fn with_header(mut self, name: axum::http::HeaderName, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    /// 429 限流：带 `Retry-After` 头（秒）
    pub fn too_many_with_retry(msg: impl Into<String>, retry_after: u64) -> Self {
        Self::new(StatusCode::TOO_MANY_REQUESTS, msg).with_header(
            axum::http::header::RETRY_AFTER,
            retry_after.to_string(),
        )
    }

    // ---- 常用的快捷构造 ----

    /// 400 参数错误
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, msg)
    }
    /// 401 未登录
    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "未登录")
    }
    /// 401 未登录（登录门禁专用：带 `needLogin`）
    ///
    /// 前端靠 `needLogin` 把"没登录"和"接口出错"分开：
    /// 前者弹登录框，后者弹错误提示。
    pub fn unauthorized_with_need_login() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "请先登录后再使用")
            .with_extra("needLogin", serde_json::Value::Bool(true))
    }
    /// 403 权限不足
    pub fn forbidden() -> Self {
        Self::new(StatusCode::FORBIDDEN, "权限不足")
    }
    /// 403 权限不足（自定义文案）
    pub fn forbidden_with_message(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, msg)
    }
    /// 404 不存在
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, msg)
    }
    /// 409 冲突
    pub fn conflict(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, msg)
    }
    /// 409 乐观锁冲突：带 `conflict` / `rev`（当前存储版本）/ `revision`（全局游标）
    pub fn conflict_rev(msg: impl Into<String>, rev: i64, revision: i64) -> Self {
        Self::new(StatusCode::CONFLICT, msg)
            .with_extra("conflict", Value::Bool(true))
            .with_extra("rev", json!(rev))
            .with_extra("revision", json!(revision))
    }
    /// 429 频率限制
    pub fn too_many(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::TOO_MANY_REQUESTS, msg)
    }
    /// 500 内部错误
    pub fn internal(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, msg)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({ "error": self.message });
        if let (Some(extra), Some(map)) = (self.extra, body.as_object_mut()) {
            if let Some(extra_map) = extra.as_object() {
                for (k, v) in extra_map {
                    map.insert(k.clone(), v.clone());
                }
            }
        }
        let mut resp = (self.status, Json(body)).into_response();
        for (name, value) in self.headers {
            if let Ok(v) = axum::http::HeaderValue::from_str(&value) {
                resp.headers_mut().insert(name, v);
            }
        }
        resp
    }
}

/// 结果别名
pub type ApiResult<T> = Result<T, ApiError>;

/// 从存储错误转换
impl From<memo_core::StoreError> for ApiError {
    fn from(e: memo_core::StoreError) -> Self {
        tracing::error!("[store] {e}");
        ApiError::internal("数据保存失败")
    }
}
