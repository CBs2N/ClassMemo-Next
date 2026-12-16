//! 后台管理相关路由。
//!
//! 契约见 `docs/api-contract.md` §3.15（后台管理）、§3.19（系统日志）、
//! §3.21（职位名额）。
//!
//! 权限分两类：**按等级**（超管 / 管理员）与**按职位**（电教委员）。
//! 电教委员在 `positions.rs` 里是 level 2，但语义上是"按职位判定"——
//! 班主任也是 level 2，用等级拦不住也拦不对，所以这两类接口不能混用。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use memo_core::model::{AnonCodeEntry, Db, User};
use memo_core::positions;
use memo_core::time;
use serde_json::{json, Value};

use crate::auth::{RequireElecAdmin, RequireLevel};
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::state::SharedState;

/// `GET /api/admin/users`
///
/// **仅超管**（班主任 / 电教委员）：后台管理整体只有超管能进，
/// 普通用户和管理员连入口都看不到，接口也直接 403。
///
/// 返回的是**用户记录原文**（学号、职位等后台要显示的细节都保留），
/// 但 `password_hash` 与 `anonCodeHistory` 已在序列化后剔除 ——
/// 前端用不到，留在响应里只是白送攻击者一份离线爆破的靶子。
pub async fn users(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
) -> ApiResult<Response> {
    let db = read_db(&state);
    let seen = last_seen_map(&db);
    let mut sorted: Vec<&User> = db.users.iter().collect();
    sorted.sort_by(cmp_by_student_id);

    let mut list: Vec<Value> = Vec::with_capacity(sorted.len());
    for u in sorted {
        let mut obj = serde_json::to_value(u).unwrap_or_else(|_| json!({}));
        // 下发前抹掉不该出门的字段：
        // * password_hash —— 前端不用，泄漏出去等于把离线爆破的靶子递给人
        // * anonCodeHistory —— 内部审计数据，后台页面不展示
        // （`anonCode` 保留：后台要显示当前代号）
        if let Some(map) = obj.as_object_mut() {
            map.remove("password_hash");
            map.remove("anonCodeHistory");
            map.remove("anon_code_history");
            // 「待首次设置」不能只看 first_login：
            // 用户只要自己设过密码**并且**选过职位（complete_setup 会同时写这两样），
            // 就说明初始设置已经走完了 —— 即使 first_login 因为某次异常没被清掉，
            // 也不该再提示他"待首次设置"。
            // 注意别把"管理员重置过的账号"算成已完成：重置会发新密码但清掉职位。
            let setup_done = u.first_login == 0 || (u.pwd_at.is_some() && u.position.is_some());
            map.insert("setup_done".into(), json!(setup_done));
        }
        if let Some((at, action)) = seen.get(&u.username) {
            if let Some(map) = obj.as_object_mut() {
                map.insert("last_seen_at".into(), json!(fmt_local(*at)));
                map.insert("last_seen_action".into(), json!(action));
            }
        }
        list.push(obj);
    }
    let me_json = pub_user_json(&me);
    drop(db);
    Ok(Json(json!({ "users": list, "me": me_json })).into_response())
}

/// `POST /api/admin/reset-user`
///
/// **仅超管**：可重置任意账号（含管理员、其他超管和自己），
/// 重置等于把账号打回首次登录前（清空职位与等级 + 换新密码）。
pub async fn reset_user(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let user_id = require_user_id_present(&body)?;

    let (target_username, target_display) = {
        let db = read_db(&state);
        let Some(u) = db.users.iter().find(|u| u.id == user_id) else {
            return Err(ApiError::not_found("用户不存在"));
        };
        (u.username.clone(), u.display_name.clone())
    };

    let new_pwd = memo_core::auth::gen_password(8);
    let hash = hash_pwd_blocking(new_pwd.clone()).await?;
    try_mutate_db(&state, |db| -> ApiResult<()> {
        let Some(u) = db.users.iter_mut().find(|u| u.id == user_id) else {
            return Err(ApiError::not_found("用户不存在"));
        };
        // 重置密码 = 旧会话全部作废，否则同学还能用旧会话继续用
        db.sessions.retain(|s| s.user_id != user_id);
        u.password_hash = hash.clone();
        u.pwd_at = Some(time::iso_utc_from_ms(time::now_ms()));
        u.position = None;
        // 第二个职位与匿名代号也是"职位体系"的一部分：
        // 只清 position 会留下半个管理员（position2 还挂在劳动委员上）
        u.position2 = None;
        u.anon_code = None;
        u.role_level = None;
        u.first_login = 1;
        Ok(())
    })??;
    log(
        &state,
        &me.username,
        "reset_user",
        &target_username,
        "清空职位与等级，签发新初始密码",
    );
    Ok(Json(json!({
        "ok": true,
        "newPassword": new_pwd,
        "username": target_username,
        "displayName": target_display,
    }))
    .into_response())
}

/// `POST /api/admin/create-user`
///
/// 账号 = 姓名拼音首字母 + 学号；密码随机 8 位，由管理员转交同学。
pub async fn create_user(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let name = str_field(&body, "name");
    let student_id = str_field(&body, "studentId");
    if name.is_empty() || student_id.is_empty() {
        return Err(ApiError::bad_request("请输入姓名和学号"));
    }
    let Some(username) = memo_core::pinyin::make_username(&name, &student_id) else {
        return Err(ApiError::bad_request(format!("无法识别姓名拼音：{name}")));
    };
    {
        let db = read_db(&state);
        if db.users.iter().any(|u| u.username == username) {
            return Err(ApiError::conflict(format!("账号已存在：{username}")));
        }
    }

    let pwd = memo_core::auth::gen_password(8);
    let hash = hash_pwd_blocking(pwd.clone()).await?;
    let created_at = time::now_str();
    let pwd_at = time::iso_utc_from_ms(time::now_ms());
    mutate_db(&state, |db| {
        let id = db.next_id("users");
        db.users.push(User {
            id,
            username: username.clone(),
            display_name: name.clone(),
            student_id: student_id.clone(),
            password_hash: hash.clone(),
            role_level: None,
            position: None,
            position2: None,
            first_login: 1,
            created_at: created_at.clone(),
            pwd_at: Some(pwd_at.clone()),
            last_login_at: None,
            last_seen_at: None,
            gender: None,
            birthday: None,
            anon_code: None,
            nickname: None,
            avatar: None,
            nickname_wall: None,
            nickname_dm: None,
            signature: None,
            show_signature: None,
            show_birthday: None,
            ann_seen: None,
            friends: None,
            blocked: None,
            anon_code_history: None,
            extra: Default::default(),
        });
    })?;
    log(
        &state,
        &me.username,
        "create_user",
        &username,
        &format!("name={name}"),
    );
    Ok(Json(json!({
        "ok": true,
        "username": username,
        "displayName": name,
        "password": pwd,
    }))
    .into_response())
}

/// `POST /api/admin/set-role`
///
/// 职位决定等级（两个职位取高的那个），并受名额限制。
pub async fn set_role(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let Some(user_id) = require_user_id(&body)? else {
        return Err(ApiError::not_found("用户不存在"));
    };
    let position = str_field(&body, "position");
    let position2 = str_field(&body, "position2");

    // exempt（目标用户原占职位）、名额校验和最终写入必须共用同一把写锁，
    // 否则并发设置职位时会在检查通过后又把最后一个名额挤满。
    let (target_username, level) = try_mutate_db(&state, |db| -> ApiResult<(String, i64)> {
        let Some(target) = db.users.iter().find(|u| u.id == user_id) else {
            return Err(ApiError::not_found("用户不存在"));
        };
        if positions::level_of_positions(target.position.as_deref(), target.position2.as_deref())
            >= 2
        {
            return Err(ApiError::forbidden_with_message(
                "不能修改同级超管账号的权限",
            ));
        }
        // 他自己原本占着的职位不算"满员"，否则改职位时会撞上自己。
        let exempt: Vec<String> = if target.first_login == 0 {
            target
                .positions()
                .into_iter()
                .map(|s| s.to_string())
                .collect()
        } else {
            Vec::new()
        };
        if let Some(err) = check_positions(&db, &position, &position2, &exempt) {
            return Err(ApiError::bad_request(err));
        }

        let level = positions::level_of_positions(
            Some(position.as_str()),
            if position2.is_empty() {
                None
            } else {
                Some(position2.as_str())
            },
        );
        let pos2 = if position2.is_empty() {
            None
        } else {
            Some(position2.clone())
        };
        let username = target.username.clone();
        if let Some(u) = db.users.iter_mut().find(|u| u.id == user_id) {
            u.position = Some(position.clone());
            u.position2 = pos2;
            u.role_level = Some(level);
            u.first_login = 0;
        }
        Ok((username, level))
    })??;
    log(
        &state,
        &me.username,
        "set_role",
        &target_username,
        &format!(
            "position={position}{}, level={level}",
            if position2.is_empty() {
                String::new()
            } else {
                format!(" + {position2}")
            }
        ),
    );

    let updated = {
        let db = read_db(&state);
        db.users.iter().find(|u| u.id == user_id).cloned()
    };
    let user_json = updated.as_ref().map(pub_user_json).unwrap_or(Value::Null);
    Ok(Json(json!({ "ok": true, "user": user_json })).into_response())
}

/// `POST /api/admin/set-perms`
///
/// 单独授予 / 收回某个用户的专项权限点（与职位无关，用于班级自治：
/// 把「公告发布」「课表维护」这类小职责授权给课代表，而不必把人提成管理员）。
///
/// 权限点必须在 `memo_core::positions::PERMISSION_POINTS` 登记，未知的一律丢弃
/// （白名单制，避免后台接口被塞进任意字符串后一路带到权限判定里）。
/// 与 `set-role` 同一口径：不能改同级超管的权限。
pub async fn set_perms(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let Some(user_id) = require_user_id(&body)? else {
        return Err(ApiError::not_found("用户不存在"));
    };
    let raw: Vec<String> = body
        .get("perms")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let clean = positions::normalize_perms(&raw);
    let ignored: Vec<String> = raw
        .iter()
        .filter(|p| !positions::is_known_perm(p.trim()))
        .cloned()
        .collect();

    let target_username = try_mutate_db(&state, |db| -> ApiResult<String> {
        let Some(target) = db.users.iter().find(|u| u.id == user_id) else {
            return Err(ApiError::not_found("用户不存在"));
        };
        if positions::level_of_positions(target.position.as_deref(), target.position2.as_deref())
            >= 2
        {
            return Err(ApiError::forbidden_with_message(
                "不能修改同级超管账号的权限",
            ));
        }
        let username = target.username.clone();
        if let Some(u) = db.users.iter_mut().find(|u| u.id == user_id) {
            u.set_extra_perms(&clean);
        }
        Ok(username)
    })??;
    log(
        &state,
        &me.username,
        "set_perms",
        &target_username,
        &format!("perms={}", clean.join(",")),
    );

    let updated = {
        let db = read_db(&state);
        db.users.iter().find(|u| u.id == user_id).cloned()
    };
    let user_json = updated.as_ref().map(pub_user_json).unwrap_or(Value::Null);
    Ok(Json(json!({ "ok": true, "user": user_json, "perms": clean, "ignored": ignored })).into_response())
}

/// `GET /api/admin/positions`
///
/// 可带 `userId`（兼容别名 `exempt`）：目标用户原占职位即使已满也保持可选，
/// 与 set-role 的 exempt 判定一致，避免后台保留原职位时被前端禁用。
pub async fn positions(
    State(state): State<SharedState>,
    RequireLevel(_): RequireLevel<2>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let db = read_db(&state);
    let exempt: Vec<String> = q
        .get("userId")
        .or_else(|| q.get("exempt"))
        .and_then(|raw| raw.parse::<i64>().ok())
        .and_then(|id| db.users.iter().find(|u| u.id == id))
        .filter(|u| u.first_login == 0)
        .map(|u| u.positions().into_iter().map(|s| s.to_string()).collect())
        .unwrap_or_default();
    let mut list = Vec::new();
    for p in positions::position_order() {
        let limit = effective_limit(&db, &p);
        let used = count_by_position(&db, &p);
        let keep_existing = exempt.iter().any(|name| *name == p);
        list.push(json!({
            "position": p,
            // 不限名额的发给前端是 null（不是 0，否则谁都注册不了）
            "limit": limit,
            "used": used,
            "available": keep_existing || limit.map(|l| used < l).unwrap_or(true),
        }));
    }
    Ok(Json(json!({ "positions": list })).into_response())
}

/// `POST /api/admin/set-gender`
///
/// **仅超管**：性别是隐私字段，管理员（课代表/班长等 level 1）不能改别人的性别。
/// 用户改**自己**的性别走 `PUT /api/profile`，不受这条限制。
pub async fn set_gender(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let gender = raw_str_field(&body, "gender");
    if !["male", "female", ""].contains(&gender.as_str()) {
        return Err(ApiError::bad_request("参数不对"));
    }
    let Some(user_id) = require_user_id(&body)? else {
        return Err(ApiError::not_found("用户不存在"));
    };
    {
        let db = read_db(&state);
        if !db.users.iter().any(|u| u.id == user_id) {
            return Err(ApiError::not_found("用户不存在"));
        }
    }
    let target_username = {
        let db = read_db(&state);
        db.users
            .iter()
            .find(|u| u.id == user_id)
            .map(|u| u.username.clone())
            .unwrap_or_default()
    };
    mutate_db(&state, |db| {
        if let Some(u) = db.users.iter_mut().find(|u| u.id == user_id) {
            u.gender = Some(gender.clone());
        }
    })?;
    log(
        &state,
        &me.username,
        "set_gender",
        &target_username,
        if gender.is_empty() {
            "(清空)"
        } else {
            &gender
        },
    );
    Ok(Json(json!({ "ok": true })).into_response())
}

/// `POST /api/admin/set-anon-code`
///
/// 改过的旧代号记进历史 —— 只增不删，否则"以前那个代号是谁"就断线了。
pub async fn set_anon_code(
    State(state): State<SharedState>,
    RequireElecAdmin(_, me): RequireElecAdmin,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let Some(user_id) = require_user_id(&body)? else {
        return Err(ApiError::not_found("用户不存在"));
    };
    let (target_username, old_code, mut history) = {
        let db = read_db(&state);
        let Some(u) = db.users.iter().find(|u| u.id == user_id) else {
            return Err(ApiError::not_found("用户不存在"));
        };
        (
            u.username.clone(),
            u.anon_code.clone().unwrap_or_default(),
            u.anon_code_history.clone().unwrap_or_default(),
        )
    };
    let taken: HashSet<String> = {
        let db = read_db(&state);
        db.users
            .iter()
            .filter(|u| u.id != user_id)
            .filter_map(|u| u.anon_code.clone())
            .filter(|c| !c.is_empty())
            .collect()
    };

    // 留空 = 随机重发一个；给了值就按「1 字母 + 1 数字」校验
    let mut code = str_field(&body, "code").to_uppercase();
    if code.is_empty() {
        code = gen_anon_code(&taken)
            .ok_or_else(|| ApiError::internal("代号已用尽，请手动指定一个"))?;
    } else {
        if !valid_anon_code(&code) {
            return Err(ApiError::bad_request(
                "代号格式应为「1 个字母 + 1 个数字」，如 K7",
            ));
        }
        if taken.contains(&code) {
            return Err(ApiError::bad_request(format!("代号 {code} 已经被别人用了")));
        }
    }

    // 历史最多 20 条
    if history.len() > 19 {
        history = history.split_off(history.len() - 19);
    }
    if !old_code.is_empty() && old_code != code {
        history.push(AnonCodeEntry {
            code: old_code.clone(),
            until: time::now_str(),
        });
    }

    let history_clone = history.clone();
    mutate_db(&state, |db| {
        if let Some(u) = db.users.iter_mut().find(|u| u.id == user_id) {
            u.anon_code = Some(code.clone());
            u.anon_code_history = Some(history_clone.clone());
        }
    })?;
    log(
        &state,
        &me.username,
        "set_anon_code",
        &target_username,
        &format!("{old_code} → {code}"),
    );
    Ok(Json(json!({ "ok": true, "code": code, "history": history })).into_response())
}

/// `GET /api/admin/logs`
///
/// **仅电教委员**可看所有人的操作记录；
/// 其他超管（班主任）返回 503「日志功能维护中」（与旧版一致）；
/// 管理员及以下 403。
pub async fn logs(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    if !memo_core::auth::has_position(&me, "电教委员") {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "日志功能维护中，请稍后再试",
        )
        .with_extra("maintenance", json!(true)));
    }
    let limit = query_limit(&q, "limit", 200, 1000);

    let db = read_db(&state);
    let names: HashMap<&str, &str> = db
        .users
        .iter()
        .map(|u| (u.username.as_str(), u.display_name.as_str()))
        .collect();
    let list: Vec<Value> = db
        .audit_log
        .iter()
        .rev()
        .take(limit as usize)
        .map(|l| {
            let mut o = serde_json::to_value(l).unwrap_or_else(|_| json!({}));
            let actor_name =
                names
                    .get(l.actor.as_str())
                    .copied()
                    .unwrap_or(if l.actor == "system" {
                        "系统"
                    } else {
                        l.actor.as_str()
                    });
            if let Some(map) = o.as_object_mut() {
                map.insert("actor_name".into(), json!(actor_name));
            }
            o
        })
        .collect();
    Ok(Json(json!({ "logs": list })).into_response())
}

/// `GET /api/admin/raw-logs`
///
/// 未加工的原始记录，排障用。
pub async fn raw_logs(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    if !memo_core::auth::has_position(&me, "电教委员") {
        return Err(ApiError::forbidden_with_message("仅电教委员可查看原版日志"));
    }
    let limit = query_limit(&q, "limit", 1000, 5000);
    let db = read_db(&state);
    let list: Vec<Value> = db
        .audit_log
        .iter()
        .rev()
        .take(limit as usize)
        .map(|l| serde_json::to_value(l).unwrap_or(Value::Null))
        .collect();
    Ok(Json(json!({ "logs": list })).into_response())
}

/// `GET /api/admin/ai-stats`
///
/// **仅电教委员**（AI 管理是电教委员专属功能）。
pub async fn ai_stats(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
) -> ApiResult<Response> {
    if !memo_core::auth::has_position(&me, "电教委员") {
        return Err(ApiError::forbidden_with_message(
            "权限不足：AI 管理仅电教委员可访问",
        ));
    }
    let db = read_db(&state);
    let Some(st) = db
        .settings
        .ai_stats
        .as_ref()
        .and_then(|v| v.as_object())
        .cloned()
    else {
        return Ok(Json(json!({ "stats": null })).into_response());
    };

    let raw_mode = db
        .settings
        .ai_chat
        .as_ref()
        .and_then(|v| v.get("mode"))
        .and_then(|v| v.as_str())
        .unwrap_or("astrbot");
    let mode = if raw_mode == "astrbot" {
        "astrbot"
    } else {
        "openai"
    };

    let calls = num_of(&st, "calls");
    let in_chars = num_of(&st, "inChars");
    let out_chars = num_of(&st, "outChars");
    let tok_calls = num_of(&st, "tokCalls");
    let in_tok = num_of(&st, "inTok");
    let out_tok = num_of(&st, "outTok");

    /* 为什么会有"只有次数没有 token"：得让后台说得出原因，不能只显示一句
     * "上游没返回"让人干瞪眼。 */
    let tok_note = if tok_calls > 0 {
        String::new()
    } else if mode == "astrbot" {
        "当前是 AstrBot 模式：它的接口不返回 token 用量，所以这里只能统计次数和字数。想看精确 token，需要在「AI 助手」设置里换成「OpenAI 兼容」模式并填一个会返回用量的服务商。".to_string()
    } else {
        "当前是 OpenAI 兼容模式，但上游这些次都没有回传 usage 字段，只能统计字数。可以在「AI 助手」里点某张卡片的「测试」确认服务商是否支持。".to_string()
    };

    let mut rows: Vec<(i64, Value)> = Vec::new();
    if let Some(by_user) = st.get("byUser").and_then(|v| v.as_object()) {
        for (id, v) in by_user {
            let c = num_val(v, "calls");
            let ic = num_val(v, "inChars");
            let oc = num_val(v, "outChars");
            let name = db
                .users
                .iter()
                .find(|u| u.id.to_string() == *id)
                .map(|u| {
                    if u.display_name.is_empty() {
                        u.username.clone()
                    } else {
                        u.display_name.clone()
                    }
                })
                .or_else(|| v.get("name").and_then(|x| x.as_str()).map(String::from))
                .unwrap_or_else(|| format!("用户{id}"));
            rows.push((
                c,
                json!({
                    "id": id,
                    "name": name,
                    "calls": c,
                    "inChars": ic,
                    "outChars": oc,
                    "total": ic + oc,
                    "tokCalls": num_val(v, "tokCalls"),
                    "inTok": num_val(v, "inTok"),
                    "outTok": num_val(v, "outTok"),
                    "lastAt": v.get("lastAt").and_then(|x| x.as_str()).unwrap_or(""),
                }),
            ));
        }
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    let by_user: Vec<Value> = rows.into_iter().map(|(_, v)| v).collect();

    Ok(Json(json!({
        "stats": {
            "calls": calls,
            "inChars": in_chars,
            "outChars": out_chars,
            "total": in_chars + out_chars,
            "tokCalls": tok_calls,
            "inTok": in_tok,
            "outTok": out_tok,
            "mode": mode,
            "tokNote": tok_note,
            "updatedAt": st.get("updatedAt").and_then(|v| v.as_str()).unwrap_or(""),
            "byUser": by_user,
        }
    }))
    .into_response())
}

/// `DELETE /api/admin/users/:id`
pub async fn delete_user(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    if id == me.id {
        return Err(ApiError::bad_request("不能删除自己的账号"));
    }
    let target_username = {
        let db = read_db(&state);
        match db.users.iter().find(|u| u.id == id) {
            Some(u) => {
                if positions::level_of_positions(u.position.as_deref(), u.position2.as_deref()) >= 2
                {
                    return Err(ApiError::forbidden_with_message("不能删除同级超管账号"));
                }
                u.username.clone()
            }
            None => return Err(ApiError::not_found("用户不存在")),
        }
    };
    mutate_db(&state, |db| {
        db.users.retain(|u| u.id != id);
        db.sessions.retain(|s| s.user_id != id);
        db.dino_scores.retain(|score| score.user_id != id);
    })?;
    log(
        &state,
        &me.username,
        "delete_user",
        &target_username,
        "删除账号",
    );
    Ok(Json(json!({ "ok": true })).into_response())
}

/// `GET /api/admin/dm-reports`
///
/// 刻意不提供"看全部私信"的接口 —— 那是这个功能能不能被同学信任的分水岭。
/// 这里只列出**被举报的那条** + 它所在的会话上下文（最后 20 条）。
pub async fn dm_reports(
    State(state): State<SharedState>,
    RequireElecAdmin(_, _): RequireElecAdmin,
) -> ApiResult<Response> {
    let db = read_db(&state);
    let reports = collect_dm_reports(&state, &db);
    Ok(Json(json!({ "reports": reports })).into_response())
}

/// `POST /api/admin/dm-reports/:id/done`
///
/// 标记已处理（保留记录，不删消息，方便以后回查）。
pub async fn handle_dm_report(
    State(state): State<SharedState>,
    RequireElecAdmin(_, me): RequireElecAdmin,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    let found = mutate_db(&state, |db| {
        let Some(m) = db.messages.iter_mut().find(|m| m.id == id) else {
            return false;
        };
        m.extra.insert("reportHandled".to_string(), json!(true));
        true
    })?;
    if !found {
        return Err(ApiError::not_found("消息不存在"));
    }
    log(
        &state,
        &me.username,
        "handle_dm_report",
        &format!("#{id}"),
        "",
    );
    Ok(Json(json!({ "ok": true })).into_response())
}

/// 通用 Nginx 日志路径。站点专属文件名与托管面板的目录结构不写进源码，
/// 生产环境通过 `SYSLOG_PATH`（多个路径用分号分隔）或后台设置私下配置。
const SYSLOG_CANDIDATES: [&str; 2] = [
    "/var/log/nginx/access.log",
    "/var/log/nginx/error.log",
];

fn parse_syslog_paths(raw: Option<String>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(';')
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect()
}

/// 允许读取日志的固定目录（canonicalize 后比较）
///
/// 托管面板的专属目录不写死在这里：改由运维在 `SYSLOG_PATH` 里配置，
/// 见 `operator_log_roots`。写死会把线上托管环境结构暴露进公开源码。
const LOG_ALLOWED_DIRS: [&str; 3] = ["/var/log", "/var/log/nginx", "/tmp"];

/// 运维在环境变量里配置的日志目录（运维可信来源，可以放行）。
///
/// 后台「日志路径设置」只能在这类目录或上面的固定目录里选，
/// 否则管理员就能把 `/etc/shadow`、数据库文件当成"日志"读出来。
fn operator_log_roots() -> Vec<std::path::PathBuf> {
    parse_syslog_paths(std::env::var("SYSLOG_PATH").ok())
        .iter()
        .filter_map(|path| std::path::Path::new(path).parent().map(|dir| dir.to_path_buf()))
        .collect()
}

/// 日志路径是否允许读取
///
/// 历史实现允许任意绝对路径 → 电教委员能把 `/etc/shadow`、`store.json`、
/// sqlite 数据库当"日志"读出来。这里收紧成白名单：
///
/// * 目录：`/www/wwwlogs`、`/www/server/nginx/logs`、`/var/log`、`/tmp`、`<data_dir>/logs`
///   （先 `canonicalize` 再 `starts_with`，软链接也绕不过去）
/// * 扩展名：`.log` / `.txt` / `.out`
/// * 路径里出现 `..`、数据库文件名，或真实路径里带 `proc`/`sys`/`etc` 段 → 直接拒绝
fn is_allowed_log_path(
    p: &std::path::Path,
    data_dir: &std::path::Path,
    operator_roots: &[std::path::PathBuf],
) -> bool {
    let raw = p.to_string_lossy().to_ascii_lowercase();
    // 文本层面先拦：目录穿越与数据库文件，不必等 canonicalize
    if raw.is_empty()
        || raw.contains("..")
        || raw.contains("store.json")
        || raw.contains("classmemo.sqlite3")
    {
        return false;
    }
    let ok_ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "log" | "txt" | "out"))
        .unwrap_or(false);
    if !ok_ext {
        return false;
    }

    // 文件还不存在时退一步校验父目录（仍然要求父目录真实落在白名单内）
    let real = match std::fs::canonicalize(p) {
        Ok(r) => r,
        Err(_) => {
            let parent = p.parent().unwrap_or_else(|| std::path::Path::new("/"));
            let Ok(rp) = std::fs::canonicalize(parent) else {
                return false;
            };
            rp.join(p.file_name().unwrap_or_else(|| std::ffi::OsStr::new("")))
        }
    };

    // 敏感系统目录按**路径段**判断：直接查 `/sys` 子串会把 `/var/log/system.log` 误杀
    let sensitive = real.components().any(|c| match c {
        std::path::Component::Normal(s) => {
            let s = s.to_string_lossy().to_ascii_lowercase();
            s == "proc" || s == "sys" || s == "etc"
        }
        _ => false,
    });
    if sensitive {
        return false;
    }

    let mut roots: Vec<std::path::PathBuf> = LOG_ALLOWED_DIRS
        .iter()
        .filter_map(|d| std::fs::canonicalize(d).ok())
        .collect();
    roots.extend(
        operator_roots
            .iter()
            .filter_map(|d| std::fs::canonicalize(d).ok()),
    );
    if let Ok(d) = std::fs::canonicalize(data_dir.join("logs")) {
        roots.push(d);
    }
    roots.iter().any(|root| real.starts_with(root))
}

/// `GET /api/admin/syslog`
///
/// 只读服务器上的 Nginx 日志尾部。大文件只读末尾 1MB，避免内存爆掉。
pub async fn syslog(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    if !memo_core::auth::has_position(&me, "电教委员") {
        return Err(ApiError::forbidden_with_message("仅电教委员可查看系统日志"));
    }
    let max_lines = query_limit(&q, "lines", 300, 2000) as usize;
    let custom = {
        let db = read_db(&state);
        db.settings
            .syslog_path
            .clone()
            .unwrap_or_default()
            .trim()
            .to_string()
    };

    let mut candidates: Vec<String> = Vec::new();
    if !custom.is_empty() {
        candidates.push(custom.clone());
    }
    candidates.extend(parse_syslog_paths(std::env::var("SYSLOG_PATH").ok()));
    for c in SYSLOG_CANDIDATES {
        candidates.push(c.to_string());
    }
    candidates.dedup();
    let mut read_failed = false;
    for p in candidates {
        let path = std::path::Path::new(&p);
        // 历史配置或环境变量里的坏路径只影响自身，继续尝试其他通用日志。
        if !is_allowed_log_path(path, &state.config.data_dir(), &operator_log_roots())
            || !path.is_file()
        {
            continue;
        }
        match tail_file(path, max_lines) {
            Ok(lines) => {
                return Ok(
                    Json(json!({ "path": p, "custom": custom, "lines": lines })).into_response(),
                );
            }
            Err(e) => {
                read_failed = true;
                tracing::warn!("[syslog] 日志读取失败（{}）：{e}", path.display());
            }
        }
    }
    if read_failed {
        return Err(ApiError::internal("系统日志读取失败，请检查文件权限或改配 SYSLOG_PATH"));
    }
    Err(ApiError::not_found(
        "未找到系统日志文件：请通过 SYSLOG_PATH 或后台设置服务器上的日志绝对路径（如 /var/log/nginx/example.log）",
    ))
}

/// `PUT /api/admin/syslog`
///
/// 路径为空 = 清除，恢复自动探测。
pub async fn set_syslog(
    State(state): State<SharedState>,
    RequireLevel(me): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    if !memo_core::auth::has_position(&me, "电教委员") {
        return Err(ApiError::forbidden_with_message("仅电教委员可配置日志路径"));
    }
    let p = str_field(&body, "path");
    if p.is_empty() {
        mutate_db(&state, |db| {
            db.settings.syslog_path = None;
        })?;
        log(
            &state,
            &me.username,
            "set_syslog_path",
            "",
            "清除，恢复自动探测",
        );
        return Ok(Json(json!({ "ok": true, "path": "" })).into_response());
    }
    if !p.starts_with('/') || p.len() > 300 {
        return Err(ApiError::bad_request(
            "路径需为服务器上的绝对路径（以 / 开头，如 /var/log/nginx/xxx.log）",
        ));
    }
    // 路径白名单：任意绝对路径会把 /etc/shadow、数据库文件也变成"日志"
    if !is_allowed_log_path(
        std::path::Path::new(&p),
        &state.config.data_dir(),
        &operator_log_roots(),
    ) {
        return Err(ApiError::bad_request(
            "日志路径不合法：只允许服务器环境变量配置的日志目录、/var/log、/tmp \
             或数据目录 logs 下的 .log/.txt/.out 文件",
        ));
    }
    mutate_db(&state, |db| {
        db.settings.syslog_path = Some(p.clone());
    })?;
    log(&state, &me.username, "set_syslog_path", "", &p);
    Ok(Json(json!({ "ok": true, "path": p })).into_response())
}

/// `GET /api/position-limits`
pub async fn position_limits(
    State(state): State<SharedState>,
    RequireElecAdmin(_, _): RequireElecAdmin,
) -> ApiResult<Response> {
    let db = read_db(&state);
    let order = positions::position_order();
    let mut limits = serde_json::Map::new();
    let mut used = serde_json::Map::new();
    for p in &order {
        limits.insert(p.clone(), limit_json(effective_limit(&db, p)));
        used.insert(p.clone(), json!(count_by_position(&db, p)));
    }
    Ok(Json(json!({
        "limits": Value::Object(limits),
        "used": Value::Object(used),
        "order": order,
        "configurable": positions::configurable_positions(),
    }))
    .into_response())
}

/// `PUT /api/position-limits`
///
/// 补丁语义：只处理传上来的职位，没传的保持原样；
/// 传回默认值等于恢复默认（删掉覆盖值）。
pub async fn set_position_limits(
    State(state): State<SharedState>,
    RequireElecAdmin(_, me): RequireElecAdmin,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let Some(raw) = body.get("limits").and_then(|v| v.as_object()).cloned() else {
        return Err(ApiError::bad_request("参数不对"));
    };
    if raw.is_empty() {
        return Err(ApiError::bad_request("没有要保存的职位名额"));
    }

    // 解析与 used 复核都在写锁内：若先读锁检查、再写锁落盘，并发的职位调整/换岗
    // 会让 used 在两步之间变大，最终写入一个已经小于现有人数的新限额。
    let changes = try_mutate_db(&state, |db| -> ApiResult<Vec<String>> {
        let mut next = limit_overrides(db);
        let mut changes: Vec<String> = Vec::new();
        for (p, v) in &raw {
            let Some(def) = positions::position_def(p) else {
                return Err(ApiError::bad_request(format!("职位「{p}」不存在")));
            };
            if def.limit.is_none() {
                return Err(ApiError::bad_request(format!(
                    "「{p}」本来就不限名额，不能设置"
                )));
            }
            let Some(n) = parse_limit_value(v) else {
                return Err(ApiError::bad_request(format!(
                    "「{p}」的名额必须是 {}~{} 的整数",
                    positions::POSITION_LIMIT_MIN,
                    positions::POSITION_LIMIT_MAX
                )));
            };
            if n < positions::POSITION_LIMIT_MIN || n > positions::POSITION_LIMIT_MAX {
                return Err(ApiError::bad_request(format!(
                    "「{p}」的名额必须是 {}~{} 的整数",
                    positions::POSITION_LIMIT_MIN,
                    positions::POSITION_LIMIT_MAX
                )));
            }
            // 不允许改到小于已占用人数：否则会造出"已经超编"的状态，谁都没法收拾。
            let used = count_by_position(db, p);
            if n < used {
                return Err(ApiError::bad_request(format!(
                    "「{p}」现在已经有 {used} 个人了，名额不能设成 {n}"
                )));
            }
            if Some(n) == positions::default_limit(p) {
                next.remove(p);
            } else {
                next.insert(p.clone(), n);
            }
            changes.push(format!("{p} {n}"));
        }
        db.settings.position_limits = Some(next);
        Ok(changes)
    })??;
    log(
        &state,
        &me.username,
        "set_position_limit",
        "",
        &changes.join("；"),
    );
    // 名额影响的是所有人（首次登录选职位、后台设权限），广播一下
    broadcast(&state, "positions");

    let db = read_db(&state);
    let order = positions::position_order();
    let mut limits = serde_json::Map::new();
    let mut used = serde_json::Map::new();
    for p in &order {
        limits.insert(p.clone(), limit_json(effective_limit(&db, p)));
        used.insert(p.clone(), json!(count_by_position(&db, p)));
    }
    Ok(Json(json!({
        "ok": true,
        "limits": Value::Object(limits),
        "used": Value::Object(used),
        "order": order,
        "configurable": positions::configurable_positions(),
    }))
    .into_response())
}

// ---------------------------------------------------------------- 辅助

/// 读 userId（数字或数字字符串）。`None` = 没给或不是数字。
fn require_user_id(body: &Value) -> ApiResult<Option<i64>> {
    Ok(i64_field(body, "userId"))
}

/// 读 userId，并区分"没给"（400）与"给了但找不到"（404）
fn require_user_id_present(body: &Value) -> ApiResult<i64> {
    let missing = match body.get("userId") {
        None | Some(Value::Null) => true,
        Some(Value::Number(n)) => n.as_i64().map(|v| v == 0).unwrap_or(true),
        Some(Value::String(s)) => s.trim().is_empty(),
        Some(_) => false,
    };
    if missing {
        return Err(ApiError::bad_request("缺少 userId"));
    }
    // 不是数字的 userId 查不到人 → 404（而不是"没给"）
    Ok(i64_field(body, "userId").unwrap_or(0))
}

// ---------------------------------------------------------------- 悄悄话举报

/// 举报列表：被举报的那条 + 它所在会话的上下文（最后 20 条）。
///
/// 解不开密文的那条直接跳过 —— 一条坏数据不该让整个后台页面打不开。
fn collect_dm_reports(state: &SharedState, db: &Db) -> Vec<Value> {
    let mut reports: Vec<Value> = Vec::new();
    let mut msgs: Vec<&memo_core::model::Message> = db
        .messages
        .iter()
        .filter(|m| m.reported.unwrap_or(false))
        .collect();
    // 新的在前
    msgs.sort_by(|a, b| b.id.cmp(&a.id));

    for m in msgs {
        let Some(text) = message_text(state, m) else {
            continue;
        };
        let name_of = |uid: i64| -> String {
            db.users
                .iter()
                .find(|u| u.id == uid)
                .map(|u| u.display_name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "已注销".to_string())
        };
        let reporter = m
            .reported_by
            .map(|uid| {
                db.users
                    .iter()
                    .find(|u| u.id == uid)
                    .map(|u| u.display_name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "—".to_string())
            })
            .unwrap_or_else(|| "—".to_string());

        // 会话上下文：同一 thread 的最后 20 条
        let mut thread: Vec<&memo_core::model::Message> = db
            .messages
            .iter()
            .filter(|x| x.thread == m.thread)
            .collect();
        thread.sort_by_key(|x| x.id);
        if thread.len() > 20 {
            thread = thread.split_off(thread.len() - 20);
        }
        let context: Vec<Value> = thread
            .iter()
            .filter_map(|x| {
                let t = message_text(state, x)?;
                Some(json!({
                    "id": x.id,
                    "text": t,
                    "at": x.created_at,
                    "by": name_of(x.from),
                    "mine": false,
                    "reportId": x.id == m.id,
                }))
            })
            .collect();

        reports.push(json!({
            "id": m.id,
            "reason": message_reason(state, m),
            "reportedAt": m.reported_at.clone().unwrap_or_default(),
            "reporter": reporter,
            // 这里给的是**真实姓名**，包括匿名消息的发件人 —— 追责就靠这个
            "fromName": name_of(m.from),
            "toName": name_of(m.to),
            "anonymous": m.anonymous,
            "text": text,
            "reportHandled": report_handled(m),
            "context": context,
        }));
    }
    reports
}

fn report_handled(m: &memo_core::model::Message) -> bool {
    m.extra
        .get("reportHandled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// 读消息正文。加密模式下解密；解不开返回 `None`（调用方跳过这一条）。
fn message_text(state: &SharedState, m: &memo_core::model::Message) -> Option<String> {
    if let (Some(key), Some(env)) = (&state.dm_key, &m.enc) {
        return key.decrypt(env, &dm_aad(m, "text")).ok();
    }
    m.text.clone()
}

/// 读举报理由（同样是密文优先）
fn message_reason(state: &SharedState, m: &memo_core::model::Message) -> String {
    if let (Some(key), Some(env)) = (&state.dm_key, &m.enc_report) {
        if let Ok(t) = key.decrypt(env, &dm_aad(m, "report")) {
            return t;
        }
    }
    m.report_reason.clone().unwrap_or_default()
}

/// 悄悄话密文的 AAD：绑定消息身份，密文被搬到别的消息上就解不开
fn dm_aad(m: &memo_core::model::Message, field: &str) -> String {
    let id = m.id.to_string();
    let from = m.from.to_string();
    let to = m.to.to_string();
    memo_core::crypto::DmKey::aad(&["dm", &id, &from, &to, &m.thread, field])
}

/// 对外的用户对象（前端硬约定：17 个 camelCase 键）
fn pub_user_json(user: &User) -> Value {
    json!({
        "id": user.id,
        "username": user.username,
        "displayName": user.display_name,
        "studentId": user.student_id,
        "roleLevel": user.role_level.unwrap_or(0),
        "position": user.position.clone().unwrap_or_default(),
        "position2": user.position2.clone().unwrap_or_default(),
        "firstLogin": user.first_login != 0,
        "gender": user.gender.clone().unwrap_or_default(),
        "nickname": user.nickname.clone().unwrap_or_default(),
        "nicknameWall": user.nickname_wall.unwrap_or(false),
        "nicknameDM": user.nickname_dm.unwrap_or(false),
        "birthday": user.birthday.clone().unwrap_or_default(),
        "signature": user.signature.clone().unwrap_or_default(),
        "avatar": match user.avatar.as_deref().filter(|s| !s.is_empty()) {
            Some(v) => format!("/api/avatar/{}?v={}", user.id, v),
            None => String::new(),
        },
        "showSignature": user.show_signature.unwrap_or(true),
        "showBirthday": user.show_birthday.unwrap_or(false),
        "anonCode": user.anon_code.clone().unwrap_or_default(),
        "perms": memo_core::auth::user_perms(user),
    })
}

/// 每个人的最后活动（取操作日志里最新的一条）
///
/// 光看 `last_login_at` 不够准 —— 会话能挂一周，同学登录一次天天用，
/// 那一列却显示成一周前。
fn last_seen_map(db: &Db) -> HashMap<String, (chrono::NaiveDateTime, String)> {
    let mut map: HashMap<String, (chrono::NaiveDateTime, String)> = HashMap::new();
    for l in &db.audit_log {
        if l.actor.is_empty() || l.actor == "system" {
            continue;
        }
        let Some(t) = time::parse_local_time(&l.created_at) else {
            continue;
        };
        match map.get(&l.actor) {
            Some((cur, _)) if *cur >= t => {}
            _ => {
                map.insert(l.actor.clone(), (t, l.action.clone()));
            }
        }
    }
    map
}

/// 本地时间格式：与 `now_str()` 一致（月日不补零）
fn fmt_local(t: chrono::NaiveDateTime) -> String {
    use chrono::{Datelike, Timelike};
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

/// 按学号排序（数字比较；学号不是数字的排最后）
fn cmp_by_student_id(a: &&User, b: &&User) -> std::cmp::Ordering {
    let num = |u: &User| -> f64 {
        let s = u.student_id.trim();
        if s.is_empty() {
            return 0.0;
        }
        s.parse::<f64>().unwrap_or(f64::NAN)
    };
    let (x, y) = (num(a), num(b));
    if x.is_nan() || y.is_nan() {
        return std::cmp::Ordering::Equal;
    }
    x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal)
}

/// 生效的名额（默认值 + 后台覆盖）。`None` = 不限名额。
fn effective_limit(db: &Db, position: &str) -> Option<i64> {
    db.settings
        .position_limits
        .as_ref()
        .and_then(|m| m.get(position).copied())
        .or_else(|| positions::default_limit(position))
}

/// 已被改过的名额（只保留合法且不同于默认值的项）
fn limit_overrides(db: &Db) -> BTreeMap<String, i64> {
    let mut out = BTreeMap::new();
    let Some(src) = db.settings.position_limits.as_ref() else {
        return out;
    };
    for (p, n) in src {
        // 不限名额的职位不参与覆盖
        let Some(def) = positions::default_limit(p) else {
            continue;
        };
        if *n >= positions::POSITION_LIMIT_MIN && *n <= positions::POSITION_LIMIT_MAX && *n != def {
            out.insert(p.clone(), *n);
        }
    }
    out
}

/// 不限名额发给前端是 `null`
fn limit_json(limit: Option<i64>) -> Value {
    match limit {
        Some(n) => json!(n),
        None => Value::Null,
    }
}

/// 某职位占用人数（**两个职位都算**，且只算完成首次登录的人）
fn count_by_position(db: &Db, position: &str) -> i64 {
    db.users
        .iter()
        .filter(|u| {
            u.first_login == 0
                && (u.position.as_deref() == Some(position)
                    || u.position2.as_deref() == Some(position))
        })
        .count() as i64
}

/// 校验一组职位：存在、互不重复、名额没满
fn check_positions(db: &Db, p1: &str, p2: &str, exempt: &[String]) -> Option<String> {
    let list: Vec<&str> = [p1, p2].iter().copied().filter(|s| !s.is_empty()).collect();
    if list.is_empty() {
        return Some("职位无效，请重新选择".to_string());
    }
    if list.len() == 2 && list[0] == list[1] {
        return Some("两个职位不能选同一个".to_string());
    }
    for p in list {
        if positions::position_def(p).is_none() {
            return Some("职位无效，请重新选择".to_string());
        }
        let used = count_by_position(db, p);
        // exempt：这个人原本就占着这个职位（改职位时不该把自己算成"满员"）
        if exempt.iter().any(|e| e == p) {
            continue;
        }
        if let Some(limit) = effective_limit(db, p) {
            if used >= limit {
                return Some(format!("「{p}」已满（限额 {limit} 人），请选择其他职位"));
            }
        }
    }
    None
}

/// 解析前端传来的名额：只接受整数或纯数字字符串
fn parse_limit_value(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
        Value::String(s) => {
            let t = s.trim();
            if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
                t.parse::<i64>().ok()
            } else {
                None
            }
        }
        _ => None,
    }
}

/// 代号格式：1 个字母 + 1 个数字
fn valid_anon_code(code: &str) -> bool {
    let mut chars = code.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(l), Some(d), None) => l.is_ascii_uppercase() && d.is_ascii_digit(),
        _ => false,
    }
}

/// 随机一个没被占用的代号（字母去掉 I/O、数字去掉 0/1）
fn gen_anon_code(taken: &HashSet<String>) -> Option<String> {
    use memo_core::maintenance::{CODE_DIGITS, CODE_LETTERS};
    for _ in 0..500 {
        let bytes = uuid::Uuid::new_v4().into_bytes();
        let l = CODE_LETTERS[(bytes[0] as usize) % CODE_LETTERS.len()] as char;
        let d = CODE_DIGITS[(bytes[1] as usize) % CODE_DIGITS.len()] as char;
        let code = format!("{l}{d}");
        if !taken.contains(&code) {
            return Some(code);
        }
    }
    None
}

/// 读一个整数字段（缺省 0）
fn num_of(m: &serde_json::Map<String, Value>, key: &str) -> i64 {
    m.get(key).and_then(|x| x.as_i64()).unwrap_or(0)
}

/// 读一个整数字段（缺省 0）
fn num_val(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(|x| x.as_i64()).unwrap_or(0)
}

/// 读查询参数里的条数（`0` 与非法值都回落到默认值）
fn query_limit(q: &HashMap<String, String>, key: &str, default: i64, max: i64) -> i64 {
    let n = q
        .get(key)
        .and_then(|s| {
            let digits: String = s
                .trim()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            digits.parse::<i64>().ok()
        })
        .filter(|v| *v != 0)
        .unwrap_or(default);
    n.min(max)
}

/// 读文件尾部若干行（大文件只读末尾 1MB）。读取失败不伪装成空日志。
fn tail_file(path: &std::path::Path, max_lines: usize) -> std::io::Result<Vec<String>> {
    let meta = std::fs::metadata(path)?;
    let size = meta.len();
    let read = std::cmp::min(size, 1024 * 1024) as usize;
    let mut f = std::fs::File::open(path)?;
    f.seek(SeekFrom::Start(size - read as u64))?;
    let mut buf = vec![0u8; read];
    f.read_exact(&mut buf)?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if (read as u64) < size {
        // 丢弃被截断的首行
        match text.find('\n') {
            Some(idx) => text = text[idx + 1..].to_string(),
            None => text.clear(),
        }
    }
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if lines.len() > max_lines {
        lines = lines.split_off(lines.len() - max_lines);
    }
    Ok(lines)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dm_report_response_exposes_handled_state() {
        let pending: memo_core::model::Message = serde_json::from_value(json!({
            "id": 7,
            "created_at": "",
        }))
        .unwrap();
        let handled: memo_core::model::Message = serde_json::from_value(json!({
            "id": 8,
            "created_at": "",
            "reportHandled": true,
        }))
        .unwrap();
        assert!(!report_handled(&pending));
        assert!(report_handled(&handled));
    }

    #[test]
    fn syslog_paths_are_config_driven_and_use_generic_examples() {
        assert_eq!(
            parse_syslog_paths(Some(
                " /var/log/nginx/example.com.log ; ; /var/log/example.out ".into()
            )),
            vec![
                "/var/log/nginx/example.com.log".to_string(),
                "/var/log/example.out".to_string()
            ]
        );
        assert!(parse_syslog_paths(None).is_empty());
        assert!(parse_syslog_paths(Some(" ; ".into())).is_empty());
        // 候选路径只能是通用 nginx 路径：托管面板的目录结构不写进源码
        assert!(SYSLOG_CANDIDATES
            .iter()
            .all(|path| path.starts_with("/var/log/nginx/")));
        // 白名单里同样不能出现面板专属目录
        assert!(LOG_ALLOWED_DIRS
            .iter()
            .all(|dir| !dir.contains("wwwlogs") && !dir.contains("server/nginx")));
    }

    #[test]
    fn tail_file_returns_lines_and_propagates_read_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("example.com.log");
        std::fs::write(&path, "first\nsecond\nthird\n").unwrap();
        assert_eq!(tail_file(&path, 2).unwrap(), vec!["second", "third"]);
        assert!(tail_file(&dir.path().join("missing.log"), 20).is_err());
    }
}
