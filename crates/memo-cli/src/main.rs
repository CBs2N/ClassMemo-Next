//! 运维命令行。
//!
//! 四个子命令：
//! * `inspect` —— 体检数据（SQLite 只读打开，不影响正在运行的服务）
//! * `migrate` —— 检查旧版 `store.json` 能否迁移（真正的迁移在服务启动时自动完成）
//! * `backup`  —— 手工跑一次备份（需要服务已停止，会占用单实例锁）
//!
//! v2 起数据落在 `<数据目录>/classmemo.sqlite3`；旧 `store.json` 仍可被
//! `inspect` / `migrate` 读取，服务首次启动时自动导入。

use std::path::{Path, PathBuf};

use memo_core::config::Config;
use memo_core::model::Db;

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("inspect");
    let config = Config::from_env();

    match cmd {
        "inspect" => inspect(&config),
        "migrate" => migrate(&config),
        "backup" => backup(&config),
        "-h" | "--help" | "help" => {
            print_help();
            Ok(())
        }
        other => {
            eprintln!("未知子命令：{other}");
            print_help();
            std::process::exit(2);
        }
    }
}

fn print_help() {
    println!(
        "班级门户运维命令行

用法：
  memo-cli inspect    体检数据（SQLite 只读；也可读旧 store.json）
  memo-cli migrate    检查旧版 store.json 能否迁移
  memo-cli backup     手工跑一次备份（需先停服务）

环境变量：
  DB_PATH        数据路径（默认 ./data/store.json；同目录会生成 classmemo.sqlite3）
  SESSION_SECRET 悄悄话会话 id 的 HMAC 密钥
"
    );
}

/// 数据目录与实际 SQLite 文件
fn db_file_of(config: &Config) -> PathBuf {
    let dir = config
        .db_path
        .parent()
        .unwrap_or(Path::new("."));
    dir.join(memo_core::store::SQLITE_FILE)
}

/// 体检数据
fn inspect(config: &Config) -> anyhow::Result<()> {
    let db_file = db_file_of(config);
    if db_file.exists() {
        println!("SQLite 数据库：{}", db_file.display());
        println!(
            "  大小：{} 字节",
            std::fs::metadata(&db_file)?.len()
        );
        // 只读打开：不会抢单实例锁，服务运行中也能体检
        let conn = rusqlite::Connection::open_with_flags(
            &db_file,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let mut stmt = conn.prepare("SELECT key, payload FROM collections")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut map = serde_json::Map::new();
        for row in rows {
            let (k, payload) = row?;
            map.insert(k, serde_json::from_str(&payload)?);
        }
        let db: Db = serde_json::from_value(serde_json::Value::Object(map))?;
        println!("  状态：可正常读取（SQLite 分片文档存储）");
        print_counts(&db);
        return Ok(());
    }

    // 还没有 SQLite：检查旧 JSON
    let path = &config.db_path;
    println!("SQLite 数据库尚未创建：{}", db_file.display());
    println!("旧数据文件：{}", path.display());
    if !path.exists() {
        println!("  状态：文件不存在（服务首次启动会自动创建空库）");
        return Ok(());
    }
    let raw = std::fs::read_to_string(path)?;
    match serde_json::from_str::<Db>(&raw) {
        Ok(db) => {
            println!("  状态：旧格式可正常解析，服务启动时会自动迁移");
            print_counts(&db);
        }
        Err(e) => {
            println!("  状态：❌ 解析失败 —— {e}");
            println!("  建议：先从 backups/ 里恢复，或人工检查该文件");
            std::process::exit(1);
        }
    }
    Ok(())
}

/// 迁移体检：旧版 store.json 仍可被自动导入
fn migrate(config: &Config) -> anyhow::Result<()> {
    let db_file = db_file_of(config);
    if db_file.exists() {
        println!("已存在 SQLite 数据库：{}", db_file.display());
        println!("  无需迁移（服务不会重复导入旧 JSON）。");
        return Ok(());
    }
    let path = &config.db_path;
    println!("检查旧数据文件：{}", path.display());
    if !path.exists() {
        anyhow::bail!("数据文件不存在：{}", path.display());
    }
    let raw = std::fs::read_to_string(path)?;
    let db: Db = serde_json::from_str(&raw)?;
    println!("  ✅ 格式兼容，可直接迁移");
    print_counts(&db);
    println!();
    println!("下一步：");
    println!("  1. 停掉旧服务（别让两个进程同时写同一份数据）");
    println!("  2. 备份：cp {}.bak {}", path.display(), path.display());
    println!("  3. 启动新后端：DB_PATH={} ./memo-server", path.display());
    println!("     （启动时会自动把旧 JSON 导入 {}）", memo_core::store::SQLITE_FILE);
    Ok(())
}

fn print_counts(db: &Db) {
    println!("  账号：{}", db.users.len());
    println!("  作业记录：{}", db.memos.len());
    println!("  会话：{}", db.sessions.len());
    println!("  公告：{}", db.announcements.len());
    println!("  留言墙：{}", db.wall.len());
    println!("  留言回复：{}", db.wall_replies.len());
    println!("  悄悄话：{}", db.messages.len());
    println!("  活动：{}", db.activities.len());
    println!("  投票：{}", db.votes.len());
    println!("  班费：{}", db.funds.len());
    println!("  收支：{}", db.finances.len());
    println!("  操作日志：{}", db.audit_log.len());
    println!("  生日祝福：{}", db.birthday_wishes.len());
}

/// 手工备份（在线备份需要写连接，会占用单实例锁）
fn backup(config: &Config) -> anyhow::Result<()> {
    let store = memo_core::store::Store::open(&config.db_path)
        .map_err(|e| anyhow::anyhow!("打不开数据（服务可能正在运行，请先停服务）：{e}"))?;
    let dir: PathBuf = config.backup_dir();
    std::fs::create_dir_all(&dir)?;
    let stamp = memo_core::time::now_str().replace(['/', ' ', ':'], "-");
    let dst = dir.join(format!("classmemo-manual-{stamp}.sqlite3"));
    store.backup_to(&dst)?;
    println!("✅ 已备份到 {}", dst.display());
    Ok(())
}
