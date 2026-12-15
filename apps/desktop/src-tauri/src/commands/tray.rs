use tauri::{AppHandle, Manager, Emitter};

#[tauri::command]
pub async fn update_tray_menu(app: AppHandle, mode: String) -> Result<(), String> {
  if let Some(window) = app.get_webview_window("floating") {
    window.emit("tray-mode-change", mode).map_err(|e| e.to_string())?;
  }
  Ok(())
}