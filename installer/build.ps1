#requires -Version 7
<#
.SYNOPSIS
Build the release executables and the per-user Windows installer.

.DESCRIPTION
Runs `cargo build --release --locked`, then compiles installer\ClaudeSwitch.iss with
Inno Setup 6. The version comes from Cargo.toml [package] version and becomes both the
installer's metadata and its output name: dist\ClaudeSwitch-v<version>-win-x64.exe.

ISCC.exe is located from -Iscc, $env:ISCC_EXE, PATH, or the default per-user install
locations. No files are installed or launched by this script.
#>
param(
    [string]$Iscc = ''
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $version = ([regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version\s*=\s*"([^"]+)"')).Groups[1].Value
    if (-not $version) { throw 'Could not read [package] version from Cargo.toml' }

    if (-not $Iscc) { $Iscc = $env:ISCC_EXE }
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
            if ($candidate -and (Test-Path -LiteralPath $candidate)) { $Iscc = $candidate; break }
        }
    }
    if (-not $Iscc -or -not (Test-Path -LiteralPath $Iscc)) {
        throw 'ISCC.exe (Inno Setup 6) was not found. Install Inno Setup or pass -Iscc / set ISCC_EXE.'
    }

    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'release build failed' }

    & $Iscc "/DAppVersion=$version" (Join-Path $PSScriptRoot 'ClaudeSwitch.iss')
    if ($LASTEXITCODE -ne 0) { throw 'installer compilation failed' }

    $name = "ClaudeSwitch-v$version-win-x64.exe"
    $artifact = Join-Path $root "dist\$name"
    if (-not (Test-Path -LiteralPath $artifact)) { throw "installer was not produced: $artifact" }
    $file = Get-Item -LiteralPath $artifact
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