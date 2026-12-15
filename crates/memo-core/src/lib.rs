//! 班级门户领域层。
//!
//! 这里放**与 HTTP 无关**的东西：数据模型、存储、鉴权、加密、消毒、业务规则。
//! 上层（`memo-server` 的 axum 路由、将来的 Tauri command handler）
//! 只做"参数 → 领域调用 → 响应"的胶水，因此同一套逻辑能同时服务网页和桌面端。

pub mod auth;
pub mod config;
pub mod crypto;
pub mod domain;
pub mod maintenance;
pub mod model;
pub mod pinyin;
pub mod positions;
pub mod sanitize;
pub mod store;
pub mod sys;
pub mod time;

pub use model::{Db, PublicUser, User};
pub use store::{Store, StoreError};
