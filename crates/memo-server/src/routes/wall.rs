//! 留言墙路由（可选匿名）。
//!
//! 契约见 `docs/api-contract.md` §3.7 与 §7.13。
//!
//! 两条规矩贯穿本文件：
//! * **匿名时只有电教委员看得到真名**，其他人只看得到「匿名同学 + 代号」；
//! * **设备信息只给本人看** —— 匿名留言把设备露出来，匿名就白设了。

use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::Json;
use memo_core::auth;
use memo_core::model::{Db, DeviceInfo, User, WallPost, WallReply};
use memo_core::time;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};

use crate::auth::RequireUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::state::SharedState;

/// 主体限流：30 秒一条
const POST_COOLDOWN_MS: i64 = 30 * 1000;
/// 回复限流：20 秒一条（回复通常要连着说几句，所以比主体松一点）
const REPLY_COOLDOWN_MS: i64 = 20 * 1000;

/// `GET /api/wall`
pub async fn list(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let messages = {
        let db = read_db(&state);
        let mut posts: Vec<&WallPost> = db.wall.iter().collect();
        // 按 id 倒序（id 是自增的，等于发帖顺序）：
        // 按时间字符串排会因"月/日不补零"在跨月跨日时排错，新留言会被排到旧留言后面
        posts.sort_by(|a, b| b.id.cmp(&a.id));

        // 回复数一次扫完，别在 map 里为每条留言再 filter 一遍
        let mut counts: HashMap<i64, i64> = HashMap::new();
        for r in db.wall_replies.iter() {
            *counts.entry(r.post_id).or_insert(0) += 1;
        }
        posts
            .into_iter()
            .map(|p| wall_view(p, &me, &db, counts.get(&p.id).copied().unwrap_or(0)))
            .collect::<Vec<Value>>()
    };
    Ok(etag_json(&headers, json!({ "messages": messages })))
}

/// `GET /api/wall/:id` —— 留言详情（帖子 + 全部回复）
///
/// `routes/mod.rs` 里还没挂这条路由；等路由补上即可直接用。
#[allow(dead_code)]
pub async fn detail(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = id.trim().parse::<i64>().unwrap_or(i64::MIN);
    let body = {
        let db = read_db(&state);
        let Some(post) = db.wall.iter().find(|p| p.id == id) else {
            return Err(ApiError::not_found("留言不存在"));
        };
        let mut replies: Vec<&WallReply> = db.wall_replies.iter().filter(|r| r.post_id == id).collect();
        replies.sort_by_key(|r| r.id);
        let replies: Vec<Value> = replies
            .into_iter()
            .map(|r| wall_reply_view(r, &me, &db))
            .collect();
        json!({
            "post": wall_view(post, &me, &db, replies.len() as i64),
            "replies": replies,
            "replyCount": replies.len(),
        })
    };
    Ok(Json(body).into_response())
}

/// `POST /api/wall`
pub async fn create(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    headers: HeaderMap,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let content = body
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .chars()
        .take(500)
        .collect::<String>();
    if content.is_empty() {
        return Err(ApiError::bad_request("留言内容不能为空"));
    }
    let anonymous = bool_field(&body, "anonymous").unwrap_or(false);

    let device = device_of(&body, &headers);
    let links = parse_links(&content);
    // 频率限制（同一用户 30 秒内只能发一条）必须和 push 在同一个写锁里：
    // 先读一遍"最近一条"再另开写锁写入，两次并发提交会同时通过检查。
    // 时间戳也要用 local_naive_to_ms：created_at 是**本地**墙上时间，
    // 当成 UTC 解析会整整差 8 小时，限流要么永远不触发、要么永远触发。
    let saved = try_mutate_db(&state, |db| -> Result<i64, ApiError> {
        if let Some(last) = db
            .wall
            .iter()
            .filter(|m| m.user_id == me.id)
            .max_by_key(|m| m.id)
        {
            if let Some(ts) = time::parse_local_time(&last.created_at).map(time::local_naive_to_ms) {
                if time::now_ms() - ts < POST_COOLDOWN_MS {
                    return Err(ApiError::too_many("发得太快了，请 30 秒后再试"));
                }
            }
        }
        let id = db.next_id("wall");
        db.wall.push(WallPost {
            id,
            user_id: me.id,
            author: me.display_name.clone(),
            content: content.clone(),
            anonymous,
            device: Some(device.clone()),
            links: Some(links.clone()),
            created_at: time::now_str(),
            extra: Default::default(),
        });
        Ok(id)
    })?;
    let id = saved?;

    // 日志只留前 30 个字（匿名留言不记内容，只留"（匿名）"）
    let excerpt = if anonymous {
        "(匿名)".to_string()
    } else {
        content.chars().take(30).collect::<String>()
    };
    log(
        &state,
        &me.username,
        "add_wall",
        &format!("#{id}"),
        &format!("{excerpt} [{} · {}]", device.os, device.browser),
    );
    broadcast(&state, "wall");
    Ok(ok().into_response())
}

/// `DELETE /api/wall/:id`
pub async fn remove(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = id.trim().parse::<i64>().unwrap_or(i64::MIN);
    // 留言不存在也返回 ok（旧版就是这样，前端不用区分"没有"和"删掉了"）
    let owned = {
        let db = read_db(&state);
        match db.wall.iter().find(|p| p.id == id) {
            Some(p) => p.user_id == me.id || auth::user_level(&me) >= 1,
            None => return Ok(ok().into_response()),
        }
    };
    if !owned {
        return Err(ApiError::forbidden_with_message("只能删除自己的留言"));
    }

    mutate_db(&state, |db| {
        db.wall.retain(|p| p.id != id);
        // 回复跟着留言一起删：留言没了，回复就永远看不到、也删不掉，只会一直占地方
        db.wall_replies.retain(|r| r.post_id != id);
    })?;
    log(&state, &me.username, "del_wall", &format!("#{id}"), "");
    broadcast(&state, "wall");
    Ok(ok().into_response())
}

/// `POST /api/wall/:id/replies`
pub async fn reply(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    Path(id): Path<String>,
    headers: HeaderMap,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let id = id.trim().parse::<i64>().unwrap_or(i64::MIN);
    {
        let db = read_db(&state);
        if !db.wall.iter().any(|p| p.id == id) {
            return Err(ApiError::not_found("留言不存在"));
        }
    }
    let content = body
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .chars()
        .take(500)
        .collect::<String>();
    if content.is_empty() {
        return Err(ApiError::bad_request("回复内容不能为空"));
    }
    let anonymous = bool_field(&body, "anonymous").unwrap_or(false);

    let device = device_of(&body, &headers);
    // 每人 20 秒最多一条 —— 判定和写入同样放进一个写锁，并修掉时区偏差
    let saved = try_mutate_db(&state, |db| -> Result<i64, ApiError> {
        if let Some(last) = db
            .wall_replies
            .iter()
            .filter(|r| r.user_id == me.id)
            .max_by_key(|r| r.id)
        {
            if let Some(ts) = time::parse_local_time(&last.created_at).map(time::local_naive_to_ms) {
                if time::now_ms() - ts < REPLY_COOLDOWN_MS {
                    return Err(ApiError::too_many("回得太快了，请 20 秒后再试"));
                }
            }
        }
        let rid = db.next_id("wallReplies");
        db.wall_replies.push(WallReply {
            id: rid,
            post_id: id,
            user_id: me.id,
            author: me.display_name.clone(),
            content: content.clone(),
            anonymous,
            // 代号在发帖时存一份（主体是显示时现查）：改过代号也能对上当时的人
            anon_code: if anonymous {
                me.anon_code.clone().unwrap_or_default()
            } else {
                String::new()
            },
            device: Some(device.clone()),
            created_at: time::now_str(),
            extra: Default::default(),
        });
        Ok(rid)
    })?;
    let reply_id = saved?;

    let reply_count = {
        let db = read_db(&state);
        db.wall_replies.iter().filter(|r| r.post_id == id).count() as i64
    };
    let excerpt = if anonymous {
        "(匿名)".to_string()
    } else {
        content.chars().take(30).collect::<String>()
    };
    log(
        &state,
        &me.username,
        "add_wall_reply",
        &format!("#{id}/r{reply_id}"),
        &excerpt,
    );
    broadcast(&state, "wall");
    Ok(ok_with(json!({ "id": reply_id, "replyCount": reply_count })).into_response())
}

/// `DELETE /api/wall/:id/replies/:replyId`
pub async fn delete_reply(
    State(state): State<SharedState>,
    RequireUser(me): RequireUser,
    Path((id, reply_id)): Path<(String, String)>,
) -> ApiResult<Response> {
    let id = id.trim().parse::<i64>().unwrap_or(i64::MIN);
    let reply_id = reply_id.trim().parse::<i64>().unwrap_or(i64::MIN);
    // 回复不存在或不属于这条留言 → 也返回 ok（旧版行为）
    let owned = {
        let db = read_db(&state);
        match db.wall_replies.iter().find(|r| r.id == reply_id) {
            Some(r) if r.post_id == id => r.user_id == me.id || auth::user_level(&me) >= 1,
            _ => return Ok(ok().into_response()),
        }
    };
    if !owned {
        return Err(ApiError::forbidden_with_message("只能删除自己的回复"));
    }

    mutate_db(&state, |db| {
        db.wall_replies.retain(|r| r.id != reply_id);
    })?;
    log(
        &state,
        &me.username,
        "del_wall_reply",
        &format!("#{id}/r{reply_id}"),
        "",
    );
    broadcast(&state, "wall");
    Ok(ok().into_response())
}

// ---------------------------------------------------------------- 视图

/// 留言单条的对外结构
///
/// 抽成函数是必要的：详情接口要返回**同一份**结构，
/// 复制一遍早晚跟列表跑偏。
fn wall_view(post: &WallPost, me: &User, db: &Db, reply_count: i64) -> Value {
    let u = db.users.iter().find(|u| u.id == post.user_id);
    json!({
        "id": post.id,
        "content": post.content,
        "anonymous": post.anonymous,
        "author": wall_author_of(post.anonymous, u, me, &post.author),
        // 实名留言才给头像；匿名保持匿名，前端继续显示小图标
        "avatar": if post.anonymous { String::new() } else { u.map(avatar_url).unwrap_or_default() },
        // 代号单独给一份：前端要判断"哪些帖子是同一个人发的"时用得上（不暴露 userId）
        "anonCode": if post.anonymous {
            u.and_then(|u| u.anon_code.clone()).unwrap_or_default()
        } else {
            String::new()
        },
        "mine": post.user_id == me.id,
        "created_at": post.created_at,
        "device": wall_device_of(post.anonymous, post.user_id, me.id, post.device.as_ref()),
        // 正文里贴的链接自动识别成可播放的卡片 / 图片
        "links": post.links.clone().unwrap_or_default(),
        "replyCount": reply_count,
    })
}

/// 回复的对外结构：署名和设备可见性都跟留言主体走同一套规则
fn wall_reply_view(reply: &WallReply, me: &User, db: &Db) -> Value {
    let u = db.users.iter().find(|u| u.id == reply.user_id);
    json!({
        "id": reply.id,
        "postId": reply.post_id,
        "content": reply.content,
        "anonymous": reply.anonymous,
        "author": wall_author_of(reply.anonymous, u, me, &reply.author),
        // 实名回复才给头像，匿名规则跟留言主体一致
        "avatar": if reply.anonymous { String::new() } else { u.map(avatar_url).unwrap_or_default() },
        // 代号优先用发帖时存的（电教委员事后改了代号，旧回复仍能对上当时那个人）
        "anonCode": if reply.anonymous {
            if !reply.anon_code.is_empty() {
                reply.anon_code.clone()
            } else {
                u.and_then(|u| u.anon_code.clone()).unwrap_or_default()
            }
        } else {
            String::new()
        },
        "mine": reply.user_id == me.id,
        "created_at": reply.created_at,
        "device": wall_device_of(reply.anonymous, reply.user_id, me.id, reply.device.as_ref()),
    })
}

/// 匿名的署名规则 —— 留言主体和回复共用这一段
///
/// 匿名对所有人显示「匿名同学 + 代号」，**只有电教委员**看到真名
/// （后面缀个"（匿名）"，表示这条是匿名发的）。
/// 管理员和班主任看到的仍是代号 —— 他们不需要这个能力。
fn wall_author_of(anonymous: bool, u: Option<&User>, me: &User, fallback: &str) -> String {
    if !anonymous {
        // 匿名时不套用昵称：昵称是稳定的，一个人所有匿名发言都挂同一个昵称，
        // 等于把散落的匿名发言串成一条线，匿名就白设了
        let name = u.map(|u| display_name_at(u, "wall")).unwrap_or_default();
        return if name.is_empty() {
            fallback.to_string()
        } else {
            name
        };
    }
    if auth::has_position(me, "电教委员") {
        let real = u.map(|u| u.display_name.clone()).unwrap_or_default();
        let real = if real.is_empty() {
            fallback.to_string()
        } else {
            real
        };
        return format!("{real}（匿名）");
    }
    let code = u.and_then(|u| u.anon_code.clone()).unwrap_or_default();
    if code.is_empty() {
        "匿名同学".to_string()
    } else {
        format!("匿名同学 {code}")
    }
}

/// 设备信息只给本人看
fn wall_device_of(
    anonymous: bool,
    user_id: i64,
    me_id: i64,
    device: Option<&DeviceInfo>,
) -> Option<&DeviceInfo> {
    if anonymous && user_id != me_id {
        None
    } else {
        device
    }
}

// ---------------------------------------------------------------- 设备信息

/// 设备信息：优先用前端传来的
///
/// 前端能等 UA-CH（那是异步的），能分清 Windows 10/11、能认出伪装成 macOS 的 iPadOS ——
/// 这些从 User-Agent 头直接看不出来。前端没传（老页面、脚本调用）就退回按 UA 头猜。
/// 只用于展示，不参与任何权限判断。
fn device_of(body: &Value, headers: &HeaderMap) -> DeviceInfo {
    let dev = body.get("device");
    let os_in = dev
        .and_then(|d| d.get("os"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let browser_in = dev
        .and_then(|d| d.get("browser"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let ua = headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let (os, browser) = guess_device(ua);
    DeviceInfo {
        os: clean_device(os_in).unwrap_or(os),
        browser: clean_device(browser_in).unwrap_or(browser),
        extra: Default::default(),
    }
}

/// 客户端传上来的设备串是**不可信输入**：只保留可见字符（码点 32 起、且不等于 127），
/// 免得有人塞换行或控制字节在留言墙里搞乱渲染。
fn clean_device(v: &str) -> Option<String> {
    let out: String = v
        .chars()
        .filter(|c| (*c as u32) >= 32 && (*c as u32) != 127)
        .collect();
    let out = out.trim().chars().take(48).collect::<String>();
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// 按 UA 头兜底猜系统与浏览器
///
/// 识别错了没有安全后果（不做任何准入判断），所以不追求绝对精确。
fn guess_device(ua: &str) -> (String, String) {
    let os = if ua.contains("Windows NT 10.0") {
        "Windows 10/11".to_string()
    } else if ua.contains("Windows NT 6.3") {
        "Windows 8.1".to_string()
    } else if ua.contains("Windows NT 6.1") {
        "Windows 7".to_string()
    } else if ua.contains("Windows") {
        "Windows".to_string()
    } else if ua.contains("iPhone") || ua.contains("iPod") {
        format!("iOS {}", version_after(ua, "OS ", 2))
    } else if ua.contains("iPad") {
        format!("iPadOS {}", version_after(ua, "OS ", 2))
    } else if ua.contains("Android") {
        format!("Android {}", version_after(ua, "Android ", 2))
    } else if ua.contains("Mac OS X") || ua.contains("Macintosh") {
        // 10_15 是苹果从 Big Sur 起冻结的假版本号，真版本只有 UA-CH 里有
        let v = version_after(ua, "Mac OS X ", 2);
        if v.starts_with("10.") {
            "macOS".to_string()
        } else {
            format!("macOS {v}")
        }
    } else if ua.contains("CrOS") {
        "ChromeOS".to_string()
    } else if ua.contains("Linux") {
        "Linux".to_string()
    } else {
        "未知系统".to_string()
    };

    // 浏览器顺序要紧：Edge、OPR 的 UA 里都含 Chrome，Chrome 里又含 Safari
    let browser = if ua.contains("Electron/") {
        "班级平台客户端".to_string()
    } else if let Some(v) = first_version(ua, &["Edg/", "Edge/", "EdgA/", "EdgiOS/"]) {
        format!("Edge {v}")
    } else if let Some(v) = first_version(ua, &["OPR/"]) {
        format!("Opera {v}")
    } else if let Some(v) = first_version(ua, &["MicroMessenger/"]) {
        format!("微信 {v}")
    } else if let Some(v) = first_version(ua, &["QQBrowser/"]) {
        format!("QQ浏览器 {v}")
    } else if let Some(v) = first_version(ua, &["UCBrowser/"]) {
        format!("UC浏览器 {v}")
    } else if let Some(v) = first_version(ua, &["SamsungBrowser/"]) {
        format!("三星浏览器 {v}")
    } else if let Some(v) = first_version(ua, &["Firefox/"]) {
        format!("Firefox {v}")
    } else if let Some(v) = first_version(ua, &["CriOS/"]) {
        format!("Chrome {v}")
    } else if let Some(v) = first_version(ua, &["Chrome/"]) {
        format!("Chrome {v}")
    } else if ua.contains("Version/") && ua.contains("Safari") {
        format!("Safari {}", major_version(ua, "Version/"))
    } else if let Some(v) = first_version(ua, &["MSIE "]) {
        format!("IE {v}")
    } else if ua.contains("Safari/") {
        "Safari".to_string()
    } else {
        "未知浏览器".to_string()
    };
    (os, browser)
}

/// 取 UA 里某个标记之后的主版本号（只取第一段，如 "141.0" → "141"）
fn major_version(ua: &str, marker: &str) -> String {
    first_version(ua, &[marker]).unwrap_or_default()
}

/// 在 UA 里找第一个命中的标记，取其后的主版本号
fn first_version(ua: &str, markers: &[&str]) -> Option<String> {
    for marker in markers {
        let Some(pos) = ua.find(marker) else {
            continue;
        };
        let rest = &ua[pos + marker.len()..];
        let ver: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let major = ver.split('.').next().unwrap_or("").to_string();
        if !major.is_empty() {
            return Some(major);
        }
    }
    None
}

/// 取 UA 里某个标记之后的版本号，最多 `parts` 段（`17_1` → `17.1`）
fn version_after(ua: &str, marker: &str, parts: usize) -> String {
    let Some(pos) = ua.find(marker) else {
        return String::new();
    };
    let rest = &ua[pos + marker.len()..];
    let raw: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '_')
        .collect();
    raw.split(['.', '_'])
        .take(parts)
        .collect::<Vec<_>>()
        .join(".")
}

// ---------------------------------------------------------------- 链接识别

/// 消息/留言里的链接识别。
///
/// **安全红线**：绝不对用户填的网址做 iframe。做法是"认出平台 → 只取 ID →
/// 嵌入地址由我们自己拼"。ID 只允许数字/字母，拼出来的地址不可能被做成钓鱼页。
/// 认不出来的平台一律只当普通链接显示，不给嵌入。
struct LinkKind {
    platform: &'static str,
    name: &'static str,
    kind: &'static str,
    re: Regex,
}

static NETEASE: Lazy<LinkKind> = Lazy::new(|| LinkKind {
    platform: "netease",
    name: "网易云音乐",
    kind: "audio",
    re: Regex::new(r"(?i)music\.163\.com/(?:#/)?(?:song|m/song)\?[^#\s]*?\bid=(\d+)").unwrap(),
});

static QQMUSIC: Lazy<LinkKind> = Lazy::new(|| LinkKind {
    platform: "qqmusic",
    name: "QQ音乐",
    kind: "audio",
    re: Regex::new(r"(?i)y\.qq\.com/n/ryqq/songDetail/([A-Za-z0-9]+)").unwrap(),
});

static BILIBILI: Lazy<LinkKind> = Lazy::new(|| LinkKind {
    platform: "bilibili",
    name: "哔哩哔哩",
    kind: "video",
    re: Regex::new(r"(?i)bilibili\.com/video/(BV[A-Za-z0-9]{8,12})").unwrap(),
});

static LINK_KINDS: Lazy<Vec<&'static LinkKind>> =
    Lazy::new(|| vec![&NETEASE, &QQMUSIC, &BILIBILI]);

/// 图片只认"以图片后缀结尾"的地址。
/// 不认后缀的话，任何网址都能塞进 `<img>`，变成给别人挂追踪像素的口子。
static IMG_IN_TEXT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?i)https?://[^\s<>"']+\.(?:png|jpe?g|gif|webp|bmp)(?:\?[^\s<>"']*)?"#).unwrap()
});

static URL_IN_TEXT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)https?://[^\s<>"'）)】]+"#).unwrap());

/// 解析正文里的链接，最多保留 3 个
///
/// 悄悄话那边也用同一套规则（见 `routes::message`），所以这里是 `pub`。
pub fn parse_links(text: &str) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut used: Vec<String> = Vec::new();

    let push = |out: &mut Vec<Value>, used: &mut Vec<String>, item: Value| {
        let url = item.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if used.iter().any(|u| *u == url) {
            return;
        }
        used.push(url);
        if out.len() < 3 {
            out.push(item); // 最多识别 3 个，多了刷屏
        }
    };

    for p in LINK_KINDS.iter() {
        for cap in p.re.captures_iter(text) {
            let Some(m) = cap.get(1) else { continue };
            let id = m.as_str();
            let (embed, href) = embed_and_href(p.platform, id);
            push(
                &mut out,
                &mut used,
                json!({
                    "kind": p.kind,
                    "platform": p.platform,
                    "name": p.name,
                    "id": id,
                    "embed": embed,
                    "href": href,
                    "url": cap.get(0).map(|m| m.as_str()).unwrap_or(""),
                }),
            );
        }
    }

    for m in IMG_IN_TEXT.find_iter(text) {
        push(
            &mut out,
            &mut used,
            json!({ "kind": "image", "url": m.as_str() }),
        );
    }

    for m in URL_IN_TEXT.find_iter(text) {
        let u = m.as_str();
        /* 已经被识别成歌曲/视频/图片的，不要再挂一条"普通链接"。
         * 两边的正则截取范围不完全一样（识别平台时匹配的是片段，这里匹配的是完整 URL），
         * 所以不能只靠 url 相等去重，得看谁包含谁。 */
        let covered = out.iter().any(|o| {
            let kind = o.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            let ou = o.get("url").and_then(|v| v.as_str()).unwrap_or("");
            kind != "link" && (u.contains(ou) || ou.contains(u))
        });
        if !covered {
            push(&mut out, &mut used, json!({ "kind": "link", "url": u }));
        }
    }
    out
}

/// 平台的嵌入地址与跳转地址（由我们自己拼，不碰用户填的原文）
fn embed_and_href(platform: &str, id: &str) -> (String, String) {
    match platform {
        "netease" => (
            format!("https://music.163.com/outchain/player?type=2&id={id}&auto=0&height=66"),
            format!("https://music.163.com/#/song?id={id}"),
        ),
        "qqmusic" => (
            format!("https://i.y.qq.com/n2/m/outchain/player/index.html?songid={id}"),
            format!("https://y.qq.com/n/ryqq/songDetail/{id}"),
        ),
        "bilibili" => (
            format!("https://player.bilibili.com/player.html?bvid={id}&autoplay=0&high_quality=1"),
            format!("https://www.bilibili.com/video/{id}"),
        ),
        _ => (String::new(), String::new()),
    }
}
