# Build the Android app through an ASCII mirror.
#
# AGP can compile from a non-ASCII path with overridePathCheck, but its test
# worker still fails to load test classes from Chinese paths on Windows.
# Keep the source in the repo and build from a temporary pure-ASCII copy.
$ErrorActionPreference = 'Stop'

$repo = if ($env:CLASSMEMO_REPO_ROOT) {
    (Resolve-Path $env:CLASSMEMO_REPO_ROOT).Path
} else {
    (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
}
$src = (Resolve-Path (Join-Path $repo 'apps\android')).Path
$mirrorRoot = if ($env:CLASSMEMO_ANDROID_BUILD_DIR) { $env:CLASSMEMO_ANDROID_BUILD_DIR } else { 'C:\b' }
$mirror = Join-Path $mirrorRoot ("memo-android-build-" + $PID)
$jdk = if ($env:CLASSMEMO_JDK) { $env:CLASSMEMO_JDK } else { 'C:\b\android\jdk' }
$sdk = if ($env:CLASSMEMO_ANDROID_SDK) { $env:CLASSMEMO_ANDROID_SDK } else { 'C:\b\android\sdk' }
$gradleHome = if ($env:CLASSMEMO_GRADLE_HOME) { $env:CLASSMEMO_GRADLE_HOME } else { 'C:\b\android\gradle-home' }

if (-not (Test-Path (Join-Path $jdk 'bin\java.exe'))) { throw "JDK not found: $jdk" }
if (-not (Test-Path (Join-Path $sdk 'platforms\android-35'))) { throw "Android SDK 35 not found: $sdk" }

$env:JAVA_HOME = $jdk
$env:ANDROID_HOME = $sdk
$env:ANDROID_SDK_ROOT = $sdk
$env:GRADLE_USER_HOME = $gradleHome
$env:Path = (Join-Path $jdk 'bin') + ';' + $env:Path

New-Item -ItemType Directory -Force -Path $mirror | Out-Null
& robocopy $src $mirror /E /XD build .gradle .idea /NFL /NDL /NJH /NJS /NP | Out-Null
if ($LASTEXITCODE -ge 8) { throw "robocopy failed ($LASTEXITCODE)" }
$sdkForGradle = $sdk -replace '\\', '\\'
[System.IO.File]::WriteAllText(
    (Join-Path $mirror 'local.properties'),
    "sdk.dir=$sdkForGradle`n",
    (New-Object System.Text.UTF8Encoding($false))
)

Push-Location $mirror
try {
    $gradleArgs = @(':app:testDebugUnitTest', ':app:lintRelease', ':app:assembleRelease', '--no-daemon')
    if ($env:CLASSMEMO_GRADLE_OFFLINE -eq '1') { $gradleArgs += '--offline' }
    & .\gradlew.bat @gradleArgs
    if ($LASTEXITCODE -ne 0) { throw "Android build failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
}

$buildFile = Get-Content (Join-Path $src 'app\build.gradle.kts') -Raw
$version = ([regex]::Match($buildFile, 'versionName\s*=\s*"([^"]+)"')).Groups[1].Value
if (-not $version) { throw 'Could not read versionName' }

$apk = Join-Path $mirror 'app\build\outputs\apk\release\app-release.apk'
if (-not (Test-Path $apk)) { throw "APK not found: $apk" }
$dist = Join-Path $src 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$apkName = "ClassMemo-Android-$version.apk"
$outApk = Join-Path $dist $apkName
Copy-Item $apk $outApk -Force
$hash = (Get-FileHash $outApk -Algorithm SHA256).Hash.ToLowerInvariant()
$mb = (Get-Item $outApk).Length / 1MB
$sizeText = [string]::Format([System.Globalization.CultureInfo]::InvariantCulture, '{0:N1} MB', $mb)

$manifestDir = Join-Path $repo 'apps\web\public\downloads'
New-Item -ItemType Directory -Force -Path $manifestDir | Out-Null
$manifest = [ordered]@{
    version = $version
    date = (Get-Date -Format 'yyyy-MM-dd')
    url = "/downloads/$apkName"
    size = $sizeText
    sha256 = $hash
} | ConvertTo-Json
[System.IO.File]::WriteAllText(
    (Join-Path $manifestDir 'android.json'),
    $manifest,
    (New-Object System.Text.UTF8Encoding($false))
)

Write-Host "Android $version build done"
Write-Host "  APK: $outApk ($sizeText)"
Write-Host "  SHA256: $hash"
Write-Host "  Manifest: apps/web/public/downloads/android.json"
Write-Host "  Build mirror: $mirror (safe to delete after inspecting logs)"
