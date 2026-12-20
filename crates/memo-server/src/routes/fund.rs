//! 班费与收支。
//!
//! 契约见 `docs/api-contract.md` §3.10、§7.10。
//!
//! 两本独立的账：
//! * `finances` —— 赞助收支（只有超管能改）
//! * `funds` —— 班费（管理员以上能改），可以挂凭据图片

use axum::extract::{FromRequest, Multipart, Path, Request, State};

use axum::response::{IntoResponse, Response};
use axum::Json;
use memo_core::model::{Attachment, Finance, Fund};
use memo_core::time;
use serde_json::{json, Value};

use crate::auth::{RequireLevel, RequireUser};
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::state::SharedState;

/// 备注长度上限
const DESC_MAX: usize = 200;
/// 附件名长度上限
const ATT_NAME_MAX: usize = 80;
/// 图片大小上限（10MB）
const IMAGE_MAX: i64 = 10 * 1024 * 1024;
/// 10MB 图片加少量 multipart 表单开销；Content-Length 预检也按这个真实上限。
const UPLOAD_MAX: usize = IMAGE_MAX as usize + 256 * 1024;

/// `GET /api/finance`
pub async fn list_finance(State(state): State<SharedState>) -> ApiResult<Response> {
    let mut list: Vec<Finance> = state.store.read().finances.clone();
    list.sort_by(|a, b| b.date.cmp(&a.date).then(b.id.cmp(&a.id)));
    let records: Vec<Value> = list.iter().map(finance_json).collect();
    let summary = summarize(&list);
    // 公开源码包不含个人收款码，按当前部署实际提供的文件显示。
    let qr = state.config.public_dir.join("qr");
    let donation_codes: Vec<_> = ["wechat.png", "alipay.jpg"]
        .into_iter()
        .filter(|name| qr.join(name).is_file())
        .collect();
    Ok(Json(json!({
        "records": records,
        "summary": summary,
        "donationCodes": donation_codes,
    })).into_response())
}

/// `POST /api/finance`
pub async fn add_finance(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<2>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let (date, kind, amount, desc) = parse_money(&body)?;
    let by = display_name(&user);

    let record = mutate_db(&state, |db| {
        let id = db.next_id("finances");
        let mut extra = serde_json::Map::new();
        extra.insert("by".into(), json!(by.clone()));
        let rec = Finance {
            id,
            date: date.clone(),
            kind: kind.clone(),
            amount,
            desc: desc.clone(),
            created_at: time::now_str(),
            extra,
        };
        db.finances.push(rec.clone());
        rec
    })?;

    log(
        &state,
        &user.username,
        "add_finance",
        &format!("#{}", record.id),
        &format!("{kind} {amount} {desc}"),
    );
    broadcast(&state, "finance");
    Ok(ok_with(json!({ "record": finance_json(&record) })).into_response())
}

/// `DELETE /api/finance/:id`
pub async fn delete_finance(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<2>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = id.trim().parse::<i64>().unwrap_or(-1);
    let existed = {
        let db = state.store.read();
        db.finances.iter().any(|f| f.id == id)
    };
    if !existed {
        return Err(ApiError::not_found("记录不存在"));
    }
    mutate_db(&state, |db| {
        db.finances.retain(|f| f.id != id);
    })?;
    log(&state, &user.username, "del_finance", &format!("#{id}"), "");
    broadcast(&state, "finance");
    Ok(ok().into_response())
}

/// `GET /api/funds`
pub async fn list_funds(State(state): State<SharedState>) -> ApiResult<Response> {
    let db = state.store.read();
    let mut list: Vec<Fund> = db.funds.clone();
    list.sort_by(|a, b| b.date.cmp(&a.date).then(b.id.cmp(&a.id)));
    let records: Vec<Value> = list.iter().map(fund_json).collect();
    let summary = summarize(&list);
    Ok(Json(json!({ "records": records, "summary": summary })).into_response())
}

/// `POST /api/funds`
pub async fn add_fund(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<1>,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let (date, kind, amount, desc) = parse_money(&body)?;
    let by = display_name(&user);

    let record = mutate_db(&state, |db| {
        let id = db.next_id("funds");
        let mut extra = serde_json::Map::new();
        extra.insert("by".into(), json!(by.clone()));
        let rec = Fund {
            id,
            date: date.clone(),
            kind: kind.clone(),
            amount,
            desc: desc.clone(),
            created_by: by.clone(),
            created_at: time::now_str(),
            attachments: Some(Vec::new()),
            extra,
        };
        db.funds.push(rec.clone());
        rec
    })?;

    log(
        &state,
        &user.username,
        "add_fund",
        &format!("#{}", record.id),
        &format!("{kind} {amount} {desc}"),
    );
    broadcast(&state, "funds");
    Ok(ok_with(json!({ "record": fund_json(&record) })).into_response())
}

/// `DELETE /api/funds/:id`
pub async fn delete_fund(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<1>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = id.trim().parse::<i64>().unwrap_or(-1);
    // 在同一把写锁下取出实际删除的记录，避免漏清理并发上传成功的凭据。
    let removed = mutate_db(&state, |db| {
        let index = db.funds.iter().position(|f| f.id == id)?;
        Some(db.funds.remove(index))
    })?;
    let Some(rec) = removed else {
        return Err(ApiError::not_found("记录不存在"));
    };
    // 先提交元数据；写库失败时保留文件，避免账上还引用着已删除的凭据。
    for att in rec.attachments.iter().flatten() {
        if let Err(e) = crate::routes::misc::remove_attachment_file(
            &state.config.upload_dir(),
            &att.file,
        ) {
            tracing::warn!("[attachments] 班费凭据清理失败：{e}");
        }
    }
    log(&state, &user.username, "del_fund", &format!("#{id}"), "");
    broadcast(&state, "funds");
    Ok(ok().into_response())
}

/// `POST /api/funds/:id/attachments`
pub async fn upload_attachment(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<1>,
    Path(id): Path<i64>,
    req: Request,
) -> ApiResult<Response> {
    let exists = {
        let db = state.store.read();
        db.funds.iter().any(|f| f.id == id)
    };
    if !exists {
        return Err(ApiError::not_found("记录不存在"));
    }

    let upload_dir = state.config.upload_dir();
    std::fs::create_dir_all(&upload_dir).map_err(|_| ApiError::internal("上传目录不可写"))?;

    // Content-Length 预检 + 请求总流量限制 + 单张图片累计限额。
    let mut req = req;
    prepare_multipart_request(&mut req, UPLOAD_MAX)?;
    let mut multipart = Multipart::from_request(req, &())
        .await
        .map_err(|e| ApiError::new(e.status(), "上传失败：文件读取错误"))?;

    let mut saved: Option<(String, String, String, i64)> = None; // (file, mime, name, size)
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(crate::routes::misc::multipart_error)?
    {
        if field.name() != Some("file") {
            continue;
        }
        let filename = fix_multipart_name(field.file_name().unwrap_or(""));
        let Some((kind, mime, ext)) = att_kind_of(&filename) else {
            return Err(ApiError::bad_request("不支持的文件类型"));
        };
        if kind != "image" {
            return Err(ApiError::bad_request("班费凭据仅支持图片（jpg/png/gif/webp）"));
        }
        let data = crate::routes::misc::read_field_limited(
            field,
            IMAGE_MAX as usize,
            "图片不能超过 10MB",
        )
        .await?;
        crate::routes::misc::verify_attachment_content(ext, &data)?;
        let size = data.len() as i64;
        let file_id = gen_file_id();
        let file = format!("{file_id}{ext}");
        crate::routes::misc::write_upload(&upload_dir, &file, &data)?;
        saved = Some((file, mime.to_string(), filename, size));
        break;
    }

    let Some((file, mime, name, size)) = saved else {
        return Err(ApiError::bad_request("没有收到文件"));
    };

    let att = Attachment {
        id: gen_file_id(),
        file: file.clone(),
        kind: "image".into(),
        mime: mime.clone(),
        name: name.chars().take(ATT_NAME_MAX).collect(),
        size,
        by: display_name(&user),
        at: time::now_str(),
        // 凭据是财务凭证，长期保留
        expires_at: "never".into(),
        extra: Default::default(),
    };
    let attached = match mutate_db(&state, |db| {
        if let Some(f) = db.funds.iter_mut().find(|f| f.id == id) {
            let list = f.attachments.get_or_insert_with(Vec::new);
            list.push(att.clone());
            true
        } else {
            false
        }
    }) {
        Ok(attached) => attached,
        Err(e) => {
            crate::routes::misc::remove_attachment_file_logged(&upload_dir, &file);
            return Err(e);
        }
    };
    if !attached {
        crate::routes::misc::remove_attachment_file_logged(&upload_dir, &file);
        return Err(ApiError::not_found("记录不存在"));
    }

    log(
        &state,
        &user.username,
        "add_attachment",
        &format!("班费#{id}"),
        &att.name,
    );
    broadcast(&state, "funds");
    Ok(ok_with(json!({ "attachment": att })).into_response())
}

/// `GET /api/funds/:id/attachments/:attId`
pub async fn download_attachment(
    State(state): State<SharedState>,
    RequireUser(_user): RequireUser,
    Path((id, att_id)): Path<(i64, String)>,
) -> ApiResult<Response> {
    let att = {
        let db = state.store.read();
        db.funds
            .iter()
            .find(|f| f.id == id)
            .and_then(|f| f.attachments.iter().flatten().find(|a| a.id == att_id))
            .cloned()
    };
    let Some(att) = att else {
        return Err(ApiError::not_found("图片不存在"));
    };

    let dir = state.config.upload_dir();
    let path = dir.join(&att.file);
    // 防目录穿越：**必须**严格解析。以前 canonicalize 失败就退回原路径，
    // 等于把"解析不了"当成"在上传目录里"，`../` 请求就能穿出去。
    let Ok(root) = dir.canonicalize() else {
        return Err(ApiError::not_found("文件已丢失"));
    };
    let Ok(full) = path.canonicalize() else {
        return Err(ApiError::not_found("文件已丢失"));
    };
    if !full.starts_with(&root) {
        return Err(ApiError::not_found("文件已丢失"));
    }
    let data = tokio::fs::read(&full).await.map_err(|_| ApiError::not_found("文件已丢失"))?;

    let mime = if att.mime.is_empty() {
        "image/png".to_string()
    } else {
        att.mime.clone()
    };
    let ext = ext_of(&att.file);
    let name = if att.name.is_empty() {
        "image".to_string()
    } else {
        att.name.clone()
    };
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, mime),
            (
                axum::http::header::CACHE_CONTROL,
                "private, max-age=86400".to_string(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!(
                    "inline; filename=\"img{ext}\"; filename*=UTF-8''{}",
                    encode_uri_component(&name)
                ),
            ),
        ],
        data,
    )
        .into_response())
}

/// `DELETE /api/funds/:id/attachments/:attId`
pub async fn delete_attachment(
    State(state): State<SharedState>,
    RequireLevel(user): RequireLevel<1>,
    Path((id, att_id)): Path<(i64, String)>,
) -> ApiResult<Response> {
    let removed = {
        let db = state.store.read();
        db.funds
            .iter()
            .find(|f| f.id == id)
            .and_then(|f| f.attachments.iter().flatten().find(|a| a.id == att_id))
            .cloned()
    };
    if let Some(att) = removed {
        mutate_db(&state, |db| {
            if let Some(f) = db.funds.iter_mut().find(|f| f.id == id) {
                if let Some(list) = f.attachments.as_mut() {
                    list.retain(|a| a.id != att_id);
                }
            }
        })?;
        if let Err(e) = crate::routes::misc::remove_attachment_file(
            &state.config.upload_dir(),
            &att.file,
        ) {
            tracing::warn!("[attachments] 班费凭据清理失败：{e}");
        }
        log(
            &state,
            &user.username,
            "del_attachment",
            &format!("班费#{id}"),
            &att.name,
        );
        broadcast(&state, "funds");
    }
    Ok(ok().into_response())
}

// ---------------------------------------------------------------- 辅助

/// 解析一条收支记录（日期/类型/金额/备注）
fn parse_money(body: &Value) -> ApiResult<(String, String, f64, String)> {
    let date = str_field(body, "date");
    if !is_ymd_shape(&date) {
        return Err(ApiError::bad_request("日期格式错误"));
    }
    let kind = str_field(body, "type");
    if kind != "income" && kind != "expense" {
        return Err(ApiError::bad_request("类型无效"));
    }
    let amount = f64_field(body, "amount").unwrap_or(f64::NAN);
    if !amount.is_finite() || amount <= 0.0 {
        return Err(ApiError::bad_request("金额需为正数"));
    }
    // 保留两位小数（与旧版一致，避免浮点误差堆积）
    let amount = (amount * 100.0).round() / 100.0;
    // 两位小数转换在极大值上会溢出成 inf/nan，那种"金额"存进去会让汇总全变 NaN
    if !amount.is_finite() {
        return Err(ApiError::bad_request("金额过大"));
    }
    if amount == 0.0 {
        return Err(ApiError::bad_request("金额四舍五入后不能小于 0.01 元"));
    }
    let desc: String = str_field(body, "desc").chars().take(DESC_MAX).collect();
    Ok((date, kind, amount, desc))
}

/// 收支记录 → 对外形状
fn finance_json(f: &Finance) -> Value {
    json!({
        "id": f.id,
        "date": f.date,
        "type": f.kind,
        "amount": f.amount,
        "desc": f.desc,
        "by": f.extra.get("by").and_then(|v| v.as_str()).unwrap_or(""),
        "created_at": f.created_at,
    })
}

/// 班费记录 → 对外形状
fn fund_json(f: &Fund) -> Value {
    json!({
        "id": f.id,
        "date": f.date,
        "type": f.kind,
        "amount": f.amount,
        "desc": f.desc,
        "by": f.extra.get("by").and_then(|v| v.as_str()).unwrap_or(""),
        "created_at": f.created_at,
        "attachments": f.attachments.clone().unwrap_or_default(),
    })
}

/// 汇总：收入/支出/余额
///
/// 累加后同样只保留两位小数：几十条 `0.1 + 0.2` 累加出来会是
/// `300.00000000000006` 这种数，直接返回前端会显示一长串小数。
fn summarize<T: Money>(list: &[T]) -> Value {
    let mut income = 0.0;
    let mut expense = 0.0;
    for r in list {
        if r.money_kind() == "income" {
            income += r.money_amount();
        } else {
            expense += r.money_amount();
        }
    }
    let round2 = |x: f64| {
        let v = (x * 100.0).round() / 100.0;
        if v.is_finite() {
            v
        } else {
            0.0
        }
    };
    json!({
        "income": round2(income),
        "expense": round2(expense),
        "balance": round2(round2(income) - round2(expense)),
    })
}

/// 让两种账共用汇总逻辑
trait Money {
    fn money_kind(&self) -> &str;
    fn money_amount(&self) -> f64;
}

impl Money for Finance {
    fn money_kind(&self) -> &str {
        &self.kind
    }
    fn money_amount(&self) -> f64 {
        self.amount
    }
}

impl Money for Fund {
    fn money_kind(&self) -> &str {
        &self.kind
    }
    fn money_amount(&self) -> f64 {
        self.amount
    }
}

/// 文件类型表：`(kind, mime, 扩展名)`
///
/// 按**扩展名小写**匹配，顺序是 image → doc → other。
fn att_kind_of(filename: &str) -> Option<(&'static str, &'static str, &'static str)> {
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
        "rar" => Some(("other", "application/vnd.rar", ".rar")),
        _ => None,
    }
}

/// 修 multipart 文件名的乱码
///
/// busboy 按 latin1 解码 multipart 文件名，浏览器发的 UTF-8 名会乱码。
/// 对纯 ASCII 是恒等变换，可以无条件套用。
fn fix_multipart_name(name: &str) -> String {
    let bytes = name.as_bytes();
    let is_latin1 = bytes.iter().all(|b| *b < 0x80 || *b >= 0xC0);
    if !is_latin1 {
        return name.to_string();
    }
    match std::str::from_utf8(bytes) {
        // 已经是合法 UTF-8（纯 ASCII）→ 原样
        Ok(_) => name.to_string(),
        // 按 latin1 存的是 UTF-8 字节 → 重新按 UTF-8 解
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

/// 生成文件 id：时间戳的 36 进制 + 5 位随机
fn gen_file_id() -> String {
    use rand::Rng;
    let ts = time::now_ms().max(0);
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut s = String::new();
    let mut n = ts;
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
fn ext_of(file: &str) -> String {
    match file.rfind('.') {
        Some(i) => file[i..].to_string(),
        None => String::new(),
    }
}

/// `encodeURIComponent` 风格的百分号编码（用于 `filename*=UTF-8''`）
fn encode_uri_component(s: &str) -> String {
    const UNRESERVED: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');
    percent_encoding::utf8_percent_encode(s, UNRESERVED).to_string()
}

/// 是否是一个**真实存在**的 `YYYY-MM-DD` 日期
///
/// 以前只查形状，`2026-02-31` / `2026-13-01` 都能当记账日期存下来，
/// 月汇总和"最近 N 天"全都会算歪。
fn is_ymd_shape(s: &str) -> bool {
    memo_core::time::parse_ymd(s).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_parsing_rejects_bad_input() {
        let bad_date = json!({ "date": "2026/01/01", "type": "income", "amount": 1 });
        assert_eq!(
            parse_money(&bad_date).unwrap_err().message,
            "日期格式错误"
        );

        let bad_type = json!({ "date": "2026-01-01", "type": "other", "amount": 1 });
        assert_eq!(parse_money(&bad_type).unwrap_err().message, "类型无效");

        let bad_amount = json!({ "date": "2026-01-01", "type": "income", "amount": 0 });
        assert_eq!(
            parse_money(&bad_amount).unwrap_err().message,
            "金额需为正数"
        );
    }

    #[test]
    fn receipt_save_preserves_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        use crate::routes::misc::write_upload;
        write_upload(dir.path(), "receipt.jpg", b"first").unwrap();
        assert!(write_upload(dir.path(), "receipt.jpg", b"second").is_err());
        assert_eq!(std::fs::read(dir.path().join("receipt.jpg")).unwrap(), b"first");
    }

    #[test]
    fn money_rejects_zero_after_rounding() {
        let mut body = json!({ "date": "2026-01-01", "type": "income", "amount": 0.001 });
        assert!(parse_money(&body).is_err());
        body["amount"] = json!(0.005);
        assert_eq!(parse_money(&body).unwrap().2, 0.01);
    }

    #[test]
    fn money_amount_is_rounded_to_two_decimals() {
        let body = json!({ "date": "2026-01-01", "type": "expense", "amount": 2.384 });
        let (_, _, amount, _) = parse_money(&body).unwrap();
        assert_eq!(amount, 2.38);
    }

    #[test]
    fn only_images_are_accepted_for_receipts() {
        assert_eq!(att_kind_of("a.PNG").unwrap().0, "image");
        assert_eq!(att_kind_of("a.pdf").unwrap().0, "doc");
        assert!(att_kind_of("a.exe").is_none());
    }
}
