//! 领域逻辑：日期算法、学期进度、换课、统计口径。
//!
//! 这些都是**纯函数**（不碰数据库、不碰 HTTP），因此可以单测，
//! 也能被 Tauri 的 command handler 直接复用。

use crate::model::{Db, Memo, Settings, Swap, SwapSlot};
use crate::sanitize;
use crate::time;

use chrono::{Datelike, Timelike};

// ---------------------------------------------------------------- 生效日期

/// 每天 8:00 之前显示"昨天"的备忘录，8:00 及之后显示当天。
///
/// 管理员可以在后台设置"今日默认显示"覆盖：仅当今天落在
/// `overrideFrom` ~ `overrideTo` 区间内才生效（隔天自动失效）。
pub const DAILY_RESET_HOUR: u32 = 8;

/// 生效日期的结果
#[derive(Debug, Clone, serde::Serialize)]
pub struct EffectiveDate {
    pub date: String,
    pub is_today: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub override_active: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub override_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub override_from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub override_to: Option<String>,
}

/// 计算当前生效的作业日期
pub fn effective_date(settings: &Settings, now: chrono::DateTime<chrono::Local>) -> EffectiveDate {
    let today = time::ymd(now);
    // 旧数据只有 overrideOn（单日）—— 直接当成 from = to = 那一天读，不需要迁移
    let from = settings
        .str_of("overrideFrom")
        .or_else(|| settings.str_of("overrideOn"))
        .unwrap_or("");
    let to = settings
        .str_of("overrideTo")
        .or_else(|| settings.str_of("overrideOn"))
        .unwrap_or("");
    let memo_date = settings.str_of("overrideMemoDate").unwrap_or("");

    if !from.is_empty() && !to.is_empty() && !memo_date.is_empty() && today.as_str() >= from && today.as_str() <= to {
        return EffectiveDate {
            date: memo_date.to_string(),
            is_today: memo_date == today,
            override_active: Some(true),
            override_date: Some(memo_date.to_string()),
            override_from: Some(from.to_string()),
            override_to: Some(to.to_string()),
        };
    }
    if now.hour() < DAILY_RESET_HOUR {
        let yesterday = time::ymd(now - chrono::Duration::days(1));
        EffectiveDate {
            date: yesterday,
            is_today: false,
            override_active: None,
            override_date: None,
            override_from: None,
            override_to: None,
        }
    } else {
        EffectiveDate {
            date: today,
            is_today: true,
            override_active: None,
            override_date: None,
            override_from: None,
            override_to: None,
        }
    }
}

/// 过期覆盖清理：生效区间已经过完了才删；区间内跨天不动它
pub fn override_is_expired(settings: &Settings, today: &str) -> bool {
    let from = settings
        .str_of("overrideFrom")
        .or_else(|| settings.str_of("overrideOn"))
        .unwrap_or("");
    let to = settings
        .str_of("overrideTo")
        .or_else(|| settings.str_of("overrideOn"))
        .unwrap_or("");
    if from.is_empty() && to.is_empty() {
        return false;
    }
    !to.is_empty() && today > to
}

// ---------------------------------------------------------------- 学期进度

/// 学期信息
#[derive(Debug, Clone, serde::Serialize)]
pub struct TermInfo {
    pub configured: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub academic_year: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_days: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub week: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub week_day: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day_no: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<f64>,
}

/// 计算学期进度。
///
/// * 开学日 = 第 1 周第 1 天，7 天为 1 周；
/// * `week = ceil((dayNo + 开学日星期偏移) / 7)`，一周从周一开始。
pub fn term_info(settings: &Settings, today: &str) -> TermInfo {
    let start = settings.str_of("termStart").unwrap_or("");
    let end = settings.str_of("termEnd").unwrap_or("");
    let year = settings.str_of("academicYear").unwrap_or("");

    if start.is_empty() || end.is_empty() || year.is_empty() {
        return TermInfo {
            configured: false,
            academic_year: None,
            start: None,
            end: None,
            total_days: None,
            week: None,
            week_day: None,
            day_no: None,
            progress: None,
        };
    }
    // 学期总天数**含首尾两天**：9/1~1/22 是 144 天，不是 143（旧版是 diffDays + 1）
    let Some(total_days) = time::diff_days(end, start).map(|d| d + 1) else {
        return TermInfo {
            configured: false,
            academic_year: None,
            start: None,
            end: None,
            total_days: None,
            week: None,
            week_day: None,
            day_no: None,
            progress: None,
        };
    };
    if total_days < 1 {
        return TermInfo {
            configured: false,
            academic_year: None,
            start: None,
            end: None,
            total_days: None,
            week: None,
            week_day: None,
            day_no: None,
            progress: None,
        };
    }
    let Some(day_no) = time::diff_days(today, start) else {
        return TermInfo {
            configured: false,
            academic_year: None,
            start: None,
            end: None,
            total_days: None,
            week: None,
            week_day: None,
            day_no: None,
            progress: None,
        };
    };
    let day_no = day_no + 1;
    let start_weekday = time::parse_ymd(start)
        .map(time::iso_weekday)
        .unwrap_or(1) as i64;
    let start_offset = start_weekday - 1;
    let week = std::cmp::max(1, (day_no - 1 + start_offset).div_euclid(7) + 1);
    let week_day = time::parse_ymd(today).map(time::iso_weekday).unwrap_or(1) as i64;
    let progress = (day_no as f64 / total_days as f64).clamp(0.0, 1.0);

    TermInfo {
        configured: true,
        academic_year: Some(year.to_string()),
        start: Some(start.to_string()),
        end: Some(end.to_string()),
        total_days: Some(total_days),
        week: Some(week),
        week_day: Some(week_day),
        day_no: Some(std::cmp::max(1, day_no)),
        progress: Some((progress * 10000.0).round() / 100.0),
    }
}

// ---------------------------------------------------------------- 换课

/// 把一条换课记录套用到课表副本上。
///
/// **只交换"名称 + 类型"（行内下标 2、3），时间不动** —— 这是换课的正常语义。
/// 类型也要换，是为了支持"把课换到中午"：中午行（noon）换出后变成 lesson，
/// 被换下来的"午餐+午休"退回原时段标成 noon（灰行）。交换是可逆的。
pub fn apply_swap(tt: &mut serde_json::Map<String, serde_json::Value>, sw: &Swap) -> bool {
    // 先把两个位置的行取出来（克隆），改完再写回。
    // 这样同一天的两个位置也能换 —— 直接借可变引用会撞上 Rust 的借用检查。
    let row_of = |day: i64, idx: i64| -> Option<Vec<serde_json::Value>> {
        tt.get(&day.to_string())
            .and_then(|d| d.as_array())
            .and_then(|rows| rows.get(idx as usize))
            .and_then(|r| r.as_array())
            .cloned()
    };
    let (Some(mut a_row), Some(mut b_row)) = (
        row_of(sw.a.day, sw.a.idx),
        row_of(sw.b.day, sw.b.idx),
    ) else {
        return false;
    };
    if a_row.len() < 4 || b_row.len() < 4 {
        return false;
    }
    // 交换两行的"名称 + 类型"
    let tmp2 = a_row[2].clone();
    let tmp3 = a_row[3].clone();
    a_row[2] = b_row[2].clone();
    a_row[3] = b_row[3].clone();
    b_row[2] = tmp2;
    b_row[3] = tmp3;

    // 写回
    let write_back = |tt: &mut serde_json::Map<String, serde_json::Value>,
                      day: i64,
                      idx: i64,
                      row: Vec<serde_json::Value>| {
        if let Some(rows) = tt.get_mut(&day.to_string()).and_then(|d| d.as_array_mut()) {
            if let Some(slot) = rows.get_mut(idx as usize) {
                *slot = serde_json::Value::Array(row);
            }
        }
    };
    write_back(tt, sw.a.day, sw.a.idx, a_row);
    write_back(tt, sw.b.day, sw.b.idx, b_row);
    true
}

/// 换课解析结果
#[derive(Debug, Clone)]
pub struct ResolvedTimetable {
    pub timetable: Option<serde_json::Value>,
    pub applied: Vec<Swap>,
    pub skipped: Vec<SkippedSwap>,
}

/// 被跳过的换课及原因
#[derive(Debug, Clone, serde::Serialize)]
pub struct SkippedSwap {
    pub swap: Swap,
    pub reason: String,
}

/// 计算生效后的课表。
///
/// * `perm` 一直生效；
/// * `temp` 仅当 `term_week == week` 时生效，跨周自动还原。
pub fn resolve_timetable(
    base: Option<&serde_json::Value>,
    swaps: &[Swap],
    term_week: Option<i64>,
) -> ResolvedTimetable {
    let Some(base) = base else {
        return ResolvedTimetable {
            timetable: None,
            applied: Vec::new(),
            skipped: Vec::new(),
        };
    };
    let mut tt = base.clone();
    let mut applied = Vec::new();
    let mut skipped = Vec::new();

    let Some(map) = tt.as_object_mut() else {
        return ResolvedTimetable {
            timetable: None,
            applied: Vec::new(),
            skipped: Vec::new(),
        };
    };
    for sw in swaps {
        if sw.mode == "temp" {
            match term_week {
                None => {
                    skipped.push(SkippedSwap {
                        swap: sw.clone(),
                        reason: "学期未设置，临时换课无法判定周次".into(),
                    });
                    continue;
                }
                Some(w) => {
                    if sw.week.unwrap_or(0) != w {
                        skipped.push(SkippedSwap {
                            swap: sw.clone(),
                            reason: format!("仅在第 {} 周生效", sw.week.unwrap_or(0)),
                        });
                        continue;
                    }
                }
            }
        }
        if apply_swap(map, sw) {
            applied.push(sw.clone());
        } else {
            skipped.push(SkippedSwap {
                swap: sw.clone(),
                reason: "对应时段已不存在（课表可能被修改过）".into(),
            });
        }
    }
    ResolvedTimetable {
        timetable: Some(tt),
        applied,
        skipped,
    }
}

/// 换课输入的校验结果
pub enum SwapInput {
    Ok {
        a: SwapSlot,
        b: SwapSlot,
        mode: String,
        week: Option<i64>,
    },
    Err(String),
}

/// 校验一条换课输入
pub fn clean_swap_input(raw: &Swap) -> SwapInput {
    let pick = |slot: &SwapSlot| -> Option<SwapSlot> {
        if !(slot.day >= 1 && slot.day <= 5) {
            return None;
        }
        if slot.idx < 0 || slot.idx > 79 {
            return None;
        }
        Some(*slot)
    };
    let (Some(a), Some(b)) = (pick(&raw.a), pick(&raw.b)) else {
        return SwapInput::Err("换课的时段无效".into());
    };
    if a.day == b.day && a.idx == b.idx {
        return SwapInput::Err("请选择两个不同的时段".to_string());
    }
    let mode = if raw.mode == "temp" { "temp".to_string() } else { "perm".to_string() };
    let mut week = None;
    if mode == "temp" {
        match raw.week {
            Some(w) if (1..=60).contains(&w) => week = Some(w),
            _ => return SwapInput::Err("请选择有效的生效周次".to_string()),
        }
    }
    SwapInput::Ok { a, b, mode, week }
}

// ---------------------------------------------------------------- 作业统计

/// 统计区间
#[derive(Debug, Clone, serde::Serialize)]
pub struct StatsRange {
    pub days: i64,
    pub from: String,
    pub to: String,
    pub span_days: i64,
}

/// 推算学期起点（`settings.termStart` 没配时用）。
///
/// 8 月及以后 → 当年 9 月 1 日；1 月 → 上一年 9 月 1 日；其余 → 当年 2 月 1 日。
pub fn infer_stats_term_start(today: &str) -> String {
    let Some(d) = time::parse_ymd(today) else {
        return today.to_string();
    };
    use chrono::Datelike;
    let y = d.year();
    let m = d.month();
    if m >= 8 {
        format!("{y}-09-01")
    } else if m == 1 {
        format!("{}-09-01", y - 1)
    } else {
        format!("{y}-02-01")
    }
}

/// 数据里最早的一条记录日期（memo 的 date 与 wall 的 created_at）
///
/// `created_at` 是 `YYYY/M/D HH:mm:ss`（月日**不补零**），所以绝对不能
/// 截前 10 位再替换分隔符 —— `2026/9/12 17:48:19` 会得到 `2026-9-12 `，
/// 带着空格还比正常日期小，会把统计起点算成错的一天。必须真解析再格式化。
pub fn earliest_recorded_date(db: &Db) -> Option<String> {
    let mut dates: Vec<String> = Vec::new();
    for m in &db.memos {
        if !m.date.is_empty() && time::parse_ymd(&m.date).is_some() {
            dates.push(m.date.clone());
        }
    }
    for w in &db.wall {
        // 解析不了的跳过（不能猜，也不能拿半截字符串当日期）
        if let Some(t) = time::parse_local_time(&w.created_at) {
            dates.push(t.format("%Y-%m-%d").to_string());
        }
    }
    dates.sort();
    dates.into_iter().next()
}

/// 计算统计区间。
///
/// `days` 是**三态**：
/// * `-1` = 所有（从最早一条记录算起）
/// * `0`  = 本学期全部（从 `settings.termStart` 算）
/// * `>0` = 最近 N 天
///
/// 其它负数与 `NaN` 都回落 30 天，上界 3650 天。
pub fn compute_stats_range(
    raw_days: Option<i64>,
    today: &str,
    term_start: Option<&str>,
) -> StatsRange {
    let days = raw_days.unwrap_or(i64::MIN); // NaN 落到这里
    if days == -1 {
        let from = earliest_from_fallback(today);
        return StatsRange {
            days: -1,
            span_days: span_days(&from, today),
            from,
            to: today.to_string(),
        };
    }
    if days == 0 {
        let from = match term_start {
            Some(ts) if time::parse_ymd(ts).is_some() => ts.to_string(),
            _ => infer_stats_term_start(today),
        };
        return StatsRange {
            days: 0,
            span_days: span_days(&from, today),
            from,
            to: today.to_string(),
        };
    }
    let n = if days <= 0 { 30 } else { days.min(3650) };
    let from = shift_days(today, -(n - 1));
    StatsRange {
        days: n,
        span_days: n,
        from,
        to: today.to_string(),
    }
}

/// "所有"分支的起点：拿不到历史记录就用今天
fn earliest_from_fallback(today: &str) -> String {
    // 由调用方传入的 db 决定；这里只处理"没有任何记录"的情况
    today.to_string()
}

/// 含头含尾的自然日数（对外导出：路由层修正"所有"区间起点后要重算 `span_days`）
pub fn span_days(from: &str, to: &str) -> i64 {
    match time::diff_days(to, from) {
        Some(d) => std::cmp::max(1, d + 1),
        None => 1,
    }
}

/// 日期加减天数（返回 `YYYY-MM-DD`）
pub fn shift_days(date: &str, delta: i64) -> String {
    match time::parse_ymd(date) {
        Some(d) => {
            let shifted = d + chrono::Duration::days(delta);
            format!("{:04}-{:02}-{:02}", shifted.year(), shifted.month(), shifted.day())
        }
        None => date.to_string(),
    }
}

/// 一学科的统计结果
#[derive(Debug, Clone, serde::Serialize)]
pub struct SubjectStat {
    pub subject: String,
    pub days: i64,
    pub items: i64,
    pub chars: i64,
    pub edits: i64,
    pub last_editor: String,
    pub last_time: String,
}

/// 统计某学科的作业条数：≥2 行 → 行数；单行 → 取序号的最大值（无序号 → 1）
pub fn count_items(text: &str) -> i64 {
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    if lines.len() >= 2 {
        return lines.len() as i64;
    }
    if lines.is_empty() {
        return 0;
    }
    // 提取 "1." "2、" "3)" 这类序号，取最大值
    let mut max = 0i64;
    for cap in NUMBERED_ITEM.captures_iter(lines[0]) {
        let Some(m) = cap.get(1) else { continue };
        // 序号**连同分隔符**之后不能紧跟数字：`3.2.2` 是版本号，不是"第 3 条"。
        // 注意要取整个匹配的末尾（cap[0]），取 cap[1] 的末尾还停在分隔符 `.` 上，
        // 守卫就形同虚设 —— 曾经因此把 "3.2.2" 数成 3 条。
        let full_end = cap.get(0).map(|m0| m0.end()).unwrap_or(m.end());
        let after = lines[0]
            .as_bytes()
            .get(full_end)
            .copied()
            .unwrap_or(b' ');
        if after.is_ascii_digit() {
            continue;
        }
        if let Ok(n) = m.as_str().parse::<i64>() {
            if n > max {
                max = n;
            }
        }
    }
    if max == 0 {
        1
    } else {
        max
    }
}

/// 序号识别：`1.` `2、` `3)` `4．`（前面不能是数字）
///
/// `regex` crate 不支持前瞻，所以"序号后面不能紧跟数字"这一条手动判。
static NUMBERED_ITEM: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
    regex::Regex::new(r"(?:^|[\s(（])([0-9]{1,2})[.、）)．]").unwrap()
});

/// 某一天某学科的展示内容（12 科全覆盖，空科是空串）
pub fn memo_map(db: &Db, date: &str) -> std::collections::BTreeMap<String, MemoView> {
    let mut map = std::collections::BTreeMap::new();
    for s in crate::positions::SUBJECTS {
        map.insert(
            s.to_string(),
            MemoView {
                content: String::new(),
                last_editor: String::new(),
                last_edit_time: String::new(),
                attachments: Vec::new(),
                rev: 0,
            },
        );
    }
    for m in db.memos.iter().filter(|m| m.date == date) {
        map.insert(
            m.subject.clone(),
            MemoView {
                content: m.content.clone(),
                last_editor: m.last_editor.clone(),
                last_edit_time: m.last_edit_time.clone(),
                attachments: m.attachments.clone().unwrap_or_default(),
                rev: m.rev,
            },
        );
    }
    map
}

/// 作业展示视图
#[derive(Debug, Clone, serde::Serialize)]
pub struct MemoView {
    pub content: String,
    pub last_editor: String,
    pub last_edit_time: String,
    pub attachments: Vec<crate::model::Attachment>,
    /// 乐观锁版本号；当天该科没有记录时为 0
    pub rev: i64,
}

/// 保存作业内容：先消毒，再判断"有没有实际文字"。
///
/// 只剩空格/换行/空标签 → 归零为空串（前端据此不显示勾选框）。
pub fn prepare_memo_content(content: &str) -> String {
    let clean = sanitize::sanitize(content);
    if sanitize::plain_text_of(&clean).is_empty() {
        String::new()
    } else {
        clean
    }
}

/// 找出某天某科的作业记录
pub fn find_memo<'a>(db: &'a Db, date: &str, subject: &str) -> Option<&'a Memo> {
    db.memos.iter().find(|m| m.date == date && m.subject == subject)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn local(y: i32, m: u32, d: u32, h: u32) -> chrono::DateTime<chrono::Local> {
        chrono::Local.with_ymd_and_hms(y, m, d, h, 0, 0).unwrap()
    }

    #[test]
    fn before_eight_shows_yesterday() {
        let s = Settings::default();
        let r = effective_date(&s, local(2026, 11, 10, 7));
        assert_eq!(r.date, "2026-11-09");
        assert!(!r.is_today);
    }

    #[test]
    fn after_eight_shows_today() {
        let s = Settings::default();
        let r = effective_date(&s, local(2026, 11, 10, 8));
        assert_eq!(r.date, "2026-11-10");
        assert!(r.is_today);
    }

    #[test]
    fn override_range_applies() {
        let mut s = Settings::default();
        s.set_str("overrideFrom", Some("2026-11-01".into()));
        s.set_str("overrideTo", Some("2026-11-30".into()));
        s.set_str("overrideMemoDate", Some("2026-10-30".into()));
        let r = effective_date(&s, local(2026, 11, 10, 20));
        assert_eq!(r.date, "2026-10-30");
        assert_eq!(r.override_active, Some(true));
    }

    #[test]
    fn stats_range_is_tristate() {
        // 所有
        let r = compute_stats_range(Some(-1), "2026-11-10", None);
        assert_eq!(r.days, -1);
        // 本学期
        let r = compute_stats_range(Some(0), "2026-11-10", Some("2026-09-01"));
        assert_eq!(r.days, 0);
        assert_eq!(r.from, "2026-09-01");
        // 最近 N 天
        let r = compute_stats_range(Some(7), "2026-11-10", None);
        assert_eq!(r.days, 7);
        assert_eq!(r.from, "2026-11-04");
        // 非法值回落 30 天
        let r = compute_stats_range(Some(-5), "2026-11-10", None);
        assert_eq!(r.days, 30);
        let r = compute_stats_range(None, "2026-11-10", None);
        assert_eq!(r.days, 30);
    }

    #[test]
    fn term_start_inference() {
        assert_eq!(infer_stats_term_start("2026-11-10"), "2026-09-01");
        assert_eq!(infer_stats_term_start("2026-01-15"), "2025-09-01");
        assert_eq!(infer_stats_term_start("2026-03-15"), "2026-02-01");
    }

    #[test]
    fn count_items_reads_numbered_lines() {
        assert_eq!(count_items("1. 默写\n2. 订正\n3. 预习"), 3);
        assert_eq!(count_items("1. 只有一条"), 1);
        assert_eq!(count_items("3) 第三题"), 3);
        assert_eq!(count_items("没有序号的单行"), 1);
        // 版本号/章节号不能被当成序号（回归：曾把 "3.2.2" 数成 3 条）
        assert_eq!(count_items("3.2.2"), 1, "3.2.2 是版本号，不是 3 条作业");
        assert_eq!(count_items("4.1.2"), 1, "4.1.2 是章节号");
        assert_eq!(count_items("4.2.2（1)"), 1, "章节号带小题号");
        assert_eq!(count_items("5.1"), 1);
        // 真的"1."开头仍要认
        assert_eq!(count_items("1.订正\n"), 1);
    }

    #[test]
    fn empty_content_is_zeroed() {
        assert_eq!(prepare_memo_content("<div> </div>"), "");
        assert_eq!(prepare_memo_content("<div>有内容</div>"), "<div>有内容</div>");
    }

    #[test]
    fn earliest_date_parses_unpadded_timestamps() {
        let mut db = Db::default();
        db.wall.push(crate::model::WallPost {
            id: 1,
            user_id: 0,
            author: String::new(),
            content: String::new(),
            anonymous: false,
            device: None,
            links: None,
            created_at: "2026/9/12 17:48:19".into(),
            extra: Default::default(),
        });
        // 月日不补零的时间串必须解析再格式化（以前截前 10 位会得到 "2026-9-12 "）
        assert_eq!(earliest_recorded_date(&db).as_deref(), Some("2026-09-12"));
        // 解析不了的时间不当日期用
        db.wall[0].created_at = "乱写的".into();
        assert_eq!(earliest_recorded_date(&db), None);
    }
}
