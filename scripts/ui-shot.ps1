#requires -Version 7.0
<#
.SYNOPSIS
  Launch a Claude Switch executable in an isolated data sandbox, capture the
  client area of the window it creates as PNG, then close only that process.

.DESCRIPTION
  Data isolation: the child process receives fresh LOCALAPPDATA / USERPROFILE /
  APPDATA / HOME / TEMP / TMP / CLAUDE_CONFIG_DIR values under a per-run temp
  directory. The real %LOCALAPPDATA%\ClaudeSwitch and ~\.claude are never
  pointed at by the child. The sandbox is deleted after the process has exited
  unless -KeepSandbox is given.

  Single instance: Claude Switch owns the session mutex
  Local\ClaudeSwitch.SingleInstance.v1 and activates an existing window instead
  of opening a second one. This script refuses to run when that mutex or the
  main window class already exists, so it can never attach to or close a
  user-owned instance. Only the process started by this script is closed
  (WM_CLOSE first, Kill on its own PID as a last resort).

  Capture modes:
    Auto (default)  PrintWindow (client-only) first; falls back to
                    CopyFromScreen if PrintWindow fails or looks blank.
    PrintWindow     PrintWindow only (works even when the window is occluded).
    Screen          CopyFromScreen only (needs an unlocked interactive desktop
                    and an unobstructed foreground window; script raises its own
                    window first).

.PARAMETER ExePath
  Path to the ClaudeSwitch.exe to launch (required).

.PARAMETER OutputPath
  PNG file to write (required). Parent directories are created.

.PARAMETER Method
  Auto | PrintWindow | Screen (default Auto).

.PARAMETER TimeoutSeconds
  Seconds to wait for the visible main window (default 20).

.PARAMETER SettleMilliseconds
  Minimum wait after the window appears for first paint to finish (default 900).

.PARAMETER KeepSandbox
  Keep the isolated data directory after exit and print its path.

.PARAMETER ReportPath
  Optional path for a JSON report (capture method, dimensions, image/exe SHA256,
  window info, sandbox disposition). No secrets or app data are included.

.EXAMPLE
  pwsh -NoProfile -File scripts/ui-shot.ps1 -ExePath target/release/ClaudeSwitch.exe -OutputPath target/ui-shots/app-main.png

.EXAMPLE
  pwsh -NoProfile -File scripts/ui-shot.ps1 -ExePath target/release/ClaudeSwitch.exe -OutputPath target/ui-shots/app-screen.png -Method Screen -ReportPath target/ui-shots/app-screen.json

.NOTES
  Requires PowerShell 7 on Windows. The main window class is
  'ClaudeSwitch.Ui.Main'. Exit codes: 0 success, 1 failure/refused.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$ExePath,

    [Parameter(Mandatory = $true)]
    [string]$OutputPath,

    [ValidateSet('Auto', 'PrintWindow', 'Screen')]
    [string]$Method = 'Auto',

    [ValidateRange(1, 120)]
    [int]$TimeoutSeconds = 20,

    [ValidateRange(0, 10000)]
    [int]$SettleMilliseconds = 900,

    [switch]$KeepSandbox,

    [string]$ReportPath
)

$ErrorActionPreference = 'Stop'
$WindowClass = 'ClaudeSwitch.Ui.Main'
$InstanceMutex = 'Local\ClaudeSwitch.SingleInstance.v1'

# The C# helper only uses P/Invoke + System.Drawing. Load the drawing assemblies
# that ship with PowerShell 7 on Windows and reference them for compilation.
Add-Type -AssemblyName System.Drawing.Common -ErrorAction Stop
$drawingRefs = [AppDomain]::CurrentDomain.GetAssemblies() |
    Where-Object { $_.GetName().Name -in @('System.Drawing.Common', 'System.Private.Windows.GdiPlus', 'System.Private.Windows.Core', 'System.Drawing.Primitives') } |
    ForEach-Object Location
$drawingRefs = @($drawingRefs) | Select-Object -Unique

Add-Type -TypeDefinition @'
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

public sealed class UiShotResult
{
    public bool Ok;
    public string Backend = "";
    public string Detail = "";
    public int Width;
    public int Height;
    public int DistinctColors;
}

public static class UiShotNative
{
    private delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)]
    private struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    private struct POINT { public int X, Y; }

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool EnumWindows(EnumWindowsProc cb, IntPtr lParam);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassNameW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowTextW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern IntPtr FindWindowW(string cls, string title);
    [DllImport("user32.dll")] private static extern bool GetClientRect(IntPtr hWnd, out RECT rc);
    [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hWnd, out RECT rc);
    [DllImport("user32.dll")] private static extern bool ClientToScreen(IntPtr hWnd, ref POINT pt);
    [DllImport("user32.dll")] private static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] private static extern bool ShowWindow(IntPtr hWnd, int cmd);
    [DllImport("user32.dll")] private static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll", SetLastError = true)] private static extern bool PrintWindow(IntPtr hWnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] private static extern IntPtr GetDC(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern int ReleaseDC(IntPtr hWnd, IntPtr hdc);
    [DllImport("user32.dll")] private static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
    [DllImport("user32.dll", SetLastError = true)] private static extern bool SetProcessDpiAwarenessContext(IntPtr ctx);
    [DllImport("gdi32.dll", SetLastError = true)] private static extern IntPtr CreateCompatibleDC(IntPtr hdc);
    [DllImport("gdi32.dll", SetLastError = true)] private static extern IntPtr CreateCompatibleBitmap(IntPtr hdc, int w, int h);
    [DllImport("gdi32.dll")] private static extern IntPtr SelectObject(IntPtr hdc, IntPtr obj);
    [DllImport("gdi32.dll")] private static extern bool DeleteObject(IntPtr obj);
    [DllImport("gdi32.dll")] private static extern bool DeleteDC(IntPtr hdc);
    [DllImport("gdi32.dll")] private static extern bool GdiFlush();
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern IntPtr OpenMutexW(uint access, bool inherit, string name);
    [DllImport("kernel32.dll")] private static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll")] private static extern void Sleep(uint milliseconds);

    public static void EnableDpiAwareness()
    {
        try { SetProcessDpiAwarenessContext(new IntPtr(-4)); } catch { }
        try { SetThreadDpiAwarenessContext(new IntPtr(-4)); } catch { }
    }

    // Returns null when no instance is present; otherwise a short reason.
    public static string DetectExistingInstance(string mutexName, string className)
    {
        IntPtr h = OpenMutexW(0x00100000, false, mutexName); // SYNCHRONIZE
        if (h != IntPtr.Zero)
        {
            CloseHandle(h);
            return "named mutex " + mutexName + " is already held by another process";
        }
        int err = Marshal.GetLastWin32Error();
        if (err == 5) // ERROR_ACCESS_DENIED: exists but owned by another integrity level
            return "named mutex " + mutexName + " exists (access denied)";
        IntPtr w = FindWindowW(className, null);
        if (w != IntPtr.Zero)
            return "a top-level window of class " + className + " already exists";
        return null;
    }

    // Only windows owned by our own just-started PID are eligible.
    public static IntPtr FindOwnedWindowOnce(int pid, string className)
    {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) =>
        {
            uint p;
            GetWindowThreadProcessId(h, out p);
            if (p != (uint)pid) return true;
            if (!IsWindowVisible(h)) return true;
            if (!string.IsNullOrEmpty(className) && GetClassOf(h) != className) return true;
            RECT rc;
            if (!GetClientRect(h, out rc) || rc.Right <= rc.Left || rc.Bottom <= rc.Top) return true;
            found = h;
            return false;
        }, IntPtr.Zero);
        return found;
    }

    public static string GetTitle(IntPtr hWnd)
    {
        var sb = new StringBuilder(512);
        GetWindowTextW(hWnd, sb, sb.Capacity);
        return sb.ToString();
    }

    public static string GetClassOf(IntPtr hWnd)
    {
        var sb = new StringBuilder(256);
        GetClassNameW(hWnd, sb, sb.Capacity);
        return sb.ToString();
    }

    public static bool IsAlive(IntPtr hWnd) { return hWnd != IntPtr.Zero && IsWindow(hWnd); }

    public static void GetClientSize(IntPtr hWnd, out int width, out int height)
    {
        RECT rc;
        if (!GetClientRect(hWnd, out rc)) { width = 0; height = 0; return; }
        width = rc.Right - rc.Left;
        height = rc.Bottom - rc.Top;
    }

    public static string GetRectSummary(IntPtr hWnd)
    {
        RECT w, c;
        POINT o = new POINT();
        if (!GetWindowRect(hWnd, out w) || !GetClientRect(hWnd, out c) || !ClientToScreen(hWnd, ref o)) return "";
        return string.Format(System.Globalization.CultureInfo.InvariantCulture,
            "window=({0},{1}) {2}x{3}; client_screen_origin=({4},{5}); client={6}x{7}",
            w.Left, w.Top, w.Right - w.Left, w.Bottom - w.Top, o.X, o.Y, c.Right - c.Left, c.Bottom - c.Top);
    }

    public static bool RequestClose(IntPtr hWnd)
    {
        return PostMessageW(hWnd, 0x0010, IntPtr.Zero, IntPtr.Zero); // WM_CLOSE
    }

    private static void BringToForeground(IntPtr hWnd)
    {
        if (IsIconic(hWnd)) ShowWindow(hWnd, 9); else ShowWindow(hWnd, 5);
        // Raise our own window above other non-topmost windows without leaving it topmost.
        SetWindowPos(hWnd, new IntPtr(-1), 0, 0, 0, 0, 0x0043); // TOPMOST, NOSIZE|NOMOVE|SHOWWINDOW
        SetWindowPos(hWnd, new IntPtr(-2), 0, 0, 0, 0, 0x0043); // NOTOPMOST
        BringWindowToTop(hWnd);
        SetForegroundWindow(hWnd);
    }

    private static int CountDistinctColors(Bitmap rgb)
    {
        // Small open-addressing set (color+1, 0 = empty) so the helper needs no
        // generic collection assemblies beyond the drawing references.
        const int mask = 0xFFFFF;
        int[] table = new int[mask + 1];
        int count = 0;
        var rect = new Rectangle(0, 0, rgb.Width, rgb.Height);
        BitmapData data = rgb.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format24bppRgb);
        try
        {
            byte[] row = new byte[data.Stride];
            for (int y = 0; y < rgb.Height; y++)
            {
                Marshal.Copy(IntPtr.Add(data.Scan0, y * data.Stride), row, 0, data.Stride);
                for (int x = 0; x < rgb.Width; x++)
                {
                    int i = x * 3;
                    int color = (row[i + 2] << 16) | (row[i + 1] << 8) | row[i];
                    int key = color + 1;
                    uint slot = (((uint)color * 2654435761u) >> 12) & mask;
                    while (table[slot] != 0)
                    {
                        if (table[slot] == key) break;
                        slot = (slot + 1) & mask;
                    }
                    if (table[slot] == 0) { table[slot] = key; count++; }
                }
            }
        }
        finally { rgb.UnlockBits(data); }
        return count;
    }

    private static Bitmap GrabPrintWindow(IntPtr hwnd, uint flags, int w, int h, out bool callOk, out int colors)
    {
        callOk = false;
        colors = 0;
        IntPtr hdcScreen = GetDC(IntPtr.Zero);
        if (hdcScreen == IntPtr.Zero) return null;
        IntPtr hdcMem = CreateCompatibleDC(hdcScreen);
        if (hdcMem == IntPtr.Zero) { ReleaseDC(IntPtr.Zero, hdcScreen); return null; }
        IntPtr hBmp = CreateCompatibleBitmap(hdcScreen, w, h);
        if (hBmp == IntPtr.Zero) { DeleteDC(hdcMem); ReleaseDC(IntPtr.Zero, hdcScreen); return null; }
        IntPtr old = SelectObject(hdcMem, hBmp);
        bool ok = false;
        try
        {
            ok = PrintWindow(hwnd, hdcMem, flags);
            GdiFlush();
        }
        finally { SelectObject(hdcMem, old); }
        callOk = ok;
        Bitmap rgb = null;
        if (ok)
        {
            try
            {
                using (Bitmap src = Image.FromHbitmap(hBmp))
                {
                    rgb = src.Clone(new Rectangle(0, 0, w, h), PixelFormat.Format24bppRgb);
                }
                colors = CountDistinctColors(rgb);
            }
            catch
            {
                if (rgb != null) { rgb.Dispose(); rgb = null; }
            }
        }
        DeleteObject(hBmp);
        DeleteDC(hdcMem);
        ReleaseDC(IntPtr.Zero, hdcScreen);
        return rgb;
    }

    private static Bitmap GrabScreen(IntPtr hwnd, int w, int h, out int colors)
    {
        colors = 0;
        POINT origin = new POINT();
        if (!ClientToScreen(hwnd, ref origin)) throw new InvalidOperationException("ClientToScreen failed");
        using (var tmp = new Bitmap(w, h, PixelFormat.Format32bppArgb))
        {
            using (Graphics g = Graphics.FromImage(tmp))
            {
                g.CopyFromScreen(origin.X, origin.Y, 0, 0, new Size(w, h), CopyPixelOperation.SourceCopy);
            }
            Bitmap rgb = tmp.Clone(new Rectangle(0, 0, w, h), PixelFormat.Format24bppRgb);
            colors = CountDistinctColors(rgb);
            return rgb;
        }
    }

    // PrintWindow flags: 0x1 = PW_CLIENTONLY, 0x2 = PW_RENDERFULLCONTENT.
    public static UiShotResult Capture(IntPtr hwnd, string outputPath, string method)
    {
        EnableDpiAwareness();
        var res = new UiShotResult();
        string notes = "";
        string m = (method ?? "Auto").Trim();
        int w, h;
        GetClientSize(hwnd, out w, out h);
        res.Width = w;
        res.Height = h;
        if (w <= 0 || h <= 0 || !IsAlive(hwnd)) { res.Detail = "window has no capturable client area"; return res; }

        bool auto = m.Equals("Auto", StringComparison.OrdinalIgnoreCase);
        bool wantPrint = auto || m.Equals("PrintWindow", StringComparison.OrdinalIgnoreCase);
        if (wantPrint)
        {
            foreach (uint flags in new uint[] { 3u, 1u })
            {
                bool callOk;
                int colors;
                Bitmap bmp = GrabPrintWindow(hwnd, flags, w, h, out callOk, out colors);
                if (bmp == null)
                {
                    notes += (notes.Length > 0 ? "; " : "") + "PrintWindow flags=0x" + flags.ToString("X") + " " + (callOk ? "returned true but produced no bitmap" : "returned false");
                    continue;
                }
                using (bmp)
                {
                    if (callOk && bmp.Width == w && bmp.Height == h && colors > 2)
                    {
                        bmp.Save(outputPath, ImageFormat.Png);
                        res.Ok = true;
                        res.Backend = flags == 3 ? "PrintWindow(PW_CLIENTONLY|PW_RENDERFULLCONTENT)" : "PrintWindow(PW_CLIENTONLY)";
                        res.Width = bmp.Width;
                        res.Height = bmp.Height;
                        res.DistinctColors = colors;
                        res.Detail = notes.Length > 0 ? notes : "first choice succeeded";
                        return res;
                    }
                    notes += (notes.Length > 0 ? "; " : "") + "PrintWindow flags=0x" + flags.ToString("X") + (callOk ? " looked blank (distinct colors=" + colors + ")" : " returned false");
                }
            }
            if (!auto)
            {
                res.Detail = "PrintWindow capture failed: " + notes;
                return res;
            }
        }

        // CopyFromScreen path (explicit Screen mode, or Auto fallback).
        try
        {
            BringToForeground(hwnd);
            Sleep(300);
            int colors;
            using (Bitmap bmp = GrabScreen(hwnd, w, h, out colors))
            {
                if (colors <= 2)
                {
                    notes += (notes.Length > 0 ? "; " : "") + "CopyFromScreen image looked uniform (distinct colors=" + colors + ")";
                    res.DistinctColors = colors;
                    res.Detail = "capture failed: " + notes;
                    return res;
                }
                bmp.Save(outputPath, ImageFormat.Png);
                res.Ok = true;
                res.Backend = "CopyFromScreen(client area)";
                res.Width = bmp.Width;
                res.Height = bmp.Height;
                res.DistinctColors = colors;
                res.Detail = notes;
                return res;
            }
        }
        catch (Exception ex)
        {
            notes += (notes.Length > 0 ? "; " : "") + "CopyFromScreen threw " + ex.GetType().Name + ": " + ex.Message;
        }
        res.Detail = "capture failed: " + notes;
        return res;
    }
}
'@ -ReferencedAssemblies $drawingRefs -ErrorAction Stop

[void][UiShotNative]::EnableDpiAwareness()

$script:exitCode = 0
$proc = $null
$runDir = $null
$runRoot = [IO.Path]::GetFullPath((Join-Path ([IO.Path]::GetTempPath()) 'claude-switch-ui-shot'))
$hwnd = [IntPtr]::Zero
$closeOutcome = 'not-started'
$sandboxOutcome = 'not-created'
$report = [ordered]@{}
$exitCodeFinal = 0

function Write-Err([string]$Message) { [Console]::Error.WriteLine("ui-shot: ERROR: $Message") }

# Two concurrent runs would race each other's launched instance (the app is a
# single-instance process). Serialize captures in this logon session.
$captureLock = $null
$lockHeld = $false
try {
    $captureLock = [System.Threading.Mutex]::new($false, 'Local\ClaudeSwitch.UiShot.Capture.v1')
    try { $lockHeld = $captureLock.WaitOne(0) }
    catch [System.Threading.AbandonedMutexException] { $lockHeld = $true }
} catch {
    Write-Err "could not open the ui-shot launcher lock: $($_.Exception.Message)"
    exit 1
}
if (-not $lockHeld) {
    Write-Err "another ui-shot.ps1 capture is already running in this session; refusing a concurrent launch (pid $PID)"
    $captureLock.Dispose()
    exit 1
}

try {
    if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) { throw "executable not found: $ExePath" }
    $exe = Get-Item -LiteralPath $ExePath
    $outFull = [IO.Path]::GetFullPath($OutputPath, (Get-Location).ProviderPath)
    $outDir = Split-Path -Parent $outFull
    if ($outDir -and -not (Test-Path -LiteralPath $outDir)) { [void](New-Item -ItemType Directory -Path $outDir -Force) }
    if (Test-Path -LiteralPath $outFull -PathType Container) { throw "OutputPath is a directory: $outFull" }
    $reportFull = $null
    if ($ReportPath) {
        $reportFull = [IO.Path]::GetFullPath($ReportPath, (Get-Location).ProviderPath)
        $reportDir = Split-Path -Parent $reportFull
        if ($reportDir -and -not (Test-Path -LiteralPath $reportDir)) { [void](New-Item -ItemType Directory -Path $reportDir -Force) }
    }

    # Never touch a user-owned instance: refuse before launching anything.
    $existing = [UiShotNative]::DetectExistingInstance($InstanceMutex, $WindowClass)
    if ($existing) {
        throw "已有 ClaudeSwitch 实例在运行或残留窗口（$existing）。本脚本不会附加、截图或关闭非自己启动的实例；请先手动关闭现有实例再重试。"
    }

    $exeSha = (Get-FileHash -LiteralPath $exe.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $exeSize = $exe.Length

    # Isolated per-run data sandbox (only the child process sees these env vars).
    $runDir = Join-Path $runRoot ((Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + $PID + '-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
    $localAppData = Join-Path $runDir 'LocalAppData'
    $userProfile = Join-Path $runDir 'UserProfile'
    $appData = Join-Path $runDir 'AppData\Roaming'
    $tempDir = Join-Path $runDir 'Temp'
    $claudeDir = Join-Path $userProfile '.claude'
    foreach ($d in @($runDir, $localAppData, $userProfile, $appData, $tempDir, $claudeDir)) {
        [void](New-Item -ItemType Directory -Path $d -Force)
    }
    $sandboxId = [guid]::NewGuid().ToString('N')
    Set-Content -LiteralPath (Join-Path $runDir '.ui-shot-sandbox') -Value $sandboxId -Encoding utf8
    $sandboxOutcome = 'active'

    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $exe.FullName
    $psi.WorkingDirectory = $exe.DirectoryName
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.Environment['LOCALAPPDATA'] = $localAppData
    $psi.Environment['USERPROFILE'] = $userProfile
    $psi.Environment['APPDATA'] = $appData
    $psi.Environment['HOME'] = $userProfile
    $psi.Environment['TEMP'] = $tempDir
    $psi.Environment['TMP'] = $tempDir
    $psi.Environment['CLAUDE_CONFIG_DIR'] = $claudeDir

    Write-Output "ui-shot: launching $($exe.Name) (pid pending) with isolated LOCALAPPDATA/USERPROFILE/APPDATA/HOME/TEMP/CLAUDE_CONFIG_DIR"
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $proc = [System.Diagnostics.Process]::Start($psi)
    if ($null -eq $proc) { throw "Process.Start returned null for $($exe.FullName)" }
    $closeOutcome = 'running'

    # Wait for a visible top-level window owned by THIS pid.
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    while ($true) {
        $hwnd = [UiShotNative]::FindOwnedWindowOnce($proc.Id, $WindowClass)
        if ($hwnd -ne [IntPtr]::Zero) { break }
        if ($proc.HasExited) { throw "process exited before a visible main window appeared (exit code $($proc.ExitCode))" }
        if ([DateTime]::UtcNow -ge $deadline) { throw "timed out after $TimeoutSeconds s waiting for visible window class '$WindowClass' owned by pid $($proc.Id)" }
        Start-Sleep -Milliseconds 100
    }
    $windowTitle = [UiShotNative]::GetTitle($hwnd)
    $foundMs = [int]$sw.ElapsedMilliseconds

    # Let the first paint settle and confirm the client size is stable.
    $settleStart = [DateTime]::UtcNow
    $lastW = -1; $lastH = -1; $stable = 0
    while ($true) {
        $cw = 0; $ch = 0
        [void][UiShotNative]::GetClientSize($hwnd, [ref]$cw, [ref]$ch)
        if ($cw -gt 0 -and $cw -eq $lastW -and $ch -eq $lastH) { $stable++ } else { $stable = 0 }
        $lastW = $cw; $lastH = $ch
        $elapsed = ([DateTime]::UtcNow - $settleStart).TotalMilliseconds
        if ($proc.HasExited) { throw "process exited while waiting for first paint (exit code $($proc.ExitCode))" }
        if ($stable -ge 2 -and $elapsed -ge $SettleMilliseconds) { break }
        if ($elapsed -ge ($SettleMilliseconds + 3000)) { throw "client area did not become visible/stable on pid $($proc.Id) (last size ${cw}x${ch})" }
        Start-Sleep -Milliseconds 120
    }
    if (-not [UiShotNative]::IsAlive($hwnd)) { throw "main window disappeared before capture" }

    $before = [UiShotNative]::GetRectSummary($hwnd)
    $result = [UiShotNative]::Capture($hwnd, $outFull, $Method)
    if (-not $result.Ok) { throw $result.Detail }
    $after = [UiShotNative]::GetRectSummary($hwnd)

    $img = Get-Item -LiteralPath $outFull
    $ims = [System.Drawing.Image]::FromFile($outFull)
    try { $imgW = $ims.Width; $imgH = $ims.Height } finally { $ims.Dispose() }
    $imgSha = (Get-FileHash -LiteralPath $outFull -Algorithm SHA256).Hash.ToLowerInvariant()

    Write-Output "ui-shot: OK"
    Write-Output "  output=$outFull"
    Write-Output "  method_requested=$Method method_used=$($result.Backend)"
    Write-Output "  image=${imgW}x${imgH} bytes=$($img.Length) distinct_colors=$($result.DistinctColors)"
    Write-Output "  process_name=$($proc.ProcessName) pid=$($proc.Id) found_ms=$foundMs"
    Write-Output "  window_title=$windowTitle window_class=$WindowClass"
    Write-Output "  geometry=$after"
    Write-Output "  exe=$($exe.FullName) exe_sha256=$exeSha exe_bytes=$exeSize"
    Write-Output "  backend_detail=$($result.Detail)"

    $report = [ordered]@{
        tool = 'scripts/ui-shot.ps1'
        captured_at = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ssK')
        output = [ordered]@{ path = $outFull; width = $imgW; height = $imgH; bytes = $img.Length; sha256 = $imgSha; distinct_colors = $result.DistinctColors }
        capture = [ordered]@{ method_requested = $Method; method_used = $result.Backend; detail = $result.Detail; geometry_before = $before; geometry_after = $after }
        exe = [ordered]@{ path = $exe.FullName; bytes = $exeSize; sha256 = $exeSha; last_write_time = $exe.LastWriteTime.ToString('yyyy-MM-ddTHH:mm:ssK') }
        window = [ordered]@{ pid = $proc.Id; process_name = $proc.ProcessName; title = $windowTitle; class = $WindowClass; found_after_ms = $foundMs }
        isolation = [ordered]@{ child_env_overridden = @('LOCALAPPDATA', 'USERPROFILE', 'APPDATA', 'HOME', 'TEMP', 'TMP', 'CLAUDE_CONFIG_DIR'); kept = [bool]$KeepSandbox }
    }
} catch {
    $script:exitCode = 1
    Write-Err $_.Exception.Message
} finally {
    # Close ONLY the process this script started.
    if ($null -ne $proc) {
        try {
            if (-not $proc.HasExited) {
                if ($hwnd -ne [IntPtr]::Zero -and [UiShotNative]::IsAlive($hwnd)) {
                    [void][UiShotNative]::RequestClose($hwnd)   # WM_CLOSE
                    if ($proc.WaitForExit(5000)) { $closeOutcome = 'wm-close-exit' }
                    else {
                        $proc.Kill()                          # own PID, cleanup only
                        if ($proc.WaitForExit(5000)) { $closeOutcome = 'killed-after-grace' } else { $closeOutcome = 'still-running' }
                    }
                } else {
                    if ($proc.WaitForExit(500)) { $closeOutcome = 'exited-on-own' }
                    else {
                        $proc.Kill()
                        if ($proc.WaitForExit(5000)) { $closeOutcome = 'killed-after-grace' } else { $closeOutcome = 'still-running' }
                    }
                }
            } elseif ($closeOutcome -eq 'running') { $closeOutcome = 'exited-on-own' }
            if ($proc.HasExited) {
                Write-Output "ui-shot: cleanup closed own pid $($proc.Id): $closeOutcome (exit_code=$($proc.ExitCode))"
                $report['cleanup'] = [ordered]@{ pid = $proc.Id; outcome = $closeOutcome; exit_code = $proc.ExitCode }
            } else {
                Write-Err "own process pid $($proc.Id) is still running after Kill; not touching other processes"
                $script:exitCode = 1
            }
        } catch {
            Write-Err "cleanup of own pid $($proc.Id) failed: $($_.Exception.Message)"
            $script:exitCode = 1
        }
    }

    # Remove only our marked sandbox under the dedicated temp root.
    if ($runDir -and (Test-Path -LiteralPath $runDir)) {
        if ($KeepSandbox) {
            $sandboxOutcome = 'kept'
            Write-Output "ui-shot: sandbox kept at $runDir"
            $report['isolation']['kept'] = $true
        } else {
            try {
                $resolved = [IO.Path]::GetFullPath($runDir)
                $prefix = $runRoot.TrimEnd('\') + '\'
                $marker = Join-Path $resolved '.ui-shot-sandbox'
                if (-not $resolved.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) { throw "refusing to clean a path outside $runRoot" }
                if (-not (Test-Path -LiteralPath $marker -PathType Leaf)) { throw "sandbox marker missing; refusing to clean" }
                if ((Get-Content -LiteralPath $marker -Raw).Trim() -ne $sandboxId) { throw "sandbox marker mismatch; refusing to clean" }
                Remove-Item -LiteralPath $resolved -Recurse -Force -ErrorAction Stop
                $sandboxOutcome = 'removed'
                if ($report.Contains('isolation')) { $report['isolation']['kept'] = $false }
            } catch {
                $sandboxOutcome = 'cleanup-failed'
                Write-Err "sandbox cleanup failed (path kept: $runDir): $($_.Exception.Message)"
            }
        }
    }
    if ($report.Contains('isolation')) { $report['isolation']['sandbox_disposition'] = $sandboxOutcome }

    if ($reportFull) {
        try {
            $report['result'] = if ($script:exitCode -eq 0) { 'ok' } else { 'failed' }
            $report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $reportFull -Encoding utf8
        } catch {
            Write-Err "could not write report ${reportFull}: $($_.Exception.Message)"
        }
    }
    if ($lockHeld -and $null -ne $captureLock) {
        try { $captureLock.ReleaseMutex() } catch { }
    }
    if ($null -ne $captureLock) { $captureLock.Dispose() }
}

exit $script:exitCode
