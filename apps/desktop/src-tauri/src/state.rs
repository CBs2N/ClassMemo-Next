//! 进程内共享状态。配置提交时串行写本地文件；网络、窗口调用放到锁外。

use std::sync::{Mutex, MutexGuard};
use url::Url;

use crate::config::{self, Config};

/// 更新检测相关的运行态（不落盘，重启即清空）。
#[derive(Debug, Clone, Default)]
pub struct RuntimeInfo {
    pub client_update: Option<crate::client_update::UpdateStatus>,
    pub web_version: String,
    pub last_check: String,
    pub has_update: bool,
}

pub struct AppState {
    config: Mutex<Config>,
    runtime: Mutex<RuntimeInfo>,
}

impl AppState {
    pub fn new(cfg: Config) -> Self {
        Self {
            runtime: Mutex::new(RuntimeInfo {
                client_update: None,
                // 启动时先用上次记录的服务端版本号占位，避免设置页显示空白
                web_version: cfg.last_web_version.clone(),
                last_check: String::new(),
                has_update: false,
            }),
            config: Mutex::new(cfg),
        }
    }

    pub fn lock_config(&self) -> Result<MutexGuard<'_, Config>, String> {
        self.config
            .lock()
            .map_err(|_| "配置状态锁已损坏".to_string())
    }

    pub fn lock_runtime(&self) -> Result<MutexGuard<'_, RuntimeInfo>, String> {
        self.runtime
            .lock()
            .map_err(|_| "运行状态锁已损坏".to_string())
    }

    pub fn config_snapshot(&self) -> Result<Config, String> {
        Ok(self.lock_config()?.clone())
    }

    /// 同一时刻只能有一个写入者使用临时文件，写入失败时保留上次成功的配置。
    pub fn save_change(
        &self,
        app: &tauri::AppHandle,
        apply: impl FnOnce(&mut Config),
    ) -> Result<Config, String> {
        self.commit(apply, |cfg| config::save(app, cfg))
    }

    fn commit(
        &self,
        apply: impl FnOnce(&mut Config),
        save: impl FnOnce(&Config) -> Result<(), String>,
    ) -> Result<Config, String> {
        let mut current = self.lock_config()?;
        let mut next = current.clone();
        apply(&mut next);
        save(&next)?;
        *current = next.clone();
        Ok(next)
    }

    pub fn runtime_snapshot(&self) -> Result<RuntimeInfo, String> {
        Ok(self.lock_runtime()?.clone())
    }
}

/// 设置页（本地启动器）的原始地址，托盘「设置」用它把主窗口导航回去。
pub struct HomeUrl(Mutex<Option<Url>>);

impl HomeUrl {
    pub fn new(url: Option<Url>) -> Self {
        Self(Mutex::new(url))
    }

    pub fn get(&self) -> Result<Url, String> {
        self.0
            .lock()
            .map_err(|_| "设置页地址锁已损坏".to_string())?
            .clone()
            .ok_or_else(|| "设置页地址未记录".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_state_seeds_web_version_from_config() {
        let mut cfg = Config::default();
        cfg.last_web_version = "3.5.2".into();
        let state = AppState::new(cfg.clone());
        assert_eq!(state.config_snapshot().unwrap().last_web_version, "3.5.2");
        assert_eq!(state.runtime_snapshot().unwrap().web_version, "3.5.2");
        assert!(!state.runtime_snapshot().unwrap().has_update);
    }

    #[test]
    fn failed_save_does_not_leak_into_the_next_save() {
        let state = AppState::new(Config::default());
        let failed = state.commit(|c| c.auto_check = false, |_| Err("写入失败".into()));
        assert_eq!(failed.unwrap_err(), "写入失败");
        assert!(state.config_snapshot().unwrap().auto_check);
        state
            .commit(
                |c| c.auto_float = false,
                |c| {
                    assert!(c.auto_check);
                    assert!(!c.auto_float);
                    Ok(())
                },
            )
            .unwrap();
        assert!(!state.config_snapshot().unwrap().auto_float);
    }

    #[test]
    fn home_url_missing_is_an_error() {
        assert_eq!(HomeUrl::new(None).get().unwrap_err(), "设置页地址未记录");
    }
}
