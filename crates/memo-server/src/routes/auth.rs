//! 认证与会话相关路由。
//!
//! 契约见 `docs/api-contract.md` §3.1。

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use constant_time_eq::constant_time_eq;
use memo_core::auth;
use memo_core::model::Session;
use memo_core::positions;
use memo_core::time;
use serde_json::{json, Value};

use crate::auth::{clear_session_cookie, current_user_from_headers, session_cookie, RequireUser};
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::state::SharedState;

/// 登录路径的「第二次 bcrypt」是否该用**目标 cost**。
///
/// 登录路径固定做**两次** bcrypt，总代价恒为「旧 cost + 新 cost」：
/// 未知账号走 dummy@12 + dummy@10，已知账号走 verify@旧cost + dummy@新cost
/// （对密码时第二次换成真正的重哈希）。三条分支耗时一致，
/// 用响应时间枚举账号就无从下手。详见 `memo_core::auth::verify_pwd_dummy_next`。
fn second_op_uses_target_cost(hash_cost: Option<u32>) -> bool {
    hash_cost.map_or(false, |c| c < auth::BCRYPT_COST_NEXT)
}

/// `POST /api/login`
pub async fn login(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let username = str_field(&body, "username").to_lowercase();
    let password = raw_str_field(&body, "password");
    if username.is_empty() || password.is_empty() {
        return Err(ApiError::bad_request("请输入账号和密码"));
    }

    let now = time::now_ms();
    // 限流：只按账号，不按 IP
    if let Some((msg, retry_after)) = state.login_guard.lock().gate(&username, now) {
        return Err(ApiError::too_many_with_retry(msg, retry_after)
            .with_extra("retryAfter", json!(retry_after)));
    }

    let user = {
        let db = state.store.read();
        db.users.iter().find(|u| u.username == username).cloned()
    };

    let Some(user) = user else {
        // 未知账号：跑**两次** bcrypt（目标 cost + 旧 cost），再回"账号或密码错误"。
        // 提示文案本来就一致，但如果不做这一步，响应时间差（约 50-100ms）
        // 仍然能把"账号存在"暴露出来。
        //
        // 跑两次而不是一次：渐进重哈希期间库里同时有 cost 10 与 cost 12 两种散列，
        // 只跑一次会让「已知账号」与「未知账号」的总 bcrypt 开销对不上，
        // 反而把账号枚举的时序侧信道重新打开。代价组合详见
        // `memo_core::auth::verify_pwd_dummy_next` 的说明表。
        verify_pwd_dummy_next_blocking(password.clone()).await;
        verify_pwd_dummy_blocking(password.clone()).await;
        let locked = state.login_guard.lock().record_failure(&username, now);
        return Err(if locked {
            ApiError::too_many_with_retry(
                "失败次数过多，该账号已被暂时锁定，请 10 分钟后再试",
                600,
            )
            .with_extra("retryAfter", json!(600))
        } else {
            ApiError::new(StatusCode::UNAUTHORIZED, "账号或密码错误")
        });
    };

    // bcrypt 是同步阻塞调用，放到阻塞线程池，避免占住 async worker
    let verified_hash = user.password_hash.clone();
    // 散列用的 cost：决定「第二次 bcrypt」该用哪个 cost，以对齐总耗时
    let hash_cost = auth::bcrypt_cost_of(&verified_hash);
    let ok = verify_pwd_blocking(password.clone(), verified_hash.clone()).await;
    if !ok {
        // 密码错也要补第二次 bcrypt：否则「已知账号 + 错密码」会比「未知账号」快，
        // 攻击者照样能用响应时间枚举出哪些账号存在。
        if second_op_uses_target_cost(hash_cost) {
            verify_pwd_dummy_next_blocking(password.clone()).await;
        } else {
            verify_pwd_dummy_blocking(password.clone()).await;
        }
        let locked = state.login_guard.lock().record_failure(&username, now);
        return Err(if locked {
            ApiError::too_many_with_retry(
                "失败次数过多，该账号已被暂时锁定，请 10 分钟后再试",
                600,
            )
            .with_extra("retryAfter", json!(600))
        } else {
            ApiError::new(StatusCode::UNAUTHORIZED, "账号或密码错误")
        });
    }

    state.login_guard.lock().clear(&username);

    // bcrypt cost 渐进升级（老散列 cost 10 → 目标 cost `auth::BCRYPT_COST_NEXT`）。
    //
    // * 密码刚校验通过，所以手里有明文，可以重算散列；
    // * 重算**在写锁之外**做 —— bcrypt 是 CPU 密集的阻塞调用，不能占着库的写锁；
    // * 重算失败**不让登录失败**：记 warn，继续用旧散列（下次登录再试）；
    // * 只改散列：不动会话（老会话继续有效），也不动 `pwd_at`（密码本身没变）。
    // 是否**尝试**过重哈希（而不是重哈希是否成功）：
    // 尝试过就说明「第二次 bcrypt」已经发生（哪怕它失败了），不能再补一次 dummy，
    // 否则这一条分支会比其它分支多花一次 bcrypt，耗时又被区分开了。
    let attempted_rehash = auth::needs_rehash(&verified_hash);
    let rehash = if attempted_rehash {
        match hash_pwd_with_cost_blocking(password.clone(), auth::BCRYPT_COST_NEXT).await {
            Ok(h) => Some(h),
            Err(e) => {
                tracing::warn!("[auth] 渐进重哈希失败，继续使用旧散列：{}", e.message);
                None
            }
        }
    } else {
        None
    };
    // 散列已是目标 cost：第二次 bcrypt 用旧 cost 的 dummy 补齐，总代价与其它分支一致
    if !attempted_rehash {
        verify_pwd_dummy_blocking(password.clone()).await;
    }

    // 建会话
    let token = auth::gen_token();
    let ttl = session_ttl_ms(state.config.session_days);
    let expires = time::iso_utc_from_ms(now + ttl);
    let uid = user.id;
    // 会话写不进去就等于没登录成功，必须报错：
    // 之前吞掉错误会返回"登录成功 + 一个根本不存在的会话 cookie"，
    // 看起来能进首页，但所有接口都 401。
    mutate_db(&state, |db| {
        db.sessions.push(Session {
            token: token.clone(),
            user_id: uid,
            created_at: time::now_str(),
            expires_at: expires,
            extra: Default::default(),
        });
        if let Some(u) = db.users.iter_mut().find(|u| u.id == uid) {
            u.last_login_at = Some(time::now_str());
            // 只在库里存的**仍是本次登录校验的那个散列**时才覆盖。
            // 否则"改密码"与"登录"并发时，可能把新密码的散列覆盖回旧密码的，
            // 用户就再也登不进来了。
            if let Some(h) = rehash.as_deref() {
                if constant_time_eq(u.password_hash.as_bytes(), verified_hash.as_bytes()) {
                    u.password_hash = h.to_string();
                }
            }
        }
    })?;

    log(&state, &username, "login", &username, "");

    let body = json!({
        "ok": true,
        "firstLogin": user.first_login != 0,
        "user": auth::public_user(&user),
    });
    let cookie = session_cookie(&token, ttl, is_https(&headers));
    Ok(([(axum::http::header::SET_COOKIE, cookie)], Json(body)).into_response())
}

/// `POST /api/logout`
pub async fn logout(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Response> {
    let token = crate::auth::cookie_value(&headers, crate::auth::COOKIE_NAME);
    if let Some(token) = token {
        // 同时取出 user_id：登出后要把这个人还挂着的 WebSocket 一起断开，
        // 否则连接仍会继续收到班级广播（共用电脑时下一位同学会看到）。
        let who = {
            let db = state.store.read();
            db.sessions
                .iter()
                .find(|s| s.token == token)
                .map(|s| {
                    (
                        s.user_id,
                        db.users
                            .iter()
                            .find(|u| u.id == s.user_id)
                            .map(|u| u.username.clone()),
                    )
                })
        };
        // 删会话失败**不阻断登出**：用户手里的 cookie 照样会被清掉，
        // 顶多是这条会话残留在库里（过期后自然失效，不会再放行）。
        // 但不能静默吞掉 —— 残留会话等于"登出后旧会话还能用"，必须 warn 留痕。
        if let Err(e) = state.store.mutate(|db| {
            db.sessions.retain(|s| s.token != token);
        }) {
            tracing::warn!("[auth] 登出时删除会话失败：{e}");
        }
        if let Some((uid, username)) = who {
            state.ws.kick_user(uid);
            if let Some(username) = username {
                log(&state, &username, "logout", &username, "");
            }
        }
    }
    Ok((
        [(axum::http::header::SET_COOKIE, clear_session_cookie())],
        Json(json!({ "ok": true })),
    )
        .into_response())
}

/// `GET /api/me`
///
/// 恒返回 200：未登录时 `user` 为 `null`（**不是 401**）——
/// 客户端靠它判断登录态。
pub async fn me(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Response> {
    let user = current_user_from_headers(&state, &headers).await;
    let Some(user) = user else {
        return Ok(Json(json!({ "user": null })).into_response());
    };

    // 副作用：距上次超过 30 分钟记一条 access 日志；超过 60 秒更新 lastSeenAt
    let now = time::now_ms();
    // `last_seen_at` 存的是**本地墙上时间**（`now_str()`）。
    // 必须用 `local_naive_to_ms` 按本地时区换算成真实 epoch；
    // 直接 `and_utc()` 会把它当成 UTC，东八区下算出"未来 8 小时"的时刻，
    // `now - last_seen` 恒为负数 —— 导致下面的节流判定永远不成立、
    // 最后在线时间与 access 审计日志长期不更新。
    let last_seen = user
        .last_seen_at
        .as_deref()
        .and_then(time::parse_local_time)
        .map(time::local_naive_to_ms)
        .unwrap_or(0);
    if now - last_seen > 30 * 60 * 1000 {
        log(&state, &user.username, "access", "", "访问网站");
    }
    if now - last_seen > 60 * 1000 {
        // 更新"最后在线时间"是**非关键副作用**：写不进去只是这个时间不准，
        // 不该让 /api/me 整个失败（前端靠它判断登录态）。
        // 所以不向上传播，但也不能静默吞掉 —— warn 留痕。
        if let Err(e) = state.store.mutate(|db| {
            db.users
                .iter_mut()
                .find(|u| u.id == user.id)
                .map(|u| u.last_seen_at = Some(time::now_str()));
        }) {
            tracing::warn!("[auth] 更新最后在线时间失败：{e}");
        }
    }

    Ok(Json(json!({ "user": auth::public_user(&user) })).into_response())
}

/// `POST /api/complete-setup`
pub async fn complete_setup(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    if user.first_login == 0 {
        return Err(ApiError::bad_request("该账号已完成初始设置"));
    }
    let position = str_field(&body, "position");
    let position2 = str_field(&body, "position2");
    let new_password = raw_str_field(&body, "newPassword");

    if new_password.chars().count() < 6 {
        return Err(ApiError::bad_request("新密码至少 6 位"));
    }
    if new_password.chars().count() > 72 {
        return Err(ApiError::bad_request("密码过长"));
    }
    if !positions::is_valid_position(&position) {
        return Err(ApiError::bad_request("职位无效，请重新选择"));
    }
    if !position2.is_empty() {
        if !positions::is_valid_position(&position2) {
            return Err(ApiError::bad_request("职位无效，请重新选择"));
        }
        if position2 == position {
            return Err(ApiError::bad_request("两个职位不能选同一个"));
        }
    }

    // 名额检查移到下面的写锁闭包内做：先读锁数人数、再另开写锁写入，
    // 两个并发用户会同时通过"还没满"的检查，最后一个名额被挤成 2 个人。
    // （同仓 activity::join / vote::ballot 都按"判定进写锁"处理，这里保持一致）

    let hash = hash_pwd_blocking(new_password.clone()).await?;
    let level = positions::level_of_positions(
        Some(&position),
        if position2.is_empty() {
            None
        } else {
            Some(&position2)
        },
    );
    let pos2 = if position2.is_empty() {
        None
    } else {
        Some(position2.clone())
    };

    // 建新会话（旧的作废）
    let token = auth::gen_token();
    let ttl = session_ttl_ms(state.config.session_days);
    let expires = time::iso_utc_from_ms(time::now_ms() + ttl);
    let uid = user.id;
    let username = user.username.clone();
    // 写入失败必须报错：之前这里是 `let _ =` 吞掉错误，
    // 结果是"日志里记了 setup、接口也说成功"，但 first_login 没清、密码也没换 ——
    // 后台看起来就是"已经初始设置过了却还显示待首次设置"。
    try_mutate_db(&state, |db| -> ApiResult<()> {
        // 1) 同一把写锁内再次确认首次设置状态。两个并发请求可能都在哈希前通过外层检查，
        // 但只有第一个能落库，第二个不能借此再签发一套会话/再改一次密码与职位。
        let Some(target) = db.users.iter().find(|u| u.id == uid) else {
            return Err(ApiError::not_found("用户不存在"));
        };
        if target.first_login == 0 {
            return Err(ApiError::bad_request("该账号已完成初始设置"));
        }

        // 2) 名额判定（与写入同一把写锁，闭包内重新取当前人数）
        let mut full: Option<(String, i64)> = None;
        for p in [position.as_str(), position2.as_str()] {
            if p.is_empty() {
                continue;
            }
            let Some(limit) = db
                .settings
                .position_limits
                .as_ref()
                .and_then(|m| m.get(p).copied())
                .or_else(|| positions::default_limit(p))
            else {
                continue;
            };
            let used = db
                .users
                .iter()
                .filter(|u| {
                    u.first_login == 0
                        && (u.position.as_deref() == Some(p)
                            || u.position2.as_deref() == Some(p))
                })
                .count() as i64;
            if used >= limit {
                full = Some((p.to_string(), limit));
                break;
            }
        }
        if let Some((p, limit)) = full {
            return Err(ApiError::bad_request(format!(
                "「{p}」已满（限额 {limit} 人），请选择其他职位"
            )));
        }

        // 3) 落库
        db.sessions.retain(|s| s.user_id != uid);
        db.sessions.push(Session {
            token: token.clone(),
            user_id: uid,
            created_at: time::now_str(),
            expires_at: expires,
            extra: Default::default(),
        });
        if let Some(u) = db.users.iter_mut().find(|u| u.id == uid) {
            u.position = Some(position.clone());
            u.position2 = pos2.clone();
            u.role_level = Some(level);
            u.first_login = 0;
            u.password_hash = hash.clone();
            u.pwd_at = Some(time::iso_utc_from_ms(time::now_ms()));
        }
        Ok(())
    })??;
    log(&state, &username, "setup", &username, &position);

    let updated = {
        let db = state.store.read();
        db.users.iter().find(|u| u.id == uid).cloned()
    };
    let cookie = session_cookie(&token, ttl, is_https(&headers));
    Ok((
        [(axum::http::header::SET_COOKIE, cookie)],
        Json(json!({
            "ok": true,
            "user": auth::public_user(&updated.as_ref().unwrap_or(&user)),
        })),
    )
        .into_response())
}

/// `GET /api/positions`
pub async fn positions_route(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    // 已完成初始设置的用户不需要再选职位
    if user.first_login == 0 {
        return Ok(Json(json!({ "positions": [] })).into_response());
    }
    let limits = effective_limits(&state);
    let mut list = Vec::new();
    for name in positions::position_order() {
        let limit = limits
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, l)| *l)
            .unwrap_or_else(|| positions::default_limit(&name));
        let used = count_by_position(&state, &name);
        let available = limit.map_or(true, |limit| used < limit);
        list.push(json!({
            "position": name,
            "limit": limit,
            "used": used,
            "available": available,
        }));
    }
    Ok(Json(json!({ "positions": list })).into_response())
}

/// `GET /api/meta`
pub async fn meta(State(state): State<SharedState>) -> ApiResult<Response> {
    // 班级标题由后台自定义（存在 settings.extra.classTitle），前端拿去显示侧边栏大标题。
    let class_title = read_db(&state)
        .settings
        .extra
        .get("classTitle")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    Ok(Json(json!({
        "version": state.config.version,
        "subjects": positions::SUBJECTS,
        "classTitle": class_title,
    }))
    .into_response())
}

/// `POST /api/change-password`
pub async fn change_password(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let old_password = raw_str_field(&body, "oldPassword");
    let new_password = raw_str_field(&body, "newPassword");
    if !verify_pwd_blocking(old_password.clone(), user.password_hash.clone()).await {
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "原密码错误"));
    }
    if new_password.chars().count() < 6 {
        return Err(ApiError::bad_request("新密码至少 6 位"));
    }
    if new_password.chars().count() > 72 {
        return Err(ApiError::bad_request("密码过长"));
    }
    let hash = hash_pwd_blocking(new_password.clone()).await?;
    let uid = user.id;

    // 改密码 → 旧会话全部作废，重新签一个
    let token = auth::gen_token();
    let ttl = session_ttl_ms(state.config.session_days);
    let expires = time::iso_utc_from_ms(time::now_ms() + ttl);
    mutate_db(&state, |db| {
        db.sessions.retain(|s| s.user_id != uid);
        db.sessions.push(Session {
            token: token.clone(),
            user_id: uid,
            created_at: time::now_str(),
            expires_at: expires,
            extra: Default::default(),
        });
        if let Some(u) = db.users.iter_mut().find(|u| u.id == uid) {
            u.password_hash = hash.clone();
            u.pwd_at = Some(time::iso_utc_from_ms(time::now_ms()));
            // 自己设过密码 = 初始设置已经走完了。
            // 不清这个标记的话，后台会一直显示"待首次设置"，
            // 同学每次登录都被弹回首次设置页（明明密码早就设好了）。
            u.first_login = 0;
        }
    })?;
    log(&state, &user.username, "change_password", &user.username, "");
    let cookie = session_cookie(&token, ttl, is_https(&headers));
    Ok((
        [(axum::http::header::SET_COOKIE, cookie)],
        Json(json!({ "ok": true })),
    )
        .into_response())
}

/// `PUT /api/profile` —— 改账号名
pub async fn update_profile(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let username = str_field(&body, "username").to_lowercase();
    if username.is_empty() {
        return Err(ApiError::bad_request("账号名不能为空"));
    }
    if !valid_username(&username) {
        return Err(ApiError::bad_request("账号名需为 2~30 位小写字母/数字/下划线"));
    }
    if username == user.username {
        return Err(ApiError::bad_request("新账号与当前相同"));
    }
    let taken = {
        let db = state.store.read();
        db.users.iter().any(|u| u.username == username && u.id != user.id)
    };
    if taken {
        return Err(ApiError::conflict(format!("账号 {username} 已被占用")));
    }

    let uid = user.id;
    let old_username = user.username.clone();
    let token = auth::gen_token();
    let ttl = session_ttl_ms(state.config.session_days);
    let expires = time::iso_utc_from_ms(time::now_ms() + ttl);
    mutate_db(&state, |db| {
        db.sessions.retain(|s| s.user_id != uid);
        db.sessions.push(Session {
            token: token.clone(),
            user_id: uid,
            created_at: time::now_str(),
            expires_at: expires,
            extra: Default::default(),
        });
        if let Some(u) = db.users.iter_mut().find(|u| u.id == uid) {
            u.username = username.clone();
        }
    })?;
    log(
        &state,
        &old_username,
        "change_username",
        &old_username,
        &username,
    );
    let updated = {
        let db = state.store.read();
        db.users.iter().find(|u| u.id == uid).cloned()
    };
    let cookie = session_cookie(&token, ttl, is_https(&headers));
    Ok((
        [(axum::http::header::SET_COOKIE, cookie)],
        Json(json!({
            "ok": true,
            "user": auth::public_user(&updated.as_ref().unwrap_or(&user)),
        })),
    )
        .into_response())
}

// ---------------------------------------------------------------- 辅助

/// 账号名合法性：2~30 位小写字母/数字/下划线
pub fn valid_username(name: &str) -> bool {
    (2..=30).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// 有效名额（默认值 + 后台覆盖）
pub fn effective_limits(state: &SharedState) -> Vec<(String, Option<i64>)> {
    let db = state.store.read();
    let out: Vec<(String, Option<i64>)> = positions::position_order()
        .into_iter()
        .map(|p| {
            let limit = db
                .settings
                .position_limits
                .as_ref()
                .and_then(|m| m.get(&p).copied())
                .or_else(|| positions::default_limit(&p));
            (p, limit)
        })
        .collect();
    out
}

/// 某个职位已占用的人数（**两个职位都算**，且只算完成首次设置的人）
pub fn count_by_position(state: &SharedState, position: &str) -> i64 {
    let db = state.store.read();
    db.users
        .iter()
        .filter(|u| {
            u.first_login == 0
                && (u.position.as_deref() == Some(position)
                    || u.position2.as_deref() == Some(position))
        })
        .count() as i64
}

/// 会话时长（毫秒）
///
/// 天数来自环境变量，可能是 0、负数或离谱的大数：
/// 先夹到 1~3650 天，再用 `saturating_mul` 防溢出成负数
/// （负数会让会话一签发就过期，超大值会让 `iso_utc_from_ms` 算出乱七八糟的时间）。
fn session_ttl_ms(days: i64) -> i64 {
    days.clamp(1, 3650).saturating_mul(86_400_000)
}

/// 请求是否走 HTTPS（Nginx 反代靠 `X-Forwarded-Proto`）
///
/// 多层反代会在末尾**追加**值，最左边那个是客户端随便写的：
/// `X-Forwarded-Proto: https, http` 意味着"客户端说是 https，最后一跳其实是 http"。
/// 所以只认**最右**（离我们最近的那一跳）的值。
pub fn is_https(headers: &axum::http::HeaderMap) -> bool {
    let Some(raw) = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .next_back()
        .map(|s| s.eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;

    /// 造一个只带 `X-Forwarded-Proto` 的请求头
    fn headers_with_proto(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-proto",
            value.parse().expect("X-Forwarded-Proto 应是合法头值"),
        );
        headers
    }

    /// 反代带了 `X-Forwarded-Proto: https` → cookie 必须带 `Secure`
    #[test]
    fn second_op_cost_keeps_login_timing_uniform() {
        // 登录路径固定做两次 bcrypt，总代价恒为「旧 cost + 新 cost」。
        // 散列已是目标 cost → 第二次用旧 cost 的 dummy；低于目标 → 第二次用新 cost。
        assert!(second_op_uses_target_cost(Some(10)));
        assert!(second_op_uses_target_cost(Some(11)));
        assert!(!second_op_uses_target_cost(Some(12)));
        assert!(!second_op_uses_target_cost(Some(13)));
        // 散列解析不出来（空串/坏格式）→ 按「已是目标 cost」处理，用旧 cost dummy
        assert!(!second_op_uses_target_cost(None));
    }

    #[test]
    fn https_forwarded_proto_yields_secure_cookie() {
        let headers = headers_with_proto("https");
        assert!(is_https(&headers), "https 应判为 HTTPS");
        let cookie = session_cookie("tok", 3_600_000, is_https(&headers));
        assert!(cookie.contains("Secure"), "cookie 应带 Secure：{cookie}");
    }

    /// 反代**没带**该头 → cookie 不带 `Secure`
    ///
    /// 这正是"反代没配 `X-Forwarded-Proto` → Cookie 缺 Secure"的现状，
    /// 行为由服务器侧的 nginx 修正，这里只把现状钉住，不改逻辑。
    #[test]
    fn missing_forwarded_proto_yields_non_secure_cookie() {
        let headers = HeaderMap::new();
        assert!(!is_https(&headers), "缺该头应判为非 HTTPS");
        let cookie = session_cookie("tok", 3_600_000, is_https(&headers));
        assert!(!cookie.contains("Secure"), "cookie 不应带 Secure：{cookie}");
    }

    /// 多层反代：只认**最右**（离我们最近那一跳）的值
    #[test]
    fn multi_value_forwarded_proto_takes_rightmost() {
        // "客户端说是 https，最后一跳其实是 http" → 取 http → 非 HTTPS
        let headers = headers_with_proto("https, http");
        assert!(!is_https(&headers), "最右是 http，应判为非 HTTPS");
        // 反过来：最右是 https → HTTPS
        let headers = headers_with_proto("http, https");
        assert!(is_https(&headers), "最右是 https，应判为 HTTPS");
    }

    /// cookie 无论 secure 与否，都必须带 `HttpOnly` 与 `SameSite=Lax`
    #[test]
    fn session_cookie_always_has_httponly_and_samesite_lax() {
        for secure in [true, false] {
            let cookie = session_cookie("tok", 3_600_000, secure);
            assert!(
                cookie.contains("HttpOnly"),
                "cookie 应带 HttpOnly：{cookie}"
            );
            assert!(
                cookie.contains("SameSite=Lax"),
                "cookie 应带 SameSite=Lax：{cookie}"
            );
        }
    }
}
