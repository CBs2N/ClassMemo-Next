//! 网页端更新检测：比较服务端 version.json / 入口 js，决定是否刷新窗口。

use chrono::Local;
use serde::Serialize;
use tauri::AppHandle;

use crate::config::{self, Config};
use crate::server;
use crate::state::AppState;
use crate::windows;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    pub version: String,
    pub entry: String,
    pub has_update: bool,
}

/// 一次比对得出的结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    pub has_update: bool,
    pub first_run: bool,
    /// 配置里的 last_* 是否需要落盘
    pub dirty: bool,
}

/// 纯比较逻辑：`version` 为空表示服务器没给 version.json，只有入口文件名可比。
pub fn evaluate(last_web_version: &str, last_entry: &str, version: &str, entry: &str) -> Decision {
    let has_version = !version.is_empty();
    // 「首次运行」两个字段都空才算：没版本号时 last_web_version 永远是空，
    // 只看它会把每一次检测都当成首检，更新永远检测不出来。
    let first_run = last_web_version.is_empty() && last_entry.is_empty();
    let entry_changed = !entry.is_empty() && !last_entry.is_empty() && last_entry != entry;
    let has_update = if first_run {
        false
    } else if has_version {
        last_web_version != version || entry_changed
    } else {
        entry_changed
    };
    let dirty = last_entry != entry || (has_version && last_web_version != version);
    Decision {
        has_update,
        first_run,
        dirty,
    }
}

/// 把本次结果写回配置，返回是否真的有改动（决定要不要落盘）。
pub fn record(cfg: &mut Config, version: &str, entry: &str) -> bool {
    let mut dirty = cfg.last_entry != entry;
    // 没版本号就别写 last_web_version，否则空串会顶掉上一次的真版本号
    if !version.is_empty() && cfg.last_web_version != version {
        cfg.last_web_version = version.to_string();
        dirty = true;
    }
    cfg.last_entry = entry.to_string();
    dirty
}

pub fn do_check(app: &AppHandle, state: &AppState) -> Result<CheckResult, String> {
    let base = state.config_snapshot()?.base();
    let (version, entry) = server::fetch_web_meta(&base)?;

    // 网络请求期间可能已经切换站点，旧响应不能覆盖新站点的版本信息。
    let decision = {
        let mut cfg = state.lock_config()?;
        if cfg.base() != base {
            return Err("服务器地址已更改，请重新检查更新".into());
        }
        let decision = evaluate(&cfg.last_web_version, &cfg.last_entry, &version, &entry);
        if decision.dirty {
            let mut next = cfg.clone();
            record(&mut next, &version, &entry);
            config::save(app, &next)?;
            *cfg = next;
        }
        let mut rt = state.lock_runtime()?;
        // 拿不到版本号时保留上一次显示值，不要用空串把 UI 上的版本号抹掉
        if !version.is_empty() {
            rt.web_version = version.clone();
        }
        rt.last_check = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        rt.has_update = decision.has_update;
        decision
    };

    if decision.has_update && !decision.first_run {
        windows::reload_web_window(app, &base);
        windows::reload_float_window(app, &base);
    }
    Ok(CheckResult {
        version,
        entry,
        has_update: decision.has_update,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_with(web: &str, entry: &str) -> Config {
        let mut cfg = Config::default();
        cfg.last_web_version = web.to_string();
        cfg.last_entry = entry.to_string();
        cfg
    }

    #[test]
    fn first_run_is_never_an_update() {
        let d = evaluate("", "", "3.5.2", "index-a.js");
        assert!(d.first_run);
        assert!(!d.has_update);
        assert!(d.dirty);

        let empty = evaluate("", "", "", "");
        assert!(empty.first_run);
        assert!(!empty.has_update);
        assert!(!empty.dirty);
    }

    #[test]
    fn same_version_same_entry_is_quiet() {
        let d = evaluate("3.5.2", "index-a.js", "3.5.2", "index-a.js");
        assert!(!d.has_update);
        assert!(!d.first_run);
        assert!(!d.dirty);
    }

    #[test]
    fn version_bump_triggers_reload() {
        let d = evaluate("3.5.1", "index-a.js", "3.5.2", "index-a.js");
        assert!(d.has_update);
        assert!(d.dirty);
    }

    #[test]
    fn entry_change_without_version_triggers_reload() {
        let d = evaluate("3.5.2", "index-a.js", "", "index-b.js");
        assert!(d.has_update);
        assert!(d.dirty);
    }

    #[test]
    fn entry_change_needs_a_previous_entry() {
        let d = evaluate("3.5.2", "", "", "index-b.js");
        assert!(!d.has_update);
        assert!(d.dirty);
    }

    #[test]
    fn record_keeps_last_web_version_when_version_missing() {
        let mut cfg = cfg_with("3.5.2", "index-a.js");
        let dirty = record(&mut cfg, "", "index-b.js");
        assert!(dirty);
        assert_eq!(cfg.last_web_version, "3.5.2");
        assert_eq!(cfg.last_entry, "index-b.js");
    }

    #[test]
    fn record_writes_both_fields_when_version_present() {
        let mut cfg = cfg_with("3.5.1", "index-a.js");
        assert!(record(&mut cfg, "3.5.2", "index-b.js"));
        assert_eq!(cfg.last_web_version, "3.5.2");
        assert_eq!(cfg.last_entry, "index-b.js");
    }

    #[test]
    fn record_without_change_is_not_dirty() {
        let mut cfg = cfg_with("3.5.2", "index-a.js");
        assert!(!record(&mut cfg, "3.5.2", "index-a.js"));
    }
}
