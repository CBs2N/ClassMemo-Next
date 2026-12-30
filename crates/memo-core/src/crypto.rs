//! 悄悄话静态加密（AES-256-GCM，v2 起每条消息用 HKDF-SHA256 派生独立子密钥）。
//!
//! 升级说明（v3.6.38）：
//! * v1 旧密文仍可正常解密（主密钥直接 AES-256-GCM），不会让历史悄悄话失效；
//! * v2 新密文：随机 16 字节盐 + HKDF-SHA256 派生每条消息独立的 256 位子密钥，
//!   再走 AES-256-GCM（256 位密钥已是 AES 标准最高等级，不存在 AES-512）。
//!
//! 不是端到端加密：服务器持钥可解密，换设备照样能读历史。
//! 保护的是"数据文件或它的备份泄露"这一档。
//!
//! 密钥来源优先级：`DM_ENC_KEY` 环境变量（64 位 hex）→ `DM_ENC_KEY_FILE`
//! 指向的文件 → 默认文件 `<数据目录>/dm-enc.key`（不存在就现场生成一把，权限 0600）。
//! **拿不到密钥就报错，绝不悄悄退化成明文。**

use aes_gcm::aead::{Aead, KeyInit, Payload};
use hmac::{Hmac, Mac};
use sha2::Sha256 as HmacSha256Hash;
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use zeroize::{Zeroize, Zeroizing};

use crate::model::Envelope;

/// 旧版信封版本（主密钥直接加密，仍需支持解密）
pub const ENVELOPE_VERSION_V1: i64 = 1;
/// 当前信封版本（每条消息 HKDF 派生独立子密钥 + AES-256-GCM）
pub const ENVELOPE_VERSION: i64 = 2;
/// GCM 推荐 96 位 nonce
const IV_BYTES: usize = 12;
/// GCM 认证标签长度
const TAG_BYTES: usize = 16;
/// v2 每条消息独立盐长度
const SALT_BYTES: usize = 16;
/// HKDF 派生信息（绑定用途，避免与其它场景密钥混用）
const V2_INFO: &[u8] = b"classmemo-dm-v2";

pub const ENV_KEY: &str = "DM_ENC_KEY";
pub const ENV_KEY_FILE: &str = "DM_ENC_KEY_FILE";

/// 加密错误
#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("私聊加密密钥格式不对：需要 64 位十六进制（32 字节）")]
    BadKeyFormat,
    #[error("读取私聊加密密钥文件失败（{path}）：{source}")]
    ReadKey {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("生成默认私聊加密密钥失败：{0}")]
    WriteKey(#[source] std::io::Error),
    #[error("不是有效的密文信封")]
    NotEnvelope,
    #[error("密文使用的密钥与当前服务器不一致（kid 不匹配）")]
    KeyMismatch,
    #[error("密文解密失败（数据可能已损坏，或密钥不对）")]
    DecryptFailed,
    #[error("私聊加密未启用：缺少 {0} 或 {1}")]
    NotEnabled(&'static str, &'static str),
}

/// 已加载的密钥
///
/// 密钥材料在 `Drop` 时清零：进程退出 / 状态被丢弃后，内存里不再留一份明文密钥。
/// 正在使用中的 `DmKey`（放在 `AppState` 里）不受影响 —— 只有它真正被丢弃时才擦。

pub struct DmKey {
    key: [u8; 32],
    /// 密钥指纹：sha256(key) 前 8 位十六进制
    pub key_id: String,
    /// 密钥来源（路径或环境变量名），仅用于日志
    pub source: String,
}

impl Drop for DmKey {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

impl DmKey {
    /// 从 64 位 hex 构造
    pub fn from_hex(hex: &str, source: impl Into<String>) -> Result<Self, CryptoError> {
        let hex = hex.trim();
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(CryptoError::BadKeyFormat);
        }
        // 解码出来的原始密钥只是过渡态：离开作用域即擦
        let raw = Zeroizing::new(hex::decode(hex).map_err(|_| CryptoError::BadKeyFormat)?);
        let mut key = [0u8; 32];
        key.copy_from_slice(&raw);
        let key_id = hex::encode(Sha256::digest(&key))[..8].to_string();
        Ok(DmKey {
            key,
            key_id,
            source: source.into(),
        })
    }

    /// 随机生成一把新密钥
    pub fn generate() -> Self {
        let mut key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key);
        let key_id = hex::encode(Sha256::digest(&key))[..8].to_string();
        DmKey {
            key,
            key_id,
            source: "generated".into(),
        }
    }

    /// 绑定消息身份：密文被搬到别的消息上就解不开。
    ///
    /// **注意**：这里用 `|` 直接拼 part，part 内部若含 `|` 就会出现
    /// `["a|b","c"]` 与 `["a","b|c"]` 拼成同一个 AAD（恒等映射）。
    /// 现在**故意不改**：AAD 会进 GCM 的实际计算，改了的话历史私聊密文
    /// 全部解不开。调用方保证 part 只含数字 / hex / 常量（会话 id、用户 id、
    /// key id、`dm` 之类的字面量），不含 `|`。
    pub fn aad(parts: &[&str]) -> String {
        parts.iter().copied().collect::<Vec<_>>().join("|")
    }

    /// 用 HKDF-SHA256 从主密钥派生一条消息的 256 位子密钥。
    fn derive_v2_key(&self, salt: &[u8]) -> Zeroizing<[u8; 32]> {
        type HmacSha256 = Hmac<HmacSha256Hash>;
        // HKDF-Extract(salt, master_key) → PRK
        let mut extract = <HmacSha256 as Mac>::new_from_slice(salt).expect("HMAC 接受任意长度密钥");
        extract.update(&self.key);
        let prk = extract.finalize().into_bytes();
        // HKDF-Expand(PRK, info || 0x01) → 32 字节 OKM（SHA-256 输出正好 32 字节）
        let mut expand = <HmacSha256 as Mac>::new_from_slice(&prk).expect("HMAC 接受任意长度密钥");
        expand.update(V2_INFO);
        expand.update(&[1u8]);
        let okm = expand.finalize().into_bytes();
        let mut out = Zeroizing::new([0u8; 32]);
        out.copy_from_slice(&okm);
        out
    }

    /// 加密一段文本（总是产出 v2 信封：随机盐 + HKDF 子密钥 + AES-256-GCM）
    pub fn encrypt(&self, plain: &str, aad: &str) -> Result<Envelope, CryptoError> {
        let mut salt = [0u8; SALT_BYTES];
        rand::thread_rng().fill_bytes(&mut salt);
        let subkey = self.derive_v2_key(&salt);
        let cipher = Aes256Gcm::new_from_slice(&*subkey).expect("key length fixed at 32");
        let mut iv = [0u8; IV_BYTES];
        rand::thread_rng().fill_bytes(&mut iv);
        let nonce = Nonce::from_slice(&iv);
        let payload = Payload {
            msg: plain.as_bytes(),
            aad: aad.as_bytes(),
        };
        let combined = cipher
            .encrypt(nonce, payload)
            .map_err(|_| CryptoError::DecryptFailed)?;
        // GCM 输出是 `密文 || 标签`，拆开分别存（旧版 Node 版也是分开存的）
        if combined.len() < TAG_BYTES {
            return Err(CryptoError::DecryptFailed);
        }
        let (ct, tag) = combined.split_at(combined.len() - TAG_BYTES);
        Ok(Envelope {
            v: ENVELOPE_VERSION,
            kid: self.key_id.clone(),
            salt: Some(B64.encode(salt)),
            iv: B64.encode(iv),
            ct: B64.encode(ct),
            tag: B64.encode(tag),
        })
    }

    /// 解密。失败一律报错 —— 调用方不许用明文兜底。
    ///
    /// 同时支持 v1（旧主密钥直连）与 v2（HKDF 子密钥），保证升级后历史密文可读。
    pub fn decrypt(&self, env: &Envelope, aad: &str) -> Result<String, CryptoError> {
        if env.v != ENVELOPE_VERSION_V1 && env.v != ENVELOPE_VERSION {
            return Err(CryptoError::NotEnvelope);
        }
        if env.kid != self.key_id {
            return Err(CryptoError::KeyMismatch);
        }
        let iv = B64
            .decode(env.iv.as_bytes())
            .map_err(|_| CryptoError::NotEnvelope)?;
        let ct = B64
            .decode(env.ct.as_bytes())
            .map_err(|_| CryptoError::NotEnvelope)?;
        let tag = B64
            .decode(env.tag.as_bytes())
            .map_err(|_| CryptoError::NotEnvelope)?;
        if iv.len() != IV_BYTES || tag.len() != TAG_BYTES {
            return Err(CryptoError::NotEnvelope);
        }
        let mut combined = ct;
        combined.extend_from_slice(&tag);
        let payload = Payload {
            msg: &combined,
            aad: aad.as_bytes(),
        };
        let out = if env.v == ENVELOPE_VERSION_V1 {
            let cipher = Aes256Gcm::new_from_slice(&self.key).expect("key length fixed at 32");
            let nonce = Nonce::from_slice(&iv);
            cipher
                .decrypt(nonce, payload)
                .map_err(|_| CryptoError::DecryptFailed)?
        } else {
            let salt_raw = env.salt.as_deref().ok_or(CryptoError::NotEnvelope)?;
            let salt = B64
                .decode(salt_raw.as_bytes())
                .map_err(|_| CryptoError::NotEnvelope)?;
            if salt.len() != SALT_BYTES {
                return Err(CryptoError::NotEnvelope);
            }
            let subkey = self.derive_v2_key(&salt);
            let cipher = Aes256Gcm::new_from_slice(&*subkey).expect("key length fixed at 32");
            let nonce = Nonce::from_slice(&iv);
            cipher
                .decrypt(nonce, payload)
                .map_err(|_| CryptoError::DecryptFailed)?
        };
        String::from_utf8(out).map_err(|_| CryptoError::DecryptFailed)
    }

    /// 是否是合法的密文信封形状（v1 旧密文与 v2 新密文都接受）
    pub fn is_envelope(v: &serde_json::Value) -> bool {
        let Some(ver) = v.get("v").and_then(|x| x.as_i64()) else {
            return false;
        };
        if ver != ENVELOPE_VERSION_V1 && ver != ENVELOPE_VERSION {
            return false;
        }
        if ver == ENVELOPE_VERSION && v.get("salt").and_then(|x| x.as_str()).is_none() {
            return false;
        }
        v.get("iv").and_then(|x| x.as_str()).is_some()
            && v.get("ct").and_then(|x| x.as_str()).is_some()
            && v.get("tag").and_then(|x| x.as_str()).is_some()
            && v.get("kid").and_then(|x| x.as_str()).is_some()
    }
}

/// 加载密钥。`data_dir` 是默认密钥文件所在目录。
///
/// 与旧版一致：都没有配置时用（或生成）默认文件，**不会拒绝启动**；
/// 但真正需要解密时若拿不到密钥，就会报错而不是返回明文。
pub fn load_key(data_dir: &Path) -> Result<DmKey, CryptoError> {
    // 读进来的密钥文本都是过渡态：`Zeroizing` 让它们离开作用域就清零，
    // 不在堆上留一份明文副本。
    if let Ok(hex) = std::env::var(ENV_KEY) {
        let hex = Zeroizing::new(hex);
        let hex = hex.trim();
        if !hex.is_empty() {
            return DmKey::from_hex(hex, ENV_KEY);
        }
    }
    if let Ok(file) = std::env::var(ENV_KEY_FILE) {
        if !file.trim().is_empty() {
            let path = PathBuf::from(file.trim());
            let hex = Zeroizing::new(std::fs::read_to_string(&path).map_err(|e| {
                CryptoError::ReadKey {
                    path: path.display().to_string(),
                    source: e,
                }
            })?);
            return DmKey::from_hex(hex.trim(), path.display().to_string());
        }
    }
    // 默认密钥文件：和数据放同一个目录，不进普通备份（备份只复制 store.json）
    let path = data_dir.join("dm-enc.key");
    if path.exists() {
        let hex = Zeroizing::new(std::fs::read_to_string(&path).map_err(|e| {
            CryptoError::ReadKey {
                path: path.display().to_string(),
                source: e,
            }
        })?);
        return DmKey::from_hex(hex.trim(), path.display().to_string());
    }
    let mut key = DmKey::generate();
    key.source = path.display().to_string();
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    #[cfg(windows)]
    {
        // Windows 上没有 POSIX 权限位，依赖目录 ACL。旧版同样只保证文件在 data/ 里。
    }
    let mut f = opts.open(&path).map_err(CryptoError::WriteKey)?;
    use std::io::Write;
    // 写盘用的 hex 文本同样即用即擦
    let line = Zeroizing::new(format!("{}\n", hex::encode(key.key)));
    f.write_all(line.as_bytes()).map_err(CryptoError::WriteKey)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_id_is_sha256_prefix() {
        let key = DmKey::from_hex(&"ab".repeat(32), "test").unwrap();
        assert_eq!(key.key_id.len(), 8);
        assert!(key.key_id.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn bad_key_format_is_rejected() {
        assert!(DmKey::from_hex("short", "t").is_err());
        assert!(DmKey::from_hex(&"z".repeat(64), "t").is_err());
    }

    #[test]
    fn encrypt_decrypt_round_trip() {
        let key = DmKey::from_hex(&"11".repeat(32), "test").unwrap();
        let env = key.encrypt("悄悄话内容", "dm|1|2|3|abc|text").unwrap();
        assert_eq!(env.v, 2);
        assert_eq!(env.kid, key.key_id);
        assert!(env.salt.is_some(), "v2 信封必须带每条消息独立盐");
        let out = key.decrypt(&env, "dm|1|2|3|abc|text").unwrap();
        assert_eq!(out, "悄悄话内容");
    }

    #[test]
    fn legacy_v1_envelope_still_decrypts() {
        // 按旧版算法（主密钥直接 AES-256-GCM、无盐、v=1）构造一条历史密文
        let key = DmKey::from_hex(&"55".repeat(32), "test").unwrap();
        let cipher = Aes256Gcm::new_from_slice(&key.key).unwrap();
        let iv = [7u8; IV_BYTES];
        let aad = "dm|1|2|3|abc|text";
        let combined = cipher
            .encrypt(
                Nonce::from_slice(&iv),
                Payload { msg: b"old secret".as_slice(), aad: aad.as_bytes() },
            )
            .unwrap();
        let (ct, tag) = combined.split_at(combined.len() - TAG_BYTES);
        let old = Envelope {
            v: 1,
            kid: key.key_id.clone(),
            salt: None,
            iv: B64.encode(iv),
            ct: B64.encode(ct),
            tag: B64.encode(tag),
        };
        assert_eq!(key.decrypt(&old, aad).unwrap(), "old secret");
        assert!(DmKey::is_envelope(&serde_json::to_value(&old).unwrap()));
        assert!(key.decrypt(&old, "other-aad").is_err());
    }

    #[test]
    fn wrong_aad_fails_to_decrypt() {
        let key = DmKey::from_hex(&"22".repeat(32), "test").unwrap();
        let env = key.encrypt("x", "dm|1|2|3|abc|text").unwrap();
        assert!(key.decrypt(&env, "dm|9|9|9|zzz|text").is_err());
    }

    #[test]
    fn wrong_key_fails_with_key_mismatch() {
        let a = DmKey::from_hex(&"33".repeat(32), "a").unwrap();
        let b = DmKey::from_hex(&"44".repeat(32), "b").unwrap();
        let env = a.encrypt("x", "aad").unwrap();
        assert!(matches!(
            b.decrypt(&env, "aad"),
            Err(CryptoError::KeyMismatch)
        ));
    }

    #[test]
    fn aad_binds_parts_with_pipe() {
        assert_eq!(DmKey::aad(&["dm", "1", "2"]), "dm|1|2");
    }
}
