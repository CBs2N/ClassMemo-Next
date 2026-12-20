//! 备忘录与作业相关路由。
//!
//! 契约见 `docs/api-contract.md` §3.2（备忘录与作业）、§3.24（覆盖显示）
//! 与 §7.1（统计口径）。
//!
//! 读接口一律返回**裸对象**（没有 `ok` 包装），写接口返回 `{ok:true, ...}` ——
//! 前端是照着这个约定写的，改形状会直接让页面挂掉。

use std::collections::{BTreeMap, HashMap};

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use memo_core::domain::{self, TermInfo};
use memo_core::model::{Memo, MemoHistory};
use memo_core::positions::SUBJECTS;
use memo_core::sanitize;
use memo_core::time;
use serde_json::{json, Value};

use crate::auth::{RequireLevel, RequireUser};
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::state::SharedState;

/// `GET /api/today`
pub async fn today(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Response> {
    let (date, is_today) = {
        let db = read_db(&state);
        let eff = domain::effective_date(&db.settings, chrono::Local::now());
        (eff.date, eff.is_today)
    };
    Ok(etag_json(&headers, json!({ "date": date, "isToday": is_today })))
}

/// `GET /api/sync` —— 全局游标（与 `/api/today` 同级鉴权：登录即可）
pub async fn sync(State(state): State<SharedState>) -> ApiResult<Response> {
    Ok(Json(json!({ "revision": revision_of(&state) })).into_response())
}

/// `GET /api/memo`
///
/// `memos` 是 12 科全覆盖的 map（空科 content 为空串）——
/// 前端按 `subjects` 列表遍历，直接少一个键就会渲染出空洞。
pub async fn get_memo(
    State(state): State<SharedState>,
    Query(params): Query<HashMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Response> {
    let requested = params.get("date").map(|s| s.trim().to_string()).unwrap_or_default();
    let body = {
        let db = read_db(&state);
        let eff = domain::effective_date(&db.settings, chrono::Local::now());
        let date = if requested.is_empty() { eff.date.clone() } else { requested };
        let today = time::today_ymd();
        let yesterday = domain::shift_days(&today, -1);
        json!({
            "date": date,
            "isToday": date == today,
            "isYesterday": date == yesterday,
            "memos": domain::memo_map(&db, &date),
            "subjects": SUBJECTS,
            "term": term_json(&domain::term_info(&db.settings, &today)),
            "overrideActive": eff.override_active.unwrap_or(false),
            "overrideDate": eff.override_date.clone().unwrap_or_default(),
            "overrideFrom": eff.override_from.clone().unwrap_or_default(),
            "overrideTo": eff.override_to.clone().unwrap_or_default(),
            "revision": db.revision,
        })
    };
    Ok(etag_json(&headers, body))
}

/// 根据非空正文行匹配新旧作业。同文重复项按出现次序一一对应，不能复制一个勾。
fn remap_progress(
    records: &mut [memo_core::model::HomeworkDone],
    date: &str,
    subject: &str,
    old: &str,
    new: &str,
) {
    if old == new {
        return;
    }
    let before = sanitize::html_to_text(old);
    let after = sanitize::html_to_text(new);
    let mut positions: HashMap<&str, std::collections::VecDeque<usize>> = HashMap::new();
    let mut count = 0;
    for line in after.lines().map(str::trim).filter(|s| !s.is_empty()) {
        positions.entry(line).or_default().push_back(count);
        count += 1;
    }
    let mapping: Vec<_> = before
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| positions.get_mut(s)?.pop_front())
        .collect();
    for rec in records.iter_mut().filter(|r| r.date == date) {
        let Some(progress) = rec.subjects.get_mut(subject) else {
            continue;
        };
        let marked = progress.items.as_deref().unwrap_or_default();
        let mut items: Vec<i64> = if marked.is_empty() && progress.done == Some(true) {
            // 早期客户端只存整科完成，按旧作业行展开后再映射。
            mapping.iter().flatten().map(|&n| n as i64).collect()
        } else {
            marked
                .iter()
                .filter_map(|&i| mapping.get(i as usize).copied().flatten())
                .map(|n| n as i64)
                .collect()
        };
        items.sort_unstable();
        items.dedup();
        if items.is_empty() {
            rec.subjects.remove(subject);
        } else {
            progress.done = Some(items.len() == count);
            progress.items = Some(items);
        }
    }
}

/// `POST /api/memo`
pub async fn save_memo(
    State(state): State<SharedState>,
    RequireLevel::<1>(user): RequireLevel<1>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let date = str_field(&body, "date");
    let subject = str_field(&body, "subject");
    if date.is_empty() || subject.is_empty() {
        return Err(ApiError::bad_request("缺少日期或学科"));
    }
    if !is_ymd(&date) {
        return Err(ApiError::bad_request("日期格式错误"));
    }
    if !SUBJECTS.contains(&subject.as_str()) {
        return Err(ApiError::bad_request("学科无效"));
    }
    let content = body.get("content").and_then(|v| v.as_str()).unwrap_or("");
    let clean = domain::prepare_memo_content(content);
    let editor = display_name(&user);
    let now = time::now_str();
    // 旧客户端不带 rev → 不校验；带了就在写锁里比对，避免并发绕过
    let client_rev = i64_field(&body, "rev");

    // 旧内容（进历史 + 日志对比）必须在写锁外取，别把读锁带进 mutate
    let old = {
        let db = read_db(&state);
        domain::find_memo(&db, &date, &subject)
            .map(|m| (m.content.clone(), m.last_editor.clone(), m.last_edit_time.clone()))
    };
    let detail = memo_diff_detail(old.as_ref().map(|o| o.0.as_str()).unwrap_or(""), &clean);

    let saved = try_mutate_db(&state, |db| -> Result<i64, ApiError> {
        // 先定位再改：next_id 要可变借用整个 db，不能和 iter_mut 同时持有
        let pos = db
            .memos
            .iter()
            .position(|m| m.date == date && m.subject == subject);
        let current_rev = pos.map(|i| db.memos[i].rev).unwrap_or(0);
        if let Some(given) = client_rev {
            if given != current_rev {
                return Err(ApiError::conflict_rev(
                    "其他设备已更新了这条作业，请刷新后重试",
                    current_rev,
                    db.revision,
                ));
            }
        }
        match pos {
            Some(i) => {
                let m = &mut db.memos[i];
                remap_progress(&mut db.homework_done, &date, &subject, &m.content, &clean);
                // 内容变了才记历史（最多 10 版，最新在前），否则撤销里全是重复版本
                if m.content != clean {
                    let mut history = m.history.take().unwrap_or_default();
                    history.insert(
                        0,
                        MemoHistory {
                            content: m.content.clone(),
                            editor: m.last_editor.clone(),
                            time: m.last_edit_time.clone(),
                        },
                    );
                    history.truncate(10);
                    m.history = Some(history);
                }
                m.content = clean.clone();
                m.last_editor = editor.clone();
                m.last_edit_time = now.clone();
                m.rev = current_rev + 1;
                Ok(m.rev)
            }
            None => {
                remap_progress(&mut db.homework_done, &date, &subject, "", &clean);
                let id = db.next_id("memos");
                db.memos.push(Memo {
                    id,
                    date: date.clone(),
                    subject: subject.clone(),
                    content: clean.clone(),
                    last_editor: editor.clone(),
                    last_edit_time: now.clone(),
                    attachments: None,
                    history: None,
                    rev: 1,
                    extra: Default::default(),
                });
                Ok(1)
            }
        }
    })?;
    let new_rev = saved?;

    // action 必须是 edit_memo、target 必须是 "日期/学科"：
    // 统计页的"编辑次数"就是按这两个字段数的（见本文件 stats）
    log(
        &state,
        &user.username,
        "edit_memo",
        &format!("{date}/{subject}"),
        &detail,
    );
    broadcast_with(
        &state,
        "memo-update",
        json!({ "date": date, "subject": subject, "by": user.username }),
    );
    Ok(ok_with(json!({ "rev": new_rev, "revision": revision_of(&state) })).into_response())
}

/// `GET /api/memo-dates`
pub async fn memo_dates(State(state): State<SharedState>) -> ApiResult<Response> {
    let dates = {
        let db = read_db(&state);
        let mut dates: Vec<String> = db.memos.iter().map(|m| m.date.clone()).collect();
        dates.sort();
        dates.dedup();
        dates.reverse();
        dates
    };
    Ok(Json(json!({ "dates": dates })).into_response())
}

/// `GET /api/memo-history`
pub async fn history(
    State(state): State<SharedState>,
    RequireLevel::<1>(_): RequireLevel<1>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let date = params.get("date").map(|s| s.trim().to_string()).unwrap_or_default();
    let subject = params.get("subject").map(|s| s.trim().to_string()).unwrap_or_default();
    if date.is_empty() || !SUBJECTS.contains(&subject.as_str()) {
        return Err(ApiError::bad_request("参数错误"));
    }
    let history = {
        let db = read_db(&state);
        domain::find_memo(&db, &date, &subject)
            .and_then(|m| m.history.clone())
            .unwrap_or_default()
    };
    Ok(Json(json!({ "history": history })).into_response())
}

/// `POST /api/memo-history/restore`
pub async fn restore_history(
    State(state): State<SharedState>,
    RequireLevel::<1>(user): RequireLevel<1>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let date = str_field(&body, "date");
    let subject = str_field(&body, "subject");
    if !is_ymd(&date) || !SUBJECTS.contains(&subject.as_str()) {
        return Err(ApiError::bad_request("参数错误"));
    }
    let Some(index) = i64_field(&body, "index").filter(|i| *i >= 0) else {
        return Err(ApiError::bad_request("历史版本不存在"));
    };
    let client_rev = i64_field(&body, "rev");
    let editor = display_name(&user);
    let now = time::now_str();

    // 历史条目选择、乐观锁检查与恢复必须在一个事务里，不能在写锁外拿旧快照。
    let (item, new_rev) = try_mutate_db(&state, |db| -> ApiResult<(MemoHistory, i64)> {
        let Some(m) = db
            .memos
            .iter_mut()
            .find(|m| m.date == date && m.subject == subject)
        else {
            return Err(ApiError::bad_request("历史版本不存在"));
        };
        if client_rev.is_some_and(|given| given != m.rev) {
            return Err(ApiError::conflict_rev(
                "其他设备已更新了这条作业，请刷新后重试",
                m.rev,
                db.revision,
            ));
        }
        let Some(item) = m
            .history
            .as_ref()
            .and_then(|history| history.get(index as usize))
            .cloned()
        else {
            return Err(ApiError::bad_request("历史版本不存在"));
        };
        let clean = domain::prepare_memo_content(&item.content);
        remap_progress(&mut db.homework_done, &date, &subject, &m.content, &clean);
        if m.content != clean {
            let mut history = m.history.take().unwrap_or_default();
            history.insert(
                0,
                MemoHistory {
                    content: m.content.clone(),
                    editor: m.last_editor.clone(),
                    time: m.last_edit_time.clone(),
                },
            );
            history.truncate(10);
            m.history = Some(history);
        }
        m.content = clean;
        m.last_editor = editor.clone();
        m.last_edit_time = now.clone();
        m.rev += 1;
        Ok((item, m.rev))
    })??;

    log(
        &state,
        &user.username,
        "restore_memo",
        &format!("{date}/{subject}"),
        &format!("恢复至 {}", item.time),
    );
    broadcast_with(
        &state,
        "memo-update",
        json!({ "date": date, "subject": subject, "by": user.username }),
    );
    // 原文保持兼容；新增 rev/revision 让新客户端能继续编辑。
    Ok(ok_with(json!({
        "content": item.content,
        "rev": new_rev,
        "revision": revision_of(&state),
    }))
    .into_response())
}

/// `GET /api/homework-done`
pub async fn homework_done(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let date = params.get("date").map(|s| s.trim().to_string()).unwrap_or_default();
    let date = date.chars().take(10).collect::<String>();
    if !is_ymd(&date) {
        return Err(ApiError::bad_request("日期格式应为 2026-09-25"));
    }
    let (subjects, long) = {
        let db = read_db(&state);
        let subjects = db
            .homework_done
            .iter()
            .find(|r| r.user_id == user.id && r.date == date)
            .map(|r| r.subjects.clone())
            .unwrap_or_default();
        // 长作业没有「每天一份」的概念：用户只要勾过一次，就应一直完成到取消。
        // 历史版本把它写在勾选当天的记录里，这里按账号聚合成全局视图，
        // 不迁移旧数据也能让之前勾过的记录立即跨天生效。
        let long = long_done_map(&db, user.id);
        (subjects, long)
    };
    Ok(Json(json!({ "date": date, "subjects": subjects, "long": long })).into_response())
}

/// 某个用户所有日期的长作业完成态并集。
///
/// 取消完成时 `set_homework_done` 会删除该用户所有日期里的同一个 id，
/// 因此这里只需收集值为真的条目，不会出现「旧记录把取消状态盖回去」。
fn long_done_map(db: &memo_core::model::Db, user_id: i64) -> BTreeMap<String, i64> {
    let mut out = BTreeMap::new();
    for rec in db.homework_done.iter().filter(|r| r.user_id == user_id) {
        for (id, flag) in &rec.long {
            if *flag > 0 {
                out.insert(id.clone(), 1);
            }
        }
    }
    out
}

/// `POST /api/homework-done`
///
/// 打勾记录归属登录用户本人 —— 接口不接受 userId 参数，
/// 否则谁都能改别人的进度。
pub async fn set_homework_done(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let date = str_field(&body, "date");
    let date = date.chars().take(10).collect::<String>();
    if !is_ymd(&date) {
        return Err(ApiError::bad_request("日期格式应为 2026-09-25"));
    }
    let subject = raw_field(&body, "subject");
    let long_id = raw_field(&body, "longId");
    let has_subject = subject.as_ref().map(|s| !s.is_empty()).unwrap_or(false);
    let has_long = long_id.as_ref().map(|s| !s.is_empty()).unwrap_or(false);
    if !has_subject && !has_long {
        return Err(ApiError::bad_request("没有要修改的内容"));
    }
    if subject.as_ref().map(|s| s.chars().count() > 20).unwrap_or(false) {
        return Err(ApiError::bad_request("学科名过长"));
    }

    let done = bool_field(&body, "done");
    // items 只认数组；逐项序号限定 0~499、最多 200 条
    let items = body
        .get("items")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_i64().or_else(|| v.as_str()?.trim().parse().ok()))
                .filter(|n| (0..500).contains(n))
                .take(200)
                .collect::<Vec<i64>>()
        });
    let now = time::now_str();
    let uid = user.id;

    let (subjects, long) = mutate_db(&state, |db| {
        let idx = db
            .homework_done
            .iter()
            .position(|r| r.user_id == uid && r.date == date);
        let idx = match idx {
            Some(i) => i,
            None => {
                let id = db.next_id("homeworkDone");
                db.homework_done.push(memo_core::model::HomeworkDone {
                    id,
                    user_id: uid,
                    date: date.clone(),
                    subjects: BTreeMap::new(),
                    long: BTreeMap::new(),
                    updated_at: now.clone(),
                    extra: Default::default(),
                });
                db.homework_done.len() - 1
            }
        };
        let rec = &mut db.homework_done[idx];

        if let Some(subject) = subject.as_ref().filter(|s| !s.is_empty()) {
            let mut cur = rec.subjects.get(subject).cloned().unwrap_or_default();
            if let Some(d) = done {
                cur.done = Some(d);
            }
            if let Some(items) = items.clone() {
                cur.items = Some(items);
            }
            // 既没整科打勾、也没有逐项记录 → 把这一科删掉，别在库里留一堆空壳
            let has_done = cur.done == Some(true);
            let has_items = cur.items.as_ref().map(|v| !v.is_empty()).unwrap_or(false);
            if has_done || has_items {
                rec.subjects.insert(subject.clone(), cur);
            } else {
                rec.subjects.remove(subject);
            }
        }
        if let Some(long_id) = long_id.as_ref().filter(|s| !s.is_empty()) {
            if done == Some(true) {
                // 完成态是全账号唯一的：先清掉其它日期的旧副本，再写到当前记录，
                // 避免同一 id 在多个日期里各存一份、以后取消时漏删。
                for other in db
                    .homework_done
                    .iter_mut()
                    .filter(|r| r.user_id == uid)
                {
                    other.long.remove(long_id);
                }
                db.homework_done[idx].long.insert(long_id.clone(), 1);
            } else {
                // 取消必须跨所有日期删除：否则前一天记录里的 true 会在聚合视图里复活。
                for other in db
                    .homework_done
                    .iter_mut()
                    .filter(|r| r.user_id == uid)
                {
                    other.long.remove(long_id);
                }
            }
        }
        db.homework_done[idx].updated_at = now.clone();
        let subjects = db.homework_done[idx].subjects.clone();
        let long = long_done_map(db, uid);
        (subjects, long)
    })?;

    // 打勾状态是**按账号**存的，所以只通知这个人的其它设备（手机/电脑同时开着要一致），
    // 不广播给全班 —— 别人的勾选跟你没关系。
    state.ws.send_to(
        uid,
        &json!({
            "type": "homework-done",
            "date": date,
            "by": user.username,
            "revision": revision_of(&state),
        }),
    );

    Ok(ok_with(json!({ "date": date, "subjects": subjects, "long": long })).into_response())
}

/// `GET /api/long-homeworks`
pub async fn long_homeworks(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Response> {
    let today = time::today_ymd();
    let list = {
        let db = read_db(&state);
        let mut list = db
            .settings
            .long_homeworks
            .clone()
            .unwrap_or_default()
            .into_iter()
            .filter(|h| h.due >= today)
            .collect::<Vec<_>>();
        list.sort_by(|a, b| a.due.cmp(&b.due));
        list
    };
    Ok(etag_json(&headers, json!({ "longHomeworks": list })))
}

// 与列表过滤一致：截止日当天仍可见，按实际日历日而非备忘录默认日判断。
fn validate_due(due: &str, today: &str) -> ApiResult<()> {
    if !is_ymd(due) || chrono::NaiveDate::parse_from_str(due, "%Y-%m-%d").is_err() {
        return Err(ApiError::bad_request("截止日期格式错误"));
    }
    if due < today {
        return Err(ApiError::bad_request("截止日期不能早于今天"));
    }
    Ok(())
}

#[cfg(test)]
mod progress_tests {
    use super::*;

    fn progress(old: &str, new: &str, items: &[i64]) -> Option<memo_core::model::SubjectProgress> {
        let mut row = memo_core::model::HomeworkDone {
            id: 1,
            user_id: 1,
            date: "2026-12-16".into(),
            subjects: BTreeMap::new(),
            long: BTreeMap::new(),
            updated_at: String::new(),
            extra: Default::default(),
        };
        let p = row.subjects.entry("数学".into()).or_default();
        p.done = Some(true);
        p.items = Some(items.to_vec());
        remap_progress(std::slice::from_mut(&mut row), "2026-12-16", "数学", old, new);
        row.subjects.remove("数学")
    }

    #[test]
    fn edits_preserve_only_matching_lines() {
        let p = progress("<div>甲</div><div>乙</div>", "<div>丙</div><div>甲</div>", &[0, 1]).unwrap();
        assert_eq!(p.items, Some(vec![1]));
        assert_eq!(p.done, Some(false));
        assert!(progress("甲", "乙", &[0]).is_none());
        assert!(progress("甲", "", &[0]).is_none());
    }

    #[test]
    fn duplicates_match_once_and_legacy_marks_follow_old_lines() {
        let p = progress("甲\n甲", "甲\n乙\n甲\n甲", &[1, 1]).unwrap();
        assert_eq!(p.items, Some(vec![2]));
        let p = progress("甲\n乙", "乙", &[]).unwrap();
        assert_eq!(p.items, Some(vec![0]));
        assert_eq!(p.done, Some(true));
    }

    #[test]
    fn due_includes_today() {
        assert!(validate_due("2026-12-16", "2026-12-16").is_ok());
        assert!(validate_due("2026-12-15", "2026-12-16").is_err());
        assert!(validate_due("2027-02-29", "2026-12-16").is_err());
    }
}

/// `POST /api/long-homeworks`
pub async fn add_long_homework(
    State(state): State<SharedState>,
    RequireLevel::<1>(user): RequireLevel<1>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let subject = str_field(&body, "subject");
    if !SUBJECTS.contains(&subject.as_str()) {
        return Err(ApiError::bad_request("学科无效"));
    }
    let due = str_field(&body, "due");
    validate_due(&due, &time::today_ymd())?;
    let content = body
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .chars()
        .take(500)
        .collect::<String>();
    if content.is_empty() {
        return Err(ApiError::bad_request("作业内容不能为空"));
    }

    let hw = memo_core::model::LongHomework {
        id: time::now_ms(),
        subject: subject.clone(),
        content: content.clone(),
        due: due.clone(),
        created_by: display_name(&user),
        created_at: time::now_str(),
        extra: Default::default(),
    };
    mutate_db(&state, |db| {
        db.settings
            .long_homeworks
            .get_or_insert_with(Vec::new)
            .push(hw.clone());
    })?;
    log(
        &state,
        &user.username,
        "add_long_hw",
        &format!("{subject} → {due}"),
        &content.chars().take(50).collect::<String>(),
    );
    broadcast(&state, "longhw");
    Ok(ok_with(json!({ "longHomework": hw })).into_response())
}

/// `PATCH /api/long-homeworks/:id`
///
/// 只更新请求中给出的字段，保持 id、创建信息及未知扩展字段不变。
pub async fn update_long_homework(
    State(state): State<SharedState>,
    RequireLevel::<1>(user): RequireLevel<1>,
    Path(id): Path<String>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let id = id
        .trim()
        .parse::<i64>()
        .map_err(|_| ApiError::bad_request("长作业 ID 无效"))?;
    let subject = body.get("subject").map(|_| str_field(&body, "subject"));
    if subject
        .as_ref()
        .is_some_and(|s| !SUBJECTS.contains(&s.as_str()))
    {
        return Err(ApiError::bad_request("学科无效"));
    }
    let due = body.get("due").map(|_| str_field(&body, "due"));
    if let Some(d) = &due {
        validate_due(d, &time::today_ymd())?;
    }
    let content = body.get("content").map(|_| {
        body.get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .chars()
            .take(500)
            .collect::<String>()
    });
    if content.as_ref().is_some_and(String::is_empty) {
        return Err(ApiError::bad_request("作业内容不能为空"));
    }
    if subject.is_none() && due.is_none() && content.is_none() {
        return Err(ApiError::bad_request("没有要修改的内容"));
    }

    let updated = mutate_db(&state, |db| {
        db.settings
            .long_homeworks
            .as_mut()
            .and_then(|list| list.iter_mut().find(|h| h.id == id))
            .map(|hw| {
                if let Some(subject) = subject {
                    hw.subject = subject;
                }
                if let Some(due) = due {
                    hw.due = due;
                }
                if let Some(content) = content {
                    hw.content = content;
                }
                hw.clone()
            })
    })?;
    let Some(hw) = updated else {
        return Err(ApiError::not_found("长作业不存在"));
    };
    log(
        &state,
        &user.username,
        "edit_long_hw",
        &format!("#{id}"),
        &format!("{} → {}", hw.subject, hw.due),
    );
    broadcast(&state, "longhw");
    Ok(ok_with(json!({ "longHomework": hw })).into_response())
}

/// `DELETE /api/long-homeworks/:id`
pub async fn delete_long_homework(
    State(state): State<SharedState>,
    RequireLevel::<1>(user): RequireLevel<1>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = id.trim().parse::<i64>().unwrap_or(i64::MIN);
    mutate_db(&state, |db| {
        if let Some(list) = db.settings.long_homeworks.as_mut() {
            list.retain(|h| h.id != id);
        }
    })?;
    log(&state, &user.username, "del_long_hw", &format!("#{id}"), "");
    broadcast(&state, "longhw");
    Ok(ok().into_response())
}

/// `GET /api/stats`
///
/// `days` 是三态：`-1` 所有、`0` 本学期、`>0` 最近 N 天。
/// 区间由 `compute_stats_range` 算，"所有"的起点还要看库里最早的一条记录。
pub async fn stats(
    State(state): State<SharedState>,
    Query(params): Query<HashMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Response> {
    let raw_days = params.get("days").and_then(|s| parse_int(s));
    let today = time::today_ymd();
    let body = {
        let db = read_db(&state);
        let term_start = db.settings.term_start.clone();
        let mut range = domain::compute_stats_range(raw_days, &today, term_start.as_deref());
        if raw_days == Some(-1) {
            // 领域层的 compute_stats_range 拿不到库，"所有"的起点得自己补；
            // 起点被换掉后 span_days 必须跟着重算，否则前端会显示错的"共 N 天"
            range.from = domain::earliest_recorded_date(&db).unwrap_or_else(|| today.clone());
            range.span_days = domain::span_days(&range.from, &today);
        }

        let mut acc: BTreeMap<&str, StatAcc> = SUBJECTS.iter().map(|s| (*s, StatAcc::default())).collect();
        for m in db.memos.iter() {
            if m.date < range.from || m.date > today {
                continue;
            }
            let Some(row) = acc.get_mut(m.subject.as_str()) else {
                continue;
            };
            let text = sanitize::html_to_text(&m.content);
            let lines = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).count();
            if lines == 0 && text.trim().is_empty() {
                continue; // 空内容不算"有作业的一天"
            }
            row.days += 1;
            row.items += domain::count_items(&text);
            row.chars += text.chars().filter(|c| !c.is_whitespace()).count() as i64;
            // 最近一次编辑必须比时间戳，不能比字符串（"9/9" > "9/11" 会得出错误结论）
            if let Some(ts) = time::parse_local_time(&m.last_edit_time)
                .map(time::local_naive_to_ms)
            {
                if row.last_ts.map(|cur| ts > cur).unwrap_or(true) {
                    row.last_ts = Some(ts);
                    row.last_time = m.last_edit_time.clone();
                    row.last_editor = m.last_editor.clone();
                }
            }
        }

        // 编辑次数来自操作日志：action=edit_memo、target="日期/学科"
        for l in db.audit_log.iter().rev().take(5000) {
            if l.action != "edit_memo" {
                continue;
            }
            let mut parts = l.target.split('/');
            let date = parts.next().unwrap_or("");
            let subject = parts.next().unwrap_or("");
            let Some(row) = acc.get_mut(subject) else {
                continue;
            };
            if date < range.from.as_str() || date > today.as_str() {
                continue;
            }
            row.edits += 1;
        }

        let stats: Vec<Value> = SUBJECTS
            .iter()
            .map(|s| {
                let row = &acc[*s];
                json!({
                    "subject": s,
                    "days": row.days,
                    "items": row.items,
                    "chars": row.chars,
                    "edits": row.edits,
                    "lastEditor": row.last_editor,
                    "lastTime": row.last_time,
                })
            })
            .collect();
        json!({
            "range": { "days": range.days, "from": range.from, "to": range.to },
            "stats": stats,
        })
    };
    Ok(etag_json(&headers, body))
}

/// `GET /api/greeting`
///
/// 节日祝福：先查固定节日表，再查"假期/调休"里当天的放假条目。
/// 长假（国庆、中秋）不在固定表里，靠假期数据撑住整段假期。
pub async fn greeting(State(state): State<SharedState>) -> ApiResult<Response> {
    let today = time::today_ymd();
    let text = match festival_fixed(&today[5..]) {
        Some(t) => Some(t.to_string()),
        None => holiday_greeting(&state, &today),
    };
    Ok(Json(json!({ "text": text, "date": today })).into_response())
}

/// `GET /api/override`
pub async fn get_override(
    State(state): State<SharedState>,
    RequireLevel::<1>(_): RequireLevel<1>,
) -> ApiResult<Response> {
    let today = time::today_ymd();
    let (from, to, memo_date) = {
        let db = read_db(&state);
        let s = &db.settings;
        (
            s.str_of("overrideFrom")
                .or_else(|| s.str_of("overrideOn"))
                .unwrap_or("")
                .to_string(),
            s.str_of("overrideTo")
                .or_else(|| s.str_of("overrideOn"))
                .unwrap_or("")
                .to_string(),
            s.str_of("overrideMemoDate").unwrap_or("").to_string(),
        )
    };
    let active = !from.is_empty() && !to.is_empty() && today >= from && today <= to;
    let days = if from.is_empty() || to.is_empty() {
        0
    } else {
        time::diff_days(&to, &from).unwrap_or(0) + 1
    };
    Ok(Json(json!({
        "active": active,
        "from": if active { from.clone() } else { String::new() },
        "to": if active { to.clone() } else { String::new() },
        "days": if active { days } else { 0 },
        "overrideOn": if active { from } else { String::new() },
        "overrideMemoDate": if active { memo_date } else { String::new() },
        "today": today,
    }))
    .into_response())
}

/// `PUT /api/override`
///
/// `date` 是"要显示哪一天的作业"，`from`/`to` 是覆盖生效的日期区间。
/// 三者都不是同一样东西，传错就会出现"设了但不生效"。
pub async fn set_override(
    State(state): State<SharedState>,
    RequireLevel::<1>(user): RequireLevel<1>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let today = time::today_ymd();
    let date = body.get("date").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if date.is_empty() {
        // 空 = 清除覆盖
        mutate_db(&state, |db| {
            db.settings.set_str("overrideOn", None);
            db.settings.set_str("overrideFrom", None);
            db.settings.set_str("overrideTo", None);
            db.settings.set_str("overrideMemoDate", None);
        })?;
        log(&state, &user.username, "override_memo", "clear", "取消默认显示");
        broadcast(&state, "memo-override");
        return Ok(Json(json!({ "ok": true, "active": false })).into_response());
    }
    if !is_ymd(&date) {
        return Err(ApiError::bad_request("日期格式错误"));
    }

    let from = body
        .get("from")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| is_ymd(s))
        .unwrap_or_else(|| today.clone());
    let to = match body
        .get("to")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| is_ymd(s))
    {
        Some(t) => t,
        // 没给结束日 → 按"含今天共 N 天"算
        None => {
            let days = f64_field(&body, "days").map(|d| d as i64).unwrap_or(1);
            let days = days.clamp(1, 60);
            domain::shift_days(&from, days - 1)
        }
    };
    if to < from {
        return Err(ApiError::bad_request("结束日期不能早于开始日期"));
    }
    let span = time::diff_days(&to, &from).unwrap_or(0) + 1;
    if span > 60 {
        return Err(ApiError::bad_request("一次最多设置 60 天"));
    }

    mutate_db(&state, |db| {
        db.settings.set_str("overrideOn", None);
        db.settings.set_str("overrideFrom", Some(from.clone()));
        db.settings.set_str("overrideTo", Some(to.clone()));
        db.settings.set_str("overrideMemoDate", Some(date.clone()));
    })?;
    log(
        &state,
        &user.username,
        "override_memo",
        &date,
        &format!("默认显示（{from} ~ {to}，共 {span} 天）"),
    );
    broadcast(&state, "memo-override");
    Ok(ok_with(json!({
        "active": true,
        "from": from,
        "to": to,
        "days": span,
        "overrideMemoDate": date,
        "today": today,
    }))
    .into_response())
}

// ---------------------------------------------------------------- 辅助

/// 一个学科的统计累加器
#[derive(Default)]
struct StatAcc {
    days: i64,
    items: i64,
    chars: i64,
    edits: i64,
    last_editor: String,
    last_time: String,
    /// 最近一次编辑的时间戳（毫秒）
    last_ts: Option<i64>,
}

/// 学期信息（前端要 camelCase 的键名，领域结构体是 snake_case，这里转一层）
fn term_json(info: &TermInfo) -> Value {
    if !info.configured {
        return json!({ "configured": false });
    }
    json!({
        "configured": true,
        "academicYear": info.academic_year,
        "start": info.start,
        "end": info.end,
        "totalDays": info.total_days,
        "week": info.week,
        "weekDay": info.week_day,
        "dayNo": info.day_no,
        "progress": info.progress,
    })
}

/// 固定节日表（MM-DD）
fn festival_fixed(mmdd: &str) -> Option<&'static str> {
    Some(match mmdd {
        "01-01" => "元旦快乐",
        "03-08" => "妇女节快乐",
        "05-01" => "劳动节快乐",
        "05-04" => "青年节快乐",
        "06-01" => "儿童节快乐",
        "09-10" => "教师节快乐",
        "10-01" => "国庆快乐",
        "12-25" => "圣诞快乐",
        _ => return None,
    })
}

/// 假期名 → 祝福语（顺序敏感，取第一条命中的）
const FESTIVAL_BY_HOLIDAY: [(&str, &str); 9] = [
    ("国庆", "国庆快乐"),
    ("中秋", "中秋快乐"),
    ("春节", "新年快乐"),
    ("新年", "新年快乐"),
    ("除夕", "新年快乐"),
    ("元旦", "元旦快乐"),
    ("劳动节", "劳动节快乐"),
    ("端午", "端午安康"),
    ("清明", "清明安康"),
];

/// 假期数据里的当天放假条目 → 祝福语
fn holiday_greeting(state: &SharedState, today: &str) -> Option<String> {
    let db = read_db(state);
    let holiday = db
        .settings
        .holidays
        .as_ref()?
        .iter()
        .find(|h| h.date == today && h.kind == "off")?;
    if holiday.name.is_empty() {
        return None;
    }
    FESTIVAL_BY_HOLIDAY
        .iter()
        .find(|(key, _)| holiday.name.contains(key))
        .map(|(_, text)| (*text).to_string())
}

/// 读一个字符串字段（不 trim —— 学科名 trim 会把" "这种当空，与旧版不一致）
fn raw_field(body: &Value, key: &str) -> Option<String> {
    match body.get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// 解析整数（与 JS 的 parseInt 一样：允许尾部杂字符，解析不出就是 None）
fn parse_int(raw: &str) -> Option<i64> {
    let s = raw.trim();
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        i += 1;
    }
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    s[..i].parse::<i64>().ok()
}

/// 富文本 → 纯文本行（用于日志里"改了什么"的对比）
fn text_lines(html: &str) -> Vec<String> {
    sanitize::html_to_text(html)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// 生成"编辑了什么"的可读摘要：对比旧/新内容，列出新增与删除的条目
fn memo_diff_detail(old_content: &str, new_content: &str) -> String {
    let before = text_lines(old_content);
    let after = text_lines(new_content);
    if before == after {
        return "（内容未变化）".to_string();
    }
    if before.is_empty() {
        return format!(
            "新增 {} 项：{}",
            after.len(),
            after.iter().take(3).cloned().collect::<Vec<_>>().join("；")
        );
    }
    if after.is_empty() {
        return format!("清空内容（原有 {} 项）", before.len());
    }
    let removed: Vec<&str> = before.iter().filter(|l| !after.contains(l)).map(|s| s.as_str()).collect();
    let added: Vec<&str> = after.iter().filter(|l| !before.contains(l)).map(|s| s.as_str()).collect();
    let mut parts: Vec<String> = Vec::new();
    if !removed.is_empty() {
        parts.push(format!(
            "删除：{}",
            removed.iter().take(2).copied().collect::<Vec<_>>().join("；")
        ));
    }
    if !added.is_empty() {
        parts.push(format!(
            "新增：{}",
            added.iter().take(2).copied().collect::<Vec<_>>().join("；")
        ));
    }
    if parts.is_empty() {
        parts.push("内容修改".to_string());
    }
    let s = parts.join(" | ");
    if s.chars().count() > 200 {
        format!("{}…", s.chars().take(200).collect::<String>())
    } else {
        s
    }
}
