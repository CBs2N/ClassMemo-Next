use tauri::{AppHandle, Manager};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect, IsWindowVisible};
use std::time::Duration;
use tokio::time::interval;

pub async fn start_fullscreen_detector(app: AppHandle) {
  let mut interval = interval(Duration::from_secs(1));
  let mut last_hidden = false;

  loop {
    interval.tick().await;

    // 在 unsafe 块内完成所有 Windows API 调用，不跨 await 持有 HWND
    let is_fullscreen = unsafe {
      let hwnd = GetForegroundWindow();
      if hwnd.is_invalid() {
        continue;
      }

      if !IsWindowVisible(hwnd).as_bool() {
        continue;
      }

      let mut rect = RECT::default();
      if GetWindowRect(hwnd, &mut rect).is_err() {
        continue;
      }

      let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
      if monitor.0.is_null() {
        continue;
      }

      let mut monitor_info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT::default(),
        rcWork: RECT::default(),
        dwFlags: 0,
      };
      if !GetMonitorInfoW(monitor, &mut monitor_info).as_bool() {
        continue;
      }

      let window_width = rect.right - rect.left;
      let window_height = rect.bottom - rect.top;
      let monitor_width = monitor_info.rcMonitor.right - monitor_info.rcMonitor.left;
      let monitor_height = monitor_info.rcMonitor.bottom - monitor_info.rcMonitor.top;

      window_width >= monitor_width && window_height >= monitor_height
    };

    if is_fullscreen != last_hidden {
      last_hidden = is_fullscreen;
      if let Some(window) = app.get_webview_window("floating") {
        if is_fullscreen {
          let _ = window.hide();
        } else {
          tokio::time::sleep(Duration::from_millis(500)).await;
          let _ = window.show();
        }
      }
    }
  }
}