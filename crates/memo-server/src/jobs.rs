//! 定时任务：备份、每日推送、附件过期清理、数据裁剪。
//!
//! 与旧版一致：60 秒醒一次。
//!
//! 本次重构修掉的几个坑：
//! * **启动不再立刻备份**：v1 的 `interval` 首次 tick 立即触发，会让「数据损坏 → 重启」
//!   用坏数据覆盖当天唯一的好备份。
//! * **推送改成「过点即发」**：v1 精确匹配 `HH:MM`，tick 一旦错过那一分钟当天就永久漏发。
//! * **附件清理不再吞错**：v1 用 `let _ = mutate(...)`，写盘失败时文件已删、元数据未删，
//!   留下「元数据指向已删文件」的坏链。现在先落盘、后删文件，并做目录穿越校验。
//! * **60 天裁剪接进跨天分支**：v1 只在进程启动时跑一次，7×24 不重启的服务里
//!   `homework_done` / `birthday_wishes` 会无限增长。

use std::path::PathBuf;
use std::time::Duration;

use chrono::{Datelike, Timelike};

use crate::state::SharedState;

/// 启动全部定时任务
pub fn spawn_jobs(state: SharedState) {
    let s = state.clone();
    tokio::spawn(async move {
        // 初值 = 今天：保证启动时不会立刻备份（备份只在跨天时发生）
        let mut last_backup_day = memo_core::time::today_ymd();
        let mut last_push_day = String::new();
        // -1 保证启动立刻清一次附件（旧版初值 0，在 00:00–00:59 启动会跳过）
        let mut last_prune_hour = -1i64;

        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            ticker.tick().await;
            let now = chrono::Local::now();
            let today = memo_core::time::ymd(now);
            let hhmm = format!("{:02}:{:02}", now.hour(), now.minute());

            // ---- 跨天：备份 + 裁剪（日志 7 天 / 打勾 60 天 / 生日祝福 60 天）----
            if last_backup_day != today {
                last_backup_day = today.clone();
                let _ = run_backup(&s);
                run_daily_prune(&s);
            }

            // ---- 每日推送：过了推送时刻且今天还没发过 ----
            let push_cfg = push_config(&s);
            if push_cfg.enabled && !push_cfg.url.is_empty() {
                let time = if push_cfg.time.is_empty() {
                    "08:00".to_string()
                } else {
                    push_cfg.time.clone()
                };
                // 字符串比较成立的前提是两边都是补零的 HH:MM（配置写入时已规范）
                if hhmm.as_str() >= time.as_str() && last_push_day != today {
                    last_push_day = today.clone();
                    let s2 = s.clone();
                    let content = build_daily_digest(&s2);
                    tokio::spawn(async move {
                        if let Err(e) = send_push(&s2, &content).await {
                            tracing::warn!("[push] 每日推送失败：{e}");
                        }
                    });
                }
            }

            // ---- 附件过期清理：每小时一次 ----
            let hour = now.hour() as i64;
            if hour != last_prune_hour {
                last_prune_hour = hour;
                if let Err(e) = prune_attachments(&s) {
                    tracing::warn!("[attachments] 清理失败：{e}");
                }
            }
        }
    });
}

/// 跨天裁剪：审计日志 7 天、作业打勾 60 天、生日祝福 60 天
///
/// `prune_logs` 在 `helpers::log` 里每次写日志也会跑一次，两处口径必须一致
/// （都按本地墙上时间比较，见 `time::local_naive_to_ms`）。
pub fn run_daily_prune(state: &SharedState) {
    let now = chrono::Local::now();
    if let Err(e) = state.store.mutate(|db| {
        memo_core::maintenance::prune_logs(db, now);
        memo_core::maintenance::prune_homework_done(db, now);
        memo_core::maintenance::prune_birthday_wishes(db, now);
    }) {
        tracing::warn!("[maintenance] 每日裁剪失败：{e}");
    }
}

/// 推送配置
#[derive(Debug, Clone)]
pub struct PushConfig {
    pub enabled: bool,
    pub url: String,
    pub time: String,
    pub format: String,
    pub method: String,
}

/// 解析推送时间 `H:MM` / `HH:MM`，返回规范化的 `HH:MM`。
///
/// jobs 里是按**字符串**比较 `当前HH:MM >= 配置时间`，所以配置必须补零：
/// `"8:00"` 会让 `"08:00" >= "8:00"` 为 false（'0' < '8'），
/// 结果是「后台显示已启用、实际当天永不推送」。
/// 同时把范围卡死（0-23 / 0-59），避免 `99:99` 这类脏值被存进 settings。
pub fn normalize_hhmm(t: &str) -> Option<String> {
    let mut parts = t.trim().split(':');
    let (Some(h), Some(m), None) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    if h.is_empty() || h.len() > 2 || !h.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if m.len() != 2 || !m.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let hh: u32 = h.parse().ok()?;
    let mm: u32 = m.parse().ok()?;
    if hh > 23 || mm > 59 {
        return None;
    }
    Some(format!("{hh:02}:{mm:02}"))
}

/// 读推送配置
pub fn push_config(state: &SharedState) -> PushConfig {
    let db = state.store.read();
    let cfg = db.settings.push.clone().unwrap_or_default();
    let obj = cfg.as_object().cloned().unwrap_or_default();
    let s = |k: &str, d: &str| -> String {
        obj.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or(d)
            .trim()
            .to_string()
    };
    PushConfig {
        enabled: obj
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        url: s("url", ""),
        // 历史配置里可能躺着没补零的 `"8:00"`：读取时一并归一，改了旧值也立刻恢复正常
        time: normalize_hhmm(&s("time", "08:00")).unwrap_or_else(|| "08:00".to_string()),
        format: s("format", "text"),
        method: s("method", "POST"),
    }
}

/// 备份：SQLite 在线备份到 `backups/classmemo-YYYY-MM-DD.sqlite3`，保留最近 3 份
pub fn run_backup(state: &SharedState) -> Option<PathBuf> {
    let dir = state.config.backup_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return None;
    }
    let name = format!("classmemo-{}.sqlite3", memo_core::time::today_ymd());
    let dst = dir.join(&name);
    match state.store.backup_to(&dst) {
        Ok(()) => {
            prune_backups(&dir);
            Some(dst)
        }
        Err(e) => {
            tracing::warn!("[backup] 备份失败：{e}");
            None
        }
    }
}

/// 备份保留策略：自动备份留最近 3 份，手工备份也留最近 3 份
///
/// 注意手工备份名是 `classmemo-manual-<时间戳>.sqlite3`，长度不固定，
/// 不能用「固定长度 + 前缀」过滤，否则手工备份永远不会被清理、无限堆积。
fn prune_backups(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut auto: Vec<PathBuf> = Vec::new();
    let mut manual: Vec<PathBuf> = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !(name.starts_with("classmemo-") && name.ends_with(".sqlite3")) {
            continue;
        }
        if name.starts_with("classmemo-manual-") {
            manual.push(p);
        } else if name.len() == "classmemo-YYYY-MM-DD.sqlite3".len() {
            auto.push(p);
        }
    }
    let by_mtime = |v: &mut Vec<PathBuf>| {
        v.sort_by_key(|p| std::fs::metadata(p).ok().and_then(|m| m.modified().ok()));
    };
    by_mtime(&mut auto);
    by_mtime(&mut manual);
    while auto.len() > 3 {
        let _ = std::fs::remove_file(auto.remove(0));
    }
    while manual.len() > 3 {
        let _ = std::fs::remove_file(manual.remove(0));
    }
}

/// 附件过期清理
///
/// 顺序很重要：先在事务里删元数据并落盘，成功之后再删物理文件。
/// 若反过来的话，写盘失败就会留下「元数据还在、文件已经没了」的坏链。
pub fn prune_attachments(state: &SharedState) -> Result<(), memo_core::store::StoreError> {
    let today = memo_core::time::today_ymd();
    let upload_dir = state.config.upload_dir();
    let mut to_delete: Vec<PathBuf> = Vec::new();

    state.store.mutate(|db| {
        // 备忘录、公告、班费三个集合都可能有附件。
        // 以前只扫 memos，公告附件（expiresAt 非 never 时）和班费凭据会永久堆积。
        let mut sweep = |atts: &mut Vec<memo_core::model::Attachment>| {
            let mut kept = Vec::with_capacity(atts.len());
            for att in atts.drain(..) {
                if attachment_expired(&att, &today) {
                    to_delete.push(upload_dir.join(&att.file));
                    continue;
                }
                kept.push(att);
            }
            *atts = kept;
        };
        for memo in &mut db.memos {
            if let Some(atts) = memo.attachments.as_mut() {
                sweep(atts);
            }
        }
        for ann in &mut db.announcements {
            if let Some(atts) = ann.attachments.as_mut() {
                sweep(atts);
            }
        }
        for fund in &mut db.funds {
            if let Some(atts) = fund.attachments.as_mut() {
                sweep(atts);
            }
        }
    })?;

    // 落盘成功后再删文件；只删上传目录内的普通文件名（防 `../` 穿越）
    for p in to_delete {
        if let Some(name) = p.file_name() {
            if name.to_string_lossy().contains("..") {
                continue;
            }
            let _ = std::fs::remove_file(upload_dir.join(name));
        }
    }

    // 顺带清掉上传残留的临时文件（mtime 超过 1 天）
    if let Ok(entries) = std::fs::read_dir(&upload_dir) {
        let cutoff = memo_core::time::now_ms() - 86_400_000;
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.starts_with("tmp-") {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            if mtime < cutoff {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Ok(())
}

/// 附件是否过期
///
/// * `expiresAt == "never"` → 不过期；
/// * `expiresAt` 是 `YYYY-MM-DD` → 到期日当天仍可看，次日开始清理；
/// * 没有 `expiresAt` → 回退"上传时间 + 3 天"。
pub fn attachment_expired(att: &memo_core::model::Attachment, today: &str) -> bool {
    if att.expires_at == "never" {
        return false;
    }
    if !att.expires_at.is_empty() {
        // 必须按真实日期比较：直接字符串比较会把脏值（如 "0"）判成已过期，
        // 把 "abc" 判成永不过期。格式不认识时按"不过期"处理（宁可多留，不误删）。
        return match (
            memo_core::time::parse_ymd(&att.expires_at),
            memo_core::time::parse_ymd(today),
        ) {
            (Some(exp), Some(t)) => exp < t,
            _ => false,
        };
    }
    // 回退：上传时间 + 3 天
    match memo_core::time::parse_local_time(&att.at) {
        Some(t) => {
            let deadline = t + chrono::Duration::days(3);
            let deadline = deadline.format("%Y-%m-%d").to_string();
            deadline.as_str() < today
        }
        None => false,
    }
}

/// 每日推送内容
pub fn build_daily_digest(state: &SharedState) -> String {
    let db = state.store.read();
    let effective = memo_core::domain::effective_date(&db.settings, chrono::Local::now());
    let mut lines = vec![format!("📚 我的班级 作业提醒（{}）", effective.date)];
    let mut any = false;
    for subject in memo_core::positions::SUBJECTS {
        if let Some(memo) = memo_core::domain::find_memo(&db, &effective.date, subject) {
            let text = memo_core::sanitize::html_to_text(&memo.content);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            any = true;
            lines.push(format!("【{subject}】{}", text.replace('\n', "；")));
        }
    }
    // 长作业
    let mut has_long = false;
    if let Some(longs) = db.settings.long_homeworks.as_ref() {
        for lh in longs {
            if lh.due.is_empty() || lh.due < memo_core::time::today_ymd() {
                continue;
            }
            if !has_long {
                lines.push("— 长作业 —".to_string());
                has_long = true;
            }
            lines.push(format!(
                "📌 {}（截止 {}）：{}",
                lh.subject, lh.due, lh.content
            ));
        }
    }
    if !any && !has_long {
        lines.push("今日暂无作业记录".to_string());
    }
    lines.join("\n")
}

/// 发推送（Webhook）
pub async fn send_push(state: &SharedState, content: &str) -> Result<(u16, String), String> {
    let cfg = push_config(state);
    if cfg.url.is_empty() {
        return Err("启用推送需要填写 Webhook 地址".to_string());
    }
    // 不同机器人平台的请求体格式不同
    let body = match cfg.format.as_str() {
        "feishu" => serde_json::json!({
            "msg_type": "text",
            "content": { "content": content }
        }),
        "markdown" => serde_json::json!({
            "msgtype": "markdown",
            "markdown": { "content": content }
        }),
        _ => serde_json::json!({
            "msgtype": "text",
            "text": { "content": content }
        }),
    };
    let method_str = cfg.method.to_ascii_uppercase();
    let method =
        reqwest::Method::from_bytes(method_str.as_bytes()).unwrap_or(reqwest::Method::POST);
    let mut req = state.http.request(method.clone(), &cfg.url);
    if method != reqwest::Method::GET {
        req = req.json(&body);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("推送失败：{e}"))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    if (200..300).contains(&status) {
        Ok((status, text.chars().take(200).collect()))
    } else {
        Err(format!("推送失败：HTTP {status}"))
    }
}

/// 每天几号（用于跨天判断）
pub fn day_of(now: chrono::DateTime<chrono::Local>) -> u32 {
    now.day()
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hhmm_is_normalized_and_bounded() {
        // 回归：不补零的 "8:00" 会让 jobs 的字符串比较永远不成立（当天永不推送）
        assert_eq!(normalize_hhmm("8:00").as_deref(), Some("08:00"));
        assert_eq!(normalize_hhmm("08:05").as_deref(), Some("08:05"));
        assert_eq!(normalize_hhmm(" 9:30 ").as_deref(), Some("09:30"));
        assert_eq!(normalize_hhmm("23:59").as_deref(), Some("23:59"));
        // 越界 / 格式不对一律拒绝
        assert_eq!(normalize_hhmm("24:00"), None);
        assert_eq!(normalize_hhmm("8:60"), None);
        assert_eq!(normalize_hhmm("8:5"), None);
        assert_eq!(normalize_hhmm("abc"), None);
        assert_eq!(normalize_hhmm(""), None);
    }

    #[test]
    fn attachment_expiry_rejects_bad_dates() {
        let mut att = memo_core::model::Attachment {
            id: "a".into(),
            file: "a.png".into(),
            kind: "image".into(),
            mime: "image/png".into(),
            name: "a.png".into(),
            size: 1,
            by: "".into(),
            at: "2026/11/1 08:00:00".into(),
            expires_at: "2026-11-10".into(),
            extra: Default::default(),
        };
        assert!(attachment_expired(&att, "2026-11-11"));
        assert!(!attachment_expired(&att, "2026-11-10")); // 到期日当天仍可看
        // 脏值不能误判
        att.expires_at = "0".into();
        assert!(!attachment_expired(&att, "2026-11-11"));
        att.expires_at = "abc".into();
        assert!(!attachment_expired(&att, "2026-11-11"));
        att.expires_at = "never".into();
        assert!(!attachment_expired(&att, "2030-01-01"));
    }
}
