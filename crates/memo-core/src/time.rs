//! 时间处理。
//!
//! 全站使用**服务器本地时区**。`now_str()` 的输出格式是 `YYYY/M/D HH:mm:ss`
//! —— 月、日**不补零**，时、分、秒补零。这个格式被审计日志的解析正则强绑定，
//! 改了就等于把历史日志全废掉。

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike};

/// 现在的时间戳（毫秒）
pub fn now_ms() -> i64 {
    Local::now().timestamp_millis()
}

/// `now_str()` 的格式：月日不补零。
pub fn now_str() -> String {
    format_ymd_hms(Local::now())
}

/// 按 `YYYY/M/D HH:mm:ss` 格式化一个本地时间
pub fn format_ymd_hms(dt: chrono::DateTime<Local>) -> String {
    format!(
        "{}/{}/{} {:02}:{:02}:{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

/// 解析 `now_str()` 产出的时间串。
///
/// 接受的格式：`2026/9/5 20:41:08`（月日不补零），也兼容补零写法与 `T` 分隔。
/// 解析不了返回 `None`（调用方按"保留该条目"处理，不能猜）。
pub fn parse_local_time(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    let (date_part, time_part) = s.split_once([' ', 'T'])?;
    let mut dit = date_part.split('/');
    let y: i32 = dit.next()?.parse().ok()?;
    let m: u32 = dit.next()?.parse().ok()?;
    let d: u32 = dit.next()?.parse().ok()?;
    if dit.next().is_some() {
        return None;
    }
    let mut tit = time_part.split(':');
    let hh: u32 = tit.next()?.parse().ok()?;
    let mm: u32 = tit.next()?.parse().ok()?;
    let ss: u32 = tit.next()?.parse().ok()?;
    if tit.next().is_some() {
        return None;
    }
    NaiveDate::from_ymd_opt(y, m, d)?
        .and_hms_opt(hh, mm, ss)
}

/// `YYYY-MM-DD`
pub fn ymd(dt: chrono::DateTime<Local>) -> String {
    format!("{:04}-{:02}-{:02}", dt.year(), dt.month(), dt.day())
}

/// 今天（本地时区）的 `YYYY-MM-DD`
pub fn today_ymd() -> String {
    ymd(Local::now())
}

/// 解析 `YYYY-MM-DD`；不合法返回 `None`。
///
/// 只认严格格式：4 位年、2 位月、2 位日。
pub fn parse_ymd(s: &str) -> Option<NaiveDate> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let y: i32 = s[0..4].parse().ok()?;
    let m: u32 = s[5..7].parse().ok()?;
    let d: u32 = s[8..10].parse().ok()?;
    NaiveDate::from_ymd_opt(y, m, d)
}

/// 两个日期相差的天数（`a - b`）
pub fn diff_days(a: &str, b: &str) -> Option<i64> {
    let da = parse_ymd(a)?;
    let db = parse_ymd(b)?;
    Some((da - db).num_days())
}

/// 日期加减天数
pub fn add_days(d: NaiveDate, n: i64) -> NaiveDate {
    d + chrono::Duration::days(n)
}

/// ISO 星期：周一 = 1 … 周日 = 7
pub fn iso_weekday(d: NaiveDate) -> u32 {
    match d.weekday() {
        chrono::Weekday::Mon => 1,
        chrono::Weekday::Tue => 2,
        chrono::Weekday::Wed => 3,
        chrono::Weekday::Thu => 4,
        chrono::Weekday::Fri => 5,
        chrono::Weekday::Sat => 6,
        chrono::Weekday::Sun => 7,
    }
}

/// 本地墙上时间 → 真实 epoch 毫秒（按服务器本地时区解释）
///
/// `parse_local_time()` 产出的是 `NaiveDateTime`（没有时区），
/// 直接 `and_utc().timestamp_millis()` 会把它当成 UTC —— 在中国时区下
/// 整整差 8 小时，拿去和 `now_ms()` 比就会把"刚写的日志"判成过期。
pub fn local_naive_to_ms(t: chrono::NaiveDateTime) -> i64 {
    Local
        .from_local_datetime(&t)
        .single()
        .map(|d| d.timestamp_millis())
        .unwrap_or_else(|| t.and_utc().timestamp_millis())
}

/// 本地时间 → UTC ISO 8601 串（会话过期时间用）
///
/// 越界的毫秒值不能返回空串（空串会让上层把"会话过期时间"写成空，
/// 之后任何字符串比较都会得出荒谬结论），回落到"现在"。
pub fn iso_utc_from_ms(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Local::now)
        .with_timezone(&chrono::Utc)
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// UTC 时间 → 本地时间（用于把磁盘上的 UTC 时间显示成本地时间）
pub fn to_local(utc: chrono::DateTime<chrono::Utc>) -> chrono::DateTime<Local> {
    utc.with_timezone(&Local)
}

/// ISO 8601 → 毫秒时间戳；解析不了返回 `None`
pub fn ms_from_iso(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_str_matches_legacy_format() {
        // 月日不补零：11 月 7 日必须是 "2026/11/7 08:50:09" 而不是 "2026/11/07"
        let s = format_ymd_hms(
            Local.with_ymd_and_hms(2026, 11, 7, 8, 50, 9).unwrap(),
        );
        assert_eq!(s, "2026/11/7 08:50:09");
    }

    #[test]
    fn parse_local_time_round_trips() {
        let t = parse_local_time("2026/11/7 08:50:09").unwrap();
        assert_eq!(t.format("%Y-%m-%d %H:%M:%S").to_string(), "2026-11-07 08:50:09");
        // 兼容补零写法与 T 分隔
        assert!(parse_local_time("2026/11/07 08:50:09").is_some());
        assert!(parse_local_time("2026/11/07T08:50:09").is_some());
        // 不合法
        assert!(parse_local_time("2026-11-07 08:50:09").is_none());
        assert!(parse_local_time("乱写").is_none());
    }

    #[test]
    fn parse_ymd_is_strict() {
        assert!(parse_ymd("2026-09-04").is_some());
        assert!(parse_ymd("2026-9-4").is_none());
        assert!(parse_ymd("2026/09/04").is_none());
        assert!(parse_ymd("").is_none());
    }

    #[test]
    fn iso_weekday_matches_legacy() {
        // 2026-09-07 是周一
        assert_eq!(iso_weekday(parse_ymd("2026-09-07").unwrap()), 1);
        // 2026-09-06 是周日
        assert_eq!(iso_weekday(parse_ymd("2026-09-06").unwrap()), 7);
    }
}
