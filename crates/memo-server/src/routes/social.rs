//! 好友与个人资料路由。
//!
//! 契约见 `docs/api-contract.md` §3.13 / §3.14。
//!
//! 好友是**单向**的：我加了你，不代表你加了我 —— 全班都是同学，
//! 加个好友还要对方点同意太啰嗦。但真正的好处只给"互相都在对方列表里"的人
//! （目前只有一条：发悄悄话免限流），只单向就免等于把全班挨个加一遍
//! 就拿到了无限发消息的通行证。

use axum::extract::{FromRequest, Multipart, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use memo_core::auth;
use memo_core::model::{BirthdayWish, User};
use memo_core::time;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::RequireUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::state::SharedState;

// ---------------------------------------------------------------- 好友列表工具

/// 好友 id 列表（老数据里可能没有这个字段，按空处理）
pub fn friend_ids(u: &User) -> Vec<i64> {
    u.friends.clone().unwrap_or_default()
}

/// 拉黑 id 列表
pub fn blocked_ids(u: &User) -> Vec<i64> {
    u.blocked.clone().unwrap_or_default()
}

/// a 是否拉黑了 b
pub fn is_blocked_by(a: &User, b: &User) -> bool {
    blocked_ids(a).contains(&b.id)
}

/// 互相加了好友（只有这种才免悄悄话限流）
pub fn is_mutual(a: &User, b: &User) -> bool {
    friend_ids(a).contains(&b.id) && friend_ids(b).contains(&a.id)
}

/// 对外的用户对象（前端硬约定：17 个 camelCase 键）
///
/// 取值来自 `memo-core` 的 `public_user()`（默认值的口径都在那儿），
/// 这里只负责把键名换成前端认的 camelCase。
fn pub_user_json(user: &User) -> Value {
    let p = auth::public_user(user);
    json!({
        "id": p.id,
        "username": p.username,
        "displayName": p.display_name,
        "studentId": p.student_id,
        "roleLevel": p.role_level,
        "position": p.position,
        "position2": p.position2,
        "firstLogin": p.first_login,
        "gender": p.gender,
        "nickname": p.nickname,
        "nicknameWall": p.nickname_wall,
        "nicknameDM": p.nickname_dm,
        "birthday": p.birthday,
        "signature": p.signature,
        "avatar": p.avatar,
        "showSignature": p.show_signature,
        "showBirthday": p.show_birthday,
        "anonCode": p.anon_code,
        "perms": p.perms,
    })
}

// ---------------------------------------------------------------- 好友

/// `GET /api/friends` —— 好友列表
///
/// `name` 走 `displayNameAt(...,'dm')`：和他在悄悄话里显示的名字保持一致
/// （开了昵称开关就给昵称），昵称另给一份原始昵称，前端搜索/展示都用得上。
pub async fn friends(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let db = read_db(&state);
    let mine = friend_ids(&user);
    let list: Vec<Value> = mine
        .iter()
        .filter_map(|id| db.users.iter().find(|u| u.id == *id))
        // 账号被删了、或还没完成首次设置的人不参与社交功能
        .filter(|u| u.first_login == 0)
        .map(|u| {
            json!({
                "id": u.id,
                "name": display_name_at(u, "dm"),
                "avatar": avatar_url(u),
                "position": u.position.clone().unwrap_or_default(),
                "nickname": u.nickname.clone().unwrap_or_default(),
                "online": state.ws.is_online(u.id),
                "lastSeenAt": u.last_seen_at.clone().unwrap_or_default(),
                "mutual": friend_ids(u).contains(&user.id),
                // 对方拉黑了我 → 不告诉我是谁拉黑的，只标记"发不过去"
                "blockedMe": is_blocked_by(u, &user),
            })
        })
        .collect();
    /* requests 是给"好友申请"预留的位置：当前设计是单向加好友、不需要对方同意，
     * 前端这块 UI 先留着，固定返回空数组（以后真做申请也不用改返回结构）。 */
    Ok(Json(json!({ "friends": list, "requests": [] })).into_response())
}

/// `POST /api/friends` —— 加好友（幂等：加过了再点一次也返回 ok）
pub async fn add_friend(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let id = i64_field(&body, "userId").unwrap_or(0);
    if id == 0 || id == user.id {
        return Err(ApiError::bad_request("参数不对"));
    }
    let target = {
        let db = read_db(&state);
        db.users.iter().find(|u| u.id == id).cloned()
    };
    let Some(target) = target else {
        return Err(ApiError::not_found("用户不存在"));
    };
    if target.first_login != 0 {
        return Err(ApiError::bad_request("该账号还没完成首次设置"));
    }
    let mut cur = friend_ids(&user);
    let added = !cur.contains(&id);
    if added {
        cur.push(id);
        let uid = user.id;
        let list = cur.clone();
        mutate_db(&state, |db| {
            if let Some(u) = db.users.iter_mut().find(|u| u.id == uid) {
                u.friends = Some(list.clone());
            }
        })?;
        log(
            &state,
            &user.username,
            "add_friend",
            &target.username,
            "",
        );
    }
    // mutual 让前端能当场提示"对方也加了你"（免限流只认互相）
    let mutual = friend_ids(&target).contains(&user.id);
    Ok(Json(json!({ "ok": true, "friends": cur, "mutual": mutual })).into_response())
}

/// `DELETE /api/friends/:userId` —— 删好友（幂等：本来就不是好友也返回 ok）
pub async fn remove_friend(
    State(state): State<SharedState>,
    Path(user_id): Path<String>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let id: i64 = user_id.parse().unwrap_or(0);
    let mut cur = friend_ids(&user);
    let had = cur.contains(&id);
    cur.retain(|x| *x != id);
    if had {
        let uid = user.id;
        let list = cur.clone();
        mutate_db(&state, |db| {
            if let Some(u) = db.users.iter_mut().find(|u| u.id == uid) {
                u.friends = Some(list.clone());
            }
        })?;
        let target = {
            let db = read_db(&state);
            db.users.iter().find(|u| u.id == id).map(|u| u.username.clone())
        };
        log(
            &state,
            &user.username,
            "del_friend",
            &target.unwrap_or_else(|| id.to_string()),
            "",
        );
    }
    Ok(Json(json!({ "ok": true, "friends": cur })).into_response())
}

// ---------------------------------------------------------------- 搜索与资料

/// `GET /api/users/search?q=` —— 搜索全班（加好友用）
///
/// 姓名 / 昵称 / 账号 / 学号 模糊匹配，大小写不敏感。
/// 和悄悄话联系人一样排除自己、排除未完成首次设置的人。
#[derive(Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    pub q: String,
}

/// `GET /api/users/:id/profile` —— 好友资料面板
pub async fn search_users(
    State(state): State<SharedState>,
    Query(query): Query<SearchQuery>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let q: String = query
        .q
        .trim()
        .to_lowercase()
        .chars()
        .take(40)
        .collect();
    if q.is_empty() {
        return Ok(Json(json!({ "users": [] })).into_response());
    }
    let db = read_db(&state);
    let mine = friend_ids(&user);
    let users: Vec<Value> = db
        .users
        .iter()
        .filter(|u| u.id != user.id && u.first_login == 0)
        .filter(|u| {
            [
                u.display_name.as_str(),
                u.nickname.as_deref().unwrap_or(""),
                u.username.as_str(),
                u.student_id.as_str(),
            ]
            .iter()
            .any(|v| v.to_lowercase().contains(&q))
        })
        .take(20) // 最多 20 条：够挑了，给再多反而难找
        .map(|u| {
            json!({
                "id": u.id,
                "name": display_name_at(u, "dm"),
                "avatar": avatar_url(u),
                "nickname": u.nickname.clone().unwrap_or_default(),
                "position": u.position.clone().unwrap_or_default(),
                "isFriend": mine.contains(&u.id),
                "isSelf": false,
            })
        })
        .collect();
    Ok(Json(json!({ "users": users })).into_response())
}

/// `GET /api/users/:id/profile` —— 看某个同学的资料
///
/// 权限：**你得先加对方为好友**。内容按对方的开关给：
/// 签名 / 生日关着就返回空串（**不是**返回但前端不显示 —— 关着的字段压根不下发）。
pub async fn user_profile(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let target_id: i64 = id.parse().unwrap_or(0);
    let target = {
        let db = read_db(&state);
        db.users.iter().find(|u| u.id == target_id).cloned()
    };
    let Some(target) = target else {
        return Err(ApiError::not_found("用户不存在"));
    };
    if target.first_login != 0 {
        return Err(ApiError::not_found("用户不存在"));
    }
    let self_view = target_id == user.id;
    let is_friend = friend_ids(&user).contains(&target_id);
    if !self_view && !is_friend {
        return Err(ApiError::forbidden_with_message("只有好友才能查看资料"));
    }
    if !self_view && is_blocked_by(&target, &user) {
        return Err(ApiError::forbidden_with_message("无法查看该同学的资料"));
    }
    let show_signature = target.show_signature.unwrap_or(true);
    let show_birthday = target.show_birthday.unwrap_or(false);
    Ok(Json(json!({
        "profile": {
            "id": target.id,
            "name": display_name_at(&target, "dm"),
            "avatar": avatar_url(&target),
            "nickname": target.nickname.clone().unwrap_or_default(),
            "position": target.position.clone().unwrap_or_default(),
            "position2": target.position2.clone().unwrap_or_default(),
            // 开了开关才下发；没开就是空串
            "signature": if self_view || show_signature {
                target.signature.clone().unwrap_or_default()
            } else {
                String::new()
            },
            "birthday": if self_view || show_birthday {
                target.birthday.clone().unwrap_or_default()
            } else {
                String::new()
            },
            "signatureHidden": !self_view && !show_signature,
            "birthdayHidden": !self_view && !show_birthday,
            "hasBirthday": target.birthday.as_deref().map(|s| !s.is_empty()).unwrap_or(false),
            "online": state.ws.is_online(target.id),
            "lastSeenAt": target.last_seen_at.clone().unwrap_or_default(),
            "mutual": is_friend && friend_ids(&target).contains(&user.id),
            "isFriend": is_friend,
            "self": self_view,
            "since": "",
        }
    }))
    .into_response())
}

// ---------------------------------------------------------------- 生日

/// 生日只存「月-日」（`MM-DD`），**不存年份**：班级里需要的只是"今天谁生日"，
/// 存了年份等于把年龄公开给全班，没必要。
///
/// `MM-DD` 且必须是真实存在的日期（2-30、13-01 这种要拦住）。
fn ok_birthday(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 5 || b[2] != b'-' {
        return false;
    }
    let Ok(mo) = s[0..2].parse::<u32>() else {
        return false;
    };
    let Ok(d) = s[3..5].parse::<u32>() else {
        return false;
    };
    if !(1..=12).contains(&mo) || d < 1 {
        return false;
    }
    // 用闰年 2024 算每月天数：2-29 是合法生日（四年过一次也得让人填）
    let days = match mo {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 29,
        _ => return false,
    };
    d <= days
}

/// JS 的 `!!` 语义：非空、非零、非 false 都算真
pub(crate) fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// 旧版 `String(x || '')` 的语义：空值当空串，其余取字符串形式
pub(crate) fn js_string(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(true)) => "true".to_string(),
        Some(Value::Number(n)) => {
            let f = n.as_f64().unwrap_or(0.0);
            if f == 0.0 {
                String::new()
            } else {
                n.to_string()
            }
        }
        Some(other) => other.to_string(),
    }
}

/// 今天过生日的同学（含今天，按学号排序；没设生日的自然不在里面）
fn birthday_people(db: &memo_core::model::Db, date: &str) -> Vec<User> {
    // `YYYY-MM-DD` 的后 5 位就是 `MM-DD`（生日只存到月日）
    let Some(md) = date.get(5..) else {
        return Vec::new();
    };
    let mut people: Vec<User> = db
        .users
        .iter()
        .filter(|u| u.first_login == 0 && u.birthday.as_deref() == Some(md))
        .cloned()
        .collect();
    people.sort_by_key(|u| {
        u.student_id
            .parse::<i64>()
            .ok()
            .filter(|n| *n != 0)
            .unwrap_or(999)
    });
    people
}

/// `GET /api/birthday` —— 主页生日块要的数据
///
/// 没人过生日时 `people` 为空，前端据此把整块藏起来（不留一个空壳占地方）。
pub async fn birthday(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let today = time::today_ymd();
    let db = read_db(&state);
    let mine = friend_ids(&user);
    let people: Vec<Value> = birthday_people(&db, &today)
        .iter()
        .map(|u| {
            json!({
                "id": u.id,
                "name": display_name_at(u, "wall"),
                "position": u.position.clone().unwrap_or_default(),
                "isSelf": u.id == user.id,
                "isFriend": mine.contains(&u.id),
            })
        })
        .collect();
    let mut wishes: Vec<Value> = db
        .birthday_wishes
        .iter()
        .filter(|w| w.date == today)
        .map(|w| {
            let name = db
                .users
                .iter()
                .find(|u| u.id == w.user_id)
                .map(|u| display_name_at(u, "wall"))
                .unwrap_or_else(|| {
                    if w.name.is_empty() {
                        "已注销".to_string()
                    } else {
                        w.name.clone()
                    }
                });
            json!({
                "id": w.id,
                "userId": w.user_id,
                "name": name,
                "text": w.text,
                "at": w.at,
                "mine": w.user_id == user.id,
            })
        })
        .collect();
    // 按自增 id 排序即可（id 即写入顺序）。不要按 `at` 字符串排：
    // 它是 `YYYY/M/D HH:mm:ss` 月日不补零，跨月比较会错
    // （"2026/9/25" > "2026/11/15"），和公告/投票是同一个坑。
    wishes.sort_by_key(|v| v.get("id").and_then(|x| x.as_i64()).unwrap_or(0));
    let mine_wish = wishes
        .iter()
        .find(|w| w.get("mine").and_then(|v| v.as_bool()).unwrap_or(false))
        .cloned()
        .unwrap_or(Value::Null);
    Ok(Json(json!({
        "date": today,
        "people": people,
        "wishes": wishes,
        "mine": mine_wish,
    }))
    .into_response())
}

/// `POST /api/birthday/wish` —— 送祝福 / 改祝福（一个人对同一场生日只有一条）
///
/// 上限 60 字：接龙是一人一句的场面话，写太长会把别人的祝福挤出屏幕。
pub async fn wish(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let today = time::today_ymd();
    {
        let db = read_db(&state);
        if birthday_people(&db, &today).is_empty() {
            return Err(ApiError::bad_request("今天没有人过生日"));
        }
    }
    let text: String = str_field(&body, "text").chars().take(60).collect();
    if text.is_empty() {
        return Err(ApiError::bad_request("祝福不能为空"));
    }
    let at = time::now_str();
    let uid = user.id;
    let display = user.display_name.clone();
    let wish = mutate_db(&state, |db| {
        // 同一个人对同一场生日只有一条：再发就是改
        let existing = db
            .birthday_wishes
            .iter_mut()
            .find(|w| w.date == today && w.user_id == uid);
        if let Some(w) = existing {
            w.name = display.clone();
            w.text = text.clone();
            w.at = at.clone();
            return w.clone();
        }
        let id = db.next_id("birthdayWishes");
        let w = BirthdayWish {
            id,
            date: today.clone(),
            user_id: uid,
            name: display.clone(),
            text: text.clone(),
            at: at.clone(),
            extra: Default::default(),
        };
        db.birthday_wishes.push(w.clone());
        w
    })?;
    // 内容不写日志，省地方
    log(
        &state,
        &user.username,
        "birthday_wish",
        &format!("#{}", wish.id),
        "",
    );
    broadcast(&state, "birthday");
    Ok(Json(json!({
        "ok": true,
        "wish": {
            "id": wish.id,
            "userId": wish.user_id,
            "name": display_name_at(&user, "wall"),
            "text": wish.text,
            "at": wish.at,
            "mine": true,
        }
    }))
    .into_response())
}

/// `DELETE /api/birthday/wish` —— 撤回自己的祝福（只有本人的能被撤）
pub async fn unwish(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let today = time::today_ymd();
    let uid = user.id;
    let removed = mutate_db(&state, |db| {
        let before = db.birthday_wishes.len();
        db.birthday_wishes
            .retain(|w| !(w.date == today && w.user_id == uid));
        before - db.birthday_wishes.len()
    })?;
    if removed > 0 {
        log(&state, &user.username, "birthday_wish_del", "", "");
        broadcast(&state, "birthday");
    }
    Ok(Json(json!({ "ok": true, "removed": removed })).into_response())
}

// ---------------------------------------------------------------- 「我的」设置

/// `PUT /api/me/gender` —— 改性别
pub async fn set_gender(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let v = js_string(body.get("gender"));
    if !["male", "female", ""].contains(&v.as_str()) {
        return Err(ApiError::bad_request("参数不对"));
    }
    let uid = user.id;
    mutate_db(&state, |db| {
        if let Some(u) = db.users.iter_mut().find(|u| u.id == uid) {
            u.gender = Some(v.clone());
        }
    })?;
    log(
        &state,
        &user.username,
        "set_gender",
        "",
        if v.is_empty() { "(清空)" } else { &v },
    );
    Ok(Json(json!({ "ok": true, "gender": v })).into_response())
}

/// `PUT /api/me/birthday` —— 设置 / 清除生日
pub async fn set_birthday(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let raw = js_string(body.get("birthday")).trim().to_string();
    if !raw.is_empty() && !ok_birthday(&raw) {
        return Err(ApiError::bad_request("生日格式应为 月-日，比如 09-26"));
    }
    let uid = user.id;
    mutate_db(&state, |db| {
        if let Some(u) = db.users.iter_mut().find(|u| u.id == uid) {
            u.birthday = Some(raw.clone());
        }
    })?;
    /* 日志里**不写具体日期** —— 操作日志是电教委员能翻的，生日属于个人隐私，
     * 记"改过生日"这件事就够了。 */
    log(
        &state,
        &user.username,
        "set_birthday",
        "",
        if raw.is_empty() { "已清除" } else { "已设置" },
    );
    let updated = {
        let db = read_db(&state);
        db.users.iter().find(|u| u.id == uid).cloned()
    };
    Ok(Json(json!({
        "ok": true,
        "user": updated.map(|u| pub_user_json(&u)).unwrap_or(Value::Null),
    }))
    .into_response())
}

/// `PUT /api/me/signature` —— 个性签名 + 两个可见性开关
///
/// 签名和"给不给别人看"分开：签名默认显示（写了就是给人看的），
/// 生日默认隐藏（属隐私；注意这个开关**不影响生日当天的看板**）。
/// 日志里不写签名内容（属个人信息）。
pub async fn set_signature(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let mut changed: Vec<String> = Vec::new();
    let mut signature: Option<String> = None;
    let mut show_signature: Option<bool> = None;
    let mut show_birthday: Option<bool> = None;

    if let Some(v) = body.get("signature") {
        let s = js_string(Some(v));
        // 换行/制表会让人名在界面上错位
        let s: String = s
            .chars()
            .map(|c| if matches!(c, '\r' | '\n' | '\t') { ' ' } else { c })
            .collect();
        signature = Some(s.trim().chars().take(30).collect());
        changed.push("signature".to_string());
    }
    if let Some(v) = body.get("showSignature") {
        show_signature = Some(truthy(Some(v)));
        changed.push("showSignature".to_string());
    }
    if let Some(v) = body.get("showBirthday") {
        show_birthday = Some(truthy(Some(v)));
        changed.push("showBirthday".to_string());
    }
    if changed.is_empty() {
        return Err(ApiError::bad_request("没有要修改的内容"));
    }
    let uid = user.id;
    mutate_db(&state, |db| {
        if let Some(u) = db.users.iter_mut().find(|u| u.id == uid) {
            if let Some(s) = &signature {
                u.signature = Some(s.clone());
            }
            if let Some(b) = show_signature {
                u.show_signature = Some(b);
            }
            if let Some(b) = show_birthday {
                u.show_birthday = Some(b);
            }
        }
    })?;
    // 日志里只写开关的取值，不写签名内容（属个人信息）
    let detail = changed
        .iter()
        .filter(|k| *k != "signature")
        .map(|k| {
            let v = match k.as_str() {
                "showSignature" => show_signature.unwrap_or(false),
                _ => show_birthday.unwrap_or(false),
            };
            format!("{k}={v}")
        })
        .collect::<Vec<_>>()
        .join(",");
    log(
        &state,
        &user.username,
        "set_profile_vis",
        "",
        if detail.is_empty() { "签名已更新" } else { &detail },
    );
    let updated = {
        let db = read_db(&state);
        db.users.iter().find(|u| u.id == uid).cloned()
    };
    Ok(Json(json!({
        "ok": true,
        "user": updated.map(|u| pub_user_json(&u)).unwrap_or(Value::Null),
    }))
    .into_response())
}

/// `PUT /api/me/profile` —— 昵称与两个展示开关
///
/// 昵称是可选的，两个开关分别对应"留言墙"和"悄悄话"，
/// 只有打开的那一处才用昵称替代真名。
pub async fn set_profile(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let mut nickname: Option<String> = None;
    let mut nickname_wall: Option<bool> = None;
    let mut nickname_dm: Option<bool> = None;

    if let Some(v) = body.get("nickname") {
        let raw = js_string(Some(v));
        let nick: String = raw.trim().chars().take(20).collect();
        // 昵称里不留换行/制表：它们会让留言墙的排版错位（而且是纯文本展示，没有别的风险）
        if nick.contains('\n') || nick.contains('\r') || nick.contains('\t') {
            return Err(ApiError::bad_request("昵称不能包含换行或制表符"));
        }
        nickname = Some(nick);
    }
    if let Some(v) = body.get("nicknameWall") {
        nickname_wall = Some(truthy(Some(v)));
    }
    if let Some(v) = body.get("nicknameDM") {
        nickname_dm = Some(truthy(Some(v)));
    }
    if nickname.is_none() && nickname_wall.is_none() && nickname_dm.is_none() {
        return Err(ApiError::bad_request("没有要修改的内容"));
    }
    let uid = user.id;
    mutate_db(&state, |db| {
        if let Some(u) = db.users.iter_mut().find(|u| u.id == uid) {
            if let Some(n) = &nickname {
                u.nickname = Some(n.clone());
            }
            if let Some(b) = nickname_wall {
                u.nickname_wall = Some(b);
            }
            if let Some(b) = nickname_dm {
                u.nickname_dm = Some(b);
            }
        }
    })?;
    log(
        &state,
        &user.username,
        "set_profile",
        "",
        &json!({
            "nickname": nickname,
            "nicknameWall": nickname_wall,
            "nicknameDM": nickname_dm,
        })
        .to_string(),
    );
    let updated = {
        let db = read_db(&state);
        db.users.iter().find(|u| u.id == uid).cloned()
    };
    Ok(Json(json!({
        "ok": true,
        "user": updated.map(|u| pub_user_json(&u)).unwrap_or(Value::Null),
    }))
    .into_response())
}

// ---------------------------------------------------------------- 头像

/// 允许的头像扩展名 → MIME（jpeg 统一存成 jpg）
const AVATAR_TYPES: [(&str, &str); 4] = [
    ("jpg", "image/jpeg"),
    ("png", "image/png"),
    ("webp", "image/webp"),
    ("gif", "image/gif"),
];

/// 头像体积上限：前端已经压到 1MB 以内，这里留一倍余量给 multipart 开销
const AVATAR_MAX: usize = 2 * 1024 * 1024;

/// `POST /api/me/avatar` —— 上传/更新头像
///
/// 压缩在前端做（canvas 缩到最长边 512、逐步降质量直到 ≤1MB），
/// 新头像使用独立版本文件，提交数据库后才移除旧图；兼容原有固定文件名。
pub async fn upload_avatar(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    mut req: axum::extract::Request,
) -> ApiResult<Response> {
    let content_type = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if !content_type.to_ascii_lowercase().starts_with("multipart/form-data") {
        return Err(ApiError::bad_request("请用表单上传头像"));
    }
    // 按流解析 multipart，同时限制 Content-Length 与实际累计字节数。
    prepare_multipart_request(&mut req, AVATAR_MAX + 256 * 1024)?;
    let mut mp = Multipart::from_request(req, &())
        .await
        .map_err(|_| ApiError::bad_request("上传数据格式错误"))?;

    let mut file: Option<(String, bytes::Bytes)> = None;
    while let Some(field) = mp
        .next_field()
        .await
        .map_err(crate::routes::misc::multipart_error)?
    {
        if field.name() != Some("file") {
            continue;
        }
        let filename = field.file_name().unwrap_or("avatar.jpg").to_string();
        // 边收边量：超过上限立刻中断并返回 413
        let data = crate::routes::misc::read_field_limited(field, AVATAR_MAX, "头像不能超过 2MB")
            .await?;
        file = Some((filename, data));
    }
    let Some((filename, data)) = file else {
        return Err(ApiError::bad_request("没有收到图片"));
    };
    if data.is_empty() {
        return Err(ApiError::bad_request("没有收到图片"));
    }
    let mut ext = filename.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if ext == "jpeg" {
        ext = "jpg".into();
    }
    if !AVATAR_TYPES.iter().any(|(e, _)| *e == ext) {
        return Err(ApiError::bad_request("头像只支持 jpg / png / webp / gif"));
    }
    // 内容魔数二次校验：扩展名是图片，内容也必须是图片
    crate::routes::misc::verify_attachment_content(&format!(".{ext}"), &data)?;

    let dir = state.config.upload_dir().join("avatars");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return Err(ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("保存头像失败：{e}"),
        ));
    }
    let uid = user.id;
    let stamp = format!("{:032x}.{ext}", rand::random::<u128>());
    let file = format!("{uid}.{stamp}");
    crate::routes::misc::write_upload(&dir, &file, &data)?;
    let saved = try_mutate_db(&state, |db| {
        let u = db.users.iter_mut().find(|u| u.id == uid)
            .ok_or_else(|| ApiError::bad_request("该用户已不存在"))?;
        let old = u.avatar.replace(stamp);
        Ok((old, pub_user_json(u)))
    }).and_then(|result| result);
    let (old, updated) = match saved {
        Ok(value) => value,
        Err(e) => {
            crate::routes::misc::remove_attachment_file_logged(&dir, &file);
            return Err(e);
        }
    };
    for (previous, _) in avatar_files(uid, old.as_deref()) {
        crate::routes::misc::remove_attachment_file_logged(&dir, &previous);
    }
    log(&state, &user.username, "upload_avatar", "", "更新头像");
    Ok(ok_with(json!({ "user": updated })).into_response())
}

fn avatar_files(id: i64, version: Option<&str>) -> Vec<(String, &'static str)> {
    if let Some((token, ext)) = version.and_then(|v| v.split_once('.')) {
        if token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
            if let Some((_, mime)) = AVATAR_TYPES.iter().find(|(e, _)| *e == ext) {
                return vec![(format!("{id}.{token}.{ext}"), *mime)];
            }
        }
        return vec![];
    }
    AVATAR_TYPES.iter().map(|(ext, mime)| (format!("{id}.{ext}"), *mime)).collect()
}

/// `GET /api/avatar/{id}` —— 读取头像（登录用户可访问）
pub async fn get_avatar(
    State(state): State<SharedState>,
    Path(id): Path<i64>,
    _me: RequireUser,
) -> ApiResult<Response> {
    let dir = state.config.upload_dir().join("avatars");
    let db = read_db(&state);
    let user = db.users.iter().find(|u| u.id == id).ok_or_else(|| ApiError::not_found("用户不存在"))?;
    for (file, mime) in avatar_files(id, user.avatar.as_deref()) {
        if let Ok(bytes) = std::fs::read(dir.join(file)) {
            return Ok((
                [
                    (header::CONTENT_TYPE, mime),
                    (header::CACHE_CONTROL, "private, no-cache"),
                ],
                bytes,
            )
                .into_response());
        }
    }
    Err(ApiError::new(StatusCode::NOT_FOUND, "还没有头像"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_versions_preserve_legacy_names() {
        assert_eq!(avatar_files(7, Some("123"))[0].0, "7.jpg");
        let version = format!("{:032x}.webp", 42);
        assert_eq!(avatar_files(7, Some(&version)), vec![(format!("7.{version}"), "image/webp")]);
        assert!(avatar_files(7, Some("x.png")).is_empty());
    }

    #[test]
    fn birthday_format_is_checked() {
        assert!(ok_birthday("09-26"));
        assert!(ok_birthday("02-29"), "闰年的 2 月 29 日是合法生日");
        assert!(!ok_birthday("02-30"));
        assert!(!ok_birthday("13-01"));
        assert!(!ok_birthday("2026-09-26"));
        assert!(!ok_birthday("9-26"));
        assert!(!ok_birthday(""));
    }
}
