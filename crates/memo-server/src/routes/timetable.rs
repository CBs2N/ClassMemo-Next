//! 课程表、换课、值日、假期/调休。
//!
//! 契约见 `docs/api-contract.md` §3.6、§3.11、§3.23、§7.2、§7.3、§7.9、§7.12。
//!
//! 展示层是四步流水线，**顺序有讲究**（§7.2）：
//! 换课 → 改显示名 → 拆中午 → 套晚自习规则。
//! 换课必须最先做完，晚间规则才会裁剪"换到晚上的课"。

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use memo_core::domain::{self, SwapInput};
use memo_core::model::{DutyDay, DutyJob, DutyTable, Holiday, Swap, SwapSlot};
use memo_core::time;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::time::Duration;

use crate::auth::{RequireLevel, RequirePerm};
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::state::SharedState;

// ---------------------------------------------------------------- 常量

/// 课表行类型
const TT_TYPES: [&str; 6] = ["lesson", "break", "noon", "activity", "selfstudy", "dinner"];
/// 每天最多多少个时段（换课坐标 idx 只能到 79）
const MAX_ROWS_PER_DAY: usize = 80;
/// 换课备注长度上限
const SWAP_NOTE_MAX: usize = 60;
/// 假期最多多少条
const MAX_HOLIDAYS: usize = 500;
/// 预设展开的天数保险丝
const MAX_PRESET_DAYS: usize = 400;
/// 值日单格最多多少条分工
const MAX_DUTY_JOBS: usize = 10;
/// 值日任务名长度上限
const DUTY_TITLE_MAX: usize = 12;
/// 值日负责人长度上限
const DUTY_WORKER_MAX: usize = 20;
/// 分工模板最多多少项
const MAX_DUTY_TEMPLATES: usize = 20;
/// 默认分工模板
const DEFAULT_DUTY_JOBS: [&str; 5] = ["擦黑板", "扫地", "排桌椅", "倒垃圾", "关门窗"];
/// 法定节假日接口
const HOLIDAY_API: &str = "https://timor.tech/api/holiday/year";

/// 上海市学年校历预设（寒暑假区间，来源：上海市教育委员会历年校历通知）
const HOLIDAY_PRESETS: [(&str, [(&str, &str, &str); 2]); 2] = [
    (
        "2025-2026学年",
        [
            ("寒假", "2026-01-17", "2026-02-22"),
            ("暑假", "2026-07-01", "2026-08-31"),
        ],
    ),
    (
        "2026-2027学年",
        [
            ("寒假", "2027-01-23", "2027-02-21"),
            ("暑假", "2027-07-01", "2027-08-31"),
        ],
    ),
];

// ---------------------------------------------------------------- 课表

/// `GET /api/timetable`
pub async fn get_timetable(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Response> {
    let today = time::today_ymd();
    let db = state.store.read();

    let base = db.settings.timetable.clone();
    let swaps = db.settings.swaps.clone().unwrap_or_default();
    let holidays = db.settings.holidays.clone().unwrap_or_default();
    let term = domain::term_info(&db.settings, &today);
    let rev = db.settings.timetable_rev;

    let resolved = domain::resolve_timetable(base.as_ref(), &swaps, term.week);
    // 展示层依次做三件事：口语序名称 → 中午拆段 → 晚自习/晚餐规则
    let display = resolved
        .timetable
        .as_ref()
        .map(|tt| derive_for_display(&split_noon_lessons(&with_display_names(tt))));

    let applied_ids: Vec<i64> = resolved.applied.iter().map(|s| s.id).collect();
    // skipped 同时给 id 与 swap：网页按 id 索引"为什么没生效"，工具按 swap 看细节
    let skipped: Vec<Value> = resolved
        .skipped
        .iter()
        .map(|s| json!({ "id": s.swap.id, "swap": s.swap, "reason": s.reason }))
        .collect();

    let makeup = makeup_map(&holidays);
    let today_school_day = school_day_of(&today, &holidays);
    drop(db);

    Ok(etag_json(
        &headers,
        json!({
            "timetable": display,
            "baseTimetable": base,
            "swaps": swaps,
            "appliedIds": applied_ids,
            "skipped": skipped,
            "termWeek": term.week,
            "makeup": makeup,
            "today": today,
            "todaySchoolDay": today_school_day,
            "rev": rev,
        }),
    ))
}

/// `PUT /api/timetable`
pub async fn save_timetable(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<1>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let raw = body.get("timetable");
    // 旧客户端不带 rev → 不校验；带了就在写锁里比对，避免并发绕过
    let client_rev = i64_field(&body, "rev");

    // null / 缺省 = 恢复默认课表
    let Some(raw) = raw.filter(|v| !v.is_null()) else {
        let saved = try_mutate_db(&state, |db| -> Result<(usize, i64), ApiError> {
            let current = check_timetable_rev(db, client_rev)?;
            db.settings.timetable = None;
            let removed = db.settings.swaps.take().map(|s| s.len()).unwrap_or(0);
            db.settings.timetable_rev = current + 1;
            Ok((removed, current + 1))
        })?;
        let (removed, rev) = saved?;
        log(&state, &user.username, "set_timetable", "", "恢复默认课表");
        broadcast(&state, "timetable");
        return Ok(ok_with(json!({
            "removedSwaps": removed,
            "rev": rev,
            "revision": revision_of(&state),
        }))
        .into_response());
    };

    let table = validate_timetable(raw)?;
    let saved = try_mutate_db(&state, |db| -> Result<(usize, i64), ApiError> {
        let current = check_timetable_rev(db, client_rev)?;
        db.settings.timetable = Some(table.clone());
        // 课表结构变了可能让已有换课引用不到时段 → 清理失效换课
        let swaps = db.settings.swaps.clone().unwrap_or_default();
        let valid: Vec<Swap> = swaps
            .iter()
            .filter(|sw| slot_exists(&table, &sw.a) && slot_exists(&table, &sw.b))
            .cloned()
            .collect();
        let removed = swaps.len() - valid.len();
        if removed > 0 {
            db.settings.swaps = Some(valid);
        }
        db.settings.timetable_rev = current + 1;
        Ok((removed, current + 1))
    })?;
    let (removed, rev) = saved?;

    log(
        &state,
        &user.username,
        "set_timetable",
        "",
        &format!("清理失效换课 {} 条", removed),
    );
    broadcast(&state, "timetable");
    Ok(ok_with(json!({
        "removedSwaps": removed,
        "rev": rev,
        "revision": revision_of(&state),
    }))
    .into_response())
}

/// 课表乐观锁：给了 `rev` 且与库里不一致 → 409；返回当前存储的 rev
fn check_timetable_rev(db: &memo_core::model::Db, given: Option<i64>) -> ApiResult<i64> {
    let current = db.settings.timetable_rev;
    if given.is_some_and(|g| g != current) {
        return Err(ApiError::conflict_rev(
            "其他设备已更新了课表，请刷新后重试",
            current,
            db.revision,
        ));
    }
    Ok(current)
}

/// 校验并归一化一份课表
fn validate_timetable(raw: &Value) -> ApiResult<Value> {
    let Some(obj) = raw.as_object() else {
        return Err(ApiError::bad_request("课表格式错误"));
    };
    // 星期键按数值排序，和旧版 `Object.keys` 的行为一致
    let mut days: Vec<(i64, &Value)> = Vec::new();
    for (key, val) in obj {
        let day = key
            .parse::<i64>()
            .map_err(|_| ApiError::bad_request("星期无效（仅 1~5）"))?;
        if !(1..=5).contains(&day) {
            return Err(ApiError::bad_request("星期无效（仅 1~5）"));
        }
        days.push((day, val));
    }
    days.sort_by_key(|(d, _)| *d);

    let mut out = Map::new();
    for (day, val) in days {
        let Some(rows) = val.as_array() else {
            return Err(ApiError::bad_request(format!("周{day} 数据格式错误")));
        };
        if rows.len() > MAX_ROWS_PER_DAY {
            return Err(ApiError::bad_request(format!("周{day} 时段过多")));
        }
        let mut day_rows: Vec<Value> = Vec::with_capacity(rows.len());
        for row in rows {
            day_rows.push(validate_row(row)?);
        }
        out.insert(day.to_string(), Value::Array(day_rows));
    }
    Ok(Value::Object(out))
}

/// 校验一行时段 `[开始, 结束, 名称, 类型]`
fn validate_row(row: &Value) -> ApiResult<Value> {
    let Some(arr) = row.as_array() else {
        return Err(ApiError::bad_request("时段格式错误"));
    };
    if arr.len() < 4 {
        return Err(ApiError::bad_request("时段格式错误"));
    }
    let start = js_string(&arr[0]);
    let end = js_string(&arr[1]);
    let raw_name = js_string(&arr[2]);
    let kind = js_string(&arr[3]);

    if !is_hhmm(&start) || !is_hhmm(&end) {
        return Err(ApiError::bad_request("时间格式应为 HH:MM"));
    }
    if start >= end {
        let who = if raw_name.is_empty() { &start } else { &raw_name };
        return Err(ApiError::bad_request(format!(
            "开始时间需早于结束时间（{who}）"
        )));
    }
    let name = raw_name.trim();
    if name.is_empty() || name.chars().count() > 30 {
        return Err(ApiError::bad_request("名称需为 1~30 字"));
    }
    if !TT_TYPES.contains(&kind.as_str()) {
        return Err(ApiError::bad_request("类型无效"));
    }
    Ok(json!([start, end, name, kind]))
}

/// 某天某时段是否存在（换课坐标用）
fn slot_exists(table: &Value, slot: &SwapSlot) -> bool {
    table
        .get(slot.day.to_string())
        .and_then(|d| d.as_array())
        .and_then(|rows| rows.get(slot.idx as usize))
        .is_some()
}

/// `POST /api/timetable/swaps`
pub async fn add_swap(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let a = swap_slot(&body, "a").ok_or_else(|| ApiError::bad_request("换课的时段无效"))?;
    let b = swap_slot(&body, "b").ok_or_else(|| ApiError::bad_request("换课的时段无效"))?;
    let mode = if str_field(&body, "mode") == "temp" {
        "temp".to_string()
    } else {
        "perm".to_string()
    };
    let week = i64_field(&body, "week");

    let cleaned = match domain::clean_swap_input(&Swap {
        id: 0,
        a,
        b,
        mode: mode.clone(),
        week,
        by: String::new(),
        at: String::new(),
        note: String::new(),
        extra: Default::default(),
    }) {
        SwapInput::Ok { a, b, mode, week } => (a, b, mode, week),
        SwapInput::Err(msg) => return Err(ApiError::bad_request(msg)),
    };
    let (a, b, mode, week) = cleaned;
    let note: String = str_field(&body, "note").chars().take(SWAP_NOTE_MAX).collect();
    let by = display_name(&user);

    // 「读快照 → 判存在/判重/判冲突 → 写回」全部放进同一个写锁：
    // 以前先在读锁里取 swaps，drop 之后再单独加锁写回，两个人同时提交时
    // 后写的会把先写的整份列表覆盖掉（丢更新）。
    // 提前返回错误用闭包返回 `Result` 表达，外层 `?` 两次。
    let saved = mutate_db(
        &state,
        |db| -> Result<(Swap, Vec<Swap>, Option<Value>), ApiError> {
            let base = db
                .settings
                .timetable
                .as_ref()
                .filter(|v| v.is_object())
                .cloned();
            let Some(base) = base else {
                return Err(ApiError::bad_request("请先保存课表后再设置换课"));
            };
            for pos in [&a, &b] {
                if !slot_exists(&base, pos) {
                    return Err(ApiError::bad_request(format!(
                        "周{} 的第 {} 个时段不存在",
                        pos.day,
                        pos.idx + 1
                    )));
                }
            }
            let list = db.settings.swaps.clone().unwrap_or_default();

            // 同一条换课（时段相同且模式/周次相同）不重复添加
            if list.iter().any(|x| {
                x.mode == mode
                    && week_num(x.week) == week_num(week)
                    && (same_slot(&x.a, &a) && same_slot(&x.b, &b)
                        || (same_slot(&x.a, &b) && same_slot(&x.b, &a)))
            }) {
                return Err(ApiError::bad_request("这条换课已经存在"));
            }

            // 同一对时段已有其它换课时，两条同时生效会互相抵消 —— 不阻止，但必须告知
            let conflict = list
                .iter()
                .find(|x| same_pair(x, &a, &b))
                .map(|x| {
                    let when = if x.mode == "perm" {
                        "永久生效".to_string()
                    } else {
                        format!("仅第 {} 周", x.week.unwrap_or(0))
                    };
                    json!({
                        "id": x.id,
                        "mode": x.mode,
                        "week": x.week,
                        "warning": format!(
                            "同一对时段已有一条换课（{when}），两条同时生效会互相抵消、等于没换。若想把「仅生效一次」改成「永久」，请先删除那一条。"
                        ),
                    })
                });

            let item = Swap {
                id: next_swap_id(&list),
                a,
                b,
                mode,
                week,
                by,
                at: time::now_str(),
                note,
                extra: Default::default(),
            };
            let mut swaps = list;
            swaps.push(item.clone());
            db.settings.swaps = Some(swaps.clone());
            Ok((item, swaps, conflict))
        },
    )?;
    let (item, swaps, conflict) = saved?;

    log(
        &state,
        &user.username,
        "add_swap",
        &format!("#{}", item.id),
        &format!(
            "周{}第{}节 ⇄ 周{}第{}节",
            item.a.day,
            item.a.idx + 1,
            item.b.day,
            item.b.idx + 1
        ),
    );
    broadcast(&state, "timetable");

    let mut resp = json!({ "ok": true, "swap": item, "swaps": swaps });
    if let Some(c) = conflict {
        resp["conflict"] = c;
    }
    Ok(Json(resp).into_response())
}

/// `DELETE /api/timetable/swaps/:id`
pub async fn delete_swap(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<2>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = id.trim().parse::<i64>().unwrap_or(-1);
    let swaps = mutate_db(&state, |db| {
        let list = db.settings.swaps.clone().unwrap_or_default();
        let kept: Vec<Swap> = list.into_iter().filter(|x| x.id != id).collect();
        db.settings.swaps = Some(kept.clone());
        kept
    })?;
    log(&state, &user.username, "del_swap", &format!("#{id}"), "");
    broadcast(&state, "timetable");
    Ok(ok_with(json!({ "swaps": swaps })).into_response())
}

/// 从请求体里取一个换课端点 `{day, idx}`
fn swap_slot(body: &Value, key: &str) -> Option<SwapSlot> {
    let v = body.get(key)?;
    let day = v.get("day").and_then(num_of)?;
    let idx = v.get("idx").and_then(num_of)?;
    if !(1..=5).contains(&day) || !(0..=79).contains(&idx) {
        return None;
    }
    Some(SwapSlot { day, idx })
}

/// 把请求里的数字读成整数（字符串也能读，与旧版 `Number()` 一致）
fn num_of(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => {
            let f = n.as_f64()?;
            if f.fract() != 0.0 {
                return None;
            }
            Some(f as i64)
        }
        Value::String(s) => {
            let t = s.trim();
            let f = t.parse::<f64>().ok()?;
            if f.fract() != 0.0 {
                return None;
            }
            Some(f as i64)
        }
        _ => None,
    }
}

/// 换课的周次（`null` 当 0，与旧版 `Number(null) === 0` 一致）
fn week_num(w: Option<i64>) -> i64 {
    w.unwrap_or(0)
}

/// 两个端点是否相同
fn same_slot(a: &SwapSlot, b: &SwapSlot) -> bool {
    a.day == b.day && a.idx == b.idx
}

/// 两条换课是否指向同一对时段（不分顺序）
fn same_pair(x: &Swap, a: &SwapSlot, b: &SwapSlot) -> bool {
    (same_slot(&x.a, a) && same_slot(&x.b, b)) || (same_slot(&x.a, b) && same_slot(&x.b, a))
}

/// 新换课的 id：时间戳（与旧版 `Date.now()` 一致），并保证不与已有记录撞号
fn next_swap_id(list: &[Swap]) -> i64 {
    let mut id = time::now_ms();
    while list.iter().any(|x| x.id == id) {
        id += 1;
    }
    id
}

// ---------------------------------------------------------------- 值日

/// `GET /api/duty`
pub async fn get_duty(State(state): State<SharedState>) -> ApiResult<Response> {
    let today = time::today_ymd();
    let db = state.store.read();
    let duty = db.settings.duty.clone();
    let jobs = db.settings.duty_jobs.clone();
    let holidays = db.settings.holidays.clone().unwrap_or_default();
    let term = domain::term_info(&db.settings, &today);

    let duty_json = match &duty {
        Some(t) => duty_table_json(t),
        None => Value::Null,
    };
    let duty_jobs = match jobs {
        Some(j) if !j.is_empty() => j,
        _ => DEFAULT_DUTY_JOBS.iter().map(|s| s.to_string()).collect(),
    };

    Ok(Json(json!({
        "duty": duty_json,
        "dutyJobs": duty_jobs,
        "termWeek": term.week,
        "todaySchoolDay": school_day_of(&today, &holidays),
    }))
    .into_response())
}

/// `PUT /api/duty`
pub async fn set_duty(
    State(state): State<SharedState>,
    RequirePerm(user): RequirePerm<1>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let raw = body.get("duty");
    if raw.is_none() {
        return Err(ApiError::bad_request("格式错误"));
    }
    if raw.map(|v| v.is_null()).unwrap_or(false) {
        mutate_db(&state, |db| {
            db.settings.duty = None;
        })?;
        log(&state, &user.username, "set_duty", "", "清除");
        return Ok(ok().into_response());
    }
    let raw = raw.unwrap();
    if !raw.is_object() {
        return Err(ApiError::bad_request("格式错误"));
    }

    let normalized = normalize_duty(raw);
    let table = duty_table_from(&normalized);
    mutate_db(&state, |db| {
        db.settings.duty = Some(table.clone());
    })?;
    let duty_json = duty_table_json(&table);
    let count = duty_job_count(&table);
    log(
        &state,
        &user.username,
        "set_duty",
        "",
        &format!("条目={count}"),
    );
    broadcast(&state, "duty");
    Ok(ok_with(json!({ "duty": duty_json })).into_response())
}

/// `PUT /api/duty-jobs`
pub async fn set_duty_jobs(
    State(state): State<SharedState>,
    RequirePerm(user): RequirePerm<1>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let jobs: Vec<String> = body
        .get("jobs")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|x| {
                    js_string(x)
                        .trim()
                        .chars()
                        .take(DUTY_TITLE_MAX)
                        .collect::<String>()
                })
                .filter(|s| !s.is_empty())
                .take(MAX_DUTY_TEMPLATES)
                .collect()
        })
        .unwrap_or_default();
    mutate_db(&state, |db| {
        db.settings.duty_jobs = Some(jobs.clone());
    })?;
    log(&state, &user.username, "set_duty_jobs", "", &format!("n={}", jobs.len()));
    Ok(ok_with(json!({ "dutyJobs": jobs })).into_response())
}

// ---------------------------------------------------------------- 假期 / 调休

/// `GET /api/holidays`
pub async fn get_holidays(State(state): State<SharedState>) -> ApiResult<Response> {
    let db = state.store.read();
    let holidays = db.settings.holidays.clone().unwrap_or_default();
    Ok(Json(json!({ "holidays": holidays })).into_response())
}

/// `PUT /api/holidays`
pub async fn set_holidays(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let Some(list) = body.get("holidays").and_then(|v| v.as_array()) else {
        return Err(ApiError::bad_request("格式错误"));
    };
    if list.len() > MAX_HOLIDAYS {
        return Err(ApiError::bad_request("最多 500 条"));
    }

    let mut out: Vec<Holiday> = Vec::with_capacity(list.len());
    for h in list {
        let date = h.get("date").map(js_string).unwrap_or_default();
        if !is_ymd_shape(&date) {
            return Err(ApiError::bad_request(format!("日期格式错误：{date}")));
        }
        let is_work = h.get("type").map(js_string).unwrap_or_default() == "work";
        let raw_name = h.get("name").map(js_string).unwrap_or_default();
        let name = raw_name.trim();
        let name = if name.is_empty() {
            if is_work {
                "调休上课".to_string()
            } else {
                "假期".to_string()
            }
        } else {
            name.chars().take(30).collect()
        };
        // 补课日额外记"补周几的课"，只有 1~5 有意义
        let weekday = if is_work {
            h.get("weekday").and_then(num_of).filter(|w| (1..=5).contains(w))
        } else {
            None
        };
        out.push(Holiday {
            date,
            name,
            kind: if is_work { "work".into() } else { "off".into() },
            weekday,
            extra: Default::default(),
        });
    }
    out.sort_by(|a, b| a.date.cmp(&b.date));

    mutate_db(&state, |db| {
        db.settings.holidays = Some(out.clone());
    })?;
    log(&state, &user.username, "set_holidays", "", &format!("n={}", out.len()));
    broadcast(&state, "holidays");
    Ok(ok_with(json!({ "holidays": out })).into_response())
}

/// `GET /api/holidays/presets`
pub async fn holiday_presets(
    State(state): State<SharedState>,
    RequireLevel(_user): RequireLevel<2>,
) -> ApiResult<Response> {
    let _ = state;
    let presets: Vec<&str> = HOLIDAY_PRESETS.iter().map(|(name, _)| *name).collect();
    Ok(Json(json!({ "presets": presets })).into_response())
}

/// `POST /api/holidays/preset`
pub async fn import_preset(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let year = str_field(&body, "year");
    let Some((_, ranges)) = HOLIDAY_PRESETS.iter().find(|(name, _)| *name == year) else {
        return Err(ApiError::bad_request("预设不存在"));
    };

    let days = expand_ranges(ranges);
    let total = mutate_db(&state, |db| {
        let current = db.settings.holidays.clone().unwrap_or_default();
        let merged = merge_holidays(&current, &days);
        db.settings.holidays = Some(merged.clone());
        merged.len()
    })?;
    log(
        &state,
        &user.username,
        "import_holiday_preset",
        &year,
        &format!("n={}", days.len()),
    );
    broadcast(&state, "holidays");
    Ok(ok_with(json!({ "added": days.len(), "total": total })).into_response())
}

/// `POST /api/holidays/sync`
pub async fn sync_holidays(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let year = i64_field(&body, "year").unwrap_or(0);
    if !(2020..=2100).contains(&year) {
        return Err(ApiError::bad_request("年份无效"));
    }

    let url = format!("{HOLIDAY_API}/{year}");
    let resp = state
        .http
        .get(&url)
        .header(axum::http::header::USER_AGENT, "class-memo-app")
        .header(axum::http::header::ACCEPT, "application/json")
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                ApiError::new(StatusCode::BAD_GATEWAY, "同步失败：连接超时")
            } else {
                ApiError::new(StatusCode::BAD_GATEWAY, "同步失败：网络错误，请稍后再试")
            }
        })?;
    let data: Value = resp
        .json()
        .await
        .map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "同步失败：接口返回格式异常"))?;

    let days_map = data.get("holiday").and_then(|v| v.as_object());
    if data.get("code").and_then(|c| c.as_i64()) != Some(0) || days_map.is_none() {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "同步失败：接口返回格式异常",
        ));
    }

    let mut days: Vec<Holiday> = Vec::new();
    for (k, v) in days_map.unwrap() {
        let raw_date = v.get("date").map(js_string).unwrap_or_default();
        let date = if is_ymd_shape(&raw_date) {
            raw_date
        } else {
            format!("{year}-{k}")
        };
        if !is_ymd_shape(&date) {
            continue;
        }
        let is_off = v.get("holiday").map(|h| h.as_bool().unwrap_or(false)).unwrap_or(false);
        let raw_name = v.get("name").map(js_string).unwrap_or_default();
        let name = raw_name.trim();
        let name = if name.is_empty() {
            if is_off {
                "假期".to_string()
            } else {
                "调休上课".to_string()
            }
        } else {
            name.chars().take(30).collect()
        };
        days.push(Holiday {
            date,
            name,
            kind: if is_off { "off".into() } else { "work".into() },
            weekday: None,
            extra: Default::default(),
        });
    }

    let total = mutate_db(&state, |db| {
        let current = db.settings.holidays.clone().unwrap_or_default();
        let merged = merge_holidays(&current, &days);
        db.settings.holidays = Some(merged.clone());
        merged.len()
    })?;
    log(
        &state,
        &user.username,
        "sync_holidays",
        &year.to_string(),
        &format!("n={}", days.len()),
    );
    broadcast(&state, "holidays");
    Ok(ok_with(json!({ "synced": days.len(), "total": total })).into_response())
}

/// 区间 → 逐日展开
fn expand_ranges(ranges: &[(&str, &str, &str)]) -> Vec<Holiday> {
    let mut out: Vec<Holiday> = Vec::new();
    for (name, start, end) in ranges {
        let (Some(s), Some(e)) = (time::parse_ymd(start), time::parse_ymd(end)) else {
            continue;
        };
        let mut d = s;
        while d <= e {
            out.push(Holiday {
                date: d.format("%Y-%m-%d").to_string(),
                name: (*name).to_string(),
                kind: "off".into(),
                weekday: None,
                extra: Default::default(),
            });
            if out.len() > MAX_PRESET_DAYS {
                return out;
            }
            d += chrono::Duration::days(1);
        }
    }
    out
}

/// 合并假期：新的按日期覆盖旧的，其余保留，按日期升序
fn merge_holidays(current: &[Holiday], incoming: &[Holiday]) -> Vec<Holiday> {
    let mut map: BTreeMap<String, Holiday> = BTreeMap::new();
    for h in current {
        map.insert(h.date.clone(), h.clone());
    }
    for h in incoming {
        map.insert(h.date.clone(), h.clone());
    }
    map.into_values().collect()
}

// ---------------------------------------------------------------- 展示层纯函数

/// 课表展示名转换：把"早自习：数学"换成"数学早自习"
///
/// 学校导出的课表把课型拼在学科前面，念起来别扭。这里只影响**展示**，
/// 每次请求现算，管理端编辑仍拿到原名。
fn timetable_display_name(name: &str) -> String {
    let s = name.trim();
    if s.is_empty() {
        return String::new();
    }
    for prefix in ["早自习", "午自习", "晚自习"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            if let Some(rest) = strip_colon(rest) {
                if !rest.is_empty() {
                    return format!("{rest}{prefix}");
                }
            }
        }
    }
    if let Some(rest) = s.strip_prefix("学习方法指导") {
        if let Some(rest) = strip_colon(rest) {
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
    }
    s.to_string()
}

/// 去掉前缀后面的冒号（全角或半角）
fn strip_colon(s: &str) -> Option<&str> {
    s.strip_prefix('：').or_else(|| s.strip_prefix(':'))
}

/// 只改每行的名称（第 3 个字段），时间与类型原样不动
fn with_display_names(tt: &Value) -> Value {
    let Some(obj) = tt.as_object() else {
        return tt.clone();
    };
    let mut out = Map::new();
    for (day, rows) in obj {
        let Some(list) = rows.as_array() else {
            out.insert(day.clone(), rows.clone());
            continue;
        };
        let mut new_rows: Vec<Value> = Vec::with_capacity(list.len());
        for row in list {
            let Some(arr) = row.as_array() else {
                new_rows.push(row.clone());
                continue;
            };
            if arr.len() < 3 {
                new_rows.push(row.clone());
                continue;
            }
            let mut copy = arr.clone();
            copy[2] = Value::String(timetable_display_name(&js_string(&arr[2])));
            new_rows.push(Value::Array(copy));
        }
        out.insert(day.clone(), Value::Array(new_rows));
    }
    Value::Object(out)
}

/// 中午排了课就把这一段拆开
///
/// 判据是**时间跨度**：只要一节课横跨 11:50–12:30，就拆成
/// "午餐 + 午休 / 这节课 / 课间"三段。正常 40 分钟的课碰不到这个条件。
///
/// 只改展示副本 —— 换课坐标依赖原始行号，拆完写回存储会让所有换课错位。
fn split_noon_lessons(tt: &Value) -> Value {
    const LUNCH_END: &str = "11:50";
    const CLASS_END: &str = "12:30";
    let lunch_end = hhmm_to_min(LUNCH_END);
    let class_end = hhmm_to_min(CLASS_END);

    let Some(obj) = tt.as_object() else {
        return tt.clone();
    };
    let mut out = Map::new();
    for (day, rows) in obj {
        let Some(list) = rows.as_array() else {
            out.insert(day.clone(), rows.clone());
            continue;
        };
        let mut new_rows: Vec<Value> = Vec::new();
        for row in list {
            let arr = row.as_array();
            let is_lesson = arr
                .map(|a| a.len() >= 4 && a[3] == Value::String("lesson".into()))
                .unwrap_or(false);
            let (a, b) = if is_lesson {
                let a = arr.map(|a| hhmm_to_min(&js_string(&a[0])));
                let b = arr.map(|a| hhmm_to_min(&js_string(&a[1])));
                (a, b)
            } else {
                (None, None)
            };
            let arr = arr.unwrap();
            match (a, b) {
                (Some(a), Some(b)) if a <= lunch_end && b >= class_end => {
                    if a < lunch_end {
                        new_rows.push(json!([arr[0], LUNCH_END, "午餐 + 午休", "noon"]));
                    }
                    new_rows.push(json!([LUNCH_END, CLASS_END, arr[2], "lesson"]));
                    if b > class_end {
                        new_rows.push(json!([CLASS_END, arr[1], "课间", "break"]));
                    }
                }
                _ => new_rows.push(row.clone()),
            }
        }
        out.insert(day.clone(), Value::Array(new_rows));
    }
    Value::Object(out)
}

/// 展示用派生：周一~周四补晚间安排，周五 16:10 放学
///
/// 与旧版 `public/js/timetable-rules.js` 是同一套规则 —— 服务端和网页必须一模一样，
/// 否则同学在手机上看到的和在电脑上看到的不一样。
fn derive_for_display(tt: &Value) -> Value {
    let Some(obj) = tt.as_object() else {
        return tt.clone();
    };
    let mut out = Map::new();
    for (day_key, rows) in obj {
        let Some(list) = rows.as_array() else {
            out.insert(day_key.clone(), rows.clone());
            continue;
        };
        let day = day_key.parse::<i64>().ok();
        let mut list: Vec<Value> = list.iter().map(normalize_self_study).collect();
        if matches!(day, Some(1..=4)) {
            list = apply_evening_to_day(list);
        } else if day == Some(5) {
            list = apply_friday_to_day(list);
        }
        out.insert(day_key.clone(), Value::Array(list));
    }
    Value::Object(out)
}

/// 自习归类：名字里带"自习"的行强制标成 selfstudy
fn normalize_self_study(row: &Value) -> Value {
    let Some(arr) = row.as_array() else {
        return row.clone();
    };
    if arr.len() < 2 {
        return row.clone();
    }
    let (Some(_), Some(_)) = (hhmm_to_min(&js_string(&arr[0])), hhmm_to_min(&js_string(&arr[1]))) else {
        return row.clone();
    };
    let name = arr.get(2).map(js_string).unwrap_or_default();
    if !is_self_study_name(&name) {
        return row.clone();
    }
    let mut copy = arr.clone();
    while copy.len() < 4 {
        copy.push(Value::String(String::new()));
    }
    copy[3] = Value::String("selfstudy".into());
    Value::Array(copy)
}

/// 名字里带"自习"就算自习（早自习/晚自习/自习）
fn is_self_study_name(name: &str) -> bool {
    let s = name.trim();
    s.contains("早自习") || s.contains("晚自习") || s.contains("自习")
}

/// 周一~周四：裁掉 17:00 之后的行，再按固定安排补上晚间段
fn apply_evening_to_day(rows: Vec<Value>) -> Vec<Value> {
    const DINNER_START: i64 = 17 * 60;
    let mut list: Vec<Value> = Vec::with_capacity(rows.len() + 4);
    for raw in rows {
        let Some(arr) = raw.as_array() else {
            list.push(raw);
            continue;
        };
        let (Some(a), Some(b)) = (hhmm_to_min(&js_string(&arr[0])), hhmm_to_min(&js_string(&arr[1])))
        else {
            list.push(raw);
            continue;
        };
        if b <= DINNER_START {
            list.push(normalize_self_study(&raw));
        } else if a >= DINNER_START {
            // 整段都在晚上 → 丢掉（固定安排为准）
            continue;
        } else {
            // 跨过 17:00 的 → 截到 17:00
            let mut copy = arr.clone();
            copy[1] = Value::String("17:00".into());
            list.push(normalize_self_study(&Value::Array(copy)));
        }
    }
    list.push(json!(["17:00", "18:30", "晚餐 + 休息", "dinner"]));
    list.push(json!(["18:30", "20:00", "晚自习", "selfstudy"]));
    list.push(json!(["20:00", "20:10", "课间休息", "break"]));
    list.push(json!(["20:10", "21:30", "晚自习", "selfstudy"]));
    list
}

/// 周五：16:10 放学，之后的行不显示；跨过 16:10 的截到 16:10
fn apply_friday_to_day(rows: Vec<Value>) -> Vec<Value> {
    const FRIDAY_END: i64 = 16 * 60 + 10;
    let mut list: Vec<Value> = Vec::with_capacity(rows.len());
    for raw in rows {
        let Some(arr) = raw.as_array() else {
            list.push(raw);
            continue;
        };
        let (Some(a), Some(b)) = (hhmm_to_min(&js_string(&arr[0])), hhmm_to_min(&js_string(&arr[1])))
        else {
            list.push(raw);
            continue;
        };
        if a >= FRIDAY_END {
            continue;
        }
        if b <= FRIDAY_END {
            list.push(normalize_self_study(&raw));
        } else {
            let mut copy = arr.clone();
            copy[1] = Value::String("16:10".into());
            list.push(normalize_self_study(&Value::Array(copy)));
        }
    }
    list
}

/// `HH:MM` → 分钟（解析不出来返回 None）
fn hhmm_to_min(s: &str) -> Option<i64> {
    let (h, m) = s.trim().split_once(':')?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 {
        return None;
    }
    if !h.bytes().all(|c| c.is_ascii_digit()) || !m.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let h: i64 = h.parse().ok()?;
    let m: i64 = m.parse().ok()?;
    if h > 23 || m > 59 {
        return None;
    }
    Some(h * 60 + m)
}

// ---------------------------------------------------------------- 值日归一化

/// 值日格归一化：`{jobs:[{t,w}]}`
///
/// 旧格式（人名数组，或 `{people:"张三、李四"}`）会被拆成多条名为"值日"的分工，
/// 这样每个人都能单独改任务。
fn normalize_duty_cell(cell: &Value) -> Value {
    let legacy_people = match cell {
        Value::Array(items) => items
            .iter()
            .map(|v| js_string(v).trim().to_string())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("、"),
        Value::Object(o) => o.get("people").map(js_string).unwrap_or_default().trim().to_string(),
        _ => String::new(),
    };

    let mut jobs: Vec<Value> = Vec::new();
    if let Value::Object(o) = cell {
        if let Some(Value::Array(list)) = o.get("jobs") {
            for j in list.iter().take(MAX_DUTY_JOBS) {
                let title = j.get("t").map(js_string).unwrap_or_default();
                let title = title.trim();
                if title.is_empty() {
                    continue;
                }
                let worker = j.get("w").map(js_string).unwrap_or_default();
                let worker = worker.trim().chars().take(DUTY_WORKER_MAX).collect::<String>();
                jobs.push(json!({
                    "t": title.chars().take(DUTY_TITLE_MAX).collect::<String>(),
                    "w": worker,
                }));
            }
        }
    }

    if jobs.is_empty() && !legacy_people.is_empty() {
        for name in split_people(&legacy_people).into_iter().take(MAX_DUTY_JOBS) {
            jobs.push(json!({
                "t": "值日",
                "w": name.chars().take(DUTY_WORKER_MAX).collect::<String>(),
            }));
        }
    }
    json!({ "jobs": jobs })
}

/// 按名字拆人（分隔符：顿号、逗号、分号、空白）
fn split_people(s: &str) -> Vec<String> {
    s.split(|c: char| "、,，;；".contains(c) || c.is_whitespace())
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

/// 整张值日表归一化（周一~周五固定五个键）
fn normalize_duty(d: &Value) -> Value {
    let odd = d.get("odd");
    let even = d.get("even");
    json!({
        "odd": normalize_duty_week(odd),
        "even": normalize_duty_week(even),
    })
}

/// 一周（单周或双周）归一化
fn normalize_duty_week(src: Option<&Value>) -> Value {
    let mut out = Map::new();
    for i in 1..=5 {
        let cell = src.and_then(|s| s.get(i.to_string()));
        out.insert(i.to_string(), normalize_duty_cell(cell.unwrap_or(&Value::Null)));
    }
    Value::Object(out)
}

/// 归一化后的值日表 → 存储模型
fn duty_table_from(normalized: &Value) -> DutyTable {
    let week = |src: Option<&Value>| -> BTreeMap<String, DutyDay> {
        let mut out = BTreeMap::new();
        for i in 1..=5 {
            let key = i.to_string();
            let jobs = src
                .and_then(|s| s.get(&key))
                .and_then(|c| c.get("jobs"))
                .and_then(|j| j.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|j| DutyJob {
                            title: j.get("t").map(js_string).unwrap_or_default(),
                            worker: j.get("w").map(js_string).unwrap_or_default(),
                            extra: Default::default(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.insert(key, DutyDay { jobs, extra: Default::default() });
        }
        out
    };
    DutyTable {
        odd: week(normalized.get("odd")),
        even: week(normalized.get("even")),
        extra: Default::default(),
    }
}

/// 存储里的值日表 → 对外形状（周一~周五固定五个键）
fn duty_table_json(t: &DutyTable) -> Value {
    let week = |src: &BTreeMap<String, DutyDay>| -> Value {
        let mut out = Map::new();
        for i in 1..=5 {
            let key = i.to_string();
            let jobs = src.get(&key).map(|d| d.jobs.clone()).unwrap_or_default();
            out.insert(key, json!({ "jobs": jobs }));
        }
        Value::Object(out)
    };
    json!({ "odd": week(&t.odd), "even": week(&t.even) })
}

/// 值日表里一共有多少条任务（单双周都算）
fn duty_job_count(t: &DutyTable) -> usize {
    let count = |week: &BTreeMap<String, DutyDay>| -> usize {
        week.values().map(|d| d.jobs.len()).sum::<usize>()
    };
    count(&t.odd) + count(&t.even)
}

// ---------------------------------------------------------------- 假期辅助

/// 调休补课日的**唯一判定来源**
///
/// 某个周末要上课，上的是"某一天工作日"的课。课表、值日表、桌面客户端、AI 上下文
/// 都从这里取 —— 各算各的会在调休当天互相打架。
pub fn school_day_of(date: &str, holidays: &[Holiday]) -> Value {
    let iso = time::parse_ymd(date)
        .map(|d| time::iso_weekday(d) as i64)
        .unwrap_or(0);
    let hit = holidays.iter().find(|h| h.date == date);
    match hit {
        Some(h) if h.kind == "work" => {
            let w = h.weekday.unwrap_or(0);
            // 没填"补周几"时：工作日就按本来的星期，周末没法猜，兜底到周一
            let dow = if (1..=5).contains(&w) {
                w
            } else if iso <= 5 {
                iso
            } else {
                1
            };
            json!({
                "dow": dow,
                "kind": "makeup",
                "name": h.name,
                "weekday": if (1..=5).contains(&w) { json!(w) } else { Value::Null },
            })
        }
        Some(h) if h.kind == "off" => json!({
            "dow": 0,
            "kind": "off",
            "name": h.name,
        }),
        _ => json!({
            "dow": if iso <= 5 { iso } else { 0 },
            "kind": "normal",
        }),
    }
}

/// 补课日 → 星期的映射（客户端自己算"今天该显示周几的课"用）
pub fn makeup_map(holidays: &[Holiday]) -> Map<String, Value> {
    let mut out = Map::new();
    for h in holidays {
        if h.kind != "work" {
            continue;
        }
        if let Some(w) = h.weekday.filter(|w| (1..=5).contains(w)) {
            out.insert(h.date.clone(), json!(w));
        }
    }
    out
}

// ---------------------------------------------------------------- 小工具

/// 把任意 JSON 值转成字符串（与旧版 `String(v)` 的效果一致）
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

/// 是否形如 `HH:MM`
fn is_hhmm(s: &str) -> bool {
    let Some((h, m)) = s.split_once(':') else {
        return false;
    };
    if !(h.len() == 2
        && m.len() == 2
        && h.bytes().all(|c| c.is_ascii_digit())
        && m.bytes().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    hhmm_to_min(s).is_some()
}

/// 是否是一个**真实存在**的 `YYYY-MM-DD` 日期
///
/// 以前只查形状，`2026-02-30`、`2026-13-01` 也能存进假期表，
/// 之后"这天放不放假"的判断全都对不上真实日历。
fn is_ymd_shape(s: &str) -> bool {
    time::parse_ymd(s).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(v: &[&[&str]]) -> Value {
        Value::Array(
            v.iter()
                .map(|r| {
                    Value::Array(r.iter().map(|s| Value::String(s.to_string())).collect())
                })
                .collect(),
        )
    }

    fn table(v: &[(&str, Value)]) -> Value {
        let mut m = Map::new();
        for (k, val) in v {
            m.insert(k.to_string(), val.clone());
        }
        Value::Object(m)
    }

    #[test]
    fn display_names_are_reordered() {
        assert_eq!(timetable_display_name("早自习：数学"), "数学早自习");
        assert_eq!(timetable_display_name("晚自习：语文"), "语文晚自习");
        assert_eq!(timetable_display_name("学习方法指导：体育"), "体育");
        assert_eq!(timetable_display_name("数学"), "数学");
        assert_eq!(timetable_display_name("  数学  "), "数学");
        // 冒号后面没内容就不套规则
        assert_eq!(timetable_display_name("早自习："), "早自习：");
    }

    #[test]
    fn with_display_names_only_touches_the_name() {
        let tt = table(&[("1", rows(&[&["07:10", "07:50", "早自习：数学", "lesson"]]))]);
        let out = with_display_names(&tt);
        let r = &out["1"].as_array().unwrap()[0].as_array().unwrap();
        assert_eq!(r[0], json!("07:10"));
        assert_eq!(r[2], json!("数学早自习"));
        assert_eq!(r[3], json!("lesson"));
    }

    #[test]
    fn noon_lesson_is_split_into_three_rows() {
        let tt = table(&[("1", rows(&[&["11:15", "12:40", "数学", "lesson"]]))]);
        let out = split_noon_lessons(&tt);
        let r = out["1"].as_array().unwrap();
        assert_eq!(r.len(), 3);
        assert_eq!(r[0], json!(["11:15", "11:50", "午餐 + 午休", "noon"]));
        assert_eq!(r[1], json!(["11:50", "12:30", "数学", "lesson"]));
        assert_eq!(r[2], json!(["12:30", "12:40", "课间", "break"]));
    }

    #[test]
    fn short_lesson_is_not_split() {
        let tt = table(&[("1", rows(&[&["11:15", "11:45", "数学", "lesson"]]))]);
        let out = split_noon_lessons(&tt);
        assert_eq!(out["1"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn monday_gets_evening_blocks() {
        let tt = table(&[("1", rows(&[&["08:00", "08:45", "语文", "lesson"]]))]);
        let out = derive_for_display(&tt);
        let r = out["1"].as_array().unwrap();
        assert_eq!(r.len(), 5);
        assert_eq!(r[1], json!(["17:00", "18:30", "晚餐 + 休息", "dinner"]));
        assert_eq!(r[4], json!(["20:10", "21:30", "晚自习", "selfstudy"]));
    }

    #[test]
    fn monday_evening_row_is_truncated_at_17() {
        let tt = table(&[("1", rows(&[&["16:00", "17:30", "体育", "lesson"]]))]);
        let out = derive_for_display(&tt);
        let r = out["1"].as_array().unwrap();
        assert_eq!(r[0][1], json!("17:00"));
    }

    #[test]
    fn friday_stops_at_1610() {
        let tt = table(&[("5", rows(&[&["16:00", "17:00", "体育", "lesson"]]))]);
        let out = derive_for_display(&tt);
        let r = out["5"].as_array().unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0][1], json!("16:10"));
    }

    #[test]
    fn weekend_has_no_evening_blocks() {
        let tt = table(&[("6", rows(&[&["09:00", "10:00", "自习", "selfstudy"]]))]);
        let out = derive_for_display(&tt);
        assert_eq!(out["6"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn self_study_rows_are_reclassified() {
        // 名字里带"自习"的行强制标成 selfstudy（早自习在早上，不会被晚间规则裁掉）
        let tt = table(&[("1", rows(&[&["07:10", "07:50", "早自习", "lesson"]]))]);
        let out = derive_for_display(&tt);
        assert_eq!(out["1"].as_array().unwrap()[0][3], json!("selfstudy"));
    }

    #[test]
    fn monday_drops_rows_entirely_after_17() {
        // 晚上整段都在 17:00 之后的行会被丢掉（固定晚间安排为准）
        let tt = table(&[("1", rows(&[&["19:00", "20:00", "晚自习", "lesson"]]))]);
        let out = derive_for_display(&tt);
        let r = out["1"].as_array().unwrap();
        assert_eq!(r.len(), 4);
        assert_eq!(r[0][2], json!("晚餐 + 休息"));
    }

    #[test]
    fn duty_cell_expands_legacy_people() {
        let cell = json!(["张三", "李四"]);
        let out = normalize_duty_cell(&cell);
        let jobs = out["jobs"].as_array().unwrap();
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0]["t"], json!("值日"));
        assert_eq!(jobs[0]["w"], json!("张三"));
    }

    #[test]
    fn duty_cell_drops_empty_jobs() {
        let cell = json!({ "jobs": [{ "t": "", "w": "张三" }, { "t": "扫地", "w": "李四" }] });
        let out = normalize_duty_cell(&cell);
        let jobs = out["jobs"].as_array().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0]["t"], json!("扫地"));
    }

    #[test]
    fn duty_week_always_has_five_days() {
        let out = normalize_duty_week(None);
        let obj = out.as_object().unwrap();
        assert_eq!(obj.len(), 5);
        assert_eq!(obj["1"]["jobs"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn school_day_handles_makeup_and_off() {
        let holidays = vec![
            Holiday {
                date: "2026-01-04".into(),
                name: "元旦后补班".into(),
                kind: "work".into(),
                weekday: Some(3),
                extra: Default::default(),
            },
            Holiday {
                date: "2026-01-02".into(),
                name: "元旦".into(),
                kind: "off".into(),
                weekday: None,
                extra: Default::default(),
            },
        ];
        let makeup = school_day_of("2026-01-04", &holidays);
        assert_eq!(makeup["kind"], json!("makeup"));
        assert_eq!(makeup["dow"], json!(3));
        assert_eq!(makeup["weekday"], json!(3));

        let off = school_day_of("2026-01-02", &holidays);
        assert_eq!(off["kind"], json!("off"));
        assert_eq!(off["dow"], json!(0));

        let normal = school_day_of("2026-01-07", &holidays);
        assert_eq!(normal["kind"], json!("normal"));
        assert_eq!(normal["dow"], json!(3));
    }

    #[test]
    fn makeup_map_only_lists_workdays() {
        let holidays = vec![Holiday {
            date: "2026-01-04".into(),
            name: "补班".into(),
            kind: "work".into(),
            weekday: Some(3),
            extra: Default::default(),
        }];
        let map = makeup_map(&holidays);
        assert_eq!(map.get("2026-01-04"), Some(&json!(3)));
    }

    #[test]
    fn timetable_validation_rejects_bad_rows() {
        let bad = json!({ "1": [["08:00", "07:00", "数学", "lesson"]] });
        let err = validate_timetable(&bad).unwrap_err();
        assert_eq!(err.message, "开始时间需早于结束时间（数学）");

        let bad_type = json!({ "1": [["08:00", "09:00", "数学", "xxx"]] });
        assert_eq!(
            validate_timetable(&bad_type).unwrap_err().message,
            "类型无效"
        );

        let bad_day = json!({ "6": [] });
        assert_eq!(
            validate_timetable(&bad_day).unwrap_err().message,
            "星期无效（仅 1~5）"
        );
    }

    #[test]
    fn hhmm_parsing_is_strict() {
        assert_eq!(hhmm_to_min("08:30"), Some(510));
        // 旧版 `hhmmToMin` 的正则是 `^(\d{1,2}):(\d{2})$` —— 一位小时也认
        assert_eq!(hhmm_to_min("8:30"), Some(510));
        assert_eq!(hhmm_to_min("乱写"), None);
        assert_eq!(hhmm_to_min("08:3"), None);
    }
}
