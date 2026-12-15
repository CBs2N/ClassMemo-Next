# 桌面端双变体构建：站内分发版（预置服务器地址）+ 公开版（不含地址）。
#
# 为什么分两个版本：旧版把服务器地址写死在客户端里，升级后地址没了，
# 已安装的用户要重新手填一遍。站内版在编译期注入地址，老用户升级即用；
# 公开版（发到 GitHub 的那份）不含地址，源码与公开仓库里都不出现真实地址。
#
# 用法：
#   $env:CLASSMEMO_SITE_BASE = "https://example.com"
#   powershell -ExecutionPolicy Bypass -File scripts/build-desktop-dual.ps1

$ErrorActionPreference = 'Stop'

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$inner = Join-Path $repo 'apps\desktop\build-desktop.ps1'
$dist = Join-Path $repo 'apps\desktop\dist'
$distSite = Join-Path $repo 'apps\desktop\dist-site'
$version = (Get-Content (Join-Path $repo 'version.json') -Raw | ConvertFrom-Json).version

$siteBase = if ($env:CLASSMEMO_SITE_BASE) { $env:CLASSMEMO_SITE_BASE.Trim().TrimEnd('/') } else { '' }
if (-not $siteBase) {
    throw 'CLASSMEMO_SITE_BASE 未设置：站内分发版必须知道要预置的服务器地址'
}

function Invoke-DesktopBuild([string]$DefaultBase) {
    $env:CLASSMEMO_DEFAULT_BASE = $DefaultBase
    & powershell -NoProfile -ExecutionPolicy Bypass -File $inner
    if ($LASTEXITCODE -ne 0) { throw "desktop build failed ($LASTEXITCODE)" }
}

Write-Host '=== 站内分发版（预置服务器地址）==='
Invoke-DesktopBuild $siteBase
New-Item -ItemType Directory -Force -Path $distSite | Out-Null
foreach ($name in @("ClassMemo-Setup-$version.exe", "ClassMemo-Desktop-$version-portable.zip")) {
    $built = Join-Path $dist $name
    if (-not (Test-Path $built)) { throw "站内版缺少产物: $name" }
    Move-Item $built (Join-Path $distSite $name) -Force
}

Write-Host '=== 公开版（不含服务器地址）==='
Invoke-DesktopBuild ''
Remove-Item Env:CLASSMEMO_DEFAULT_BASE -ErrorAction SilentlyContinue

Write-Host "public variant: $dist"
Write-Host "site variant:   $distSite"
