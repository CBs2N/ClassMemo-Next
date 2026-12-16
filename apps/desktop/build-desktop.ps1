$ErrorActionPreference = 'Stop'

$src = (Resolve-Path $PSScriptRoot).Path
$repo = (Resolve-Path (Join-Path $src '..\..')).Path
$buildDir = if ($env:CLASSMEMO_BUILD_DIR) {
    $env:CLASSMEMO_BUILD_DIR
} else {
    Join-Path $repo 'build\desktop'
}
$cargo = if ($env:CLASSMEMO_CARGO_BIN) {
    Join-Path $env:CLASSMEMO_CARGO_BIN 'cargo.exe'
} else {
    'cargo'
}
$targetDir = if ($env:CLASSMEMO_TARGET_DIR) {
    $env:CLASSMEMO_TARGET_DIR
} else {
    Join-Path $repo 'target\desktop'
}
$defaultBuildTools = if (${env:ProgramFiles(x86)}) {
    Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\2022\BuildTools'
} else {
    'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools'
}
$buildTools = if ($env:CLASSMEMO_BUILDTOOLS) { $env:CLASSMEMO_BUILDTOOLS } else { $defaultBuildTools }
$nsisDir = if ($env:CLASSMEMO_NSIS_DIR) {
    $env:CLASSMEMO_NSIS_DIR
} else {
    Join-Path $repo 'tools\nsis\nsis-3.13'
}

$script:substDrives = @()
$script:asciiRoots = @{}
function Get-AsciiRoot([string]$PhysicalRoot) {
    if ($PhysicalRoot -notmatch '[^\x00-\x7F]') { return $PhysicalRoot }
    if ($script:asciiRoots.ContainsKey($PhysicalRoot)) { return $script:asciiRoots[$PhysicalRoot] }

    # 有界选择 Z..D；只登记本脚本成功创建的映射，finally 不碰用户已有盘符。
    foreach ($letter in [char[]]'ZYXWVUTSRQPONMLKJIHGFED') {
        $drive = '{0}:' -f $letter
        if (Test-Path ($drive + '\')) { continue }
        & subst.exe $drive $PhysicalRoot | Out-Null
        if ($LASTEXITCODE -eq 0) {
            $script:substDrives += $drive
            $script:asciiRoots[$PhysicalRoot] = $drive + '\'
            return $script:asciiRoots[$PhysicalRoot]
        }
    }
    throw "No free drive letter can map the non-ASCII build root: $PhysicalRoot"
}

function Remove-AsciiMappings {
    $failed = $false
    for ($index = $script:substDrives.Count - 1; $index -ge 0; $index--) {
        $drive = $script:substDrives[$index]
        $removed = $false
        for ($attempt = 0; $attempt -lt 3 -and -not $removed; $attempt++) {
            & subst.exe $drive /D | Out-Null
            $removed = $LASTEXITCODE -eq 0
            if (-not $removed) { Start-Sleep -Milliseconds 200 }
        }
        if (-not $removed) { $failed = $true }
    }
    if ($failed) { throw 'Failed to remove one or more temporary subst drives' }
}

$triple = 'x86_64-pc-windows-msvc'
$version = (Get-Content (Join-Path $repo 'version.json') -Raw | ConvertFrom-Json).version

try {
    New-Item -ItemType Directory -Force -Path $buildDir, $targetDir | Out-Null
    $buildDir = (Resolve-Path $buildDir).Path
    $targetDir = (Resolve-Path $targetDir).Path
    & node (Join-Path $repo 'scripts\set-version.mjs')
if ($LASTEXITCODE -ne 0) { throw 'version check failed' }

& pnpm --dir (Join-Path $src 'ui') build
if ($LASTEXITCODE -ne 0) { throw 'desktop ui build failed' }

$buildRoot = Get-AsciiRoot $buildDir
$targetDir = Get-AsciiRoot $targetDir
$mirror = Join-Path $buildRoot 'apps\desktop'
$mirrorTauri = Join-Path $mirror 'src-tauri'
$mirrorUi = Join-Path $mirror 'ui'
New-Item -ItemType Directory -Force -Path $mirrorTauri, $mirrorUi | Out-Null
& robocopy (Join-Path $src 'src-tauri') $mirrorTauri /MIR /XD target .cargo gen /NFL /NDL /NJH /NJS /NP | Out-Null
if ($LASTEXITCODE -ge 8) { throw 'robocopy desktop sources failed' }
& robocopy (Join-Path $src 'ui\dist') (Join-Path $mirrorUi 'dist') /MIR /NFL /NDL /NJH /NJS /NP | Out-Null
if ($LASTEXITCODE -ge 8) { throw 'robocopy desktop ui failed' }
Copy-Item (Join-Path $repo 'version.json') (Join-Path $buildDir 'version.json') -Force

$vcvars = Join-Path $buildTools 'VC\Auxiliary\Build\vcvars64.bat'
if (-not (Test-Path $vcvars)) { throw "vcvars64.bat not found: $vcvars" }
$env:CARGO_TARGET_DIR = $targetDir
# Windows SDK resource compiler: the tauri-winres build script needs RC.EXE.
# vcvars64 does put it on PATH, but the build script still misses it on some
# setups, so name it explicitly. Without this a clean-cache rebuild fails.
$sdkRoot = if (${env:ProgramFiles(x86)}) { Join-Path ${env:ProgramFiles(x86)} 'Windows Kits' } else { 'C:\Program Files (x86)\Windows Kits' }
$rcExe = Get-ChildItem (Join-Path $sdkRoot '10\bin') -Directory -ErrorAction SilentlyContinue |
    Sort-Object Name -Descending |
    ForEach-Object { Join-Path $_.FullName 'x64\RC.EXE' } |
    Where-Object { Test-Path $_ } |
    Select-Object -First 1
if ($rcExe) { $env:RC = $rcExe }
$remap = @()
if ($env:USERPROFILE) { $remap += '--remap-path-prefix=' + $env:USERPROFILE + '=home' }
$remap += '--remap-path-prefix=' + $mirrorTauri + '=src-tauri'
$remap += '--remap-path-prefix=' + $buildRoot + '=workspace'
# CARGO_ENCODED_RUSTFLAGS 用单元分隔符切分，不会像 RUSTFLAGS 那样按空格切，
# 所以带空格的路径也能正确传给 rustc（带引号会被原样传过去，remap 就会失配）。
$env:CARGO_ENCODED_RUSTFLAGS = ($remap -join [char]0x1f)
Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
Push-Location $mirrorTauri
try {
    $command = '"' + $vcvars + '" >nul 2>&1 && "' + $cargo + '" +stable build --release --target ' + $triple + ' --features custom-protocol'
    & cmd.exe /d /s /c $command
    if ($LASTEXITCODE -ne 0) { throw 'cargo release build failed' }
} finally {
    Pop-Location
}

$releaseDir = Join-Path $targetDir "$triple\release"
$exe = Join-Path $releaseDir 'classmemo-desktop.exe'
if (-not (Test-Path $exe)) {
    $exe = Join-Path $targetDir 'release\classmemo-desktop.exe'
    $releaseDir = Join-Path $targetDir 'release'
}
if (-not (Test-Path $exe)) { throw 'classmemo-desktop.exe not found' }

$dist = Join-Path $src 'dist'
$portable = Join-Path $dist "ClassMemo-Desktop-$version"
New-Item -ItemType Directory -Force -Path $portable | Out-Null
Copy-Item $exe (Join-Path $portable 'ClassMemo.exe') -Force
Get-ChildItem $releaseDir -Filter '*.dll' | Copy-Item -Destination $portable -Force
$zip = Join-Path $dist "ClassMemo-Desktop-$version-portable.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path (Join-Path $portable '*') -DestinationPath $zip -CompressionLevel Optimal

$makensis = Join-Path $nsisDir 'makensis.exe'
if (-not (Test-Path $makensis)) { throw "makensis.exe not found: $makensis" }
Push-Location (Join-Path $src 'installer')
try {
    & $makensis /V2 setup.nsi
    if ($LASTEXITCODE -ne 0) { throw 'NSIS installer build failed' }
} finally {
    Pop-Location
}

$setup = Join-Path $dist "ClassMemo-Setup-$version.exe"
if (-not (Test-Path $setup)) { throw 'installer not found' }
    Write-Host "desktop build complete: $setup"
    Write-Host "portable build complete: $zip"
} finally {
    Remove-AsciiMappings
}
