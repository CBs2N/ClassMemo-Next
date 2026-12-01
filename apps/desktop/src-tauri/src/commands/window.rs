use tauri::{AppHandle, Manager, Emitter};

#[tauri::command]
pub async fn show_window(app: AppHandle) -> Result<(), String> {
  if let Some(window) = app.get_webview_window("main") {
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())?;
  }
  Ok(())
}

#[tauri::command]
pub async fn hide_window(app: AppHandle) -> Result<(), String> {
  if let Some(window) = app.get_webview_window("main") {
    window.hide().map_err(|e| e.to_string())?;
  }
  Ok(())
}

#[tauri::command]
pub async fn toggle_window(app: AppHandle) -> Result<(), String> {
  if let Some(window) = app.get_webview_window("floating") {
    if window.is_visible().map_err(|e| e.to_string())? {
      window.hide().map_err(|e| e.to_string())?;
    } else {
      window.show().map_err(|e| e.to_string())?;
      window.set_focus().map_err(|e| e.to_string())?;
    }
  }
  Ok(())
}

#[tauri::command]
pub async fn set_floating_mode(app: AppHandle, mode: String) -> Result<(), String> {
  if let Some(window) = app.get_webview_window("floating") {
    window.emit("floating-mode-change", mode).map_err(|e| e.to_string())?;
  }
  Ok(())
}

#[tauri::command]
pub async fn get_floating_mode(_app: AppHandle) -> Result<String, String> {
  Ok("Detailed".to_string())
}