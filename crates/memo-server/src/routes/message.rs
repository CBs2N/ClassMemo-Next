//! 悄悄话（私信）路由。
//!
//! 契约见 `docs/api-contract.md` §3.8。
//!
//! 三条设计要点（都是用户拍板的，改之前先想清楚）：
//!   1. 电教委员**看不到**正常对话，只有被举报的那条才会提交给他 ——
//!      数据层就不提供"查全部私信"的口子，这是这个功能能不能被信任的分水岭；
//!   2. 匿名是**按会话**分的：一个会话要么全程匿名、要么全程实名，
//!      否则"先匿名说一句、再实名回一句"会把之前的匿名记录全部暴露；
//!   3. 会话 id 用不可反推的 HMAC，不暴露对方 userId ——
//!      否则收件人拿 id 去用户列表一查就知道是谁发的。
//!
//! 正文在磁盘上是**密文**（配了私聊密钥时）。旧版把"加密/解密"放在 store 层，
//! 这里放在路由层：读出来时解密、存进去时加密，**解密失败一律报错**，
//! 绝不退回明文或空内容。

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::TimeZone;
use hmac::{Hmac, Mac};
use memo_core::auth::has_position;
use memo_core::crypto::DmKey;
use memo_core::model::{Db, Message, User};
use memo_core::time;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use sha2::Sha256;

use crate::auth::{RequireElecAdmin, RequireUser};
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::routes::social::{blocked_ids, is_blocked_by, is_mutual, truthy};
use crate::state::SharedState;

// ---------------------------------------------------------------- 常量

/// 同一会话内两条消息的最小间隔（毫秒）
const SEND_INTERVAL_MS: i64 = 2000;
/// 每人每天最多发多少条悄悄话
const DAILY_SEND_LIMIT: usize = 200;
/// 一次导入最多多少条
const IMPORT_MAX: usize = 2000;
/// 会话 id / 路径参数的长度上限
const THREAD_MAX_LEN: usize = 32;

// ---------------------------------------------------------------- 链接识别

/// 消息里的链接识别。
///
/// **安全红线**：绝不对用户填的网址做 iframe。做法是"认出平台 → 只取 ID →
/// 嵌入地址由我们自己拼"。ID 只允许数字/字母，拼出来的地址不可能被做成钓鱼页。
/// 认不出来的平台一律只当普通链接显示，不给嵌入。
///
/// 正则与 embed/href 模板逐字照抄旧版 `server.js` 的 `LINK_KINDS`。
struct LinkKind {
    platform: &'static str,
    name: &'static str,
    kind: &'static str,
    re: Regex,
    embed: fn(&str) -> String,
    href: fn(&str) -> String,
}

static NETEASE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)music\.163\.com/(?:#/)?(?:song|m/song)\?[^#\s]*?\bid=(\d+)").unwrap()
});
static QQMUSIC_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)y\.qq\.com/n/ryqq/songDetail/([A-Za-z0-9]+)").unwrap());
static BILIBILI_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)bilibili\.com/video/(BV[A-Za-z0-9]{8,12})").unwrap());
/// 图片只认"以图片后缀结尾"的地址。不认后缀的话，任何网址都能塞进 `<img>`，
/// 变成给别人挂追踪像素的口子。
static IMG_IN_TEXT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?i)https?://[^\s<>"']+\.(?:png|jpe?g|gif|webp|bmp)(?:\?[^\s<>"']*)?"#).unwrap()
});
static URL_IN_TEXT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)https?://[^\s<>"'）)】]+"#).unwrap());

static LINK_KINDS: Lazy<Vec<LinkKind>> = Lazy::new(|| {
    vec![
        LinkKind {
            platform: "netease",
            name: "网易云音乐",
            kind: "audio",
            re: NETEASE_RE.clone(),
            embed: |id| {
                format!("https://music.163.com/outchain/player?type=2&id={id}&auto=0&height=66")
            },
            href: |id| format!("https://music.163.com/#/song?id={id}"),
        },
        LinkKind {
            platform: "qqmusic",
            name: "QQ音乐",
            kind: "audio",
            re: QQMUSIC_RE.clone(),
            embed: |id| {
                format!("https://i.y.qq.com/n2/m/outchain/player/index.html?songid={id}")
            },
            href: |id| format!("https://y.qq.com/n/ryqq/songDetail/{id}"),
        },
        LinkKind {
            platform: "bilibili",
            name: "哔哩哔哩",
            kind: "video",
            re: BILIBILI_RE.clone(),
            embed: |id| {
                format!("https://player.bilibili.com/player.html?bvid={id}&autoplay=0&high_quality=1")
            },
            href: |id| format!("https://www.bilibili.com/video/{id}"),
        },
    ]
});

/// 识别消息正文里的链接，最多 3 个。
///
/// 识别顺序与旧版一致：先认平台（歌曲/视频），再认图片，最后兜底当普通链接。
pub fn parse_links(text: &str) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut used: HashSet<String> = HashSet::new();

    for p in LINK_KINDS.iter() {
        for caps in p.re.captures_iter(text) {
            let Some(m) = caps.get(1) else { continue };
            let id = m.as_str().to_string();
            push_link(
                &mut out,
                &mut used,
                json!({
                    "kind": p.kind,
                    "platform": p.platform,
                    "name": p.name,
                    "id": id,
                    "embed": (p.embed)(&id),
                    "href": (p.href)(&id),
                    "url": caps.get(0).map(|m| m.as_str()).unwrap_or(""),
                }),
            );
        }
    }

    for m in IMG_IN_TEXT.find_iter(text) {
        push_link(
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
            o.get("kind").and_then(|k| k.as_str()) != Some("link")
                && o.get("url")
                    .and_then(|x| x.as_str())
                    .map(|ou| u.contains(ou) || ou.contains(u))
                    .unwrap_or(false)
        });
        if !covered {
            push_link(&mut out, &mut used, json!({ "kind": "link", "url": u }));
        }
    }

    out
}

/// 塞一条链接（去重 + 最多 3 条）
fn push_link(out: &mut Vec<Value>, used: &mut HashSet<String>, item: Value) {
    let Some(url) = item.get("url").and_then(|u| u.as_str()) else {
        return;
    };
    if used.contains(url) {
        return;
    }
    used.insert(url.to_string());
    if out.len() < 3 {
        out.push(item);
    }
}

// ---------------------------------------------------------------- 会话 id

/// 会话 id：`HMAC-SHA256(SESSION_SECRET, [a,b].sort().join('-') + '|' + (anon?'anon':'real'))`
/// 的前 16 位十六进制。
///
/// **不能改 `SESSION_SECRET`** —— 改了所有历史悄悄话会话 id 都失效，
/// 历史记录再也找不回来。
pub fn thread_id_of(secret: &str, a: i64, b: i64, anonymous: bool) -> String {
    let mut pair = [a.to_string(), b.to_string()];
    pair.sort();
    let payload = format!(
        "{}|{}",
        pair.join("-"),
        if anonymous { "anon" } else { "real" }
    );
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .expect("HMAC 接受任意长度的密钥");
    mac.update(payload.as_bytes());
    hex::encode(mac.finalize().into_bytes())[..16].to_string()
}

// ---------------------------------------------------------------- 加解密

/// 消息的明文视图
struct Plain {
    text: String,
    links: Vec<Value>,
    report_reason: String,
}

/// 字段的 AAD：把密文绑死在"这条消息的这个字段"上，
/// 密文被搬到别的消息上就解不开。
fn field_aad(m: &Message, field: &str) -> String {
    let id = m.id.to_string();
    let from = m.from.to_string();
    let to = m.to.to_string();
    DmKey::aad(&["dm", &id, &from, &to, m.thread.as_str(), field])
}

/// 读出消息的明文字段（磁盘上可能是密文）。
///
/// **解密失败一律报错**，绝不退回明文、也不给空内容冒充成功。
fn decrypt_message(state: &SharedState, m: &Message) -> ApiResult<Plain> {
    let has_envelope = m.enc.is_some() || m.enc_links.is_some() || m.enc_report.is_some();
    if !has_envelope {
        // 加密上线前写的明文消息，原样读
        return Ok(Plain {
            text: m.text.clone().unwrap_or_default(),
            links: m.links.clone().unwrap_or_default(),
            report_reason: m.report_reason.clone().unwrap_or_default(),
        });
    }
    let Some(key) = state.dm_key.as_ref() else {
        return Err(ApiError::internal("私聊加密密钥不可用，无法解密"));
    };

    let text = match &m.enc {
        Some(env) => key.decrypt(env, &field_aad(m, "text")).map_err(|e| {
            tracing::error!("[悄悄话] 消息 {} 正文解密失败：{e}", m.id);
            ApiError::internal("私聊内容解密失败")
        })?,
        None => m.text.clone().unwrap_or_default(),
    };
    let links = match &m.enc_links {
        Some(env) => {
            let raw = key.decrypt(env, &field_aad(m, "links")).map_err(|e| {
                tracing::error!("[悄悄话] 消息 {} 链接解密失败：{e}", m.id);
                ApiError::internal("私聊内容解密失败")
            })?;
            serde_json::from_str::<Vec<Value>>(&raw).unwrap_or_default()
        }
        None => m.links.clone().unwrap_or_default(),
    };
    let report_reason = match &m.enc_report {
        Some(env) => key.decrypt(env, &field_aad(m, "report")).map_err(|e| {
            tracing::error!("[悄悄话] 消息 {} 举报原因解密失败：{e}", m.id);
            ApiError::internal("私聊内容解密失败")
        })?,
        None => m.report_reason.clone().unwrap_or_default(),
    };

    Ok(Plain {
        text,
        links,
        report_reason,
    })
}

/// 把消息的明文字段换成密文（落盘形态）。
///
/// 没配私聊密钥时**保持明文**（与旧版的明文模式一致）。
fn encrypt_body(state: &SharedState, m: &mut Message) -> ApiResult<()> {
    // 密钥缺失时**绝不降级明文**：悄悄话内容属于最高敏感级别，
    // 宁可整条拒绝（503）也不能把它写进 store。
    let Some(key) = state.dm_key.as_ref() else {
        return Err(ApiError::new(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "私聊加密不可用：服务器缺少 DM 加密密钥，已拒绝以明文写入",
        ));
    };
    if let Some(text) = m.text.take() {
        let aad = field_aad(m, "text");
        let env = key
            .encrypt(&text, &aad)
            .map_err(|_| ApiError::internal("私聊内容加密失败"))?;
        m.enc = Some(env);
    }
    if let Some(links) = m.links.take() {
        let raw = serde_json::to_string(&links).unwrap_or_else(|_| "[]".to_string());
        let aad = field_aad(m, "links");
        let env = key
            .encrypt(&raw, &aad)
            .map_err(|_| ApiError::internal("私聊内容加密失败"))?;
        m.enc_links = Some(env);
    }
    Ok(())
}

/// 只把举报原因换成密文（正文不动 —— 正文入库时就已经是密文了）。
fn encrypt_report(state: &SharedState, m: &mut Message) -> ApiResult<()> {
    // 举报原因同样可能含隐私内容，密钥缺失时拒绝写入而不是明文落库
    let Some(key) = state.dm_key.as_ref() else {
        return Err(ApiError::new(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "私聊加密不可用：服务器缺少 DM 加密密钥，已拒绝以明文写入举报原因",
        ));
    };
    let Some(reason) = m.report_reason.take() else {
        return Ok(());
    };
    let aad = field_aad(m, "report");
    let env = key
        .encrypt(&reason, &aad)
        .map_err(|_| ApiError::internal("私聊内容加密失败"))?;
    m.enc_report = Some(env);
    Ok(())
}

// ---------------------------------------------------------------- 小工具

/// 消息是否已读。
///
/// 旧版落盘用的是 `read_at`，而 core 的结构体字段被序列化成了 `readAt`
/// —— 老数据里的 `read_at` 会落进 `extra`。两边都看一眼，
/// 免得历史消息一律显示成"未读"。
fn is_read(m: &Message) -> bool {
    if m.read_at.is_some() {
        return true;
    }
    matches!(m.extra.get("read_at"), Some(v) if !v.is_null())
}

/// 标记已读（`read_at` 与 `extra` 里可能存在的旧键一起更新）。
fn set_read_at(m: &mut Message, at: &str) {
    m.read_at = Some(at.to_string());
    if let Some(v) = m.extra.get_mut("read_at") {
        *v = Value::String(at.to_string());
    }
}

/// 某条消息是不是已经被"我这边"删掉了
fn deleted_for_me(m: &Message, uid: i64) -> bool {
    m.deleted_by
        .as_ref()
        .map(|v| v.contains(&uid))
        .unwrap_or(false)
}

/// 一个会话里的全部消息（按 id 升序）
fn thread_messages<'a>(db: &'a Db, thread: &str) -> Vec<&'a Message> {
    let mut out: Vec<&Message> = db.messages.iter().filter(|m| m.thread == thread).collect();
    out.sort_by_key(|m| m.id);
    out
}

/// 时间戳落在哪一天（本地时区）
fn ymd_of_ts(ts: i64) -> String {
    chrono::Local
        .timestamp_millis_opt(ts)
        .single()
        .map(time::ymd)
        .unwrap_or_default()
}

/// 新建一条待入库的消息
fn new_message(
    id: i64,
    from: i64,
    to: i64,
    thread: &str,
    text: &str,
    anonymous: bool,
    ts: i64,
) -> Message {
    Message {
        id,
        from,
        to,
        thread: thread.to_string(),
        text: Some(text.to_string()),
        links: Some(parse_links(text)),
        report_reason: None,
        enc: None,
        enc_links: None,
        enc_report: None,
        anonymous,
        read_at: None,
        ts,
        deleted_by: None,
        reported: None,
        reported_by: None,
        reported_at: None,
        imported: None,
        created_at: time::now_str(),
        extra: Default::default(),
    }
}

/// 把收到的消息标记成已读
fn mark_read(db: &mut Db, ids: &[i64]) {
    if ids.is_empty() {
        return;
    }
    let now = time::now_str();
    for m in &mut db.messages {
        if ids.contains(&m.id) && !is_read(m) {
            set_read_at(m, &now);
        }
    }
}

// ---------------------------------------------------------------- 路由

/// `GET /api/messages/contacts` —— 联系人列表
///
/// 未完成首次设置的人（还没选职位、没改密码）不给别人发悄悄话的机会：
/// 这种账号多半是刚建出来还没发下去的，出现在收件人里只会让人发消息给"空气"。
pub async fn contacts(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let db = read_db(&state);
    let mine = blocked_ids(&user);
    // 按学号排序（与旧版 store.allUsers() 一致）。老版联系人就是这个顺序，
    // 改成按 id 排会让全班看到的名字次序整体变一遍。
    let mut list: Vec<&memo_core::model::User> = db
        .users
        .iter()
        .filter(|u| u.id != user.id && u.first_login == 0)
        .collect();
    list.sort_by_key(|u| {
        let sid = u.student_id.trim();
        // 学号能解析成数字就按数值排；解析不了（空号、非数字）一律排到最后
        match sid.parse::<i64>() {
            Ok(n) => (0i64, n, u.id),
            Err(_) => (1i64, i64::MAX, u.id),
        }
    });
    let users: Vec<Value> = list
        .into_iter()
        .map(|u| {
            json!({
                // 名字和会话里保持一致（开了昵称开关就给昵称）；昵称另外单独给一份，前端搜索要用
                "id": u.id,
                "name": display_name_at(u, "dm"),
                "avatar": avatar_url(u),
                "nickname": u.nickname.clone().unwrap_or_default(),
                "position": u.position.clone().unwrap_or_default(),
                // 我拉黑了对方 → 前端显示"已拉黑"并禁止发送
                "blocked": mine.contains(&u.id),
                // 对方拉黑了我 → 不告诉我是谁拉黑的，只标记"发不过去"，避免互相报复
                "blockedMe": is_blocked_by(u, &user),
            })
        })
        .collect();
    Ok(Json(json!({
        "users": users,
        "me": { "id": user.id, "name": user.display_name },
    }))
    .into_response())
}

/// `GET /api/messages` —— 会话列表（每个会话的最后一条 + 未读数）
pub async fn list(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let mut rows: Vec<(i64, Value)> = Vec::new();
    {
        let db = read_db(&state);
        let mut by_thread: HashMap<String, Vec<&Message>> = HashMap::new();
        for m in db.messages.iter() {
            if m.from != user.id && m.to != user.id {
                continue;
            }
            // 我删掉的那部分不再出现在我的会话列表里
            if deleted_for_me(m, user.id) {
                continue;
            }
            by_thread.entry(m.thread.clone()).or_default().push(m);
        }
        for (thread, mut msgs) in by_thread {
            msgs.sort_by_key(|m| m.id);
            let Some(last) = msgs.last().copied() else {
                continue;
            };
            let other_id = if last.from == user.id { last.to } else { last.from };
            let other = db.users.iter().find(|u| u.id == other_id);
            let plain = decrypt_message(&state, last)?;
            let unread = msgs
                .iter()
                .filter(|m| m.to == user.id && !is_read(m))
                .count();
            let anonymous = last.anonymous;
            /* 匿名会话对收件人显示"匿名同学"（匿名会话不套昵称 —— 匿名就该是匿名的）；
             * 发件人自己当然知道对面是谁，实名会话跟着昵称开关走 */
            let name = if anonymous && last.to == user.id {
                "匿名同学".to_string()
            } else {
                match other {
                    Some(o) => display_name_at(o, "dm"),
                    None => "已注销".to_string(),
                }
            };
            let preview: String = plain.text.chars().take(40).collect();
            rows.push((
                last.ts,
                json!({
                    "thread": thread,
                    "name": name,
                    // 匿名对收件人不给头像，实名会话才带出对方头像
                    "avatar": if anonymous && last.to == user.id { String::new() } else { other.map(avatar_url).unwrap_or_default() },
                    "anonymous": anonymous,
                    "mine": last.from == user.id,
                    "preview": preview,
                    "unread": unread,
                    "at": last.created_at,
                    "ts": last.ts,
                }),
            ));
        }
    }
    // 新的会话排前面
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    let unread: i64 = rows
        .iter()
        .map(|(_, v)| v.get("unread").and_then(|u| u.as_i64()).unwrap_or(0))
        .sum();
    let threads: Vec<Value> = rows.into_iter().map(|(_, v)| v).collect();
    Ok(Json(json!({ "threads": threads, "unread": unread })).into_response())
}

/// `GET /api/messages/unread` —— 未读红点数
pub async fn unread(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let db = read_db(&state);
    let n = db
        .messages
        .iter()
        .filter(|m| m.to == user.id && !is_read(m) && !deleted_for_me(m, user.id))
        .count();
    Ok(Json(json!({ "unread": n })).into_response())
}

/// `GET /api/messages/thread/:thread` —— 一个会话的完整消息
pub async fn thread(
    State(state): State<SharedState>,
    Path(thread): Path<String>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let thread = clip_thread(&thread);
    // 先取快照：旧版在标记已读之前就把消息复制了一份，
    // 所以"刚标记已读"的那些消息这次仍然显示为未读。
    let (other, other_id, msgs) = {
        let db = read_db(&state);
        let all = thread_messages(&db, &thread);
        if all.is_empty() || !all.iter().any(|m| m.from == user.id || m.to == user.id) {
            return Err(ApiError::not_found("会话不存在"));
        }
        // 删过的消息对我不可见：我全删过就等于这个会话不存在
        let msgs: Vec<Message> = all
            .iter()
            .copied()
            .filter(|m| !deleted_for_me(m, user.id))
            .cloned()
            .collect();
        if msgs.is_empty() {
            return Err(ApiError::not_found("会话不存在"));
        }
        let other_id = if msgs[0].from == user.id {
            msgs[0].to
        } else {
            msgs[0].from
        };
        let other = db.users.iter().find(|u| u.id == other_id).cloned();
        (other, other_id, msgs)
    };

    // 我收到的都算已读
    let to_mark: Vec<i64> = msgs
        .iter()
        .filter(|m| m.to == user.id && !is_read(m))
        .map(|m| m.id)
        .collect();
    let first = &msgs[0];
    let anon_to_me = first.anonymous && first.to == user.id;
    let (anonymous, blocked, blocked_me, other_name, can_reveal) = {
        /* 匿名会话默认一律显示"匿名同学"，电教委员也一样 ——
         * 真名只能通过 POST /reveal 单独换，这里绝不顺手带出去。
         * canReveal 只是告诉前端"可以显示那个按钮"，不含任何身份信息。 */
        let can_reveal = anon_to_me && has_position(&user, "电教委员") && other.is_some();
        let other_name = if first.anonymous || anon_to_me {
            "匿名同学".to_string()
        } else {
            match &other {
                Some(o) => display_name_at(o, "dm"),
                None => "已注销".to_string(),
            }
        };
        let blocked_me = other.as_ref().map(|o| is_blocked_by(o, &user)).unwrap_or(false);
        (
            first.anonymous,
            // 我把对方拉黑了 → 发不出去
            blocked_ids(&user).contains(&other_id),
            blocked_me,
            other_name,
            can_reveal,
        )
    };

    let mut list: Vec<Value> = Vec::new();
    for m in &msgs {
        let plain = decrypt_message(&state, m)?;
        let avatar = if m.from == user.id {
            avatar_url(&user)
        } else if anonymous || anon_to_me {
            // 匿名会话里不能把对方头像漏出去
            String::new()
        } else {
            other.as_ref().map(avatar_url).unwrap_or_default()
        };
        list.push(json!({
            "id": m.id,
            "mine": m.from == user.id,
            "text": plain.text,
            "at": m.created_at,
            "avatar": avatar,
            "read": is_read(m),
            // 导入进来的历史消息：前端挂个「已导入」标记
            "imported": m.imported.unwrap_or(false),
            "links": plain.links,
        }));
    }

    // 完整读出所有消息后再更新已读；写入失败不能返回成功。
    if !to_mark.is_empty() {
        mutate_db(&state, |db| mark_read(db, &to_mark))?;
    }
    Ok(Json(json!({
        "thread": thread,
        "anonymous": anonymous,
        // 对方把我拉黑了：还能看历史，但发不出去，得让前端说清楚为什么
        "blocked": blocked,
        "blockedMe": blocked_me,
        "otherName": other_name,
        "otherAvatar": if anonymous || anon_to_me { String::new() } else { other.as_ref().map(avatar_url).unwrap_or_default() },
        "canReveal": can_reveal,
        "messages": list,
    }))
    .into_response())
}

/// `POST /api/messages` —— 新开一个会话
pub async fn send(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    // 没有密钥就不写库：降级成明文存悄悄话比功能不可用更糟
    if !state.dm_ready() {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "私聊加密不可用：服务器缺少 DM 加密密钥，已暂停私聊写入",
        ));
    }
    let to_id = i64_field(&body, "to").unwrap_or(0);
    let text: String = str_field(&body, "text").chars().take(1000).collect();
    if to_id == 0 {
        return Err(ApiError::bad_request("请选择收件人"));
    }
    if text.is_empty() {
        return Err(ApiError::bad_request("内容不能为空"));
    }
    if to_id == user.id {
        return Err(ApiError::bad_request("不能给自己发悄悄话"));
    }
    let to = {
        let db = read_db(&state);
        db.users.iter().find(|u| u.id == to_id).cloned()
    };
    let Some(to) = to else {
        return Err(ApiError::not_found("收件人不存在"));
    };
    deliver_message(
        &state,
        &user,
        &to,
        &text,
        truthy(body.get("anonymous")),
        &[],
    )
}

/// `POST /api/messages/thread/:thread` —— 在已有会话里回复
///
/// 匿名属性跟着会话走，**不接受前端改写** —— 否则"先匿名再实名"会把之前的匿名全暴露。
pub async fn send_to_thread(
    State(state): State<SharedState>,
    Path(thread): Path<String>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    // 回复走的是同一条写库路径，密钥缺失同样拒绝
    if !state.dm_ready() {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "私聊加密不可用：服务器缺少 DM 加密密钥，已暂停私聊写入",
        ));
    }
    let thread = clip_thread(&thread);
    let (other, anonymous) = {
        let db = read_db(&state);
        let all = thread_messages(&db, &thread);
        if all.is_empty() || !all.iter().any(|m| m.from == user.id || m.to == user.id) {
            return Err(ApiError::not_found("会话不存在"));
        }
        /* 删过的消息我看不到：对方是谁、匿不匿名都按"还看得见的那些"判。
         * 我全删过时回退到全部消息 —— 会话 id 是双方的 HMAC，取出的仍是同一个人。 */
        let visible: Vec<&Message> = all
            .iter()
            .copied()
            .filter(|m| !deleted_for_me(m, user.id))
            .collect();
        let base = if visible.is_empty() { &all } else { &visible };
        let other_id = if base[0].from == user.id {
            base[0].to
        } else {
            base[0].from
        };
        let other = db.users.iter().find(|u| u.id == other_id).cloned();
        (other, base[0].anonymous)
    };
    let text: String = str_field(&body, "text").chars().take(1000).collect();
    if text.is_empty() {
        return Err(ApiError::bad_request("内容不能为空"));
    }
    let Some(other) = other else {
        return Err(ApiError::not_found("对方账号已注销"));
    };

    // 都回复了，说明肯定看过前面的内容 —— 顺手标已读
    let to_mark: Vec<i64> = {
        let db = read_db(&state);
        thread_messages(&db, &thread)
            .iter()
            .filter(|m| m.to == user.id && !is_read(m) && !deleted_for_me(m, user.id))
            .map(|m| m.id)
            .collect()
    };
    deliver_message(&state, &user, &other, &text, anonymous, &to_mark)
}

/// 真正落地一条悄悄话（新开会话和回复都走这里）
fn deliver_message(
    state: &SharedState,
    me: &User,
    to: &User,
    text: &str,
    anonymous: bool,
    to_mark: &[i64],
) -> ApiResult<Response> {
    // 我拉黑了对方 → 不能发；对方拉黑了我 → 也不暴露"被拉黑"，统一说发送失败
    if blocked_ids(me).contains(&to.id) {
        return Err(ApiError::forbidden_with_message("你把对方拉黑了，先解除才能发"));
    }
    if is_blocked_by(to, me) {
        return Err(ApiError::forbidden_with_message("消息发送失败"));
    }

    let thread = thread_id_of(&state.config.session_secret, me.id, to.id, anonymous);

    /* 限流：聊天要能连着说，所以间隔不能像留言墙那样 30 秒；
     * 但也不能没有 —— 防的是"按住回车刷屏"。
     * 只有**互相加了好友**的两个人完全免掉：单向好友不算，
     * 否则把全班挨个加一遍就等于拿到无限发消息的通行证。 */
    let now = time::now_ms();
    if !is_mutual(me, to) {
        let today = time::today_ymd();
        let (last_same, today_count) = {
            let db = read_db(state);
            let mine: Vec<&Message> = db.messages.iter().filter(|m| m.from == me.id).collect();
            let last_same = mine
                .iter()
                .filter(|m| m.thread == thread)
                .max_by_key(|m| m.id)
                .map(|m| m.ts)
                .unwrap_or(0);
            let today_count = mine
                .iter()
                .filter(|m| ymd_of_ts(m.ts) == today)
                .count();
            (last_same, today_count)
        };
        if last_same != 0 && now - last_same < SEND_INTERVAL_MS {
            return Err(ApiError::too_many("发得太快了，缓一下"));
        }
        if today_count >= DAILY_SEND_LIMIT {
            return Err(ApiError::too_many("今天发的悄悄话太多了（上限 200 条）"));
        }
    }

    let msg = try_mutate_db(state, |db| -> ApiResult<Message> {
        let id = db.next_id("messages");
        let mut m = new_message(id, me.id, to.id, &thread, text, anonymous, now);
        encrypt_body(state, &mut m)?;
        // 回复和已读状态一起提交，发送失败不会单独清掉未读消息。
        mark_read(db, to_mark);
        db.messages.push(m.clone());
        Ok(m)
    })??;

    // 日志只记"谁给谁发了"，不记内容 —— 内容只有被举报时才该被人看到
    log(
        state,
        &me.username,
        "send_dm",
        &format!("@{}", to.username),
        if anonymous { "(匿名)" } else { "" },
    );

    let preview: String = text.chars().take(40).collect();
    let delivered = state.ws.send_to(
        to.id,
        &json!({
            "type": "dm",
            "thread": thread,
            // 名字和会话里显示的保持一致：匿名会话当然还是"匿名同学"
            "fromName": if anonymous { "匿名同学".to_string() } else { display_name_at(me, "dm") },
            "preview": preview,
            "at": msg.created_at,
            "revision": revision_of(state),
        }),
    );

    Ok(Json(json!({ "ok": true, "thread": thread, "delivered": delivered })).into_response())
}

/// `POST /api/messages/thread/:thread/reveal` —— 显示"谁匿名发了悄悄话给我"
///
/// **仅电教委员**，且**仅限别人匿名发给他的会话**。
/// 做成显式 POST 而不是给 GET 加参数：GET 是会话轮询走的路径，
/// 名字跟着它跑就等于"打开会话顺手把真名发出去"，匿名形同虚设。
pub async fn reveal(
    State(state): State<SharedState>,
    Path(thread): Path<String>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    if !has_position(&user, "电教委员") {
        return Err(ApiError::forbidden());
    }
    let thread = clip_thread(&thread);
    let (from_id, to_id, anonymous) = {
        let db = read_db(&state);
        let msgs = thread_messages(&db, &thread);
        let Some(first) = msgs.first() else {
            return Err(ApiError::not_found("会话不存在"));
        };
        (first.from, first.to, first.anonymous)
    };
    if !anonymous {
        return Err(ApiError::bad_request("这不是匿名会话"));
    }
    if to_id != user.id {
        return Err(ApiError::forbidden_with_message("只能查匿名发给你的会话"));
    }
    let other = {
        let db = read_db(&state);
        db.users.iter().find(|u| u.id == from_id).cloned()
    };
    let Some(other) = other else {
        return Err(ApiError::not_found("对方账号已注销"));
    };
    // 和留言墙的写法保持一致：真名 + "（匿名）"，一眼看出这条本来是匿名的
    Ok(Json(json!({ "ok": true, "name": format!("{}（匿名）", other.display_name) })).into_response())
}

/// `DELETE /api/messages/thread/:thread` —— 删除聊天记录
///
/// 默认只对我隐藏（消息级 `deletedBy` 标记）；**双方都删过**的才物理删除。
/// 私信是两个人的东西，我删掉不该把对方手机上的记录也抹掉。
pub async fn delete_thread(
    State(state): State<SharedState>,
    Path(thread): Path<String>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let thread = clip_thread(&thread);
    let (removed, purged_count, remaining) = mutate_db(
        &state,
        |db| -> ApiResult<(usize, usize, usize)> {
            let in_thread: Vec<i64> = db
                .messages
                .iter()
                .filter(|m| m.thread == thread)
                .map(|m| m.id)
                .collect();
            if in_thread.is_empty()
                || !db
                    .messages
                    .iter()
                    .any(|m| m.thread == thread && (m.from == user.id || m.to == user.id))
            {
                return Err(ApiError::not_found("会话不存在"));
            }
            // 只标记"我这边删掉了"（别人的视图不受影响）
            let mine: Vec<i64> = db
                .messages
                .iter()
                .filter(|m| m.thread == thread && !deleted_for_me(m, user.id))
                .map(|m| m.id)
                .collect();
            for id in &mine {
                if let Some(m) = db.messages.iter_mut().find(|x| x.id == *id) {
                    let mut list = m.deleted_by.clone().unwrap_or_default();
                    if !list.contains(&user.id) {
                        list.push(user.id);
                    }
                    m.deleted_by = Some(list);
                }
            }
            // 双方都删过 → 物理删除。判据是"这条消息的两个当事人都在 deletedBy 里"，
            // 不依赖会话里的第 0 条（我可能已经把前几条删光了）。
            let purge_ids: Vec<i64> = db
                .messages
                .iter()
                .filter(|m| {
                    m.thread == thread
                        && m
                            .deleted_by
                            .as_ref()
                            .map(|d| d.contains(&m.from) && d.contains(&m.to))
                            .unwrap_or(false)
                })
                .map(|m| m.id)
                .collect();
            if !purge_ids.is_empty() {
                db.messages.retain(|m| !purge_ids.contains(&m.id));
            }
            let left = db
                .messages
                .iter()
                .filter(|m| m.thread == thread && !deleted_for_me(m, user.id))
                .count();
            Ok((mine.len(), purge_ids.len(), left))
        },
    )??;

    log(
        &state,
        &user.username,
        "del_dm_thread",
        &format!("@{thread}"),
        &format!(
            "隐藏 {removed} 条{}",
            if purged_count > 0 {
                format!("，双方已删→永久清除 {purged_count} 条")
            } else {
                String::new()
            }
        ),
    );

    Ok(Json(json!({
        "ok": true,
        "removed": removed,
        "purged": purged_count > 0,
        "purgedCount": purged_count,
        "remaining": remaining,
    }))
    .into_response())
}

/// `GET /api/messages/export` —— 导出会话（文件下载）
///
/// 导出的是**对方在会话里显示的名字**：匿名会话对收件人导出成「匿名同学」，
/// 真名不进导出文件。
pub async fn export(
    State(state): State<SharedState>,
    Query(query): Query<HashMap<String, String>>,
    RequireUser(user): RequireUser,
) -> ApiResult<Response> {
    let thread = clip_thread(query.get("thread").map(|s| s.as_str()).unwrap_or(""));
    let (with_name, msgs) = {
        let db = read_db(&state);
        let all = thread_messages(&db, &thread);
        if all.is_empty() || !all.iter().any(|m| m.from == user.id || m.to == user.id) {
            return Err(ApiError::not_found("会话不存在"));
        }
        // 导出的就是"我现在还能看到的"：删掉的那部分不再导出
        let msgs: Vec<Message> = all
            .iter()
            .copied()
            .filter(|m| !deleted_for_me(m, user.id))
            .cloned()
            .collect();
        if msgs.is_empty() {
            return Err(ApiError::not_found("会话不存在"));
        }
        let first = &msgs[0];
        let other_id = if first.from == user.id {
            first.to
        } else {
            first.from
        };
        let other = db.users.iter().find(|u| u.id == other_id);
        let anon_to_me = first.anonymous && first.to == user.id;
        let with_name = if anon_to_me {
            "匿名同学".to_string()
        } else {
            match other {
                Some(o) => display_name_at(o, "dm"),
                None => "已注销".to_string(),
            }
        };
        (with_name, msgs)
    };

    let mut messages: Vec<Value> = Vec::new();
    for m in &msgs {
        let plain = decrypt_message(&state, m)?;
        messages.push(json!({
            "mine": m.from == user.id,
            "text": plain.text,
            "at": m.created_at,
        }));
    }

    let payload = json!({
        "app": "班级在线平台",
        "version": 1,
        "exportedAt": time::now_str(),
        "thread": thread,
        "withName": with_name,
        "messages": messages,
    });
    log(
        &state,
        &user.username,
        "export_dm",
        &format!("@{thread}"),
        &format!("{} 条", msgs.len()),
    );

    let body = serde_json::to_string_pretty(&payload)
        .map_err(|_| ApiError::internal("导出失败"))?;
    /* 文件名只留 ASCII：thread 是前端传来的参数，拼进响应头之前必须过一遍 ——
     * 引号或换行能直接撑坏 Content-Disposition（响应头注入）。 */
    let fname = safe_file_stem(&thread);
    let mut resp = (StatusCode::OK, body).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    resp.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"chat-{fname}.json\""))
            .map_err(|_| ApiError::internal("导出失败"))?,
    );
    Ok(resp)
}

/// `POST /api/messages/import` —— 导入聊天记录
///
/// 三件必须做的事：
///   1) 只允许导进自己参与的会话，否则任何人都能往别人的会话里塞消息；
///   2) 去重：文本 + 时间戳都一样的跳过 —— 同一份文件导两次不该翻倍；
///   3) 打 imported:true，前端显示「已导入」。
///
/// 导入只接受「我自己发出的」消息，对方消息一律跳过，防止伪造对方发言。
pub async fn import(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    // 服务器没有私聊密钥时，写进去的就是明文 —— 宁可暂停写入，也不降级存明文
    if !state.dm_ready() {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "私聊加密不可用：服务器缺少 DM 加密密钥，已暂停私聊写入",
        ));
    }
    let thread = clip_thread(&str_field(&body, "thread"));
    let (other, anonymous) = {
        let db = read_db(&state);
        let msgs = thread_messages(&db, &thread);
        if msgs.is_empty() || !msgs.iter().any(|m| m.from == user.id || m.to == user.id) {
            return Err(ApiError::forbidden_with_message("只能导入你参与的会话"));
        }
        let other_id = if msgs[0].from == user.id {
            msgs[0].to
        } else {
            msgs[0].from
        };
        let other = db.users.iter().find(|u| u.id == other_id).cloned();
        (other, msgs[0].anonymous)
    };

    // 前端用 FileReader 读文件时给的是字符串，JSON 和字符串两种都认
    let incoming: Vec<Value> = match body.get("data") {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s)
            .ok()
            .and_then(|v| v.get("messages").and_then(|m| m.as_array()).cloned())
            .unwrap_or_default(),
        Some(v) => v
            .get("messages")
            .and_then(|m| m.as_array())
            .cloned()
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let incoming: Vec<Value> = incoming.into_iter().take(IMPORT_MAX).collect();
    if incoming.is_empty() {
        return Err(ApiError::bad_request("文件里没有可导入的消息"));
    }
    let Some(other) = other else {
        return Err(ApiError::not_found("对方账号已注销"));
    };

    let now = time::now_str();
    let (added, skipped, skipped_foreign, total) = try_mutate_db(
        &state,
        |db| -> ApiResult<(usize, usize, usize, usize)> {
            /* 去重键用 JSON 拼 [文本, 时间]：文本里可能有任何字符，
             * 手写分隔符拼字符串容易撞。 */
            let mut seen: HashSet<String> = HashSet::new();
            for m in db.messages.iter().filter(|m| m.thread == thread) {
                let plain = decrypt_message(&state, m)?;
                seen.insert(dedupe_key(&plain.text, &m.created_at));
            }
            let mut added = 0usize;
            let mut skipped = 0usize;
            let mut skipped_foreign = 0usize;
            for raw in &incoming {
                /* 只认「我自己发的」：`mine` 来自导入文件，完全可以被伪造。
                 * 放行 mine:false 的条目等于允许 A 把消息写成 B 发的。 */
                if !truthy(raw.get("mine")) {
                    skipped += 1;
                    skipped_foreign += 1;
                    continue;
                }
                let text: String = raw
                    .get("text")
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(1000)
                    .collect();
                if text.is_empty() {
                    skipped += 1;
                    continue;
                }
                let at: String = raw
                    .get("at")
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(40)
                    .collect();
                let key = dedupe_key(&text, &at);
                if seen.contains(&key) {
                    skipped += 1;
                    continue;
                }
                seen.insert(key);
                let at_ms = parse_edit_time_ms(&at);
                let id = db.next_id("messages");
                let mut m = new_message(id, user.id, other.id, &thread, &text, anonymous, at_ms);
                /* 时间沿用文件里的（历史消息要保持原来的时间），认不出来才用现在。
                 * ts 也得一起还原：悄悄话的"今天发了多少条"是按 ts 统计的，
                 * 导入的 2000 条要是都算今天，导入完当天就一条也发不出去了。 */
                m.created_at = if at_ms != 0 { at.clone() } else { now.clone() };
                /* 导入的历史一律标成已读：这些是双方早就看过的内容，
                 * 让它们变成未读红点就太吓人了。 */
                set_read_at(&mut m, &now);
                m.imported = Some(true);
                encrypt_body(&state, &mut m)?;
                db.messages.push(m);
                added += 1;
            }
            let total = db.messages.iter().filter(|m| m.thread == thread).count();
            Ok((added, skipped, skipped_foreign, total))
        },
    )??;

    log(
        &state,
        &user.username,
        "import_dm",
        &format!("@{thread}"),
        &format!("导入 {added} 条，跳过 {skipped} 条（其中对方消息 {skipped_foreign} 条）"),
    );

    Ok(Json(json!({
        "ok": true,
        "added": added,
        "skipped": skipped,
        "skippedForeign": skipped_foreign,
        "total": total,
    }))
    .into_response())
}

/// `POST /api/messages/block` —— 拉黑 / 解除
///
/// 可以按 userId（从联系人列表里拉黑），也可以按 thread（在会话里直接拉黑）——
/// 后者同样用不着知道对方是谁。
pub async fn block(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let mut target_id = i64_field(&body, "userId").unwrap_or(0);
    if target_id == 0 {
        let thread = clip_thread(&str_field(&body, "thread"));
        if !thread.is_empty() {
            let db = read_db(&state);
            let msgs = thread_messages(&db, &thread);
            if !msgs.is_empty() && msgs.iter().any(|m| m.from == user.id || m.to == user.id) {
                target_id = if msgs[0].from == user.id {
                    msgs[0].to
                } else {
                    msgs[0].from
                };
            }
        }
    }
    let on = truthy(body.get("blocked"));
    if target_id == 0 || target_id == user.id {
        return Err(ApiError::bad_request("参数不对"));
    }
    let cur = {
        let mut cur = blocked_ids(&user);
        cur.retain(|x| *x != target_id);
        if on {
            cur.push(target_id);
        }
        cur
    };
    let uid = user.id;
    mutate_db(&state, |db| {
        if let Some(u) = db.users.iter_mut().find(|u| u.id == uid) {
            u.blocked = Some(cur.clone());
        }
    })?;
    log(
        &state,
        &user.username,
        if on { "block_user" } else { "unblock_user" },
        &target_id.to_string(),
        "",
    );
    Ok(Json(json!({ "ok": true, "blocked": cur })).into_response())
}

/// `POST /api/messages/:id/report` —— 举报一条消息
///
/// 只有被举报的消息（连同所在会话）才会提交给电教委员。
pub async fn report(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let msg_id: i64 = id.parse().unwrap_or(0);
    let existing = {
        let db = read_db(&state);
        db.messages.iter().find(|m| m.id == msg_id).cloned()
    };
    let Some(m) = existing else {
        return Err(ApiError::not_found("消息不存在"));
    };
    if m.to != user.id && m.from != user.id {
        return Err(ApiError::forbidden_with_message("只能举报你参与的会话"));
    }
    if m.from == user.id {
        return Err(ApiError::bad_request("不能举报自己发的消息"));
    }
    if m.reported.unwrap_or(false) {
        return Ok(Json(json!({ "ok": true, "already": true })).into_response());
    }

    let reason: String = str_field(&body, "reason").chars().take(200).collect();
    let now = time::now_str();
    try_mutate_db(&state, |db| -> ApiResult<()> {
        if let Some(m) = db.messages.iter_mut().find(|x| x.id == msg_id) {
            m.reported = Some(true);
            m.reported_by = Some(user.id);
            m.reported_at = Some(now.clone());
            m.report_reason = Some(reason.clone());
            encrypt_report(&state, m)?;
        }
        Ok(())
    })??;

    /* 日志里**不写举报原因**：原因里同学很可能直接抄了被他举报的那句话，
     * 抄进日志就等于在明文日志里留了一份被举报的正文（加密白做）。 */
    log(
        &state,
        &user.username,
        "report_dm",
        &format!("#{msg_id}"),
        if reason.is_empty() {
            "(未填原因)"
        } else {
            "(已填写原因)"
        },
    );
    Ok(Json(json!({ "ok": true })).into_response())
}

/// `DELETE /api/messages/:id` —— 电教委员删除一条被举报的消息
///
/// 只允许删被举报过的那条 —— 没有"随便删别人私信"的口子。
pub async fn admin_delete(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    RequireElecAdmin(_feature, user): RequireElecAdmin,
) -> ApiResult<Response> {
    let msg_id: i64 = id.parse().unwrap_or(0);
    let reported = {
        let db = read_db(&state);
        db.messages
            .iter()
            .find(|m| m.id == msg_id)
            .map(|m| m.reported.unwrap_or(false))
    };
    let Some(reported) = reported else {
        return Err(ApiError::not_found("消息不存在"));
    };
    if !reported {
        return Err(ApiError::forbidden_with_message("只能删除被举报过的消息"));
    }
    mutate_db(&state, |db| {
        db.messages.retain(|m| m.id != msg_id);
    })?;
    log(
        &state,
        &user.username,
        "del_dm",
        &format!("#{msg_id}"),
        "删除被举报的悄悄话",
    );
    Ok(Json(json!({ "ok": true })).into_response())
}

// ---------------------------------------------------------------- 给 admin.rs 用的接口

/// 收集所有被举报的悄悄话（连同所在会话的上下文）。
///
/// `routes/admin.rs` 的 `GET /api/admin/dm-reports` 用它。
/// 刻意不提供"看全部私信"的接口 —— 那是这个功能能不能被同学信任的分水岭。
#[allow(dead_code)]
pub fn collect_dm_reports(state: &SharedState) -> Vec<Value> {
    let db = state.store.read();
    let mut reported: Vec<&Message> = db
        .messages
        .iter()
        .filter(|m| m.reported.unwrap_or(false))
        .collect();
    reported.sort_by_key(|m| std::cmp::Reverse(m.id));

    let mut out: Vec<Value> = Vec::new();
    for m in reported {
        let plain = match decrypt_message(state, m) {
            Ok(p) => p,
            Err(e) => {
                tracing::error!("[悄悄话] 举报内容解密失败（消息 {}）：{}", m.id, e.message);
                Plain {
                    text: String::new(),
                    links: Vec::new(),
                    report_reason: String::new(),
                }
            }
        };
        let all = thread_messages(&db, &m.thread);
        let start = all.len().saturating_sub(20);
        let ctx: Vec<Value> = all[start..]
            .iter()
            .map(|x| {
                let xp = decrypt_message(state, x).ok();
                let by = db
                    .users
                    .iter()
                    .find(|u| u.id == x.from)
                    .map(|u| u.display_name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "已注销".to_string());
                json!({
                    "id": x.id,
                    "text": xp.map(|p| p.text).unwrap_or_default(),
                    "at": x.created_at,
                    "by": by,
                    "mine": false,
                    "reportId": x.id == m.id,
                })
            })
            .collect();
        let reporter = m
            .reported_by
            .and_then(|uid| db.users.iter().find(|u| u.id == uid))
            .map(|u| u.display_name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "—".to_string());
        out.push(json!({
            "id": m.id,
            "reason": plain.report_reason,
            "reportedAt": m.reported_at.clone().unwrap_or_default(),
            "reporter": reporter,
            // 这里给的是**真实姓名**，包括匿名消息的发件人 —— 追责就靠这个
            "fromName": db.users.iter().find(|u| u.id == m.from).map(|u| u.display_name.clone())
                .filter(|n| !n.is_empty()).unwrap_or_else(|| "已注销".to_string()),
            "toName": db.users.iter().find(|u| u.id == m.to).map(|u| u.display_name.clone())
                .filter(|n| !n.is_empty()).unwrap_or_else(|| "已注销".to_string()),
            "anonymous": m.anonymous,
            "text": plain.text,
            "context": ctx,
        }));
    }
    out
}

/// 标记一条举报"已处理"（保留记录，不删消息，方便以后回查）。
///
/// `routes/admin.rs` 的 `POST /api/admin/dm-reports/:id/done` 用它。
/// 返回消息是否存在（不存在时调用方回 404）。
#[allow(dead_code)]
pub fn mark_report_done(state: &SharedState, msg_id: i64) -> ApiResult<bool> {
    mutate_db(state, |db| {
        if let Some(m) = db.messages.iter_mut().find(|m| m.id == msg_id) {
            m.extra
                .insert("reportHandled".to_string(), Value::Bool(true));
            true
        } else {
            false
        }
    })
}

// ---------------------------------------------------------------- 辅助

/// 会话 id 参数的长度上限（防超长路径）
fn clip_thread(thread: &str) -> String {
    thread.chars().take(THREAD_MAX_LEN).collect()
}

/// 导出文件名里能安全出现的部分（只留 ASCII）
fn safe_file_stem(thread: &str) -> String {
    let s: String = thread
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    if s.is_empty() {
        "chat".to_string()
    } else {
        s
    }
}

/// 导入去重键：`JSON.stringify([text, created_at])`
fn dedupe_key(text: &str, at: &str) -> String {
    serde_json::to_string(&[text, at]).unwrap_or_default()
}

/// 解析旧版的时间串（`2026/9/19 20:14:33`）→ 毫秒时间戳
fn parse_edit_time_ms(s: &str) -> i64 {
    time::parse_local_time(s)
        .map(|t| {
            chrono::Local
                .from_local_datetime(&t)
                .single()
                .map(|d| d.timestamp_millis())
                .unwrap_or(0)
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_reply_keeps_snapshot_unread_and_success_marks_only_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let store = memo_core::store::Store::open(dir.path()).unwrap();
        store.mutate(|db| {
            for id in 1..=2 {
                db.messages.push(new_message(id, 1, 2, "t", "消息", false, 1));
            }
        }).unwrap();
        let failed: Result<(), ()> = store.try_mutate(|db| {
            mark_read(db, &[1]);
            Err(())
        }).unwrap();
        assert!(failed.is_err());
        assert!(!is_read(&store.read().messages[0]));
        store.mutate(|db| mark_read(db, &[1])).unwrap();
        drop(store);
        let reopened = memo_core::store::Store::open(dir.path()).unwrap();
        let db = reopened.read();
        assert!(is_read(&db.messages[0]));
        assert!(!is_read(&db.messages[1]));
    }

    #[test]
    fn thread_id_is_16_hex_and_stable() {
        let a = thread_id_of("secret", 3, 9, false);
        let b = thread_id_of("secret", 9, 3, false);
        assert_eq!(a, b, "顺序不影响会话 id");
        assert_eq!(a.len(), 16);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, thread_id_of("secret", 3, 9, true), "匿名与实名是不同的会话");
        assert_ne!(a, thread_id_of("other", 3, 9, false), "密钥不同则会话不同");
    }

    #[test]
    fn parses_netease_song() {
        let links = parse_links("听听 https://music.163.com/#/song?id=12345678 吧");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0]["kind"], "audio");
        assert_eq!(links[0]["platform"], "netease");
        assert_eq!(links[0]["id"], "12345678");
        assert_eq!(
            links[0]["embed"],
            "https://music.163.com/outchain/player?type=2&id=12345678&auto=0&height=66"
        );
    }

    #[test]
    fn parses_bilibili_and_image() {
        let links = parse_links("https://www.bilibili.com/video/BV1xx411c7mD 和 https://a.com/x.png");
        assert!(links.iter().any(|l| l["kind"] == "video"));
        assert!(links.iter().any(|l| l["kind"] == "image"));
    }

    #[test]
    fn plain_link_is_kept() {
        let links = parse_links("看这个 https://example.com/a");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0]["kind"], "link");
        assert_eq!(links[0]["url"], "https://example.com/a");
    }

    #[test]
    fn at_most_three_links() {
        let text = (0..5)
            .map(|i| format!("https://example.com/{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(parse_links(&text).len(), 3);
    }

    #[test]
    fn file_stem_is_ascii_only() {
        assert_eq!(safe_file_stem("a\"b/c"), "a_b_c");
        assert_eq!(safe_file_stem(""), "chat");
    }
}
