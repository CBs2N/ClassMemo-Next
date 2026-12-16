# 打服务器部署包：源码 + 站内版前端产物。
#
# 与「公开版」的区别：站内分发版预置了服务器地址，老用户升级后不用重新填写；
# 公开版（发 GitHub 的那份）不含地址。两者是不同二进制，哈希不同，不能混用。
#
# 用法：
#   powershell -ExecutionPolicy Bypass -File scripts/make-server-package.ps1

$ErrorActionPreference = 'Stop'
$OutputEncoding = [System.Text.UTF8Encoding]::new($false)

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$version = (Get-Content (Join-Path $repo 'version.json') -Raw | ConvertFrom-Json).version
$dist = Join-Path $repo 'apps\desktop\dist'
$distSite = Join-Path $repo 'apps\desktop\dist-site'
$apkDist = Join-Path $repo 'apps\android\dist'
$apkSite = Join-Path $repo 'apps\android\dist-site'
$webDist = Join-Path $repo 'apps\web\dist'
$webDownloads = Join-Path $webDist 'downloads'

$setupName = "ClassMemo-Setup-$version.exe"
$portableName = "ClassMemo-Desktop-$version-portable.zip"
$apkName = "ClassMemo-Android-$version.apk"

foreach ($path in @((Join-Path $distSite $setupName), (Join-Path $distSite $portableName), (Join-Path $apkSite $apkName))) {
    if (-not (Test-Path $path)) {
        throw "缺少站内版产物：$path（先跑 build-desktop-dual.ps1 与 build-android-dual.ps1）"
    }
}

New-Item -ItemType Directory -Force -Path $webDownloads | Out-Null
# 站内版产物进前端 dist：服务器上 /downloads/* 直接由这里提供
Copy-Item (Join-Path $distSite $setupName) (Join-Path $webDownloads $setupName) -Force
Copy-Item (Join-Path $distSite $portableName) (Join-Path $webDownloads $portableName) -Force
Copy-Item (Join-Path $apkSite $apkName) (Join-Path $webDownloads $apkName) -Force

function Get-Sha256([string]$path) {
    return (Get-FileHash $path -Algorithm SHA256).Hash.ToLowerInvariant()
}
function Get-SizeText([string]$path) {
    return ('{0:N1} MB' -f ((Get-Item $path).Length / 1MB))
}

# 清单里的哈希必须与站内版产物一致：服务端会按实际文件现算校验值
$androidManifest = [ordered]@{
    version = $version
    date = (Get-Date -Format 'yyyy-MM-dd')
    url = "/downloads/$apkName"
    size = Get-SizeText (Join-Path $webDownloads $apkName)
    sha256 = Get-Sha256 (Join-Path $webDownloads $apkName)
}
# 归一到 prettier 口径（2 空格 / LF / 无 BOM）：Set-Content -Encoding UTF8 在 PS 5.1 会写 BOM，
# 且 ConvertTo-Json 的缩进与 prettier 不一致，两者都会让 pre-commit 钩子失败。
$androidManifest | ConvertTo-Json -Compress | node (Join-Path $repo 'scripts\normalize-json.mjs') (Join-Path $webDownloads 'android.json')
if ($LASTEXITCODE -ne 0) { throw 'Android manifest failed' }

$latestManifest = [ordered]@{
    version = $version
    date = (Get-Date -Format 'yyyy-MM-dd')
    installerUrl = "/downloads/$setupName"
    portableUrl = "/downloads/$portableName"
    notes = (Get-Content (Join-Path $repo 'apps\web\public\downloads\latest.json') -Raw -Encoding UTF8 | ConvertFrom-Json).notes
}
$latestManifest | ConvertTo-Json -Compress | node (Join-Path $repo 'scripts\normalize-json.mjs') (Join-Path $webDownloads 'latest.json')
if ($LASTEXITCODE -ne 0) { throw 'Desktop manifest failed' }

$outDir = Join-Path $repo 'target'
New-Item -ItemType Directory -Force -Path $outDir | Out-Null
$out = Join-Path $outDir "src-$version.tar.gz"
if (Test-Path $out) { Remove-Item $out -Force }
# 仅把当版客户端放进部署包，保留工作区内历史产物。
$exclude = @(Get-ChildItem $webDownloads -File | Where-Object {
    $_.Extension -in @('.apk', '.zip', '.exe') -and $_.Name -notin @($setupName, $portableName, $apkName)
} | ForEach-Object { "--exclude=apps/web/dist/downloads/$($_.Name)" })
& tar.exe -czf $out @exclude -C $repo Cargo.toml Cargo.lock version.json crates/memo-core crates/memo-server crates/memo-cli apps/web/dist
if ($LASTEXITCODE -ne 0) { throw "tar failed ($LASTEXITCODE)" }

Write-Host "server package: $out ($([math]::Round((Get-Item $out).Length/1MB,2)) MB)"
Write-Host '该包内的客户端产物是站内版（预置地址），与 GitHub Release 里的公开版哈希不同。'
