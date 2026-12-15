use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

#[tauri::command]
pub async fn send_notification(app: AppHandle, title: String, body: String) -> Result<(), String> {
  app.notification()
    .builder()
    .title(title)
    .body(body)
    .show()
    .map_err(|e| e.to_string())?;
  Ok(())
}

#[tauri::command]
pub async fn request_permission(app: AppHandle) -> Result<bool, String> {
  let permission = app.notification()
    .request_permission()
    .map_err(|e| e.to_string())?;
  // 根据插件版本，Permission 可能在不同路径
  Ok(matches!(permission, tauri_plugin_notification::PermissionState::Granted))
}