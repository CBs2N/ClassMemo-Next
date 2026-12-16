//! 启动编排：加载配置、注册共享状态、延迟导航 / 更新检查 / 建浮窗、装配托盘。

use std::time::Duration;
use tauri::{AppHandle, Manager};

use crate::config::{self, Config};
use crate::logging;
use crate::state::{AppState, HomeUrl};
use crate::{client_update, tray, update, windows};

/// 客户端版本号：唯一真相是仓库根 `version.json`，由 build.rs 注入
pub const CLIENT_VERSION: &str = env!("CLASSMEMO_VERSION");

/// 启动即进入班级平台；稍等一拍，等 WebView2 把首个本地页面挂好再导航
const NAV_DELAY: Duration = Duration::from_millis(350);
/// 等主窗口的 WebView2 完全就绪再建第二个窗口，避免初始化竞争
const FLOAT_DELAY: Duration = Duration::from_millis(1500);

pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let cfg = config::load(app.handle()).inspect_err(|e| {
        logging::debug_log(app.handle(), &format!("加载启动配置失败：{e}"));
    })?;
    // 设置页地址按当前构建模式解析，不能读取主窗口尚未提交的 about:blank。
    let home = windows::settings_url(app.handle()).ok();
    app.manage(HomeUrl::new(home));
    app.manage(AppState::new(cfg.clone()));

    windows::guard_main_window(app.handle());
    windows::spawn_fullscreen_watcher(app.handle().clone());
    schedule_startup(app.handle().clone(), cfg);
    let _ = tray::build(app.handle());
    Ok(())
}

fn schedule_startup(handle: AppHandle, cfg: Config) {
    std::thread::spawn(move || {
        std::thread::sleep(NAV_DELAY);
        let state = handle.state::<AppState>();
        if crate::server::validate_server_base(&cfg.base()).is_err() {
            // 首次启动或配置损坏：停在本地设置页，绝不导航、建浮窗或发更新请求。
            if let Err(e) = windows::show_settings(&handle) {
                logging::debug_log(&handle, &format!("show settings FAILED: {e}"));
            }
            return;
        }
        if let Err(e) = windows::open_platform(&handle, &state, false) {
            logging::debug_log(&handle, &format!("open platform FAILED: {e}"));
        }
        if cfg.auto_float {
            std::thread::sleep(FLOAT_DELAY);
            if let Err(e) = windows::create_float_window(&handle, &cfg) {
                logging::debug_log(&handle, &format!("auto float FAILED: {e}"));
            }
        }
        if cfg.auto_check {
            run_update_checks(handle.clone());
        }
    });
}

/// 启动时与首次保存服务器地址后共用的更新入口；调用方必须先校验服务器配置。
pub fn run_update_checks(handle: AppHandle) {
    let state = handle.state::<AppState>();
    if let Err(e) = update::do_check(&handle, &state) {
        logging::debug_log(&handle, &format!("启动更新检查失败：{e}"));
    }
    if let Err(e) = client_update::check_and_download(&handle, false) {
        logging::debug_log(&handle, &format!("客户端更新下载失败：{e}"));
    }
}
