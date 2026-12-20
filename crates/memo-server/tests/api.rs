//! 集成测试：直接用 axum 的 `oneshot` 打路由，不起真实端口。
//!
//! 覆盖的是"最容易被改坏"的那几条：登录门禁、鉴权族、响应形状。

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use memo_core::config::Config;
use memo_core::store::Store;
use serde_json::{json, Value};
use tower::ServiceExt;

/// 起一个带测试数据的应用
async fn test_app() -> (Router, tempfile::TempDir) {
    test_app_with_dino_scores(Vec::new()).await
}

/// 起一个带测试数据的应用，并交出 `SharedState`（要查库里的内容时用）
async fn test_app_with_state() -> (Router, tempfile::TempDir, memo_server::state::SharedState) {
    test_app_with_dino_scores_and_state(Vec::new()).await
}

/// 可预置 Dino 成绩的应用；不传集合时同时覆盖旧库缺省兼容。
async fn test_app_with_dino_scores(dino_scores: Vec<Value>) -> (Router, tempfile::TempDir) {
    let (app, dir, _state) = test_app_with_dino_scores_and_state(dino_scores).await;
    (app, dir)
}

/// 可预置 Dino 成绩的应用，并交出 `SharedState`。
async fn test_app_with_dino_scores_and_state(
    dino_scores: Vec<Value>,
) -> (Router, tempfile::TempDir, memo_server::state::SharedState) {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("store.json");

    // 造几个账号：电教委员（超管）、班主任（超管）、普通同学
    let hash = memo_core::auth::hash_pwd("test1234").unwrap();
    let mk = |id: i64, username: &str, name: &str, level: i64, position: &str| {
        json!({
            "id": id,
            "username": username,
            "display_name": name,
            "student_id": format!("{:02}", id),
            "password_hash": hash,
            "role_level": level,
            "position": position,
            "first_login": 0,
            "created_at": "2026/1/1 00:00:00"
        })
    };
    let mut store_json = json!({
        "users": [
            mk(1, "elec01", "电教", 2, "电教委员"),
            mk(2, "head01", "班主任", 2, "班主任"),
            mk(3, "stu01", "同学", 0, "我不是以上职位"),
            // 课代表是 level 1 管理员：能进后台，但不能改别人的性别
            mk(4, "sub01", "语文课代表", 1, "语文课代表"),
        ],
        "memos": [],
        "audit_log": [],
        "sessions": [],
        "announcements": [],
        "finances": [],
        "funds": [],
        "votes": [],
        "wall": [],
        "messages": [],
        "activities": [],
        "homeworkDone": [],
        "wallReplies": [],
        "birthdayWishes": [],
        "settings": {},
        "seq": { "users": 4 }
    });
    if !dino_scores.is_empty() {
        store_json["dinoScores"] = Value::Array(dino_scores);
    }
    std::fs::write(&db_path, serde_json::to_string_pretty(&store_json).unwrap()).unwrap();

    let store = Store::open(&db_path).unwrap();
    let mut config = Config::from_env();
    config.db_path = db_path;
    config.public_dir = dir.path().join("public");
    let state = std::sync::Arc::new(memo_server::state::AppState::new(store, config));
    // state 克隆一份给 Router，原始的那份留给测试自己查库用
    (memo_server::build_app(state.clone()), dir, state)
}

/// 发一个请求
async fn call(
    app: &Router,
    method: &str,
    path: &str,
    body: Option<Value>,
    cookie: Option<&str>,
) -> (StatusCode, Value, Option<String>) {
    let mut builder = Request::builder().method(method).uri(path);
    let mut body_bytes = Body::empty();
    if let Some(b) = body {
        body_bytes = Body::from(serde_json::to_vec(&b).unwrap());
        builder = builder.header("content-type", "application/json");
    }
    if let Some(c) = cookie {
        builder = builder.header("cookie", format!("session={c}"));
    }
    let req = builder.body(body_bytes).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let set_cookie = resp
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value, set_cookie)
}

/// 发一个只读 GET，保留响应头与原始 body（测 ETag / 304 用）
async fn call_raw(
    app: &Router,
    path: &str,
    cookie: Option<&str>,
    if_none_match: Option<&str>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method("GET").uri(path);
    if let Some(c) = cookie {
        builder = builder.header("cookie", format!("session={c}"));
    }
    if let Some(tag) = if_none_match {
        builder = builder.header("if-none-match", tag);
    }
    let resp = app
        .clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    (status, headers, bytes.to_vec())
}

/// 登录并返回会话 token
async fn login(app: &Router, username: &str) -> String {
    login_with(app, username, "test1234").await
}

/// 用指定密码登录并返回会话 token
async fn login_with(app: &Router, username: &str, password: &str) -> String {
    let (status, _body, cookie) = call(
        &app,
        "POST",
        "/api/login",
        Some(json!({ "username": username, "password": password })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "登录失败：{username}");
    let cookie = cookie.unwrap();
    cookie
        .split(';')
        .next()
        .unwrap()
        .split('=')
        .nth(1)
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn login_gate_blocks_protected_api() {
    let (app, _dir) = test_app().await;
    let (status, body, _) = call(&app, "GET", "/api/memos", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], "请先登录后再使用");
    assert_eq!(body["needLogin"], json!(true));
}

#[tokio::test]
async fn whitelist_allows_login_and_meta() {
    let (app, _dir) = test_app().await;
    let (status, body, _) = call(&app, "GET", "/api/meta", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["version"].is_string());
    assert_eq!(body["subjects"].as_array().unwrap().len(), 12);

    let (status, body, _) = call(&app, "GET", "/api/me", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["user"], Value::Null);
}

#[tokio::test]
async fn login_sets_cookie_and_returns_public_user() {
    let (app, _dir) = test_app().await;
    let (status, body, cookie) = call(
        &app,
        "POST",
        "/api/login",
        Some(json!({ "username": "elec01", "password": "test1234" })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["firstLogin"], json!(false));
    assert_eq!(body["user"]["username"], "elec01");
    assert_eq!(body["user"]["roleLevel"], json!(2));
    // 19 个字段（avatar 是头像版本号，PublicUser 里对应的 URL 字段）
    let obj = body["user"].as_object().unwrap();
    assert_eq!(obj.len(), 19, "pubUser 字段数不对：{obj:?}");
    assert!(obj.contains_key("avatar"), "pubUser 缺 avatar 字段");
    // Cookie 属性
    let cookie = cookie.unwrap();
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Lax"));
    assert!(cookie.contains("Path=/"));
}

#[tokio::test]
async fn bad_password_gives_same_error_as_unknown_user() {
    let (app, _dir) = test_app().await;
    let (s1, b1, _) = call(
        &app,
        "POST",
        "/api/login",
        Some(json!({ "username": "elec01", "password": "wrong" })),
        None,
    )
    .await;
    let (s2, b2, _) = call(
        &app,
        "POST",
        "/api/login",
        Some(json!({ "username": "nobody", "password": "wrong" })),
        None,
    )
    .await;
    assert_eq!(s1, StatusCode::UNAUTHORIZED);
    assert_eq!(s2, StatusCode::UNAUTHORIZED);
    assert_eq!(b1["error"], b2["error"]);
    assert_eq!(b1["error"], "账号或密码错误");
}

#[tokio::test]
async fn missing_fields_gives_400() {
    let (app, _dir) = test_app().await;
    let (status, body, _) = call(
        &app,
        "POST",
        "/api/login",
        Some(json!({ "username": "", "password": "" })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "请输入账号和密码");
}

#[tokio::test]
async fn level_requirement_is_enforced() {
    let (app, _dir) = test_app().await;
    let student = login(&app, "stu01").await;
    let admin = login(&app, "elec01").await;

    // 普通同学访问管理接口 → 403
    let (status, body, _) = call(&app, "GET", "/api/admin/users", None, Some(&student)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "权限不足");

    // 电教委员可以
    let (status, _, _) = call(&app, "GET", "/api/admin/users", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn elec_admin_is_judged_by_position_not_level() {
    let (app, _dir) = test_app().await;
    // 班主任是超管但不是电教委员 → 访问电教委员专属接口应 403
    let head = login(&app, "head01").await;
    let (status, body, _) = call(&app, "GET", "/api/position-limits", None, Some(&head)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "权限不足：职位名额仅电教委员可访问");
}

#[tokio::test]
async fn only_super_admin_can_change_others_gender() {
    let (app, _dir) = test_app().await;
    let sub = login(&app, "sub01").await; // level 1 课代表
    let super_admin = login(&app, "elec01").await;

    // 课代表改别人的性别 → 403
    let (status, body, _) = call(
        &app,
        "POST",
        "/api/admin/set-gender",
        Some(json!({ "userId": 3, "gender": "male" })),
        Some(&sub),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "权限不足");

    // 超管可以
    let (status, _, _) = call(
        &app,
        "POST",
        "/api/admin/set-gender",
        Some(json!({ "userId": 3, "gender": "male" })),
        Some(&super_admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 确实写进去了
    let (_, list, _) = call(&app, "GET", "/api/admin/users", None, Some(&super_admin)).await;
    let target = list["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "stu01")
        .unwrap();
    assert_eq!(target["gender"], "male");
}

#[tokio::test]
async fn setup_done_is_true_once_the_user_set_a_password() {
    let (app, _dir) = test_app().await;
    let admin = login(&app, "elec01").await;

    // stu01 造出来时 first_login=0 → 已完成
    let (_, list, _) = call(&app, "GET", "/api/admin/users", None, Some(&admin)).await;
    let users = list["users"].as_array().unwrap().clone();
    let stu = users.iter().find(|u| u["username"] == "stu01").unwrap();
    assert_eq!(stu["setup_done"], true);
}

#[tokio::test]
async fn change_password_marks_initial_setup_as_done() {
    let (app, _dir) = test_app().await;
    let admin = login(&app, "elec01").await;

    // 先把 stu01 摆成"还没完成初始设置"的状态
    let (_, list, _) = call(&app, "GET", "/api/admin/users", None, Some(&admin)).await;
    let stu_id = list["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "stu01")
        .unwrap()["id"]
        .as_i64()
        .unwrap();

    // 用超管重置把账号打回"待首次设置"
    let (status, reset, _) = call(
        &app,
        "POST",
        "/api/admin/reset-user",
        Some(json!({ "userId": stu_id })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let new_pwd = reset["newPassword"].as_str().unwrap().to_string();

    let (_, list, _) = call(&app, "GET", "/api/admin/users", None, Some(&admin)).await;
    let stu = list["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "stu01")
        .unwrap();
    assert_eq!(stu["setup_done"], false, "刚重置的账号应该显示待首次设置");

    // 他自己改了密码 → 不该再显示"待首次设置"
    let token = login_with(&app, "stu01", &new_pwd).await;
    let (status, _, _) = call(
        &app,
        "POST",
        "/api/change-password",
        Some(json!({ "oldPassword": new_pwd, "newPassword": "newpass123" })),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (_, list, _) = call(&app, "GET", "/api/admin/users", None, Some(&admin)).await;
    let stu = list["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "stu01")
        .unwrap();
    assert_eq!(
        stu["setup_done"], true,
        "自己设过密码就不该再提示待首次设置"
    );
}

#[tokio::test]
async fn admin_panel_is_super_admin_only() {
    let (app, _dir) = test_app().await;
    let student = login(&app, "stu01").await;
    let sub = login(&app, "sub01").await; // level 1 课代表
    let head = login(&app, "head01").await; // level 2 班主任
    let elec = login(&app, "elec01").await; // level 2 电教委员

    // 普通用户与管理员都拿不到用户列表
    for (who, token) in [("普通用户", &student), ("管理员", &sub)] {
        let (status, body, _) = call(&app, "GET", "/api/admin/users", None, Some(token)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who} 不该进后台管理");
        assert_eq!(body["error"], "权限不足");
    }

    // 超管可以
    for (who, token) in [("班主任", &head), ("电教委员", &elec)] {
        let (status, _, _) = call(&app, "GET", "/api/admin/users", None, Some(token)).await;
        assert_eq!(status, StatusCode::OK, "{who} 应该能进后台管理");
    }
}

#[tokio::test]
async fn super_admin_can_reset_every_account_including_peers_and_self() {
    let (app, _dir) = test_app().await;
    let student = login(&app, "stu01").await;
    let sub = login(&app, "sub01").await;
    let elec = login(&app, "elec01").await;

    for token in [&student, &sub] {
        let (status, _, _) = call(
            &app,
            "POST",
            "/api/admin/reset-user",
            Some(json!({ "userId": 3 })),
            Some(token),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    for user_id in [2, 3, 4] {
        let (status, body, _) = call(
            &app,
            "POST",
            "/api/admin/reset-user",
            Some(json!({ "userId": user_id })),
            Some(&elec),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "重置账号 {user_id} 不应被等级拒绝");
        assert!(body["newPassword"].as_str().is_some());
    }

    let (_, list, _) = call(&app, "GET", "/api/admin/users", None, Some(&elec)).await;
    for username in ["head01", "stu01", "sub01"] {
        let user = list["users"]
            .as_array()
            .unwrap()
            .iter()
            .find(|u| u["username"] == username)
            .unwrap();
        assert_eq!(user["setup_done"], false);
        assert_eq!(user["roleLevel"], Value::Null);
    }

    let (status, body, _) = call(
        &app,
        "POST",
        "/api/admin/reset-user",
        Some(json!({ "userId": 1 })),
        Some(&elec),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "超管应能重置自己");
    let new_password = body["newPassword"].as_str().unwrap();
    let (status, _, _) = call(&app, "GET", "/api/admin/users", None, Some(&elec)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "重置自己后旧会话应失效");
    let _new_token = login_with(&app, "elec01", new_password).await;
}

#[tokio::test]
async fn peer_super_admins_are_protected_from_delete_and_role_changes() {
    let (app, _dir) = test_app().await;
    let elec = login(&app, "elec01").await;

    let (status, _, _) = call(&app, "DELETE", "/api/admin/users/2", None, Some(&elec)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = call(
        &app,
        "POST",
        "/api/admin/set-role",
        Some(json!({ "userId": 2, "position": "班长", "position2": "" })),
        Some(&elec),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _, _) = call(
        &app,
        "POST",
        "/api/admin/set-role",
        Some(json!({ "userId": 3, "position": "班长", "position2": "" })),
        Some(&elec),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = call(&app, "DELETE", "/api/admin/users/3", None, Some(&elec)).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn client_download_config_is_elec_admin_only() {
    let (app, _dir) = test_app().await;
    let head = login(&app, "head01").await;
    let elec = login(&app, "elec01").await;
    let payload = json!({
        "version": "9.9.9",
        "date": "2026-11-25",
        "installerUrl": "https://example.com/setup.exe",
        "portableUrl": "https://example.com/portable.zip"
    });

    let (status, body, _) = call(&app, "GET", "/api/client-download", None, Some(&head)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["canEdit"], false);
    let (status, _, _) = call(
        &app,
        "PUT",
        "/api/client-download",
        Some(payload.clone()),
        Some(&head),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, body, _) = call(&app, "GET", "/api/client-download", None, Some(&elec)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["canEdit"], true);
    let (status, _, _) = call(
        &app,
        "PUT",
        "/api/client-download",
        Some(payload),
        Some(&elec),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn deleting_user_also_removes_dino_score() {
    let (app, _dir) = test_app().await;
    let elec = login(&app, "elec01").await;
    let student = login(&app, "stu01").await;
    let (status, _, _) = call(
        &app,
        "POST",
        "/api/dino/score",
        Some(json!({ "score": 88 })),
        Some(&student),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = call(&app, "DELETE", "/api/admin/users/3", None, Some(&elec)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body, _) = call(
        &app,
        "GET",
        "/api/dino/leaderboard",
        None,
        Some(&elec),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["rows"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn dino_total_accumulates_every_run() {
    let (app, _dir) = test_app_with_dino_scores(vec![json!({
        "user_id": 3,
        "score": 100,
        "updated_at": "2026-01-01T00:00:00Z"
    })])
    .await;
    let student = login(&app, "stu01").await;

    // 首次读取：用现有最佳成绩初始化基数。
    let (status, body, _) = call(
        &app,
        "GET",
        "/api/dino/leaderboard",
        None,
        Some(&student),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["totalScore"], 100);

    // 一局 30 分：没有刷新最佳，但也要计入班级总分。
    let (status, body, _) = call(
        &app,
        "POST",
        "/api/dino/score",
        Some(json!({ "score": 30 })),
        Some(&student),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["totalScore"], 130);
    assert_eq!(body["best"], 100);
    assert_eq!(body["improved"], false);

    // 一局 120 分：刷新最佳，总分继续累加。
    let (status, body, _) = call(
        &app,
        "POST",
        "/api/dino/score",
        Some(json!({ "score": 120 })),
        Some(&student),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["totalScore"], 250);
    assert_eq!(body["best"], 120);
}

#[tokio::test]
async fn operation_logs_are_elec_admin_only() {
    let (app, _dir) = test_app().await;
    let sub = login(&app, "sub01").await;
    let head = login(&app, "head01").await;
    let elec = login(&app, "elec01").await;

    // 电教委员：正常返回
    let (status, body, _) = call(&app, "GET", "/api/admin/logs", None, Some(&elec)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["logs"].is_array());

    // 班主任（超管但非电教委员）：503 维护中（与旧版一致）
    let (status, body, _) = call(&app, "GET", "/api/admin/logs", None, Some(&head)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"], "日志功能维护中，请稍后再试");
    assert_eq!(body["maintenance"], true);

    // 管理员：403
    let (status, _, _) = call(&app, "GET", "/api/admin/logs", None, Some(&sub)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn logout_clears_session() {
    let (app, _dir) = test_app().await;
    let token = login(&app, "elec01").await;
    let (status, _, _) = call(&app, "POST", "/api/logout", None, Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    // 登出后会话失效
    let (status, _, _) = call(&app, "GET", "/api/admin/users", None, Some(&token)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn security_headers_are_present() {
    let (app, _dir) = test_app().await;
    let req = Request::builder()
        .method("GET")
        .uri("/api/meta")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(
        resp.headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        resp.headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("SAMEORIGIN")
    );
}

#[tokio::test]
async fn long_homework_due_patch_takes_effect_immediately_and_preserves_state() {
    let (app, _dir) = test_app().await;
    let admin = login(&app, "elec01").await;
    let student = login(&app, "stu01").await;
    let today = memo_core::time::today_ymd();
    let due = memo_core::domain::shift_days(&today, 2);
    let new_due = memo_core::domain::shift_days(&today, 3);

    let (status, created, _) = call(
        &app,
        "POST",
        "/api/long-homeworks",
        Some(json!({ "subject": "数学", "content": "完成研究报告", "due": due })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = created["longHomework"]["id"].as_i64().unwrap();
    let original = created["longHomework"].clone();

    // 改截止日期不能换 id，也不能清掉学生已经勾选的完成状态。
    let (status, _, _) = call(
        &app,
        "POST",
        "/api/homework-done",
        Some(json!({ "date": today, "longId": id.to_string(), "done": true })),
        Some(&student),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, patched, _) = call(
        &app,
        "PATCH",
        &format!("/api/long-homeworks/{id}"),
        Some(json!({ "due": new_due })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "截止日期应立即更新");
    assert_eq!(patched["longHomework"]["id"], json!(id));
    assert_eq!(patched["longHomework"]["due"], json!(new_due));

    // 下一次 GET 就是新日期；其余字段原样保留，列表没有新建/删除留下的重复项。
    let (status, listed, _) = call(&app, "GET", "/api/long-homeworks", None, Some(&student)).await;
    assert_eq!(status, StatusCode::OK);
    let list = listed["longHomeworks"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    let mut expected = original.clone();
    expected["due"] = json!(new_due);
    assert_eq!(&list[0], &expected);
    let (status, done, _) = call(
        &app,
        "GET",
        &format!("/api/homework-done?date={today}"),
        None,
        Some(&student),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(done["long"][id.to_string()], json!(1));

    // 内容也可单独修改，不能把上一次的截止日期覆盖掉。
    let (status, _, _) = call(
        &app,
        "PATCH",
        &format!("/api/long-homeworks/{id}"),
        Some(json!({ "content": "更新后的研究报告" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, listed, _) = call(&app, "GET", "/api/long-homeworks", None, Some(&student)).await;
    assert_eq!(listed["longHomeworks"][0]["content"], "更新后的研究报告");
    assert_eq!(listed["longHomeworks"][0]["due"], json!(new_due));

    // 原有 DELETE 契约保持可用。
    let (status, _, _) = call(
        &app,
        "DELETE",
        &format!("/api/long-homeworks/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, listed, _) = call(&app, "GET", "/api/long-homeworks", None, Some(&student)).await;
    assert!(listed["longHomeworks"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn long_homework_patch_validates_permission_and_fields() {
    let (app, _dir) = test_app().await;
    let admin = login(&app, "elec01").await;
    let student = login(&app, "stu01").await;
    let due = memo_core::domain::shift_days(&memo_core::time::today_ymd(), 2);
    let (_, created, _) = call(
        &app,
        "POST",
        "/api/long-homeworks",
        Some(json!({ "subject": "数学", "content": "完成研究报告", "due": due })),
        Some(&admin),
    )
    .await;
    let id = created["longHomework"]["id"].as_i64().unwrap();
    let path = format!("/api/long-homeworks/{id}");

    let (status, _, _) = call(
        &app,
        "PATCH",
        &path,
        Some(json!({ "due": "2099-01-01" })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = call(
        &app,
        "PATCH",
        &path,
        Some(json!({ "due": "2099-01-01" })),
        Some(&student),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    for body in [
        json!({}),
        json!({ "due": "not-a-date" }),
        json!({ "subject": "不存在的学科" }),
        json!({ "content": "   " }),
    ] {
        let (status, _, _) = call(&app, "PATCH", &path, Some(body), Some(&admin)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let (status, body, _) = call(
        &app,
        "PATCH",
        &format!("/api/long-homeworks/{}", i64::MAX),
        Some(json!({ "due": "2099-01-01" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], "长作业不存在");

    let (_, listed, _) = call(&app, "GET", "/api/long-homeworks", None, Some(&admin)).await;
    assert_eq!(listed["longHomeworks"].as_array().unwrap().len(), 1);
    assert_eq!(listed["longHomeworks"][0]["due"], json!(due));
    assert_eq!(listed["longHomeworks"][0]["content"], "完成研究报告");
}

#[tokio::test]
async fn long_homework_done_survives_next_day_and_can_be_unchecked() {
    let (app, _dir) = test_app().await;
    let token = login(&app, "stu01").await;

    let (status, body, _) = call(
        &app,
        "POST",
        "/api/homework-done",
        Some(json!({ "date": "2026-11-15", "longId": "42", "done": true })),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["long"]["42"], json!(1));

    // 第二天（换设备也一样）：长作业完成态必须仍然返回
    let (status, body, _) = call(
        &app,
        "GET",
        "/api/homework-done?date=2026-11-16",
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["long"]["42"], json!(1));

    // 取消完成必须清掉所有日期里的旧值，不能隔天又“复活”
    let (status, _, _) = call(
        &app,
        "POST",
        "/api/homework-done",
        Some(json!({ "date": "2026-11-16", "longId": "42", "done": false })),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body, _) = call(
        &app,
        "GET",
        "/api/homework-done?date=2026-11-15",
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["long"].get("42").is_none());
}

#[tokio::test]
async fn daily_subjects_stay_scoped_to_their_date() {
    let (app, _dir) = test_app().await;
    let token = login(&app, "stu01").await;

    let (status, _, _) = call(
        &app,
        "POST",
        "/api/homework-done",
        Some(json!({ "date": "2026-11-15", "subject": "数学", "done": true, "items": [0, 1] })),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (_, same_day, _) = call(
        &app,
        "GET",
        "/api/homework-done?date=2026-11-15",
        None,
        Some(&token),
    )
    .await;
    assert!(same_day["subjects"].get("数学").is_some());

    let (_, next_day, _) = call(
        &app,
        "GET",
        "/api/homework-done?date=2026-11-16",
        None,
        Some(&token),
    )
    .await;
    assert!(
        next_day["subjects"].get("数学").is_none(),
        "每日作业不能跨天泄漏"
    );
}

#[tokio::test]
async fn memo_endpoint_covers_all_subjects() {
    let (app, _dir) = test_app().await;
    let token = login(&app, "stu01").await;
    let (status, body, _) = call(&app, "GET", "/api/memo", None, Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    let memos = body["memos"].as_object().unwrap();
    assert_eq!(memos.len(), 12);
    assert!(memos.contains_key("语文"));
    assert!(memos.contains_key("心理"));
    assert!(body["date"].is_string());
    assert!(body["term"]["configured"].is_boolean());
}

#[tokio::test]
async fn dino_endpoints_require_login() {
    let (app, _dir) = test_app().await;
    for (method, path, body) in [
        ("GET", "/api/dino/leaderboard", None),
        ("POST", "/api/dino/score", Some(json!({ "score": 10 }))),
    ] {
        let (status, response, _) = call(&app, method, path, body, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(response["needLogin"], json!(true));
    }
}

#[tokio::test]
async fn dino_score_accepts_integer_and_uses_session_identity() {
    let (app, _dir) = test_app().await;
    let token = login(&app, "stu01").await;

    let (status, body, _) = call(&app, "GET", "/api/dino/leaderboard", None, Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["rows"], json!([]));
    assert_eq!(body["myBest"], json!(0));
    assert_eq!(body["myRank"], Value::Null);

    let (status, body, _) = call(
        &app,
        "POST",
        "/api/dino/score",
        Some(json!({ "score": 123, "userId": 1, "user_id": 2 })),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["best"], json!(123));
    assert_eq!(body["rank"], json!(1));
    assert_eq!(body["improved"], json!(true));

    let (status, body, _) = call(&app, "GET", "/api/dino/leaderboard", None, Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], json!(3));
    assert_eq!(rows[0]["name"], "同学");
    assert_eq!(rows[0]["username"], "stu01");
    assert_eq!(rows[0]["score"], json!(123));
    assert!(rows[0]["updatedAt"].as_str().is_some());
    assert_eq!(body["myBest"], json!(123));
    assert_eq!(body["myRank"], json!(1));
}

#[tokio::test]
async fn dino_lower_or_equal_score_does_not_overwrite_best() {
    let (app, _dir) = test_app().await;
    let token = login(&app, "stu01").await;
    let (status, body, _) = call(
        &app,
        "POST",
        "/api/dino/score",
        Some(json!({ "score": 200 })),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["improved"], json!(true));

    let (_, before, _) = call(&app, "GET", "/api/dino/leaderboard", None, Some(&token)).await;
    let updated_at = before["rows"][0]["updatedAt"].clone();

    for score in [199, 200] {
        let (status, body, _) = call(
            &app,
            "POST",
            "/api/dino/score",
            Some(json!({ "score": score })),
            Some(&token),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["best"], json!(200));
        assert_eq!(body["rank"], json!(1));
        assert_eq!(body["improved"], json!(false));
    }

    let (_, after, _) = call(&app, "GET", "/api/dino/leaderboard", None, Some(&token)).await;
    assert_eq!(after["rows"][0]["score"], json!(200));
    assert_eq!(after["rows"][0]["updatedAt"], updated_at);
}

#[tokio::test]
async fn dino_score_rejects_invalid_values() {
    let (app, _dir) = test_app().await;
    let token = login(&app, "stu01").await;
    for body in [
        json!({ "score": -1 }),
        json!({ "score": 1.5 }),
        json!({ "score": "12" }),
        json!({ "score": 1_000_001 }),
        json!({ "score": null }),
        json!({}),
    ] {
        let (status, response, _) = call(
            &app,
            "POST",
            "/api/dino/score",
            Some(body.clone()),
            Some(&token),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "请求体 {body} 应被拒绝");
        assert!(response["error"].is_string());
    }

    let (status, body, _) = call(&app, "GET", "/api/dino/leaderboard", None, Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["rows"], json!([]));
}

#[tokio::test]
async fn dino_leaderboard_sorts_all_tie_breakers_and_reports_my_rank() {
    let scores = vec![
        json!({ "user_id": 4, "score": 100, "updated_at": "2026-01-01T00:00:03.000Z" }),
        json!({ "user_id": 2, "score": 300, "updated_at": "2026-01-01T00:00:02.000Z" }),
        json!({ "user_id": 1, "score": 300, "updated_at": "2026-01-01T00:00:02.000Z" }),
        json!({ "user_id": 3, "score": 300, "updated_at": "2026-01-01T00:00:01.000Z" }),
    ];
    let (app, _dir) = test_app_with_dino_scores(scores).await;
    let token = login(&app, "head01").await;
    let (status, body, _) = call(&app, "GET", "/api/dino/leaderboard", None, Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    let rows = body["rows"].as_array().unwrap();
    let ids: Vec<i64> = rows.iter().map(|row| row["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, vec![3, 1, 2, 4]);
    let ranks: Vec<i64> = rows
        .iter()
        .map(|row| row["rank"].as_i64().unwrap())
        .collect();
    assert_eq!(ranks, vec![1, 2, 3, 4]);
    assert_eq!(rows[0]["name"], "同学");
    assert_eq!(rows[3]["name"], "语文课代表");
    assert_eq!(body["myBest"], json!(300));
    assert_eq!(body["myRank"], json!(3));
}

// ---------------------------------------------------------------- revision 游标 + 乐观锁 + ETag

#[tokio::test]
async fn memo_save_with_matching_rev_succeeds_and_bumps_rev() {
    let (app, _dir) = test_app().await;
    let admin = login(&app, "elec01").await;
    let date = memo_core::time::today_ymd();
    let path = format!("/api/memo?date={date}");

    // 还没有记录 → rev 0；memos 仍是 12 科全覆盖，每科都带 rev
    let (status, body, _) = call(&app, "GET", &path, None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK);
    let memos = body["memos"].as_object().unwrap();
    assert_eq!(memos.len(), 12);
    assert_eq!(memos["数学"]["rev"], json!(0));
    let revision_before = body["revision"].as_i64().unwrap();

    // 带正确的 rev 保存 → 成功，rev 自增
    let (status, saved, _) = call(
        &app,
        "POST",
        "/api/memo",
        Some(json!({ "date": date, "subject": "数学", "content": "第一版", "rev": 0 })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["ok"], json!(true));
    assert_eq!(saved["rev"], json!(1));
    assert!(saved["revision"].as_i64().unwrap() > revision_before);

    // 拿新的 rev 再存一次 → 继续自增
    let (status, saved, _) = call(
        &app,
        "POST",
        "/api/memo",
        Some(json!({ "date": date, "subject": "数学", "content": "第二版", "rev": 1 })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["rev"], json!(2));

    let (_, body, _) = call(&app, "GET", &path, None, Some(&admin)).await;
    assert_eq!(body["memos"]["数学"]["rev"], json!(2));
    assert_eq!(body["memos"]["数学"]["content"], "第二版");
    assert_eq!(body["memos"]["语文"]["rev"], json!(0));
}

#[tokio::test]
async fn memo_save_with_stale_rev_returns_409_and_keeps_data() {
    let (app, _dir) = test_app().await;
    let admin = login(&app, "elec01").await;
    let date = memo_core::time::today_ymd();
    let path = format!("/api/memo?date={date}");

    let (status, _, _) = call(
        &app,
        "POST",
        "/api/memo",
        Some(json!({ "date": date, "subject": "数学", "content": "设备A写的", "rev": 0 })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 设备 B 还拿着旧 rev=0 → 409
    let (status, body, _) = call(
        &app,
        "POST",
        "/api/memo",
        Some(json!({ "date": date, "subject": "数学", "content": "设备B覆盖", "rev": 0 })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "其他设备已更新了这条作业，请刷新后重试");
    assert_eq!(body["conflict"], json!(true));
    assert_eq!(body["rev"], json!(1));
    assert!(body["revision"].as_i64().is_some());

    // 数据没有被覆盖
    let (_, body, _) = call(&app, "GET", &path, None, Some(&admin)).await;
    assert_eq!(body["memos"]["数学"]["content"], "设备A写的");
    assert_eq!(body["memos"]["数学"]["rev"], json!(1));
}

#[tokio::test]
async fn memo_save_without_rev_still_works() {
    let (app, _dir) = test_app().await;
    let admin = login(&app, "elec01").await;
    let date = memo_core::time::today_ymd();

    // 旧客户端不带 rev → 不校验，照常保存并回一个 rev
    let (status, saved, _) = call(
        &app,
        "POST",
        "/api/memo",
        Some(json!({ "date": date, "subject": "语文", "content": "旧客户端" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["ok"], json!(true));
    assert_eq!(saved["rev"], json!(1));

    let (status, saved, _) = call(
        &app,
        "POST",
        "/api/memo",
        Some(json!({ "date": date, "subject": "语文", "content": "旧客户端再存一次" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["rev"], json!(2));
}

#[tokio::test]
async fn sync_endpoint_reports_growing_revision() {
    let (app, _dir) = test_app().await;
    let admin = login(&app, "elec01").await;

    let (status, body, _) = call(&app, "GET", "/api/sync", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK);
    let before = body["revision"].as_i64().unwrap();

    let (status, _, _) = call(
        &app,
        "POST",
        "/api/memo",
        Some(json!({
            "date": memo_core::time::today_ymd(),
            "subject": "数学",
            "content": "写一条"
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body, _) = call(&app, "GET", "/api/sync", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["revision"].as_i64().unwrap() > before);

    // 未登录不能读
    let (status, body, _) = call(&app, "GET", "/api/sync", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["needLogin"], json!(true));
}

#[tokio::test]
async fn memo_get_answers_304_for_matching_etag() {
    let (app, _dir) = test_app().await;
    let token = login(&app, "stu01").await;
    let date = memo_core::time::today_ymd();
    let path = format!("/api/memo?date={date}");

    let (status, headers, body) = call_raw(&app, &path, Some(&token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body.is_empty());
    let etag = headers
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("响应应带 ETag")
        .to_string();
    assert!(etag.starts_with("W/\""), "应是弱 ETag：{etag}");

    // 命中 → 304 + 空 body，安全响应头仍在
    let (status, headers, body) = call_raw(&app, &path, Some(&token), Some(&etag.clone())).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert!(body.is_empty(), "304 不该有 body");
    assert_eq!(
        headers.get("etag").and_then(|v| v.to_str().ok()),
        Some(etag.as_str())
    );
    assert_eq!(
        headers
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );

    // 写一次之后 ETag 必须变
    let (status, _, _) = call(
        &app,
        "POST",
        "/api/memo",
        Some(json!({ "date": date, "subject": "数学", "content": "变了" })),
        Some(&login(&app, "elec01").await),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, headers, _) = call_raw(&app, &path, Some(&token), Some(&etag)).await;
    assert_eq!(status, StatusCode::OK, "内容变了就不该再回 304");
    assert_ne!(
        headers.get("etag").and_then(|v| v.to_str().ok()),
        Some(etag.as_str())
    );
}

#[tokio::test]
async fn timetable_save_rejects_stale_rev() {
    let (app, _dir) = test_app().await;
    let admin = login(&app, "elec01").await;
    let table = json!({ "1": [["08:00", "08:45", "数学", "lesson"]] });

    let (status, body, _) = call(&app, "GET", "/api/timetable", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["rev"], json!(0));

    // 带正确的 rev 保存
    let (status, saved, _) = call(
        &app,
        "PUT",
        "/api/timetable",
        Some(json!({ "timetable": table, "rev": 0 })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["ok"], json!(true));
    assert_eq!(saved["rev"], json!(1));

    // 旧 rev 再存 → 409
    let (status, body, _) = call(
        &app,
        "PUT",
        "/api/timetable",
        Some(json!({ "timetable": table, "rev": 0 })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "其他设备已更新了课表，请刷新后重试");
    assert_eq!(body["conflict"], json!(true));
    assert_eq!(body["rev"], json!(1));
    assert!(body["revision"].as_i64().is_some());

    // 不带 rev（旧客户端）照常保存
    let (status, saved, _) = call(
        &app,
        "PUT",
        "/api/timetable",
        Some(json!({ "timetable": table })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["rev"], json!(2));
}

/// 渐进重哈希：老散列（cost 10）登录成功后应被升级到目标 cost，且密码仍能验过
#[tokio::test]
async fn login_upgrades_legacy_bcrypt_hash() {
    let (app, _dir, state) = test_app_with_state().await;

    // 登录前：库里是 cost 10 的老散列
    let before = {
        let db = state.store.read();
        db.users
            .iter()
            .find(|u| u.username == "elec01")
            .expect("应有 elec01 这个账号")
            .password_hash
            .clone()
    };
    assert!(
        before.starts_with("$2b$10$"),
        "登录前应是 cost 10 的老散列：{before}"
    );

    // 登录成功
    let (status, body, cookie) = call(
        &app,
        "POST",
        "/api/login",
        Some(json!({ "username": "elec01", "password": "test1234" })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], json!(true));
    assert!(cookie.unwrap().contains("HttpOnly"));

    // 登录后：散列已被重算覆盖到目标 cost，且仍能验出原密码
    let after = {
        let db = state.store.read();
        db.users
            .iter()
            .find(|u| u.username == "elec01")
            .expect("应有 elec01 这个账号")
            .password_hash
            .clone()
    };
    assert_ne!(before, after, "散列应被重算覆盖");
    assert!(
        after.starts_with("$2b$12$"),
        "登录后应升级到目标 cost 12：{after}"
    );
    assert!(
        memo_core::auth::verify_pwd("test1234", &after),
        "升级后的散列必须仍能验出原密码"
    );
    assert!(!memo_core::auth::verify_pwd("wrong", &after));

    // 再登录一次：这次用的是升级后的散列，依然要能登录成功
    let (status, body, _) = call(
        &app,
        "POST",
        "/api/login",
        Some(json!({ "username": "elec01", "password": "test1234" })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], json!(true));
}

/// JSON 请求体超过 12MB → 必须回 **413**，不能降级成 400
///
/// 与上传路由的 413 语义保持一致（上传路由见 `misc::multipart_error`）。
#[tokio::test]
async fn oversized_json_body_returns_413() {
    let (app, _dir) = test_app().await;
    // 12MB 上限 + 1 字节；body 是**合法 JSON**，确保走的是"超限"而不是"格式错误"
    let payload = format!(
        r#"{{"username":"elec01","password":"{}"}}"#,
        "x".repeat(12 * 1024 * 1024)
    );
    let req = Request::builder()
        .method("POST")
        .uri("/api/login")
        .header("content-type", "application/json")
        .body(Body::from(payload))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::PAYLOAD_TOO_LARGE,
        "超限的 JSON body 应回 413"
    );
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let msg = value["error"].as_str().unwrap_or_default();
    assert!(msg.contains("过大"), "错误文案应说明是超限：{value}");
}


#[tokio::test]
async fn local_download_links_survive_editing_and_resolve_to_the_actual_file() {
    let (app, dir) = test_app().await;
    let elec = login(&app, "elec01").await;
    let downloads = dir.path().join("public/downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    std::fs::write(downloads.join("ClassMemo-Setup-1.0.0.exe"), b"abc").unwrap();
    let payload = json!({
        "version": "1.0.0",
        "installerUrl": "/downloads/ClassMemo-Setup-1.0.0.exe",
        "portableUrl": "/downloads/ClassMemo-Desktop-1.0.0-portable.zip"
    });
    let (status, body, _) =
        call(&app, "PUT", "/api/client-download", Some(payload), Some(&elec)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["info"]["installerSha256"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(body["info"]["portableSha256"], "");
    let (status, _, _) = call(
        &app,
        "PUT",
        "/api/client-download",
        Some(json!({ "installerUrl": "/other/file.exe" })),
        Some(&elec),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn default_memo_change_and_clear_notify_connected_users() {
    let (app, _dir, state) = test_app_with_state().await;
    let elec = login(&app, "elec01").await;
    let (_, mut events) = state.ws.register(Some(3));
    for body in [json!({"date": "2026-11-15"}), json!({"date": null})] {
        let (status, _, _) = call(&app, "PUT", "/api/override", Some(body), Some(&elec)).await;
        assert_eq!(status, StatusCode::OK);
        let msg: Value = serde_json::from_str(&events.try_recv().unwrap()).unwrap();
        assert_eq!(msg["type"], "memo-override");
    }
}

#[tokio::test]
async fn finance_lists_only_installed_donation_codes() {
    let (app, dir) = test_app().await;
    let student = login(&app, "stu01").await;
    let (_, body, _) = call(&app, "GET", "/api/finance", None, Some(&student)).await;
    assert_eq!(body["donationCodes"], json!([]));
    let qr = dir.path().join("public/qr");
    std::fs::create_dir_all(&qr).unwrap();
    std::fs::write(qr.join("wechat.png"), b"fixture").unwrap();
    let (_, body, _) = call(&app, "GET", "/api/finance", None, Some(&student)).await;
    assert_eq!(body["donationCodes"], json!(["wechat.png"]));
}
