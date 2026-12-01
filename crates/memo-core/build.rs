// 构建脚本：把仓库根 `version.json` 变成编译期常量。
//
// 版本号的唯一真相是 `<repo>/version.json`。这里读进来注入 `CLASSMEMO_VERSION`，
// 代码里用 `env!("CLASSMEMO_VERSION")` 取，不用再手改任何 .rs 文件。
// `rerun-if-changed` 保证改了 version.json 会自动重新编译。
use std::{env, fs, path::PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    // crates/memo-core → 仓库根
    let version_file = manifest_dir.join("..").join("..").join("version.json");
    println!("cargo:rerun-if-changed={}", version_file.display());

    let raw = fs::read_to_string(&version_file).unwrap_or_else(|e| {
        panic!("读不到 {}：{e}（版本号以仓库根 version.json 为准）", version_file.display())
    });
    let version = parse_version(&raw).unwrap_or_else(|| {
        panic!("{} 格式不对，应为 {{\"version\": \"3.2.0\"}}", version_file.display())
    });

    println!("cargo:rustc-env=CLASSMEMO_VERSION={version}");
}

/// 从 `{"version": "x.y.z"}` 里取版本号（只为这一处服务，不引 serde）
fn parse_version(raw: &str) -> Option<String> {
    let after_key = raw.split("\"version\"").nth(1)?;
    let after_colon = after_key.split(':').nth(1)?;
    let start = after_colon.find('"')? + 1;
    let rest = &after_colon[start..];
    let end = rest.find('"')?;
    let v = rest[..end].trim();
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}
