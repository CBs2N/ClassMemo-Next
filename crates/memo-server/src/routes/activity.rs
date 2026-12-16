//! 活动接龙。
//!
//! 契约见 `docs/api-contract.md` §3.12。
//!
//! 数据结构与旧版一致：一个活动 + 一份报名名单。名单里只放"谁报了名"
//! （附一句备注），不重复存活动本身的字段。

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use memo_core::model::{Activity, Participant, User};
use memo_core::sanitize::strip_html_tags;
use memo_core::time;
use serde_json::{json, Value};

use crate::auth::RequireUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::state::SharedState;

/// 性别限制取值
const GENDERS: [&str; 3] = ["any", "male", "female"];
/// 名额上限（前端传再大也按 200 记）
const CAPACITY_MAX: i64 = 200;
/// 标题长度上限
const TITLE_MAX: usize = 40;
/// 说明长度上限
const DESC_MAX: usize = 500;
/// 地点长度上限
const PLACE_MAX: usize = 40;
/// 报名备注长度上限
const NOTE_MAX: usize = 20;

/// `GET /api/activities`
pub async fn list(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
) -> ApiResult<Response> {
    // 名字一次查表，避免每个报名者都线性找一遍用户表
    let (names, mut acts) = {
        let db = read_db(&state);
        let names: std::collections::HashMap<i64, String> = db
            .users
            .iter()
            .map(|u| (u.id, u.display_name.clone()))
            .collect();
        (names, db.activities.clone())
    };

    // 新的在前（按发起时间倒序）
    acts.sort_by(|a, b| b.ts.cmp(&a.ts));

    let items: Vec<Value> = acts.iter().map(|a| activity_json(a, &me, &names)).collect();
    Ok(Json(json!({ "myGender": me.gender.clone().unwrap_or_default(), "activities": items }))
        .into_response())
}

/// 组装一个活动的对外形状
fn activity_json(
    a: &Activity,
    me: &User,
    names: &std::collections::HashMap<i64, String>,
) -> Value {
    let mine = a.participants.iter().find(|p| p.user_id == me.id);
    let can_manage = can_manage(a, me);
    let people: Vec<Value> = a
        .participants
        .iter()
        .map(|p| {
            let mut item = json!({
                "name": names.get(&p.user_id).filter(|s| !s.is_empty()).cloned()
                    .unwrap_or_else(|| "已注销".to_string()),
                "note": p.note,
                "at": p.at,
                "me": p.user_id == me.id,
            });
            // 名单默认只给姓名 —— 报名列表不需要暴露账号身份。
            // 但能管理活动的人要能踢人，踢人得用 userId，所以只对他们带上。
            if can_manage {
                item["userId"] = json!(p.user_id);
            }
            item
        })
        .collect();

    json!({
        "id": a.id,
        "title": a.title,
        // 说明是纯文本字段。历史数据里可能混进了富文本标签（<div> 之类），
        // 前端是纯文本渲染，直接透传会把标签当字面量显示出来，读出时统一剥一次。
        "desc": memo_core::sanitize::strip_html_tags(&a.desc),
        "place": a.place,
        "date": a.date,
        "time": a.time,
        "deadline": a.deadline,
        "capacity": a.capacity,
        // 老数据里 gender 可能是空串，等价于"不限"
        "gender": if a.gender.is_empty() { "any" } else { a.gender.as_str() },
        "creatorName": names.get(&a.creator).cloned().unwrap_or_else(|| "已注销".to_string()),
        "canManage": can_manage,
        "closed": a.closed,
        "count": a.participants.len(),
        "joined": mine.is_some(),
        "myNote": mine.map(|p| p.note.clone()).unwrap_or_default(),
        "people": people,
        "ts": a.ts,
        "created_at": a.created_at,
    })
}

/// 发起人本人或管理员以上才能管理这个活动
fn can_manage(a: &Activity, me: &User) -> bool {
    a.creator == me.id || me.role_level.unwrap_or(0) >= 1
}

/// `POST /api/activities`
pub async fn create(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let title = slice_chars(&str_field(&body, "title"), TITLE_MAX);
    if title.is_empty() {
        return Err(ApiError::bad_request("请填活动名称"));
    }

    // 性别限制只认三个固定值，其它一律当成"不限"（与旧版一致，不报错）
    let gender = match body.get("gender").and_then(|v| v.as_str()) {
        Some(g) if GENDERS.contains(&g) => g.to_string(),
        _ => "any".to_string(),
    };
    let my_gender = me.gender.clone().unwrap_or_default();
    // 限性别的活动，发起人自己得符合条件，否则会出现"只限女生"却被男生发起
    if gender != "any" {
        if !my_gender.is_empty() && my_gender != gender {
            return Err(ApiError::bad_request("你自己不符合这个性别限制"));
        }
        if my_gender.is_empty() {
            return Err(ApiError::bad_request(
                "请先在「我的」里填一下性别，再发起限性别的活动",
            ));
        }
    }

    let capacity = parse_capacity(body.get("capacity"));
    // 日期必须真实存在（`2026-02-31` 这种要挡掉），不合法就当没填
    let date = ymd_shape(&raw_str_field(&body, "date"));
    let deadline = ymd_shape(&raw_str_field(&body, "deadline"));
    let time_text = hm_shape(&raw_str_field(&body, "time"));
    let desc = slice_chars(&strip_html_tags(&str_field(&body, "desc")), DESC_MAX);
    let place = slice_chars(&str_field(&body, "place"), PLACE_MAX);

    let uid = me.id;
    let id = mutate_db(&state, |db| {
        let id = db.next_id("activities");
        db.activities.push(Activity {
            id,
            title: title.clone(),
            desc: desc.clone(),
            place: place.clone(),
            date: date.clone(),
            time: time_text.clone(),
            deadline: deadline.clone(),
            capacity,
            gender: gender.clone(),
            creator: uid,
            participants: Vec::new(),
            closed: false,
            ts: time::now_ms(),
            created_at: time::now_str(),
            extra: Default::default(),
        });
        id
    })?;

    log(&state, &me.username, "add_activity", &format!("#{id}"), &title);
    broadcast(&state, "activities");
    Ok(ok_with(json!({ "id": id })).into_response())
}

/// `POST /api/activities/:id/join`
pub async fn join(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    Path(id): Path<String>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let id = parse_id(&id);
    let g = {
        let db = read_db(&state);
        let Some(act) = db.activities.iter().find(|a| a.id == id) else {
            return Err(ApiError::not_found("活动不存在"));
        };
        if act.closed {
            return Err(ApiError::bad_request("这个活动已经结束了"));
        }
        // 已经报过名就直接返回，不重复占名额
        if act.participants.iter().any(|p| p.user_id == me.id) {
            return Ok(ok_with(json!({ "already": true })).into_response());
        }
        if act.gender.is_empty() {
            "any".to_string()
        } else {
            act.gender.clone()
        }
    };
    if g != "any" {
        let my_gender = me.gender.clone().unwrap_or_default();
        if my_gender.is_empty() {
            return Err(ApiError::bad_request(
                "这个活动限性别，请先在「我的」里填一下性别",
            ));
        }
        if my_gender != g {
            return Err(ApiError::forbidden_with_message(if g == "male" {
                "这个活动仅限男生"
            } else {
                "这个活动仅限女生"
            }));
        }
    }

    let note = slice_chars(&str_field(&body, "note"), NOTE_MAX);
    let uid = me.id;
    // 名额判定必须和 push 在同一个写锁里：
    // 在读锁里数完 participants 再另开写锁 push，两个并发请求会同时通过
    // "还没满"的检查，最后一个活动挤进超出名额的人。
    // 返回 `(满了?, 活动标题, 名额, 是否已报过)`，错误的判定交给外层。
    let joined = mutate_db(
        &state,
        |db| -> Result<(bool, String, i64, bool), ApiError> {
            let Some(a) = db.activities.iter_mut().find(|a| a.id == id) else {
                return Err(ApiError::not_found("活动不存在"));
            };
            if a.closed {
                return Err(ApiError::bad_request("这个活动已经结束了"));
            }
            let title = a.title.clone();
            let capacity = a.capacity;
            // 并发下可能是重复提交（两个请求同时通过了上面的检查）
            if a.participants.iter().any(|p| p.user_id == uid) {
                return Ok((false, title, capacity, true));
            }
            if registration_expired(&a.deadline, &time::today_ymd()) {
                return Err(ApiError::bad_request("活动报名已截止"));
            }
            if capacity > 0 && a.participants.len() as i64 >= capacity {
                return Ok((true, title, capacity, false));
            }
            a.participants.push(Participant {
                user_id: uid,
                note: note.clone(),
                at: time::now_str(),
                extra: Default::default(),
            });
            Ok((false, title, capacity, false))
        },
    )?;
    let (full, title, capacity, already) = joined?;
    if already {
        return Ok(ok_with(json!({ "already": true })).into_response());
    }
    if full {
        return Err(ApiError::bad_request(format!("名额满了（{capacity} 人）")));
    }

    log(&state, &me.username, "join_activity", &format!("#{id}"), &title);
    broadcast(&state, "activities");
    Ok(ok().into_response())
}

/// `POST /api/activities/:id/leave`
pub async fn leave(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = parse_id(&id);
    let exists = {
        let db = read_db(&state);
        db.activities.iter().any(|a| a.id == id)
    };
    if !exists {
        return Err(ApiError::not_found("活动不存在"));
    }
    let uid = me.id;
    mutate_db(&state, |db| {
        if let Some(a) = db.activities.iter_mut().find(|a| a.id == id) {
            a.participants.retain(|p| p.user_id != uid);
        }
    })?;
    broadcast(&state, "activities");
    Ok(ok().into_response())
}

/// `POST /api/activities/:id/kick`
pub async fn kick(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    Path(id): Path<String>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let id = parse_id(&id);
    let found = {
        let db = read_db(&state);
        db.activities.iter().find(|a| a.id == id).cloned()
    };
    let Some(act) = found else {
        return Err(ApiError::not_found("活动不存在"));
    };
    if !can_manage(&act, &me) {
        return Err(ApiError::forbidden_with_message("只有发起人或管理员能操作"));
    }
    // 传了 userId 就踢掉他；没传（解析不出）就谁都不动
    let target = i64_field(&body, "userId");
    if let Some(target) = target {
        mutate_db(&state, |db| {
            if let Some(a) = db.activities.iter_mut().find(|a| a.id == id) {
                a.participants.retain(|p| p.user_id != target);
            }
        })?;
    }
    log(
        &state,
        &me.username,
        "kick_activity",
        &format!("#{id}"),
        &target.map(|t| t.to_string()).unwrap_or_default(),
    );
    broadcast(&state, "activities");
    Ok(ok().into_response())
}

/// `POST /api/activities/:id/close`
pub async fn close(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = parse_id(&id);
    let found = {
        let db = read_db(&state);
        db.activities.iter().find(|a| a.id == id).cloned()
    };
    let Some(act) = found else {
        return Err(ApiError::not_found("活动不存在"));
    };
    if !can_manage(&act, &me) {
        return Err(ApiError::forbidden_with_message("只有发起人或管理员能操作"));
    }
    // 在写锁内切换，避免并发操作都从同一个旧状态计算结果。
    let closed = try_mutate_db(&state, |db| -> ApiResult<bool> {
        let Some(a) = db.activities.iter_mut().find(|a| a.id == id) else {
            return Err(ApiError::not_found("活动不存在"));
        };
        a.closed = !a.closed;
        Ok(a.closed)
    })??;
    broadcast(&state, "activities");
    Ok(ok_with(json!({ "closed": closed })).into_response())
}

/// `DELETE /api/activities/:id`
pub async fn remove(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = parse_id(&id);
    let found = {
        let db = read_db(&state);
        db.activities.iter().find(|a| a.id == id).cloned()
    };
    let Some(act) = found else {
        return Err(ApiError::not_found("活动不存在"));
    };
    if !can_manage(&act, &me) {
        return Err(ApiError::forbidden_with_message("只有发起人或管理员能删除"));
    }
    mutate_db(&state, |db| {
        db.activities.retain(|a| a.id != id);
    })?;
    log(&state, &me.username, "del_activity", &format!("#{id}"), &act.title);
    broadcast(&state, "activities");
    Ok(ok().into_response())
}

// ---------------------------------------------------------------- 辅助

/// 解析路径里的 id（解析不出来当"不存在"处理 —— 旧版 Number('x') 得到 NaN，查不到就 404）
fn parse_id(raw: &str) -> i64 {
    raw.trim().parse::<i64>().unwrap_or(-1)
}

/// 截断到指定字符数
fn slice_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// 名额：0 表示不限；非法或负数按 0 处理，上限 200
///
/// 旧版用的是 `parseInt`，字符串只取开头那段数字（"12人" → 12），这里照抄。
fn parse_capacity(raw: Option<&Value>) -> i64 {
    let n = match raw {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => leading_int(s),
        _ => None,
    };
    match n {
        Some(v) if v.is_finite() && v > 0.0 => (v.trunc() as i64).min(CAPACITY_MAX),
        _ => 0,
    }
}

/// `parseInt` 语义：取字符串开头的整数，取不到返回 `None`
fn leading_int(s: &str) -> Option<f64> {
    let t = s.trim();
    let mut end = 0;
    let bytes = t.as_bytes();
    if end < bytes.len() && (bytes[end] == b'-' || bytes[end] == b'+') {
        end += 1;
    }
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    if end == 0 || (end == 1 && !bytes[0].is_ascii_digit()) {
        return None;
    }
    t[..end].parse::<f64>().ok()
}

/// 是否是一个**真实存在**的 `YYYY-MM-DD` 日期
///
/// 以前只查形状，`2026-02-30` / `2026-13-01` 都能当活动日期存下来，
/// 报名截止和"已结束"的判断随之全错。
fn is_ymd_shape(s: &str) -> bool {
    time::parse_ymd(s).is_some()
}

/// 日期形状不对就当没填（前端传错格式不该让整个活动建不出来）
fn ymd_shape(s: &str) -> String {
    if is_ymd_shape(s) {
        s.to_string()
    } else {
        String::new()
    }
}

/// 截止日当天仍可报名；旧库中无效的日期沿用未填写的语义。
fn registration_expired(deadline: &str, today: &str) -> bool {
    is_ymd_shape(deadline) && deadline < today
}

/// 是否为有效的 `H:MM` / `HH:MM` 时间
fn is_hm(s: &str) -> bool {
    let Some((h, m)) = s.split_once(':') else {
        return false;
    };
    (1..=2).contains(&h.len())
        && m.len() == 2
        && h.bytes().all(|c| c.is_ascii_digit())
        && m.bytes().all(|c| c.is_ascii_digit())
        && h.parse::<u8>().is_ok_and(|n| n < 24)
        && m.parse::<u8>().is_ok_and(|n| n < 60)
}

/// 时间形状不对就当没填
fn hm_shape(s: &str) -> String {
    if is_hm(s) {
        s.to_string()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_shape_is_checked() {
        assert!(is_ymd_shape("2026-09-25"));
        assert!(!is_ymd_shape("2026-9-25"));
        assert!(!is_ymd_shape("2026/09/25"));
        assert!(!is_ymd_shape(""));
    }

    #[test]
    fn registration_includes_deadline_day() {
        let today = "2026-03-01";
        assert!(registration_expired("2026-02-28", today));
        assert!(!registration_expired(today, today));
        assert!(!registration_expired("2026-03-02", today));
        assert!(!registration_expired("2026-02-30", today));
        assert!(!registration_expired("", today));
    }

    #[test]
    fn time_shape_is_checked() {
        assert!(is_hm("08:30"));
        assert!(is_hm("8:30"));
        assert!(is_hm("23:59"));
        assert!(!is_hm("24:00"));
        assert!(!is_hm("8:60"));
        assert!(!is_hm("8:3"));
        assert!(!is_hm(""));
    }

    #[test]
    fn titles_are_truncated() {
        let long = "标".repeat(60);
        assert_eq!(slice_chars(&long, TITLE_MAX).chars().count(), TITLE_MAX);
    }

    #[test]
    fn capacity_rules() {
        assert_eq!(parse_capacity(None), 0);
        assert_eq!(parse_capacity(Some(&json!("abc"))), 0);
        assert_eq!(parse_capacity(Some(&json!(-3))), 0);
        assert_eq!(parse_capacity(Some(&json!(0))), 0);
        assert_eq!(parse_capacity(Some(&json!(12))), 12);
        assert_eq!(parse_capacity(Some(&json!(999))), CAPACITY_MAX);
    }
}
