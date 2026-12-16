# Build Android from an ASCII-safe workspace mirror without copying signing files.
$ErrorActionPreference = 'Stop'

$repo = if ($env:CLASSMEMO_REPO_ROOT) {
    (Resolve-Path $env:CLASSMEMO_REPO_ROOT).Path
} else {
    (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
}
$src = (Resolve-Path (Join-Path $repo 'apps\android')).Path
$mirrorRoot = if ($env:CLASSMEMO_ANDROID_BUILD_DIR) {
    $env:CLASSMEMO_ANDROID_BUILD_DIR
} else {
    Join-Path $repo 'build\android'
}
$mirror = Join-Path $mirrorRoot ("mirror-" + $PID)
$jdk = if ($env:CLASSMEMO_JDK) {
    $env:CLASSMEMO_JDK
} elseif ($env:JAVA_HOME) {
    $env:JAVA_HOME
} else {
    Join-Path $repo 'tools\android\jdk'
}
$sdk = if ($env:CLASSMEMO_ANDROID_SDK) {
    $env:CLASSMEMO_ANDROID_SDK
} elseif ($env:ANDROID_HOME) {
    $env:ANDROID_HOME
} else {
    Join-Path $repo 'tools\android\sdk'
}
$gradleHome = if ($env:CLASSMEMO_GRADLE_HOME) {
    $env:CLASSMEMO_GRADLE_HOME
} else {
    Join-Path $repo 'build\android\gradle-home'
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

if (-not (Test-Path (Join-Path $jdk 'bin\java.exe'))) { throw "JDK not found: $jdk" }
if (-not (Test-Path (Join-Path $sdk 'platforms\android-35'))) { throw "Android SDK 35 not found: $sdk" }
$apksigner = Get-ChildItem (Join-Path $sdk 'build-tools') -Recurse -Filter 'apksigner.bat' -ErrorAction SilentlyContinue |
    Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
if (-not $apksigner) { throw "apksigner.bat not found under Android SDK build-tools: $sdk" }

& node (Join-Path $repo 'scripts\set-version.mjs')
if ($LASTEXITCODE -ne 0) { throw 'version check failed' }

$signingFile = Join-Path $src 'keystore.properties'
if (-not (Test-Path $signingFile -PathType Leaf)) {
    throw 'Release signing is required: apps/android/keystore.properties is missing'
}
$signing = @{}
foreach ($line in Get-Content $signingFile) {
    $trimmed = $line.Trim()
    if (-not $trimmed -or $trimmed.StartsWith('#') -or $trimmed.StartsWith('!')) { continue }
    $separator = $trimmed.IndexOf('=')
    if ($separator -lt 1) { continue }
    $signing[$trimmed.Substring(0, $separator).Trim()] = $trimmed.Substring($separator + 1).Trim()
}
foreach ($key in @('storeFile', 'storePassword', 'keyAlias', 'keyPassword')) {
    if (-not $signing.ContainsKey($key) -or -not $signing[$key]) {
        throw "Release signing property is missing: $key"
    }
}
$keystore = if ([System.IO.Path]::IsPathRooted($signing.storeFile)) {
    $signing.storeFile
} else {
    Join-Path $src $signing.storeFile
}
if (-not (Test-Path $keystore -PathType Leaf)) { throw 'Release keystore does not exist' }

$signingEnvironment = [ordered]@{
    CLASSMEMO_ANDROID_KEYSTORE = $keystore
    CLASSMEMO_ANDROID_STORE_PASSWORD = $signing.storePassword
    CLASSMEMO_ANDROID_KEY_ALIAS = $signing.keyAlias
    CLASSMEMO_ANDROID_KEY_PASSWORD = $signing.keyPassword
}
$previousEnvironment = @{}
foreach ($name in $signingEnvironment.Keys) {
    $previousEnvironment[$name] = [System.Environment]::GetEnvironmentVariable($name, 'Process')
    [System.Environment]::SetEnvironmentVariable($name, $signingEnvironment[$name], 'Process')
}

$env:JAVA_HOME = $jdk
$env:ANDROID_HOME = $sdk
$env:ANDROID_SDK_ROOT = $sdk
$env:GRADLE_USER_HOME = $gradleHome
$env:Path = (Join-Path $jdk 'bin') + ';' + $env:Path

$locationPushed = $false
$mirrorPhysical = $mirror
try {
    New-Item -ItemType Directory -Force -Path $mirror, $gradleHome | Out-Null
    $mirrorRoot = (Resolve-Path $mirrorRoot).Path
    $gradleHome = (Resolve-Path $gradleHome).Path
    $mirrorPhysical = Join-Path $mirrorRoot ("mirror-" + $PID)
    $asciiMirrorRoot = Get-AsciiRoot $mirrorRoot
    $mirror = Join-Path $asciiMirrorRoot ("mirror-" + $PID)

    $rootPrefix = $mirrorRoot.TrimEnd('\') + '\'
    if ($gradleHome -eq $mirrorRoot) {
        $gradleHome = $asciiMirrorRoot
    } elseif ($gradleHome.StartsWith($rootPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
        $relativeCache = $gradleHome.Substring($rootPrefix.Length)
        $gradleHome = Join-Path $asciiMirrorRoot $relativeCache
    } else {
        $gradleHome = Get-AsciiRoot $gradleHome
    }
    $env:GRADLE_USER_HOME = $gradleHome

    & robocopy $src $mirror /MIR /XD build .gradle .idea dist keystore `
        /XF keystore.properties local.properties *.jks *.keystore *.p12 *.pfx .env .env.* *.env *.env.* `
        /NFL /NDL /NJH /NJS /NP | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "robocopy failed ($LASTEXITCODE)" }

    $sdkForGradle = $sdk.Replace('\', '/')
    [System.IO.File]::WriteAllText(
        (Join-Path $mirror 'local.properties'),
        "sdk.dir=$sdkForGradle`n",
        (New-Object System.Text.UTF8Encoding($false))
    )

    Push-Location $mirror
    $locationPushed = $true
    $gradleArgs = @(':app:testDebugUnitTest', ':app:lintRelease', ':app:assembleRelease', '--no-daemon')
    # 站内分发版预置服务器地址；公开版不传（编译期默认值为空串）
    if ($env:CLASSMEMO_DEFAULT_BASE) { $gradleArgs += "-Pclassmemo.defaultBase=$($env:CLASSMEMO_DEFAULT_BASE)" }
    if ($env:CLASSMEMO_GRADLE_OFFLINE -eq '1') { $gradleArgs += '--offline' }
    & .\gradlew.bat @gradleArgs
    if ($LASTEXITCODE -ne 0) { throw "Android build failed ($LASTEXITCODE)" }
    Pop-Location
    $locationPushed = $false

    $version = (Get-Content (Join-Path $repo 'version.json') -Raw | ConvertFrom-Json).version
    $apk = Join-Path $mirror 'app\build\outputs\apk\release\app-release.apk'
    if (-not (Test-Path $apk -PathType Leaf)) { throw "APK not found: $apk" }
    & $apksigner verify --verbose --print-certs $apk
    if ($LASTEXITCODE -ne 0) { throw 'APK signature/certificate verification failed' }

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
    Copy-Item $apk (Join-Path $manifestDir $apkName) -Force
    $manifest = [ordered]@{
        version = $version
        date = (Get-Date -Format 'yyyy-MM-dd')
        url = "/downloads/$apkName"
        size = $sizeText
        sha256 = $hash
    } | ConvertTo-Json -Compress
    # ConvertTo-Json 默认是 4 空格缩进 + 冒号后两个空格 + CRLF，与 prettier 口径不一致，
    # 会让 pre-commit 的 prettier --check 拦下；统一交给 normalize-json.mjs 归一。
    $manifest | node (Join-Path $repo 'scripts\normalize-json.mjs') (Join-Path $manifestDir 'android.json')

    # The Web bundle must be built only after its APK and manifest are current.
    & pnpm --dir (Join-Path $repo 'apps\web') build
    if ($LASTEXITCODE -ne 0) { throw 'Web build failed after Android packaging' }

    Write-Host "Android $version build done"
    Write-Host "  APK: $outApk ($sizeText)"
    Write-Host "  SHA256: $hash"
    Write-Host '  Web APK and manifest copied; Web build complete'
} finally {
    try {
        if ($locationPushed) { Pop-Location }
        if (Test-Path $mirrorPhysical) { Remove-Item $mirrorPhysical -Recurse -Force }
    } finally {
        try {
            foreach ($name in $previousEnvironment.Keys) {
                $value = $previousEnvironment[$name]
                if ($null -eq $value) {
                    Remove-Item "Env:$name" -ErrorAction SilentlyContinue
                } else {
                    [System.Environment]::SetEnvironmentVariable($name, $value, 'Process')
                }
            }
        } finally {
            Remove-AsciiMappings
        }
    }
}
