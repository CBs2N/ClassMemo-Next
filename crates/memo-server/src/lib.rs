//! 班级门户 Web 后端（库）。
//!
//! 二进制入口在 `main.rs`；这里导出各层，方便集成测试直接调用。

pub mod auth;
pub mod error;
pub mod jobs;
pub mod middleware;
pub mod routes;
pub mod state;
pub mod ws;

use std::net::SocketAddr;
use std::sync::Arc;

use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use memo_core::config::Config;
use memo_core::store::Store;
use tower_http::compression::CompressionLayer;
use tower_http::services::ServeDir;

use crate::state::{AppState, SharedState};

/// 组装 HTTP 应用（路由 + 中间件 + 静态资源 + WebSocket）
pub fn build_app(state: SharedState) -> Router {
    let public_dir = state.config.public_dir.clone();
    // 静态资源挂根路径；命中文件直接返回，没命中继续走 API 路由。
    // SPA 支持：GET 且路径不含扩展名、也不是 /api 与 /ws 时，回退 index.html（前端路由深链接可用）。
    let index_dir = public_dir.clone();
    // 每次深链接回退都重新读 index.html。
    // 不能启动时缓存：前端 dist 替换后进程没重启时，/messages 这类深链接
    // 会继续返回旧 index，引用旧 assets，用户看到的就是「修复没生效」。
    // index.html 只有几百字节，深链接请求量很低，这点 IO 换来部署即时生效。
    // 注意用 `.fallback()` 而不是 `.not_found_service()`：后者会把 fallback 的响应
    // 状态强行改回 404（它是给"自定义 404 页面"用的），SPA 首页就会变成 404 + 正文。
    let static_files = ServeDir::new(&public_dir).fallback(tower::service_fn(
        move |req: axum::http::Request<axum::body::Body>| {
            let index_dir = index_dir.clone();
            async move {
                let index_bytes = std::fs::read(index_dir.join("index.html"))
                    .ok()
                    .map(bytes::Bytes::from);
                Ok::<_, std::convert::Infallible>(spa_fallback(req, index_bytes.as_ref()))
            }
        },
    ));

    Router::new()
        // WebSocket 挂在 /ws
        .route("/ws", get(ws::handler))
        // 业务路由
        .merge(routes::router(state.clone()))
        // 静态资源（放在 API 之后：未命中的路径才会落到这里）
        .fallback_service(static_files)
        // 中间件：axum 的 layer 是「后加的在外层」，请求从最后一个 layer 往里走。
        // 顺序（外 → 内）：安全头 → body 上限 → 压缩 → 缓存 → CSRF → 登录门禁 → 路由
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::login_gate,
        ))
        // CSRF：写操作校验 Origin/Referer 同源（无 Origin 的非浏览器客户端放行）
        .layer(axum::middleware::from_fn(middleware::csrf_guard))
        .layer(axum::middleware::from_fn(middleware::cache_policy))
        .layer(CompressionLayer::new())
        // JSON body 上限 12MB（与旧版 express.json({limit:'12mb'}) 对齐；
        // 附件上传路由各自用 DefaultBodyLimit::max(...) 覆盖成 100MB）
        // 上限值集中定义在 routes::helpers::JSON_BODY_MAX，避免两处数字对不上。
        .layer(axum::extract::DefaultBodyLimit::max(
            crate::routes::helpers::JSON_BODY_MAX,
        ))
        // 安全响应头放在**最外层**：401/403/500 这些由内层中间件直接返回的响应
        // 也必须带上 nosniff / CSP / HSTS。以前它在最内层，错误响应全都没有头。
        .layer(axum::middleware::from_fn(middleware::security_headers))
        .with_state(state)
}

/// SPA 深链接回退：页面路由（如 /messages）在磁盘上没有对应文件，返回 index.html 交给前端路由。
/// 数据接口与缺失的静态资源仍返回 404。
fn spa_fallback(
    req: axum::http::Request<axum::body::Body>,
    index_bytes: Option<&bytes::Bytes>,
) -> axum::response::Response {
    let path = req.uri().path().to_string();
    let last = path.rsplit('/').next().unwrap_or("");
    let is_page = req.method() == axum::http::Method::GET
        && !last.contains('.')
        && !path.starts_with("/api")
        && path != "/ws"
        && !path.starts_with("/downloads");
    if is_page {
        if let Some(bytes) = index_bytes {
            return (
                [
                    (
                        axum::http::header::CONTENT_TYPE,
                        "text/html; charset=utf-8",
                    ),
                    (axum::http::header::CACHE_CONTROL, "no-cache"),
                ],
                bytes.clone(),
            )
                .into_response();
        }
    }
    axum::http::StatusCode::NOT_FOUND.into_response()
}

/// 打开数据文件、跑启动期维护、组装状态
pub fn bootstrap(config: &Config) -> anyhow::Result<SharedState> {
    let store = Store::open(&config.db_path)?;
    {
        let mut db = store.write();
        memo_core::maintenance::run_startup_maintenance(&mut db, chrono::Local::now());
        store.persist(&mut db)?;
    }
    Ok(Arc::new(AppState::new(store, config.clone())))
}

/// 监听地址
pub fn listen_addr(config: &Config) -> SocketAddr {
    format!("{}:{}", config.host, config.port)
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], config.port)))
}
