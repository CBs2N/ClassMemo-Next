#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// 班级平台桌面端：Tauri 2 + Vue + Rust
// · 启动直接进入班级平台（主窗口），第二个 WebView 窗口显示课表悬浮窗（默认显示）
// · 悬浮窗页面是主站的 /float.html，与主站同域，共用 WebView2 的登录 cookie；
//   不再打包 71MB 的 .NET CourseFloat.exe，也不再起第二个运行时
// · 托盘控制悬浮窗显隐 / 回到设置 / 退出

mod app;
mod client_update;
// 当前桌面端命令实现位于 commands.rs；显式指定以避免与并存的 commands/mod.rs 歧义。
#[path = "commands.rs"]
mod commands;
mod config;
mod logging;
mod server;
mod state;
mod tray;
mod update;
mod windows;

use tauri::Manager;

/// 导航白名单：只放行「本地页面」与「当前配置的服务器」。
///
/// 主窗口/浮窗一旦被带去站外页面，那里的 JS 就能调用 IPC（下载并执行安装包），
/// 所以在导航层直接拦掉，而不是只靠命令层再校验。
fn nav_guard() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("nav-guard")
        .on_navigation(|webview, url| {
            let app = webview.app_handle();
            let host = url.host_str().unwrap_or("").to_ascii_lowercase();
            let no_userinfo = url.username().is_empty() && url.password().is_none();
            // 本地资源只放行 Tauri 自定义协议、固定的 WebView2 本地主机和空白页。
            // data/blob 可承载攻击者脚本，不属于导航白名单。
            if (url.scheme() == "tauri" && no_userinfo)
                || (matches!(url.scheme(), "http" | "https")
                    && host == "tauri.localhost"
                    && no_userinfo)
                || (url.scheme() == "about" && url.path() == "blank")
            {
                return true;
            }
            // 开发模式放行 devUrl（本地 vite）
            if cfg!(debug_assertions) {
                if let Some(dev) = app.config().build.dev_url.as_ref() {
                    if no_userinfo && server::same_origin(dev, url) {
                        return true;
                    }
                }
            }
            let Some(state) = app.try_state::<state::AppState>() else {
                return false;
            };
            let Ok(cfg) = state.config_snapshot() else {
                return false;
            };
            let Ok(base) = server::parse_url(&cfg.base()) else {
                return false;
            };
            let ok = no_userinfo && server::same_origin(&base, url);
            if !ok {
                logging::debug_log(app, &format!("已拦截导航到站外地址：{url}"));
            }
            ok
        })
        .build()
}

pub fn run() {
    tauri::Builder::default()
        // 单实例必须最先注册：第二个进程把命令行交给已运行进程后立即退出，
        // 由下面的回调把主窗口和课表浮窗唤回前台，避免重复进程产生两个浮窗。
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(state) = app.try_state::<state::AppState>() {
                if let Err(e) = windows::open_platform(app, &state, true) {
                    logging::debug_log(app, &format!("single-instance open platform failed: {e}"));
                }
                if let Err(e) = windows::show_float(app, &state) {
                    logging::debug_log(app, &format!("single-instance show float failed: {e}"));
                }
            } else {
                // 极早期回调尚未 manage AppState 时的兜底：只唤出现有窗口，绝不新建。
                if let Some(w) = app.get_webview_window(windows::MAIN) {
                    let _ = w.unminimize();
                    let _ = w.show();
                    let _ = w.set_focus();
                }
                if let Some(w) = app.get_webview_window(windows::FLOAT) {
                    let _ = w.show();
                }
            }
        }))
        // 导航白名单必须早于任何窗口创建生效
        .plugin(nav_guard())
        .setup(app::setup)
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::check_web_update,
            commands::check_client_update,
            commands::install_client_update,
            commands::client_download_and_install,
            commands::client_download_only,
            commands::client_open_downloads,
            commands::set_auto_check,
            commands::set_auto_float,
            commands::set_server_base,
            commands::open_ui,
            commands::launcher_shown,
            commands::float_show,
            commands::float_hide,
            commands::float_set_mode,
            commands::float_set_topmost,
            commands::float_set_opacity,
            commands::float_set_focus_mode,
            commands::float_set_simulate,
            commands::float_set_auto_start,
            commands::float_report_status,
            commands::float_focus_show,
            commands::float_get_position,
            commands::float_set_position,
            commands::float_move_by,
            commands::float_resize,
            commands::float_open_platform,
            commands::float_open_settings,
            commands::app_exit,
            commands::float_set_hide_in_fullscreen,
        ])
        .build(tauri::generate_context!())
        .expect("班级平台桌面端启动失败")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Err(e) = windows::save_config(app) {
                    logging::debug_log(app, &format!("退出时保存悬浮窗位置失败：{e}"));
                }
            }
        });
}

fn main() {
    run();
}
