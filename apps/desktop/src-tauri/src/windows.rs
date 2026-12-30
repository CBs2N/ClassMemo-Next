//! 主窗口与课表悬浮窗的全部窗口操作：导航、设置页、显隐、尺寸、置顶。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

use crate::config::Config;
use crate::logging;
use crate::server;
use crate::state::{AppState, HomeUrl};

pub const MAIN: &str = "main";
pub const FLOAT: &str = "float";

/// 浮窗样式兜底补丁：注入到浮窗 WebView 的每个文档。
/// 浮窗页面是远程 /float.html，服务器 dist 未更新时用户看到的仍是旧版
/// （带 6px 透明边 + 弥散阴影、红色系配色），这里在客户端强制：
///   1. 无透明边 / 无阴影（老版 WPF AllowsTransparency 的卡片观感，去掉「框」）；
///   2. 老版 WPF 色板（上课紫 / 课间·自习橙 / 课前蓝 / 放学灰 / 无课浅灰）。
/// 新版页面前瞻兼容：新版本身已是这套值，注入同值 !important 不产生差异。
const FLOAT_STYLE_PATCH: &str = r#"
(() => {
  const css = `
.wrap{padding:0!important;display:inline-block!important}
.card{box-shadow:none!important}
.ctx-menu{box-shadow:none!important}
.dot.class{background:#6B21A8!important}
.remain.class,.minimal-remain.class,.dot.class{color:#6B21A8!important}
.progress i.class{background:#6B21A8!important}
.dot.study{background:#FF9500!important}
.remain.study,.minimal-remain.study,.dot.study{color:#FF9500!important}
.progress i.study{background:#FF9500!important}
.dot.break{background:#FF9500!important}
.remain.break,.minimal-remain.break,.dot.break{color:#FF9500!important}
.progress i.break{background:#FF9500!important}
.dot.before{background:#0A84FF!important}
.remain.before,.minimal-remain.before,.dot.before{color:#0A84FF!important}
.progress i.before{background:#0A84FF!important}
.dot.done{background:#8E8E93!important}
.remain.done,.minimal-remain.done,.dot.done{color:#8E8E93!important}
.progress i.done{background:#8E8E93!important}
.dot.none{background:#B8BDC3!important}
.remain.none,.minimal-remain.none,.dot.none{color:#B8BDC3!important}
.progress i.none{background:#B8BDC3!important}
`;
  const apply = () => {
    if (document.getElementById('classmemo-float-style-patch')) return;
    const el = document.createElement('style');
    el.id = 'classmemo-float-style-patch';
    el.textContent = css;
    (document.head || document.documentElement).appendChild(el);
  };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', apply);
  else apply();
})();
"#;

/// 悬浮窗离屏幕边缘的间距（逻辑像素，使用时乘缩放系数）
const FLOAT_MARGIN: f64 = 24.0;
/// 全屏时是否已把浮窗从任务栏隐藏（只动任务栏条目，不动窗口本身）
static TASKBAR_HIDDEN_BY_FULLSCREEN: AtomicBool = AtomicBool::new(false);
/// 用户主动点了「隐藏到托盘」：专注模式/全屏恢复都不得擅自弹回来
static FLOAT_MANUALLY_HIDDEN: AtomicBool = AtomicBool::new(false);
/// 串行化浮窗创建，避免启动线程与托盘/设置同时创建出两个同名 WebView。
static FLOAT_CREATE_LOCK: Mutex<()> = Mutex::new(());
/// 只记录本进程主动导航主窗口的结果，避免在 UI 线程同步查询 WebView URL。
static MAIN_ON_PLATFORM: AtomicBool = AtomicBool::new(false);
/// 真正退出程序时放行主窗口 close，避免「关闭窗口 = 隐藏」把退出流程卡住。
static APP_QUITTING: AtomicBool = AtomicBool::new(false);

/// 三种显示档位对应的窗口尺寸初值（与前端 FloatView 的 MODE_SIZE 一致；
/// 挂载后前端会用 float_resize 按内容实测高度校准，这里只负责避免首帧闪烁）
pub fn size_of(mode: &str) -> (f64, f64) {
    // 宽度与老版 WPF `ApplyModeWidth` 完全一致：详细 256 / 精简 250 / 极简 98。
    // 窗口 = 卡片本体（老版 AllowsTransparency 真透明，没有额外透明边/阴影），
    // 高度只是建窗初值，挂载后前端用 `float_resize` 按内容实测校准（老版走 SizeToContent）。
    match mode {
        "compact" => (250.0, 74.0),
        "minimal" => (98.0, 56.0),
        _ => (256.0, 94.0),
    }
}

/// 本地设置页（嵌入的 launcher UI）地址。
/// 不能用「主窗口创建时的 w.url()」：那时首个导航尚未提交，拿到的是 about:blank，
/// 托盘/浮窗「设置」就会把主窗口导航成白屏。这里直接按 Tauri 的本地协议规则构造。
pub fn settings_url(_app: &AppHandle) -> Result<tauri::Url, String> {
    #[cfg(debug_assertions)]
    if let Some(url) = &_app.config().build.dev_url {
        return server::parse_url(url.as_str());
    }
    let raw = if cfg!(any(windows, target_os = "android")) {
        "http://tauri.localhost/index.html"
    } else {
        "tauri://localhost/index.html"
    };
    server::parse_url(raw)
}

/// 把浮窗裁剪成圆角矩形（圆角半径 12 逻辑 px，与老版 WPF CornerRadius=12 一致）。
/// DWM 透明只负责窗口背景，**圆角外的窗口矩形、顶部 1px 白边、右侧突出区域**
/// 都必须用 HRGN 才能真正去掉（区域外 Windows 一律不绘制）。
/// 在创建、float_resize、float_set_mode 改变尺寸后都要重设（HRGN 不随窗口自动更新）。
#[cfg(windows)]
pub fn apply_float_shape(win: &WebviewWindow) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        ClientToScreen, CreateRoundRectRgn, DeleteObject, SetWindowRgn,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};
    let Ok(raw) = win.hwnd() else { return };
    let hwnd = raw.0 as *mut core::ffi::c_void;
    let scale = win.scale_factor().unwrap_or(1.0);
    let r = (24.0 * scale).round() as i32;
    unsafe {
        // 只保留「内容区」圆角：outer 比 client 大出的那一圈（右 16px / 下 8px 的
        // 窗口外框）必须裁掉，否则会被填成白色、变成「旁边的新框」。
        let mut rc: RECT = std::mem::zeroed();
        if GetClientRect(hwnd, &mut rc) == 0 {
            return;
        }
        let mut pt: POINT = std::mem::zeroed();
        if ClientToScreen(hwnd, &mut pt) == 0 {
            return;
        }
        let mut wr: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut wr) == 0 {
            return;
        }
        let ox = pt.x - wr.left;
        let oy = pt.y - wr.top;
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        if w <= 0 || h <= 0 {
            return;
        }
        let rgn = CreateRoundRectRgn(ox, oy, ox + w, oy + h, r, r);
        if rgn.is_null() {
            return;
        }
        // SetWindowRgn 成功后区域归系统所有；只有失败才需要自己 DeleteObject。
        if SetWindowRgn(hwnd, rgn, 1) == 0 {
            DeleteObject(rgn);
        }
    }
}

#[cfg(not(windows))]
pub fn apply_float_shape(_win: &WebviewWindow) {}

/// 浮窗所在显示器的工作区（排除任务栏），物理像素 (x, y, w, h)。
/// 位置记忆与默认定位都按工作区钳制，多显示器下跟随浮窗当前所在屏，
/// 避免盖住任务栏 / 在小分辨率屏幕上溢出。
#[cfg(windows)]
fn float_work_area(win: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let Ok(raw) = win.hwnd() else { return None };
    let hwnd = raw.0 as *mut core::ffi::c_void;
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if mon.is_null() {
            return None;
        }
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return None;
        }
        let rc = mi.rcWork;
        Some((rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top))
    }
}

#[cfg(not(windows))]
fn float_work_area(_win: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    None
}

/// 统一的主窗口获取入口，避免各处重复写 label 与错误文案。
pub fn main_window(app: &AppHandle) -> Result<WebviewWindow, String> {
    app.get_webview_window(MAIN)
        .ok_or_else(|| "找不到主窗口".to_string())
}

/// 关闭主窗口只隐藏，不销毁。
/// 销毁后托盘「打开班级平台」和双击快捷方式都拿不到窗口，只能整个退出重开；
/// 隐藏则保留 WebView 会话（登录态）和全部窗口状态，随时可以 show 回来。
pub fn guard_main_window(app: &AppHandle) {
    let Some(win) = app.get_webview_window(MAIN) else {
        return;
    };
    let hide_on_close = win.clone();
    win.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            if APP_QUITTING.load(Ordering::Acquire) {
                return;
            }
            api.prevent_close();
            let _ = hide_on_close.hide();
        }
    });
}

/// 主窗口当前是否停在班级平台（而不是本地设置页）——决定要不要刷新网页
pub fn main_window_on_platform(_app: &AppHandle, _base: &str) -> bool {
    MAIN_ON_PLATFORM.load(Ordering::Acquire)
}

pub fn open_platform(app: &AppHandle, state: &AppState, focus: bool) -> Result<(), String> {
    let base = state.config_snapshot()?.base();
    if server::validate_server_base(&base).is_err() {
        return show_settings(app);
    }
    let w = main_window(app)?;
    // 托盘「打开班级平台」必须在最小化/隐藏到任务栏后也能拉回前台：
    // 顺序固定 unminimize → show →（仅不在平台页时）navigate → focus，
    // 单步失败只记日志，不中断后续还原步骤。
    if let Err(e) = w.unminimize() {
        logging::debug_log(app, &format!("open_platform unminimize failed: {e}"));
    }
    if let Err(e) = w.show() {
        logging::debug_log(app, &format!("open_platform show failed: {e}"));
    }
    // 已停在班级平台页时不重复 navigate，避免无谓整页重载导致「看起来没反应」。
    if !main_window_on_platform(app, &base) {
        let url = server::parse_url(&server::join(&base, ""))?;
        w.navigate(url).map_err(|e| e.to_string())?;
        MAIN_ON_PLATFORM.store(true, Ordering::Release);
        let _ = w.set_title("班级平台");
    }
    if focus {
        if let Err(e) = w.set_focus() {
            logging::debug_log(app, &format!("open_platform set_focus failed: {e}"));
        }
        #[cfg(windows)]
        {
            // WebView2 下 set_focus 偶尔无法真正置前，Win32 兜底（失败忽略）。
            use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
            if let Ok(raw) = w.hwnd() {
                unsafe {
                    SetForegroundWindow(raw.0 as *mut core::ffi::c_void);
                }
            }
        }
    }
    Ok(())
}

pub fn show_settings(app: &AppHandle) -> Result<(), String> {
    let url = app.state::<HomeUrl>().get()?;
    let w = main_window(app)?;
    let _ = w.show();
    let _ = w.unminimize();
    w.navigate(url).map_err(|e| e.to_string())?;
    MAIN_ON_PLATFORM.store(false, Ordering::Release);
    let _ = w.set_title("班级平台 · 设置");
    let _ = w.set_focus();
    Ok(())
}

/// 版本变化时带 cache-buster 重新导航；index.html 是 no-cache，重新加载即最新 assets。
pub fn reload_web_window(app: &AppHandle, base: &str) {
    if !main_window_on_platform(app, base) {
        return;
    }
    if let Some(w) = app.get_webview_window(MAIN) {
        let url = server::cache_buster(&server::join(base, ""));
        if let Ok(u) = server::parse_url(&url) {
            let _ = w.navigate(u);
        }
    }
}

/// 浮窗是独立的 WebView，主窗口重载不会带上它 —— 只刷主窗口的话，
/// 浮窗还停在旧 JS 上（旧版本里已修掉的 bug 依旧存在）。
/// 浮窗在设置页/隐藏状态下也照样导航，用户下次显示就是新版本。
pub fn reload_float_window(app: &AppHandle, base: &str) {
    if let Some(w) = app.get_webview_window(FLOAT) {
        let url = server::cache_buster(&server::join(base, "float.html"));
        if let Ok(u) = server::parse_url(&url) {
            let _ = w.navigate(u);
        }
    }
}

pub fn float_visible(app: &AppHandle) -> bool {
    app.get_webview_window(FLOAT)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

pub fn save_config(app: &AppHandle) -> Result<(), String> {
    app.state::<AppState>().save_change(app, |_| {})?;
    Ok(())
}

pub fn quit(app: &AppHandle) {
    APP_QUITTING.store(true, Ordering::Release);
    if let Err(e) = save_config(app) {
        logging::debug_log(app, &format!("退出时保存悬浮窗位置失败：{e}"));
    }
    app.exit(0);
}

/// 创建课表悬浮窗。默认右上角、无边框、置顶、默认可见。
/// 用外部 URL（主站 /float.html）而不是本地资源，这样和主窗口共享 WebView2 的 cookie。
pub fn create_float_window(app: &AppHandle, cfg: &Config) -> Result<(), String> {
    server::validate_server_base(&cfg.base()).map_err(|_| "请先保存合法的服务器地址".to_string())?;
    let _create_guard = FLOAT_CREATE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if app.get_webview_window(FLOAT).is_some() {
        return Ok(());
    }
    let (w, h) = size_of(&cfg.float_mode);
    // 带 cache-buster：WebView2 会缓存 float.html，不加的话更新浮窗页面后
    // 用户看到的还是旧版（旧 JS 里可能还有已被修掉的 bug）。
    let target = server::parse_url(&server::cache_buster(&cfg.float_url()))?;

    let win = WebviewWindowBuilder::new(app, FLOAT, WebviewUrl::External(target))
        .title("课表悬浮窗")
        .inner_size(w, h)
        .decorations(false)
        // 窗口透明：卡片是圆角的，窗口矩形本体必须隐身，
        // 否则卡片下面会多出一整块白色方框（透明前提是 float.html 的 body 保持透明背景）
        .transparent(true)
        // 注入样式兜底补丁：线上 dist 未更新（旧版页面）时同样无框、老版色板。
        .initialization_script(FLOAT_STYLE_PATCH)
        .always_on_top(cfg.float_topmost)
        .skip_taskbar(false)
        .resizable(false)
        .visible(true)
        .build()
        .map_err(|e| {
            logging::debug_log(app, &format!("create float FAILED: {e}"));
            e.to_string()
        })?;
    logging::debug_log(app, "create float OK");
    TASKBAR_HIDDEN_BY_FULLSCREEN.store(false, Ordering::Release);
    FLOAT_MANUALLY_HIDDEN.store(false, Ordering::Release);
    // 若创建时正有全屏应用，只把任务栏条目藏掉，浮窗本身照常显示
    if cfg.hide_in_fullscreen && foreground_is_fullscreen_except(window_hwnd(&win)) {
        let _ = win.set_skip_taskbar(true);
        TASKBAR_HIDDEN_BY_FULLSCREEN.store(true, Ordering::Release);
    }

    let event_app = app.clone();
    win.on_window_event(move |event| match event {
        WindowEvent::Moved(position) => {
            if let Ok(mut cfg) = event_app.state::<AppState>().lock_config() {
                cfg.float_x = Some(position.x);
                cfg.float_y = Some(position.y);
            }
        }
        // Resized 与 DPI 变化都重算 HRGN：DPI 事件可能先于实际 resize 到达，
        // 只监听其中一个会留下旧尺寸的裁剪。重复重设是安全的。
        WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
            if let Some(w) = event_app.get_webview_window(FLOAT) {
                apply_float_shape(&w);
            }
        }
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            if let Err(e) = hide_float(&event_app) {
                logging::debug_log(&event_app, &format!("隐藏悬浮窗失败：{e}"));
            }
        }
        _ => {}
    });

    // 新建窗口默认在主屏；恢复时应按上次保存的位置选屏，并按目标屏缩放换算尺寸。
    let saved = cfg.float_x.zip(cfg.float_y);
    let area = saved
        .and_then(|(x, y)| float_work_area_at(&win, x, y))
        .or_else(|| float_work_area(&win))
        .or_else(|| {
            app.primary_monitor().ok().flatten().map(|m| {
                let o = m.position();
                let s = m.size();
                (o.x, o.y, s.width as i32, s.height as i32)
            })
        });
    if let Some((ax, ay, aw, ah)) = area {
        let scale = win.scale_factor().unwrap_or(1.0);
        let ws = win.outer_size().unwrap_or(tauri::PhysicalSize::new(
            (w * scale) as u32,
            (h * scale) as u32,
        ));
        let margin = (FLOAT_MARGIN * scale) as i32;
        let max_x = (ax + aw - ws.width as i32).max(ax);
        let (x, y) = saved.unwrap_or((max_x - margin, ay + margin));
        let target_scale = saved
            .and_then(|(x, y)| win.monitor_from_point(x as f64, y as f64).ok().flatten())
            .map(|m| m.scale_factor())
            .unwrap_or(scale);
        let position = tauri::PhysicalPosition::new(
            restore_axis(x, ax, aw, ws.width, scale, target_scale),
            restore_axis(y, ay, ah, ws.height, scale, target_scale),
        );
        if let Err(e) = win.set_position(position) {
            logging::debug_log(app, &format!("set float position failed: {e}"));
        }
    }
    apply_float_shape(&win);
    Ok(())
}

pub fn show_float(app: &AppHandle, state: &AppState) -> Result<String, String> {
    FLOAT_MANUALLY_HIDDEN.store(false, Ordering::Release);
    if let Some(w) = app.get_webview_window(FLOAT) {
        w.show().map_err(|e| e.to_string())?;
        let cfg = state.config_snapshot()?;
        let hide_taskbar = cfg.hide_in_fullscreen && foreground_is_fullscreen_except(window_hwnd(&w));
        let _ = w.set_skip_taskbar(hide_taskbar);
        TASKBAR_HIDDEN_BY_FULLSCREEN.store(hide_taskbar, Ordering::Release);
        let _ = w.set_always_on_top(cfg.float_topmost);
        return Ok("课表悬浮窗已显示".into());
    }
    let cfg = state.config_snapshot()?;
    create_float_window(app, &cfg)?;
    Ok("课表悬浮窗已启动".into())
}

pub fn hide_float(app: &AppHandle) -> Result<String, String> {
    FLOAT_MANUALLY_HIDDEN.store(true, Ordering::Release);
    TASKBAR_HIDDEN_BY_FULLSCREEN.store(false, Ordering::Release);
    match app.get_webview_window(FLOAT) {
        Some(w) => {
            w.hide().map_err(|e| e.to_string())?;
            save_config(app)?;
            Ok("已隐藏到托盘".into())
        }
        None => Ok("课表悬浮窗未运行".into()),
    }
}

pub fn focus_show(app: &AppHandle, topmost: bool) -> Result<(), String> {
    // 用户手动隐藏后，专注模式轮询不得把窗口拉回来
    if FLOAT_MANUALLY_HIDDEN.load(Ordering::Acquire) {
        return Ok(());
    }
    if let Some(w) = app.get_webview_window(FLOAT) {
        w.show().map_err(|e| e.to_string())?;
        w.set_always_on_top(topmost).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn set_float_mode(
    app: &AppHandle,
    state: &AppState,
    mode: &str,
    w: f64,
    h: f64,
) -> Result<(), String> {
    let mode = if matches!(mode, "compact" | "minimal") {
        mode
    } else {
        "detailed"
    };
    state.save_change(app, |cfg| cfg.float_mode = mode.to_string())?;
    if w > 0.0 && h > 0.0 {
        resize_float(app, w, h)?;
    }
    Ok(())
}

/// 浮窗左上角的逻辑坐标。负坐标是左侧/上方的扩展显示器，不能转成无符号数。
pub fn get_float_position(app: &AppHandle) -> Result<Option<(f64, f64)>, String> {
    let Some(win) = app.get_webview_window(FLOAT) else {
        return Ok(None);
    };
    let position = win.outer_position().map_err(|e| e.to_string())?;
    let scale = win.scale_factor().unwrap_or(1.0);
    if !scale.is_finite() || scale <= 0.0 {
        return Err("浮窗缩放系数无效".into());
    }
    Ok(Some((position.x as f64 / scale, position.y as f64 / scale)))
}

/// 把逻辑坐标安全转换为物理坐标；NaN/Infinity/溢出均不交给 Win32。
fn logical_to_physical(value: f64, scale: f64) -> Option<i32> {
    if !value.is_finite() || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let physical = (value * scale).round();
    if !physical.is_finite() || physical < i32::MIN as f64 || physical > i32::MAX as f64 {
        return None;
    }
    Some(physical as i32)
}

/// 目标位置所在显示器的工作区（物理像素）。以目标点选屏，才能连续拖过
/// 负坐标扩展屏，而不是永远钳制在拖动开始的那块屏上。
#[cfg(windows)]
fn float_work_area_at(_win: &WebviewWindow, x: i32, y: i32) -> Option<(i32, i32, i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if mon.is_null() {
            return None;
        }
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return None;
        }
        let rc = mi.rcWork;
        Some((rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top))
    }
}

#[cfg(not(windows))]
fn float_work_area_at(_win: &WebviewWindow, _x: i32, _y: i32) -> Option<(i32, i32, i32, i32)> {
    None
}

fn restore_axis(value: i32, start: i32, size: i32, pixels: u32, from: f64, to: f64) -> i32 {
    clamp_to_work_area(value, start, size, (pixels as f64 / from * to).round() as i32)
}

/// 把窗口起点钳制到工作区；窗口比工作区还大时停在工作区起点。
fn clamp_to_work_area(value: i32, area_start: i32, area_size: i32, window_size: i32) -> i32 {
    let max = area_start
        .saturating_add(area_size)
        .saturating_sub(window_size);
    value.clamp(area_start, max.max(area_start))
}

/// 允许窗口部分越界，但始终保留最小可见区域，避免浮窗完全拖丢。
fn clamp_to_visible_area(value: i32, area_start: i32, area_size: i32, window_size: i32) -> i32 {
    let min_visible = (window_size / 2).clamp(24, 80).min(area_size.max(1));
    let min = area_start
        .saturating_add(min_visible)
        .saturating_sub(window_size);
    let max = area_start
        .saturating_add(area_size)
        .saturating_sub(min_visible);
    if min > max {
        area_start
    } else {
        value.clamp(min, max)
    }
}

/// 设置浮窗左上角逻辑坐标，允许部分越出屏幕，但始终保留最小可见区域。
/// 钳定后直接使用物理坐标，避免跨 DPI 时逻辑坐标被按原屏缩放二次换算。
pub fn set_float_position(app: &AppHandle, x: f64, y: f64) -> Result<(), String> {
    if !x.is_finite() || !y.is_finite() {
        return Ok(());
    }
    let Some(win) = app.get_webview_window(FLOAT) else {
        return Ok(());
    };
    let scale = win.scale_factor().unwrap_or(1.0);
    let (Some(px), Some(py)) = (logical_to_physical(x, scale), logical_to_physical(y, scale))
    else {
        return Ok(());
    };
    let size = win.outer_size().map_err(|e| e.to_string())?;
    // 用窗口中心选目标屏：若只看左上角，窗口右沿顶到屏幕边缘后会被永久
    // 钳住，指针再往右也跨不到相邻显示器。
    let center_x =
        (px as i64 + size.width as i64 / 2).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    let center_y =
        (py as i64 + size.height as i64 / 2).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    let target_scale = win
        .monitor_from_point(center_x as f64, center_y as f64)
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(scale);
    let area = float_work_area_at(&win, center_x, center_y).or_else(|| float_work_area(&win));
    let (final_x, final_y) = if let Some((ax, ay, aw, ah)) = area {
        // outer_size 仍是原屏 DPI；跨屏钳制必须按目标屏 DPI 换算窗口占用。
        let width = (size.width as f64 / scale * target_scale).round() as i32;
        let height = (size.height as f64 / scale * target_scale).round() as i32;
        (
            clamp_to_visible_area(px, ax, aw, width),
            clamp_to_visible_area(py, ay, ah, height),
        )
    } else {
        (px, py)
    };
    win.set_position(tauri::PhysicalPosition::new(final_x, final_y))
        .map_err(|e| e.to_string())
}

pub fn set_float_topmost(app: &AppHandle, state: &AppState, enabled: bool) -> Result<(), String> {
    state.save_change(app, |cfg| cfg.float_topmost = enabled)?;
    if let Some(w) = app.get_webview_window(FLOAT) {
        w.set_always_on_top(enabled).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn set_hide_in_fullscreen(
    app: &AppHandle,
    state: &AppState,
    enabled: bool,
) -> Result<(), String> {
    state.save_change(app, |cfg| cfg.hide_in_fullscreen = enabled)?;
    // 立即生效：全屏中只藏任务栏条目，浮窗本身保持可见
    if let Some(w) = app.get_webview_window(FLOAT) {
        let hide = enabled && foreground_is_fullscreen_except(window_hwnd(&w));
        let _ = w.set_skip_taskbar(hide);
        TASKBAR_HIDDEN_BY_FULLSCREEN.store(hide, Ordering::Release);
    }
    Ok(())
}

pub fn resize_float(app: &AppHandle, w: f64, h: f64) -> Result<(), String> {
    // NaN/Infinity/非正数直接忽略：f64::min 会把 NaN 变成钳制上限，
    // 透明浮窗会因此膨胀到近全屏、吞掉整个屏幕的鼠标输入。
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return Ok(());
    }
    if let Some(win) = app.get_webview_window(FLOAT) {
        // 上限 = min(工作区 95%, 600×800 逻辑像素)：既适配 800×480 小屏，
        // 又杜绝任何异常请求把透明浮窗撑到近全屏。
        let scale = win.scale_factor().unwrap_or(1.0);
        let (max_w, max_h) = match float_work_area(&win) {
            Some((_, _, aw, ah)) => (
                (aw as f64 / scale * 0.95).min(600.0),
                (ah as f64 / scale * 0.95).min(800.0),
            ),
            None => (600.0, 800.0),
        };
        // 极端小工作区下保底下限，避免 clamp 的 min > max。
        let w = w.clamp(80.0, max_w.max(80.0));
        let h = h.clamp(40.0, max_h.max(40.0));
        win.set_size(tauri::Size::Logical(tauri::LogicalSize::new(w, h)))
            .map_err(|e| e.to_string())?;
        apply_float_shape(&win);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{clamp_to_visible_area, clamp_to_work_area, logical_to_physical, restore_axis, size_of};

    #[test]
    fn restore_uses_target_dpi_without_scaling_saved_coordinates() {
        assert_eq!(restore_axis(-1500, -1920, 1920, 256, 1.0, 1.5), -1500);
        assert_eq!(restore_axis(-280, -1920, 1920, 256, 1.0, 1.5), -384);
        assert_eq!(restore_axis(1800, 0, 1920, 384, 1.5, 1.0), 1664);
    }

    #[test]
    fn logical_positions_preserve_negative_monitors_and_reject_invalid_values() {
        assert_eq!(logical_to_physical(-1920.0, 1.0), Some(-1920));
        assert_eq!(logical_to_physical(-1536.5, 1.25), Some(-1921));
        assert_eq!(logical_to_physical(12.0, f64::NAN), None);
        assert_eq!(logical_to_physical(f64::INFINITY, 1.0), None);
        assert_eq!(logical_to_physical(f64::MAX, 2.0), None);
    }

    #[test]
    fn work_area_clamp_keeps_windows_on_negative_monitors() {
        let area = (-1920, 0, 1920, 1040);
        assert_eq!(clamp_to_work_area(-2500, area.0, area.2, 300), -1920);
        assert_eq!(clamp_to_work_area(2500, area.0, area.2, 300), -300);
        assert_eq!(clamp_to_work_area(900, area.1, area.3, 200), 840);
        // 窗口比工作区还大时仍保留工作区左上角，避免 clamp min > max panic。
        assert_eq!(clamp_to_work_area(500, area.0, 100, 300), area.0);
        assert_eq!(clamp_to_work_area(500, area.1, 100, 300), area.1);
    }

    #[test]
    fn visible_area_clamp_allows_partial_offscreen_but_prevents_loss() {
        assert_eq!(clamp_to_visible_area(5000, 0, 1920, 300), 1840);
        assert_eq!(clamp_to_visible_area(-5000, 0, 1920, 300), -220);
        assert_eq!(clamp_to_visible_area(900, 0, 1920, 300), 900);
        assert_eq!(clamp_to_visible_area(5000, 0, 100, 300), 20);
    }

    #[test]
    fn size_of_matches_frontend_modes() {
        assert_eq!(size_of("compact"), (250.0, 74.0));
        assert_eq!(size_of("minimal"), (98.0, 56.0));
        assert_eq!(size_of("detailed"), (256.0, 94.0));
        // 未知档位回落到 detailed，和前端 MODE_SIZE 的兜底一致
        assert_eq!(size_of("whatever"), (256.0, 94.0));
    }
}

// ---------------------------------------------------------------- 全屏自动隐藏

#[cfg(windows)]
fn window_hwnd(win: &WebviewWindow) -> Option<*mut core::ffi::c_void> {
    win.hwnd().ok().map(|h| h.0 as *mut core::ffi::c_void)
}

#[cfg(not(windows))]
fn window_hwnd(_win: &WebviewWindow) -> Option<*mut core::ffi::c_void> {
    None
}

/// 窗口是否铺满所在显示器（判定「有应用在放全屏」）。
#[cfg(windows)]
fn fills_monitor(hwnd: *mut core::ffi::c_void) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let mut wr: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut wr) == 0 {
            return false;
        }
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if mon.is_null() {
            return false;
        }
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return false;
        }
        let m = mi.rcMonitor;
        wr.left <= m.left + 1
            && wr.top <= m.top + 1
            && wr.right >= m.right - 1
            && wr.bottom >= m.bottom - 1
    }
}

/// 是否存在铺满所在显示器的可见顶层窗口。
///
/// 性能优化：先只检查前台窗口（全屏应用通常就在前台）；只有前台是浮窗自身
/// （用户点了浮窗，全屏应用可能被挡在后面）时才枚举全部顶层窗口。
/// 旧实现每 2 秒无条件 EnumWindows 全系统窗口，是桌面端后台 CPU 占用的主要来源之一。
#[cfg(windows)]
fn foreground_is_fullscreen_except(own_hwnd: Option<*mut core::ffi::c_void>) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetForegroundWindow, GetShellWindow, IsIconic,
        IsWindowVisible, WNDENUMPROC,
    };

    let fg = unsafe { GetForegroundWindow() };
    if fg.is_null() {
        return false;
    }
    if Some(fg) != own_hwnd {
        return unsafe { IsIconic(fg) == 0 && IsWindowVisible(fg) != 0 && fills_monitor(fg) };
    }

    unsafe extern "system" fn visit(hwnd: HWND, lparam: isize) -> i32 {
        unsafe {
            let found = &mut *(lparam as *mut bool);
            if *found {
                return 0;
            }
            if hwnd.is_null()
                || hwnd == GetShellWindow()
                || IsIconic(hwnd) != 0
                || IsWindowVisible(hwnd) == 0
            {
                return 1;
            }
            let mut class = [0u16; 64];
            let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            let name = String::from_utf16_lossy(&class[..len.max(0) as usize]);
            if matches!(name.as_str(), "Progman" | "WorkerW") {
                return 1;
            }
            *found = fills_monitor(hwnd);
            if *found {
                0
            } else {
                1
            }
        }
    }

    let mut found = false;
    let callback: WNDENUMPROC = Some(visit);
    unsafe {
        EnumWindows(callback, &mut found as *mut bool as isize);
    }
    found
}

#[cfg(not(windows))]
fn foreground_is_fullscreen_except(_own_hwnd: Option<*mut core::ffi::c_void>) -> bool {
    false
}

/// 后台每 3 秒看一眼是否有窗口在全屏：全屏时只把浮窗从**任务栏**移除，
/// 窗口本身保持显示与置顶；退出全屏再把任务栏条目放回来。
/// 浮窗即使是前台也不跳过任务栏恢复；不可见/手动隐藏的浮窗绝不调用 show。
///
/// 优化点：
/// * 关闭「全屏时隐藏任务栏条目」时不再做任何 Win32 检测；
/// * 检测改为前台窗口快路径，只有前台是浮窗自身才枚举顶层窗口；
/// * 轮询周期从 2 秒放宽到 3 秒，进一步降低后台唤醒。
pub fn spawn_fullscreen_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3));
            let Some(win) = app.get_webview_window(FLOAT) else {
                TASKBAR_HIDDEN_BY_FULLSCREEN.store(false, Ordering::Release);
                continue;
            };
            let Ok(cfg) = app.state::<AppState>().config_snapshot() else {
                continue;
            };
            if !cfg.hide_in_fullscreen {
                // 功能关闭：若之前因全屏隐藏过任务栏条目，恢复回来即可。
                if TASKBAR_HIDDEN_BY_FULLSCREEN.swap(false, Ordering::AcqRel) {
                    let _ = win.set_skip_taskbar(false);
                    let _ = win.set_always_on_top(cfg.float_topmost);
                }
                continue;
            }
            // 不可见（含手动隐藏）时不动窗口样式，更不能借恢复任务栏把它 show 出来。
            if FLOAT_MANUALLY_HIDDEN.load(Ordering::Acquire) || !win.is_visible().unwrap_or(false) {
                continue;
            }
            let hide_taskbar = foreground_is_fullscreen_except(window_hwnd(&win));
            let already_hidden = TASKBAR_HIDDEN_BY_FULLSCREEN.load(Ordering::Acquire);
            if hide_taskbar != already_hidden {
                if win.set_skip_taskbar(hide_taskbar).is_ok() {
                    TASKBAR_HIDDEN_BY_FULLSCREEN.store(hide_taskbar, Ordering::Release);
                    // 切换 skip_taskbar 会变更窗口样式，可能丢置顶，立即恢复。
                    // 这里不调用 show：浮窗可能在检查后恰好被用户隐藏。
                    if let Err(e) = win.set_always_on_top(cfg.float_topmost) {
                        logging::debug_log(
                            &app,
                            &format!("fullscreen watcher set_always_on_top failed: {e}"),
                        );
                    }
                }
            }
        }
    });
}
