#requires -Version 7
<#
.SYNOPSIS
Build the statically linked Linux x64 CLI executable and package it as a real .tar.gz archive.

.DESCRIPTION
Reads the canonical numeric x.y.z version from Cargo.toml [package] and the single
machine-readable product/platform/architecture identity from release-identity.json (the same
file build.rs compiles into the library and installer\build.ps1 forwards to ISCC).

The Linux artifact is named by the fixed all-platform rule
`<product_name>-v<version>-<platform>-<arch>.<archive extension>` and currently resolves to
dist/ClaudeSwitch-v1.2.3-linux-x64.tar.gz. The extension is the real distribution wrapper:
a gzip-compressed tar archive, not a renamed executable suffix. The only archive member is
the executable ELF named `ClaudeSwitch` (the product name, matching Cargo's binary target),
stored as a regular file with mode 0755, uid/gid 0 and the executable's mtime. The ELF is
checked before packaging: ELF64, little-endian, x86_64, ET_EXEC or ET_DYN, with PT_LOAD and
without PT_INTERP or PT_DYNAMIC (the self-contained musl static link).

The build is `cargo zigbuild --release --locked --offline --target x86_64-unknown-linux-musl`
on Windows: rustls/ring compiles C and assembly through cargo-zigbuild and zig 0.17.1.
Install the rust target with `rustup target add x86_64-unknown-linux-musl`, install
cargo-zigbuild, and pass the official zig compiler with -ZigPath (or put it on PATH).
On non-Windows hosts where cargo-zigbuild or zig is unavailable the script falls back to
plain `cargo build --release --locked --offline --target x86_64-unknown-linux-musl`.

The script only writes target/, tmp/ staging and the final dist archive. It does not upload,
install, run the produced binary, sign anything or write the update manifest.
#>
param(
    [string]$ZigPath = ''
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $root
try {
    # The package version is the single source of truth. Scope extraction to [package] so a
    # dependency's version line can never be picked up.
    $cargoToml = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw
    $packageBlock = [regex]::Match($cargoToml, '(?ms)^\[package\]\s*\r?\n(.*?)(?=^\[|\z)')
    if (-not $packageBlock.Success) { throw 'Cannot find the [package] section in Cargo.toml' }
    $versionMatch = [regex]::Match($packageBlock.Value, '(?m)^version\s*=\s*"([^"]+)"\s*(?:#.*)?$')
    if (-not $versionMatch.Success) { throw 'Cannot read [package] version from Cargo.toml' }
    $version = $versionMatch.Groups[1].Value
    if ($version -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') {
        throw "Version '$version' in Cargo.toml is not canonical numeric x.y.z"
    }

    # release-identity.json is the only definition of the product label and of each platform,
    # architecture and archive extension tag. Validate before using any value in a path or
    # CLI argument. No product/platform/arch literal is repeated below.
    $identityPath = Join-Path $root 'release-identity.json'
    if (-not (Test-Path -LiteralPath $identityPath -PathType Leaf)) { throw "release identity missing: $identityPath" }
    $identity = Get-Content -LiteralPath $identityPath -Raw | ConvertFrom-Json
    if ([int]$identity.schema -ne 1) { throw 'release-identity.json: expected schema 1' }
    $productName = [string]$identity.product_name
    $linuxPlatform = [string]$identity.linux_platform
    $linuxArch = [string]$identity.linux_arch
    $linuxArchiveExtension = [string]$identity.linux_archive_extension
    $linuxManifestPlatform = [string]$identity.linux_manifest_platform
    if ($productName -cnotmatch '^[A-Za-z0-9](?:[A-Za-z0-9.-]*[A-Za-z0-9])?$') {
        throw "release-identity.json: product_name '$productName' must use ASCII letters/digits/'.'/'-' only"
    }
    if ($linuxPlatform -cne 'linux') { throw "release-identity.json: Linux CLI requires linux_platform='linux' (got '$linuxPlatform')" }
    if ($linuxArch -cne 'x64') { throw "release-identity.json: this script builds the Linux x64 CLI (got linux_arch='$linuxArch')" }
    if ($linuxArchiveExtension -cne 'tar.gz') { throw "release-identity.json: this script writes real gzip-compressed tar archives only (got '$linuxArchiveExtension')" }
    if ($linuxManifestPlatform -cne 'linux-x64') { throw "release-identity.json: Linux manifest platform id must be 'linux-x64' (got '$linuxManifestPlatform')" }

    # The Rust target triple is toolchain detail; it never enters the artifact filename.
    $target = 'x86_64-unknown-linux-musl'
    $targetLibdir = & rustc --print target-libdir --target $target
    if ($LASTEXITCODE -ne 0 -or -not $targetLibdir -or -not (Test-Path -LiteralPath $targetLibdir -PathType Container)) {
        throw "Rust standard library for $target is not installed. Run: rustup target add $target"
    }

    $zigExe = ''
    if ($ZigPath) {
        if (-not (Test-Path -LiteralPath $ZigPath -PathType Leaf)) { throw "-ZigPath does not point to a zig executable: $ZigPath" }
        $zigExe = (Resolve-Path -LiteralPath $ZigPath).Path
    } elseif ($env:ZIG_PATH -and (Test-Path -LiteralPath $env:ZIG_PATH -PathType Leaf)) {
        $zigExe = (Resolve-Path -LiteralPath $env:ZIG_PATH).Path
    } else {
        $zigCommand = Get-Command zig.exe, zig -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($zigCommand) { $zigExe = $zigCommand.Source }
    }
    $cargoZigbuild = Get-Command cargo-zigbuild -ErrorAction SilentlyContinue
    $useZigbuild = [bool]($cargoZigbuild -and $zigExe)
    if ($IsWindows -and -not $useZigbuild) {
        throw 'Building ring for x86_64-unknown-linux-musl on Windows requires cargo-zigbuild and a zig compiler. Install cargo-zigbuild and pass the official zig.exe with -ZigPath or put it on PATH.'
    }

    # Step 1: locked offline build for the real Linux x64 musl target. A cached artifact may be
    # restored with its original mtime on a no-op run, so success is the exit status plus the
    # existence, non-empty check and ELF validation below.
    if ($useZigbuild) {
        $zigDir = Split-Path -Parent $zigExe
        $env:PATH = "$zigDir$([IO.Path]::PathSeparator)$env:PATH"
        $env:ZIG_PATH = $zigExe
        Write-Host "Building $target with cargo zigbuild (zig: $zigExe, zig version $(& $zigExe version))"
        & cargo zigbuild --release --locked --offline --target $target
    } else {
        Write-Host "Building $target with cargo build"
        & cargo build --release --locked --offline --target $target
    }
    if ($LASTEXITCODE -ne 0) { throw "Linux target build failed with exit code $LASTEXITCODE" }

    $builtElf = Join-Path $root "target\$target\release\$productName"
    if (-not (Test-Path -LiteralPath $builtElf -PathType Leaf)) { throw "Linux executable missing after build: $builtElf" }
    $builtItem = Get-Item -LiteralPath $builtElf
    if ($builtItem.Length -le 0) { throw "Linux executable is empty: $builtElf" }

    # Step 2: verify the freshly built target executable before it is put into any archive.
    $elfStream = [System.IO.File]::OpenRead($builtElf)
    try {
        $reader = [System.IO.BinaryReader]::new($elfStream, [System.Text.Encoding]::ASCII, $true)
        try {
            $ident = $reader.ReadBytes(16)
            if ($ident.Length -ne 16 -or $ident[0] -ne 0x7f -or $ident[1] -ne 0x45 -or $ident[2] -ne 0x4c -or $ident[3] -ne 0x46) {
                throw "not an ELF executable: $builtElf"
            }
            $elfClass = $ident[4]
            $elfData = $ident[5]
            $elfType = $reader.ReadUInt16()
            $elfMachine = $reader.ReadUInt16()
            [void]$reader.ReadUInt32()
            [void]$reader.ReadUInt64()
            $elfPhoff = $reader.ReadUInt64()
            [void]$reader.ReadUInt64()
            [void]$reader.ReadUInt32()
            [void]$reader.ReadUInt16()
            $elfPhentsize = $reader.ReadUInt16()
            $elfPhnum = $reader.ReadUInt16()
            if ($elfClass -ne 2 -or $elfData -ne 1) { throw "expected a little-endian ELF64 executable: $builtElf" }
            if ($elfMachine -ne 62) { throw "expected x86_64 (EM_X86_64=62), got machine ${elfMachine}: $builtElf" }
            if ($elfType -ne 2 -and $elfType -ne 3) { throw "expected an executable ELF (ET_EXEC or ET_DYN), got type ${elfType}: $builtElf" }
            if ($elfPhoff -eq 0 -or $elfPhentsize -lt 56 -or $elfPhnum -eq 0) { throw "ELF program headers missing: $builtElf" }
            $hasInterpreter = $false
            $hasDynamic = $false
            $loadSegments = 0
            for ($i = 0; $i -lt $elfPhnum; $i++) {
                $elfStream.Position = [long]($elfPhoff + [uint64]$i * [uint64]$elfPhentsize)
                $pType = $reader.ReadUInt32()
                [void]$reader.ReadUInt32()
                [void]$reader.ReadUInt64()
                [void]$reader.ReadUInt64()
                [void]$reader.ReadUInt64()
                [void]$reader.ReadUInt64()
                [void]$reader.ReadUInt64()
                [void]$reader.ReadUInt64()
                if ($pType -eq 1) { $loadSegments++ }
                elseif ($pType -eq 2) { $hasDynamic = $true }
                elseif ($pType -eq 3) { $hasInterpreter = $true }
            }
        } finally {
            $reader.Dispose()
        }
    } finally {
        $elfStream.Dispose()
    }
    if ($loadSegments -lt 1 -or $hasInterpreter -or $hasDynamic) {
        throw "expected a statically linked Linux executable without PT_INTERP or PT_DYNAMIC (PT_LOAD=$loadSegments, interpreter=$hasInterpreter, dynamic=$hasDynamic): $builtElf"
    }
    $elfTypeLabel = if ($elfType -eq 3) { 'ET_DYN (PIE)' } else { 'ET_EXEC' }
    $elfSummary = "ELF64 little-endian x86_64 $elfTypeLabel, static (no PT_INTERP, no PT_DYNAMIC, $loadSegments PT_LOAD)"
    $builtHash = (Get-FileHash -LiteralPath $builtElf -Algorithm SHA256).Hash.ToLowerInvariant()

    # The artifact name is derived from the shared identity and the Cargo.toml version.
    $name = "$productName-v$version-$linuxPlatform-$linuxArch.$linuxArchiveExtension"
    $finalArchive = Join-Path $root "dist\$name"
    $distDir = Join-Path $root 'dist'
    if (-not (Test-Path -LiteralPath $distDir -PathType Container)) { New-Item -ItemType Directory -Path $distDir | Out-Null }

    # Step 3: package the real ELF into a real USTAR archive inside a real GZip stream. Windows
    # filesystems have no Unix mode bits, so the tar header records 0755 explicitly. The archive
    # is written in tmp/ first and only moved to dist/ after it is complete.
    $stagingRoot = Join-Path $root "tmp\claude-switch-linux-package-$PID"
    try {
        if (Test-Path -LiteralPath $stagingRoot) { Remove-Item -LiteralPath $stagingRoot -Recurse -Force }
        New-Item -ItemType Directory -Path $stagingRoot | Out-Null
        $stagedElf = Join-Path $stagingRoot $productName
        Copy-Item -LiteralPath $builtElf -Destination $stagedElf -Force
        $tempArchive = Join-Path $stagingRoot $name

        $execMode = [System.IO.UnixFileMode]::UserRead -bor [System.IO.UnixFileMode]::UserWrite -bor [System.IO.UnixFileMode]::UserExecute -bor
            [System.IO.UnixFileMode]::GroupRead -bor [System.IO.UnixFileMode]::GroupExecute -bor
            [System.IO.UnixFileMode]::OtherRead -bor [System.IO.UnixFileMode]::OtherExecute
        $outStream = [System.IO.File]::Create($tempArchive)
        try {
            $gzip = [System.IO.Compression.GZipStream]::new($outStream, [System.IO.Compression.CompressionLevel]::Optimal, $true)
            try {
                $tar = [System.Formats.Tar.TarWriter]::new($gzip, [System.Formats.Tar.TarEntryFormat]::Ustar, $true)
                try {
                    $entry = [System.Formats.Tar.UstarTarEntry]::new([System.Formats.Tar.TarEntryType]::RegularFile, $productName)
                    $entry.Mode = [System.IO.UnixFileMode]$execMode
                    $entry.Uid = 0
                    $entry.Gid = 0
                    $entry.UserName = 'root'
                    $entry.GroupName = 'root'
                    $entry.ModificationTime = [DateTimeOffset]::new($builtItem.LastWriteTimeUtc)
                    $dataStream = [System.IO.File]::OpenRead($stagedElf)
                    try {
                        $entry.DataStream = $dataStream
                        $tar.WriteEntry($entry)
                    } finally {
                        $dataStream.Dispose()
                    }
                } finally {
                    $tar.Dispose()
                }
            } finally {
                $gzip.Dispose()
            }
        } finally {
            $outStream.Dispose()
        }

        $tempItem = Get-Item -LiteralPath $tempArchive
        if ($tempItem.Length -le 0) { throw "archive is empty: $tempArchive" }
        $magic = [byte[]]::new(2)
        $magicStream = [System.IO.File]::OpenRead($tempArchive)
        try { [void]$magicStream.Read($magic, 0, 2) } finally { $magicStream.Dispose() }
        if ($magic[0] -ne 0x1f -or $magic[1] -ne 0x8b) { throw "archive is not gzip: $tempArchive" }
        Move-Item -LiteralPath $tempArchive -Destination $finalArchive -Force
    } finally {
        if ($stagingRoot -and (Test-Path -LiteralPath $stagingRoot)) { Remove-Item -LiteralPath $stagingRoot -Recurse -Force }
    }

    $file = Get-Item -LiteralPath $finalArchive
    $hash = (Get-FileHash -LiteralPath $finalArchive -Algorithm SHA256).Hash.ToLowerInvariant()
    [pscustomobject]@{
        Version       = $version
        Path          = $file.FullName
        Size          = $file.Length
        SHA256        = $hash
        Modified      = $file.LastWriteTime
        Target        = $target
        BuiltELF      = $builtElf
        BuiltELFSHA256 = $builtHash
        ELF           = $elfSummary
        ArchiveMember = "$productName (regular file, mode 0755, uid/gid 0)"
    } | Format-List
} finally {
    Pop-Location
}
