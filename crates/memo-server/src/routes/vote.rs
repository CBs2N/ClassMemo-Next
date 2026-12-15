//! 投票。
//!
//! 契约见 `docs/api-contract.md` §3.9。
//!
//! 管理员发起投票，只显票数（匿名投票连投票人都不给）。

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use memo_core::model::{Ballot, Vote};
use memo_core::time;
use serde_json::{json, Value};

use crate::auth::{RequireLevel, RequireUser};
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::state::SharedState;

/// 标题长度上限
const TITLE_MAX: usize = 100;
/// 单个选项长度上限
const OPTION_MAX: usize = 60;
/// 选项数量上限
const MAX_OPTIONS: usize = 20;

/// `GET /api/votes`
pub async fn list(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
) -> ApiResult<Response> {
    let today = time::today_ymd();
    let db = state.store.read();

    let mut list: Vec<Vote> = db.votes.clone();
    // 按自增 id 倒序：id 就是写入顺序。绝不能比 created_at 字符串 ——
    // 那是 `YYYY/M/D`，月日不补零，"2026/9/9" 会排在 "2026/10/1" 后面。
    list.sort_by(|a, b| b.id.cmp(&a.id));

    let items: Vec<Value> = list.iter().map(|v| vote_json(v, me.id, &today)).collect();
    Ok(Json(json!({ "votes": items })).into_response())
}

/// 组成一个投票的对外形状
fn vote_json(v: &Vote, me_id: i64, today: &str) -> Value {
    let counts: Vec<i64> = (0..v.options.len())
        .map(|i| v.ballots.iter().filter(|b| b.choice == i).count() as i64)
        .collect();
    let voters: Vec<&str> = if v.anonymous {
        Vec::new()
    } else {
        v.ballots.iter().map(|b| b.name.as_str()).collect()
    };
    json!({
        "id": v.id,
        "title": v.title,
        "options": v.options,
        "counts": counts,
        "total": v.ballots.len(),
        "endsAt": v.ends_at,
        "anonymous": v.anonymous,
        "createdBy": v.created_by,
        "created_at": v.created_at,
        "voters": voters,
        "myChoice": v.ballots.iter().find(|b| b.user_id == me_id).map(|b| b.choice),
        "closed": !v.ends_at.is_empty() && v.ends_at.as_str() < today,
    })
}

/// `POST /api/votes`
pub async fn create(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<1>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let title: String = str_field(&body, "title").chars().take(TITLE_MAX).collect();
    if title.is_empty() {
        return Err(ApiError::bad_request("标题不能为空"));
    }
    let options: Vec<String> = body
        .get("options")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|o| {
                    let s = option_text(o);
                    s.trim().chars().take(OPTION_MAX).collect::<String>()
                })
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if options.len() < 2 {
        return Err(ApiError::bad_request("至少需要 2 个选项"));
    }
    if options.len() > MAX_OPTIONS {
        return Err(ApiError::bad_request("最多 20 个选项"));
    }

    let ends_at = str_field(&body, "endsAt");
    let ends_at = if is_ymd_shape(&ends_at) { ends_at } else { String::new() };
    let anonymous = bool_field(&body, "anonymous").unwrap_or(false);

    let vote = Vote {
        id: 0,
        title: title.clone(),
        options: options.clone(),
        ballots: Vec::new(),
        anonymous,
        ends_at: ends_at.clone(),
        created_by: display_name(&user),
        created_at: time::now_str(),
        extra: Default::default(),
    };
    let vote = mutate_db(&state, |db| {
        let id = db.next_id("votes");
        let mut v = vote.clone();
        v.id = id;
        db.votes.push(v.clone());
        v
    })?;

    log(&state, &user.username, "add_vote", &format!("#{}", vote.id), &title);
    broadcast(&state, "vote");
    Ok(ok_with(json!({ "vote": vote })).into_response())
}

/// `POST /api/votes/:id/ballot`
pub async fn ballot(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    Path(id): Path<String>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let today = time::today_ymd();
    let id = id.trim().parse::<i64>().unwrap_or(-1);

    let uid = me.id;
    let name = display_name(&me);
    // 存在性 / 截止 / 选项合法性**全部在写锁里判**：
    // 在锁外先读一遍再写，中间可能被并发删除，写回时就成了"给已删除的投票投票"。
    let done = mutate_db(&state, |db| -> Result<i64, ApiError> {
        let Some(v) = db.votes.iter_mut().find(|v| v.id == id) else {
            return Err(ApiError::not_found("投票不存在"));
        };
        if !v.ends_at.is_empty() && v.ends_at.as_str() < today.as_str() {
            return Err(ApiError::bad_request("投票已结束"));
        }
        let choice = body
            .get("choice")
            .and_then(number_of)
            .ok_or_else(|| ApiError::bad_request("选项无效"))?;
        if choice < 0 || choice as usize >= v.options.len() {
            return Err(ApiError::bad_request("选项无效"));
        }
        // 一人一票，可改投
        v.ballots.retain(|b| b.user_id != uid);
        v.ballots.push(Ballot {
            user_id: uid,
            name: name.clone(),
            choice: choice as usize,
            extra: Default::default(),
        });
        Ok(choice)
    })?;
    let choice = done?;

    log(
        &state,
        &me.username,
        "vote",
        &format!("#{id}"),
        &format!("choice={choice}"),
    );
    broadcast(&state, "vote");
    Ok(ok().into_response())
}

/// `DELETE /api/votes/:id`
pub async fn remove(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<1>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = id.trim().parse::<i64>().unwrap_or(-1);
    mutate_db(&state, |db| {
        db.votes.retain(|v| v.id != id);
    })?;
    log(&state, &user.username, "del_vote", &format!("#{id}"), "");
    broadcast(&state, "vote");
    Ok(ok().into_response())
}

// ---------------------------------------------------------------- 辅助

/// 选项文本（空值当空串，与旧版 `String(o || '')` 一致）
fn option_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Bool(false) => String::new(),
        Value::Number(n) if n.as_f64() == Some(0.0) => String::new(),
        other => other.to_string(),
    }
}

/// 读一个整数（字符串数字也认 —— 旧版用的是 `Number()`）
///
/// 只接受**整数**：JSON 的小数（`1.9`）、`NaN`、`Infinity` 一律 `None`。
/// 以前用 `as_f64() as i64`，`1.9` 会被静默截成 `1`、`NaN` 变成 `0`，
/// 等于把非法输入当成"投了第 0 项"。
fn number_of(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// 是否是一个**真实存在**的 `YYYY-MM-DD` 日期
///
/// 以前只查形状，`2026-02-31`、`9999-99-99` 都能存进"投票截止日"，
/// 之后任何日期比较都毫无意义。
fn is_ymd_shape(s: &str) -> bool {
    memo_core::time::parse_ymd(s).is_some()
}
