//! 认证与鉴权。
//!
//! 用 axum 的 `FromRequestParts` extractor 表达"这个接口要什么权限"，
//! 权限判定集中在这里，路由里只写 `RequireLevel(2)` 这样的声明。

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use memo_core::auth;
use memo_core::model::User;
use memo_core::time;

use crate::error::ApiError;
use crate::state::SharedState;

/// Cookie 名
pub const COOKIE_NAME: &str = "session";

/// 从请求头里取 cookie 的值
pub fn cookie_value(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(axum::http::header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix(&format!("{name}=")) {
            return Some(percent_decode(v));
        }
    }
    None
}

/// 解码 `%XX`（cookie 里的中文昵称等）
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 当前登录用户（可能未登录）
///
/// 未登录时返回 `None`，**不报错** —— 登录门禁中间件会先处理未登录的情况。
pub async fn current_user(state: &SharedState, parts: &Parts) -> Option<User> {
    current_user_from_headers(state, &parts.headers).await
}

/// 只凭请求头找当前用户（中间件与路由用，避免拆 Parts）
pub async fn current_user_from_headers(
    state: &SharedState,
    headers: &axum::http::HeaderMap,
) -> Option<User> {
    let token = cookie_value(headers, COOKIE_NAME)?;
    let db = state.store.read();
    // 先按长度过滤（长度不同必然不等），再用常量时间比较 ——
    // `==` 会在第一个不同字节处短路返回，泄漏"前缀匹配了多长"。
    let session = db.sessions.iter().find(|s| {
        s.token.len() == token.len()
            && constant_time_eq::constant_time_eq(s.token.as_bytes(), token.as_bytes())
    })?;
    // 过期会话顺手删掉。
    // 解析失败 / 空串一律按"已过期"处理（fail-closed），否则坏数据等于永久有效。
    let expired = time::ms_from_iso(&session.expires_at).map_or(true, |e| e <= time::now_ms());
    if expired {
        let dead = session.token.clone();
        drop(db);
        // 清理过期会话是**非关键副作用**：清不掉也只是这条记录下次再被清一次
        // （会话本来就已过期，鉴权不会放行），不该让"未登录"的判定失败。
        // 所以不向上传播，但也不能 `let _ =` 静默吞掉 —— 记 debug 留痕。
        if let Err(e) = state.store.mutate(|db| {
            db.sessions.retain(|s| s.token != dead);
        }) {
            tracing::debug!("[auth] 清理过期会话失败：{e}");
        }
        return None;
    }
    db.users.iter().find(|u| u.id == session.user_id).cloned()
}

/// 需要登录
#[derive(Debug, Clone)]
pub struct RequireUser(pub User);

impl FromRequestParts<SharedState> for RequireUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, Self::Rejection> {
        match current_user(state, parts).await {
            Some(u) => Ok(RequireUser(u)),
            None => Err(ApiError::unauthorized()),
        }
    }
}

/// 需要最低角色等级
///
/// 等级：0 普通 / 1 管理员 / 2 超管。
///
/// 最低等级是**类型参数**（`RequireLevel<2>`）—— 权限要求写在路由签名里，
/// 一眼就能看出这个接口谁能调。
#[derive(Debug, Clone)]
pub struct RequireLevel<const MIN: i64>(pub User);

impl<const MIN: i64> FromRequestParts<SharedState> for RequireLevel<MIN> {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, Self::Rejection> {
        let user = current_user(state, parts)
            .await
            .ok_or_else(ApiError::unauthorized)?;
        if !auth::has_level(&user, MIN) {
            return Err(ApiError::forbidden());
        }
        Ok(RequireLevel(user))
    }
}

/// 需要"等级达标 **或** 有专项权限点"
///
/// 专项权限点由职位决定（当前只有"劳动委员"带 `duty` 权限点，level 0）。
#[derive(Debug, Clone)]
pub struct RequirePerm<const MIN: i64>(pub User);

impl<const MIN: i64> FromRequestParts<SharedState> for RequirePerm<MIN> {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, Self::Rejection> {
        let user = current_user(state, parts)
            .await
            .ok_or_else(ApiError::unauthorized)?;
        if !auth::has_perm(&user, PERM_DUTY, MIN) {
            return Err(ApiError::forbidden());
        }
        Ok(RequirePerm(user))
    }
}

/// 值日表的专项权限点（劳动委员专有）
pub const PERM_DUTY: &str = "duty";

/// 权限点的类型级名字：路由签名里写 `RequirePermOf<1, PermDuty>`，
/// 权限点就跟着类型走，不需要运行时字符串（也避免了写错名字没人发现）。
pub trait PermName {
    const NAME: &'static str;
}

macro_rules! perm_marker {
    ($ty:ident, $name:literal) => {
        #[derive(Debug, Clone, Copy)]
        pub struct $ty;
        impl PermName for $ty {
            const NAME: &'static str = $name;
        }
    };
}

perm_marker!(PermDuty, "duty");
perm_marker!(PermNotices, "manage_notices");
perm_marker!(PermSchedule, "manage_schedule");
perm_marker!(PermClientSettings, "manage_client_settings");

/// 需要「等级达标 **或** 持有指定权限点」——权限点由类型参数给出。
///
/// 与 `RequirePerm` 等价，但不再写死 `duty`；新权限点只要在
/// `memo_core::positions::PERMISSION_POINTS` 登记并加一个 marker 类型即可。
#[derive(Debug, Clone)]
pub struct RequirePermOf<const MIN: i64, P: PermName>(pub User, std::marker::PhantomData<P>);

impl<const MIN: i64, P: PermName> FromRequestParts<SharedState> for RequirePermOf<MIN, P> {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, ApiError> {
        let user = current_user(state, parts)
            .await
            .ok_or_else(ApiError::unauthorized)?;
        if !auth::has_perm(&user, P::NAME, MIN) {
            return Err(ApiError::forbidden_with_message(format!(
                "权限不足：需要「{}」权限或更高等级",
                memo_core::positions::perm_label(P::NAME)
            )));
        }
        Ok(RequirePermOf(user, std::marker::PhantomData))
    }
}

/// 需要电教委员（**按职位判定**，不是按等级）
///
/// 电教委员按职位判定；班主任虽然也是 level 2，但不属于该功能负责人。
///
/// 第一个字段是**功能名**，只用在 403 文案里（"权限不足：天气设置仅电教委员可访问"）。
/// extractor 拿不到路由信息，所以由 `feature_label_of()` 按路径反查。
#[derive(Debug, Clone)]
pub struct RequireElecAdmin(pub &'static str, pub User);

impl FromRequestParts<SharedState> for RequireElecAdmin {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, Self::Rejection> {
        let user = current_user(state, parts)
            .await
            .ok_or_else(ApiError::unauthorized)?;
        if !auth::has_position(&user, "电教委员") {
            let label = feature_label_of(parts.uri.path());
            return Err(ApiError::forbidden_with_message(format!(
                "权限不足：{label}仅电教委员可访问"
            )));
        }
        Ok(RequireElecAdmin(feature_label_of(parts.uri.path()), user))
    }
}

/// 按路径反查电教委员专属功能的名字（只用于错误文案）
pub fn feature_label_of(path: &str) -> &'static str {
    // `/api/messages/{id}` 是"删单条悄悄话"，但 axum 拿到的路径已经填好了真实 id
    // （如 `/api/messages/12`），所以按前缀 + 段数判断，不能写死 `:id`。
    if path.starts_with("/api/messages/") && path.split('/').count() == 4 {
        return "悄悄话管理";
    }
    if path.starts_with("/api/admin/dm-reports/") {
        return "悄悄话管理";
    }
    match path {
        "/api/admin/logs" => "操作日志",
        "/api/admin/raw-logs" => "原版日志",
        "/api/position-limits" => "职位名额",
        "/api/weather/settings" => "天气设置",
        "/api/client-download" => "客户端下载配置",
        "/api/home-layout" => "主页布局",
        "/api/admin/set-anon-code" => "匿名代号",
        "/api/ai-chat" | "/api/ai/test" | "/api/ai/context-preview" => "AI 管理",
        "/api/admin/astrbot-sessions" | "/api/admin/astrbot-sessions/clean" => "AI 管理",
        "/api/admin/dm-reports" => "悄悄话管理",
        _ => "该功能",
    }
}

/// 构造会话 Cookie
pub fn session_cookie(token: &str, max_age_ms: i64, secure: bool) -> String {
    let mut c = format!(
        "{COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}",
        max_age_ms / 1000
    );
    if secure {
        c.push_str("; Secure");
    }
    c
}

/// 清除会话 Cookie
pub fn clear_session_cookie() -> String {
    format!("{COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")
}
