//! 托盘图标与菜单：平台、悬浮窗显隐与显示偏好、设置、退出。

use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::logging;
use crate::state::AppState;
use crate::windows;

pub const TRAY_ID: &str = "main";

pub fn build(app: &AppHandle) -> Result<(), String> {
    let cfg = app
        .state::<AppState>()
        .config_snapshot()
        .unwrap_or_default();
    let menu = Menu::new(app).map_err(|e| e.to_string())?;
    let platform = MenuItem::with_id(app, "platform", "打开班级平台", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let show_item = MenuItem::with_id(app, "float_show", "显示课表悬浮窗", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let hide_item = MenuItem::with_id(app, "float_hide", "隐藏课表悬浮窗", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let cycle = MenuItem::with_id(app, "float_cycle", "切换模式", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let topmost = CheckMenuItem::with_id(
        app,
        "float_topmost",
        "窗口置顶",
        true,
        cfg.float_topmost,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let fullscreen = CheckMenuItem::with_id(
        app,
        "float_fullscreen",
        "全屏时隐藏任务栏信息",
        true,
        cfg.hide_in_fullscreen,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let settings = MenuItem::with_id(app, "settings", "设置", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    menu.append_items(&[
        &platform,
        &show_item,
        &hide_item,
        &cycle,
        &topmost,
        &fullscreen,
        &settings,
        &quit,
    ])
    .map_err(|e| e.to_string())?;

    let topmost_check = topmost.clone();
    let fullscreen_check = fullscreen.clone();
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("课表悬浮窗")
        .show_menu_on_left_click(false);
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder
        .on_menu_event(move |app, event| {
            let state = app.state::<AppState>();
            let r = match event.id.as_ref() {
                "platform" => windows::open_platform(app, &state, true),
                "float_show" => windows::show_float(app, &state).map(|_| ()),
                "float_hide" => windows::hide_float(app).map(|_| ()),
                "float_cycle" => state.config_snapshot().and_then(|cfg| {
                    let next = match cfg.float_mode.as_str() {
                        "detailed" => "compact",
                        "compact" => "minimal",
                        _ => "detailed",
                    };
                    let (w, h) = windows::size_of(next);
                    windows::set_float_mode(app, &state, next, w, h)
                }),
                "float_topmost" => state.config_snapshot().and_then(|cfg| {
                    let enabled = !cfg.float_topmost;
                    windows::set_float_topmost(app, &state, enabled)?;
                    topmost_check
                        .set_checked(enabled)
                        .map_err(|e| e.to_string())
                }),
                "float_fullscreen" => state.config_snapshot().and_then(|cfg| {
                    let enabled = !cfg.hide_in_fullscreen;
                    windows::set_hide_in_fullscreen(app, &state, enabled)?;
                    fullscreen_check
                        .set_checked(enabled)
                        .map_err(|e| e.to_string())
                }),
                "settings" => windows::show_settings(app),
                "quit" => {
                    windows::quit(app);
                    Ok(())
                }
                _ => Ok(()),
            };
            if let Err(e) = r {
                logging::debug_log(app, &format!("tray {}: {e}", event.id.as_ref()));
            }
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                let app = tray.app_handle();
                let state = app.state::<AppState>();
                if let Err(e) = windows::show_float(app, &state) {
                    logging::debug_log(app, &format!("tray left click: {e}"));
                }
            }
        })
        .build(app)
        .map_err(|e| e.to_string())?;
    Ok(())
}
