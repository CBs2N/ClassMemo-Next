//! 服务器地址相关：URL 拼接、公网白名单校验、网页版本元数据抓取。

use chrono::Utc;
use std::net::IpAddr;
use std::time::Duration;
use url::Url;

const META_TIMEOUT: Duration = Duration::from_secs(8);

/// `base` 与 `path` 拼成 URL，避免出现 `//` 或漏掉 `/`。
pub fn join(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

/// 加时间戳 query 打掉 WebView2 缓存。
pub fn cache_buster(url: &str) -> String {
    format!("{}?_v={}", url, Utc::now().timestamp_millis())
}

pub fn parse_url(raw: &str) -> Result<Url, String> {
    raw.parse::<Url>().map_err(|e| e.to_string())
}

/// 读取网页端版本标识：优先 version.json（构建时生成），拿不到就退回读首页的入口文件 hash。
pub fn fetch_web_meta(base: &str) -> Result<(String, String), String> {
    validate_server_base(base).map_err(|_| "请先保存合法的服务器地址".to_string())?;
    let url = join(base, "version.json");
    if let Ok(resp) = ureq::get(&url).timeout(META_TIMEOUT).call() {
        if let Ok(j) = resp.into_json::<serde_json::Value>() {
            let version = j.get("version").and_then(|x| x.as_str()).unwrap_or("");
            let entry = j.get("entry").and_then(|x| x.as_str()).unwrap_or("");
            if !version.is_empty() {
                return Ok((version.to_string(), entry.to_string()));
            }
        }
    }
    let html = ureq::get(&join(base, ""))
        .timeout(META_TIMEOUT)
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    // 拿不到 version.json 时只有入口文件名可用：version 必须留空，
    // 早先这里把 entry 当成 version 返回，会把「入口 js 名」写进 last_web_version，
    // 下次拿到真版本号时必然被判成「有更新」→ 无谓地重载页面。
    Ok((String::new(), extract_entry(&html)))
}

/// 从首页 HTML 里找第一个 `/assets/xxx.js` 的文件名。
pub fn extract_entry(html: &str) -> String {
    html.match_indices("/assets/")
        .find_map(|(i, _)| {
            let rest = &html[i + "/assets/".len()..];
            let end = rest.find(".js")? + 3;
            Some(rest[..end].to_string())
        })
        .unwrap_or_default()
}

/// 私网 / 本机地址判定。桌面端能通过 `set_server_base` 改地址，
/// 不设防的话远程页面一句 JS 就能把客户端指到内网服务上（SSRF 的客户端版）。
pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()          // 127.0.0.0/8
                || v4.is_private()    // 10/8、172.16-31、192.168/16
                || v4.is_link_local() // 169.254/16
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.octets()[0] == 0
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00 // fc00::/7 唯一本地地址
                || (v6.segments()[0] & 0xffc0) == 0xfe80 // fe80::/10 链路本地
                || v6.to_ipv4_mapped()
                    .map(|v4| is_private_ip(IpAddr::V4(v4)))
                    .unwrap_or(false)
        }
    }
}

/// 服务器地址白名单：只要 http/https 的公网主机。
/// 允许公网 IP 和域名（学校可能在换服务器时只换 IP），
/// 拒绝本机名、mDNS、以及一切私有网段。
pub fn validate_server_base(raw: &str) -> Result<Url, String> {
    const BAD: &str = "服务器地址不合法";
    let url: Url = raw.parse().map_err(|_| BAD.to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(BAD.into());
    }
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    if host.is_empty() || host == "localhost" || host.ends_with(".local") {
        return Err(BAD.into());
    }
    let ip = match url.host() {
        Some(url::Host::Ipv4(v4)) => Some(IpAddr::V4(v4)),
        Some(url::Host::Ipv6(v6)) => Some(IpAddr::V6(v6)),
        _ => None,
    };
    if ip.map(is_private_ip).unwrap_or(false) {
        return Err(BAD.into());
    }
    Ok(url)
}

/// 同源判定：scheme + host（忽略大小写）+ 端口（缺省端口按 80/443 归一）。
pub fn same_origin(a: &Url, b: &Url) -> bool {
    fn port(u: &Url) -> Option<u16> {
        u.port().or_else(|| match u.scheme() {
            "http" => Some(80),
            "https" => Some(443),
            _ => None,
        })
    }
    a.scheme() == b.scheme()
        && a.host_str().map(|h| h.to_ascii_lowercase())
            == b.host_str().map(|h| h.to_ascii_lowercase())
        && port(a) == port(b)
}

/// 安装包地址白名单（自动更新 / 下载页拉起安装器共用）。
///
/// 桌面端曾经只检查「文件名以 .exe 结尾」就下载并执行，等于把
/// `client_download_and_install({url})` 变成任意代码执行入口。这里收紧到：
/// 必须与当前配置的服务器同源、必须落在 `/downloads/` 下、必须是 `.exe`、
/// 不带 userinfo / fragment、不含 `..`。scheme 跟随 base：base 是 https 就只收 https。
pub fn validate_package_url(base: &str, raw: &str) -> Result<Url, String> {
    const BAD: &str = "安装包地址不在白名单内";
    let base_url = validate_server_base(base)?;
    let raw = raw.trim();
    // Url 解析会规范化部分反斜杠和点路径，必须在解析前拒绝这些歧义写法。
    if raw.contains('\\')
        || raw.contains('%')
        || raw.contains("..")
        || raw.contains("/./")
        || raw.ends_with("/.")
    {
        return Err(BAD.into());
    }
    let url: Url = raw.parse().map_err(|_| BAD.to_string())?;
    if !same_origin(&base_url, &url) {
        return Err(BAD.into());
    }
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err(BAD.into());
    }
    let path = url.path();
    if !path.starts_with("/downloads/") || path.contains("//") {
        return Err(BAD.into());
    }
    let segments: Vec<&str> = path.trim_start_matches("/downloads/").split('/').collect();
    if segments.is_empty()
        || segments.iter().any(|segment| {
            segment.is_empty()
                || matches!(*segment, "." | "..")
                || !segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
    {
        return Err(BAD.into());
    }
    let name = segments.last().copied().unwrap_or("");
    if name.len() < 5 || !name.ends_with(".exe") {
        return Err(BAD.into());
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_handles_slashes() {
        assert_eq!(
            join("https://a.example", "float.html"),
            "https://a.example/float.html"
        );
        assert_eq!(
            join("https://a.example/", "/float.html"),
            "https://a.example/float.html"
        );
        assert_eq!(join("https://a.example/", ""), "https://a.example/");
    }

    #[test]
    fn cache_buster_appends_query() {
        let url = cache_buster("https://a.example/float.html");
        assert!(url.starts_with("https://a.example/float.html?_v="));
        assert!(url["https://a.example/float.html?_v=".len()..]
            .chars()
            .all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn extract_entry_from_module_script() {
        let html = r#"<script type="module" crossorigin src="/assets/index-a1b2c3.js"></script>"#;
        assert_eq!(extract_entry(html), "index-a1b2c3.js");
    }

    #[test]
    fn extract_entry_of_empty_html_is_empty() {
        assert_eq!(extract_entry("<html></html>"), "");
        assert_eq!(
            extract_entry(r#"<script src="/assets/main.css"></script>"#),
            ""
        );
    }

    #[test]
    fn accepts_public_hosts() {
        assert!(validate_server_base("https://192.0.2.27:3000").is_ok());
        assert!(validate_server_base("http://school.example.com").is_ok());
        // 用 RFC 5737 文档保留段：真实公网 IP 会被发布前的脱敏规则改写，导致这个断言失效
        assert!(validate_server_base("https://203.0.113.8").is_ok());
    }

    #[test]
    fn rejects_private_and_local_hosts() {
        for raw in [
            "ftp://school.example.com",
            "not a url",
            "https://localhost",
            "https://foo.local",
            "https://127.0.0.1",
            "https://10.1.2.3",
            "https://172.16.0.1",
            "https://192.168.1.10",
            "https://169.254.1.1",
            "https://0.0.0.0",
        ] {
            assert!(validate_server_base(raw).is_err(), "应当拒绝 {raw}");
        }
    }

    #[test]
    fn rejects_private_ipv6() {
        for raw in [
            "https://[::1]",
            "https://[fc00::1]",
            "https://[fe80::1]",
            "https://[::ffff:192.168.1.1]",
        ] {
            assert!(validate_server_base(raw).is_err(), "应当拒绝 {raw}");
        }
    }

    #[test]
    fn same_origin_normalizes_default_ports() {
        let a = parse_url("https://a.example").unwrap();
        let b = parse_url("https://A.example:443/downloads/x.exe").unwrap();
        let c = parse_url("https://a.example:8443").unwrap();
        assert!(same_origin(&a, &b));
        assert!(!same_origin(&a, &c));
        assert!(!same_origin(&a, &parse_url("http://a.example").unwrap()));
    }

    #[test]
    fn package_url_must_be_same_origin_downloads_exe() {
        let base = "https://192.0.2.27";
        assert!(validate_package_url(base, "https://192.0.2.27/downloads/ClassMemo-Setup-3.6.30.exe").is_ok());
        assert!(validate_package_url(base, "https://192.0.2.27/downloads/ClassMemo-Setup-3.6.30.exe?v=3.6.30").is_ok());
        // 跨站、明文降级、userinfo、fragment、目录穿越、非 exe、非 downloads 一律拒绝
        for raw in [
            "http://192.0.2.27/downloads/x.exe",
            "https://evil.example/downloads/x.exe",
            "https://192.0.2.27@evil.example/downloads/x.exe",
            "https://user@192.0.2.27/downloads/x.exe",
            "https://192.0.2.27/downloads/x.exe#frag",
            "https://192.0.2.27/downloads/../x.exe",
            "https://192.0.2.27/downloads/sub/../x.exe",
            "https://192.0.2.27/downloads/%2e%2e/x.exe",
            "https://192.0.2.27/downloads/sub%2fx.exe",
            "https://192.0.2.27/downloads\\x.exe",
            "https://192.0.2.27/downloads//x.exe",
            "https://192.0.2.27/downloads/./x.exe",
            "https://192.0.2.27/x.exe",
            "https://192.0.2.27/downloads/x.zip",
            "https://192.0.2.27/downloads/",
            "not a url",
        ] {
            assert!(validate_package_url(base, raw).is_err(), "应当拒绝 {raw}");
        }
    }

    #[test]
    fn package_url_follows_base_scheme() {
        // base 是明文 http（自建站点）时允许同源 http，但仍拒绝 https 混用
        assert!(validate_package_url("http://school.example.com", "http://school.example.com/downloads/a.exe").is_ok());
        assert!(validate_package_url("http://school.example.com", "https://school.example.com/downloads/a.exe").is_err());
    }
}
