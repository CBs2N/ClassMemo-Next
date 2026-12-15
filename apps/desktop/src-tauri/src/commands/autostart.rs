use tauri::{AppHandle, Manager};
use tauri_plugin_autostart::ManagerExt;

#[tauri::command]
pub async fn get_autostart(app: AppHandle) -> Result<bool, String> {
  let auto = app.autolaunch();
  auto.is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_autostart(app: AppHandle, enable: bool) -> Result<(), String> {
  let auto = app.autolaunch();
  if enable {
    auto.enable().map_err(|e| e.to_string())?;
  } else {
    auto.disable().map_err(|e| e.to_string())?;
  }
  Ok(())
}

#[tauri::command]
pub async fn set_autostart_minimized(_app: AppHandle, _minimized: bool) -> Result<(), String> {
  Ok(())
}