//! 数据模型 —— 与磁盘上的 `store.json` 字段名逐一对齐。
//!
//! 设计原则：
//! * **字段名必须与旧版一致**。旧数据里 snake_case 与 camelCase 混用
//!   （`display_name` 与 `anonCode` 并存），serde 的 `rename` 负责对齐。
//! * 所有结构体都带一个 `extra` 兜底字段，未知键原样保留 ——
//!   以后往 `store.json` 里加字段不会把老数据读崩、写丢。
//! * 可选字段用 `Option<T>` + `skip_serializing_if`：
//!   旧版的"没有这个键"和"这个键是 null"在本项目里语义相同。

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// 兜住模型未声明的字段，保证读写往返不丢数据。
pub type Extra = Map<String, Value>;

// ---------------------------------------------------------------- 用户

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    #[serde(default)]
    pub student_id: String,
    #[serde(default)]
    pub password_hash: String,
    /// 0 普通 / 1 管理员 / 2 超管；未选职位时为 null
    #[serde(default)]
    pub role_level: Option<i64>,
    #[serde(default)]
    pub position: Option<String>,
    #[serde(default)]
    pub position2: Option<String>,
    /// 1 = 尚未完成初始设置，0 = 已完成
    #[serde(default)]
    pub first_login: i64,
    #[serde(default)]
    pub created_at: String,
    /// 密码最后修改时刻（ISO 8601）。合并冲突时用它判断谁的散列更新。
    #[serde(default, rename = "pwdAt", skip_serializing_if = "Option::is_none")]
    pub pwd_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_login_at: Option<String>,
    #[serde(
        default,
        rename = "lastSeenAt",
        skip_serializing_if = "Option::is_none"
    )]
    pub last_seen_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
    /// 仅 `MM-DD`，无年份
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub birthday: Option<String>,
    #[serde(default, rename = "anonCode", skip_serializing_if = "Option::is_none")]
    pub anon_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    #[serde(
        default,
        rename = "nicknameWall",
        skip_serializing_if = "Option::is_none"
    )]
    pub nickname_wall: Option<bool>,
    #[serde(
        default,
        rename = "nicknameDM",
        skip_serializing_if = "Option::is_none"
    )]
    pub nickname_dm: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// 头像版本号（上传时间戳）。文件在 `<上传目录>/avatars/{id}.{ext}`；
    /// 时间戳只用来拼 URL 的 `?v=` 破缓存，不参与文件命名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(
        default,
        rename = "showSignature",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_signature: Option<bool>,
    #[serde(
        default,
        rename = "showBirthday",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_birthday: Option<bool>,
    #[serde(default, rename = "annSeen", skip_serializing_if = "Option::is_none")]
    pub ann_seen: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friends: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<Vec<i64>>,
    #[serde(
        default,
        rename = "anonCodeHistory",
        skip_serializing_if = "Option::is_none"
    )]
    pub anon_code_history: Option<Vec<AnonCodeEntry>>,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnonCodeEntry {
    pub code: String,
    #[serde(default)]
    pub until: String,
}

impl User {
    /// 对外的用户对象（`pubUser`）。字段名是前端的硬约定，不能改。
    pub fn public(&self, perms: Vec<String>) -> PublicUser {
        PublicUser {
            id: self.id,
            username: self.username.clone(),
            display_name: self.display_name.clone(),
            student_id: self.student_id.clone(),
            role_level: self.role_level.unwrap_or(0),
            position: self.position.clone().unwrap_or_default(),
            position2: self.position2.clone().unwrap_or_default(),
            first_login: self.first_login != 0,
            gender: self.gender.clone().unwrap_or_default(),
            nickname: self.nickname.clone().unwrap_or_default(),
            nickname_wall: self.nickname_wall.unwrap_or(false),
            nickname_dm: self.nickname_dm.unwrap_or(false),
            birthday: self.birthday.clone().unwrap_or_default(),
            signature: self.signature.clone().unwrap_or_default(),
            // 头像地址直接给前端用：没头像时为空串（前端回退成首字头像）
            avatar: match self.avatar.as_deref().filter(|s| !s.is_empty()) {
                Some(v) => format!("/api/avatar/{}?v={}", self.id, v),
                None => String::new(),
            },
            // 签名默认可见（写了就是给人看的）；生日默认不可见（属隐私）
            show_signature: self.show_signature.unwrap_or(true),
            show_birthday: self.show_birthday.unwrap_or(false),
            anon_code: self.anon_code.clone().unwrap_or_default(),
            perms,
        }
    }

    /// 是否完成初始设置
    pub fn is_setup_done(&self) -> bool {
        self.first_login == 0
    }

    /// 职位列表（主职位 + 第二职位，去重）
    pub fn positions(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        if let Some(p) = self.position.as_deref().filter(|s| !s.is_empty()) {
            out.push(p);
        }
        if let Some(p2) = self.position2.as_deref().filter(|s| !s.is_empty()) {
            if Some(p2) != self.position.as_deref() {
                out.push(p2);
            }
        }
        out
    }

    /// 单独授予的权限点（与职位无关，存在 `extra.perms`）。
    /// 读取时一律过白名单：历史数据里混入的未知权限点不会生效。
    pub fn extra_perms(&self) -> Vec<String> {
        let raw = self
            .extra
            .get("perms")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        crate::positions::normalize_perms(&raw)
    }

    /// 覆盖式写入单独授予的权限点（调用方负责白名单，已在 normalize 里做）
    pub fn set_extra_perms(&mut self, perms: &[String]) {
        let clean = crate::positions::normalize_perms(perms);
        self.extra.insert(
            "perms".to_string(),
            serde_json::Value::Array(clean.into_iter().map(serde_json::Value::String).collect()),
        );
    }
}

/// 对外的用户视图（前端硬约定：19 个字段，含 avatar）
///
/// 字段名是 **camelCase** —— 前端 `common.js` 直接按这些名字取值，不能改。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicUser {
    pub id: i64,
    pub username: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
    #[serde(rename = "studentId")]
    pub student_id: String,
    #[serde(rename = "roleLevel")]
    pub role_level: i64,
    pub position: String,
    pub position2: String,
    #[serde(rename = "firstLogin")]
    pub first_login: bool,
    pub gender: String,
    pub nickname: String,
    #[serde(rename = "nicknameWall")]
    pub nickname_wall: bool,
    #[serde(rename = "nicknameDM")]
    pub nickname_dm: bool,
    pub birthday: String,
    pub signature: String,
    /// 头像 URL（`/api/avatar/{id}?v={版本}`）；空串 = 没上传过头像
    pub avatar: String,
    #[serde(rename = "showSignature")]
    pub show_signature: bool,
    #[serde(rename = "showBirthday")]
    pub show_birthday: bool,
    #[serde(rename = "anonCode")]
    pub anon_code: String,
    pub perms: Vec<String>,
}

// ---------------------------------------------------------------- 会话

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    /// 32 字节随机 → 64 位小写 hex
    pub token: String,
    pub user_id: i64,
    #[serde(default)]
    pub created_at: String,
    /// ISO 8601 UTC
    #[serde(default)]
    pub expires_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 作业 / 备忘录

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Memo {
    pub id: i64,
    /// YYYY-MM-DD
    pub date: String,
    pub subject: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub last_editor: String,
    #[serde(default)]
    pub last_edit_time: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<Attachment>>,
    /// 撤销历史（最新在前，最多 10 版）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<Vec<MemoHistory>>,
    /// 乐观锁版本号：每保存成功一次 +1（旧数据没有这个键 → 0）
    #[serde(default)]
    pub rev: i64,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoHistory {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub editor: String,
    #[serde(default)]
    pub time: String,
}

/// 附件元数据（文件本体在 `data/uploads/`）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub file: String,
    /// `image` / `doc` / `other`
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub at: String,
    /// `never` 表示不过期；否则是 `YYYY-MM-DD`
    #[serde(default, rename = "expiresAt")]
    pub expires_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 公告

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Announcement {
    pub id: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub content: String,
    /// YYYY-MM-DD 或空串
    #[serde(default, rename = "expiresAt")]
    pub expires_at: String,
    /// `urgent` / `important` / `normal`
    #[serde(default)]
    pub level: String,
    #[serde(default, rename = "createdBy")]
    pub created_by: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<Attachment>>,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 收支 / 班费

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finance {
    pub id: i64,
    #[serde(default)]
    pub date: String,
    /// `income` / `expense`
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub amount: f64,
    #[serde(default)]
    pub desc: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fund {
    pub id: i64,
    #[serde(default)]
    pub date: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub amount: f64,
    #[serde(default)]
    pub desc: String,
    #[serde(default, rename = "createdBy")]
    pub created_by: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<Attachment>>,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 投票

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Vote {
    pub id: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub ballots: Vec<Ballot>,
    #[serde(default)]
    pub anonymous: bool,
    /// YYYY-MM-DD 或空串
    #[serde(default, rename = "endsAt")]
    pub ends_at: String,
    #[serde(default, rename = "createdBy")]
    pub created_by: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ballot {
    #[serde(default, rename = "userId")]
    pub user_id: i64,
    #[serde(default)]
    pub name: String,
    /// 选项下标
    pub choice: usize,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 留言墙

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WallPost {
    pub id: i64,
    #[serde(default, rename = "userId")]
    pub user_id: i64,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub anonymous: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<Value>>,
    #[serde(default)]
    pub created_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WallReply {
    pub id: i64,
    #[serde(default, rename = "postId")]
    pub post_id: i64,
    #[serde(default, rename = "userId")]
    pub user_id: i64,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub anonymous: bool,
    #[serde(default, rename = "anonCode")]
    pub anon_code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceInfo>,
    #[serde(default)]
    pub created_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub browser: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 悄悄话

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: i64,
    #[serde(default)]
    pub from: i64,
    #[serde(default)]
    pub to: i64,
    /// 会话 id（HMAC 派生，不暴露对方 userId）
    #[serde(default)]
    pub thread: String,
    /// 明文正文（仅未启用加密的历史消息）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<Value>>,
    #[serde(
        default,
        rename = "reportReason",
        skip_serializing_if = "Option::is_none"
    )]
    pub report_reason: Option<String>,
    /// 正文密文信封（加密模式下替代 `text`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enc: Option<Envelope>,
    #[serde(default, rename = "encLinks", skip_serializing_if = "Option::is_none")]
    pub enc_links: Option<Envelope>,
    #[serde(default, rename = "encReport", skip_serializing_if = "Option::is_none")]
    pub enc_report: Option<Envelope>,
    #[serde(default)]
    pub anonymous: bool,
    #[serde(default, rename = "readAt", skip_serializing_if = "Option::is_none")]
    pub read_at: Option<String>,
    /// 毫秒时间戳
    #[serde(default)]
    pub ts: i64,
    /// 已在"我这边"删除该消息的用户 id 列表；双方都删过才物理清除
    #[serde(default, rename = "deletedBy", skip_serializing_if = "Option::is_none")]
    pub deleted_by: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported: Option<bool>,
    #[serde(
        default,
        rename = "reportedBy",
        skip_serializing_if = "Option::is_none"
    )]
    pub reported_by: Option<i64>,
    #[serde(
        default,
        rename = "reportedAt",
        skip_serializing_if = "Option::is_none"
    )]
    pub reported_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported: Option<bool>,
    #[serde(default)]
    pub created_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

/// 密文信封：AES-256-GCM
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    pub v: i64,
    /// 密钥指纹（sha256 前 8 位），与当前密钥不符时拒绝解密
    pub kid: String,
    /// base64
    pub iv: String,
    /// base64
    pub ct: String,
    /// base64
    pub tag: String,
}

// ---------------------------------------------------------------- 活动接龙

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Activity {
    pub id: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub desc: String,
    #[serde(default)]
    pub place: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub deadline: String,
    /// 0 = 不限
    #[serde(default)]
    pub capacity: i64,
    /// `any` / `male` / `female`
    #[serde(default)]
    pub gender: String,
    #[serde(default)]
    pub creator: i64,
    #[serde(default)]
    pub participants: Vec<Participant>,
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub ts: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Participant {
    #[serde(default, rename = "userId")]
    pub user_id: i64,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 作业打勾 / 生日祝福

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeworkDone {
    pub id: i64,
    #[serde(default, rename = "userId")]
    pub user_id: i64,
    #[serde(default)]
    pub date: String,
    /// `{ 学科: { done?, items? } }`
    #[serde(default)]
    pub subjects: BTreeMap<String, SubjectProgress>,
    /// `{ 长作业 id: 1 }`
    #[serde(default)]
    pub long: BTreeMap<String, i64>,
    #[serde(default, rename = "updatedAt")]
    pub updated_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubjectProgress {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<i64>>,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BirthdayWish {
    pub id: i64,
    /// **那场生日的日期**（不是发祝福的日期）
    #[serde(default)]
    pub date: String,
    #[serde(default, rename = "userId")]
    pub user_id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 操作日志

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLog {
    pub id: i64,
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 换课

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Swap {
    pub id: i64,
    pub a: SwapSlot,
    pub b: SwapSlot,
    /// `perm` 永久生效 / `temp` 仅指定周生效
    #[serde(default)]
    pub mode: String,
    /// `temp` 模式下的学期周次。旧版 `perm` 记录这里是 `null`，故不跳过空值。
    #[serde(default)]
    pub week: Option<i64>,
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub note: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SwapSlot {
    /// 星期几（1~5）
    pub day: i64,
    /// 该天第几个时段（0 起）
    pub idx: i64,
}

// ---------------------------------------------------------------- 长作业

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LongHomework {
    pub id: i64,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub due: String,
    #[serde(default, rename = "createdBy")]
    pub created_by: String,
    #[serde(default, rename = "createdAt")]
    pub created_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 主页布局

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeLayout {
    #[serde(default)]
    pub blocks: Vec<HomeBlock>,
    #[serde(default, rename = "updatedAt")]
    pub updated_at: String,
    #[serde(default, rename = "updatedBy")]
    pub updated_by: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeBlock {
    #[serde(default)]
    pub id: String,
    /// `builtin` / `text` / `link`
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<String>,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 假期

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Holiday {
    /// YYYY-MM-DD
    pub date: String,
    #[serde(default)]
    pub name: String,
    /// `off` 放假 / `work` 调休上课
    #[serde(default, rename = "type")]
    pub kind: String,
    /// 调休补课是星期几（1~5），仅 `work` 有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekday: Option<i64>,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 值日

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DutyTable {
    #[serde(default)]
    pub odd: BTreeMap<String, DutyDay>,
    #[serde(default)]
    pub even: BTreeMap<String, DutyDay>,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DutyDay {
    #[serde(default)]
    pub jobs: Vec<DutyJob>,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DutyJob {
    /// 任务名
    #[serde(default, rename = "t")]
    pub title: String,
    /// 负责人
    #[serde(default, rename = "w")]
    pub worker: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 倒计时

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CountdownConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub items: Vec<CountdownItem>,
    #[serde(flatten, default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CountdownItem {
    #[serde(default)]
    pub label: String,
    /// YYYY-MM-DD
    #[serde(default)]
    pub date: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 设置

/// 全局设置。已知键强类型化，未知键进 `extra` 保留。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(
        default,
        rename = "academicYear",
        skip_serializing_if = "Option::is_none"
    )]
    pub academic_year: Option<String>,
    #[serde(default, rename = "termStart", skip_serializing_if = "Option::is_none")]
    pub term_start: Option<String>,
    #[serde(default, rename = "termEnd", skip_serializing_if = "Option::is_none")]
    pub term_end: Option<String>,
    #[serde(
        default,
        rename = "overrideOn",
        skip_serializing_if = "Option::is_none"
    )]
    pub override_on: Option<String>,
    #[serde(
        default,
        rename = "overrideFrom",
        skip_serializing_if = "Option::is_none"
    )]
    pub override_from: Option<String>,
    #[serde(
        default,
        rename = "overrideTo",
        skip_serializing_if = "Option::is_none"
    )]
    pub override_to: Option<String>,
    #[serde(
        default,
        rename = "overrideMemoDate",
        skip_serializing_if = "Option::is_none"
    )]
    pub override_memo_date: Option<String>,
    #[serde(
        default,
        rename = "homeLayout",
        skip_serializing_if = "Option::is_none"
    )]
    pub home_layout: Option<HomeLayout>,
    #[serde(
        default,
        rename = "clientDownload",
        skip_serializing_if = "Option::is_none"
    )]
    pub client_download: Option<Value>,
    #[serde(
        default,
        rename = "clientEndpoint",
        skip_serializing_if = "Option::is_none"
    )]
    pub client_endpoint: Option<String>,
    #[serde(
        default,
        rename = "positionLimits",
        skip_serializing_if = "Option::is_none"
    )]
    pub position_limits: Option<BTreeMap<String, i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countdowns: Option<Value>,
    #[serde(
        default,
        rename = "longHomeworks",
        skip_serializing_if = "Option::is_none"
    )]
    pub long_homeworks: Option<Vec<LongHomework>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holidays: Option<Vec<Holiday>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swaps: Option<Vec<Swap>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timetable: Option<Value>,
    /// 课表乐观锁版本号：`PUT /api/timetable` 每成功一次 +1（旧数据没有这个键 → 0）
    #[serde(default, rename = "timetableRev")]
    pub timetable_rev: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duty: Option<DutyTable>,
    #[serde(default, rename = "dutyJobs", skip_serializing_if = "Option::is_none")]
    pub duty_jobs: Option<Vec<String>>,
    #[serde(default, rename = "aiChat", skip_serializing_if = "Option::is_none")]
    pub ai_chat: Option<Value>,
    #[serde(default, rename = "aiStats", skip_serializing_if = "Option::is_none")]
    pub ai_stats: Option<Value>,
    #[serde(default, rename = "aiUsage", skip_serializing_if = "Option::is_none")]
    pub ai_usage: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push: Option<Value>,
    #[serde(
        default,
        rename = "syslogPath",
        skip_serializing_if = "Option::is_none"
    )]
    pub syslog_path: Option<String>,
    #[serde(flatten, default)]
    pub extra: Extra,
}

impl Settings {
    /// 读字符串型设置（trim 后，空串视作未设置）
    pub fn str_of(&self, key: &str) -> Option<&str> {
        let v = match key {
            "academicYear" => self.academic_year.as_deref(),
            "termStart" => self.term_start.as_deref(),
            "termEnd" => self.term_end.as_deref(),
            "overrideOn" => self.override_on.as_deref(),
            "overrideFrom" => self.override_from.as_deref(),
            "overrideTo" => self.override_to.as_deref(),
            "overrideMemoDate" => self.override_memo_date.as_deref(),
            "clientEndpoint" => self.client_endpoint.as_deref(),
            "syslogPath" => self.syslog_path.as_deref(),
            _ => None,
        };
        v.map(str::trim).filter(|s| !s.is_empty())
    }

    /// 写字符串型设置（空串视为清除）
    pub fn set_str(&mut self, key: &str, value: Option<String>) {
        let v = value
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        match key {
            "academicYear" => self.academic_year = v,
            "termStart" => self.term_start = v,
            "termEnd" => self.term_end = v,
            "overrideOn" => self.override_on = v,
            "overrideFrom" => self.override_from = v,
            "overrideTo" => self.override_to = v,
            "overrideMemoDate" => self.override_memo_date = v,
            "clientEndpoint" => self.client_endpoint = v,
            "syslogPath" => self.syslog_path = v,
            _ => {
                self.extra
                    .insert(key.to_string(), Value::String(v.unwrap_or_default()));
            }
        }
    }
}

// ---------------------------------------------------------------- Dino 排行榜

/// 一名用户在 Dino 游戏中的最佳成绩。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DinoScore {
    #[serde(default)]
    pub user_id: i64,
    #[serde(default)]
    pub score: i64,
    /// UTC ISO 8601；固定宽度格式可直接按字符串升序排列。
    #[serde(default)]
    pub updated_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

/// 班级 Dino 累计总分：每一局提交都累加（不只看最佳成绩）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DinoStats {
    /// 历史所有对局得分之和
    #[serde(default)]
    pub total_score: i64,
    /// 是否已经用现有最佳成绩初始化过基数
    #[serde(default)]
    pub initialized: bool,
    #[serde(default)]
    pub updated_at: String,
    #[serde(flatten, default)]
    pub extra: Extra,
}

// ---------------------------------------------------------------- 顶层库

/// `store.json` 的顶层结构。
///
/// 字段顺序 = 磁盘上的实测顺序（`serde_json` 的 `preserve_order` 保证输出顺序稳定）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Db {
    #[serde(default)]
    pub users: Vec<User>,
    #[serde(default)]
    pub memos: Vec<Memo>,
    #[serde(default, rename = "audit_log")]
    pub audit_log: Vec<AuditLog>,
    #[serde(default)]
    pub sessions: Vec<Session>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub seq: BTreeMap<String, i64>,
    #[serde(default)]
    pub announcements: Vec<Announcement>,
    #[serde(default)]
    pub finances: Vec<Finance>,
    #[serde(default)]
    pub votes: Vec<Vote>,
    #[serde(default)]
    pub wall: Vec<WallPost>,
    #[serde(default)]
    pub funds: Vec<Fund>,
    #[serde(default)]
    pub messages: Vec<Message>,
    #[serde(default)]
    pub activities: Vec<Activity>,
    #[serde(default, rename = "homeworkDone")]
    pub homework_done: Vec<HomeworkDone>,
    #[serde(default, rename = "wallReplies")]
    pub wall_replies: Vec<WallReply>,
    #[serde(default, rename = "birthdayWishes")]
    pub birthday_wishes: Vec<BirthdayWish>,
    #[serde(default, rename = "dinoScores")]
    pub dino_scores: Vec<DinoScore>,
    /// 班级累计总分（每局都累加）
    #[serde(default, rename = "dino_stats")]
    pub dino_stats: DinoStats,
    /// 全局游标：每个写事务成功提交后 +1（旧数据没有这个键 → 0）
    #[serde(default)]
    pub revision: i64,
    /// 未声明的顶层键（保留原样）
    #[serde(flatten, default)]
    pub extra: Extra,
}

impl Db {
    /// 自增 id（缺失键视为 0）
    pub fn next_id(&mut self, key: &str) -> i64 {
        let counter = self.seq.get(key).copied().unwrap_or(0);
        let next = counter + 1;
        self.seq.insert(key.to_string(), next);
        next
    }

    /// 当前自增值（不消耗）
    pub fn peek_id(&self, key: &str) -> i64 {
        self.seq.get(key).copied().unwrap_or(0)
    }
}
