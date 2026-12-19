#requires -Version 7.0
<#
.SYNOPSIS
  End-to-end smoke tests for scripts/ui-shot.ps1 (Windows, PowerShell 7).

.DESCRIPTION
  Exercises the real launcher against a ClaudeSwitch.exe:
    * Auto capture (PrintWindow with CopyFromScreen fallback)
    * explicit PrintWindow capture and PNG/report integrity
    * explicit Screen (CopyFromScreen) capture, unless -SkipScreen
    * -KeepSandbox: sandbox is populated/marked, reported as kept, then removed
    * refusal when another ClaudeSwitch instance already exists, without closing it
    * real %LOCALAPPDATA%\ClaudeSwitch and ~\.claude metadata/hashes unchanged
  All screenshots and reports from the tests go to a private temp directory that
  is removed afterwards. The optional -ReportPath JSON is the only retained
  artifact. Nothing under the repository is modified except that report.

.PARAMETER ExePath
  ClaudeSwitch.exe under test. Defaults to target\release\ClaudeSwitch.exe.

.PARAMETER SkipScreen
  Skip the CopyFromScreen test (for desktops that are locked/disconnected).

.PARAMETER ReportPath
  Optional JSON file for the self-test summary (not the per-capture reports).

.NOTES
  Requires an unlocked interactive desktop for the Screen test. Refuses to run
  while any ClaudeSwitch process is already open. Exit code 0 = all checks passed.
#>
[CmdletBinding()]
param(
    [string]$ExePath = (Join-Path (Split-Path $PSScriptRoot -Parent) 'target\release\ClaudeSwitch.exe'),
    [switch]$SkipScreen,
    [string]$ReportPath
)

$ErrorActionPreference = 'Stop'
$shot = Join-Path $PSScriptRoot 'ui-shot.ps1'
if (-not (Test-Path -LiteralPath $shot -PathType Leaf)) { throw "ui-shot.ps1 not found next to this script: $shot" }
$ExePath = [IO.Path]::GetFullPath($ExePath, (Get-Location).ProviderPath)
if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) { throw "executable under test not found: $ExePath" }
$pwshPath = (Get-Process -Id $PID).Path
$script:checks = @()
$startedAt = Get-Date
$sw = [Diagnostics.Stopwatch]::StartNew()
$tempRoot = [IO.Path]::GetFullPath((Join-Path ([IO.Path]::GetTempPath()) 'claude-switch-ui-shot'))
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ("claude-switch-ui-shot-selftest-$PID-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
$reportFull = $null
if ($ReportPath) {
    $reportFull = [IO.Path]::GetFullPath($ReportPath, (Get-Location).ProviderPath)
    $reportDir = Split-Path -Parent $reportFull
    if ($reportDir -and -not (Test-Path -LiteralPath $reportDir)) { [void](New-Item -ItemType Directory -Path $reportDir -Force) }
}

Add-Type -AssemblyName System.Drawing.Common -ErrorAction Stop
[void](New-Item -ItemType Directory -Path $testRoot -Force)

function Write-Err { param([string]$Message) [Console]::Error.WriteLine("selftest: ERROR: $Message") }

function Add-Check {
    param([string]$Name, [bool]$Ok, [string]$Detail = '', [switch]$NoThrow)
    $script:checks += [pscustomobject]@{ check = $Name; passed = $Ok; detail = $Detail }
    if (-not $Ok -and -not $NoThrow) { throw "CHECK FAILED: $Name :: $Detail" }
}

function Get-RealDataMetadata {
    $rows = @()
    foreach ($d in @((Join-Path $env:LOCALAPPDATA 'ClaudeSwitch'), (Join-Path $env:USERPROFILE '.claude'))) {
        if (Test-Path -LiteralPath $d -PathType Container) {
            foreach ($f in @(Get-ChildItem -LiteralPath $d -File)) {
                $rows += [pscustomobject]@{
                    Path = $f.FullName
                    Length = $f.Length
                    LastWriteTimeUtcTicks = $f.LastWriteTimeUtc.Ticks
                    Sha256 = (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash
                }
            }
        }
    }
    return $rows
}

function Invoke-Shot {
    param([string]$Name, [string]$Method, [switch]$KeepSandbox)
    $png = Join-Path $testRoot "$Name.png"
    $rep = Join-Path $testRoot "$Name.json"
    $cliArgs = @('-NoProfile', '-File', $shot, '-ExePath', $ExePath, '-OutputPath', $png, '-ReportPath', $rep, '-Method', $Method)
    if ($KeepSandbox) { $cliArgs += '-KeepSandbox' }
    $lines = @(& $pwshPath @cliArgs 2>&1 | ForEach-Object { $_.ToString() })
    $code = $LASTEXITCODE
    $repObj = $null
    if (Test-Path -LiteralPath $rep -PathType Leaf) { $repObj = Get-Content -Raw -LiteralPath $rep | ConvertFrom-Json }
    return [pscustomobject]@{ Lines = $lines; ExitCode = $code; Png = $png; ReportPath = $rep; Report = $repObj }
}

function Test-CapturedPng {
    param([string]$Label, $Run, [string]$ExpectedBackendPrefix, [switch]$ExpectKept)
    $obj = $Run.Report
    Add-Check "$Label exits 0" ($Run.ExitCode -eq 0) ("exit=$($Run.ExitCode); " + ($Run.Lines -join ' | '))
    Add-Check "$Label wrote capture report" ($null -ne $obj -and $obj.result -eq 'ok') "report result=$($obj.result)"
    Add-Check "$Label used expected backend" ($obj.capture.method_used.StartsWith($ExpectedBackendPrefix)) "method=$($obj.capture.method_used)"
    Add-Check "$Label closed its own process gracefully" ($obj.cleanup.outcome -eq 'wm-close-exit' -and $obj.cleanup.exit_code -eq 0 -and $obj.cleanup.pid -eq $obj.window.pid) "pid=$($obj.cleanup.pid) outcome=$($obj.cleanup.outcome) exit=$($obj.cleanup.exit_code)"
    $stillRunning = Get-Process -Id ([int]$obj.window.pid) -ErrorAction SilentlyContinue
    Add-Check "$Label process is gone" ($null -eq $stillRunning) "pid=$($obj.window.pid)"
    if ($ExpectKept) {
        Add-Check "$Label kept sandbox as requested" ($obj.isolation.sandbox_disposition -eq 'kept' -and $obj.isolation.kept -eq $true) "disposition=$($obj.isolation.sandbox_disposition) kept=$($obj.isolation.kept)"
    } else {
        Add-Check "$Label removed sandbox" ($obj.isolation.sandbox_disposition -eq 'removed' -and $obj.isolation.kept -eq $false) "disposition=$($obj.isolation.sandbox_disposition) kept=$($obj.isolation.kept)"
    }
    Add-Check "$Label wrote PNG" (Test-Path -LiteralPath $Run.Png -PathType Leaf) $Run.Png
    $fs = Get-Item -LiteralPath $Run.Png
    $img = [System.Drawing.Image]::FromFile($Run.Png)
    try { $w = $img.Width; $h = $img.Height } finally { $img.Dispose() }
    $sha = (Get-FileHash -LiteralPath $Run.Png -Algorithm SHA256).Hash.ToLowerInvariant()
    Add-Check "$Label PNG is a non-trivial capture" ($w -gt 100 -and $h -gt 100 -and $obj.output.distinct_colors -gt 20 -and $fs.Length -gt 1000) "image=${w}x${h} bytes=$($fs.Length) distinct_colors=$($obj.output.distinct_colors)"
    Add-Check "$Label report matches PNG" ($obj.output.width -eq $w -and $obj.output.height -eq $h -and $obj.output.bytes -eq $fs.Length -and $obj.output.sha256 -eq $sha) "report sha=$($obj.output.sha256) actual sha=$sha"
    return [pscustomobject]@{ Sha256 = $sha; Width = $w; Height = $h; Method = $obj.capture.method_used; Bytes = $fs.Length; DistinctColors = $obj.output.distinct_colors }
}

function Remove-VerifiedSandbox {
    param([string]$Path)
    $resolved = [IO.Path]::GetFullPath($Path)
    $prefix = $tempRoot.TrimEnd('\') + '\'
    if (-not $resolved.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) { throw "refusing to remove a directory outside ${tempRoot}: $resolved" }
    $leaf = Split-Path -Leaf $resolved
    if ($leaf -notmatch '^\d{8}-\d{6}-\d+-[0-9a-f]{8}$') { throw "unexpected sandbox directory name: $leaf" }
    $marker = Join-Path $resolved '.ui-shot-sandbox'
    if (-not (Test-Path -LiteralPath $marker -PathType Leaf)) { throw "sandbox marker missing; refusing to remove $resolved" }
    if ((Get-Content -LiteralPath $marker -Raw).Trim() -notmatch '^[0-9a-f]{32}$') { throw "sandbox marker is not a GUID; refusing to remove $resolved" }
    Remove-Item -LiteralPath $resolved -Recurse -Force -ErrorAction Stop
    if (Test-Path -LiteralPath $resolved) { throw "sandbox still exists after removal: $resolved" }
}

$before = @(Get-RealDataMetadata)
$exitCode = 0
$failure = $null
$keptSandbox = $null
$guardProc = $null
$guardRoot = $null
$guardPng = Join-Path $testRoot 'guard-should-not-exist.png'
$guardReport = Join-Path $testRoot 'guard-refusal.json'
$summary = @{}

try {
    $existing = @(Get-Process -Name ClaudeSwitch -ErrorAction SilentlyContinue)
    if ($existing.Count -gt 0) { throw "A ClaudeSwitch process ($($existing[0].Id)) is already running. Close it first; this self-test never touches processes it did not start." }

    # 1) Auto -> PrintWindow on this app. 2) Explicit PrintWindow.
    $auto = Invoke-Shot -Name 'auto' -Method 'Auto'
    $summary.auto = Test-CapturedPng -Label 'Auto' -Run $auto -ExpectedBackendPrefix 'PrintWindow'
    $pw = Invoke-Shot -Name 'printwindow' -Method 'PrintWindow'
    $summary.printwindow = Test-CapturedPng -Label 'PrintWindow' -Run $pw -ExpectedBackendPrefix 'PrintWindow'
    Add-Check 'Auto and explicit PrintWindow produce identical pixels/files' ($summary.auto.Sha256 -eq $summary.printwindow.Sha256) "auto=$($summary.auto.Sha256) printwindow=$($summary.printwindow.Sha256)"

    # 3) Explicit Screen (CopyFromScreen).
    if ($SkipScreen) {
        Add-Check 'Screen capture' $true 'skipped by -SkipScreen'
    } else {
        $scr = Invoke-Shot -Name 'screen' -Method 'Screen'
        $summary.screen = Test-CapturedPng -Label 'Screen' -Run $scr -ExpectedBackendPrefix 'CopyFromScreen'
    }

    # 4) -KeepSandbox reports the kept directory, then this test removes it.
    $keptRun = Invoke-Shot -Name 'kept' -Method 'Auto' -KeepSandbox
    $summary.kept = Test-CapturedPng -Label 'KeepSandbox' -Run $keptRun -ExpectedBackendPrefix 'PrintWindow' -ExpectKept
    # The run keeps its sandbox on purpose, so inspect its marker before cleanup.
    Add-Check 'KeepSandbox report says kept' ($keptRun.Report.isolation.kept -eq $true -and $keptRun.Report.isolation.sandbox_disposition -eq 'kept') "kept=$($keptRun.Report.isolation.kept) disposition=$($keptRun.Report.isolation.sandbox_disposition)"
    $keptLine = @($keptRun.Lines | Where-Object { $_ -like 'ui-shot: sandbox kept at *' } | Select-Object -Last 1)
    Add-Check 'KeepSandbox prints the sandbox path' ($keptLine.Count -eq 1) ($keptLine -join '')
    $keptSandbox = $keptLine[0].Substring('ui-shot: sandbox kept at '.Length).Trim()
    Add-Check 'kept sandbox exists under dedicated temp root' ((Test-Path -LiteralPath $keptSandbox -PathType Container) -and $keptSandbox.StartsWith($tempRoot.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) $keptSandbox
    $marker = Join-Path $keptSandbox '.ui-shot-sandbox'
    Add-Check 'kept sandbox has GUID marker' ((Test-Path -LiteralPath $marker -PathType Leaf) -and ((Get-Content -LiteralPath $marker -Raw).Trim() -match '^[0-9a-f]{32}$')) $marker
    $inside = @(Get-ChildItem -LiteralPath $keptSandbox -Recurse -Force -File)
    $relativeFiles = @($inside | ForEach-Object { $_.FullName.Substring($keptSandbox.Length).TrimStart('\') })
    Add-Check 'kept sandbox contains marker and only sandbox-local files' ($relativeFiles -contains '.ui-shot-sandbox' -and @($relativeFiles | Where-Object { $_ -eq '.ui-shot-sandbox' }).Count -eq 1) ("files=" + ($relativeFiles -join ', '))
    Remove-VerifiedSandbox -Path $keptSandbox
    $keptSandbox = $null
    Add-Check 'kept sandbox removed by test cleanup' ($true) 'removed after verifying marker'

    # 5) Existing instance guard: start our own isolated fixture, then the tool
    #    must refuse to launch/capture/close anything.
    $guardRoot = Join-Path ([IO.Path]::GetTempPath()) ("claude-switch-ui-shot-guard-$PID-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
    $gLocal = Join-Path $guardRoot 'LocalAppData'
    $gProfile = Join-Path $guardRoot 'UserProfile'
    $gAppData = Join-Path $guardRoot 'AppData\Roaming'
    $gTemp = Join-Path $guardRoot 'Temp'
    $gClaude = Join-Path $gProfile '.claude'
    foreach ($d in @($guardRoot, $gLocal, $gProfile, $gAppData, $gTemp, $gClaude)) { [void](New-Item -ItemType Directory -Path $d -Force) }
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $ExePath
    $psi.WorkingDirectory = Split-Path -Parent $ExePath
    $psi.UseShellExecute = $false
    $psi.Environment['LOCALAPPDATA'] = $gLocal
    $psi.Environment['USERPROFILE'] = $gProfile
    $psi.Environment['APPDATA'] = $gAppData
    $psi.Environment['HOME'] = $gProfile
    $psi.Environment['TEMP'] = $gTemp
    $psi.Environment['TMP'] = $gTemp
    $psi.Environment['CLAUDE_CONFIG_DIR'] = $gClaude
    $guardProc = [System.Diagnostics.Process]::Start($psi)
    if ($null -eq $guardProc) { throw 'could not start the guard fixture process' }
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    $guardHwnd = [IntPtr]::Zero
    while ([DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 100
        $guardProc.Refresh()
        if ($guardProc.HasExited) { throw "guard fixture exited early with code $($guardProc.ExitCode)" }
        if ($guardProc.MainWindowHandle -ne [IntPtr]::Zero) { $guardHwnd = $guardProc.MainWindowHandle; break }
    }
    Add-Check 'guard fixture: own isolated instance is showing a window' ($guardHwnd -ne [IntPtr]::Zero -and -not $guardProc.HasExited) "pid=$($guardProc.Id)"

    $gLines = @(& $pwshPath -NoProfile -File $shot -ExePath $ExePath -OutputPath $guardPng -ReportPath $guardReport -Method Auto 2>&1 | ForEach-Object { $_.ToString() })
    $gCode = $LASTEXITCODE
    Add-Check 'guard: second invocation is refused (exit 1)' ($gCode -eq 1) "exit=$gCode; $($gLines -join ' | ')"
    Add-Check 'guard: reason names the existing instance' (($gLines -join ' ') -match '已有 ClaudeSwitch 实例') ($gLines -join ' | ')
    Add-Check 'guard: refused run writes no PNG' (-not (Test-Path -LiteralPath $guardPng)) $guardPng
    $guardRepObj = $null
    if (Test-Path -LiteralPath $guardReport -PathType Leaf) { $guardRepObj = Get-Content -Raw -LiteralPath $guardReport | ConvertFrom-Json }
    Add-Check 'guard: refused run report says failed' ($null -ne $guardRepObj -and $guardRepObj.result -eq 'failed' -and @($guardRepObj.PSObject.Properties.Name) -notcontains 'output') "report keys=$(@($guardRepObj.PSObject.Properties.Name) -join ',')"
    $guardProc.Refresh()
    Add-Check 'guard: existing instance is left alive with its window' (-not $guardProc.HasExited -and $guardProc.MainWindowHandle -ne [IntPtr]::Zero) "pid=$($guardProc.Id) hwnd=$($guardProc.MainWindowHandle)"
} catch {
    $exitCode = 1
    $failure = $_.Exception.Message
    [Console]::Error.WriteLine("selftest: ERROR: $failure")
} finally {
    if ($null -ne $guardProc) {
        try {
            if (-not $guardProc.HasExited) {
                [void]$guardProc.CloseMainWindow()
                if (-not $guardProc.WaitForExit(5000)) {
                    $guardProc.Kill()
                    [void]$guardProc.WaitForExit(5000)
                }
            }
            if ($guardProc.HasExited) { Write-Output "selftest: closed own guard fixture pid $($guardProc.Id) exit_code=$($guardProc.ExitCode)" }
            else { Write-Err "guard fixture pid $($guardProc.Id) did not exit; not touching other processes"; $exitCode = 1 }
        } catch {
            Write-Err "guard fixture cleanup: $($_.Exception.Message)"
            $exitCode = 1
        }
        $guardProc.Dispose()
        $guardProc = $null
    }
    if ($guardRoot -and (Test-Path -LiteralPath $guardRoot)) {
        try {
            $gFull = [IO.Path]::GetFullPath($guardRoot)
            $tFull = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
            $guardLeaf = Split-Path -Leaf $gFull
            if ($gFull.StartsWith($tFull, [StringComparison]::OrdinalIgnoreCase) -and $guardLeaf -match '^claude-switch-ui-shot-guard-\d+-[0-9a-f]{8}$') {
                Remove-Item -LiteralPath $gFull -Recurse -Force -ErrorAction Stop
            } else { throw "refusing to remove unexpected guard fixture path $gFull" }
        } catch { Write-Err "guard fixture cleanup: $($_.Exception.Message)"; $exitCode = 1 }
    }
    if ($keptSandbox -and (Test-Path -LiteralPath $keptSandbox)) {
        try { Remove-VerifiedSandbox -Path $keptSandbox } catch { Write-Err "kept sandbox cleanup: $($_.Exception.Message)"; $exitCode = 1 }
    }

    $after = @(Get-RealDataMetadata)
    $diff = @(Compare-Object -ReferenceObject $before -DifferenceObject $after -Property Path, Length, LastWriteTimeUtcTicks, Sha256)
    Add-Check 'real ClaudeSwitch data and ~/.claude files unchanged' ($diff.Count -eq 0) "files_before=$($before.Count) files_after=$($after.Count) differing=$($diff.Count)" -NoThrow
    if ($diff.Count -ne 0) { $exitCode = 1 }

    $sw.Stop()
    $passedCount = @($script:checks | Where-Object { $_.passed }).Count
    $total = $script:checks.Count
    foreach ($c in $script:checks) {
        Write-Output ("selftest: [{0}] {1}: {2}" -f $(if ($c.passed) { 'PASS' } else { 'FAIL' }), $c.check, $c.detail)
    }
    Write-Output "selftest: $passedCount/$total checks passed in $([math]::Round($sw.Elapsed.TotalSeconds,1))s using $ExePath"
    if ($reportFull) {
        $exeItem = Get-Item -LiteralPath $ExePath
        $doc = [ordered]@{
            tool = 'scripts/test-ui-shot.ps1'
            started_at = $startedAt.ToString('yyyy-MM-ddTHH:mm:ssK')
            duration_seconds = [math]::Round($sw.Elapsed.TotalSeconds, 2)
            exe = [ordered]@{ path = $ExePath; bytes = $exeItem.Length; sha256 = (Get-FileHash -LiteralPath $ExePath -Algorithm SHA256).Hash.ToLowerInvariant() }
            result = if ($exitCode -eq 0) { 'passed' } else { 'failed' }
            passed = $passedCount
            total = $total
            failure = $failure
            screen_test_skipped = [bool]$SkipScreen
            captures = $summary
            checks = @($script:checks)
            real_data_unchanged = ($diff.Count -eq 0)
            real_data_file_count = $after.Count
        }
        $doc | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $reportFull -Encoding utf8
    }
    # Remove this test's own scratch directory (screenshots/reports only).
    try {
        $tRootFull = [IO.Path]::GetFullPath($testRoot)
        $tmpPrefix = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
        if ($tRootFull.StartsWith($tmpPrefix, [StringComparison]::OrdinalIgnoreCase) -and (Split-Path -Leaf $tRootFull) -match '^claude-switch-ui-shot-selftest-\d+-[0-9a-f]{8}$') {
            Remove-Item -LiteralPath $tRootFull -Recurse -Force -ErrorAction Stop
        }
    } catch { Write-Err "test scratch cleanup: $($_.Exception.Message)"; if ($exitCode -eq 0) { $exitCode = 1 } }
}
exit $exitCode
