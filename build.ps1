﻿# Windows Cargo wrapper. All generated files stay inside the workspace by default.
# Keep this file ASCII-only: PowerShell 5.1 misreads UTF-8 files without a BOM.
$ErrorActionPreference = 'Stop'

$node = Get-Command node -ErrorAction SilentlyContinue
if (-not $node) { throw 'node is required for the version consistency check' }
node "$PSScriptRoot\scripts\set-version.mjs"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$target = if ($env:CLASSMEMO_TARGET_DIR) {
    $env:CLASSMEMO_TARGET_DIR
} else {
    Join-Path $PSScriptRoot 'target\cargo'
}
New-Item -ItemType Directory -Force -Path $target | Out-Null
$env:CARGO_TARGET_DIR = $target

if ($env:USERPROFILE) {
    $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
}
$mingw = if ($env:CLASSMEMO_MINGW_BIN) {
    $env:CLASSMEMO_MINGW_BIN
} else {
    Join-Path $PSScriptRoot 'tools\mingw64\bin'
}
if (Test-Path "$mingw\gcc.exe") {
    $env:Path = "$mingw;$env:Path"
    $env:CC_x86_64_pc_windows_gnu = "$mingw\gcc.exe"
    $env:AR_x86_64_pc_windows_gnu = "$mingw\ar.exe"
    $env:CXX_x86_64_pc_windows_gnu = "$mingw\g++.exe"
} else {
    $sc = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained"
    if (Test-Path "$sc\x86_64-w64-mingw32-gcc.exe") {
        $env:CC_x86_64_pc_windows_gnu = "$sc\x86_64-w64-mingw32-gcc.exe"
    }
}

cargo @args
exit $LASTEXITCODE
