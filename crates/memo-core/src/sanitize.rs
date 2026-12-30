//! 富文本消毒。
//!
//! 白名单与旧版 `sanitize-html` 配置**逐条对齐**（见 `memo.js`）：
//! * 标签只放行 `span` / `br` / `b` / `i` / `u` / `div`；
//!   其余标签"脱壳保留文字"，但 `script` / `style` / `textarea` / `option` / `xmp`
//!   整棵子树丢掉。
//! * `span` 上只保留 `style`，且 style 里只保留 `color` 与 `background-color`，
//!   值必须是 `#RGB` / `#RGBA` / `#RRGGBB` / `#RRGGBBAA` 或 `rgb(...)` / `rgba(...)`。
//!
//! HTML 结构由 `ammonia` 负责（它基于 html5ever，解析正确）；
//! `style` 的值由本模块自己过滤 —— `ammonia` 自带的 CSS 过滤会保留
//! `color:red` 这类命名颜色，与旧版口径不符。

use ammonia::Builder;
use once_cell::sync::Lazy;
use regex::Regex;

/// 允许保留的 style 属性名（区分大小写，与旧版 `allowedStyles` 的键一致）
const STYLE_PROPS: [&str; 2] = ["color", "background-color"];

/// 十六进制颜色：`#RGB` / `#RGBA` / `#RRGGBB` / `#RRGGBBAA`
static HEX_COLOR: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^#([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$").unwrap());

/// `rgb(...)` / `rgba(...)`
static RGB_COLOR: Lazy<Regex> = Lazy::new(|| Regex::new(r"^rgba?\([^;]*\)$").unwrap());

/// 内容整棵丢掉的标签（对应旧版 `nonTextTags`）
const DROP_SUBTREE_TAGS: [&str; 5] = ["script", "style", "textarea", "option", "xmp"];

/// 一次性构建好的消毒器
static SANITIZER: Lazy<Builder<'static>> = Lazy::new(|| {
    let mut b = Builder::default();
    b.tags(["span", "br", "b", "i", "u", "div"].into_iter().collect());
    b.tag_attributes(
        [("span", ["style"].into_iter().collect::<std::collections::HashSet<_>>())]
            .into_iter()
            .collect(),
    );
    b.generic_attributes(Default::default());
    b.clean_content_tags(DROP_SUBTREE_TAGS.into_iter().collect());
    // style 的值自己过滤（见 `filter_style`）
    b.attribute_filter(|element, attribute, value| {
        if element == "span" && attribute == "style" {
            match filter_style(value) {
                Some(v) => Some(std::borrow::Cow::Owned(v)),
                None => None,
            }
        } else {
            None
        }
    });
    b
});

/// 是否是"看不见"的字符：空白、控制字符、零宽字符、方向控制、变体选择符等。
///
/// 这些字符在页面上不占任何可见宽度，但 `trim()` 不会把它们全部去掉，
/// 如果只按普通空白判空，就会允许发出"看起来是空消息"的内容。
fn is_invisible_char(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(
            c as u32,
            0x00AD
                | 0x034F
                | 0x061C
                | 0x115F
                | 0x1160
                | 0x17B4
                | 0x17B5
                | 0x180E
                | 0x200B..=0x200F
                | 0x202A..=0x202E
                | 0x2060..=0x206F
                | 0x3164
                | 0xFE00..=0xFE0F
                | 0xFEFF
                | 0xFFA0
                | 0xFFF9..=0xFFFB
                | 0x1D173..=0x1D17A
                | 0xE0000..=0xE0FFF
        )
}

/// 清理纯文本输入（留言墙 / 悄悄话等）：
/// 去掉首尾空白与不可见字符，按字符数截断，并再次去掉截断后末尾的不可见字符。
/// 只含空白或不可见字符时返回空串，调用方据此拒绝"空消息"。
pub fn clean_plain_text(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim_matches(is_invisible_char);
    let cut: String = trimmed.chars().take(max_chars).collect();
    cut.trim_end_matches(is_invisible_char).to_string()
}

/// 消毒富文本。返回可以安全 `innerHTML` 的片段。
pub fn sanitize(content: &str) -> String {
    if content.is_empty() {
        return String::new();
    }
    SANITIZER.clean(content).to_string()
}

/// 过滤 `style` 属性值。
///
/// 语义与旧版 `sanitize-html` 的 `allowedStyles` 一致：
/// * 用 CSS 声明解析切分（`;` 分隔，`:` 取属性名与值）；
/// * 属性名必须在白名单里（**区分大小写**）；
/// * 值必须匹配安全颜色写法；
/// * `!important` 单独记下，重新拼接时加回；
/// * **任何一处语法错误 → 整个 style 属性作废**（与 postcss 解析失败的行为一致）。
///
/// 返回 `None` 表示整个属性要删掉。
fn filter_style(raw: &str) -> Option<String> {
    let decls = split_declarations(raw)?;
    let mut kept: Vec<String> = Vec::new();
    for decl in decls {
        let (prop, value, important) = parse_declaration(&decl)?;
        if !STYLE_PROPS.contains(&prop.as_str()) {
            continue;
        }
        if !HEX_COLOR.is_match(&value) && !RGB_COLOR.is_match(&value) {
            continue;
        }
        kept.push(if important {
            format!("{prop}:{value} !important")
        } else {
            format!("{prop}:{value}")
        });
    }
    if kept.is_empty() {
        None
    } else {
        Some(kept.join(";"))
    }
}

/// 按 CSS 规则切分声明列表。
///
/// 返回 `None` 表示语法错误（引号未闭合、括号未配对）。
fn split_declarations(raw: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();

    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            cur.push(c);
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' => {
                quote = Some(c);
                cur.push(c);
            }
            '(' => {
                depth += 1;
                cur.push(c);
            }
            ')' => {
                depth = depth.checked_sub(1)?;
                cur.push(c);
            }
            ';' if depth == 0 => {
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    if quote.is_some() || depth != 0 {
        return None; // 引号或括号没闭合 → 语法错误
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    Some(out)
}

/// 解析单条声明：`prop: value`，可选 `!important`。
///
/// 返回 `None` 表示语法错误（没有冒号、值为空等）。
fn parse_declaration(decl: &str) -> Option<(String, String, bool)> {
    let decl = decl.trim();
    if decl.is_empty() {
        // 空声明（尾随分号造成）：旧版 postcss 会忽略，不算错误
        return Some((String::new(), String::new(), false));
    }
    let idx = decl.find(':')?;
    let prop = decl[..idx].trim().to_string();
    if prop.is_empty() {
        return None;
    }
    let mut value = decl[idx + 1..].trim().to_string();
    // 拆掉 `!important`
    let mut important = false;
    if let Some(stripped) = strip_important(&value) {
        value = stripped;
        important = true;
    }
    if value.is_empty() {
        return None;
    }
    Some((prop, value, important))
}

/// 去掉末尾的 `!important`（大小写不敏感），返回剩余值
fn strip_important(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    let pos = lower.rfind("!important")?;
    if pos + "!important".len() != value.len() {
        return None;
    }
    let head = value[..pos].trim_end();
    if head.is_empty() {
        return None;
    }
    Some(head.to_string())
}

/// HTML → 纯文本：`<br>` / `<div>` 视作换行，其余标签剥掉。
///
/// 与旧版 `plainTextOf` 的区别：旧版最后会把**所有空白都删掉**，
/// 这里保留空白但去掉首尾 —— 调用方只判断"有没有实际文字"。
pub fn plain_text_of(html: &str) -> String {
    let mut out = String::new();
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if lower[i..].starts_with("<br") {
                out.push('\n');
            } else if lower[i..].starts_with("<div") {
                out.push('\n');
            } else if lower[i..].starts_with("</div") {
                // 行尾不留多余空行
            }
            // 跳过整个标签
            match html[i..].find('>') {
                Some(end) => {
                    i += end + 1;
                    continue;
                }
                None => break,
            }
        }
        // 普通字符
        let ch_len = html[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        out.push_str(&html[i..i + ch_len]);
        i += ch_len;
    }
    out.replace('\u{00a0}', " ").trim().to_string()
}

/// HTML → 纯文本（用于统计）。保留换行，去掉标签与实体。
///
/// 换行规则必须与旧版 `htmlToText` 一致：`<br>` 与 **`<div>` 开标签**都产生换行，
/// `</div>` 直接丢掉。旧版就是这么写的（`<div[^>]*>` → `\n`，`</div>` → ``），
/// 所以 `1. 抄写诗<div>2. 订正默写卷</div>` 是 **2 条**作业。
/// 这里若只认 `</div>`，那类内容会被算成 1 条，作业统计就整体偏小。
pub fn html_to_text(html: &str) -> String {
    let mut out = String::new();
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if lower[i..].starts_with("<br") || lower[i..].starts_with("<div") {
                out.push('\n');
            }
            match html[i..].find('>') {
                Some(end) => {
                    i += end + 1;
                    continue;
                }
                None => break,
            }
        }
        let ch_len = html[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        out.push_str(&html[i..i + ch_len]);
        i += ch_len;
    }
    out.replace('\u{00a0}', " ")
}

/// HTML → 纯文本（**保守版**，用于「本该是纯文本」的字段）。
///
/// 与 `plain_text_of` 的区别：只有明确长得像标签的 `<tag ...>` 才会被剥掉，
/// 裸的小于号（如「预算<200 元」）原样保留 —— 那个函数遇到没有 `>` 的 `<`
/// 会直接截断后面的内容，用在用户输入说明上会吞字。
pub fn strip_html_tags(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(pos) = rest.find('<') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        // 只认 `<字母`、`</字母`、`<!` 这三种开头，且必须在 200 字符内闭合
        let looks_like_tag = tail
            .chars()
            .nth(1)
            .map(|c| c.is_ascii_alphabetic() || c == '/' || c == '!')
            .unwrap_or(false);
        if !looks_like_tag {
            out.push('<');
            rest = &tail[1..];
            continue;
        }
        match tail[..tail.len().min(200)].find('>') {
            Some(end) => {
                let tag = &tail[..end];
                let lower = tag.to_ascii_lowercase();
                // 块级边界还原成换行，其余标签直接丢掉
                if lower.starts_with("<br") || lower.starts_with("<div") || lower.starts_with("</div")
                    || lower.starts_with("<p") || lower.starts_with("</p")
                {
                    out.push('\n');
                }
                rest = &tail[end + 1..];
            }
            None => {
                // 没有闭合的 `>`：当普通字符，不吞后面的内容
                out.push('<');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    // 连续空行压成一行，首尾去空白
    let normalized = out.replace('\u{00a0}', " ");
    let mut lines: Vec<&str> = Vec::new();
    for line in normalized.lines() {
        let t = line.trim();
        if !t.is_empty() {
            lines.push(t);
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    // 以下期望值取自旧版 sanitize-html 的真实输出（用 Node 跑出来做基线）
    #[test]
    fn matches_sanitize_html_baseline() {
        let cases: &[(&str, &str)] = &[
            ("hello", "hello"),
            ("<div>订正默写</div>", "<div>订正默写</div>"),
            (
                "<span style=\"color: #ff0000\">红字</span>",
                "<span style=\"color:#ff0000\">红字</span>",
            ),
            (
                "<span style=\"background-color: rgb(255, 255, 0)\">黄底</span>",
                "<span style=\"background-color:rgb(255, 255, 0)\">黄底</span>",
            ),
            (
                "<span style=\"color: #0000ff;background-color: #ffff00\">双色</span>",
                "<span style=\"color:#0000ff;background-color:#ffff00\">双色</span>",
            ),
            // 危险属性与非法值必须被剥掉
            (
                "<span style=\"color:expression(alert(1));background-color:#ffff00\">X</span>",
                "<span style=\"background-color:#ffff00\">X</span>",
            ),
            (
                "<span style=\"color:expression(alert(1))\">X</span>",
                "<span>X</span>",
            ),
            ("<span style=\"color: red\">红字</span>", "<span>红字</span>"),
            // 非白名单标签脱壳保留文字
            ("<p>段落</p>", "段落"),
            ("<a href=\"http://x.com\">链接</a>", "链接"),
            ("<pre>预格式化</pre>", "预格式化"),
            // script 整棵丢掉
            (
                "<div><script>alert(1)</script><span>安全文字</span></div>",
                "<div><span>安全文字</span></div>",
            ),
            // 其它标签上的 style 不保留
            ("<div style=\"color:#ff0000\">div带样式</div>", "<div>div带样式</div>"),
            ("<b style=\"color:#ff0000\">粗带色</b>", "<b>粗带色</b>"),
            // 事件属性被剥
            (
                "<span style=\"color:#ff0000\" onclick=\"alert(1)\">x</span>",
                "<span style=\"color:#ff0000\">x</span>",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(&sanitize(input), expected, "input={input}");
        }
    }

    #[test]
    fn rejects_dangerous_style_values() {
        assert!(!sanitize("<span style=\"color:url(http://evil)\">x</span>").contains("url"));
        assert!(!sanitize("<span style=\"background-color:rgb(1,2,3\">x</span>").contains("style"));
        assert!(!sanitize("<span style=\"color\">x</span>").contains("style"));
    }

    #[test]
    fn keeps_valid_colors() {
        assert!(sanitize("<span style=\"color:#f00\">x</span>").contains("#f00"));
        assert!(sanitize("<span style=\"color:#f00f\">x</span>").contains("#f00f"));
        assert!(sanitize("<span style=\"color:rgba(1,2,3,0.5)\">x</span>").contains("rgba(1,2,3,0.5)"));
    }

    #[test]
    fn plain_text_strips_tags() {
        assert_eq!(plain_text_of("<div>订正默写</div>"), "订正默写");
        assert_eq!(plain_text_of("a<br>b"), "a\nb");
        assert_eq!(plain_text_of("<span>  </span>"), "");
    }

    #[test]
    fn strip_tags_keeps_bare_angle_brackets() {
        // 会被当作字面量显示出来的富文本标签：必须剥掉
        assert_eq!(strip_html_tags("<div>带点什么</div>"), "带点什么");
        assert_eq!(strip_html_tags("<div>a</div><div>b</div>"), "a\nb");
        assert_eq!(strip_html_tags("集合<br>7:30"), "集合\n7:30");
        // 用户真写的数学符号不能被吞：没有闭合 `>` 的 `<` 原样保留
        assert_eq!(strip_html_tags("预算<200 元"), "预算<200 元");
        assert_eq!(strip_html_tags("1<2>0"), "1<2>0");
        // 裸 `<` 后面的内容不能被截断
        assert_eq!(strip_html_tags("a<3 就买"), "a<3 就买");
    }

    #[test]
    fn html_to_text_splits_on_div_open_tag() {
        // 与旧版 htmlToText 同口径：`<div>` 开标签也算换行边界。
        // 回归：只认 `</div>` 时 `1. A<div>2. B</div>` 会被当成 1 条作业。
        let t = html_to_text("1. 抄写诗<div>2. 订正默写卷</div>");
        let lines: Vec<&str> = t.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        assert_eq!(lines, vec!["1. 抄写诗", "2. 订正默写卷"]);
        // <br> 仍然换行
        let t2 = html_to_text("a<br>b");
        assert_eq!(t2.lines().filter(|l| !l.trim().is_empty()).count(), 2);
    }

    #[test]
    fn clean_plain_text_rejects_invisible_only_content() {
        assert_eq!(clean_plain_text("   \t\n ", 500), "");
        assert_eq!(clean_plain_text("\u{200b}\u{200c}\u{200d}\u{feff}", 500), "");
        assert_eq!(clean_plain_text(" \u{200b}\u{00a0}\u{3000} ", 500), "");
        assert_eq!(clean_plain_text("\u{00ad}\u{2060}", 500), "");
        assert_eq!(clean_plain_text("  你好  ", 500), "你好");
        assert_eq!(clean_plain_text("\u{200b}你好\u{200b}", 500), "你好");
        assert!(!clean_plain_text("❤️", 500).is_empty());
        assert_eq!(clean_plain_text("abcdef", 3), "abc");
        assert_eq!(clean_plain_text("ab \u{200b}", 3), "ab");
    }
}
