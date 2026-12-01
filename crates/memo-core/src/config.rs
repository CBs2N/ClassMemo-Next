//! 运行配置。环境变量优先，便于服务器部署时覆盖。

use std::path::PathBuf;

/// 版本号。唯一真相是仓库根 `version.json`，由 `build.rs` 注入。
pub const VERSION: &str = env!("CLASSMEMO_VERSION");

/// 会话签名密钥。
///
/// **生产环境务必用环境变量覆盖成随机串。**
/// ⚠️ 改动它会让所有历史悄悄话会话 id 失效（会话 id 是它的 HMAC），
/// 而且**无法恢复** —— 改了等于把所有悄悄话历史都找不回来了。
pub const DEFAULT_SESSION_SECRET: &str = "cb2n-memo-dev-secret-please-change";

/// 运行配置
#[derive(Debug, Clone)]
pub struct Config {
    /// 监听端口
    pub port: u16,
    /// 监听地址
    pub host: String,
    /// 数据文件路径
    pub db_path: PathBuf,
    /// 会话密钥（用于悄悄话会话 id 的 HMAC）
    pub session_secret: String,
    /// 应用版本号
    pub version: String,
    /// 会话有效期（天）
    pub session_days: i64,
    /// 静态资源目录
    pub public_dir: PathBuf,
    /// 悄悄话加密密钥（`DM_ENC_KEY` 或密钥文件）
    pub dm_enc_key: Option<String>,
    /// 悄悄话加密密钥文件
    pub dm_enc_key_file: Option<PathBuf>,
}

impl Config {
    /// 从环境变量读取配置
    pub fn from_env() -> Self {
        let db_path = std::env::var("DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("./data/store.json"));
        // 旧版 `DB_PATH` 指的是**目录**，实际文件叫 `store.json`；
        // 这里兼容一下：给的是目录（或没有扩展名，如 `C:/data`、`/var/lib/memo`）就补上文件名。
        // 只判断 `is_dir()` 不够 —— 首次部署时目录还不存在，会被当成文件路径，
        // 结果 SQLite 文件被建到上一级目录里。
        let db_path = if db_path.is_dir() || db_path.extension().is_none() {
            db_path.join("store.json")
        } else {
            db_path
        };
        Config {
            port: std::env::var("PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(3000),
            host: std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".into()),
            db_path,
            session_secret: std::env::var("SESSION_SECRET")
                .unwrap_or_else(|_| DEFAULT_SESSION_SECRET.into()),
            version: std::env::var("APP_VERSION").unwrap_or_else(|_| format!("v{VERSION}")),
            // 上界 3650 天：避免 `session_days * 86400000` 在 i64 里溢出，
            // 也避免运维填个天文数字让会话永不过期。
            session_days: std::env::var("SESSION_DAYS")
                .ok()
                .and_then(|d| d.parse::<i64>().ok())
                .unwrap_or(30)
                .clamp(1, 3650),
            public_dir: std::env::var("PUBLIC_DIR")
                .map(PathBuf::from)
                // 前端构建产物在 apps/web/dist；指向不存在的 ./public 会让首页直接 404。
                .unwrap_or_else(|_| PathBuf::from("./apps/web/dist")),
            dm_enc_key: std::env::var("DM_ENC_KEY").ok(),
            dm_enc_key_file: std::env::var("DM_ENC_KEY_FILE").ok().map(PathBuf::from),
        }
    }

    /// 数据目录（`uploads/`、`backups/`、`dm-enc.key` 都放这儿）
    pub fn data_dir(&self) -> PathBuf {
        self.db_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// 上传目录
    pub fn upload_dir(&self) -> PathBuf {
        std::env::var("UPLOAD_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| self.data_dir().join("uploads"))
    }

    /// 备份目录
    pub fn backup_dir(&self) -> PathBuf {
        self.data_dir().join("backups")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sane() {
        let c = Config::from_env();
        assert!(c.port > 0);
        assert_eq!(c.session_days, 30);
        // 不写死具体版本：跟着 version.json 走，否则每次发版都要改测试
        assert_eq!(c.version, format!("v{VERSION}"));
    }
}
