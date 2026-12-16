//! 客户端程序自动更新：对比服务端 /api/client-download 的版本，
//! 有新版就把安装包静默下载到本机 updates 目录，下载完发事件让设置页提示安装。
//! 网页资源（不换 exe）的更新仍由 update.rs 负责，两者互不干扰。
//!
//! 安全口径：安装包 URL 只能取自服务端清单，且与配置服务器同源、位于 downloads、
//! 扩展名为 exe；所有下载和执行路径都必须使用当次服务端清单里的 SHA-256。
//! 不信任本地 sidecar：能改写安装包的本地攻击者也能同时伪造 sidecar。

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager};
use url::Url;

use crate::app::CLIENT_VERSION;
use crate::logging;
use crate::server;
use crate::state::AppState;

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub latest: String,
    pub has_update: bool,
    pub downloaded: bool,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct InstallerInfo {
    pub version: String,
    pub url: Url,
    pub file_name: String,
    /// 服务端清单提供的小写 SHA-256；使用前必须通过 require_sha256 校验格式。
    pub sha256: String,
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

fn updates_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .ok_or_else(|| "找不到本机应用数据目录".to_string())?;
    let dir = base.join("ClassMemo").join("updates");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建本机更新目录失败：{e}"))?;
    Ok(dir)
}

/// 读服务端下发的安装包清单，并做地址白名单校验。
pub fn fetch_installer(app: &AppHandle) -> Result<InstallerInfo, String> {
    let state = app.state::<AppState>();
    let base = state.config_snapshot()?.base();
    server::validate_server_base(&base).map_err(|_| "请先保存合法的服务器地址".to_string())?;
    let url = format!("{}/api/client-download", base.trim_end_matches('/'));
    let value: serde_json::Value = ureq::get(&url)
        .call()
        .map_err(|e| format!("读取客户端版本失败：{e}"))?
        .into_json()
        .map_err(|e| format!("解析客户端版本失败：{e}"))?;

    let info = &value["info"];
    let version = info["version"].as_str().unwrap_or("").trim().to_string();
    let raw = info["installerUrl"].as_str().unwrap_or("").trim();
    let sha256 = info["installerSha256"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let full = if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else {
        server::join(&base, raw)
    };
    let url = server::validate_package_url(&base, &full)?;
    let file_name = url
        .path()
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string();
    Ok(InstallerInfo {
        version,
        url,
        file_name,
        sha256,
    })
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn require_sha256(info: &InstallerInfo) -> Result<(), String> {
    if !valid_sha256(&info.sha256) {
        return Err("服务端未提供有效的安装包 SHA-256（installerSha256），已拒绝更新".into());
    }
    Ok(())
}

fn sha256_reader(reader: &mut impl Read) -> Result<String, String> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("读取安装包失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

fn sha256_hex(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("读取安装包失败：{e}"))?;
    sha256_reader(&mut file)
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn remove_if_exists(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("清理安装包临时文件失败：{e}")),
    }
}

/// 下载到临时文件，边写边算 SHA-256；任何读写或校验失败都删除临时文件并返回错误。
fn download_verified(url: &Url, dst: &Path, expect_sha256: &str) -> Result<(), String> {
    if !valid_sha256(expect_sha256) {
        return Err("安装包缺少有效 SHA-256，已拒绝下载".into());
    }

    let result = (|| -> Result<(), String> {
        let response = ureq::get(url.as_str())
            .call()
            .map_err(|e| format!("下载安装包失败：{e}"))?;
        let mut reader = response.into_reader();
        remove_if_exists(dst)?;
        let mut file = File::create(dst).map_err(|e| format!("创建安装包失败：{e}"))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("读取下载内容失败：{e}"))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n])
                .map_err(|e| format!("写入安装包失败：{e}"))?;
        }
        file.sync_all().map_err(|e| format!("写入安装包失败：{e}"))?;
        let got = hex_lower(&hasher.finalize());
        if got != expect_sha256 {
            return Err(format!(
                "安装包校验失败（期望 {expect_sha256}，实际 {got}），已丢弃"
            ));
        }
        Ok(())
    })();

    if let Err(message) = result {
        return match remove_if_exists(dst) {
            Ok(()) => Err(message),
            Err(cleanup) => Err(format!("{message}；{cleanup}")),
        };
    }
    Ok(())
}

fn rename_download(tmp: &Path, path: &Path) -> Result<(), String> {
    let result = (|| -> Result<(), String> {
        remove_if_exists(path)?;
        std::fs::rename(tmp, path).map_err(|e| format!("保存安装包失败：{e}"))
    })();
    if let Err(message) = result {
        return match remove_if_exists(tmp) {
            Ok(()) => Err(message),
            Err(cleanup) => Err(format!("{message}；{cleanup}")),
        };
    }
    Ok(())
}

/// 检查并自动下载；force=true 时即使本地已有同版安装包也重新下载。
pub fn check_and_download(app: &AppHandle, force: bool) -> Result<UpdateStatus, String> {
    let state = app.state::<AppState>();
    let base = state.config_snapshot()?.base();
    let status = check_installer(app, force)?;
    {
        let cfg = state.lock_config()?;
        if cfg.base() != base {
            return Err("服务器地址已更改，请重新检查客户端更新".into());
        }
        // 设置页可能尚未打开；重新进入时由 get_state 补回最近一次检查结果。
        state.lock_runtime()?.client_update = Some(status.clone());
    }
    if status.downloaded {
        if let Err(e) = app.emit("client-update-ready", &status) {
            logging::debug_log(app, &format!("通知设置页客户端更新失败：{e}"));
        }
    }
    Ok(status)
}

fn check_installer(app: &AppHandle, force: bool) -> Result<UpdateStatus, String> {
    let info = fetch_installer(app)?;
    let latest = info.version.clone();
    let has_update = !latest.is_empty() && newer(&latest, CLIENT_VERSION);

    let mut status = UpdateStatus {
        latest: latest.clone(),
        has_update,
        downloaded: false,
        path: String::new(),
    };
    if !has_update {
        return Ok(status);
    }
    require_sha256(&info)?;
    // 服务端安装包还没换到新版时绝不下载旧 exe。
    let packed_version = info
        .file_name
        .trim_start_matches("ClassMemo-Setup-")
        .trim_end_matches(".exe");
    if packed_version != latest {
        logging::debug_log(
            app,
            &format!("客户端新版 {latest} 尚无可安装包（当前链接是 {packed_version}），跳过"),
        );
        return Ok(status);
    }

    let dir = updates_dir()?;
    let path = dir.join(&info.file_name);
    if !force && path.is_file() {
        if let Ok(got) = sha256_hex(&path) {
            if got == info.sha256 {
                status.downloaded = true;
                status.path = path.to_string_lossy().into_owned();
                return Ok(status);
            }
        }
    }

    let tmp = dir.join(format!("{}.part", info.file_name));
    download_verified(&info.url, &tmp, &info.sha256)?;
    rename_download(&tmp, &path)?;

    status.downloaded = true;
    status.path = path.to_string_lossy().into_owned();
    logging::debug_log(app, &format!("客户端更新已下载：{}", status.path));
    Ok(status)
}

#[cfg(windows)]
fn verify_and_spawn(real: &Path, expected: &str) -> Result<(), String> {
    use std::os::windows::fs::OpenOptionsExt;

    // 禁止其他进程在哈希校验与 CreateProcess 之间改写或替换安装包。
    const FILE_SHARE_READ: u32 = 1;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(real)
        .map_err(|e| format!("锁定安装包失败：{e}"))?;
    let got = sha256_reader(&mut file)?;
    if got != expected {
        return Err(format!(
            "安装包校验失败（期望 {expected}，实际 {got}），拒绝执行"
        ));
    }
    std::process::Command::new(real)
        .spawn()
        .map_err(|e| format!("启动安装程序失败：{e}"))?;
    Ok(())
}

#[cfg(not(windows))]
fn verify_and_spawn(real: &Path, expected: &str) -> Result<(), String> {
    let got = sha256_hex(real)?;
    if got != expected {
        return Err(format!(
            "安装包校验失败（期望 {expected}，实际 {got}），拒绝执行"
        ));
    }
    std::process::Command::new(real)
        .spawn()
        .map_err(|e| format!("启动安装程序失败：{e}"))?;
    Ok(())
}

/// 只执行更新目录或用户下载目录中、文件名和哈希都与当次服务端清单一致的 exe。
/// 断网、清单换版或清单缺哈希时没有可信摘要来源，直接拒绝，不退回本地元数据。
pub fn install(app: &AppHandle, path: &str) -> Result<(), String> {
    let p = PathBuf::from(path);
    if !p.is_file() {
        return Err("安装包不存在，请重新检查更新".to_string());
    }
    let name = p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !name.ends_with(".exe") {
        return Err("只允许启动安装包（.exe）".to_string());
    }
    let real = std::fs::canonicalize(&p).map_err(|e| format!("解析安装包路径失败：{e}"))?;
    let mut allowed = Vec::new();
    let update_dir = updates_dir()?;
    if let Ok(d) = std::fs::canonicalize(&update_dir) {
        allowed.push(d);
    }
    if let Ok(dir) = downloads_dir() {
        if let Ok(d) = std::fs::canonicalize(&dir) {
            allowed.push(d);
        }
    }
    if !allowed.iter().any(|d| real.starts_with(d)) {
        return Err("安装包不在允许的目录内（更新目录 / 下载文件夹）".to_string());
    }

    let info = fetch_installer(app)?;
    require_sha256(&info)?;
    let real_name = real
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    if !info.file_name.eq_ignore_ascii_case(real_name) {
        return Err("安装包不是服务端当前清单指定的文件，拒绝执行".to_string());
    }
    verify_and_spawn(&real, &info.sha256)
}

/// 用户下载文件夹：优先 %USERPROFILE%，兜底 HOME，并保留真实创建错误。
pub fn downloads_dir() -> Result<PathBuf, String> {
    let mut last_error = None;
    for base in [std::env::var_os("USERPROFILE"), std::env::var_os("HOME")]
        .into_iter()
        .flatten()
    {
        let dir = PathBuf::from(base).join("Downloads");
        if dir.is_dir() {
            return Ok(dir);
        }
        match std::fs::create_dir_all(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) => last_error = Some(format!("创建下载文件夹失败：{e}")),
        }
    }
    Err(last_error.unwrap_or_else(|| "找不到下载文件夹".to_string()))
}

fn copy_verified_to_downloads(src: &Path, info: &InstallerInfo) -> Result<PathBuf, String> {
    require_sha256(info)?;
    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "安装包没有有效文件名".to_string())?;
    if !info.file_name.eq_ignore_ascii_case(name) {
        return Err("只能复制服务端当前清单指定的安装包".to_string());
    }
    let source_hash = sha256_hex(src)?;
    if source_hash != info.sha256 {
        return Err("安装包在复制前已发生变化，请重新下载".to_string());
    }

    let dir = downloads_dir()?;
    let dst = dir.join(name);
    let tmp = dir.join(format!(".{name}.part"));
    let result = (|| -> Result<(), String> {
        remove_if_exists(&tmp)?;
        std::fs::copy(src, &tmp).map_err(|e| format!("复制到下载文件夹失败：{e}"))?;
        let copied_hash = sha256_hex(&tmp)?;
        if copied_hash != info.sha256 {
            return Err("复制后的安装包校验失败，已丢弃".to_string());
        }
        rename_download(&tmp, &dst)
    })();
    if let Err(message) = result {
        return match remove_if_exists(&tmp) {
            Ok(()) => Err(message),
            Err(cleanup) => Err(format!("{message}；{cleanup}")),
        };
    }
    Ok(dst)
}

/// 已下载安装包也要重新以服务端清单验证后复制，不能复制调用方指定的任意文件。
pub fn copy_to_downloads(app: &AppHandle, src: &Path) -> Result<PathBuf, String> {
    let info = fetch_installer(app)?;
    copy_verified_to_downloads(src, &info)
}

/// 只下载、不启动安装器。
pub fn download_only(app: &AppHandle, url: Option<String>) -> Result<PathBuf, String> {
    if let Some(url) = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty()) {
        return download_to_downloads(app, &url);
    }
    let status = check_and_download(app, true)?;
    if !status.downloaded {
        return Err(format!("没有可下载的新版本（服务端最新 {}）", status.latest));
    }
    copy_to_downloads(app, Path::new(&status.path))
}

/// 打开系统下载文件夹。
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

/// 手动下载仍只接受与清单完全相同的 URL，并在临时文件和下载目录副本上各校验一次。
pub fn download_to_downloads(app: &AppHandle, url: &str) -> Result<PathBuf, String> {
    let info = fetch_installer(app)?;
    require_sha256(&info)?;
    let base = app.state::<AppState>().config_snapshot()?.base();
    let want = server::validate_package_url(&base, url)?;
    if want != info.url {
        return Err("只允许下载服务端下发的完整安装包地址".to_string());
    }
    let dir = updates_dir()?;
    let tmp = dir.join(format!("{}.manual.part", info.file_name));
    download_verified(&want, &tmp, &info.sha256)?;
    let result = copy_verified_to_downloads(&tmp, &info);
    remove_if_exists(&tmp)?;
    let dst = result?;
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

    #[test]
    fn hex_is_lowercase_fixed_width() {
        assert_eq!(hex_lower(&[0x00, 0x0f, 0xff]), "000fff");
    }

    #[test]
    fn sha256_must_be_exact_hex_digest() {
        assert!(valid_sha256(
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        ));
        for value in [
            "",
            "abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad00",
            "ga7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ] {
            assert!(!valid_sha256(value));
        }
    }

    #[test]
    fn hashes_streamed_bytes() {
        let mut input = io::Cursor::new(b"abc");
        assert_eq!(
            sha256_reader(&mut input).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
