#requires -Version 7
<#
.SYNOPSIS
Build the release executable and the per-user Windows installer.

.DESCRIPTION
Reads the canonical numeric x.y.z version from Cargo.toml [package] and the single
machine-readable product/platform/architecture identity from release-identity.json
(the same file build.rs compiles into the app's update validator), runs
`cargo build --release --locked`, explicitly verifies the freshly built release
executable, then compiles installer\ClaudeSwitch.iss with Inno Setup 6.

The product name, platform and architecture are defined only in release-identity.json;
the version comes only from Cargo.toml. Both become the installer metadata and the fixed
artifact name: dist\<product_name>-v<version>-<windows_platform>-<windows_arch>.exe, e.g.
dist\ClaudeSwitch-v1.2.3-win-x64.exe. The `v` prefix belongs to the filename only and is
never written into version metadata or manifest version fields.

ISCC.exe is located from -Iscc, $env:ISCC_EXE, PATH, or the default per-user
install locations. No files are installed, signed, uploaded or launched by this
script, and it never writes the update manifest.
#>
param(
    [string]$Iscc = ''
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $root
try {
    # The package version is the single source of truth. Read only [package],
    # not a dependency's version line, and require canonical numeric x.y.z so it
    # can be passed straight into Inno's numeric VersionInfo fields.
    $cargoPath = Join-Path $root 'Cargo.toml'
    $cargoToml = Get-Content -LiteralPath $cargoPath -Raw
    $packageBlock = [regex]::Match($cargoToml, '(?ms)^\[package\]\s*\r?\n(.*?)(?=^\[|\z)')
    if (-not $packageBlock.Success) { throw 'Cannot find the [package] section in Cargo.toml' }
    $versionMatch = [regex]::Match($packageBlock.Value, '(?m)^version\s*=\s*"([^"]+)"\s*(?:#.*)?$')
    if (-not $versionMatch.Success) { throw 'Cannot read [package] version from Cargo.toml' }
    $version = $versionMatch.Groups[1].Value
    if ($version -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') {
        throw "Version '$version' in Cargo.toml is not canonical numeric x.y.z (needed for installer metadata)"
    }

    # release-identity.json is the only definition of the product label, Windows platform
    # tag and architecture tag. build.rs reads the same file for runtime update validation
    # and PE VERSIONINFO; here we validate it before forwarding to ISCC /D defines. No
    # product/platform/architecture literal is repeated in the Inno script or artifact name.
    $identityPath = Join-Path $root 'release-identity.json'
    if (-not (Test-Path -LiteralPath $identityPath -PathType Leaf)) { throw "release identity missing: $identityPath" }
    $identity = Get-Content -LiteralPath $identityPath -Raw | ConvertFrom-Json
    if ([int]$identity.schema -ne 1) { throw "release-identity.json: expected schema 1" }
    $productName = [string]$identity.product_name
    $publisherName = [string]$identity.publisher
    $projectUrl = [string]$identity.project_url
    $executableName = [string]$identity.executable_name
    $windowsPlatform = [string]$identity.windows_platform
    $windowsArch = [string]$identity.windows_arch
    $manifestPlatform = [string]$identity.manifest_platform
    if ($productName -cnotmatch '^[A-Za-z0-9](?:[A-Za-z0-9.-]*[A-Za-z0-9])?$') {
        throw "release-identity.json: product_name '$productName' must use ASCII letters/digits/'.'/'-' only, with no spaces, underscores or trailing punctuation"
    }
    if ($executableName -cne "$productName.exe") { throw "release-identity.json: executable_name must be $productName.exe" }
    if ($publisherName -cnotmatch '^[A-Za-z0-9][A-Za-z0-9 .&-]*$') { throw "release-identity.json: publisher '$publisherName' is not a safe metadata value" }
    if ($projectUrl -cnotmatch '^https://[A-Za-z0-9.-]+(?::[0-9]+)?(?:/[A-Za-z0-9._~/-]*)?$') { throw "release-identity.json: project_url must be an absolute HTTPS URL without query, fragment or whitespace" }
    if ($windowsPlatform -cne 'win') { throw "release-identity.json: Windows x64 installer requires windows_platform='win' (got '$windowsPlatform')" }
    if ($windowsArch -cne 'x64') { throw "release-identity.json: Windows installer requires windows_arch='x64' (got '$windowsArch')" }
    if ($manifestPlatform -cne 'windows-x64') { throw "release-identity.json: update manifest platform id must be 'windows-x64' (got '$manifestPlatform')" }

    if ($Iscc) {
        if (-not (Test-Path -LiteralPath $Iscc -PathType Leaf)) { throw "ISCC not found at -Iscc path: $Iscc" }
        $Iscc = (Resolve-Path -LiteralPath $Iscc).Path
    }
    if (-not $Iscc -and $env:ISCC_EXE) {
        if (-not (Test-Path -LiteralPath $env:ISCC_EXE -PathType Leaf)) { throw "ISCC_EXE does not point to a file: $env:ISCC_EXE" }
        $Iscc = $env:ISCC_EXE
    }
    if (-not $Iscc) {
        $fromPath = Get-Command iscc.exe -ErrorAction SilentlyContinue
        if ($fromPath) { $Iscc = $fromPath.Source }
    }
    if (-not $Iscc) {
        foreach ($candidate in @(
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
            "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
            "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
            "$env:USERPROFILE\InnoSetup6\ISCC.exe"
        )) {
            if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf)) { $Iscc = $candidate; break }
        }
    }
    if (-not $Iscc) {
        throw 'ISCC.exe (Inno Setup 6) was not found. Install Inno Setup or pass -Iscc / set ISCC_EXE.'
    }

    $issPath = Join-Path $PSScriptRoot 'ClaudeSwitch.iss'
    if (-not (Test-Path -LiteralPath $issPath -PathType Leaf)) { throw "installer script missing: $issPath" }

    # Step 1: locked release build. Cargo owns freshness (a no-op rebuild may
    # restore a cached artifact with its original mtime), so success is proven
    # by its non-zero-safe exit status plus the explicit release exe existence
    # and non-empty checks below before ISCC may package it.
    $releaseExe = Join-Path $root "target\release\$executableName"
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "release build failed with exit code $LASTEXITCODE" }
    if (-not (Test-Path -LiteralPath $releaseExe -PathType Leaf)) { throw "release executable missing after build: $releaseExe" }
    $builtExe = Get-Item -LiteralPath $releaseExe
    if ($builtExe.Length -le 0) { throw "release executable is empty: $releaseExe" }

    # Step 2: compile the installer with the version from Cargo.toml and the identity
    # from release-identity.json. The version is passed without any filename-only `v`.
    $compileStarted = [DateTime]::UtcNow
    & $Iscc "/DAppVersion=$version" "/DProductName=$productName" "/DAppExeName=$executableName" "/DPublisherName=$publisherName" "/DProjectUrl=$projectUrl" "/DWindowsPlatform=$windowsPlatform" "/DWindowsArch=$windowsArch" $issPath
    if ($LASTEXITCODE -ne 0) { throw "installer compilation failed with exit code $LASTEXITCODE" }

    # Step 3: derive the expected fixed-rule name from the same inputs, prove the installer
    # exists and was written by this compilation, then fingerprint exactly those final bytes.
    $name = "$productName-v$version-$windowsPlatform-$windowsArch.exe"
    $artifact = Join-Path $root "dist\$name"
    if (-not (Test-Path -LiteralPath $artifact -PathType Leaf)) { throw "installer was not produced: $artifact" }
    $file = Get-Item -LiteralPath $artifact
    if ($file.Length -le 0) { throw "installer is empty: $artifact" }
    if ($file.LastWriteTimeUtc -lt $compileStarted.AddSeconds(-1)) {
        throw "installer was not written by this compilation: $artifact ($($file.LastWriteTimeUtc.ToString('o')))"
    }
    $hash = (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
    [pscustomobject]@{
        Version  = $version
        Path     = $file.FullName
        Size     = $file.Length
        SHA256   = $hash
        Modified = $file.LastWriteTime
    } | Format-List
} finally {
    Pop-Location
}
