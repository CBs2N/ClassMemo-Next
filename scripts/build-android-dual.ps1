# Android 双变体构建：站内分发版（预置服务器地址）+ 公开版（不含地址）。
#
# 为什么分两个版本：旧版把服务器地址写死在 BuildConfig 里，升级后地址没了，
# 已安装的用户要重新手填一遍。站内版编译期带上地址，老用户升级即用；
# 公开版（发到 GitHub 的那份）不含地址，公开 APK 与公开仓库里都不出现真实地址。
#
# 用法：
#   $env:CLASSMEMO_SITE_BASE = "https://example.com"
#   powershell -ExecutionPolicy Bypass -File scripts/build-android-dual.ps1

$ErrorActionPreference = 'Stop'

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$inner = Join-Path $repo 'scripts\build-android.ps1'
$dist = Join-Path $repo 'apps\android\dist'
$distSite = Join-Path $repo 'apps\android\dist-site'
$version = (Get-Content (Join-Path $repo 'version.json') -Raw | ConvertFrom-Json).version
$apkName = "ClassMemo-Android-$version.apk"

$siteBase = if ($env:CLASSMEMO_SITE_BASE) { $env:CLASSMEMO_SITE_BASE.Trim().TrimEnd('/') } else { '' }
if (-not $siteBase) {
    throw 'CLASSMEMO_SITE_BASE 未设置：站内分发版必须知道要预置的服务器地址'
}

function Invoke-AndroidBuild([string]$DefaultBase) {
    $env:CLASSMEMO_DEFAULT_BASE = $DefaultBase
    & powershell -NoProfile -ExecutionPolicy Bypass -File $inner
    if ($LASTEXITCODE -ne 0) { throw "android build failed ($LASTEXITCODE)" }
}

Write-Host '=== 站内分发版（预置服务器地址）==='
Invoke-AndroidBuild $siteBase
New-Item -ItemType Directory -Force -Path $distSite | Out-Null
$siteApk = Join-Path $dist $apkName
if (-not (Test-Path $siteApk)) { throw "站内版缺少产物: $apkName" }
Move-Item $siteApk (Join-Path $distSite $apkName) -Force

Write-Host '=== 公开版（不含服务器地址）==='
Invoke-AndroidBuild ''
Remove-Item Env:CLASSMEMO_DEFAULT_BASE -ErrorAction SilentlyContinue
if (-not (Test-Path (Join-Path $dist $apkName))) { throw "公开版缺少产物: $apkName" }

Write-Host "public variant: $dist"
Write-Host "site variant:   $distSite"
