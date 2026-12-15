//! 桌面端运行日志：追加写 `<app_config_dir>/desktop.log`。
//!
//! 只做尽力而为的写盘 —— 日志失败绝不能影响主流程，更不能 panic。

use chrono::Local;
use std::fs;
use std::io::Write;
use tauri::{AppHandle, Manager};

/// 追加一行带时分秒的日志，任何 I/O 失败都静默忽略。
pub fn debug_log(app: &AppHandle, line: &str) {
    let Ok(dir) = app.path().app_config_dir() else {
        return;
    };
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("desktop.log"))
    else {
        return;
    };
    let _ = writeln!(f, "{} {}", Local::now().format("%H:%M:%S"), line);
}
