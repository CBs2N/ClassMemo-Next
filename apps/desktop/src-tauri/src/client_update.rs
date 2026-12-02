//! 客户端程序自动更新：对比服务端 /api/client-download 的版本，
//! 有新版就把安装包静默下载到本机 updates 目录，下载完发事件让设置页提示安装。
//! 网页资源（不换 exe）的更新仍由 update.rs 负责，两者互不干扰。

use serde::Serialize;
use std::fs::File;
use std::io;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager};

use crate::app::CLIENT_VERSION;
use crate::logging;
use crate::state::AppState;

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub latest: String,
    pub has_update: bool,
    pub downloaded: bool,
    pub path: String,
}

fn parse_version(s: &str) -> Vec<i64> {
    s.trim()
        .trim_start_matches(['v', 'V'])
        .split('.')
        .map(|p| p.trim().parse::<i64>().unwrap_or(0))
        .collect()
}

/// 语义化比较：3.6.22 > 3.6.21；空缺段按 0 处理。
fn newer(latest: &str, current: &str) -> bool {
    let a = parse_version(latest);
    let b = parse_version(current);
    let n = a.len().max(b.len());
    for i in 0..n {
        let av = *a.get(i).unwrap_or(&0);
        let bv = *b.get(i).unwrap_or(&0);
        if av != bv {
            return av > bv;
        }
    }
    false
}

fn updates_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)?;
    let dir = base.join("ClassMemo").join("updates");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// 检查并自动下载；`force=true` 时即使本地已有同版安装包也重新下载。
pub fn check_and_download(app: &AppHandle, force: bool) -> Result<UpdateStatus, String> {
    let state = app.state::<AppState>();
    let base = state.config_snapshot()?.base();
    let url = format!("{}/api/client-download", base.trim_end_matches('/'));
    let value: serde_json::Value = ureq::get(&url)
        .call()
        .map_err(|e| format!("读取客户端版本失败：{e}"))?
        .into_json()
        .map_err(|e| format!("解析客户端版本失败：{e}"))?;

    let info = &value["info"];
    let latest = info["version"].as_str().unwrap_or("").trim().to_string();
    let installer = info["installerUrl"].as_str().unwrap_or("").trim().to_string();
    let has_update = !latest.is_empty() && newer(&latest, CLIENT_VERSION);

    let mut status = UpdateStatus {
        latest: latest.clone(),
        has_update,
        downloaded: false,
        path: String::new(),
    };
    if !has_update || installer.is_empty() {
        return Ok(status);
    }
    // 服务端安装包还没换到新版时绝不下载旧 exe（否则会把 3.6.21 当成 3.6.22 装上）。
    let file_part = installer
        .rsplit('/')
        .next()
        .unwrap_or("")
        .split(['?', '#'])
        .next()
        .unwrap_or("");
    let packed_version = file_part
        .trim_start_matches("ClassMemo-Setup-")
        .trim_end_matches(".exe");
    if packed_version != latest {
        logging::debug_log(
            app,
            &format!("客户端新版 {latest} 尚无可安装包（当前链接是 {packed_version}），跳过"),
        );
        return Ok(status);
    }

    let Some(dir) = updates_dir() else {
        return Err("找不到本机更新目录".to_string());
    };
    let file_name = format!("ClassMemo-Setup-{latest}.exe");
    let path = dir.join(&file_name);

    if !force && path.is_file() && std::fs::metadata(&path).map(|m| m.len() > 1024).unwrap_or(false) {
        status.downloaded = true;
        status.path = path.to_string_lossy().into_owned();
        let _ = app.emit("client-update-ready", &status);
        return Ok(status);
    }

    let download_url = if installer.starts_with("http://") || installer.starts_with("https://") {
        installer
    } else {
        format!("{}/{}", base.trim_end_matches('/'), installer.trim_start_matches('/'))
    };
    let response = ureq::get(&download_url)
        .call()
        .map_err(|e| format!("下载安装包失败：{e}"))?;
    let tmp = dir.join(format!("{file_name}.part"));
    {
        let mut file = File::create(&tmp).map_err(|e| format!("创建安装包失败：{e}"))?;
        io::copy(&mut response.into_reader(), &mut file)
            .map_err(|e| format!("写入安装包失败：{e}"))?;
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("保存安装包失败：{e}"))?;

    status.downloaded = true;
    status.path = path.to_string_lossy().into_owned();
    let _ = app.emit("client-update-ready", &status);
    logging::debug_log(app, &format!("客户端更新已下载：{}", status.path));
    Ok(status)
}

/// 启动已下载的安装包；安装程序自己负责 UAC 提权。
pub fn install(path: &str) -> Result<(), String> {
    let p = PathBuf::from(path);
    if !p.is_file() {
        return Err("安装包不存在，请重新检查更新".to_string());
    }
    std::process::Command::new(p)
        .spawn()
        .map_err(|e| format!("启动安装程序失败：{e}"))?;
    Ok(())
}

/// 用户「下载」文件夹：优先读系统已知文件夹，兜底用 %USERPROFILE%\Downloads。
pub fn downloads_dir() -> Result<PathBuf, String> {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let dir = PathBuf::from(profile).join("Downloads");
        if dir.is_dir() {
            return Ok(dir);
        }
        if std::fs::create_dir_all(&dir).is_ok() {
            return Ok(dir);
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let dir = PathBuf::from(home).join("Downloads");
        if std::fs::create_dir_all(&dir).is_ok() {
            return Ok(dir);
        }
    }
    Err("找不到下载文件夹".to_string())
}

/// 把安装包复制到用户「下载」文件夹，返回最终路径。
pub fn copy_to_downloads(src: &std::path::Path) -> Result<PathBuf, String> {
    let dir = downloads_dir()?;
    let name = src
        .file_name()
        .ok_or_else(|| "安装包没有文件名".to_string())?;
    let dst = dir.join(name);
    std::fs::copy(src, &dst).map_err(|e| format!("复制到下载文件夹失败：{e}"))?;
    Ok(dst)
}

/// 只下载、不启动安装器：自动安装失败时兜底，至少把安装包放到「下载」文件夹。
pub fn download_only(app: &AppHandle, url: Option<String>) -> Result<PathBuf, String> {
    if let Some(url) = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty()) {
        return download_to_downloads(app, &url);
    }
    let status = check_and_download(app, true)?;
    if !status.downloaded {
        return Err(format!("没有可下载的新版本（服务端最新 {}）", status.latest));
    }
    copy_to_downloads(std::path::Path::new(&status.path))
}

/// 打开「下载」文件夹，让用户能直接双击已下载的安装包。
pub fn open_downloads_folder() -> Result<(), String> {
    let dir = downloads_dir()?;
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开下载文件夹失败：{e}"))?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开下载文件夹失败：{e}"))?;
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开下载文件夹失败：{e}"))?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err("当前系统不支持打开下载文件夹".to_string())
}

/// 直接下载指定安装包到「下载」文件夹，返回最终路径。
pub fn download_to_downloads(app: &AppHandle, url: &str) -> Result<PathBuf, String> {
    let dir = updates_dir().ok_or_else(|| "找不到本机更新目录".to_string())?;
    // 保留服务端的版本化文件名，用户在下拉文件夹里能直接看出装的是哪一版。
    let raw_name = url
        .split(['?', '#'])
        .next()
        .and_then(|part| part.rsplit('/').next())
        .filter(|name| name.to_ascii_lowercase().ends_with(".exe"))
        .unwrap_or("ClassMemo-Setup-downloading.exe");
    let file_name = std::path::Path::new(raw_name)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("ClassMemo-Setup-downloading.exe");
    let tmp = dir.join(file_name);
    let response = ureq::get(url)
        .call()
        .map_err(|e| format!("下载安装包失败：{e}"))?;
    {
        let mut file = File::create(&tmp).map_err(|e| format!("创建安装包失败：{e}"))?;
        io::copy(&mut response.into_reader(), &mut file)
            .map_err(|e| format!("写入安装包失败：{e}"))?;
    }
    let dst = copy_to_downloads(&tmp)?;
    let _ = std::fs::remove_file(&tmp);
    logging::debug_log(app, &format!("安装包已下载到 {}", dst.display()));
    Ok(dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert!(newer("3.6.22", "3.6.21"));
        assert!(newer("3.7.0", "3.6.99"));
        assert!(!newer("3.6.21", "3.6.21"));
        assert!(!newer("3.6.20", "3.6.21"));
        assert!(newer("v3.6.22", "3.6.21"));
    }
}
