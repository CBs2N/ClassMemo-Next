//! 班级门户 Web 后端（可执行入口）。
//!
//! 启动顺序（与旧版一致）：
//! 1. 打开数据文件（抢单实例锁）
//! 2. 跑启动期维护（裁剪、播种、迁移）
//! 3. 起 HTTP 服务 + WebSocket
//! 4. 起定时任务（备份、每日推送、附件过期清理）

use memo_core::config::Config;
use memo_server::{build_app, bootstrap, jobs, listen_addr};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "memo_server=info,tower_http=warn".into()),
        )
        .init();

    let config = Config::from_env();

    // 启动期配置体检：默认密钥只允许开发/显式豁免，生产直接拒绝启动
    if config.session_secret == memo_core::config::DEFAULT_SESSION_SECRET {
        let allow = cfg!(debug_assertions)
            || std::env::var("ALLOW_INSECURE_SESSION_SECRET").as_deref() == Ok("1");
        if !allow {
            eprintln!(
                "[启动失败] SESSION_SECRET 仍是默认值。请在 classmemo.env 配置随机串；\
                 开发环境可设 ALLOW_INSECURE_SESSION_SECRET=1。"
            );
            std::process::exit(1);
        }
        tracing::warn!(
            "[安全] 正在使用默认 SESSION_SECRET（仅开发/显式豁免）。生产环境请配置随机串。"
        );
    }
    if config.session_days > 365 {
        tracing::warn!(
            "[安全] SESSION_DAYS={} 超过一年，会话过期时间会被限制在 3650 天内",
            config.session_days
        );
    }

    // 1~2. 打开数据文件（抢不到锁就直接退出）+ 启动期维护
    let state = match bootstrap(&config) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[启动失败] {e}");
            std::process::exit(1);
        }
    };

    // 3. 组装并监听
    let app = build_app(state.clone());
    let addr = listen_addr(&config);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(
        "[启动] 班级门户后端已启动：http://{}:{}（版本 {}）",
        config.host,
        config.port,
        config.version
    );
    tracing::info!(
        "[启动] 数据库：{}（兼容旧路径 {}）",
        state.store.db_file().display(),
        config.db_path.display()
    );
    tracing::info!("[启动] 静态资源：{}", config.public_dir.display());

    // 4. 定时任务
    jobs::spawn_jobs(state.clone());

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    Ok(())
}

/// 收到 Ctrl+C / SIGTERM 时优雅退出
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
    tracing::info!("[退出] 收到停止信号，正在关闭…");
}
