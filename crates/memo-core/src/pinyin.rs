//! 姓名 → 拼音首字母（账号生成用）。
//!
//! 旧版用 `pinyin-pro` 的 `pinyin(name, { pattern: 'first', toneType: 'none' })`
//! 取每个字拼音的**首字母**，拼成账号前缀（如「张三」→ `zs`）。
//! 这里用 `pinyin` crate 达到同样效果（需要 `plain` 特性才有无声调拼音）。

use pinyin::ToPinyin;

/// 姓名里允许出现、但不参与首字母的分隔符。
///
/// 空格是中文姓名里常见的分隔；`·`/`•` 是少数民族姓名（如「阿依古丽·买买提」）；
/// `-` 是复姓或英文名。这些跳过是**合法**的，不算"认不出的字"。
const NAME_SEPARATORS: [char; 4] = [' ', '\u{00b7}', '\u{2022}', '-'];

/// 取姓名每个字拼音的首字母（小写）。
///
/// 认不出拼音时返回空串 —— 调用方据此提示「无法识别姓名拼音」。
pub fn initials(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if !ch.is_alphanumeric() {
            continue;
        }
        // 已经是 ASCII 字母数字的直接用（小写）
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            continue;
        }
        match ch.to_pinyin() {
            Some(p) => {
                let first = p.first_letter();
                if let Some(c) = first.chars().next() {
                    out.push(c.to_ascii_lowercase());
                }
            }
            None => {
                // 认不出的字跳过（保持宽容：取到几个是几个）
            }
        }
    }
    out
}

/// 生成账号：拼音首字母 + 学号
///
/// 认不出拼音时返回 `None`（旧版会抛「无法识别姓名拼音：X」）。
///
/// **必须在这里严格校验**：`initials()` 是"跳过认不出的字"的宽容策略，
/// 用它直接拼账号会让「王?明」和「王明」生成同一个账号 —— 静默撞车。
/// 所以逐个字符确认：ASCII 字母数字 OK、能取到拼音的汉字 OK、
/// 空格/`·`/`•`/`-` 跳过但合法，**其它一律 `None`**。
pub fn make_username(name: &str, student_id: &str) -> Option<String> {
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            continue;
        }
        if NAME_SEPARATORS.contains(&ch) {
            continue;
        }
        match ch.to_pinyin() {
            Some(_) => continue,
            None => return None,
        }
    }
    let prefix = initials(name);
    if prefix.is_empty() {
        return None;
    }
    Some(format!("{prefix}{student_id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_name_initials() {
        assert_eq!(initials("张三"), "zs");
        assert_eq!(initials("李小龙"), "lxl");
        assert_eq!(initials("欧阳修"), "oyx");
    }

    #[test]
    fn ascii_is_lowercased() {
        assert_eq!(initials("Tom"), "tom");
    }

    #[test]
    fn username_appends_student_id() {
        assert_eq!(make_username("张三", "12").as_deref(), Some("zs12"));
        assert_eq!(make_username("张三", "12"), Some("zs12".to_string()));
    }

    #[test]
    fn unknown_name_yields_none() {
        assert_eq!(make_username("!!!", "01"), None);
    }
}
