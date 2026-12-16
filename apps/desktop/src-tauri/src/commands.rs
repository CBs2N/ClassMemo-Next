//! 暴露给前端的 Tauri 命令。函数名与返回值结构是 IPC 契约，不可随意改。

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::app::CLIENT_VERSION;
use crate::client_update;
use crate::config::Config;
use crate::logging;
use crate::server;
use crate::state::{AppState, RuntimeInfo};
use crate::tray;
use crate::update::{self, CheckResult};
use crate::windows;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiState {
    client_update: Option<client_update::UpdateStatus>,
    client_version: &'static str,
    web_version: String,
    last_check: String,
    has_update: bool,
    auto_check: bool,
    auto_float: bool,
    float_mode: String,
    float_topmost: bool,
    float_opacity: f64,
    float_focus_mode: bool,
    float_simulate_day: u8,
    auto_start: bool,
    hide_in_fullscreen: bool,
    float_visible: bool,
    server_base: String,
}

#[tauri::command]
pub fn get_state(app: AppHandle, state: State<'_, AppState>) -> UiState {
    let cfg = state.config_snapshot().unwrap_or_else(|e| {
        logging::debug_log(&app, &format!("读取配置失败：{e}"));
        Config::default()
    });
    let rt = state.runtime_snapshot().unwrap_or_else(|e| {
        logging::debug_log(&app, &format!("读取运行状态失败：{e}"));
        RuntimeInfo::default()
    });
    let server_base = cfg.base();
    UiState {
        client_update: rt.client_update,
        client_version: CLIENT_VERSION,
        web_version: rt.web_version,
        last_check: rt.last_check,
        has_update: rt.has_update,
        auto_check: cfg.auto_check,
        auto_float: cfg.auto_float,
        float_mode: cfg.float_mode,
        float_topmost: cfg.float_topmost,
        float_opacity: cfg.float_opacity,
        float_focus_mode: cfg.float_focus_mode,
        float_simulate_day: cfg.float_simulate_day,
        auto_start: cfg.auto_start,
        hide_in_fullscreen: cfg.hide_in_fullscreen,
        float_visible: windows::float_visible(&app),
        server_base,
    }
}

#[tauri::command]
pub async fn check_web_update(app: AppHandle) -> Result<CheckResult, String> {
    let base = app.state::<AppState>().config_snapshot()?.base();
    server::validate_server_base(&base).map_err(|_| "请先保存合法的服务器地址".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        update::do_check(&app, state.inner())
    })
    .await
    .map_err(|e| format!("更新检查任务失败：{e}"))?
}

/// 检查客户端程序更新；有新版则自动把安装包下载到本机 updates 目录。
#[tauri::command]
pub async fn check_client_update(
    app: AppHandle,
    force: Option<bool>,
) -> Result<client_update::UpdateStatus, String> {
    let force = force.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || client_update::check_and_download(&app, force))
        .await
        .map_err(|e| format!("客户端更新检查失败：{e}"))?
}

/// 启动已下载的安装包（UAC 由安装程序自己申请）。
/// ACL 只允许本地窗口调用，这里再绑定 main 窗口和本地设置页 origin，防止远程页面伪造调用。
#[tauri::command]
pub fn install_client_update(
    app: AppHandle,
    window: tauri::WebviewWindow,
    path: String,
) -> Result<(), String> {
    if window.label() != windows::MAIN {
        return Err("仅本地设置页可以启动已下载的安装包".to_string());
    }
    let url = window.url().map_err(|e| format!("读取调用页面地址失败：{e}"))?;
    let local_app = url.scheme() == "tauri"
        || (matches!(url.scheme(), "http" | "https")
            && url
                .host_str()
                .map(|host| host.eq_ignore_ascii_case("tauri.localhost"))
                .unwrap_or(false));
    let local_dev = cfg!(debug_assertions)
        && app
            .config()
            .build
            .dev_url
            .as_ref()
            .map(|dev| server::same_origin(dev, &url))
            .unwrap_or(false);
    if !local_app && !local_dev {
        return Err("仅本地设置页可以启动已下载的安装包".to_string());
    }
    client_update::install(&app, &path)
}

/// 下载新版安装包到「下载」文件夹 → 呼出安装器 → 退出本程序。
///
/// `url` 给了就下这个包（下载页点“下载”时用），但地址必须是服务端清单里的那个安装包，
/// 下载后还要通过 SHA-256 校验；不给就走服务端版本比对下载。返回安装包最终路径。
#[tauri::command]
pub async fn client_download_and_install(
    app: AppHandle,
    url: Option<String>,
) -> Result<String, String> {
    let handle = app.clone();
    let target = tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let url = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
        let path = match url {
            Some(u) => client_update::download_to_downloads(&handle, &u)?,
            None => {
                let status = client_update::check_and_download(&handle, true)?;
                if !status.downloaded {
                    return Err(format!(
                        "没有可安装的新版本（服务端最新 {}）",
                        status.latest
                    ));
                }
                client_update::copy_to_downloads(&handle, std::path::Path::new(&status.path))?
            }
        };
        client_update::install(&handle, &path.to_string_lossy())?;
        Ok(path.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| format!("下载任务失败：{e}"))??;

    // 先让安装器起来，再退出本程序；否则安装器会提示“程序正在运行”。
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        app.exit(0);
    });
    Ok(target)
}

/// 只下载新版安装包到「下载」文件夹，不启动安装器、不退出。
/// 自动安装失败时前端用它兜底，避免“下载页点了没反应”。
#[tauri::command]
pub async fn client_download_only(app: AppHandle, url: Option<String>) -> Result<String, String> {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        client_update::download_only(&handle, url).map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| format!("下载任务失败：{e}"))?
}

/// 打开系统「下载」文件夹。
#[tauri::command]
pub fn client_open_downloads() -> Result<(), String> {
    client_update::open_downloads_folder()
}

#[tauri::command]
pub fn set_auto_check(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    state.save_change(&app, |c| c.auto_check = enabled)?;
    Ok(())
}

#[tauri::command]
pub fn set_auto_float(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    state.save_change(&app, |c| c.auto_float = enabled)?;
    Ok(())
}

#[tauri::command]
pub fn set_server_base(
    app: AppHandle,
    state: State<'_, AppState>,
    base: String,
) -> Result<(), String> {
    let cleaned = base.trim().trim_end_matches('/').to_string();
    // 先校验再落盘：非法地址不应该写进 config.json（写进去下次启动就再也连不上）
    server::validate_server_base(&cleaned)?;
    let mut changed = false;
    let snapshot = state.save_change(&app, |c| {
        let previous = c.base();
        c.server_base = cleaned;
        changed = previous != c.base();
        if changed {
            c.last_web_version.clear();
            c.last_entry.clear();
        }
    })?;
    if changed {
        *state.lock_runtime()? = RuntimeInfo::default();
    }

    windows::open_platform(&app, &state, true)?;
    if let Some(w) = app.get_webview_window(windows::FLOAT) {
        // 与 create_float_window 一样带 cache-buster，避免沿用上一个站点的缓存。
        let base = state.config_snapshot()?.base();
        let url = server::parse_url(&server::cache_buster(&server::join(&base, "float.html")))?;
        w.navigate(url).map_err(|e| e.to_string())?;
    } else if snapshot.auto_float {
        windows::create_float_window(&app, &snapshot)?;
    }
    if snapshot.auto_check {
        let update_app = app.clone();
        std::thread::spawn(move || crate::app::run_update_checks(update_app));
    }
    Ok(())
}

#[tauri::command]
pub fn open_ui(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    windows::open_platform(&app, &state, true)
}

#[tauri::command]
pub fn launcher_shown(app: AppHandle) {
    if let Some(w) = app.get_webview_window(windows::MAIN) {
        let _ = w.set_title("班级平台 · 设置");
    }
}

#[tauri::command]
pub fn float_show(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    windows::show_float(&app, &state)
}

#[tauri::command]
pub fn float_hide(app: AppHandle) -> Result<String, String> {
    windows::hide_float(&app)
}

#[tauri::command]
pub fn float_set_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: String,
    w: f64,
    h: f64,
) -> Result<(), String> {
    windows::set_float_mode(&app, &state, &mode, w, h)
}

#[tauri::command]
pub fn float_set_topmost(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    windows::set_float_topmost(&app, &state, enabled)
}

#[tauri::command]
pub fn float_set_opacity(
    app: AppHandle,
    state: State<'_, AppState>,
    value: f64,
) -> Result<(), String> {
    let value = if value.is_nan() {
        1.0
    } else {
        value.clamp(0.7, 1.0)
    };
    state.save_change(&app, |c| c.float_opacity = value)?;
    Ok(())
}

#[tauri::command]
pub fn float_set_focus_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    state.save_change(&app, |c| c.float_focus_mode = enabled)?;
    Ok(())
}

#[tauri::command]
pub fn float_set_simulate(
    app: AppHandle,
    state: State<'_, AppState>,
    day: u8,
) -> Result<(), String> {
    let day = if day > 5 { 0 } else { day };
    state.save_change(&app, |c| c.float_simulate_day = day)?;
    Ok(())
}

#[tauri::command]
pub fn float_set_auto_start(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    let previous = state.config_snapshot()?.auto_start;
    apply_auto_start(enabled)?;
    if let Err(e) = state.save_change(&app, |c| c.auto_start = enabled) {
        if previous != enabled {
            apply_auto_start(previous).map_err(|rollback| format!("{e}；恢复自启失败：{rollback}"))?;
        }
        return Err(e);
    }
    Ok(())
}

#[cfg(windows)]
fn apply_auto_start(enabled: bool) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ,
    };

    let exe = if enabled {
        Some(std::env::current_exe().map_err(|e| format!("获取程序路径失败：{e}"))?)
    } else {
        None
    };
    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let value_name: Vec<u16> = "ClassMemo".encode_utf16().chain(std::iter::once(0)).collect();
    let mut key = std::ptr::null_mut();
    let open_status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut key,
        )
    };
    if open_status != ERROR_SUCCESS {
        return Err(format!("打开开机自启注册表项失败：{open_status}"));
    }

    let status = if let Some(exe) = exe {
        let data: Vec<u16> = format!("\"{}\"", exe.to_string_lossy())
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            RegSetValueExW(
                key,
                value_name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr().cast::<u8>(),
                (data.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteValueW(key, value_name.as_ptr()) }
    };
    unsafe {
        RegCloseKey(key);
    }

    if status == ERROR_SUCCESS || (!enabled && status == ERROR_FILE_NOT_FOUND) {
        Ok(())
    } else {
        Err(format!("写入开机自启注册表项失败：{status}"))
    }
}

#[cfg(not(windows))]
fn apply_auto_start(_enabled: bool) -> Result<(), String> {
    Err("开机自启仅支持 Windows".to_string())
}

#[tauri::command]
pub fn float_report_status(
    app: AppHandle,
    title: String,
    tooltip: String,
) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(windows::FLOAT) {
        let _ = w.set_title(&title);
    }
    let tooltip: String = tooltip.chars().take(120).collect();
    if let Some(tray) = app.tray_by_id(tray::TRAY_ID) {
        let _ = tray.set_tooltip(Some(tooltip.as_str()));
    }
    Ok(())
}

#[tauri::command]
pub fn float_focus_show(
    app: AppHandle,
    _state: State<'_, AppState>,
    topmost: bool,
) -> Result<(), String> {
    windows::focus_show(&app, topmost)
}

#[tauri::command]
pub fn float_get_position(app: AppHandle) -> Result<Option<(f64, f64)>, String> {
    windows::get_float_position(&app)
}

#[tauri::command]
pub fn float_set_position(app: AppHandle, x: f64, y: f64) -> Result<(), String> {
    windows::set_float_position(&app, x, y)
}

/// 按增量移动浮窗：前端只传指针位移，Rust 在当前窗口位置上叠加并做边界钳制。
/// 避免高 DPI / 多屏下 screenX 与窗口逻辑坐标换算不一致导致的抽搐。
#[tauri::command]
pub fn float_move_by(app: AppHandle, dx: f64, dy: f64) -> Result<(), String> {
    if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
        return Ok(());
    }
    let Some((x, y)) = windows::get_float_position(&app)? else {
        return Ok(());
    };
    windows::set_float_position(&app, x + dx, y + dy)
}

#[tauri::command]
pub fn float_resize(app: AppHandle, w: f64, h: f64) -> Result<(), String> {
    windows::resize_float(&app, w, h)
}

#[tauri::command]
pub fn float_open_platform(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    windows::open_platform(&app, &state, true)
}

#[tauri::command]
pub fn float_open_settings(app: AppHandle) -> Result<(), String> {
    // 悬浮窗右键「设置…」→ 主窗口切到本地设置页
    windows::show_settings(&app)
}

#[tauri::command]
pub fn app_exit(app: AppHandle) {
    // 悬浮窗右键「退出」：真正结束进程（与托盘「退出」同义）
    windows::quit(&app);
}

#[tauri::command]
pub fn float_set_hide_in_fullscreen(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    windows::set_hide_in_fullscreen(&app, &state, enabled)
}
