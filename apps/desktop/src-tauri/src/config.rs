//! 配置文件：结构定义、schema 迁移、原子读写。

use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

use crate::logging;
use crate::server;

/// 编译期内置的服务器地址默认值。
///
/// **公开版构建里恒为空串**：地址只在构建「站内分发版」时由环境变量
/// `CLASSMEMO_DEFAULT_BASE` 注入，源码与公开仓库里都不出现真实地址。
///
/// 它的用处是让**老用户升级后不用重新填写服务器地址**：旧版把地址写死在
/// 客户端里，老用户的 config.json 里通常没有 `server_base`，升级后就会变成
/// 未配置。站内版在编译期带上地址，这个回落就能兜住。
pub const DEFAULT_BASE: &str = env!("CLASSMEMO_DEFAULT_BASE");

/// 配置结构版本。老版 config.json 没有这个字段 → 读到 0，触发一次性迁移。
pub const CONFIG_SCHEMA: u32 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_true")]
    pub auto_check: bool,
    /// 启动时自动显示课表悬浮窗
    #[serde(default = "default_true")]
    pub auto_float: bool,
    #[serde(default = "default_mode")]
    pub float_mode: String,
    #[serde(default = "default_true")]
    pub float_topmost: bool,
    #[serde(default = "default_opacity")]
    pub float_opacity: f64,
    #[serde(default = "default_true")]
    pub float_focus_mode: bool,
    #[serde(default)]
    pub float_simulate_day: u8,
    /// 悬浮窗位置，物理像素。
    #[serde(default)]
    pub float_x: Option<i32>,
    #[serde(default)]
    pub float_y: Option<i32>,
    /// 检测到有应用全屏（放映 / 游戏 / 视频）时，只隐藏任务栏条目，浮窗保持显示
    #[serde(default = "default_true")]
    pub hide_in_fullscreen: bool,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub last_web_version: String,
    #[serde(default)]
    pub last_entry: String,
    /// 平台地址（空 = 用内置默认）
    #[serde(default)]
    pub server_base: String,
    /// 配置结构版本。老版 config.json 没有这个字段 → 读到 0，触发一次性迁移。
    #[serde(default)]
    pub schema: u32,
}

fn default_true() -> bool {
    true
}
fn default_mode() -> String {
    "detailed".into()
}
fn default_opacity() -> f64 {
    1.0
}

impl Default for Config {
    fn default() -> Self {
        Self {
            auto_check: true,
            auto_float: true,
            float_mode: default_mode(),
            float_topmost: true,
            float_opacity: default_opacity(),
            float_focus_mode: true,
            float_simulate_day: 0,
            float_x: None,
            float_y: None,
            hide_in_fullscreen: true,
            auto_start: false,
            last_web_version: String::new(),
            last_entry: String::new(),
            server_base: String::new(),
            schema: CONFIG_SCHEMA,
        }
    }
}

impl Config {
    /// 环境变量 > 用户 config.json > 编译期内置默认值（公开版为空）。
    pub fn base(&self) -> String {
        resolve_base(
            std::env::var("CLASSMEMO_SERVER").ok(),
            &self.server_base,
            DEFAULT_BASE,
        )
    }

    /// 悬浮窗页面放在主站 dist 里，与主站同源 → 自动带登录 cookie
    pub fn float_url(&self) -> String {
        server::join(&self.base(), "float.html")
    }
}

fn resolve_base(env_value: Option<String>, configured: &str, default: &str) -> String {
    let raw = env_value
        .filter(|s| !s.trim().is_empty())
        .or_else(|| Some(configured.to_string()).filter(|s| !s.trim().is_empty()))
        .or_else(|| Some(default.to_string()).filter(|s| !s.trim().is_empty()))
        .unwrap_or_default();
    raw.trim().trim_end_matches('/').to_string()
}

pub fn path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("config.json"))
}

pub fn load(app: &AppHandle) -> Result<Config, String> {
    let p = path(app)?;
    let mut cfg = read_or_default(app, &p)?;
    migrate(app, &mut cfg)?;
    Ok(cfg)
}

fn read_or_default(app: &AppHandle, p: &Path) -> Result<Config, String> {
    let text = match fs::read(p) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(e) => return Err(format!("读取配置 {} 失败：{e}", p.display())),
    };
    match serde_json::from_slice::<Config>(&text) {
        Ok(c) => Ok(c),
        Err(e) => {
            backup_corrupt(app, p, &e.to_string())?;
            Ok(Config::default())
        }
    }
}

/// 解析失败不能直接覆盖：用户手改过 config.json、或上次写盘被中断，
/// 先把现场复制一份出来，事后还能人工找回设置。
fn backup_corrupt(app: &AppHandle, p: &Path, reason: &str) -> Result<(), String> {
    let ts = Utc::now().format("%Y%m%d%H%M%S%f");
    let mut bak = p.to_path_buf();
    bak.set_file_name(format!("config.json.corrupt-{ts}"));
    fs::copy(p, &bak).map_err(|e| format!("配置损坏且无法备份，已保留原文件：{e}"))?;
    logging::debug_log(
        app,
        &format!(
            "config.json 解析失败（{reason}），已备份为 {}",
            bak.display()
        ),
    );
    Ok(())
}

/// 从旧版升级：只补缺失字段，不重置用户已选的值。
fn migrate(app: &AppHandle, cfg: &mut Config) -> Result<(), String> {
    if cfg.schema >= CONFIG_SCHEMA {
        return Ok(());
    }
    cfg.schema = CONFIG_SCHEMA;
    if cfg.float_mode.trim().is_empty() {
        cfg.float_mode = default_mode();
    }
    save(app, cfg).map_err(|e| format!("保存迁移后的配置失败：{e}"))?;
    logging::debug_log(
        app,
        "config migrated to schema 3 (fill missing fields only)",
    );
    Ok(())
}

/// 原子写：先落 config.json.tmp 再 rename 覆盖，避免写一半断电/崩溃留下半个 JSON。
pub fn save(app: &AppHandle, c: &Config) -> Result<(), String> {
    let p = path(app)?;
    let mut tmp = p.clone();
    tmp.set_file_name("config.json.tmp");
    let text = serde_json::to_string_pretty(c).map_err(|e| e.to_string())?;
    if let Err(e) = fs::write(&tmp, text) {
        let _ = fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    if let Err(e) = fs::rename(&tmp, &p) {
        let _ = fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_stable() {
        let cfg = Config::default();
        assert!(cfg.auto_check);
        assert!(cfg.auto_float);
        assert!(cfg.float_topmost);
        assert_eq!(cfg.float_mode, "detailed");
        assert_eq!(cfg.float_opacity, 1.0);
        assert!(cfg.float_focus_mode);
        assert_eq!(cfg.float_simulate_day, 0);
        assert_eq!(cfg.float_x, None);
        assert_eq!(cfg.float_y, None);
        assert!(!cfg.auto_start);
        assert_eq!(cfg.schema, CONFIG_SCHEMA);
        assert!(cfg.last_web_version.is_empty());
        assert!(cfg.last_entry.is_empty());
        assert!(cfg.server_base.is_empty());
    }

    #[test]
    fn partial_config_keeps_user_choices() {
        // 老配置文件：缺 schema、缺 float_mode，但用户明确关掉过浮窗和置顶
        let cfg: Config =
            serde_json::from_str(r#"{"auto_float":false,"float_topmost":false}"#).unwrap();
        assert!(!cfg.auto_float);
        assert!(!cfg.float_topmost);
        assert_eq!(cfg.float_mode, "detailed");
        assert_eq!(cfg.float_opacity, 1.0);
        assert!(cfg.float_focus_mode);
        assert_eq!(cfg.schema, 0);
        assert!(cfg.auto_check);
    }

    #[test]
    fn base_precedence_env_over_config_over_compiled_default() {
        assert_eq!(
            resolve_base(
                Some(" https://env.example.com/ ".into()),
                "https://cfg.example.com",
                "https://built.example.com"
            ),
            "https://env.example.com"
        );
        assert_eq!(
            resolve_base(Some("   ".into()), "https://cfg.example.com/", "https://built.example.com"),
            "https://cfg.example.com"
        );
        // 用户自己填过地址时，编译期默认值不能覆盖它
        assert_eq!(
            resolve_base(None, "https://cfg.example.com", "https://built.example.com"),
            "https://cfg.example.com"
        );
        // 老用户升级：config.json 里没有地址，回落到编译期默认值（站内版）
        assert_eq!(resolve_base(None, "", "https://built.example.com"), "https://built.example.com");
        // 公开版：编译期默认值是空串 → 保持未配置，交给用户手填
        assert_eq!(resolve_base(None, "", ""), "");
        assert_eq!(resolve_base(None, "  ", ""), "");
    }
}
