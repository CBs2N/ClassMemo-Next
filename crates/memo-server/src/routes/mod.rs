//! 路由总装。
//!
//! 按业务域拆成模块，每个模块只管自己那几条路由。
//! 所有路由的公共部分（鉴权 extractor、错误、helpers）在上层。

pub mod activity;
pub mod admin;
pub mod ai;
pub mod announcement;
pub mod auth;
pub mod dino;
pub mod fund;
pub mod memo;
pub mod message;
pub mod misc;
pub mod social;
pub mod timetable;
pub mod vote;
pub mod wall;

pub mod helpers;

use axum::routing::{delete, get, post, put};
use axum::Router;

/// 组装全部路由
///
/// 返回的 Router 还带着 `SharedState`，由上层在所有中间件套好之后
/// 统一 `.with_state(state)` 收尾。
pub fn router(_state: crate::state::SharedState) -> Router<crate::state::SharedState> {
    Router::new()
        // ---- 旧客户端的更新检查（非 /api/ 前缀，必须在静态资源之前）----
        .route("/downloads/latest.json", get(misc::downloads_latest_json))
        // ---- 认证与会话 ----
        .route("/api/login", post(auth::login))
        .route("/api/logout", post(auth::logout))
        .route("/api/me", get(auth::me))
        .route("/api/complete-setup", post(auth::complete_setup))
        .route("/api/positions", get(auth::positions_route))
        .route("/api/meta", get(auth::meta))
        .route("/api/change-password", post(auth::change_password))
        .route("/api/profile", put(auth::update_profile))
        // ---- 备忘录与作业 ----
        .route("/api/today", get(memo::today))
        .route("/api/sync", get(memo::sync))
        .route("/api/memo", get(memo::get_memo).post(memo::save_memo))
        .route("/api/memo-dates", get(memo::memo_dates))
        .route("/api/memo-history", get(memo::history))
        .route("/api/memo-history/restore", post(memo::restore_history))
        .route(
            "/api/homework-done",
            get(memo::homework_done).post(memo::set_homework_done),
        )
        .route(
            "/api/long-homeworks",
            get(memo::long_homeworks).post(memo::add_long_homework),
        )
        .route(
            "/api/long-homeworks/{id}",
            delete(memo::delete_long_homework).patch(memo::update_long_homework),
        )
        .route("/api/stats", get(memo::stats))
        .route("/api/greeting", get(memo::greeting))
        .route(
            "/api/override",
            get(memo::get_override).put(memo::set_override),
        )
        // ---- Dino 游戏 ----
        .route("/api/dino/leaderboard", get(dino::leaderboard))
        .route("/api/dino/score", post(dino::submit_score))
        // ---- 公告 ----
        .route(
            "/api/announcements",
            get(announcement::list).post(announcement::create),
        )
        .route("/api/announcements/seen", post(announcement::mark_seen))
        .route("/api/announcements/{id}", delete(announcement::remove))
        .route(
            "/api/announcements/{id}/attachments",
            post(announcement::upload_attachment),
        )
        .route(
            "/api/announcements/{id}/attachments/{attId}",
            get(announcement::download_attachment).delete(announcement::delete_attachment),
        )
        // ---- 课程表与换课 ----
        .route(
            "/api/timetable",
            get(timetable::get_timetable).put(timetable::save_timetable),
        )
        .route("/api/timetable/swaps", post(timetable::add_swap))
        .route("/api/timetable/swaps/{id}", delete(timetable::delete_swap))
        .route(
            "/api/duty",
            get(timetable::get_duty).put(timetable::set_duty),
        )
        .route("/api/duty-jobs", put(timetable::set_duty_jobs))
        .route(
            "/api/holidays",
            get(timetable::get_holidays).put(timetable::set_holidays),
        )
        .route("/api/holidays/presets", get(timetable::holiday_presets))
        .route("/api/holidays/preset", post(timetable::import_preset))
        .route("/api/holidays/sync", post(timetable::sync_holidays))
        // ---- 留言墙 ----
        .route("/api/wall", get(wall::list).post(wall::create))
        .route("/api/wall/{id}", get(wall::detail).delete(wall::remove))
        .route("/api/wall/{id}/replies", post(wall::reply))
        .route(
            "/api/wall/{id}/replies/{replyId}",
            delete(wall::delete_reply),
        )
        // ---- 悄悄话 ----
        .route("/api/messages/contacts", get(message::contacts))
        .route("/api/messages", get(message::list).post(message::send))
        .route("/api/messages/unread", get(message::unread))
        .route("/api/messages/thread/{thread}", get(message::thread))
        .route(
            "/api/messages/thread/{thread}",
            post(message::send_to_thread),
        )
        .route(
            "/api/messages/thread/{thread}/reveal",
            post(message::reveal),
        )
        .route(
            "/api/messages/thread/{thread}",
            delete(message::delete_thread),
        )
        .route("/api/messages/export", get(message::export))
        .route("/api/messages/import", post(message::import))
        .route("/api/messages/block", post(message::block))
        .route("/api/messages/{id}/report", post(message::report))
        .route("/api/messages/{id}", delete(message::admin_delete))
        // ---- 投票 ----
        .route("/api/votes", get(vote::list).post(vote::create))
        .route("/api/votes/{id}/ballot", post(vote::ballot))
        .route("/api/votes/{id}", delete(vote::remove))
        // ---- 班费与收支 ----
        .route(
            "/api/finance",
            get(fund::list_finance).post(fund::add_finance),
        )
        .route("/api/finance/{id}", delete(fund::delete_finance))
        .route("/api/funds", get(fund::list_funds).post(fund::add_fund))
        .route("/api/funds/{id}", delete(fund::delete_fund))
        .route("/api/funds/{id}/attachments", post(fund::upload_attachment))
        .route(
            "/api/funds/{id}/attachments/{attId}",
            get(fund::download_attachment).delete(fund::delete_attachment),
        )
        // ---- 活动接龙 ----
        .route(
            "/api/activities",
            get(activity::list).post(activity::create),
        )
        .route("/api/activities/{id}/join", post(activity::join))
        .route("/api/activities/{id}/leave", post(activity::leave))
        .route("/api/activities/{id}/kick", post(activity::kick))
        .route("/api/activities/{id}/close", post(activity::close))
        .route("/api/activities/{id}", delete(activity::remove))
        // ---- 好友与资料 ----
        .route(
            "/api/friends",
            get(social::friends).post(social::add_friend),
        )
        .route("/api/friends/{userId}", delete(social::remove_friend))
        .route("/api/users/search", get(social::search_users))
        .route("/api/users/{id}/profile", get(social::user_profile))
        .route("/api/birthday", get(social::birthday))
        .route(
            "/api/birthday/wish",
            post(social::wish).delete(social::unwish),
        )
        .route("/api/me/gender", put(social::set_gender))
        .route("/api/me/birthday", put(social::set_birthday))
        .route("/api/me/signature", put(social::set_signature))
        .route("/api/me/profile", put(social::set_profile))
        .route("/api/me/avatar", post(social::upload_avatar))
        .route("/api/avatar/{id}", get(social::get_avatar))
        // ---- 后台 ----
        .route("/api/admin/users", get(admin::users))
        .route("/api/admin/reset-user", post(admin::reset_user))
        .route("/api/admin/create-user", post(admin::create_user))
        .route("/api/admin/set-role", post(admin::set_role))
        .route("/api/admin/set-perms", post(admin::set_perms))
        .route("/api/admin/positions", get(admin::positions))
        .route("/api/admin/set-gender", post(admin::set_gender))
        .route("/api/admin/set-anon-code", post(admin::set_anon_code))
        .route("/api/admin/logs", get(admin::logs))
        .route("/api/admin/raw-logs", get(admin::raw_logs))
        .route("/api/admin/ai-stats", get(admin::ai_stats))
        .route("/api/admin/users/{id}", delete(admin::delete_user))
        .route("/api/admin/dm-reports", get(admin::dm_reports))
        .route(
            "/api/admin/dm-reports/{id}/done",
            post(admin::handle_dm_report),
        )
        .route(
            "/api/admin/syslog",
            get(admin::syslog).put(admin::set_syslog),
        )
        .route(
            "/api/position-limits",
            get(admin::position_limits).put(admin::set_position_limits),
        )
        // ---- AI ----
        .route("/api/ai/status", get(ai::status))
        .route("/api/ai/chat", post(ai::chat))
        .route("/api/ai-chat", get(ai::get_config).put(ai::set_config))
        .route("/api/ai/test", post(ai::test))
        .route("/api/ai/context-preview", get(ai::context_preview))
        .route("/api/admin/astrbot-sessions", get(ai::astrbot_sessions))
        .route("/api/admin/astrbot-sessions/clean", post(ai::astrbot_clean))
        // ---- 其它 ----
        .route(
            "/api/countdown",
            get(misc::get_countdown).put(misc::set_countdown),
        )
        .route("/api/term", get(misc::get_term).put(misc::set_term))
        .route(
            "/api/home-layout",
            get(misc::get_home_layout).put(misc::set_home_layout),
        )
        .route("/api/weather", get(misc::weather))
        .route(
            "/api/weather/settings",
            get(misc::weather_settings).put(misc::set_weather_settings),
        )
        .route(
            "/api/client-download",
            get(misc::get_client_download).put(misc::set_client_download),
        )
        .route("/api/client-endpoint", get(misc::client_endpoint))
        .route("/api/push", get(misc::get_push).put(misc::set_push))
        .route("/api/push/test", post(misc::test_push))
        .route("/api/backups", get(misc::backups))
        .route("/api/backups/run", post(misc::run_backup))
        .route("/api/attachments", post(misc::upload_attachment))
        .route(
            "/api/attachments/{date}/{subject}/{id}",
            get(misc::download_attachment)
                .patch(misc::update_attachment)
                .delete(misc::delete_attachment),
        )
}
