use serde::{Deserialize, Serialize};
use chrono::{NaiveTime, Weekday, Datelike, Timelike};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleEntry {
  pub id: i64,
  pub day_of_week: u8,
  pub start: String,
  pub end: String,
  pub name: String,
  pub kind: PeriodKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PeriodKind {
  Class,
  Break,
  Exercise,
  Activity,
  SelfStudy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleSettings {
  pub default_mode: String,
  pub top_most: bool,
  pub opacity: f64,
  pub hide_in_fullscreen: bool,
  pub simulate_day: i8,
  pub focus_mode_enabled: bool,
  pub show_taskbar_strip: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassState {
  pub current_name: String,
  pub current_time: String,
  pub remaining_text: String,
  pub next_class_text: String,
  pub progress: f64,
  pub status_key: String,
  pub status_label: String,
  pub tooltip_text: String,
  pub sim_prefix: String,
}

fn parse_time(time_str: &str) -> Option<NaiveTime> {
  NaiveTime::parse_from_str(time_str, "%H:%M").ok()
}

fn time_to_minutes(time: NaiveTime) -> i64 {
  time.hour() as i64 * 60 + time.minute() as i64
}

fn compute_state(schedule: &[ScheduleEntry], settings: &ScheduleSettings, now: chrono::DateTime<chrono::Local>) -> ClassState {
  let simulate_day = settings.simulate_day.clamp(0, 5);
  let weekday = if simulate_day == 0 {
    match now.weekday() {
      Weekday::Mon => 1, Weekday::Tue => 2, Weekday::Wed => 3,
      Weekday::Thu => 4, Weekday::Fri => 5, Weekday::Sat => 6, Weekday::Sun => 7,
    }
  } else {
    simulate_day as u8
  };

  let today_schedule: Vec<&ScheduleEntry> = schedule.iter().filter(|e| e.day_of_week == weekday).collect();
  let now_minutes = now.hour() as i64 * 60 + now.minute() as i64;

  let mut current: Option<&ScheduleEntry> = None;
  let mut next: Option<&ScheduleEntry> = None;

  for entry in &today_schedule {
    if let (Some(start), Some(end)) = (parse_time(&entry.start), parse_time(&entry.end)) {
      let start_m = time_to_minutes(start);
      let end_m = time_to_minutes(end);
      if now_minutes >= start_m && now_minutes < end_m {
        current = Some(entry);
      } else if now_minutes < start_m && next.is_none() {
        next = Some(entry);
      }
    }
  }

  let sim_prefix = if settings.simulate_day >= 1 && settings.simulate_day <= 5 {
    let actual = match now.weekday() {
      Weekday::Mon => 1, Weekday::Tue => 2, Weekday::Wed => 3,
      Weekday::Thu => 4, Weekday::Fri => 5, Weekday::Sat => 6, Weekday::Sun => 7,
    };
    if settings.simulate_day != actual as i8 {
      Some(format!("模拟周{} · ", ["一","二","三","四","五","六","日"][settings.simulate_day as usize - 1]))
    } else { None }
  } else { None };

  match current {
    Some(entry) => {
      if let (Some(start), Some(end)) = (parse_time(&entry.start), parse_time(&entry.end)) {
        let start_m = time_to_minutes(start);
        let end_m = time_to_minutes(end);
        let total = end_m - start_m;
        let remaining = end_m - now_minutes;
        let progress = 1.0 - (remaining as f64 / total as f64);

        let (status_key, status_label) = match entry.kind {
          PeriodKind::Class => ("class", "上课中"),
          PeriodKind::Break => ("break", "课间"),
          PeriodKind::Exercise => ("break", "眼保健操"),
          PeriodKind::Activity => ("break", "休息"),
          PeriodKind::SelfStudy => ("break", "自习"),
        };

        let remaining_text = if remaining > 60 {
          format!("{}小时{}分", remaining / 60, remaining % 60)
        } else {
          format!("{}分", remaining)
        };

        let display_name = if remaining <= 5 && entry.name.contains("大课间") {
          "眼保健操"
        } else {
          &entry.name
        };

        ClassState {
          current_name: display_name.to_string(),
          current_time: format!("{}-{}", entry.start, entry.end),
          remaining_text,
          next_class_text: next.map(|n| format!("下一节 · {}  {}", n.name, n.start)).unwrap_or("今日课程已结束".to_string()),
          progress: progress.clamp(0.0, 1.0),
          status_key: status_key.to_string(),
          status_label: status_label.to_string(),
          tooltip_text: format!("{}  {}\n当前：{} ({})\n剩余：{}分钟\n下一节：{}",
            ["周一","周二","周三","周四","周五","周六","周日"][(weekday as usize - 1).min(6)],
            now.format("%H:%M"),
            entry.name,
            format!("{}-{}", entry.start, entry.end),
            remaining.max(0),
            next.map(|n| format!("{} {}", n.name, n.start)).unwrap_or("无".to_string())
          ),
          sim_prefix: sim_prefix.unwrap_or_default(),
        }
      } else {
        default_state(now, sim_prefix)
      }
    }
    None => {
      if let Some(next_entry) = next {
        let start_m = parse_time(&next_entry.start).map(time_to_minutes).unwrap_or(0);
        let remaining = start_m - now_minutes;

        ClassState {
          current_name: "课前".to_string(),
          current_time: next_entry.start.clone(),
          remaining_text: if remaining > 0 {
            if remaining > 60 { format!("{}小时{}分", remaining / 60, remaining % 60) } else { format!("{}分", remaining) }
          } else { "".to_string() },
          next_class_text: format!("下一节 · {}  {}", next_entry.name, next_entry.start),
          progress: 0.0,
          status_key: "before".to_string(),
          status_label: "课前".to_string(),
          tooltip_text: format!("{}  {}\n下一节：{} {}", ["周一","周二","周三","周四","周五","周六","周日"][(weekday as usize - 1).min(6)], now.format("%H:%M"), next_entry.name, next_entry.start),
          sim_prefix: sim_prefix.unwrap_or_default(),
        }
      } else {
        ClassState {
          current_name: "已放学".to_string(),
          current_time: "".to_string(),
          remaining_text: "".to_string(),
          next_class_text: "今日无课表".to_string(),
          progress: 1.0,
          status_key: "done".to_string(),
          status_label: "放学".to_string(),
          tooltip_text: format!("{}  {}\n今日已放学", ["周一","周二","周三","周四","周五","周六","周日"][(weekday as usize - 1).min(6)], now.format("%H:%M")),
          sim_prefix: sim_prefix.unwrap_or_default(),
        }
      }
    }
  }
}

fn default_state(now: chrono::DateTime<chrono::Local>, sim_prefix: Option<String>) -> ClassState {
  ClassState {
    current_name: "今天无课".to_string(),
    current_time: "".to_string(),
    remaining_text: "".to_string(),
    next_class_text: "今日无课表".to_string(),
    progress: 0.0,
    status_key: "none".to_string(),
    status_label: "休息日".to_string(),
    tooltip_text: format!("{}  {}\n今天没有课表", ["周一","周二","周三","周四","周五","周六","周日"][(now.weekday() as usize).min(6)], now.format("%H:%M")),
    sim_prefix: sim_prefix.unwrap_or_default(),
  }
}

#[tauri::command]
pub async fn get_current_class(schedule: Vec<ScheduleEntry>, settings: ScheduleSettings) -> Result<ClassState, String> {
  let now = chrono::Local::now();
  let state = compute_state(&schedule, &settings, now);
  Ok(state)
}

#[tauri::command]
pub async fn update_settings(_settings: ScheduleSettings) -> Result<(), String> {
  Ok(())
}

#[tauri::command]
pub async fn get_schedule() -> Result<Vec<ScheduleEntry>, String> {
  Ok(vec![])
}