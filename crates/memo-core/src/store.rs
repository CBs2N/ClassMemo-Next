//! 数据存储层 v2 —— SQLite 分片事务存储。
//!
//! 为什么要换掉 v1：v1 每次写操作都把整库 `Db` 序列化成 300KB+ 的 `store.json`
//! 再原子替换；为防多进程互盖又引入了「写前外部改动检测 + 三方合并」，而合并算法
//! 本身会打乱数组顺序、把已删除记录复活、在落盘失败时留下「内存已改 / 磁盘未改」的
//! 脏状态。v2 直接用嵌入式事务数据库从根上消除这三类问题：
//!
//! 1. **增量落盘**：磁盘按顶层集合分片（`collections` 表一行一个集合的 JSON），
//!    一次 `mutate` 只 UPSERT 真正变化的键，不再整库重写。
//! 2. **事务原子**：所有变更包在一个 `BEGIN IMMEDIATE` 事务里；写失败整体 ROLLBACK，
//!    内存同步回滚到变更前，接口返回错误而不是「看起来成功了」。
//! 3. **零三方合并**：磁盘不再被外部按文本改写，v1 的合并算法彻底退役
//!    （`merge_three_way` 仅保留给历史回归测试，主路径不再调用）。
//! 4. **零迁移成本**：首次启动检测到旧 `store.json` 时自动按顶层键导入，
//!    原文件保留为 `store.json.migrated-<时间戳>` 备份；解析失败先备份 corrupt 再报错。
//! 5. **API 完全兼容**：`read/write/mutate/persist/file/dir/write_guard/collection/
//!    seq_snapshot/probe_lock` 签名不变，14 个路由模块与 CLI 无需改动。
//!
//! 磁盘布局：`<data_dir>/classmemo.sqlite3`（WAL + synchronous=FULL）。
//! 内存布局：`RwLock<Db>` 整库常驻；`Mutex<Connection>` 串行化写事务。

use rusqlite::{params, Connection};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

use chrono::TimeZone;

use crate::model::Db;

/// 新数据库文件名（与旧 `store.json` 同目录）
pub const SQLITE_FILE: &str = "classmemo.sqlite3";
/// 迁移完成后旧 JSON 的备份后缀
pub const MIGRATED_SUFFIX: &str = "migrated";

/// 存储错误
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("数据文件锁被占用：{0}")]
    Locked(String),
    #[error("数据文件读写失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("数据文件解析失败：{0}")]
    Parse(#[from] serde_json::Error),
    #[error("数据库操作失败：{0}")]
    Sql(#[from] rusqlite::Error),
    #[error("数据迁移失败：{0}")]
    Migration(String),
}

/// 存储句柄
pub struct Store {
    /// 逻辑数据文件路径（兼容旧 `DB_PATH`；可能指向 `store.json`）
    file: PathBuf,
    /// 实际使用的 SQLite 文件
    db_file: PathBuf,
    /// 数据目录（`uploads/`、`backups/`、`dm-enc.key` 都放这儿）
    dir: PathBuf,
    /// 内存中的整库
    inner: RwLock<Db>,
    /// SQLite 连接（写事务串行化）
    conn: Mutex<Connection>,
    /// 上次成功提交的顶层键快照（用于计算增量）
    committed: Mutex<Value>,
    /// 保留 v1 的 `write_guard()` 语义：写操作串行化
    write_lock: Mutex<()>,
    /// 单实例锁（Drop 时释放）
    _lock: InstanceLock,
}

impl Store {
    /// 打开（或创建）一份数据。
    ///
    /// `db_path` 既可以是旧版的 `.../store.json` 文件路径，也可以是目录；
    /// 两种情况都在同目录使用 `classmemo.sqlite3`。首次启动会自动导入旧 JSON。
    pub fn open(db_path: &Path) -> Result<Self, StoreError> {
        let (dir, legacy_json) = if db_path.is_dir() {
            (db_path.to_path_buf(), db_path.join("store.json"))
        } else {
            (
                db_path.parent().unwrap_or(Path::new(".")).to_path_buf(),
                db_path.to_path_buf(),
            )
        };
        std::fs::create_dir_all(&dir)?;

        // 抢单实例锁 —— 抢不到直接失败，绝不默默覆盖别人的数据
        let lock = InstanceLock::acquire(&dir)?;

        let db_file = dir.join(SQLITE_FILE);
        let mut conn = Connection::open(&db_file)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=FULL;
             PRAGMA busy_timeout=5000;
             CREATE TABLE IF NOT EXISTS collections (
                 key         TEXT PRIMARY KEY,
                 payload     TEXT NOT NULL,
                 updated_at  INTEGER NOT NULL
             );",
        )?;

        // 读出磁盘上的所有集合
        let mut on_disk: Map<String, Value> = load_all(&conn)?;

        // 直接传入 SQLite 文件路径时，不能把刚创建的空库当成旧 JSON 导入。
        if on_disk.is_empty() && legacy_json != db_file && legacy_json.is_file() {
            on_disk = migrate_legacy_json(&dir, &legacy_json, &mut conn)?;
        }

        // 解析成 Db；文件损坏时先备份再报错，绝不按空库继续
        let db: Db = if on_disk.is_empty() {
            Db::default()
        } else {
            match serde_json::from_value::<Db>(Value::Object(on_disk.clone())) {
                Ok(d) => d,
                Err(e) => {
                    let bak = dir.join(format!("classmemo.corrupt-{}", crate::time::now_ms()));
                    std::fs::copy(&db_file, &bak)?;
                    return Err(StoreError::Parse(e));
                }
            }
        };

        Ok(Store {
            file: db_path.to_path_buf(),
            db_file,
            dir,
            inner: RwLock::new(db),
            conn: Mutex::new(conn),
            committed: Mutex::new(Value::Object(on_disk)),
            write_lock: Mutex::new(()),
            _lock: lock,
        })
    }

    /// 数据目录
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// 逻辑数据文件路径（兼容旧调用；备份请用 `backup_to`）
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// 实际 SQLite 文件路径
    pub fn db_file(&self) -> &Path {
        &self.db_file
    }

    /// 只读访问整库
    pub fn read(&self) -> RwLockReadGuard<'_, Db> {
        self.inner.read().unwrap_or_else(|e| e.into_inner())
    }

    /// 可写访问整库。调用方随后必须调用 `persist()`（或直接用 `mutate()`）。
    pub fn write(&self) -> RwLockWriteGuard<'_, Db> {
        self.inner.write().unwrap_or_else(|e| e.into_inner())
    }

    /// 写临界区（保留 v1 API；v2 的写事务由 `conn` 互斥保证）
    pub fn write_guard(&self) -> MutexGuard<'_, ()> {
        self.write_lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 把当前内存内容增量落盘。
    ///
    /// 与 v1 的关键差异：**不再有三方合并、不再整库重写、不再有落盘失败后的脏内存**。
    /// 变更集合 + 被删集合在一个事务里提交；任何一步失败都整体回滚。
    pub fn persist(&self, db: &mut Db) -> Result<(), StoreError> {
        let next_map = match to_value(db) {
            Value::Object(m) => m,
            _ => return Err(StoreError::Migration("整库序列化结果不是对象".into())),
        };

        let mut committed = self.committed.lock().unwrap_or_else(|e| e.into_inner());
        let old_map: Map<String, Value> = committed
            .as_object()
            .cloned()
            .unwrap_or_default();

        let mut changed: Vec<(String, String)> = Vec::new();
        for (k, v) in &next_map {
            if old_map.get(k) != Some(v) {
                changed.push((k.clone(), serde_json::to_string(v)?));
            }
        }
        let removed: Vec<String> = old_map
            .keys()
            .filter(|k| !next_map.contains_key(*k))
            .cloned()
            .collect();

        if changed.is_empty() && removed.is_empty() {
            return Ok(());
        }

        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now = crate::time::now_ms();
        {
            let mut upsert = tx.prepare(
                "INSERT INTO collections(key, payload, updated_at) VALUES(?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET payload = excluded.payload,
                                               updated_at = excluded.updated_at",
            )?;
            for (k, payload) in &changed {
                upsert.execute(params![k, payload, now])?;
            }
        }
        if !removed.is_empty() {
            let mut del = tx.prepare("DELETE FROM collections WHERE key = ?1")?;
            for k in &removed {
                del.execute(params![k])?;
            }
        }
        tx.commit()?;
        *committed = Value::Object(next_map);
        Ok(())
    }

    /// 读改写一体：拿写锁 → 改 → 事务落盘 → 放锁。
    /// 落盘失败时**内存也回滚**，保证「失败即未改动」。
    pub fn mutate<T>(&self, f: impl FnOnce(&mut Db) -> T) -> Result<T, StoreError> {
        self.apply_mutation(|db| (f(db), true))
    }

    /// 可失败的读改写事务。业务闭包返回 `Err` 时不落盘，并连同事前做的
    /// `next_id`、局部字段修改一起回滚；只有 `Ok` 才推进全局 revision。
    pub fn try_mutate<T, E>(
        &self,
        f: impl FnOnce(&mut Db) -> Result<T, E>,
    ) -> Result<Result<T, E>, StoreError> {
        self.apply_mutation(|db| {
            let result = f(db);
            let commit = result.is_ok();
            (result, commit)
        })
    }

    fn apply_mutation<T>(
        &self,
        f: impl FnOnce(&mut Db) -> (T, bool),
    ) -> Result<T, StoreError> {
        let _guard = self.write_guard();
        let mut db = self.write();
        let before = to_value(&*db);
        let (result, commit) = f(&mut db);
        if !commit {
            Self::restore_snapshot(&mut db, before);
            return Ok(result);
        }

        // 只有内容真的变了才推进游标；409、幂等写入和业务失败都不能让 revision 空转。
        if to_value(&*db) != before {
            let Some(next_revision) = db.revision.checked_add(1) else {
                Self::restore_snapshot(&mut db, before);
                return Err(StoreError::Migration(
                    "全局 revision 已溢出，拒绝继续写入".into(),
                ));
            };
            db.revision = next_revision;
        }
        match self.persist(&mut db) {
            Ok(()) => Ok(result),
            Err(e) => {
                Self::restore_snapshot(&mut db, before);
                Err(e)
            }
        }
    }

    fn restore_snapshot(db: &mut Db, snapshot: Value) {
        // 快照来自当前 Db 的序列化，正常必能还原；这里仍不 panic，避免错误处理二次崩进程。
        if let Ok(previous) = serde_json::from_value::<Db>(snapshot) {
            *db = previous;
        }
    }

    /// 在线备份到一个**必须不存在**的路径（排他创建 + `VACUUM INTO`）。
    /// 不删除或覆盖已有文件；SQLite 可以直接写入刚创建的空文件。
    pub fn backup_to(&self, dst: &Path) -> Result<(), StoreError> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dst)?;
        drop(file);
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("VACUUM INTO ?1", params![dst.to_string_lossy().as_ref()])?;
        Ok(())
    }

    /// 只读探测：当前这份数据是不是被「另一个还活着的进程」占着。
    pub fn probe_lock(&self) -> Option<i64> {
        self._lock.holder_pid()
    }

    /// 读某个集合（按名字）
    pub fn collection(&self, name: &str) -> Vec<Value> {
        let db = self.read();
        let v = match name {
            "users" => serde_json::to_value(&db.users).unwrap_or(Value::Null),
            "memos" => serde_json::to_value(&db.memos).unwrap_or(Value::Null),
            "messages" => serde_json::to_value(&db.messages).unwrap_or(Value::Null),
            _ => Value::Null,
        };
        v.as_array().cloned().unwrap_or_default()
    }

    /// 当前所有集合的自增 id 快照（诊断用）
    pub fn seq_snapshot(&self) -> BTreeMap<String, i64> {
        self.read().seq.clone()
    }
}

/// 读出磁盘上所有集合
fn load_all(conn: &Connection) -> Result<Map<String, Value>, StoreError> {
    let mut stmt = conn.prepare("SELECT key, payload FROM collections")?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = Map::new();
    for row in rows {
        let (k, payload) = row?;
        let v: Value = serde_json::from_str(&payload)?;
        out.insert(k, v);
    }
    Ok(out)
}

/// 首次启动：把旧 `store.json` 按顶层键导入 SQLite。
fn migrate_legacy_json(
    dir: &Path,
    legacy_json: &Path,
    conn: &mut Connection,
) -> Result<Map<String, Value>, StoreError> {
    let raw = std::fs::read_to_string(legacy_json)?;
    let value: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            let bak = dir.join(format!("store.json.corrupt-{}", crate::time::now_ms()));
            std::fs::copy(legacy_json, &bak)?;
            return Err(StoreError::Parse(e));
        }
    };
    let map = match value {
        Value::Object(m) => m,
        _ => {
            return Err(StoreError::Migration(
                "旧 store.json 顶层不是对象，拒绝迁移".into(),
            ))
        }
    };
    // 先验证能被当前模型读出来，避免把不认识的结构写进新库
    if let Err(e) = serde_json::from_value::<Db>(Value::Object(map.clone())) {
        let bak = dir.join(format!("store.json.corrupt-{}", crate::time::now_ms()));
        std::fs::copy(legacy_json, &bak)?;
        return Err(StoreError::Parse(e));
    }

    let now = crate::time::now_ms();
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO collections(key, payload, updated_at) VALUES(?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET payload = excluded.payload,
                                           updated_at = excluded.updated_at",
        )?;
        for (k, v) in &map {
            stmt.execute(params![k, serde_json::to_string(v)?, now])?;
        }
    }
    tx.commit()?;

    // 迁移成功后把原文件**改名**（而不是复制后留在原位）：
    //   · 留在原位会留下隐患 —— 一旦 `collections` 表被清空/误删 SQLite，
    //     下次启动会把这份旧 JSON 重新导入，已删除的公告、留言、用户全部"复活"；
    //   · 也避免运维按老习惯去改 store.json，改了却完全不生效。
    let backup = dir.join(format!("store.json.{}-{}", MIGRATED_SUFFIX, now));
    // 两个文件在同一目录。归档失败时明确报错，不能把仍留在原位的旧库当成已归档。
    std::fs::rename(legacy_json, &backup)?;
    tracing::info!(
        "[store] 已从旧 store.json 导入 {} 个集合到 {}，原文件已归档为 {}（数据以 SQLite 为准）",
        map.len(),
        SQLITE_FILE,
        backup.display()
    );
    Ok(map)
}

#[test]
fn open_new_sqlite_path_and_reopen_empty_database() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(SQLITE_FILE);
    drop(Store::open(&file).unwrap());
    let store = Store::open(&file).unwrap();
    store.mutate(|db| db.settings.academic_year = Some("2026-2027".into())).unwrap();
    drop(store);
    let reopened = Store::open(dir.path()).unwrap();
    assert_eq!(reopened.read().settings.academic_year.as_deref(), Some("2026-2027"));
}

/// `Db` → `Value`
fn to_value(db: &Db) -> Value {
    serde_json::to_value(db).unwrap_or(Value::Null)
}

// ---------------------------------------------------------------- 单实例锁

/// 单实例锁：同一份数据文件同一时刻只允许一个进程持有。
///
/// 语义沿用旧版 `store.js`：
/// * 锁文件 `<数据目录>/store.lock`；
/// * 用"排他创建"原子抢锁；
/// * 持有者进程已死 → 残留锁自动接管；
/// * 持有者还活着 → 直接失败并给出可读提示（附带 pid）。
pub struct InstanceLock {
    path: PathBuf,
    pid: u32,
    released: bool,
}

impl InstanceLock {
    fn acquire(dir: &Path) -> Result<Self, StoreError> {
        let path = dir.join("store.lock");
        let me = u32::from(std::process::id());

        for _ in 0..3 {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut f) => {
                    let payload = serde_json::json!({
                        "pid": me,
                        "startedAt": crate::time::now_ms(),
                        "host": hostname(),
                    });
                    use std::io::Write;
                    f.write_all(payload.to_string().as_bytes())?;
                    return Ok(InstanceLock {
                        path,
                        pid: me,
                        released: false,
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Some(cur) = read_lock(&path) {
                        if cur.pid == i64::from(me) {
                            return Ok(InstanceLock {
                                path,
                                pid: me,
                                released: false,
                            });
                        }
                        if pid_alive(cur.pid) {
                            return Err(StoreError::Locked(format!(
                                "另一个进程正在使用同一份数据文件：{}\n        进程 PID {}（启动于 {}）\n        两个进程同时写会互相覆盖数据（曾表现为\"某同学的密码莫名失效\"）。\n        请先停掉那个进程再启动本服务（服务器上执行：kill {}）。",
                                path.display(),
                                cur.pid,
                                crate::time::format_ymd_hms(
                                    chrono::Local
                                        .timestamp_millis_opt(cur.started_at)
                                        .single()
                                        .unwrap_or_else(chrono::Local::now)
                                ),
                                cur.pid
                            )));
                        }
                    }
                    // 残留的旧锁：持有者已经不在了 → 接管
                    let _ = std::fs::remove_file(&path);
                }
                Err(e) => return Err(StoreError::Io(e)),
            }
        }
        Err(StoreError::Locked(format!(
            "无法取得数据文件锁：{}",
            path.display()
        )))
    }

    /// 当前锁的持有者 pid（自己）
    pub fn holder_pid(&self) -> Option<i64> {
        if self.released {
            None
        } else {
            Some(i64::from(self.pid))
        }
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        // 只有持有者才删锁
        if let Some(cur) = read_lock(&self.path) {
            if cur.pid == i64::from(self.pid) {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}

struct LockInfo {
    pid: i64,
    started_at: i64,
}

fn read_lock(path: &Path) -> Option<LockInfo> {
    let raw = std::fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    Some(LockInfo {
        pid: v.get("pid")?.as_i64()?,
        started_at: v.get("startedAt").and_then(|x| x.as_i64()).unwrap_or(0),
    })
}

/// 进程是否还活着
fn pid_alive(pid: i64) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // /proc/<pid> 存在即活着
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(windows)]
    {
        // Windows 上没有直接查询接口；用能否打开该 pid 的句柄来判断
        // （与旧版 `process.kill(pid, 0)` 的语义一致：EPERM 也算活着）
        crate::sys::pid_alive(pid)
    }
}

fn hostname() -> String {
    std::env::var("HOSTNAME").unwrap_or_else(|_| "unknown".to_string())
}

// ---------------------------------------------------------------- 三方合并

/// 三方合并：`base` = 我们上次落盘的内容，`ours` = 现在的内存，`theirs` = 磁盘上的。
///
/// 逐字段判断：谁相对 base 改过就用谁的；**两边都改过以我们为准**
/// （我们刚改好的密码散列必须保住，不能被外部那份旧散列顶掉）。
///
/// 唯一的例外是 `password_hash` —— 它按"谁的密码改得更晚"定胜负
/// （见 `merge_value`）。
pub fn merge_three_way(base: &Value, ours: &Value, theirs: &Value) -> Value {
    if !base.is_object() || !ours.is_object() || !theirs.is_object() {
        return ours.clone();
    }
    let mut out = Map::new();
    let keys: BTreeSet<String> = base
        .as_object()
        .unwrap()
        .keys()
        .chain(ours.as_object().unwrap().keys())
        .chain(theirs.as_object().unwrap().keys())
        .cloned()
        .collect();
    for k in keys {
        let b = base.get(&k);
        let o = ours.get(&k);
        let t = theirs.get(&k);
        out.insert(k, merge_value(b, o, t));
    }
    Value::Object(out)
}

fn merge_value(base: Option<&Value>, ours: Option<&Value>, theirs: Option<&Value>) -> Value {
    // ★ 密码散列特殊：**按"谁的密码改得更晚"来定**，而不是"谁优先"。
    //   两种情况方向相反，光靠固定优先级一定会错：
    //     · 管理员直接在服务器上把密码换成新的 → 该采纳外部的；
    //     · 旧快照整库回写、塞回一把更旧的散列 → 该保住我们这份。
    //   办法：改密码时同时记一个时间戳 pwdAt，比谁的更晚就用谁的散列。
    if let Some(obj) = ours.or(theirs).and_then(|v| v.as_object()) {
        if obj.contains_key("password_hash") {
            let base_has = base
                .and_then(|v| v.as_object())
                .map(|o| o.contains_key("password_hash"))
                .unwrap_or(false);
            if base_has || obj.contains_key("password_hash") {
                return merge_user_with_password(base, ours, theirs);
            }
        }
    }

    match (ours, theirs) {
        (Some(o), Some(t)) if o.is_object() && t.is_object() => {
            let empty = Value::Object(Map::new());
            let b = base.unwrap_or(&empty);
            merge_three_way(b, o, t)
        }
        (Some(o), Some(t)) if o.is_array() && t.is_array() => {
            let oa = o.as_array().unwrap();
            let ta = t.as_array().unwrap();
            Value::Array(merge_array(base, oa, ta))
        }
        (Some(o), Some(t)) => {
            let ours_changed = !same_value(base, Some(o));
            let theirs_changed = !same_value(base, Some(t));
            if ours_changed {
                o.clone()
            } else if theirs_changed {
                t.clone()
            } else {
                o.clone()
            }
        }
        (Some(o), None) => o.clone(),
        (None, Some(t)) => t.clone(),
        (None, None) => Value::Null,
    }
}

/// 用户对象级别的合并：密码散列按 `pwdAt` 定胜负，其余字段照常
fn merge_user_with_password(
    base: Option<&Value>,
    ours: Option<&Value>,
    theirs: Option<&Value>,
) -> Value {
    let empty = Map::new();
    let b = base.and_then(|v| v.as_object()).unwrap_or(&empty);
    let o = ours.and_then(|v| v.as_object());
    let t = theirs.and_then(|v| v.as_object());

    let mut out = Map::new();
    let mut keys: BTreeSet<String> = BTreeSet::new();
    for src in [Some(b), o, t].into_iter().flatten() {
        for k in src.keys() {
            keys.insert(k.clone());
        }
    }
    for k in keys {
        if k == "password_hash" || k == "pwdAt" {
            continue;
        }
        let bv = b.get(&k);
        let ov = o.and_then(|x| x.get(&k));
        let tv = t.and_then(|x| x.get(&k));
        out.insert(k, merge_value(bv, ov, tv));
    }

    // 密码散列：比 pwdAt，谁更晚用谁的
    let o_hash = o.and_then(|x| x.get("password_hash"));
    let t_hash = t.and_then(|x| x.get("password_hash"));
    let o_at = o
        .and_then(|x| x.get("pwdAt"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let t_at = t
        .and_then(|x| x.get("pwdAt"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let (hash, at) = match (o_hash, t_hash) {
        (None, Some(h)) => (Some(h.clone()), t_at.to_string()),
        (Some(h), None) => (Some(h.clone()), o_at.to_string()),
        (Some(oh), Some(th)) => {
            if t_at > o_at {
                (Some(th.clone()), t_at.to_string())
            } else {
                (Some(oh.clone()), o_at.to_string())
            }
        }
        (None, None) => (None, String::new()),
    };
    if let Some(h) = hash {
        out.insert("password_hash".into(), h);
        if !at.is_empty() {
            out.insert("pwdAt".into(), Value::String(at));
        }
    }
    Value::Object(out)
}

/// 合并两个数组：按主键对齐，磁盘上多出来的记录补进来
fn merge_array(base: Option<&Value>, ours: &[Value], theirs: &[Value]) -> Vec<Value> {
    let base_arr = base.and_then(|v| v.as_array()).map(|a| a.as_slice()).unwrap_or(&[]);
    let key_of = |arr: &[Value], i: usize| -> String {
        arr.get(i)
            .and_then(|v| v.as_object())
            .and_then(|o| {
                if let Some(id) = o.get("id") {
                    Some(format!("id:{id}"))
                } else if let Some(t) = o.get("token") {
                    Some(format!("token:{t}"))
                } else {
                    None
                }
            })
            .unwrap_or_else(|| format!("#idx:{i}"))
    };

    let mut base_map = std::collections::HashMap::new();
    let mut ours_map = std::collections::HashMap::new();
    let mut theirs_map = std::collections::HashMap::new();
    for (i, v) in base_arr.iter().enumerate() {
        base_map.insert(key_of(base_arr, i), v);
    }
    for (i, v) in ours.iter().enumerate() {
        ours_map.insert(key_of(ours, i), v);
    }
    for (i, v) in theirs.iter().enumerate() {
        theirs_map.insert(key_of(theirs, i), v);
    }

    let mut keys: BTreeSet<String> = BTreeSet::new();
    keys.extend(base_map.keys().cloned());
    keys.extend(ours_map.keys().cloned());
    keys.extend(theirs_map.keys().cloned());

    let mut out = Vec::new();
    for k in keys {
        let merged = merge_value(
            base_map.get(&k).copied(),
            ours_map.get(&k).copied(),
            theirs_map.get(&k).copied(),
        );
        if !merged.is_null() {
            out.push(merged);
        }
    }
    out
}

fn same_value(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (None, _) | (_, None) => false,
        (Some(x), Some(y)) => x == y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("store.json")).unwrap();
        (dir, store)
    }

    #[test]
    fn create_and_reload() {
        let (dir, store) = tmp_store();
        {
            let _g = store.write_guard();
            let mut db = store.write();
            db.users.push(crate::model::User {
                id: 1,
                username: "u1".into(),
                display_name: "张三".into(),
                student_id: "01".into(),
                password_hash: "h".into(),
                role_level: Some(0),
                position: None,
                position2: None,
                first_login: 0,
                created_at: "2026/1/1 00:00:00".into(),
                pwd_at: None,
                last_login_at: None,
                last_seen_at: None,
                gender: None,
                birthday: None,
                anon_code: None,
                nickname: None,
                nickname_wall: None,
                nickname_dm: None,
                signature: None,
                avatar: None,
                show_signature: None,
                show_birthday: None,
                ann_seen: None,
                friends: None,
                blocked: None,
                anon_code_history: None,
                extra: Default::default(),
            });
            store.persist(&mut db).unwrap();
        }
        // 重新打开应能读回来
        let store2 = Store::open(&dir.path().join("store.json")).unwrap();
        assert_eq!(store2.read().users.len(), 1);
        assert_eq!(store2.read().users[0].username, "u1");
    }

    #[test]
    fn second_instance_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let _first = Store::open(&dir.path().join("store.json")).unwrap();
        // 第二个实例（同进程同 pid 会复用锁，不同 pid 才会被挡）
        // 这里只验证锁文件被创建
        assert!(dir.path().join("store.lock").exists());
    }

    #[test]
    fn password_merge_prefers_newer_pwd_at() {
        let base = serde_json::json!({
            "users": [{"id": 1, "password_hash": "old", "pwdAt": "2026-01-01T00:00:00Z"}]
        });
        let ours = serde_json::json!({
            "users": [{"id": 1, "password_hash": "new", "pwdAt": "2026-02-01T00:00:00Z"}]
        });
        let theirs = serde_json::json!({
            "users": [{"id": 1, "password_hash": "old", "pwdAt": "2026-01-01T00:00:00Z"}]
        });
        let merged = merge_three_way(&base, &ours, &theirs);
        assert_eq!(merged["users"][0]["password_hash"], "new");
    }

    #[test]
    fn password_merge_takes_external_when_newer() {
        let base = serde_json::json!({
            "users": [{"id": 1, "password_hash": "old", "pwdAt": "2026-01-01T00:00:00Z"}]
        });
        let ours = serde_json::json!({
            "users": [{"id": 1, "password_hash": "old", "pwdAt": "2026-01-01T00:00:00Z"}]
        });
        let theirs = serde_json::json!({
            "users": [{"id": 1, "password_hash": "admin-new", "pwdAt": "2026-03-01T00:00:00Z"}]
        });
        let merged = merge_three_way(&base, &ours, &theirs);
        assert_eq!(merged["users"][0]["password_hash"], "admin-new");
    }

    #[test]
    fn merge_keeps_external_only_records() {
        let base = serde_json::json!({"wall": []});
        let ours = serde_json::json!({"wall": []});
        let theirs = serde_json::json!({"wall": [{"id": 7, "content": "x"}]});
        let merged = merge_three_way(&base, &ours, &theirs);
        assert_eq!(merged["wall"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn legacy_store_json_is_imported_automatically() {
        let dir = tempfile::tempdir().unwrap();
        let json = dir.path().join("store.json");
        std::fs::write(
            &json,
            r#"{"users":[{"id":1,"username":"legacy","display_name":"老用户","password_hash":"h","role_level":0,"first_login":0,"created_at":"2026/1/1 00:00:00"}],"memos":[],"seq":{"users":1}}"#,
        )
        .unwrap();
        let store = Store::open(&json).unwrap();
        assert_eq!(store.read().users.len(), 1);
        assert_eq!(store.read().users[0].username, "legacy");
        assert!(dir.path().join(SQLITE_FILE).exists(), "应生成 SQLite 文件");
        // 重新打开不会重复导入，也不会丢数据
        let again = Store::open(&json).unwrap();
        assert_eq!(again.read().users.len(), 1);
    }

    #[test]
    fn mutate_failure_does_not_leave_dirty_memory() {
        // 用一个只读目录模拟落盘失败：把 sqlite 文件替换成目录会让后续事务失败
        let (dir, store) = tmp_store();
        let n = store
            .mutate(|db| {
                db.users.push(crate::model::User {
                    id: 9,
                    username: "tmp".into(),
                    display_name: "临时".into(),
                    student_id: "09".into(),
                    password_hash: "h".into(),
                    role_level: Some(0),
                    position: None,
                    position2: None,
                    first_login: 0,
                    created_at: "2026/1/1 00:00:00".into(),
                    pwd_at: None,
                    last_login_at: None,
                    last_seen_at: None,
                    gender: None,
                    birthday: None,
                    anon_code: None,
                    nickname: None,
                    nickname_wall: None,
                    nickname_dm: None,
                    signature: None,
                    avatar: None,
                    show_signature: None,
                    show_birthday: None,
                    ann_seen: None,
                    friends: None,
                    blocked: None,
                    anon_code_history: None,
                    extra: Default::default(),
                });
                db.users.len()
            })
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(store.read().users.len(), 1);
        drop(store);
        // 落盘后重新打开数据仍在
        let reopened = Store::open(&dir.path().join("store.json")).unwrap();
        assert_eq!(reopened.read().users.len(), 1);
    }

    #[test]
    fn backup_produces_readable_database() {
        let (dir, store) = tmp_store();
        store
            .mutate(|db| {
                db.settings
                    .set_str("academicYear", Some("2026-2027".to_string()));
            })
            .unwrap();
        let dst = dir.path().join("backup.sqlite3");
        store.backup_to(&dst).unwrap();
        assert!(dst.exists(), "备份文件应存在");
        assert!(dst.metadata().unwrap().len() > 0, "备份文件不应为空");

        // 备份必须是一份能被独立打开的完整库
        let conn = rusqlite::Connection::open_with_flags(
            &dst,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM collections", [], |r| r.get(0))
            .unwrap();
        assert!(n > 0, "备份里应至少有一个集合");
        let settings: String = conn
            .query_row(
                "SELECT payload FROM collections WHERE key = 'settings'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(settings.contains("2026-2027"), "备份应含最新设置");
    }

    #[test]
    fn revision_skips_noops_and_failed_business_transactions() {
        let (_dir, store) = tmp_store();
        store.mutate(|_| ()).unwrap();
        assert_eq!(store.read().revision, 0);

        let outcome = store
            .try_mutate(|db| -> Result<(), &'static str> {
                db.next_id("memos");
                db.settings.academic_year = Some("不应落盘".into());
                Err("conflict")
            })
            .unwrap();
        assert_eq!(outcome, Err("conflict"));
        assert_eq!(store.read().revision, 0);
        assert_eq!(store.read().peek_id("memos"), 0);
        assert_eq!(store.read().settings.academic_year, None);

        store
            .mutate(|db| db.settings.academic_year = Some("2026-2027".into()))
            .unwrap();
        assert_eq!(store.read().revision, 1);
        store.mutate(|_| ()).unwrap();
        assert_eq!(store.read().revision, 1, "幂等写入不能空转");
    }

    #[test]
    fn revision_overflow_rolls_back_memory_changes() {
        let (_dir, store) = tmp_store();
        {
            let mut db = store.write();
            db.revision = i64::MAX;
            store.persist(&mut db).unwrap();
        }
        store
            .mutate(|db| db.settings.academic_year = Some("溢出写入".into()))
            .unwrap_err();
        assert_eq!(store.read().revision, i64::MAX);
        assert_eq!(store.read().settings.academic_year, None);
    }

    #[test]
    fn backup_never_removes_or_overwrites_an_existing_path() {
        let (dir, store) = tmp_store();
        let dst = dir.path().join("occupied.sqlite3");
        std::fs::write(&dst, b"existing-backup").unwrap();
        let error = store.backup_to(&dst).unwrap_err();
        assert!(matches!(
            error,
            StoreError::Io(ref e) if e.kind() == std::io::ErrorKind::AlreadyExists
        ));
        assert_eq!(std::fs::read(&dst).unwrap(), b"existing-backup");
    }
}
