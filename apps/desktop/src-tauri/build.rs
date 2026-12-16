// 构建脚本：把仓库根 `version.json` 注入成编译期常量。
//
// 版本号的唯一真相是 `<repo>/version.json`（Web 端与后端也读这一份），
// 这里注入 `CLASSMEMO_VERSION`，main.rs 用 `env!("CLASSMEMO_VERSION")` 取。
use std::{env, fs, path::PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    // apps/desktop/src-tauri → 仓库根
    let version_file = manifest_dir
        .join("..")
        .join("..")
        .join("..")
        .join("version.json");
    println!("cargo:rerun-if-changed={}", version_file.display());

    let raw = fs::read_to_string(&version_file).unwrap_or_else(|e| {
        panic!("读不到 {}：{e}（版本号以仓库根 version.json 为准）", version_file.display())
    });
    let version = raw
        .split("\"version\"")
        .nth(1)
        .and_then(|s| s.split(':').nth(1))
        .and_then(|s| {
            let start = s.find('"')? + 1;
            let rest = &s[start..];
            let end = rest.find('"')?;
            Some(rest[..end].trim().to_string())
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| panic!("{} 格式不对，应为 {{\"version\": \"3.2.0\"}}", version_file.display()));

    println!("cargo:rustc-env=CLASSMEMO_VERSION={version}");

    // 服务器地址默认值：**只在「站内分发版」构建时注入**，公开版恒为空串。
    //
    // 为什么要有两个版本：老版本把服务器地址写死在客户端里，升级到新版后
    // 地址没了，已安装的用户要重新手填一遍。站内版把地址在编译期注入，
    // 老用户升级后地址仍然可用；而公开版（发到 GitHub 的那份）不含地址，
    // 源码与公开仓库里都不会出现真实地址。
    let default_base = env::var("CLASSMEMO_DEFAULT_BASE").unwrap_or_default();
    println!("cargo:rerun-if-env-changed=CLASSMEMO_DEFAULT_BASE");
    println!("cargo:rustc-env=CLASSMEMO_DEFAULT_BASE={default_base}");

    tauri_build::build()
}
