//! Dino 游戏排行榜：每人只保留最佳成绩。

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::Json;
use memo_core::model::{DinoScore, User};
use memo_core::time;
use serde_json::{json, Value};

use crate::auth::RequireUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::{broadcast, display_name, mutate_db, ok_with, read_db, JsonBody};
use crate::state::SharedState;

const SCORE_MAX: i64 = 1_000_000;

/// `GET /api/dino/leaderboard`
pub async fn leaderboard(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
) -> ApiResult<Response> {
    ensure_dino_stats(&state)?;
    let db = read_db(&state);
    let ranked = ranked_scores(&db);
    let rows: Vec<Value> = ranked
        .iter()
        .enumerate()
        .map(|(index, entry)| score_row(index + 1, entry, user_by_id(&db.users, entry.user_id)))
        .collect();
    let my_rank = ranked
        .iter()
        .position(|entry| entry.user_id == me.id)
        .map(|index| index + 1);
    let my_best = ranked
        .iter()
        .find(|entry| entry.user_id == me.id)
        .map(|entry| entry.score)
        .unwrap_or(0);

    Ok(Json(json!({
        "rows": rows,
        "myBest": my_best,
        "myRank": my_rank,
        "totalScore": db.dino_stats.total_score,
    }))
    .into_response())
}

/// 首次使用时，用当前所有人的最佳成绩之和作为累计总分的起点。
/// 之后每提交一局（哪怕没有刷新个人最佳）都会继续累加。
fn ensure_dino_stats(state: &SharedState) -> ApiResult<()> {
    let initialized = { read_db(state).dino_stats.initialized };
    if initialized {
        return Ok(());
    }
    mutate_db(state, |db| {
        if !db.dino_stats.initialized {
            db.dino_stats.total_score = db.dino_scores.iter().map(|entry| entry.score).sum();
            db.dino_stats.initialized = true;
            db.dino_stats.updated_at = time::iso_utc_from_ms(time::now_ms());
        }
    })?;
    Ok(())
}

/// `POST /api/dino/score`
pub async fn submit_score(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    // 身份只来自会话；请求体里的 userId 等字段一律忽略。
    let user_id = me.id;
    let score = body
        .get("score")
        .and_then(Value::as_i64)
        .filter(|score| (0..=SCORE_MAX).contains(score))
        .ok_or_else(|| ApiError::bad_request("score 必须是 0 到 1000000 之间的整数"))?;

    // 比较、写入和名次计算在同一个写锁内完成，避免并发提交覆盖最佳成绩。
    let (best, rank, improved, total) = mutate_db(&state, |db| {
        // 先补历史基数（如果还没人打开过排行榜），再把这局的分数加进班级总分。
        if !db.dino_stats.initialized {
            db.dino_stats.total_score = db.dino_scores.iter().map(|entry| entry.score).sum();
            db.dino_stats.initialized = true;
        }
        db.dino_stats.total_score += score;
        db.dino_stats.updated_at = time::iso_utc_from_ms(time::now_ms());

        let best = if let Some(entry) = db
            .dino_scores
            .iter_mut()
            .find(|entry| entry.user_id == user_id)
        {
            let improved = score > entry.score;
            if improved {
                entry.score = score;
                entry.updated_at = time::iso_utc_from_ms(time::now_ms());
            }
            (entry.score, improved)
        } else {
            db.dino_scores.push(DinoScore {
                user_id,
                score,
                updated_at: time::iso_utc_from_ms(time::now_ms()),
                extra: Default::default(),
            });
            (score, true)
        };
        let rank = ranked_scores(db)
            .iter()
            .position(|entry| entry.user_id == user_id)
            .map(|index| index + 1);
        (best.0, rank, best.1, db.dino_stats.total_score)
    })?;

    // 每一局都会改变班级总分，所以不再只在刷新最佳时广播。
    broadcast(&state, "dino-score");
    Ok(ok_with(json!({
        "best": best,
        "rank": rank,
        "improved": improved,
        "totalScore": total,
    }))
    .into_response())
}

/// 排行榜顺序：分数降序，更新时间升序，用户 id 升序。
fn ranked_scores(db: &memo_core::model::Db) -> Vec<&DinoScore> {
    let mut scores: Vec<&DinoScore> = db.dino_scores.iter().collect();
    scores.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.updated_at.cmp(&b.updated_at))
            .then_with(|| a.user_id.cmp(&b.user_id))
    });
    scores
}

fn user_by_id(users: &[User], user_id: i64) -> Option<&User> {
    users.iter().find(|user| user.id == user_id)
}

fn score_row(rank: usize, entry: &DinoScore, user: Option<&User>) -> Value {
    let username = user.map(|user| user.username.clone()).unwrap_or_default();
    let name = user.map(display_name).unwrap_or_else(|| username.clone());
    json!({
        "rank": rank,
        "id": entry.user_id,
        "name": name,
        "username": username,
        "score": entry.score,
        "updatedAt": entry.updated_at,
    })
}
