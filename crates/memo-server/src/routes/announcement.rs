//! 公告。
//!
//! 契约见 `docs/api-contract.md` §3.3。

use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use memo_core::model::Announcement;
use memo_core::time;
use serde_json::{json, Value};

use crate::auth::{RequireLevel, RequireUser};
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::state::SharedState;

/// 公告分级
pub const ANN_LEVELS: [&str; 3] = ["urgent", "important", "normal"];

/// 公告附件永不过期
const EXPIRES_NEVER: &str = "never";

/// 与作业附件一致：100MB 文件 + 10MB multipart 余量。只覆盖本路由，不抬高全局限额。
const UPLOAD_BODY_MAX: usize = 110 * 1024 * 1024;

/// `GET /api/announcements`
pub async fn list(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Response> {
    let me = crate::auth::current_user_from_headers(&state, &headers).await;
    let today = time::today_ymd();

    // 副作用：物理删除过期公告并删掉附件文件
    let expired: Vec<Announcement> = {
        let db = state.store.read();
        db.announcements
            .iter()
            .filter(|a| !a.expires_at.is_empty() && a.expires_at < today)
            .cloned()
            .collect()
    };
    if !expired.is_empty() {
        for a in &expired {
            for att in a.attachments.iter().flatten() {
                let _ = std::fs::remove_file(state.config.upload_dir().join(&att.file));
            }
        }
        let ids: Vec<i64> = expired.iter().map(|a| a.id).collect();
        let _ = state.store.mutate(|db| {
            db.announcements.retain(|a| !ids.contains(&a.id));
        });
        for a in &expired {
            log(
                &state,
                "system",
                "del_announcement_expired",
                &a.id.to_string(),
                "",
            );
        }
    }

    let seen: Vec<i64> = me
        .as_ref()
        .and_then(|u| u.ann_seen.clone())
        .unwrap_or_default();

    let db = state.store.read();
    let mut list: Vec<Announcement> = db.announcements.clone();
    // 按自增 id 倒序（新的在前）。不能比 created_at 字符串：它是 `YYYY/M/D`，
    // 月日不补零，"2026/9/9" 字典序会大于 "2026/10/1"。
    list.sort_by(|a, b| b.id.cmp(&a.id));
    let items: Vec<Value> = list
        .iter()
        .map(|a| {
            let level = if ANN_LEVELS.contains(&a.level.as_str()) {
                a.level.clone()
            } else {
                "normal".to_string()
            };
            json!({
                "id": a.id,
                "title": a.title,
                "content": a.content,
                "expiresAt": a.expires_at,
                "level": level,
                "createdBy": a.created_by,
                "created_at": a.created_at,
                "attachments": a.attachments.clone().unwrap_or_default(),
                "active": true,
                "seen": seen.contains(&a.id),
            })
        })
        .collect();
    Ok(Json(json!({ "announcements": items, "today": today })).into_response())
}

/// `POST /api/announcements`
///
/// **仅超管**：公告管理在后台管理里，后台管理只对超管开放。
pub async fn create(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let title = str_field(&body, "title");
    if title.is_empty() {
        return Err(ApiError::bad_request("标题不能为空"));
    }
    let content = str_field(&body, "content");
    let expires_at = str_field(&body, "expiresAt");
    if !expires_at.is_empty() && time::parse_ymd(&expires_at).is_none() {
        return Err(ApiError::bad_request("过期日期格式错误"));
    }
    let mut level = str_field(&body, "level");
    if !ANN_LEVELS.contains(&level.as_str()) {
        level = "normal".to_string();
    }

    let id = state
        .store
        .mutate(|db| {
            let id = db.next_id("announcements");
            db.announcements.push(Announcement {
                id,
                title: title.clone(),
                content: content.clone(),
                expires_at: expires_at.clone(),
                level: level.clone(),
                created_by: display_name(&user),
                created_at: time::now_str(),
                attachments: None,
                extra: Default::default(),
            });
            id
        })
        .map_err(ApiError::from)?;

    log(
        &state,
        &user.username,
        "add_announcement",
        &id.to_string(),
        &title,
    );
    broadcast(&state, "announcement");

    let db = state.store.read();
    let ann = db.announcements.iter().find(|a| a.id == id).cloned();
    Ok(ok_with(json!({ "announcement": ann })).into_response())
}

/// `DELETE /api/announcements/:id`
pub async fn remove(
    State(state): State<SharedState>,
    RequireLevel(_user): RequireLevel<2>,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    let existed = {
        let db = state.store.read();
        db.announcements.iter().find(|a| a.id == id).cloned()
    };
    let Some(ann) = existed else {
        return Err(ApiError::not_found("公告不存在"));
    };
    // 连附件文件一起删
    for att in ann.attachments.iter().flatten() {
        let _ = std::fs::remove_file(state.config.upload_dir().join(&att.file));
    }
    let _ = state.store.mutate(|db| {
        db.announcements.retain(|a| a.id != id);
    });
    log(&state, "system", "del_announcement", &id.to_string(), "");
    broadcast(&state, "announcement");
    Ok(ok().into_response())
}

/// `POST /api/announcements/seen` —— 标记公告已读
pub async fn mark_seen(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let ids = i64_array_field(&body, "ids");
    let ids: Vec<i64> = ids.into_iter().take(200).collect();
    let uid = user.id;
    // 只保留仍然存在的公告 id
    let kept: Vec<i64> = {
        let db = state.store.read();
        ids.into_iter()
            .filter(|id| db.announcements.iter().any(|a| a.id == *id))
            .collect()
    };
    let _ = state.store.mutate(|db| {
        if let Some(u) = db.users.iter_mut().find(|u| u.id == uid) {
            let mut seen = u.ann_seen.clone().unwrap_or_default();
            for id in &kept {
                if !seen.contains(id) {
                    seen.push(*id);
                }
            }
            // 最多保留 200 条
            if seen.len() > 200 {
                let drop = seen.len() - 200;
                seen.drain(0..drop);
            }
            u.ann_seen = Some(seen);
        }
    });
    Ok(ok_with(json!({ "seen": kept })).into_response())
}

/// `POST /api/announcements/:id/attachments`
pub async fn upload_attachment(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<2>,
    Path(id): Path<i64>,
    mut req: axum::extract::Request,
) -> ApiResult<Response> {
    // 外层全局 JSON 限制是 12MB；在提取 multipart 前仅对本路由覆盖 body 上限。
    DefaultBodyLimit::max(UPLOAD_BODY_MAX).apply(&mut req);
    let mut multipart = Multipart::from_request(req, &())
        .await
        .map_err(|_| ApiError::bad_request("上传失败：文件读取错误"))?;
    let exists = {
        let db = state.store.read();
        db.announcements.iter().any(|a| a.id == id)
    };
    if !exists {
        return Err(ApiError::not_found("公告不存在"));
    }

    let upload_dir = state.config.upload_dir();
    let _ = std::fs::create_dir_all(&upload_dir);

    let mut saved: Option<(String, String, String, i64)> = None; // (file, mime, name, size)
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| ApiError::bad_request("上传失败：文件读取错误"))?
    {
        if field.name() != Some("file") {
            continue;
        }
        let filename = field.file_name().unwrap_or("").to_string();
        let filename = fix_multipart_name(&filename);
        let data = field
            .bytes()
            .await
            .map_err(|_| ApiError::bad_request("上传失败：文件读取错误"))?;
        let (kind, mime, ext) = match att_kind_of(&filename) {
            Some(v) => v,
            None => {
                return Err(ApiError::bad_request(
                    "不支持的文件类型（图片 jpg/png/gif/webp ≤10MB，文档/压缩包 ≤100MB）",
                ))
            }
        };
        let max = if kind == "image" {
            10 * 1024 * 1024
        } else {
            100 * 1024 * 1024
        };
        if data.len() as i64 > max {
            let label = if kind == "image" { "图片" } else { "文档" };
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("{label}不能超过 {}MB", max / 1024 / 1024),
            ));
        }
        let file_id = gen_file_id();
        let file = format!("{file_id}{ext}");
        std::fs::write(upload_dir.join(&file), &data)
            .map_err(|_| ApiError::internal("文件保存失败"))?;
        saved = Some((file, mime.to_string(), filename, data.len() as i64));
        break;
    }

    let Some((file, mime, name, size)) = saved else {
        return Err(ApiError::bad_request("没有收到文件"));
    };

    let att = memo_core::model::Attachment {
        id: gen_file_id(),
        file: file.clone(),
        kind: att_kind_of(&name)
            .map(|(k, _, _)| k.to_string())
            .unwrap_or_else(|| "other".into()),
        mime,
        name: name.chars().take(80).collect(),
        size,
        by: display_name(&user),
        at: time::now_str(),
        expires_at: EXPIRES_NEVER.into(),
        extra: Default::default(),
    };
    let attached = mutate_db(&state, |db| {
        if let Some(a) = db.announcements.iter_mut().find(|a| a.id == id) {
            let list = a.attachments.get_or_insert_with(Vec::new);
            list.push(att.clone());
            true
        } else {
            false
        }
    })?;
    if !attached {
        let _ = std::fs::remove_file(upload_dir.join(&file));
        return Err(ApiError::not_found("公告不存在"));
    }
    log(
        &state,
        &user.username,
        "add_attachment",
        &id.to_string(),
        &name,
    );
    broadcast(&state, "announcement");
    Ok(ok_with(json!({ "attachment": att })).into_response())
}

/// `GET /api/announcements/:id/attachments/:attId`
pub async fn download_attachment(
    State(state): State<SharedState>,
    RequireUser(_user): RequireUser,
    Path((id, att_id)): Path<(i64, String)>,
) -> ApiResult<Response> {
    let att = {
        let db = state.store.read();
        db.announcements
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| a.attachments.iter().flatten().find(|x| x.id == att_id))
            .cloned()
    };
    let Some(att) = att else {
        return Err(ApiError::not_found("附件不存在"));
    };
    let upload_dir = state.config.upload_dir();
    let path = upload_dir.join(&att.file);
    // 防目录穿越：**必须**严格解析。以前 canonicalize 失败就退回原路径，
    // 于是 `../../etc/passwd` 这种路径在解析失败时反而能通过 starts_with 检查。
    let Ok(dir) = upload_dir.canonicalize() else {
        return Err(ApiError::not_found("文件已丢失"));
    };
    let Ok(real) = path.canonicalize() else {
        return Err(ApiError::not_found("文件已丢失"));
    };
    if !real.starts_with(&dir) {
        return Err(ApiError::not_found("文件已丢失"));
    }
    let data = tokio::fs::read(&real)
        .await
        .map_err(|_| ApiError::not_found("文件已丢失"))?;
    let ext = ext_of(&att.file);
    let disposition = if att.kind == "image" {
        "inline"
    } else {
        "attachment"
    };
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, att.mime.clone()),
            (
                axum::http::header::CACHE_CONTROL,
                "private, max-age=86400".to_string(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!(
                    "{disposition}; filename=\"download{ext}\"; filename*=UTF-8''{}",
                    percent_encode(&att.name)
                ),
            ),
        ],
        data,
    )
        .into_response())
}

/// `DELETE /api/announcements/:id/attachments/:attId`
pub async fn delete_attachment(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<2>,
    Path((id, att_id)): Path<(i64, String)>,
) -> ApiResult<Response> {
    let removed = {
        let db = state.store.read();
        db.announcements
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| a.attachments.iter().flatten().find(|x| x.id == att_id))
            .cloned()
    };
    if let Some(att) = removed {
        let _ = std::fs::remove_file(state.config.upload_dir().join(&att.file));
    }
    let _ = state.store.mutate(|db| {
        if let Some(a) = db.announcements.iter_mut().find(|a| a.id == id) {
            if let Some(list) = a.attachments.as_mut() {
                list.retain(|x| x.id != att_id);
            }
        }
    });
    log(
        &state,
        &user.username,
        "del_attachment",
        &id.to_string(),
        &att_id,
    );
    broadcast(&state, "announcement");
    Ok(ok().into_response())
}

// ---------------------------------------------------------------- 上传辅助

/// 文件类型表：`(kind, mime, 扩展名)`
///
/// 按**扩展名小写**匹配，顺序是 image → doc → other。
pub fn att_kind_of(filename: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let lower = filename.to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    match ext {
        "jpg" | "jpeg" => Some(("image", "image/jpeg", ".jpg")),
        "png" => Some(("image", "image/png", ".png")),
        "gif" => Some(("image", "image/gif", ".gif")),
        "webp" => Some(("image", "image/webp", ".webp")),
        "pdf" => Some(("doc", "application/pdf", ".pdf")),
        "doc" => Some(("doc", "application/msword", ".doc")),
        "docx" => Some((
            "doc",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            ".docx",
        )),
        "xls" => Some(("doc", "application/vnd.ms-excel", ".xls")),
        "xlsx" => Some((
            "doc",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            ".xlsx",
        )),
        "ppt" => Some(("doc", "application/vnd.ms-powerpoint", ".ppt")),
        "pptx" => Some((
            "doc",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            ".pptx",
        )),
        "txt" => Some(("doc", "text/plain", ".txt")),
        "md" => Some(("doc", "text/markdown", ".md")),
        "zip" => Some(("other", "application/zip", ".zip")),
        "7z" => Some(("other", "application/x-7z-compressed", ".7z")),
        "rar" => Some(("other", "application/x-rar-compressed", ".rar")),
        _ => None,
    }
}

/// 修 multipart 文件名的乱码
///
/// busboy 按 latin1 解码 multipart 文件名，浏览器发的 UTF-8 名会乱码
/// （每个字节变成一个 U+0080~U+00FF 的字符）。
/// 修法：把这些字符**还原成字节**，再按 UTF-8 解一遍。
/// 纯 ASCII 是恒等变换，可以无条件套用。
pub fn fix_multipart_name(name: &str) -> String {
    if name.is_ascii() {
        return name.to_string();
    }
    // 全部字符都在 latin1 范围内才有可能被误解码
    let mut bytes = Vec::with_capacity(name.len());
    for ch in name.chars() {
        let code = ch as u32;
        if code > 0xFF {
            // 有真正的非 latin1 字符 → 说明本来就是 UTF-8，原样返回
            return name.to_string();
        }
        bytes.push(code as u8);
    }
    match String::from_utf8(bytes) {
        Ok(fixed) => fixed,
        // 还原后不是合法 UTF-8 → 保持原样（宁可乱码也不要破坏内容）
        Err(_) => name.to_string(),
    }
}

/// 生成文件 id：时间戳的 36 进制 + 5 位随机
pub fn gen_file_id() -> String {
    use rand::Rng;
    let ts = time::now_ms().max(0);
    let mut s = String::new();
    let mut n = ts;
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        s.push('0');
    }
    while n > 0 {
        s.push(DIGITS[(n % 36) as usize] as char);
        n /= 36;
    }
    let s: String = s.chars().rev().collect();
    let rnd: String = (0..5)
        .map(|_| {
            let i = rand::thread_rng().gen_range(0..36usize);
            DIGITS[i] as char
        })
        .collect();
    format!("{s}{rnd}")
}
/// 文件扩展名（含点）
pub fn ext_of(file: &str) -> String {
    match file.rfind('.') {
        Some(i) => file[i..].to_string(),
        None => String::new(),
    }
}

/// 文件名的百分号编码（用于 `filename*=UTF-8''`）
pub fn percent_encode(name: &str) -> String {
    const UNRESERVED: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    percent_encoding::utf8_percent_encode(name, UNRESERVED).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_types_are_recognised() {
        assert_eq!(att_kind_of("a.PNG").unwrap().0, "image");
        assert_eq!(att_kind_of("a.pdf").unwrap().0, "doc");
        assert_eq!(att_kind_of("a.zip").unwrap().0, "other");
        assert!(att_kind_of("a.exe").is_none());
        assert!(att_kind_of("noext").is_none());
    }

    #[test]
    fn multipart_names_are_fixed() {
        assert_eq!(fix_multipart_name("plain.txt"), "plain.txt");
        // 浏览器发的是 UTF-8 字节，被 busboy 按 latin1 解码后每个字节变成一个字符
        let utf8 = "语文.txt";
        let mangled: String = utf8.as_bytes().iter().map(|&b| b as char).collect();
        assert_ne!(mangled, utf8, "前提：latin1 解码后确实变了样");
        assert_eq!(fix_multipart_name(&mangled), utf8);
    }

    #[test]
    fn file_ids_are_unique() {
        let a = gen_file_id();
        let b = gen_file_id();
        assert_ne!(a, b);
        assert!(a.len() >= 6);
    }
}
