# 构建脚本（Windows 本机）
#
# 本机没有 Visual Studio / MSVC 链接器，所以用 GNU 工具链。
# rustup 自带的 MinGW 缺 cc1（编不了 SQLite 之类的 C 代码），
# 因此指向单独装的完整 MinGW-w64。
#
# 另外：MinGW 的 ld 无法把产物写到含中文的路径下，
# 所以 CARGO_TARGET_DIR 指向纯 ASCII 目录。

$ErrorActionPreference = 'Stop'

# Version single source: <repo>/version.json.
# Verify every literal copy matches before building, so a stale installer
# version can never slip through. Change version with:
#   node scripts/set-version.mjs 3.2.0
# NOTE: keep this block ASCII-only -- PowerShell 5.1 reads this file as ANSI
# when it has no BOM, and non-ASCII string literals break parsing.
$node = Get-Command node -ErrorAction SilentlyContinue
if ($node) {
    node "$PSScriptRoot\scripts\set-version.mjs"
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} else {
    Write-Host '[warn] node not found, skip version consistency check'
}

$env:Path = "$env:USERPROFILE\.cargo\bin;C:\Users\<user>\.cargo-target\mingw64\mingw64\bin;$env:Path"
$env:CARGO_TARGET_DIR = 'C:\Users\<user>\.cargo-target\classmemo'

# 完整 MinGW 优先；没有就退回 rustup 自带的（编不了 C 代码，但纯 Rust 项目够用）
$mingw = 'C:\Users\<user>\.cargo-target\mingw64\mingw64\bin'
if (Test-Path "$mingw\gcc.exe") {
    $env:CC_x86_64_pc_windows_gnu = "$mingw\gcc.exe"
    $env:AR_x86_64_pc_windows_gnu = "$mingw\ar.exe"
    $env:CXX_x86_64_pc_windows_gnu = "$mingw\g++.exe"
} else {
    $sc = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained"
    $env:CC_x86_64_pc_windows_gnu = "$sc\x86_64-w64-mingw32-gcc.exe"
}

cargo @args
exit $LASTEXITCODE
