//! 认证：密码散列、会话令牌、权限判定。

use crate::model::{PublicUser, User};
use crate::positions;
use argon2::password_hash::{
    rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
};
use argon2::{Algorithm, Argon2, Params, Version};

/// 旧版 bcrypt cost 因子。仅用于校验历史散列与测试造老数据，新密码已改用 Argon2id。
const BCRYPT_COST: u32 = 10;

/// 历史目标 bcrypt cost（保留常量供兼容旧测试/代码引用；新密码不再使用 bcrypt）。
pub const BCRYPT_COST_NEXT: u32 = 12;

/// Argon2id 目标参数（OWASP 推荐档：19 MiB 内存、2 轮、1 并行度）。
/// 新密码与登录后的渐进重哈希都使用这套参数；老 bcrypt 散列校验通过后透明升级。
pub const ARGON2_MEM_KIB: u32 = 19 * 1024;
pub const ARGON2_ITERS: u32 = 2;
pub const ARGON2_LANES: u32 = 1;

/// 构造 Argon2id 实例（固定目标参数）。
pub fn argon2id() -> Argon2<'static> {
    let params = Params::new(ARGON2_MEM_KIB, ARGON2_ITERS, ARGON2_LANES, None)
        .expect("argon2 参数固定合法");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// 从 bcrypt 散列里解析出 cost；解析不出来返回 `None`。
///
/// bcrypt 散列格式：`$2b$12$<22 字符盐><31 字符散列>`，
/// cost 是 `$` 分段后的第 3 段。
pub fn bcrypt_cost_of(hash: &str) -> Option<u32> {
    let mut seg = hash.split('$');
    seg.next()?;
    let version = seg.next()?;
    if !version.starts_with('2') {
        return None;
    }
    let cost: u32 = seg.next()?.parse().ok()?;
    if !(4..=31).contains(&cost) {
        return None;
    }
    Some(cost)
}

/// 是否是 Argon2 PHC 字符串（含 argon2i/argon2d/argon2id）
fn is_argon2_hash(hash: &str) -> bool {
    hash.starts_with("$argon2")
}

/// 是否是 Argon2id 且参数不低于当前目标档位
pub fn is_argon2id_target(hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    if parsed.algorithm.as_str() != "argon2id" {
        return false;
    }
    let get = |key: &str| -> Option<u32> {
        parsed
            .params
            .get(key)
            .and_then(|v| v.decimal().ok())
    };
    match (get("m"), get("t"), get("p")) {
        (Some(m), Some(t), Some(p)) => {
            m >= ARGON2_MEM_KIB && t >= ARGON2_ITERS && p >= ARGON2_LANES
        }
        _ => false,
    }
}

/// 散列是否需要升级重算。
///
/// * 任何合法的旧 bcrypt 散列（cost 10/12/...）→ `true`，登录成功后升级为 Argon2id；
/// * Argon2id 但参数低于当前目标 → `true`；
/// * 已达标的 Argon2id → `false`；
/// * 解析失败 → `false`：宁可漏一次升级，也不能把坏散列判成"要重算"。
pub fn needs_rehash(hash: &str) -> bool {
    if is_argon2_hash(hash) {
        return !is_argon2id_target(hash);
    }
    bcrypt_cost_of(hash).is_some()
}

/// 按指定 bcrypt cost 生成历史格式散列（测试 / 兼容旧数据用）。
pub fn hash_pwd_with_cost(pwd: &str, cost: u32) -> Result<String, bcrypt::BcryptError> {
    bcrypt::hash(pwd, cost)
}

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

/// 未知账号登录时的"等价耗时"哈希（旧 bcrypt cost 10）。
static DUMMY_HASH: once_cell::sync::Lazy<String> =
    once_cell::sync::Lazy::new(|| bcrypt::hash("classmemo-timing-dummy", BCRYPT_COST).unwrap_or_default());

/// 目标强度散列（Argon2id），新密码统一使用。
pub fn hash_pwd(pwd: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    argon2id()
        .hash_password(pwd.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("argon2 散列失败：{e}"))
}

/// 校验密码：自动识别 Argon2id 与旧 bcrypt 散列。
///
/// `hash` 为空时改用 `DUMMY_HASH`：保证任何一次校验都真的跑一遍散列，
/// 避免用响应时间枚举账号。
pub fn verify_pwd(pwd: &str, hash: &str) -> bool {
    if is_argon2_hash(hash) {
        let Ok(parsed) = PasswordHash::new(hash) else {
            return false;
        };
        return argon2id().verify_password(pwd.as_bytes(), &parsed).is_ok();
    }
    let target = if hash.is_empty() {
        DUMMY_HASH.as_str()
    } else {
        hash
    };
    bcrypt::verify(pwd, target).unwrap_or(false)
}

/// 未知账号专用：跑一次与真实校验同量级的旧 bcrypt（结果恒为 false）
pub fn verify_pwd_dummy(pwd: &str) -> bool {
    let _ = bcrypt::verify(pwd, DUMMY_HASH.as_str());
    false
}

/// 目标强度（Argon2id）的等价耗时散列。
///
/// 渐进升级期间，库里同时存在旧 bcrypt 散列与新 Argon2id 散列。
/// 为了让「未知账号」「已知账号密码错」「已知账号密码对」三条路径的
/// 开销一致（避免用响应时间枚举账号），登录路径固定做**两次**校验/散列：
/// 一次 Argon2id + 一次旧 bcrypt。
///
/// | 场景 | 第一次 | 第二次 | 总代价 |
/// | --- | --- | --- | --- |
/// | 未知账号 | dummy@argon2id | dummy@bcrypt | t_a + t_b |
/// | 已知·错密码·旧 bcrypt | verify@bcrypt | dummy@argon2id | t_b + t_a |
/// | 已知·错密码·Argon2id | verify@argon2id | dummy@bcrypt | t_a + t_b |
/// | 已知·对密码·旧 bcrypt | verify@bcrypt | 重哈希@argon2id | t_b + t_a |
/// | 已知·对密码·Argon2id | verify@argon2id | dummy@bcrypt | t_a + t_b |
static DUMMY_HASH_NEXT: once_cell::sync::Lazy<String> =
    once_cell::sync::Lazy::new(|| hash_pwd("classmemo-timing-dummy-next").unwrap_or_default());

/// 未知账号专用：跑一次**目标强度**的 Argon2id 校验（结果恒为 false）
pub fn verify_pwd_dummy_next(pwd: &str) -> bool {
    if let Ok(parsed) = PasswordHash::new(DUMMY_HASH_NEXT.as_str()) {
        let _ = argon2id().verify_password(pwd.as_bytes(), &parsed);
    }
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
        assert!(h.starts_with("$argon2id$"), "新散列应为 Argon2id：{h}");
        assert!(verify_pwd("test1234", &h));
        assert!(!verify_pwd("wrong", &h));
    }

    /// 老 bcrypt 散列必须仍能校验通过，并被判定为需要升级。
    #[test]
    fn legacy_bcrypt_still_verifies_and_needs_rehash() {
        for cost in [10, BCRYPT_COST_NEXT] {
            let h = hash_pwd_with_cost("test1234", cost).unwrap();
            assert!(h.starts_with("$2b$"), "老散列应为 bcrypt：{h}");
            assert!(verify_pwd("test1234", &h), "cost {cost} 的老密码必须仍可登录");
            assert!(!verify_pwd("wrong", &h));
            assert!(needs_rehash(&h), "bcrypt 散列应触发升级到 Argon2id");
        }
    }

    /// 目标强度的 Argon2id 散列：不再重算，且 hash→verify 往返成立。
    #[test]
    fn needs_rehash_accepts_target_argon2id() {
        let h = hash_pwd("test1234").unwrap();
        assert!(is_argon2id_target(&h));
        assert!(!needs_rehash(&h), "已达目标强度，不应再重算");
        assert!(verify_pwd("test1234", &h));
        assert!(!verify_pwd("wrong-pwd", &h));
    }

    /// 非法散列一律判"不用重算"，避免在登录路径上做无谓开销。
    #[test]
    fn needs_rehash_rejects_invalid_hash() {
        assert!(!needs_rehash(""));
        assert!(!needs_rehash("not-a-hash"));
        assert!(!needs_rehash("$2b$abc$xxxxxxxxxxxxxxxxxxxxxxx"));
        assert!(!needs_rehash("$2b$99$xxxxxxxxxxxxxxxxxxxxxxx"));
        assert!(!needs_rehash("$2b$02$xxxxxxxxxxxxxxxxxxxxxxx"));
        assert!(!needs_rehash("$1$xxxxxxxxxxxxxxxxxxxxxxx"));
        assert!(!needs_rehash("$2b$"));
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
