$ErrorActionPreference = 'Stop'

$src = if ($env:CLASSMEMO_SRC) { $env:CLASSMEMO_SRC } else { Join-Path $PSScriptRoot '.' }
$buildDir = if ($env:CLASSMEMO_BUILD_DIR) { $env:CLASSMEMO_BUILD_DIR } else { 'C:\b\classmemo-desktop-build-3619' }
$cargo = if ($env:CLASSMEMO_CARGO_BIN) { Join-Path $env:CLASSMEMO_CARGO_BIN 'cargo.exe' } else { 'cargo' }
$targetDir = if ($env:CLASSMEMO_TARGET_DIR) { $env:CLASSMEMO_TARGET_DIR } else { 'C:\b\cargo-target' }
$buildTools = if ($env:CLASSMEMO_BUILDTOOLS) { $env:CLASSMEMO_BUILDTOOLS } else { 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools' }
$runDir = if ($env:CLASSMEMO_RUN_DIR) { $env:CLASSMEMO_RUN_DIR } else { 'C:\b' }
$nsisDir = if ($env:CLASSMEMO_NSIS_DIR) { $env:CLASSMEMO_NSIS_DIR } else { 'C:\b\tools\nsis\nsis-3.13' }
$triple = 'x86_64-pc-windows-msvc'
$version = (Get-Content (Join-Path $src '..\..\version.json') -Raw | ConvertFrom-Json).version

& node (Join-Path $src '..\..\scripts\set-version.mjs')
if ($LASTEXITCODE -ne 0) { throw 'version check failed' }

& pnpm --dir (Join-Path $src 'ui') build
if ($LASTEXITCODE -ne 0) { throw 'desktop ui build failed' }

$mirror = Join-Path $buildDir 'apps\desktop'
$mirrorTauri = Join-Path $mirror 'src-tauri'
$mirrorUi = Join-Path $mirror 'ui'
New-Item -ItemType Directory -Force -Path $mirrorTauri, $mirrorUi | Out-Null
& robocopy (Join-Path $src 'src-tauri') $mirrorTauri /E /XD target .cargo gen /NFL /NDL /NJH /NJS /NP | Out-Null
if ($LASTEXITCODE -ge 8) { throw 'robocopy desktop sources failed' }
& robocopy (Join-Path $src 'ui\dist') (Join-Path $mirrorUi 'dist') /E /NFL /NDL /NJH /NJS /NP | Out-Null
if ($LASTEXITCODE -ge 8) { throw 'robocopy desktop ui failed' }
Copy-Item (Join-Path $src '..\..\version.json') (Join-Path $buildDir 'version.json') -Force

$vcvars = Join-Path $buildTools 'VC\Auxiliary\Build\vcvars64.bat'
if (-not (Test-Path $vcvars)) { throw "vcvars64.bat not found: $vcvars" }
$env:CARGO_TARGET_DIR = $targetDir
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
if (-not (Test-Path $exe)) { $exe = Join-Path $targetDir 'release\classmemo-desktop.exe'; $releaseDir = Join-Path $targetDir 'release' }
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
