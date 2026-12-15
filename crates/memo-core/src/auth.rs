//! 认证：密码散列、会话令牌、权限判定。

use crate::model::{PublicUser, User};
use crate::positions;

/// bcrypt cost 因子。**不能改** —— 改了老账号全部无法登录。
const BCRYPT_COST: u32 = 10;

/// 生成随机密码：8 位，去掉易混淆字符（0/O/o/1/l/I）
const PW_CHARS: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// 生成一个随机密码
pub fn gen_password(len: usize) -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    (0..len)
        .map(|_| PW_CHARS[rng.gen_range(0..PW_CHARS.len())] as char)
        .collect()
}

/// 未知账号登录时的"等价耗时"哈希。
///
/// 用 `Lazy` 只生成一次（首次未知账号登录时，在 spawn_blocking 里执行），
/// 之后每次校验都只是 `bcrypt::verify`，与真实账号的耗时一致。
static DUMMY_HASH: once_cell::sync::Lazy<String> =
    once_cell::sync::Lazy::new(|| bcrypt::hash("classmemo-timing-dummy", BCRYPT_COST).unwrap_or_default());

/// 密码散列（bcrypt cost 10）
pub fn hash_pwd(pwd: &str) -> Result<String, bcrypt::BcryptError> {
    bcrypt::hash(pwd, BCRYPT_COST)
}

/// 校验密码
///
/// `hash` 为空时改用 `DUMMY_HASH`：保证**任何一次校验都真的跑一遍 bcrypt**。
/// 否则"账号不存在 → 直接返回"会比"密码错误 → 跑 bcrypt"快 50-100ms，
/// 攻击者用响应时间就能枚举班级账号（账号格式是拼音+学号，本来就半可枚举）。
pub fn verify_pwd(pwd: &str, hash: &str) -> bool {
    let target = if hash.is_empty() {
        DUMMY_HASH.as_str()
    } else {
        hash
    };
    bcrypt::verify(pwd, target).unwrap_or(false)
}

/// 未知账号专用：跑一次与真实校验同量级的 bcrypt（结果恒为 false）
pub fn verify_pwd_dummy(pwd: &str) -> bool {
    let _ = bcrypt::verify(pwd, DUMMY_HASH.as_str());
    false
}

/// 生成会话令牌：32 字节随机 → 64 位小写 hex
pub fn gen_token() -> String {
    use rand::RngCore;
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

// ---------------------------------------------------------------- 权限

/// 用户拥有的专项权限点（职位带来的 + 单独授予的，取并集后过白名单去重）
pub fn user_perms(user: &User) -> Vec<String> {
    let mut out = positions::perms_of_positions(user.position.as_deref(), user.position2.as_deref());
    for p in user.extra_perms() {
        if !out.iter().any(|x| *x == p) {
            out.push(p);
        }
    }
    out
}

/// 是否拥有指定职位（主职位或第二职位）
pub fn has_position(user: &User, position: &str) -> bool {
    user.positions().iter().any(|p| *p == position)
}

/// 用户的有效等级（落库时已算好，这里直接读）
pub fn user_level(user: &User) -> i64 {
    user.role_level.unwrap_or(0)
}

/// 是否满足最低等级要求
pub fn has_level(user: &User, min: i64) -> bool {
    user_level(user) >= min
}

/// 是否满足"等级达标 **或** 有专项权限点"
pub fn has_perm(user: &User, perm: &str, min_level: i64) -> bool {
    has_level(user, min_level) || user_perms(user).iter().any(|p| p == perm)
}

/// 对外的用户对象
pub fn public_user(user: &User) -> PublicUser {
    user.public(user_perms(user))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time;

    #[test]
    fn password_round_trip() {
        let h = hash_pwd("test1234").unwrap();
        assert!(h.starts_with("$2"));
        assert!(verify_pwd("test1234", &h));
        assert!(!verify_pwd("wrong", &h));
    }

    #[test]
    fn token_is_64_hex() {
        let t = gen_token();
        assert_eq!(t.len(), 64);
        assert!(t.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn generated_password_avoids_confusables() {
        let p = gen_password(8);
        assert_eq!(p.chars().count(), 8);
        assert!(!p.contains('0') && !p.contains('O') && !p.contains('o'));
        assert!(!p.contains('1') && !p.contains('l') && !p.contains('I'));
    }

    #[test]
    fn session_expiry_uses_iso_utc() {
        let iso = time::iso_utc_from_ms(time::now_ms());
        assert!(iso.ends_with('Z'));
        assert!(time::ms_from_iso(&iso).is_some());
    }

    #[test]
    fn extra_perms_merge_with_position_perms_and_drop_unknown() {
        // 用 JSON 构造，避免每次给 User 加字段都要改测试
        let mut u: User = serde_json::from_value(serde_json::json!({
            "id": 1,
            "username": "stu01",
            "display_name": "",
            "role_level": 0,
            "position": "劳动委员",
            "first_login": 0
        }))
        .expect("最小用户 JSON 应能反序列化");
        // 职位自带 duty；单独授予 manage_schedule + 一个不存在的 root（应被丢弃）
        u.set_extra_perms(&[
            "manage_schedule".to_string(),
            "root".to_string(),
            "duty".to_string(),
        ]);
        let perms = user_perms(&u);
        assert!(perms.iter().any(|p| p == "duty"));
        assert!(perms.iter().any(|p| p == "manage_schedule"));
        assert!(!perms.iter().any(|p| p == "root"));
        assert_eq!(perms.iter().filter(|p| *p == "duty").count(), 1);
        assert!(has_perm(&u, "manage_schedule", 1));
        assert!(!has_perm(&u, "manage_notices", 1));
    }
}
