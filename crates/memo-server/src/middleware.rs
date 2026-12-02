//! 中间件：安全响应头、CSRF 校验、登录门禁、缓存策略。
//!
//! 顺序与旧版一致，CSRF 插在登录门禁之前：
//! 1. 安全响应头 → 2. CSRF → 3. 登录门禁 → 4. 缓存策略 → 5. 路由
//!
//! 登录门禁必须在静态资源之前 —— 页面本身不需要登录，
//! 但 `/api/*` 除白名单外一律要登录。

use axum::extract::Request;
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::auth::{current_user_from_headers, COOKIE_NAME};
use crate::error::ApiError;
use crate::state::SharedState;

/// 登录门禁白名单（**6 条，不能少**）
///
/// 少了 `/api/client-download` 等，桌面客户端就无法在登录前检查更新。
pub const PUBLIC_API: [&str; 6] = [
    "/api/login",
    "/api/logout",
    "/api/me",
    "/api/meta",
    "/api/client-endpoint",
    "/api/client-download",
];

/// 不需要缓存的路径前缀
///
/// 响应里含聊天正文；`/api/wall` 也在这里，因为旧浏览器/代理缓存 GET
/// 会导致新留言"不显示"。
pub const NO_STORE_PATHS: [&str; 4] = [
    "/api/messages",
    "/api/messages/",
    "/api/admin/dm-reports",
    "/api/wall",
];

/// 安全响应头
///
/// CSP 允许内联脚本与内联样式（页面里本来就有，与旧版取舍一致），
/// 但脚本来源限定同源 —— 即使某天用户输入被拼进页面，也拿不到外链执行。
pub async fn security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        header::HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    h.insert(
        header::HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static(
            // connect-src 里的 ipc: / http(s)://ipc.localhost 是 Tauri v2 桌面端的 IPC 通道：
            // 浮窗（远程 /float.html）要靠它调 float_resize / start_dragging / float_* 命令，
            // 不放行时 invoke 会被 CSP 拦（拖不动、切模式尺寸不变、console 报 CSP 错误）。
            "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' https:; connect-src 'self' ws: wss: ipc: http://ipc.localhost https://ipc.localhost; frame-src https://music.163.com https://player.bilibili.com https://i.y.qq.com; object-src 'none'; base-uri 'self'; form-action 'self'",
        ),
    );
    // HSTS：只在 HTTPS 下被浏览器采纳，HTTP 下会被忽略，所以不加判断直接发。
    h.insert(
        header::HeaderName::from_static("strict-transport-security"),
        HeaderValue::from_static("max-age=31536000"),
    );
    res
}

/// 登录门禁
///
/// 未登录访问 `/api/*`（白名单除外）→ `401 {"error":"请先登录后再使用","needLogin":true}`。
pub async fn login_gate(
    axum::extract::State(state): axum::extract::State<SharedState>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();

    // 页面与静态资源不管
    if !path.starts_with("/api/") {
        return next.run(req).await;
    }
    // 白名单放行
    if PUBLIC_API.contains(&path.as_str()) {
        return next.run(req).await;
    }
    // 已登录放行
    if current_user_from_headers(&state, req.headers()).await.is_some() {
        return next.run(req).await;
    }
    ApiError::unauthorized_with_need_login().into_response()
}

/// CSRF 防护：校验 `Origin` / `Referer` 与 `Host` 同源
///
/// 只对会改数据的 `/api/*` 请求（POST/PUT/PATCH/DELETE）生效，包括 `/api/login` ——
/// 登录接口同样能被跨站利用（登录 CSRF：把受害者悄悄登进攻击者的账号）。
///
/// 两个头都没有 → **放行**：那是非浏览器客户端（curl、smoke 脚本、桌面端），
/// 浏览器发起的跨站写请求一定会带 `Origin`，所以这里不放宽任何真实的攻击面。
pub async fn csrf_guard(req: Request, next: Next) -> Response {
    use axum::http::Method;
    let guarded = {
        let method = req.method();
        req.uri().path().starts_with("/api/")
            && (method == Method::POST
                || method == Method::PUT
                || method == Method::PATCH
                || method == Method::DELETE)
    };
    if !guarded {
        return next.run(req).await;
    }

    // 没有来源头 = 非浏览器客户端，没法做 CSRF，放行
    let Some((scheme, origin)) = request_origin(&req) else {
        return next.run(req).await;
    };
    let same_origin = match request_host(&req) {
        Some(host) => same_site(&host, &origin, &scheme),
        // 取不到 Host（HTTP/1.1 不该出现）→ 宁可信其有，拒绝
        None => false,
    };
    // 微信内置浏览器打开网页时，来源头可能变成微信自己的壳域名
    // （Referer: https://servicewechat.com/.../page-frame.html），
    // 此时页面本身仍是我们的站点，放行；真实跨站页面带的是攻击者域名，仍会被上面的校验拒绝。
    let wechat_shell = is_wechat_webview(&req) && is_wechat_shell_origin(&origin);
    if !same_origin && !wechat_shell {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "跨站请求被拒绝" })),
        )
            .into_response();
    }
    next.run(req).await
}

/// 请求自身的 `host[:port]`（`Host` 头优先，HTTP/2 回落 URI authority）
fn request_host(req: &Request) -> Option<String> {
    if let Some(h) = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()) {
        let h = h.trim();
        if !h.is_empty() {
            return Some(h.to_ascii_lowercase());
        }
    }
    req.uri()
        .authority()
        .map(|a| a.as_str().to_ascii_lowercase())
}

/// 请求来源的 `host[:port]`：`Origin` 优先，其次 `Referer` 的 `scheme://host` 段
fn request_origin(req: &Request) -> Option<(String, String)> {
    if let Some(o) = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
    {
        let o = o.trim();
        // `Origin: null`（sandbox iframe / 某些重定向）没有可比对的 host
        if !o.is_empty() && !o.eq_ignore_ascii_case("null") {
            return origin_parts(o);
        }
    }
    let r = req
        .headers()
        .get(header::REFERER)
        .and_then(|v| v.to_str().ok())?
        .trim();
    if r.is_empty() {
        return None;
    }
    origin_parts(r)
}

/// 同源判断：主机名必须一致；端口按来源 scheme 的默认端口归一。
///
/// 反向代理常把 Host 改写成 `域名:443`，而浏览器 Origin 里不带默认端口，
/// 直接比字符串会把正常请求误判成跨站，这里做端口归一再比。
fn same_site(host: &str, origin: &str, scheme: &str) -> bool {
    if host.trim().eq_ignore_ascii_case(origin.trim()) {
        return true;
    }
    let split = |s: &str| -> Option<(String, Option<u16>)> {
        let s = s.trim().to_ascii_lowercase();
        if s.is_empty() {
            return None;
        }
        if let Some((h, p)) = s.rsplit_once(':') {
            if let Ok(port) = p.parse::<u16>() {
                return Some((h.trim_matches(['[', ']']).to_string(), Some(port)));
            }
        }
        Some((s.trim_matches(['[', ']']).to_string(), None))
    };
    let (hn, hp) = match split(host) {
        Some(v) => v,
        None => return false,
    };
    let (on, op) = match split(origin) {
        Some(v) => v,
        None => return false,
    };
    if hn != on {
        return false;
    }
    let default_port: u16 = if scheme.eq_ignore_ascii_case("https") {
        443
    } else {
        80
    };
    hp.unwrap_or(default_port) == op.unwrap_or(default_port)
}

/// 微信内置浏览器的 User-Agent 标记
fn is_wechat_webview(req: &Request) -> bool {
    req.headers()
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|ua| ua.contains("MicroMessenger"))
        .unwrap_or(false)
}

/// 微信 WebView 壳自身的来源域名（不是用户站点，也不是攻击者页面）
fn is_wechat_shell_origin(origin: &str) -> bool {
    matches!(
        origin,
        "servicewechat.com" | "weixin.qq.com" | "wx.qq.com" | "wechat.com"
    )
}

/// 从 `scheme://host[:port]/path` 里取出 (scheme, host[:port])
fn origin_parts(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?.trim();
    let authority = authority.rsplit('@').next()?.trim();
    if authority.is_empty() {
        return None;
    }
    Some((
        scheme.to_ascii_lowercase(),
        normalize_authority(authority),
    ))
}

/// 从 `scheme://host[:port]/path` 里取出 `host[:port]`（scheme 不参与比较）。
/// 生产代码走 `origin_parts`；这里保留给单元测试验证 authority 归一。
#[cfg(test)]
fn origin_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?.trim();
    let authority = authority.rsplit('@').next()?.trim();
    if authority.is_empty() {
        return None;
    }
    Some(normalize_authority(authority))
}

/// 统一 authority 写法：小写、去掉默认端口（80/443）
fn normalize_authority(a: &str) -> String {
    let a = a.trim().to_ascii_lowercase();
    // IPv6 字面量：`[::1]:8080`
    if let Some(rest) = a.strip_prefix('[') {
        if let Some((host, port)) = rest.split_once("]:") {
            let h = format!("[{host}]");
            return match port {
                "80" | "443" => h,
                _ => format!("{h}:{port}"),
            };
        }
        return a;
    }
    match a.rsplit_once(':') {
        Some((h, "80")) | Some((h, "443")) => h.to_string(),
        _ => a,
    }
}

/// 缓存策略
///
/// * HTML 页面 → `no-cache`（页面 URL 带 `?v=版本号`，靠这个强制刷新）
/// * 敏感 API → `no-store, no-cache, must-revalidate`
pub async fn cache_policy(req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let mut res = next.run(req).await;

    if path.ends_with(".html") || path == "/" {
        res.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache"),
        );
    }
    if NO_STORE_PATHS
        .iter()
        .any(|p| path == *p || path.starts_with(p))
    {
        res.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store, no-cache, must-revalidate"),
        );
        res.headers_mut()
            .insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    }
    res
}

/// 判断请求是否应被重定向到登录页（保留原地址）
pub fn wants_login(status: StatusCode) -> bool {
    status == StatusCode::UNAUTHORIZED
}

/// Cookie 名导出（给中间件用）
pub const _COOKIE: &str = COOKIE_NAME;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_store_paths_use_prefix_match() {
        assert!(NO_STORE_PATHS.iter().any(|p| "/api/messages/abc".starts_with(p)));
        assert!(NO_STORE_PATHS.iter().any(|p| "/api/wall/1".starts_with(p)));
    }

    #[test]
    fn same_site_ignores_default_port() {
        // 反代把 Host 写成 域名:443，浏览器 Origin 不带端口 —— 应算同源
        assert!(same_site("example.com:443", "example.com", "https"));
        assert!(same_site("example.com", "example.com", "https"));
        assert!(same_site("example.com:3000", "example.com:3000", "http"));
        // 主机名不同 → 跨站
        assert!(!same_site("evil.com", "example.com", "https"));
        // 端口不同 → 跨站
        assert!(!same_site("example.com:3000", "example.com", "https"));
    }

    #[test]
    fn origin_host_drops_scheme_and_path() {
        assert_eq!(origin_host("https://a.com/x/y?z=1").as_deref(), Some("a.com"));
        assert_eq!(origin_host("http://a.com:8080/").as_deref(), Some("a.com:8080"));
        // 没有 scheme 的串不算来源
        assert!(origin_host("a.com/x").is_none());
    }

    #[test]
    fn wechat_shell_origin_is_recognized() {
        assert!(is_wechat_shell_origin("servicewechat.com"));
        assert!(is_wechat_shell_origin("weixin.qq.com"));
        assert!(!is_wechat_shell_origin("evil.com"));
        assert!(!is_wechat_shell_origin("example.com"));
    }

    #[test]
    fn normalize_authority_strips_default_ports() {
        assert_eq!(normalize_authority("A.com:443"), "a.com");
        assert_eq!(normalize_authority("a.com:80"), "a.com");
        assert_eq!(normalize_authority("a.com:8080"), "a.com:8080");
        assert_eq!(normalize_authority("[::1]:443"), "[::1]");
        assert_eq!(normalize_authority("[::1]:8080"), "[::1]:8080");
    }
}
