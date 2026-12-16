//! 启动期的数据维护：裁剪、播种、迁移。
//!
//! 这些动作**幂等**：每次启动跑一遍，重复跑不会改变结果。
//! 顺序要紧：先回填再清理 —— 反过来的话，7 天前的登录记录已经被删掉，
//! 那批"登录过但字段是空的"用户就永远补不上 `last_login_at`。

use std::collections::BTreeMap;

use chrono::Timelike;

use crate::model::{Db, HomeBlock, HomeLayout};
use crate::time;

/// 操作日志保留天数
pub const LOG_KEEP_DAYS: i64 = 7;
/// 作业打勾保留天数（体量小，每人每天才一条）
pub const HW_KEEP_DAYS: i64 = 60;
/// 生日祝福保留天数
pub const BIRTHDAY_KEEP_DAYS: i64 = 60;

/// 主页内置板块的 key。前三个是"小条"（前端会把连着的小条并成一行）。
pub const HOME_BUILTIN_KEYS: [&str; 8] = [
    "greeting", "countdown", "progress", "weather", "birthday", "homework", "duty", "notices",
];
/// v2.28 之前的默认顺序（迁移用，别删）
pub const HOME_KEYS_LEGACY: [&str; 6] = [
    "homework", "duty", "notices", "countdown", "progress", "greeting",
];
/// 这一版新加的内置块。出现时机晚于任何一次用户改动，
/// 所以"布局里没有"只可能是"以前没有这个块"，可以安全补上。
pub const HOME_NEW_KEYS: [&str; 2] = ["birthday", "weather"];
/// 「补内置块」这个迁移做没做过 / 做到第几版。
///
/// `Settings` 没有这个强类型字段（也加不了），借 `extra` 存一条字符串。
/// 有了版本号才能保证**只补一次**：不然用户把 weather 块删掉，
/// 下次启动又被"补齐"回来，等于删不掉。
pub const HOME_LAYOUT_VERSION_KEY: &str = "homeLayoutVersion";
/// 当前布局版本（加 weather/birthday 之后的版本号）
pub const HOME_LAYOUT_VERSION: i64 = 2;

/// 匿名代号的字母表（去掉 I/O）
pub const CODE_LETTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
/// 匿名代号的数字表（去掉 0/1）
pub const CODE_DIGITS: &[u8] = b"23456789";

/// 默认主页布局
pub fn default_home_blocks() -> Vec<HomeBlock> {
    HOME_BUILTIN_KEYS
        .iter()
        .enumerate()
        .map(|(i, key)| HomeBlock {
            id: format!("b{}", i + 1),
            kind: "builtin".into(),
            hidden: false,
            key: Some((*key).to_string()),
            title: None,
            text: None,
            url: None,
            desc: None,
            extra: Default::default(),
        })
        .collect()
}

/// 启动时执行的全部维护动作。返回各动作的条数（便于日志与测试断言）。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MaintenanceReport {
    pub backfilled_last_login: usize,
    pub seeded_gender: usize,
    pub seeded_anon_codes: usize,
    pub seeded_home_layout: usize,
    pub pruned_logs: usize,
    pub pruned_homework: usize,
    pub pruned_birthday: usize,
}

/// 按顺序执行全部启动维护
pub fn run_startup_maintenance(db: &mut Db, now: chrono::DateTime<chrono::Local>) -> MaintenanceReport {
    let mut r = MaintenanceReport::default();
    // 顺序要紧：先回填再清理
    r.backfilled_last_login = backfill_last_login(db);
    r.seeded_gender = seed_gender(db);
    r.seeded_anon_codes = seed_anon_codes(db);
    r.seeded_home_layout = seed_home_layout(db);
    r.pruned_logs = prune_logs(db, now);
    r.pruned_homework = prune_homework_done(db, now);
    r.pruned_birthday = prune_birthday_wishes(db, now);
    r
}

/// 从操作日志里翻出每个人的"最后登录"时间，补进 `users.last_login_at`。
///
/// 只补没值的，不覆盖已有值。幂等。
fn backfill_last_login(db: &mut Db) -> usize {
    let mut latest: BTreeMap<String, chrono::NaiveDateTime> = BTreeMap::new();
    for l in &db.audit_log {
        if l.action != "login" || l.actor.is_empty() {
            continue;
        }
        let Some(t) = time::parse_local_time(&l.created_at) else {
            continue;
        };
        match latest.get(&l.actor) {
            Some(cur) if *cur >= t => {}
            _ => {
                latest.insert(l.actor.clone(), t);
            }
        }
    }
    if latest.is_empty() {
        return 0;
    }
    let mut n = 0;
    for u in &mut db.users {
        if u.last_login_at.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
            continue;
        }
        let Some(t) = latest.get(&u.username) else {
            continue;
        };
        u.last_login_at = Some(format_zh(*t));
        n += 1;
    }
    n
}

/// 把 `NaiveDateTime` 格式化成 `nowStr()` 的格式
fn format_zh(t: chrono::NaiveDateTime) -> String {
    use chrono::Datelike;
    format!(
        "{}/{}/{} {:02}:{:02}:{:02}",
        t.year(),
        t.month(),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

/// 播种性别（仅用于本地开发时的示例数据）。
///
/// 规则：**一律留空** —— 性别不该靠学号区间去猜，猜错别人的性别比空着尴尬得多。
/// 正式名单里的性别由管理员在后台逐个填写。
/// 只填没填过的，已经有值的不动。
fn seed_gender(db: &mut Db) -> usize {
    let mut n = 0;
    for u in &mut db.users {
        if u.gender.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
            continue;
        }
        // 只按职位填（班主任是明确身份）；学生性别一律留空，由管理员在后台逐个填写。
        if u.position.as_deref() == Some("班主任") {
            u.gender = Some("male".into());
            n += 1;
        }
    }
    n
}

/// 播种匿名代号：每位同学一个固定的「字母 + 数字」。
///
/// 24 × 8 = 192 种组合，全班几十人够用；撞了就换一个，直到唯一。
/// 字母去掉 I/O、数字去掉 0/1 —— 这几个在屏幕上最容易认错。
fn seed_anon_codes(db: &mut Db) -> usize {
    use rand::Rng;
    let mut taken: std::collections::HashSet<String> = db
        .users
        .iter()
        .filter_map(|u| u.anon_code.clone())
        .filter(|c| !c.is_empty())
        .collect();
    let mut rng = rand::thread_rng();
    let mut n = 0;
    for u in &mut db.users {
        if u.anon_code.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
            continue;
        }
        let mut code = String::new();
        for _ in 0..500 {
            let l = CODE_LETTERS[rng.gen_range(0..CODE_LETTERS.len())] as char;
            let d = CODE_DIGITS[rng.gen_range(0..CODE_DIGITS.len())] as char;
            let c = format!("{l}{d}");
            if !taken.contains(&c) {
                code = c;
                break;
            }
        }
        if code.is_empty() {
            continue; // 理论上到不了；真到了就留空，显示时退回「匿名同学」
        }
        u.anon_code = Some(code.clone());
        taken.insert(code);
        n += 1;
    }
    n
}

/// 主页布局播种。
///
/// 从来没配过就写一套默认的。已经配过的**一个块都不动** ——
/// 包括电教委员特意删掉的内置块：每次启动都去"补齐"缺的块，
/// 会把他删掉的块又变回来，等于删不掉。
/// 注意空数组也算"配过"（那是真的一个块都不想要）。
///
/// 因此「补新内置块」只对**升级上来的老库**做一次，做完在
/// `settings.extra["homeLayoutVersion"]` 上记版本号，之后永不再补。
fn seed_home_layout(db: &mut Db) -> usize {
    let version = home_layout_version(db);
    let mut n = 0;
    if db.settings.home_layout.is_none() {
        // 全新安装：直接给默认布局（已含新块），不需要回填
        db.settings.home_layout = Some(HomeLayout {
            blocks: default_home_blocks(),
            updated_at: String::new(),
            updated_by: String::new(),
            extra: Default::default(),
        });
        n += 1;
    } else if let Some(layout) = db.settings.home_layout.as_mut() {
        // 空数组也算"配过"，不动
        if version < HOME_LAYOUT_VERSION && !layout.blocks.is_empty() {
            if migrate_home_layout_order(layout) {
                n += 1;
            }
            n += backfill_home_new_keys(layout);
        }
    }
    // 迁移标记：无论这次有没有真的加块，都记下"已经做过"，
    // 否则用户删掉新块后每次启动都会被补回来。
    if version < HOME_LAYOUT_VERSION {
        db.settings
            .set_str(HOME_LAYOUT_VERSION_KEY, Some(HOME_LAYOUT_VERSION.to_string()));
    }
    n
}

/// 读主页布局的迁移版本号（没记过 = 0）
fn home_layout_version(db: &Db) -> i64 {
    db.settings
        .extra
        .get(HOME_LAYOUT_VERSION_KEY)
        .and_then(|v| v.as_str())
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0)
}

/// 只有"跟旧默认布局一模一样"的才整表换成新默认：
/// 块数相同、顺序与 key 完全一致、都是内置块、都没被隐藏、id 还是系统生成的 b1~b6。
fn migrate_home_layout_order(layout: &mut HomeLayout) -> bool {
    if layout.blocks.len() != HOME_KEYS_LEGACY.len() {
        return false;
    }
    let untouched = layout.blocks.iter().enumerate().all(|(i, b)| {
        b.kind == "builtin"
            && !b.hidden
            && b.key.as_deref() == Some(HOME_KEYS_LEGACY[i])
            && b.id == format!("b{}", i + 1)
    });
    if !untouched {
        return false;
    }
    layout.blocks = default_home_blocks();
    true
}

/// 把"这次新加的内置块"补进已有布局。
///
/// 插在学期进度后面（小条那一组的末尾）；找不到就插在作业前面；再不行就放最后。
/// 只补**确实没有**的那些 key，顺序和别的块一律不动。
///
/// 下标用 `Option<usize>` 表达"插哪儿"：`None` 才是"两者都没找到"。
/// 以前用 `i64` 且 `-1` 同时表示"没找到"和"插到最前"，`at < -1` 永远不成立，
/// 结果"既没 progress 也没 homework"的布局会把新块塞到第 0 位。
fn backfill_home_new_keys(layout: &mut HomeLayout) -> usize {
    let has: std::collections::HashSet<String> = layout
        .blocks
        .iter()
        .filter(|b| b.kind == "builtin")
        .filter_map(|b| b.key.clone())
        .collect();
    let mut added = 0;
    for key in HOME_NEW_KEYS {
        if has.contains(key) {
            continue;
        }
        // 插在 progress 之后；没有 progress 就插在 homework 之前；都没有就放末尾
        let at: Option<usize> = layout
            .blocks
            .iter()
            .rposition(|b| b.key.as_deref() == Some("progress"))
            .map(|i| i + 1)
            .or_else(|| {
                layout
                    .blocks
                    .iter()
                    .position(|b| b.key.as_deref() == Some("homework"))
            });
        let idx = at.unwrap_or(layout.blocks.len());
        layout.blocks.insert(
            idx,
            HomeBlock {
                id: format!("new-{key}"),
                kind: "builtin".into(),
                hidden: false,
                key: Some(key.to_string()),
                title: None,
                text: None,
                url: None,
                desc: None,
                extra: Default::default(),
            },
        );
        added += 1;
    }
    added
}

/// 裁剪操作日志（保留 7 天）。解析失败的条目保留，避免误删。
pub fn prune_logs(db: &mut Db, now: chrono::DateTime<chrono::Local>) -> usize {
    let cutoff = now - chrono::Duration::days(LOG_KEEP_DAYS);
    let before = db.audit_log.len();
    db.audit_log.retain(|l| match time::parse_local_time(&l.created_at) {
        Some(t) => t >= cutoff.naive_local(),
        None => true,
    });
    before - db.audit_log.len()
}

/// 裁剪作业打勾（保留 60 天）。日期解析不了的留着，宁可多占地也别误删。
pub fn prune_homework_done(db: &mut Db, now: chrono::DateTime<chrono::Local>) -> usize {
    let cutoff = now.date_naive() - chrono::Duration::days(HW_KEEP_DAYS);
    let before = db.homework_done.len();
    db.homework_done.retain(|r| match time::parse_ymd(&r.date) {
        Some(d) => d >= cutoff,
        None => true,
    });
    before - db.homework_done.len()
}

/// 裁剪生日祝福（保留 60 天）。
///
/// 判据是"祝福自带的日期"（那场生日是哪天），不是写入时间。
pub fn prune_birthday_wishes(db: &mut Db, now: chrono::DateTime<chrono::Local>) -> usize {
    let cutoff = now.date_naive() - chrono::Duration::days(BIRTHDAY_KEEP_DAYS);
    let before = db.birthday_wishes.len();
    db.birthday_wishes.retain(|w| match time::parse_ymd(&w.date) {
        Some(d) => d >= cutoff,
        None => true,
    });
    before - db.birthday_wishes.len()
}

// ---------------------------------------------------------------- 备份完整性

/// SQLite 文件头魔数
const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";

/// 重新打开一份备份产物做 `PRAGMA integrity_check`。
///
/// 返回 `true` 才算"这份备份能用"。以下情况一律按**不通过**处理（fail-closed）：
/// * 文件打不开 / 不是 SQLite（没有文件头魔数）；
/// * `integrity_check` 报错或返回了 `ok` 以外的任何结果（损坏、索引错乱）。
///
/// 只读打开，绝不修改被检查的文件。
pub fn verify_sqlite_file(path: &std::path::Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() < SQLITE_MAGIC.len() as u64 {
        return false;
    }
    // 先看文件头：空文件 / 半截文件 / 任意垃圾内容在 SQLite 眼里都可能是"合法的空库"，
    // 只靠 integrity_check 判不出来。
    let Ok(mut head) = std::fs::File::open(path) else {
        return false;
    };
    {
        use std::io::Read;
        let mut buf = [0u8; 16];
        if head.read_exact(&mut buf).is_err() || &buf != SQLITE_MAGIC {
            return false;
        }
    }
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let Ok(conn) = rusqlite::Connection::open_with_flags(path, flags) else {
        return false;
    };
    let Ok(mut stmt) = conn.prepare("PRAGMA integrity_check") else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
        return false;
    };
    let mut any = false;
    for row in rows {
        match row {
            // 只有唯一的 `ok` 才算通过；任何其它文案都是坏库
            Ok(v) if v == "ok" => any = true,
            _ => return false,
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AuditLog, User};

    fn user(id: i64, name: &str, sid: &str) -> User {
        User {
            id,
            username: format!("u{id}"),
            display_name: name.into(),
            student_id: sid.into(),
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
        }
    }

    fn now() -> chrono::DateTime<chrono::Local> {
        chrono::Local::now()
    }

    #[test]
    fn backfills_last_login_from_audit_log() {
        let mut db = Db::default();
        let mut u = user(1, "张三", "01");
        u.username = "zs01".into();
        db.users.push(u);
        db.audit_log.push(AuditLog {
            id: 1,
            actor: "zs01".into(),
            action: "login".into(),
            target: "".into(),
            detail: "".into(),
            created_at: "2026/11/6 15:51:08".into(),
            extra: Default::default(),
        });
        let n = backfill_last_login(&mut db);
        assert_eq!(n, 1);
        assert_eq!(db.users[0].last_login_at.as_deref(), Some("2026/11/6 15:51:08"));
        // 幂等
        assert_eq!(backfill_last_login(&mut db), 0);
    }

    #[test]
    fn seeds_gender_only_for_known_position() {
        // 学号不再用来猜性别：只有"班主任"这种职位是明确身份，其余一律留空。
        let mut db = Db::default();
        let mut a = user(1, "甲", "05");
        a.position = Some("班主任".into());
        db.users.push(a);
        db.users.push(user(2, "乙", "10"));
        db.users.push(user(3, "丙", "30"));
        db.users.push(user(4, "丁", "99"));
        let n = seed_gender(&mut db);
        assert_eq!(n, 1);
        assert_eq!(db.users[0].gender.as_deref(), Some("male"));
        assert_eq!(db.users[1].gender, None);
        assert_eq!(db.users[2].gender, None);
        assert_eq!(db.users[3].gender, None);
    }

    #[test]
    fn seeds_unique_anon_codes() {
        let mut db = Db::default();
        for i in 1..=5 {
            db.users.push(user(i, "同学", &format!("{i:02}")));
        }
        assert_eq!(seed_anon_codes(&mut db), 5);
        let codes: std::collections::HashSet<String> =
            db.users.iter().filter_map(|u| u.anon_code.clone()).collect();
        assert_eq!(codes.len(), 5);
        // 幂等
        assert_eq!(seed_anon_codes(&mut db), 0);
    }

    #[test]
    fn home_layout_migrates_only_when_untouched() {
        let mut layout = HomeLayout {
            blocks: HOME_KEYS_LEGACY
                .iter()
                .enumerate()
                .map(|(i, k)| HomeBlock {
                    id: format!("b{}", i + 1),
                    kind: "builtin".into(),
                    hidden: false,
                    key: Some(k.to_string()),
                    title: None,
                    text: None,
                    url: None,
                    desc: None,
                    extra: Default::default(),
                })
                .collect(),
            updated_at: String::new(),
            updated_by: String::new(),
            extra: Default::default(),
        };
        // 已升级过的库，即使用户把布局调回旧顺序，也不能在重启时恢复默认块。
        let mut db = Db::default();
        seed_home_layout(&mut db);
        db.settings.home_layout = Some(layout.clone());
        assert_eq!(seed_home_layout(&mut db), 0);
        assert_eq!(db.settings.home_layout.unwrap().blocks.len(), HOME_KEYS_LEGACY.len());

        assert!(migrate_home_layout_order(&mut layout));
        assert_eq!(layout.blocks.len(), HOME_BUILTIN_KEYS.len());
        assert_eq!(layout.blocks[0].key.as_deref(), Some("greeting"));

        // 用户动过布局（隐藏了一个块）→ 不迁移
        let mut layout2 = layout.clone();
        layout2.blocks[0].hidden = true;
        assert!(!migrate_home_layout_order(&mut layout2));
    }

    #[test]
    fn backfills_new_builtin_keys() {
        let mut layout = HomeLayout {
            blocks: default_home_blocks()
                .into_iter()
                .filter(|b| b.key.as_deref() != Some("weather") && b.key.as_deref() != Some("birthday"))
                .collect(),
            updated_at: String::new(),
            updated_by: String::new(),
            extra: Default::default(),
        };
        let n = backfill_home_new_keys(&mut layout);
        assert_eq!(n, 2);
        // 插在 progress 后面
        let idx = layout.blocks.iter().position(|b| b.key.as_deref() == Some("weather")).unwrap();
        let pidx = layout.blocks.iter().position(|b| b.key.as_deref() == Some("progress")).unwrap();
        assert_eq!(idx, pidx + 1);
    }

    #[test]
    fn backfill_happens_only_once() {
        // 老库：布局有过用户改动（缺 weather/birthday），没有版本号
        let mut db = Db::default();
        db.settings.home_layout = Some(HomeLayout {
            blocks: vec![
                HomeBlock {
                    id: "b1".into(),
                    kind: "builtin".into(),
                    hidden: false,
                    key: Some("greeting".into()),
                    title: None,
                    text: None,
                    url: None,
                    desc: None,
                    extra: Default::default(),
                },
                HomeBlock {
                    id: "b2".into(),
                    kind: "builtin".into(),
                    hidden: false,
                    key: Some("homework".into()),
                    title: None,
                    text: None,
                    url: None,
                    desc: None,
                    extra: Default::default(),
                },
            ],
            updated_at: String::new(),
            updated_by: String::new(),
            extra: Default::default(),
        });
        assert_eq!(seed_home_layout(&mut db), 2, "首次升级补两个新块");
        // 用户随后把补进来的块删掉
        if let Some(layout) = db.settings.home_layout.as_mut() {
            layout.blocks.retain(|b| {
                b.key.as_deref() != Some("weather") && b.key.as_deref() != Some("birthday")
            });
        }
        // 再次启动不能再补回来，否则用户永远删不掉
        assert_eq!(seed_home_layout(&mut db), 0, "补过一次之后不再补");
        let keys: Vec<&str> = db
            .settings
            .home_layout
            .as_ref()
            .map(|l| l.blocks.iter().filter_map(|b| b.key.as_deref()).collect())
            .unwrap_or_default();
        assert_eq!(keys, vec!["greeting", "homework"]);
    }

    #[test]
    fn prunes_old_logs_but_keeps_unparsable() {
        let mut db = Db::default();
        db.audit_log.push(AuditLog {
            id: 1,
            actor: "a".into(),
            action: "login".into(),
            target: String::new(),
            detail: String::new(),
            created_at: "2020/1/1 00:00:00".into(),
            extra: Default::default(),
        });
        db.audit_log.push(AuditLog {
            id: 2,
            actor: "a".into(),
            action: "login".into(),
            target: String::new(),
            detail: String::new(),
            created_at: "乱写的".into(),
            extra: Default::default(),
        });
        let n = prune_logs(&mut db, now());
        assert_eq!(n, 1);
        assert_eq!(db.audit_log.len(), 1);
        assert_eq!(db.audit_log[0].created_at, "乱写的");
    }

    #[test]
    fn verify_sqlite_file_rejects_junk_and_accepts_real_db() {
        let dir = tempfile::tempdir().unwrap();
        // 不存在的文件
        assert!(!verify_sqlite_file(&dir.path().join("missing.sqlite3")));
        // 空文件（SQLite 会当成"合法的空库"，必须靠文件头单独拦下）
        let empty = dir.path().join("empty.sqlite3");
        std::fs::write(&empty, b"").unwrap();
        assert!(!verify_sqlite_file(&empty));
        // 半截 / 垃圾内容
        let junk = dir.path().join("junk.sqlite3");
        std::fs::write(&junk, b"PK\x03\x04 half written backup").unwrap();
        assert!(!verify_sqlite_file(&junk));
        // 真实的库
        let real = dir.path().join("real.sqlite3");
        {
            let conn = rusqlite::Connection::open(&real).unwrap();
            conn.execute_batch("CREATE TABLE t(a INTEGER); INSERT INTO t VALUES(1);")
                .unwrap();
        }
        assert!(verify_sqlite_file(&real));
    }
}
