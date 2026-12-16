//! 全局状态：数据、配置、加密密钥、WebSocket 广播、外部 HTTP 客户端。

use std::sync::Arc;

use memo_core::config::Config;
use memo_core::crypto::DmKey;
use memo_core::store::Store;
use zeroize::Zeroizing;

use crate::ws::WsHub;

/// 应用状态
pub struct AppState {
    /// 数据存储
    pub store: Store,
    /// 运行配置
    pub config: Config,
    /// 悄悄话加密密钥（拿不到就是 `None`，此时悄悄话功能关闭）
    pub dm_key: Option<DmKey>,
    /// WebSocket 广播中心
    pub ws: WsHub,
    /// 外部 HTTP 客户端（天气、法定假期、AI 代理、每日推送）
    pub http: reqwest::Client,
    /// 登录失败计数（按账号，不按 IP —— 同学共享校园网出口）
    pub login_guard: parking_lot::Mutex<LoginGuard>,
}

impl AppState {
    /// 组装状态
    pub fn new(store: Store, mut config: Config) -> Self {
        // Config 的每个克隆在 Drop 时都会擦除密钥。这里把本实例持有的 DM hex
        // 立即转移到 Zeroizing，用完即擦，运行期只保留 DmKey 的固定长度字节数组。
        let inline_key = config.dm_enc_key.take().map(Zeroizing::new);
        let dm_key = match inline_key.as_ref().map(|v| v.trim()).filter(|v| !v.is_empty()) {
            Some(hex) => memo_core::crypto::DmKey::from_hex(hex, memo_core::crypto::ENV_KEY).ok(),
            None => memo_core::crypto::load_key(&config.data_dir()).ok(),
        };
        if dm_key.is_none() {
            tracing::error!("[私聊加密] 私聊加密密钥不可用，私聊写入将被拒绝（503）");
        }
        let http = reqwest::Client::builder()
            .user_agent(format!("ClassMemo/{}", config.version))
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .unwrap_or_default();
        AppState {
            store,
            config,
            dm_key,
            ws: WsHub::new(),
            http,
            login_guard: parking_lot::Mutex::new(LoginGuard::default()),
        }
    }

    /// 私聊加密是否可用（密钥缺失时为 false；调用方必须拒绝写私聊）
    pub fn dm_ready(&self) -> bool {
        self.dm_key.is_some()
    }
}

/// 共享状态
pub type SharedState = Arc<AppState>;

// ---------------------------------------------------------------- 登录限流

/// 登录失败统计（**只按账号**，不按 IP）
///
/// 为什么按账号：学校/宿舍共享同一个出口 IP，按 IP 统计会让一个人的失败
/// 把同出口的其他同学一起限流 —— 正确密码也进不去。
#[derive(Debug, Default)]
pub struct LoginGuard {
    /// key = 账号名
    fails: std::collections::HashMap<String, FailState>,
}

/// 单个账号的失败状态
#[derive(Debug, Clone, Copy, Default)]
pub struct FailState {
    /// 连续失败次数
    pub n: u32,
    /// 本轮统计窗口的起点
    pub first: i64,
    /// 锁定截止时间
    pub until: i64,
    /// 上次失败时间
    pub last: i64,
}

/// 统计窗口（10 分钟）
pub const LOGIN_FAIL_WINDOW: i64 = 10 * 60 * 1000;
/// 锁定时长（10 分钟）
pub const LOGIN_LOCK_MS: i64 = 10 * 60 * 1000;
/// 触发锁定的失败次数
pub const LOGIN_MAX_PER_ACCOUNT: u32 = 5;
/// 失败表上限（超出时丢掉最旧的一半）
pub const LOGIN_FAIL_TABLE_MAX: usize = 5000;

impl LoginGuard {
    /// 判定某个账号当前能不能尝试登录。
    ///
    /// 返回 `None` 表示放行；`Some((文案, 重试秒数))` 表示拒绝。
    pub fn gate(&mut self, username: &str, now: i64) -> Option<(String, u64)> {
        self.trim_table();
        let key = username.to_string();
        let Some(s) = self.fails.get_mut(&key) else {
            return None;
        };
        // 统计窗口过期 → 重置
        if now - s.first > LOGIN_FAIL_WINDOW {
            self.fails.remove(&key);
            return None;
        }
        // 正在锁定期
        if s.until > 0 && now < s.until {
            let retry_after = ((s.until - now) as f64 / 1000.0).ceil() as u64;
            return Some((
                "失败次数过多，该账号已被暂时锁定，请稍后再试".to_string(),
                retry_after,
            ));
        }
        // 失败次数已达上限 → 这次直接锁定
        if s.n >= LOGIN_MAX_PER_ACCOUNT {
            s.until = now + LOGIN_LOCK_MS;
            return Some((
                "失败次数过多，该账号已被暂时锁定，请 10 分钟后再试".to_string(),
                (LOGIN_LOCK_MS / 1000) as u64,
            ));
        }
        // 退避：连续失败 n 次后必须间隔 n × 500ms
        let wait = s.n as i64 * 500 - (now - s.last);
        if s.n > 0 && wait > 0 {
            return Some((
                format!("尝试过于频繁，请 {:.1} 秒后再试", wait as f64 / 1000.0),
                ((wait as f64 / 1000.0).ceil()) as u64,
            ));
        }
        None
    }

    /// 记一次失败。返回是否因此进入锁定期
    pub fn record_failure(&mut self, username: &str, now: i64) -> bool {
        self.trim_table();
        let s = self.fails.entry(username.to_string()).or_insert(FailState {
            n: 0,
            first: now,
            until: 0,
            last: 0,
        });
        if now - s.first > LOGIN_FAIL_WINDOW {
            s.first = now;
            s.n = 0;
            s.until = 0;
        }
        s.n += 1;
        s.last = now;
        if s.n >= LOGIN_MAX_PER_ACCOUNT {
            s.until = now + LOGIN_LOCK_MS;
            return true;
        }
        false
    }

    /// 登录成功 → 清零
    pub fn clear(&mut self, username: &str) {
        self.fails.remove(username);
    }

    /// 失败表过大时丢掉最旧的一半
    fn trim_table(&mut self) {
        if self.fails.len() <= LOGIN_FAIL_TABLE_MAX {
            return;
        }
        let mut entries: Vec<(String, FailState)> =
            self.fails.drain().map(|(k, v)| (k, v)).collect();
        // 按统计窗口起点**降序**排，再截前一半 —— 留下最新的记录，丢掉最旧的。
        // （升序 + truncate 会反过来把最新的丢光，只留最旧的一批。）
        entries.sort_by_key(|(_, v)| std::cmp::Reverse(v.first));
        let keep = entries.len() / 2;
        entries.truncate(keep);
        self.fails = entries.into_iter().collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifth_failure_locks_account() {
        let mut g = LoginGuard::default();
        let now = 1_000_000i64;
        for i in 0..4 {
            assert!(!g.record_failure("u1", now + i), "第 {i} 次不该锁定");
        }
        // 第 5 次失败 → 锁定（响应文案是「10 分钟后再试」）
        assert!(g.record_failure("u1", now + 4), "第 5 次应锁定");
        // 锁定期内再试 → 「请稍后再试」，并给出剩余秒数
        let (msg, retry) = g.gate("u1", now + 5).unwrap();
        assert!(msg.contains("请稍后再试"), "{msg}");
        assert_eq!(retry, 600);
    }

    #[test]
    fn different_accounts_do_not_interfere() {
        let mut g = LoginGuard::default();
        let now = 1_000_000i64;
        for i in 0..5 {
            g.record_failure("u1", now + i);
        }
        // 另一个账号完全不受影响
        assert!(g.gate("u2", now + 5).is_none());
    }

    #[test]
    fn success_clears_counter() {
        let mut g = LoginGuard::default();
        let now = 1_000_000i64;
        g.record_failure("u1", now);
        g.record_failure("u1", now);
        g.clear("u1");
        assert!(g.gate("u1", now).is_none());
    }

    #[test]
    fn window_expiry_resets() {
        let mut g = LoginGuard::default();
        let now = 1_000_000i64;
        g.record_failure("u1", now);
        // 超过统计窗口后重新计数
        assert!(g.gate("u1", now + LOGIN_FAIL_WINDOW + 1).is_none());
    }
}
