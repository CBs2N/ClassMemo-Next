//! 进程内共享状态。锁只在内存操作时持有；I/O、网络、窗口调用前先取快照再释放。

use std::sync::{Mutex, MutexGuard};
use url::Url;

use crate::config::Config;

/// 更新检测相关的运行态（不落盘，重启即清空）。
#[derive(Debug, Clone, Default)]
pub struct RuntimeInfo {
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
    fn home_url_missing_is_an_error() {
        assert_eq!(HomeUrl::new(None).get().unwrap_err(), "设置页地址未记录");
    }
}
