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
        assert!(validate_server_base("https://example.com:3000").is_ok());
        assert!(validate_server_base("http://school.example.com").is_ok());
        assert!(validate_server_base("https://8.8.8.8").is_ok());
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
}
