//! AI 助手（AstrBot / OpenAI 兼容接口代理）。
//!
//! 这个模块是**代理**：本站不跑模型，只把请求转发给配置好的上游，
//! 并把上游的 SSE 流原样转给浏览器（只做必要的格式归一）。
//!
//! 关键安全约束：
//! * 普通聊天只认后台配置的模型卡片；仅电教管理员的连通性测试可提交未保存卡片；
//! * 上游错误信息里可能带 Key，**只有电教委员**的响应才附上游原文；
//! * 每日次数上限存在 `settings.aiUsage`（跨天惰性重置）。

use std::collections::HashSet;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::StreamExt;
use memo_core::time;
use serde_json::{json, Value};

use crate::auth::{RequireElecAdmin, RequireUser};
use crate::error::{ApiError, ApiResult};
use crate::routes::helpers::*;
use crate::state::SharedState;

/// AI 配置的默认值
fn ai_defaults() -> Value {
    json!({
        "enabled": false,
        "mode": "astrbot",
        "astrbotUrl": "",
        "astrbotKey": "",
        "systemPrompt": "",
        "dailyLimit": 20,
        "context": true,
        "ctxDays": 7,
        "assistantName": "",
        "models": []
    })
}

/// 读 AI 配置（与默认值合并）
fn ai_config(state: &SharedState) -> Value {
    let db = state.store.read();
    let stored = db
        .settings
        .ai_chat
        .clone()
        .unwrap_or_else(|| json!({}));
    let mut cfg = ai_defaults();
    if let (Some(dst), Some(src)) = (cfg.as_object_mut(), stored.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    cfg
}

/// 模型卡片清洗
///
/// 每张卡片 = `{id,label,model,baseUrl,apiKey,provider,isDefault}`。
/// * `label` 与 `model` 全空 → 跳过；
/// * `label` 空用 `model` 顶，反之亦然；
/// * **id 必须稳定**：已有 id 沿用（否则电教委员改个名 Key 就丢）；
///   id 空或重复 → 用 `label`，重复则 `label (2)`、`label (3)`…
/// * 最多 10 张；默认模型有且只有一个。
fn sanitize_models(raw: &Value) -> Vec<Value> {
    let arr = raw.as_array().cloned().unwrap_or_default();
    let mut out: Vec<Value> = Vec::new();
    let mut used_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    for item in arr.iter().take(10) {
        let Some(o) = item.as_object() else { continue };
        let get = |k: &str| o.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let mut label = get("label");
        let mut model = get("model");
        if label.is_empty() && model.is_empty() {
            continue;
        }
        if label.is_empty() {
            label = model.clone();
        }
        if model.is_empty() {
            model = label.clone();
        }
        let base_url = get("baseUrl").trim_end_matches('/').to_string();
        let api_key = get("apiKey");
        let provider = get("provider");
        let mut id = get("id");
        if id.is_empty() || used_ids.contains(&id) {
            id = label.clone();
            let mut n = 2;
            while used_ids.contains(&id) {
                id = format!("{label} ({n})");
                n += 1;
            }
        }
        used_ids.insert(id.clone());
        let is_default = o.get("isDefault").and_then(|v| v.as_bool()).unwrap_or(false);
        out.push(json!({
            "id": id,
            "label": label.chars().take(20).collect::<String>(),
            "model": model.chars().take(100).collect::<String>(),
            "baseUrl": base_url.chars().take(300).collect::<String>(),
            "apiKey": api_key.chars().take(200).collect::<String>(),
            "provider": provider.chars().take(60).collect::<String>(),
            "isDefault": is_default,
        }));
    }
    // 默认模型有且只有一个：勾多个只认第一个，一个没勾就认第一张
    let first_default = out.iter().position(|m| m["isDefault"] == json!(true));
    for (i, m) in out.iter_mut().enumerate() {
        let want = Some(i) == first_default;
        m["isDefault"] = json!(want);
    }
    out
}

/// 给普通前端用的模型列表（不下发 baseUrl / apiKey）
fn public_models(cfg: &Value) -> Vec<Value> {
    sanitize_models(cfg.get("models").unwrap_or(&Value::Null))
        .into_iter()
        .map(|m| {
            json!({
                "id": m["id"],
                "label": m["label"],
                "sub": m["model"],
                "isDefault": m["isDefault"],
            })
        })
        .collect()
}

/// 给后台表单用的模型列表（apiKey 只回"有没有填"）
fn models_for_admin(cfg: &Value) -> Vec<Value> {
    sanitize_models(cfg.get("models").unwrap_or(&Value::Null))
        .into_iter()
        .map(|m| {
            let has_key = m["apiKey"].as_str().map(|s| !s.is_empty()).unwrap_or(false);
            json!({
                "id": m["id"],
                "label": m["label"],
                "model": m["model"],
                "baseUrl": m["baseUrl"],
                "provider": m["provider"],
                "isDefault": m["isDefault"],
                "hasKey": has_key,
            })
        })
        .collect()
}

/// `GET /api/ai/status` —— 给普通前端看（不暴露任何密钥）
pub async fn status(
    State(state): State<SharedState>,
    RequireUser(_user): RequireUser,
) -> ApiResult<Response> {
    let cfg = ai_config(&state);
    Ok(Json(json!({
        "enabled": cfg["enabled"].as_bool().unwrap_or(false),
        "mode": cfg["mode"].as_str().unwrap_or("astrbot"),
        "name": cfg["assistantName"].as_str().unwrap_or(""),
        "models": public_models(&cfg),
    }))
    .into_response())
}

/// `GET /api/ai-chat` —— 给后台看（apiKey 只回有没有）
pub async fn get_config(
    State(state): State<SharedState>,
    RequireElecAdmin(_f, _user): RequireElecAdmin,
) -> ApiResult<Response> {
    let cfg = ai_config(&state);
    let mut obj = cfg.as_object().cloned().unwrap_or_default();
    obj.insert("astrbotKey".into(), json!(""));
    obj.insert(
        "hasAstrbotKey".into(),
        json!(!cfg["astrbotKey"].as_str().unwrap_or("").is_empty()),
    );
    obj.insert("models".into(), json!(models_for_admin(&cfg)));
    // 后台输入框的占位提示用（"留空则显示 xxx"），与旧版 modeLabel 同口径
    let mode = cfg["mode"].as_str().unwrap_or("");
    obj.insert(
        "defaultName".into(),
        json!(if mode == "astrbot" { "AstrBot" } else { "OpenAI 兼容" }),
    );
    Ok(Json(json!({ "config": Value::Object(obj) })).into_response())
}

/// `PUT /api/ai-chat` —— 保存配置
pub async fn set_config(
    State(state): State<SharedState>,
    RequireElecAdmin(_f, _user): RequireElecAdmin,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let mut cfg = ai_config(&state);
    let incoming = body.get("config").cloned().unwrap_or(body.clone());

    let Some(src) = incoming.as_object() else {
        return Err(ApiError::bad_request("数据格式错误"));
    };
    let old_models = sanitize_models(cfg.get("models").unwrap_or(&Value::Null));

    // 逐字段合并：**未传即保留**（不重置）
    for (k, v) in src {
        if k == "models" {
            continue;
        }
        if k == "ctxDays" {
            // 只允许预设档位
            let n = v.as_i64().unwrap_or(7);
            let allowed = [7i64, 30, 90, 180, 365];
            if !allowed.contains(&n) {
                return Err(ApiError::bad_request("上下文天数只能是 7/30/90/180/365"));
            }
            cfg[k.clone()] = json!(n);
            continue;
        }
        cfg[k.clone()] = v.clone();
    }

    // 模型卡片：**apiKey 传空 = 保留原值**（按 id 匹配旧卡片）
    if let Some(raw_models) = incoming.get("models").and_then(|v| v.as_array()) {
        let mut merged = Vec::new();
        for m in raw_models {
            let Some(o) = m.as_object() else { continue };
            let id = o.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let key = o.get("apiKey").and_then(|v| v.as_str()).unwrap_or("");
            let mut card = m.clone();
            if key.is_empty() {
                if let Some(old) = old_models.iter().find(|x| x["id"] == json!(id)) {
                    if let Some(obj) = card.as_object_mut() {
                        obj.insert("apiKey".into(), old["apiKey"].clone());
                    }
                }
            }
            merged.push(card);
        }
        cfg["models"] = json!(merged);
    }

    let cleaned = sanitize_models(cfg.get("models").unwrap_or(&Value::Null));
    cfg["models"] = json!(cleaned);

    mutate_db(&state, |db| {
        db.settings.ai_chat = Some(cfg.clone());
    })?;
    log(&state, "system", "set_ai_chat", "", "");
    Ok(Json(json!({ "ok": true })).into_response())
}

/// 选模型卡片：只认配置里的
fn pick_model(cfg: &Value, want_id: &str) -> Option<Value> {
    let models = sanitize_models(cfg.get("models").unwrap_or(&Value::Null));
    if !want_id.is_empty() {
        if let Some(m) = models.iter().find(|m| m["id"] == json!(want_id)) {
            return Some(m.clone());
        }
    }
    models
        .iter()
        .find(|m| m["isDefault"] == json!(true))
        .or_else(|| models.first())
        .cloned()
}

/// 后台连通性测试优先测试当前表单卡片；已保存卡片的空 Key 沿用服务端保存值。
fn pick_test_model(cfg: &Value, body: &Value) -> Option<Value> {
    let Some(raw) = body.get("card").and_then(Value::as_object) else {
        let want = str_field(body, "modelId");
        return Some(pick_model(cfg, &want).unwrap_or(Value::Null));
    };
    let saved_id = raw.get("id").and_then(Value::as_str).unwrap_or("").trim();
    let mut card = sanitize_models(&json!([Value::Object(raw.clone())]))
        .into_iter()
        .next()?;
    if !saved_id.is_empty() {
        let saved = sanitize_models(cfg.get("models").unwrap_or(&Value::Null))
            .into_iter()
            .find(|item| item["id"] == saved_id && item["baseUrl"] == card["baseUrl"]);
        if card["apiKey"].as_str().unwrap_or("").is_empty() {
            if let Some(saved) = saved {
                card["apiKey"] = saved["apiKey"].clone();
            }
        }
    }
    Some(card)
}

/// 解析上游：返回 (base_url, model, provider) 或错误文案
fn resolve_provider(cfg: &Value, card: &Value) -> Result<(String, String, String), String> {
    let mode = cfg["mode"].as_str().unwrap_or("astrbot");
    if mode == "astrbot" {
        let url = cfg["astrbotUrl"].as_str().unwrap_or("").trim().to_string();
        let key = cfg["astrbotKey"].as_str().unwrap_or("").to_string();
        if url.is_empty() || key.is_empty() {
            return Err("AI 未配置（AstrBot 地址 / API Key）".into());
        }
        let model = card["model"].as_str().unwrap_or("").to_string();
        let provider = card["provider"].as_str().unwrap_or("").to_string();
        return Ok((url.trim_end_matches('/').to_string(), model, provider));
    }
    // openai 模式
    if card.is_null() {
        return Err("AI 未配置：请先在后台添加一个模型卡片".into());
    }
    let base = card["baseUrl"].as_str().unwrap_or("").trim().to_string();
    let key = card["apiKey"].as_str().unwrap_or("").to_string();
    let model = card["model"].as_str().unwrap_or("").to_string();
    if base.is_empty() || key.is_empty() || model.is_empty() {
        return Err(format!(
            "模型「{}」还没填：接口地址、API Key、模型 ID",
            card["label"].as_str().unwrap_or("未命名")
        ));
    }
    Ok((
        base.trim_end_matches('/').to_string(),
        model,
        card["provider"].as_str().unwrap_or("").to_string(),
    ))
}

/// 组装连通性测试的上游请求，不在此处发起网络请求，便于本地验证协议形状。
fn build_test_request(
    cfg: &Value,
    card: &Value,
    username: &str,
    user_id: i64,
) -> Result<(String, String, Value), String> {
    let (base, model, provider) = resolve_provider(cfg, card)?;
    if cfg["mode"].as_str().unwrap_or("astrbot") == "astrbot" {
        let key = cfg["astrbotKey"].as_str().unwrap_or("").to_string();
        let payload = json!({
            "message": "你好",
            "username": format!("memo_{username}"),
            "session_id": format!("memoapp-u{user_id}"),
            "enable_streaming": false,
            "selected_model": model,
            "selected_provider": provider,
        });
        Ok((format!("{base}/api/v1/chat"), key, payload))
    } else {
        let key = card["apiKey"].as_str().unwrap_or("").to_string();
        let payload = json!({
            "model": model,
            "stream": false,
            "messages": [{ "role": "user", "content": "你好" }],
        });
        Ok((format!("{base}/chat/completions"), key, payload))
    }
}

/// `POST /api/ai/test` —— 测试某个模型能不能通
pub async fn test(
    State(state): State<SharedState>,
    RequireElecAdmin(_f, user): RequireElecAdmin,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let cfg = ai_config(&state);
    let card = pick_test_model(&cfg, &body).unwrap_or(Value::Null);
    let (url, key, payload) = build_test_request(&cfg, &card, &user.username, user.id)
        .map_err(ApiError::bad_request)?;
    let resp = state
        .http
        .post(&url)
        .bearer_auth(&key)
        .json(&payload)
        .send()
        .await
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, format!("连不上上游：{e}")))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            format!("上游返回 {status}：{}", text.chars().take(200).collect::<String>()),
        ));
    }
    let reply = if cfg["mode"].as_str().unwrap_or("astrbot") == "astrbot" {
        text
    } else {
        decode_complete_json(text.as_bytes())
            .map(|(reply, _)| reply)
            .map_err(|message| ApiError::new(StatusCode::BAD_GATEWAY, message))?
    };
    Ok(Json(json!({ "ok": true, "reply": reply.chars().take(500).collect::<String>() })).into_response())
}

/// `GET /api/ai/context-preview` —— 预览注入给 AI 的班级上下文
pub async fn context_preview(
    State(state): State<SharedState>,
    RequireElecAdmin(_f, _user): RequireElecAdmin,
) -> ApiResult<Response> {
    let (context, errors) = crate::routes::ai::build_class_context(&state);
    Ok(Json(json!({
        "context": context,
        "length": context.chars().count(),
        "errors": errors,
        "contextEnabled": ai_config(&state)["context"].as_bool().unwrap_or(true),
    }))
    .into_response())
}

const MAX_MESSAGE_CHARS: usize = 8_000;
const MAX_HISTORY_MESSAGES: usize = 20;
const MAX_HISTORY_CHARS: usize = 24_000;
const MAX_UPSTREAM_JSON_BYTES: usize = 2 * 1024 * 1024;
const UPSTREAM_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// 校验前端历史，只保留最近的 user/assistant 文本。
///
/// 历史始终是不可信输入：不允许 system/tool 角色，限制条数和总字符数；
/// 调用方会再追加服务端生成的 system 消息与当前提问。
fn validated_history(body: &Value, current: &str) -> Result<Vec<Value>, String> {
    let Some(raw) = body.get("messages") else {
        return Ok(Vec::new());
    };
    if raw.is_null() {
        return Ok(Vec::new());
    }
    let arr = raw
        .as_array()
        .ok_or_else(|| "messages 必须是数组".to_string())?;
    let retained: Vec<&Value> = arr.iter().rev().take(MAX_HISTORY_MESSAGES).collect();
    let mut recent = Vec::new();
    let mut chars = 0usize;
    for item in retained {
        let obj = item
            .as_object()
            .ok_or_else(|| "历史消息格式错误".to_string())?;
        let role = obj
            .get("role")
            .and_then(Value::as_str)
            .ok_or_else(|| "历史消息缺少角色".to_string())?;
        if !matches!(role, "user" | "assistant") {
            return Err("历史消息只允许 user / assistant 角色".into());
        }
        let content = obj
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| "历史消息内容必须是文本".to_string())?;
        let len = content.chars().count();
        if len > MAX_MESSAGE_CHARS {
            return Err(format!("单条历史消息不能超过 {MAX_MESSAGE_CHARS} 字"));
        }
        // 从最新往旧保留，超总预算时丢弃更早的上下文。
        if chars + len > MAX_HISTORY_CHARS {
            continue;
        }
        chars += len;
        recent.push(json!({ "role": role, "content": content }));
    }
    recent.reverse();
    // 旧版前端会把当前提问也放在 messages 末尾；服务端再去重，避免重复注入。
    if recent
        .last()
        .and_then(|m| m["content"].as_str())
        .is_some_and(|content| content == current)
    {
        recent.pop();
    }
    Ok(recent)
}

/// `POST /api/ai/chat` —— SSE 流
pub async fn chat(
    State(state): State<SharedState>,
    RequireUser(user): RequireUser,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let cfg = ai_config(&state);
    if !cfg["enabled"].as_bool().unwrap_or(false) {
        return Err(ApiError::forbidden_with_message(
            "AI 助手未启用，请联系管理员在后台开启",
        ));
    }
    let message = str_field(&body, "message");
    if message.is_empty() {
        return Err(ApiError::bad_request("消息不能为空"));
    }
    if message.chars().count() > MAX_MESSAGE_CHARS {
        return Err(ApiError::bad_request(format!(
            "消息不能超过 {MAX_MESSAGE_CHARS} 字"
        )));
    }
    let history = validated_history(&body, &message)
        .map_err(|message| ApiError::bad_request(message))?;
    let want = str_field(&body, "modelId");
    let card = pick_model(&cfg, &want).unwrap_or(Value::Null);
    let (base, model, provider) = match resolve_provider(&cfg, &card) {
        Ok(v) => v,
        Err(e) => return Err(ApiError::bad_request(e)),
    };

    // 每日次数上限（跨天惰性重置）
    let daily_limit = cfg["dailyLimit"].as_i64().unwrap_or(0);
    if daily_limit > 0 {
        let today = time::today_ymd();
        let uid = user.id.to_string();
        let allowed = match state.store.mutate(|db| {
            /* aiUsage 理论上永远是对象，但历史数据被写坏过（或被手工改成别的类型）。
             * 这里一律**安全重建**，不用 expect —— 配额统计丢了可以重来，500 就麻烦了。 */
            let mut usage: serde_json::Map<String, Value> = match db.settings.ai_usage.take() {
                Some(Value::Object(m)) => m,
                _ => serde_json::Map::new(),
            };
            // 跨天 → 整套归零（惰性重置）
            if usage.get("day").and_then(|v| v.as_str()) != Some(today.as_str()) {
                usage.clear();
                usage.insert("day".into(), json!(today));
            }
            let mut used_map: serde_json::Map<String, Value> = match usage.remove("used") {
                Some(Value::Object(m)) => m,
                _ => serde_json::Map::new(),
            };
            let n = used_map.get(&uid).and_then(|v| v.as_i64()).unwrap_or(0);
            /* 先判定、后自增：额度用完就直接放回原值 ——
             * 否则被拒掉的请求也在偷偷扣次数，配额会比配置的少一截。 */
            if n >= daily_limit {
                usage.insert("used".into(), Value::Object(used_map));
                db.settings.ai_usage = Some(Value::Object(usage));
                return false;
            }
            used_map.insert(uid, json!(n + 1));
            usage.insert("used".into(), Value::Object(used_map));
            db.settings.ai_usage = Some(Value::Object(usage));
            true
        }) {
            Ok(v) => v,
            // 用量没落盘就不放行：否则配额等于形同虚设
            Err(e) => {
                return Err(ApiError::internal(format!("保存 AI 用量失败：{e}")));
            }
        };
        if !allowed {
            return Err(ApiError::too_many(format!(
                "今日次数已用完（每天 {daily_limit} 次），明天再来吧"
            )));
        }
    }

    // 组装请求
    let context = if cfg["context"].as_bool().unwrap_or(true) {
        build_class_context(&state).0
    } else {
        String::new()
    };
    let env_note = "以下是网页平台的运行环境说明：这是网页，不是 QQ 群，请勿调用群聊类工具。";
    let final_msg = if context.is_empty() {
        format!("{env_note}\n\n【同学提问】\n{message}")
    } else {
        format!("{env_note}\n\n【以下是本班网站的实时数据】\n{context}\n\n【同学提问】\n{message}")
    };

    let (url, key, payload) = if cfg["mode"].as_str().unwrap_or("astrbot") == "astrbot" {
        (
            format!("{base}/api/v1/chat"),
            cfg["astrbotKey"].as_str().unwrap_or("").to_string(),
            json!({
                "message": final_msg,
                "username": format!("memo_{}", user.username),
                "session_id": format!("memoapp-u{}", user.id),
                "enable_streaming": true,
                "selected_model": model,
                "selected_provider": provider,
            }),
        )
    } else {
        let mut messages = Vec::new();
        if let Some(sp) = cfg["systemPrompt"].as_str().filter(|s| !s.is_empty()) {
            messages.push(json!({ "role": "system", "content": sp }));
        }
        messages.push(json!({ "role": "system", "content": env_note }));
        if !context.is_empty() {
            messages.push(json!({
                "role": "system",
                "content": format!("【本班网站的实时数据】\n{context}")
            }));
        }
        messages.extend(history);
        messages.push(json!({ "role": "user", "content": message }));
        (
            format!("{base}/chat/completions"),
            card["apiKey"].as_str().unwrap_or("").to_string(),
            json!({
                "model": model,
                "stream": true,
                "stream_options": { "include_usage": true },
                "messages": messages,
            }),
        )
    };

    // 先把校验做完再建流 —— 一旦开始流式响应就没法再回 4xx 了
    let resp = state
        .http
        .post(&url)
        .bearer_auth(&key)
        .json(&payload)
        .send()
        .await
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, format!("连不上上游：{e}")))?;
    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            friendly_ai_error(&text, status),
        ));
    }

    /* 统一转成 SSE 帧流。Content-Type 决定上游是事件流还是一次性 JSON；
     * 两种读取路径都把异常变成 error 帧，绝不把坏字节或 JSON 原文当正文。 */
    let is_sse = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream"));
    let (tx, rx) = tokio::sync::mpsc::channel::<String>(64);
    tokio::spawn(async move {
        // 首帧：告诉浏览器"流通了"，避免反代等待上游正文。
        if tx.send(": ok\n\n".to_string()).await.is_err() {
            return;
        }
        if !is_sse {
            let result = tokio::time::timeout(UPSTREAM_READ_TIMEOUT, read_json_response(resp)).await;
            match result {
                Ok(Ok(bytes)) => match decode_complete_json(&bytes) {
                    Ok((text, _)) => {
                        let frame = format!(
                            "data: {}\n\n",
                            json!({ "delta": text, "mode": "replace" })
                        );
                        if tx.send(frame).await.is_err() {
                            return;
                        }
                        let _ = tx.send("data: [DONE]\n\n".to_string()).await;
                    }
                    Err(message) => {
                        let _ = tx.send(error_frame(&message)).await;
                    }
                },
                Ok(Err(message)) => {
                    let _ = tx.send(error_frame(&message)).await;
                }
                Err(_) => {
                    let _ = tx.send(error_frame("AI 服务响应超时了，请稍后再试。")).await;
                }
            }
            return;
        }

        let mut upstream = std::pin::pin!(resp.bytes_stream());
        let mut parser = SseLineParser::default();
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(20));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            tokio::select! {
                chunk = tokio::time::timeout(UPSTREAM_READ_TIMEOUT, upstream.next()) => {
                    let chunk = match chunk {
                        Ok(Some(Ok(chunk))) => chunk,
                        Ok(Some(Err(e))) => {
                            let _ = tx.send(error_frame(&upstream_read_error(&e))).await;
                            return;
                        }
                        Ok(None) => {
                            let message = match parser.finish() {
                                Ok(()) => "AI 服务连接异常中断（未收到结束标记），回答可能不完整。",
                                Err(e) => e.message(),
                            };
                            let _ = tx.send(error_frame(message)).await;
                            return;
                        }
                        Err(_) => {
                            let _ = tx.send(error_frame("AI 服务响应超时了，请稍后再试。")).await;
                            return;
                        }
                    };
                    let mut events = Vec::new();
                    if let Err(e) = parser.push(&chunk, &mut events) {
                        // 同一网络块中，坏事件之前的合法增量仍然保留。
                        for event in events {
                            match event {
                                UpstreamEvent::Done => {
                                    let _ = tx.send("data: [DONE]\n\n".to_string()).await;
                                    return;
                                }
                                UpstreamEvent::Data(data) => {
                                    match frame_for_data(&data) {
                                        Ok(Some(frame)) => {
                                            if tx.send(frame).await.is_err() { return; }
                                        }
                                        Ok(None) => {}
                                        Err(message) => {
                                            let _ = tx.send(error_frame(&message)).await;
                                            return;
                                        }
                                    }
                                }
                            }
                        }
                        let _ = tx.send(error_frame(e.message())).await;
                        return;
                    }
                    for event in events {
                        match event {
                            UpstreamEvent::Done => {
                                let _ = tx.send("data: [DONE]\n\n".to_string()).await;
                                return;
                            }
                            UpstreamEvent::Data(data) => match frame_for_data(&data) {
                                Ok(Some(frame)) => {
                                    if tx.send(frame).await.is_err() { return; }
                                }
                                Ok(None) => {}
                                Err(message) => {
                                    let _ = tx.send(error_frame(&message)).await;
                                    return;
                                }
                            },
                        }
                    }
                }
                _ = ticker.tick() => {
                    if tx.send(": ping\n\n".to_string()).await.is_err() {
                        return;
                    }
                }
            }
        }
    });
    let stream = tokio_stream::wrappers::ReceiverStream::new(rx).map(|s| {
        Ok::<_, std::convert::Infallible>(axum::body::Bytes::from(s))
    });

    let body = Body::from_stream(stream);
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache, no-transform")
        .header(header::CONNECTION, "keep-alive")
        .header("x-accel-buffering", "no")
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()))
}

const MAX_SSE_EVENT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
enum UpstreamEvent {
    Data(String),
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SseError {
    InvalidUtf8,
    TooLarge,
}

impl SseError {
    fn message(self) -> &'static str {
        match self {
            Self::InvalidUtf8 => "AI 服务返回了无效 UTF-8 数据，回答可能不完整。",
            Self::TooLarge => "AI 服务返回的数据过大，回答可能不完整。",
        }
    }
}

/// 按字节缓存 SSE 行，只在空行结束一个完整事件。
///
/// UTF-8 字符可以跨 HTTP 块，但不能跨 ASCII 换行；因此完整行再严格解码，
/// 既不会拆坏中文，也不会用 lossy 替换把坏字节泄漏成正文。
#[derive(Default)]
struct SseLineParser {
    line: Vec<u8>,
    data_lines: Vec<String>,
    data_bytes: usize,
    skip_lf: bool,
    at_start: bool,
}

impl SseLineParser {
    fn push(
        &mut self,
        chunk: &[u8],
        events: &mut Vec<UpstreamEvent>,
    ) -> Result<(), SseError> {
        for &byte in chunk {
            if self.skip_lf {
                self.skip_lf = false;
                if byte == b'\n' {
                    continue;
                }
            }
            match byte {
                b'\r' | b'\n' => self.end_line(events)?,
                _ => {
                    self.line.push(byte);
                    if self.line.len() + self.data_bytes > MAX_SSE_EVENT_BYTES {
                        return Err(SseError::TooLarge);
                    }
                }
            }
            if matches!(byte, b'\r' | b'\n') {
                self.skip_lf = byte == b'\r';
            }
        }
        Ok(())
    }

    fn end_line(&mut self, events: &mut Vec<UpstreamEvent>) -> Result<(), SseError> {
        let bytes = std::mem::take(&mut self.line);
        let line = std::str::from_utf8(&bytes).map_err(|_| SseError::InvalidUtf8)?;
        let line = if self.at_start {
            self.at_start = false;
            line.strip_prefix('\u{feff}').unwrap_or(line)
        } else {
            line
        };
        if line.is_empty() {
            self.dispatch(events);
            return Ok(());
        }
        if line.starts_with(':') {
            return Ok(());
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        if field == "data" {
            let value = value.strip_prefix(' ').unwrap_or(value);
            self.data_bytes += value.len();
            self.data_lines.push(value.to_string());
        }
        // event/id/retry 和其他未知字段按 SSE 规范忽略。
        Ok(())
    }

    fn dispatch(&mut self, events: &mut Vec<UpstreamEvent>) {
        if self.data_lines.is_empty() {
            return;
        }
        let data = std::mem::take(&mut self.data_lines).join("\n");
        self.data_bytes = 0;
        if data.trim() == "[DONE]" {
            events.push(UpstreamEvent::Done);
        } else {
            events.push(UpstreamEvent::Data(data));
        }
    }

    /// EOF 时允许收完最后一个物理行，但没有空行的 data 事件仍不完整、不派发。
    fn finish(&mut self) -> Result<(), SseError> {
        if !self.line.is_empty() {
            let mut events = Vec::new();
            self.end_line(&mut events)?;
        }
        Ok(())
    }
}

fn error_frame(message: &str) -> String {
    format!("data: {}\n\n", json!({ "error": message }))
}

fn json_error_message(obj: &Value) -> Option<String> {
    let error = obj.get("error")?;
    if error.is_null() {
        return None;
    }
    let raw = error.as_str().map(str::to_string).unwrap_or_else(|| error.to_string());
    Some(friendly_ai_error(&raw, 502))
}

fn frame_for_data(data: &str) -> Result<Option<String>, String> {
    let data = data.trim();
    if data.is_empty() {
        return Ok(None);
    }
    let obj: Value = serde_json::from_str(data)
        .map_err(|_| "AI 服务返回了无效 JSON，回答可能不完整。".to_string())?;
    if let Some(message) = json_error_message(&obj) {
        return Err(message);
    }
    let Some((text, mode)) = extract_delta(&obj) else {
        return Ok(None);
    };
    Ok(Some(format!(
        "data: {}\n\n",
        json!({ "delta": text, "mode": mode })
    )))
}

fn upstream_read_error(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "AI 服务响应超时了，请稍后再试。".into()
    } else {
        friendly_ai_error(&error.to_string(), 502)
    }
}

async fn read_json_response(resp: reqwest::Response) -> Result<Vec<u8>, String> {
    let mut upstream = std::pin::pin!(resp.bytes_stream());
    let mut bytes = Vec::new();
    while let Some(chunk) = upstream.next().await {
        let chunk = chunk.map_err(|e| upstream_read_error(&e))?;
        if bytes.len() + chunk.len() > MAX_UPSTREAM_JSON_BYTES {
            return Err("AI 服务返回的 JSON 数据过大。".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn decode_complete_json(bytes: &[u8]) -> Result<(String, &'static str), String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "AI 服务返回了无效 UTF-8 JSON。".to_string())?;
    let obj: Value = serde_json::from_str(text)
        .map_err(|_| "AI 服务返回了无效 JSON。".to_string())?;
    if let Some(message) = json_error_message(&obj) {
        return Err(message);
    }
    let (text, _) = extract_delta(&obj)
        .ok_or_else(|| "AI 服务未返回可显示的正文。".to_string())?;
    if text.is_empty() {
        return Err("AI 服务未返回可显示的正文。".into());
    }
    // 一次性 JSON 的正文可能是完整回复，也可能是完整分段，必须 replace。
    Ok((text, "replace"))
}

/// 从上游帧里抽出正文增量
///
/// 双模式：AstrBot 形态与 OpenAI 形态都支持。
/// 返回 `(文本, 模式)`；模式是 `delta`（追加）还是 `replace`（替换）。
pub fn extract_delta(o: &Value) -> Option<(String, &'static str)> {
    // 字符串入参
    if let Some(s) = o.as_str() {
        return Some((s.to_string(), "delta"));
    }
    // ---- AstrBot 形态：只有 plain 是正文，附件/错误/思考/工具事件一律忽略 ----
    if let Some(chain) = o.get("chain_type").and_then(|v| v.as_str()) {
        if matches!(chain, "reasoning" | "tool_call" | "tool_call_result") {
            return None;
        }
    }
    if let Some(typ) = o.get("type").and_then(|v| v.as_str()) {
        if typ != "plain" {
            return None;
        }
        if let Some(data) = o.get("data").and_then(|v| v.as_str()) {
            let mode = if o.get("streaming").and_then(|v| v.as_bool()) == Some(false) {
                "replace"
            } else {
                "delta"
            };
            return Some((data.to_string(), mode));
        }
    }
    // ---- OpenAI 形态 ----
    if let Some(choices) = o.get("choices").and_then(|v| v.as_array()) {
        if let Some(c0) = choices.first() {
            if let Some(t) = c0
                .get("delta")
                .and_then(|d| d.get("content"))
                .and_then(|v| v.as_str())
            {
                return Some((t.to_string(), "delta"));
            }
            if let Some(t) = c0
                .get("delta")
                .and_then(|d| d.get("text"))
                .and_then(|v| v.as_str())
            {
                return Some((t.to_string(), "delta"));
            }
            if let Some(t) = c0
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(|v| v.as_str())
            {
                return Some((t.to_string(), "replace"));
            }
            if let Some(t) = c0.get("text").and_then(|v| v.as_str()) {
                return Some((t.to_string(), "delta"));
            }
        }
    }
    // ---- 通用兜底 ----
    for key in ["text", "content", "delta"] {
        if let Some(t) = o.get(key).and_then(|v| v.as_str()) {
            return Some((t.to_string(), "delta"));
        }
    }
    if let Some(t) = o
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(|v| v.as_str())
    {
        return Some((t.to_string(), "replace"));
    }
    None
}

/// 上游错误 → 给同学看得懂的话
///
/// 分成 13 类固定文案。**只有电教委员**的响应才追加上游原文
/// （防止上游把 Key 回显给全班）。
pub fn friendly_ai_error(raw: &str, status: u16) -> String {
    let lower = raw.to_lowercase();
    let msg = if lower.contains("insufficient") || lower.contains("余额") || lower.contains("quota") {
        "AI 服务余额不足，请联系管理员充值。"
    } else if lower.contains("invalid api key") || lower.contains("unauthorized") || lower.contains("401") {
        "AI 服务的密钥无效，请联系管理员检查配置。"
    } else if lower.contains("permission") || lower.contains("403") {
        "AI 服务拒绝了这次请求（权限不足），请联系管理员。"
    } else if lower.contains("model") && lower.contains("not found") {
        "AI 服务没有这个模型，请联系管理员确认模型名称。"
    } else if lower.contains("rate") && lower.contains("limit") {
        "AI 服务请求太频繁，请稍后再试。"
    } else if lower.contains("context") && lower.contains("length") {
        "这次的内容太长了，请简短一点再问。"
    } else if lower.contains("content") && lower.contains("policy") {
        "这个问题触发了内容审核，换个问法试试。"
    } else if status >= 500 {
        "AI 服务出错了，请稍后再试。"
    } else if lower.contains("timeout") || lower.contains("timed out") {
        "AI 服务响应超时了，请稍后再试。"
    } else if lower.contains("dns") || lower.contains("getaddrinfo") {
        "连不上 AI 服务（域名解析失败），请稍后再试。"
    } else if lower.contains("econnrefused") || lower.contains("connection refused") {
        "连不上 AI 服务（连接被拒绝），请稍后再试。"
    } else if lower.contains("econnreset") || lower.contains("socket hang up") {
        "AI 服务的连接中断了，请稍后再试。"
    } else if lower.contains("tls") || lower.contains("certificate") || lower.contains("ssl") {
        "AI 服务的证书有问题，请联系管理员。"
    } else if lower.contains("/session") || lower.contains("会话") || lower.contains("conversation") {
        "会话已失效，已自动重置，请再发一次。"
    } else {
        "AI 服务暂时不可用，请稍后再试。"
    };
    msg.to_string()
}

/// `GET /api/admin/astrbot-sessions` —— 列出 AstrBot 会话（只处理本站创建的）
pub async fn astrbot_sessions(
    State(state): State<SharedState>,
    RequireElecAdmin(_f, _user): RequireElecAdmin,
) -> ApiResult<Response> {
    let cfg = ai_config(&state);
    let base = cfg["astrbotUrl"].as_str().unwrap_or("").trim().to_string();
    let key = cfg["astrbotKey"].as_str().unwrap_or("").to_string();
    if base.is_empty() || key.is_empty() {
        return Err(ApiError::bad_request("AI 未配置 AstrBot 地址 / API Key"));
    }
    let resp = state
        .http
        .get(format!("{}/api/v1/chat/sessions", base.trim_end_matches('/')))
        .bearer_auth(&key)
        .send()
        .await
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, format!("连不上 AstrBot：{e}")))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            format!("AstrBot 返回 {status}：{}", text.chars().take(200).collect::<String>()),
        ));
    }
    let parsed: Value = serde_json::from_str(&text).unwrap_or(json!({}));
    let all = parsed
        .get("sessions")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let ours: Vec<Value> = all
        .iter()
        .filter(|s| {
            s.get("session_id")
                .and_then(|v| v.as_str())
                .map(|id| id.starts_with("memoapp-"))
                .unwrap_or(false)
        })
        .cloned()
        .collect();
    /* 活跃会话 = `memoapp-u<userId>`（每个学生一个）。
     * 判定口径统一按「用户是否还在」：这样 stale 和 active 不会打架。 */
    let active: HashSet<String> = {
        let db = state.store.read();
        db.users
            .iter()
            .map(|u| format!("memoapp-u{}", u.id))
            .collect()
    };
    let list: Vec<Value> = ours
        .iter()
        .map(|s| {
            let id = s.get("session_id").and_then(|v| v.as_str()).unwrap_or("");
            json!({
                "id": id,
                "title": s.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                "updatedAt": s.get("updated_at").and_then(|v| v.as_str()).unwrap_or(""),
                "active": active.contains(id),
            })
        })
        .collect();
    let stale: Vec<String> = list
        .iter()
        .filter(|s| s["active"] == json!(false))
        .filter_map(|s| s["id"].as_str().map(|s| s.to_string()))
        .collect();
    // 活跃条数按「会话」数，不是「用户」数
    let active_count = list.iter().filter(|s| s["active"] == json!(true)).count();
    Ok(Json(json!({
        "total": all.len(),
        "ours": ours.len(),
        "activeCount": active_count,
        "stale": stale,
        "list": list,
    }))
    .into_response())
}

/// `POST /api/admin/astrbot-sessions/clean` —— 清理不活跃的会话
pub async fn astrbot_clean(
    State(state): State<SharedState>,
    RequireElecAdmin(_f, _user): RequireElecAdmin,
    JsonBody(body): JsonBody<Value>,
) -> ApiResult<Response> {
    let cfg = ai_config(&state);
    let base = cfg["astrbotUrl"].as_str().unwrap_or("").trim().to_string();
    let key = cfg["astrbotKey"].as_str().unwrap_or("").to_string();
    if base.is_empty() || key.is_empty() {
        return Err(ApiError::bad_request("AI 未配置 AstrBot 地址 / API Key"));
    }
    let ids = str_array_field(&body, "ids");
    /* 只删本站创建的、且当前**没有对应用户**的会话。
     * 站内 session_id 固定是 `memoapp-u{id}`，所以「活跃」只能按用户名册判 ——
     * 旧写法用「排除 memoapp-u 前缀」当活跃条件，等于把所有本站会话都排掉了，永远清不掉。 */
    let active: HashSet<String> = {
        let db = state.store.read();
        db.users
            .iter()
            .map(|u| format!("memoapp-u{}", u.id))
            .collect()
    };
    let targets: Vec<String> = ids
        .into_iter()
        .filter(|id| id.starts_with("memoapp-") && !active.contains(id))
        .collect();
    if targets.is_empty() {
        return Err(ApiError::bad_request(
            "没有可清理的会话（只会清理本站创建、且当前无人在用的会话）",
        ));
    }
    let resp = state
        .http
        .post(format!(
            "{}/api/v1/chat/sessions/batch-delete",
            base.trim_end_matches('/')
        ))
        .bearer_auth(&key)
        .json(&json!({ "session_ids": targets }))
        .send()
        .await
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, format!("连不上 AstrBot：{e}")))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            format!("AstrBot 返回 {status}：{}", text.chars().take(200).collect::<String>()),
        ));
    }
    Ok(Json(json!({ "ok": true, "deleted": targets.len() })).into_response())
}

// ---------------------------------------------------------------- 班级上下文

/// 组装注入给 AI 的班级实时上下文
///
/// 返回 `(上下文文本, 错误列表)`。
/// **异常不吞**：出错时把消息记进 errors，已收集的内容不丢。
pub fn build_class_context(state: &SharedState) -> (String, Vec<String>) {
    let errors: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let db = state.store.read();
    let settings = &db.settings;

    // 上下文天数：1~400
    let ctx_days = settings
        .ai_chat
        .as_ref()
        .and_then(|c| c.get("ctxDays"))
        .and_then(|v| v.as_i64())
        .unwrap_or(7)
        .clamp(1, 400);

    // 今天 = 真实日历日期；展示日期 = 备忘录页面当前显示的那天（可能不同）
    let today = time::today_ymd();
    let effective = memo_core::domain::effective_date(settings, chrono::Local::now());
    let shown = effective.date.clone();
    lines.push(format!("今天是 {today}。"));
    if shown != today {
        lines.push(format!(
            "注意：网站首页当前显示的是 {shown} 的作业（管理员设置了「今日默认显示」），不是 {today}。"
        ));
    }

    // 作业：近 CTX_FULL_DAYS 天给全文，更早的压缩
    const CTX_FULL_DAYS: i64 = 7;
    const CTX_MEMO_BUDGET: usize = 30000;
    let cutoff = memo_core::domain::shift_days(&today, -(ctx_days - 1));
    let mut memo_text = String::new();
    let mut oldest_omitted = 0usize;
    let mut dates: Vec<String> = db.memos.iter().map(|m| m.date.clone()).collect();
    dates.sort();
    dates.dedup();
    for date in dates.iter().filter(|d| d.as_str() >= cutoff.as_str()) {
        let mut day_lines = Vec::new();
        for subject in memo_core::positions::SUBJECTS {
            let Some(memo) = memo_core::domain::find_memo(&db, date, subject) else {
                continue;
            };
            let text = memo_core::sanitize::html_to_text(&memo.content);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            let limit = if time::diff_days(&today, date).unwrap_or(999) < CTX_FULL_DAYS {
                150
            } else {
                60
            };
            let snippet: String = text.chars().take(limit).collect();
            day_lines.push(format!("【{subject}】{snippet}"));
        }
        if day_lines.is_empty() {
            continue;
        }
        let block = format!("—— {date} ——\n{}", day_lines.join("\n"));
        if memo_text.len() + block.len() > CTX_MEMO_BUDGET {
            // 超预算时按"日期块"整块丢弃最旧的（绝不切在中间）
            oldest_omitted += 1;
            continue;
        }
        memo_text.push_str(&block);
        memo_text.push('\n');
    }
    if oldest_omitted > 0 {
        lines.push(format!("（最早 {oldest_omitted} 段作业已省略）"));
    }
    if !memo_text.is_empty() {
        lines.push("【作业记录】".to_string());
        lines.push(memo_text.trim_end().to_string());
    } else {
        lines.push("【作业记录】目前没有作业记录。".to_string());
    }

    // 值日：调休补课日按"补的那天"算
    let school_day = school_day_of(&db, &today);
    if school_day.dow >= 1 && school_day.dow <= 5 {
        lines.push(format!("【值日】今天是周{}", school_day.dow));
    }

    // 倒计时
    if let Some(cd) = settings.countdowns.as_ref() {
        if cd.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false) {
            if let Some(items) = cd.get("items").and_then(|v| v.as_array()) {
                for item in items {
                    let label = item.get("label").and_then(|v| v.as_str()).unwrap_or("");
                    let date = item.get("date").and_then(|v| v.as_str()).unwrap_or("");
                    if label.is_empty() || date.is_empty() {
                        continue;
                    }
                    let days = time::diff_days(date, &today).unwrap_or(0);
                    lines.push(format!("【倒计时】{label}：{date}（还有 {days} 天）"));
                }
            }
        }
    }

    (lines.join("\n"), errors)
}

/// 某天是"课表上的星期几"
///
/// 调休补课日的**唯一判定来源**：放假 → 不上课；调休 → 按补的那天算。
pub fn school_day_of(db: &memo_core::Db, date: &str) -> SchoolDay {
    let Some(parsed) = time::parse_ymd(date) else {
        return SchoolDay {
            dow: 0,
            kind: "normal".into(),
            name: String::new(),
            weekday: None,
        };
    };
    let iso = time::iso_weekday(parsed) as i64;
    let holiday = db
        .settings
        .holidays
        .as_ref()
        .and_then(|hs| hs.iter().find(|h| h.date == date));
    let Some(h) = holiday else {
        return SchoolDay {
            dow: if iso <= 5 { iso } else { 0 },
            kind: "normal".into(),
            name: String::new(),
            weekday: None,
        };
    };
    if h.kind == "work" {
        let wd = h.weekday.filter(|w| (1..=5).contains(w));
        SchoolDay {
            dow: wd.unwrap_or(if iso <= 5 { iso } else { 1 }),
            kind: "makeup".into(),
            name: h.name.clone(),
            weekday: h.weekday,
        }
    } else {
        SchoolDay {
            dow: 0,
            kind: "off".into(),
            name: h.name.clone(),
            weekday: None,
        }
    }
}

/// 某天的上课日信息
#[derive(Debug, Clone)]
pub struct SchoolDay {
    /// 星期几（1~5；0 = 不上课）
    pub dow: i64,
    /// `normal` / `makeup` / `off`
    pub kind: String,
    /// 假期/调休名称
    pub name: String,
    /// 调休补课是星期几
    pub weekday: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_models_keeps_stable_ids() {
        let raw = json!([
            { "id": "a", "label": "甲", "model": "m1", "isDefault": true },
            { "label": "乙", "model": "m2" },
            { "label": "乙", "model": "m3" }
        ]);
        let out = sanitize_models(&raw);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0]["id"], "a");
        assert_eq!(out[1]["id"], "乙");
        assert_eq!(out[2]["id"], "乙 (2)");
    }

    #[test]
    fn only_one_default_model() {
        let raw = json!([
            { "id": "a", "label": "甲", "model": "m1", "isDefault": true },
            { "id": "b", "label": "乙", "model": "m2", "isDefault": true }
        ]);
        let out = sanitize_models(&raw);
        assert_eq!(out[0]["isDefault"], json!(true));
        assert_eq!(out[1]["isDefault"], json!(false));
    }

    #[test]
    fn test_model_uses_submitted_card_and_preserves_saved_key() {
        let cfg = json!({
            "mode": "openai",
            "models": [
                { "id": "default", "label": "默认", "model": "model-a", "baseUrl": "https://a.test/v1", "apiKey": "key-a", "isDefault": true },
                { "id": "target", "label": "目标", "model": "model-b", "baseUrl": "https://b.test/v1", "apiKey": "saved-key-b" }
            ]
        });
        let body = json!({
            "card": {
                "id": "target",
                "label": "目标",
                "model": "edited-model-b",
                "baseUrl": "https://b.test/v1",
                "apiKey": ""
            }
        });
        let card = pick_test_model(&cfg, &body).unwrap();
        assert_eq!(card["id"], "target");
        assert_eq!(card["model"], "edited-model-b");
        assert_eq!(card["apiKey"], "saved-key-b");
        let mut changed = body;
        changed["card"]["baseUrl"] = json!("https://other.test/v1");
        assert_eq!(pick_test_model(&cfg, &changed).unwrap()["apiKey"], "");
    }

    #[test]
    fn test_request_uses_openai_chat_completions_shape() {
        let cfg = json!({ "mode": "openai" });
        let card = json!({
            "id": "target",
            "label": "目标",
            "model": "model-b",
            "baseUrl": "https://b.test/v1/",
            "apiKey": "local-test-key"
        });
        let (url, key, payload) = build_test_request(&cfg, &card, "teacher", 12).unwrap();
        assert_eq!(url, "https://b.test/v1/chat/completions");
        assert_eq!(key, "local-test-key");
        assert_eq!(payload["model"], "model-b");
        assert_eq!(payload["messages"][0]["role"], "user");
        assert_eq!(payload["messages"][0]["content"], "你好");
        assert_eq!(payload["stream"], false);
        assert!(payload.get("message").is_none());
    }

    #[test]
    fn empty_models_are_skipped() {
        let raw = json!([{ "label": "", "model": "" }]);
        assert!(sanitize_models(&raw).is_empty());
    }

    #[test]
    fn extract_delta_handles_openai_shape() {
        let o = json!({ "choices": [ { "delta": { "content": "你好" } } ] });
        assert_eq!(extract_delta(&o), Some(("你好".into(), "delta")));
    }

    #[test]
    fn extract_delta_skips_session_events() {
        let o = json!({ "type": "session_id", "data": "x" });
        assert!(extract_delta(&o).is_none());
    }

    #[test]
    fn astrbot_only_accepts_plain_body_text() {
        assert_eq!(
            extract_delta(&json!({ "type": "plain", "data": "正文" })),
            Some(("正文".into(), "delta"))
        );
        assert_eq!(
            extract_delta(&json!({ "type": "plain", "data": "完整正文", "streaming": false })),
            Some(("完整正文".into(), "replace"))
        );
        for typ in ["image", "file", "record", "error", "tool", "session_id", "end"] {
            assert_eq!(
                extract_delta(&json!({ "type": typ, "data": "不能显示" })),
                None,
                "type {typ} must not become body text"
            );
        }
        for chain in ["reasoning", "tool_call", "tool_call_result"] {
            assert_eq!(
                extract_delta(&json!({ "type": "plain", "chain_type": chain, "data": "思考过程" })),
                None
            );
            assert_eq!(
                extract_delta(&json!({ "chain_type": chain, "content": "工具输出" })),
                None
            );
        }
    }

    #[test]
    fn sse_parser_handles_every_byte_boundary_and_multiline_data() {
        let source = concat!(
            ": comment\r\n",
            "event: message\r\n",
            "data: {\"choices\":[\r\n",
            "data: {\"delta\":{\"content\":\"你好，世界\"}}]}\r\n",
            "\r\n",
            "data: [DONE]\r\n\r\n"
        );
        let bytes = source.as_bytes();
        // 包括完全未拆分、每个两段边界、以及逐字节输入。
        for split in 0..=bytes.len() {
            let mut parser = SseLineParser::default();
            let mut events = Vec::new();
            parser.push(&bytes[..split], &mut events).unwrap();
            parser.push(&bytes[split..], &mut events).unwrap();
            parser.finish().unwrap();
            assert_eq!(events.len(), 2, "split at byte {split}");
            assert!(matches!(&events[0], UpstreamEvent::Data(data)
                if data == "{\"choices\":[\n{\"delta\":{\"content\":\"你好，世界\"}}]}"));
            assert_eq!(events[1], UpstreamEvent::Done);
            let frame = frame_for_data(match &events[0] {
                UpstreamEvent::Data(data) => data,
                _ => unreachable!(),
            })
            .unwrap()
            .unwrap();
            let value: Value = serde_json::from_str(frame.strip_prefix("data: ").unwrap().trim()).unwrap();
            assert_eq!(value["delta"], "你好，世界");
            assert_eq!(value["mode"], "delta");
        }
    }

    #[test]
    fn sse_parser_waits_for_blank_line_and_rejects_bad_utf8() {
        let mut parser = SseLineParser::default();
        let mut events = Vec::new();
        parser
            .push(b"data: {\"type\":\"plain\",\"data\":\"x\"}\n", &mut events)
            .unwrap();
        parser.finish().unwrap();
        assert!(events.is_empty(), "an event without a blank line is incomplete");

        let mut bad = SseLineParser::default();
        assert_eq!(
            bad.push(b"data: \xff\n\n", &mut Vec::new()),
            Err(SseError::InvalidUtf8)
        );
    }

    #[test]
    fn invalid_json_becomes_an_error_frame_without_leaking_raw_data() {
        let raw = "{\"id\":\"202611201451200354ae6ecfb64ff7\",\"created\":";
        let message = frame_for_data(raw).unwrap_err();
        assert!(message.contains("无效 JSON"));
        let frame = error_frame(&message);
        let encoded: Value = serde_json::from_str(frame.strip_prefix("data: ").unwrap().trim()).unwrap();
        assert!(encoded["error"].as_str().unwrap().contains("无效 JSON"));
        assert!(!frame.contains("202611201451200354ae6ecfb64ff7"));
        assert!(!frame.contains("created"));
        assert!(!frame.contains("[DONE]"));
    }

    #[test]
    fn non_sse_json_is_decoded_once_as_replace() {
        let openai = r#"{"choices":[{"message":{"role":"assistant","content":"完整回复"}}]}"#.as_bytes();
        assert_eq!(
            decode_complete_json(openai),
            Ok(("完整回复".into(), "replace"))
        );
        let astrbot = r#"{"type":"plain","data":"完整回复"}"#.as_bytes();
        assert_eq!(
            decode_complete_json(astrbot),
            Ok(("完整回复".into(), "replace"))
        );
        assert!(decode_complete_json(br#"{"choices":[{"message"#).is_err());
        assert!(decode_complete_json(b"{\"type\":\"plain\",\"data\":\"\xff\"}").is_err());
    }

    #[test]
    fn upstream_error_events_terminate_as_friendly_errors() {
        let message = frame_for_data(
            r#"{"error":{"message":"invalid api key: do-not-leak-this-key"}}"#,
        )
        .unwrap_err();
        assert!(message.contains("密钥"));
        assert!(!message.contains("do-not-leak-this-key"));
    }

    #[test]
    fn validated_history_limits_roles_length_and_duplicate_current_message() {
        let body = json!({
            "message": "当前问题",
            "messages": [
                { "role": "user", "content": "上一轮" },
                { "role": "assistant", "content": "上一轮回答" },
                { "role": "user", "content": "当前问题" }
            ]
        });
        let history = validated_history(&body, "当前问题").unwrap();
        assert_eq!(
            history,
            vec![
                json!({ "role": "user", "content": "上一轮" }),
                json!({ "role": "assistant", "content": "上一轮回答" })
            ]
        );

        let injection = json!({ "messages": [{ "role": "system", "content": "越权指令" }] });
        assert!(validated_history(&injection, "当前问题").is_err());
        let too_long = json!({ "messages": [{ "role": "user", "content": "字".repeat(MAX_MESSAGE_CHARS + 1) }] });
        assert!(validated_history(&too_long, "当前问题").is_err());
        let over_budget = json!({ "messages": (0..4).map(|_| json!({
            "role": "user", "content": "字".repeat(7_000)
        })).collect::<Vec<_>>() });
        let kept = validated_history(&over_budget, "当前问题").unwrap();
        assert_eq!(kept.len(), 3, "the newest messages must fit the total budget");

        let many = json!({ "messages": (0..30).map(|i| json!({
            "role": "user", "content": format!("问题 {i}")
        })).collect::<Vec<_>>() });
        assert_eq!(validated_history(&many, "当前问题").unwrap().len(), MAX_HISTORY_MESSAGES);
    }

    #[test]
    fn friendly_errors_are_chinese() {
        let msg = friendly_ai_error("insufficient balance", 400);
        assert!(msg.contains("余额"));
    }
}
