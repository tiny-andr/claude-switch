; ============================================================================
; ClaudeSwitch per-user Windows installer (Inno Setup 6.x).
;
; Build from the repository root with: pwsh -NoProfile -File installer\build.ps1
; That script reads the version from Cargo.toml and the product name/platform/architecture
; from the single machine-readable release-identity.json, then passes them to ISCC.
;
; Output (fixed rule): dist\<product_name>-v<version>-<windows_platform>-<windows_arch>.exe
; For the current identity: dist\ClaudeSwitch-v<version>-win-x64.exe
; Installs for the current user under %LOCALAPPDATA%\Programs\ClaudeSwitch with
; no UAC prompt. User data in %LOCALAPPDATA%\ClaudeSwitch is never touched.
;
; Two different exit policies on purpose:
;   Setup (manual install/upgrade): post the app's private graceful-exit message
;   to its stable main window (or wait for the PID supplied by self-upgrade),
;   wait for the process object to be signaled, and abort on timeout.
;   Uninstall: after the user confirms, terminate every process whose image is
;   under {app} and wait for each process object, then let Inno delete files.
; ============================================================================

; ---- VERSION AND IDENTITY ARE SUPPLIED BY installer\build.ps1 ----
; AppVersion is the numeric x.y.z from Cargo.toml [package]; product, executable, publisher,
; URLs and platform/architecture tags come from release-identity.json. There is deliberately
; no fallback value: compiling this script without the build script's /D defines must fail
; instead of silently producing an installer with a stale or guessed identity.
#ifndef AppVersion
  #error AppVersion is required; build with installer\build.ps1 (single source: Cargo.toml [package] version)
#endif
; Product name, executable name, publisher, URL and the win/x64 naming tags have exactly
; one definition: <repo>\release-identity.json. build.ps1 validates that file and forwards
; them as /D defines; build.rs compiles the same file into src/upgrade.rs for update
; validation and PE VERSIONINFO. Do not duplicate those literals in this script.
#ifndef ProductName
  #error ProductName is required; build with installer\build.ps1 (single source: release-identity.json)
#endif
#ifndef AppExeName
  #error AppExeName is required; build with installer\build.ps1 (single source: release-identity.json)
#endif
#ifndef PublisherName
  #error PublisherName is required; build with installer\build.ps1 (single source: release-identity.json)
#endif
#ifndef ProjectUrl
  #error ProjectUrl is required; build with installer\build.ps1 (single source: release-identity.json)
#endif
#ifndef WindowsPlatform
  #error WindowsPlatform is required; build with installer\build.ps1 (single source: release-identity.json)
#endif
#ifndef WindowsArch
  #error WindowsArch is required; build with installer\build.ps1 (single source: release-identity.json)
#endif

; ---- PROJECT-SPECIFIC STATIC VALUES ---------------------------------------
; Stable AppId: keep this GUID for every release so upgrades replace in place.
#define AppId "{{7D3C5A1E-2B64-4F08-9E51-6A0B8D4C2F17}"
#define ReleaseFilesDir "..\target\release"
#define SetupIcon "..\resources\app.ico"
#define OutputDir "..\dist"
; HKCU Run value written only when the opt-in autostart task is selected; the
; value name and command format match src/autostart.rs.
#define AutostartValueName "ClaudeSwitch"
; Shared with src/instance.rs: the stable top-level window, the lifetime
; single-instance mutex, and WM_APP + 0x72 (the private graceful-exit request).
#define AppWindowClass "ClaudeSwitch.Ui.Main"
#define AppLivenessMutex "Local\ClaudeSwitch.SingleInstance.v1"
#define AppExitMessage "$8072"
; ---------------------------------------------------------------------------

[Setup]
AppId={#AppId}
AppName={#ProductName}
AppVersion={#AppVersion}
AppVerName={#ProductName} {#AppVersion}
AppPublisher={#PublisherName}
AppPublisherURL={#ProjectUrl}
AppSupportURL={#ProjectUrl}/issues
AppUpdatesURL={#ProjectUrl}/releases
VersionInfoVersion={#AppVersion}.0
VersionInfoProductVersion={#AppVersion}
VersionInfoCompany={#PublisherName}
VersionInfoDescription={#ProductName} Setup
VersionInfoProductName={#ProductName}
DefaultDirName={localappdata}\Programs\{#ProductName}
PrivilegesRequired=lowest
UsedUserAreasWarning=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
DefaultGroupName={#ProductName}
DisableProgramGroupPage=yes
DisableWelcomePage=no
AllowUNCPath=no
OutputDir={#OutputDir}
; Fixed artifact rule: <product_name>-v<version>-<windows_platform>-<windows_arch>.
OutputBaseFilename={#ProductName}-v{#AppVersion}-{#WindowsPlatform}-{#WindowsArch}
SetupIconFile={#SetupIcon}
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#ProductName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; The [Code] section owns Setup's exit handshake. Keep Restart Manager out of
; the way so it cannot race that handshake or turn close-to-tray into a hang.
CloseApplications=no
RestartApplications=no

[Languages]
; The app ships complete user-facing text in English and Simplified Chinese.
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[CustomMessages]
english.AutostartTask=Start {#ProductName} when Windows starts
chinesesimplified.AutostartTask=开机时自动启动 {#ProductName}
; Setup only. Uninstall has no "please exit first" prompt.
english.WaitForExitFailed={#ProductName} did not finish closing in time. Nothing was installed; exit it from the notification area and run Setup again.
english.AppMustExit={#ProductName} did not exit in time. Nothing was installed; exit it (including any headless command or the notification-area icon), then run Setup again.
chinesesimplified.WaitForExitFailed={#ProductName} 未能在限定时间内退出，尚未安装任何文件。请从通知区域退出程序后重新运行安装程序。
chinesesimplified.AppMustExit={#ProductName} 未能及时退出，尚未安装任何文件。请先退出程序（包括无窗口的命令行进程或通知区域中的图标），然后重新运行安装程序。
english.UninstallKillFailed=A {#ProductName} process running from the installation folder could not be stopped, so uninstall was cancelled. No files were removed.
chinesesimplified.UninstallKillFailed=无法结束正在从安装目录运行的 {#ProductName} 进程，卸载已取消，尚未删除任何文件。

[Tasks]
; Desktop shortcut: checked by default, the user may opt out.
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
; Start with Windows: opt-in only, unchecked by default.
Name: "autostart"; Description: "{cm:AutostartTask}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; One executable serves both the GUI and the console control surface.
Source: "{#ReleaseFilesDir}\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; Upgrade from builds that shipped a separate console binary drop that stale
; copy so scripts cannot keep launching an outdated ClaudeSwitchCli.exe.
Type: files; Name: "{app}\ClaudeSwitchCli.exe"

[Icons]
Name: "{autoprograms}\{#ProductName}"; Filename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#ProductName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Registry]
; Written only when the user ticks the unchecked-by-default autostart task.
; Command format matches src/autostart.rs: "<quoted exe>" --autostart.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#AutostartValueName}"; ValueData: """{app}\{#AppExeName}"" --autostart"; Tasks: autostart; Flags: uninsdeletevalue

[Run]
; Finish-page checkbox, checked by default in the interactive wizard and
; skipped for silent installs.
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#ProductName}}"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent
; Silent self-upgrade relaunch only when the caller explicitly passed /RELAUNCH=1.
Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; Flags: nowait; Check: RelaunchRequested

[Code]
type
  { PROCESSENTRY32W as laid out in Inno's 32-bit engine. szExeFile is kept so
    SizeOf matches; cleanup identifies processes by full image path. }
  TProcessEntry32W = record
    dwSize: DWORD;
    cntUsage: DWORD;
    th32ProcessID: DWORD;
    th32DefaultHeapID: DWORD;
    th32ModuleID: DWORD;
    cntThreads: DWORD;
    th32ParentProcessID: DWORD;
    pcPriClassBase: Longint;
    dwFlags: DWORD;
    szExeFile: array[0..259] of Char;
  end;

const
  { Exit request posted to the anchor window for Setup's graceful handshake.
    Uninstall does not use this message. }
  WM_EXIT_FOR_UPDATE = {#AppExitMessage};
  PROCESS_SYNCHRONIZE = $00100000;
  PROCESS_TERMINATE = $0001;
  PROCESS_QUERY_LIMITED_INFORMATION = $1000;
  TH32CS_SNAPPROCESS = $00000002;
  INVALID_HANDLE_VALUE = $FFFFFFFF;
  MAX_EXE_PATH = 1024;
  WAIT_SIGNALED = 0;
  ERROR_INVALID_PARAMETER = 87;
  SELF_UPDATE_WAIT_MS = 120000;
  INTERACTIVE_EXIT_WAIT_MS = 30000;
  KILL_WAIT_MS = 10000;

function WinOpenProcess(DesiredAccess: DWORD; InheritHandle: BOOL; ProcessId: DWORD): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function WinTerminateProcess(Process: THandle; ExitCode: DWORD): BOOL;
  external 'TerminateProcess@kernel32.dll stdcall';
function WinGetCurrentProcessId: DWORD;
  external 'GetCurrentProcessId@kernel32.dll stdcall';
function WinCreateToolhelp32Snapshot(Flags, ProcessId: DWORD): DWORD;
  external 'CreateToolhelp32Snapshot@kernel32.dll stdcall';
function WinProcess32First(Snapshot: DWORD; var Entry: TProcessEntry32W): BOOL;
  external 'Process32FirstW@kernel32.dll stdcall';
function WinProcess32Next(Snapshot: DWORD; var Entry: TProcessEntry32W): BOOL;
  external 'Process32NextW@kernel32.dll stdcall';
function WinQueryFullProcessImageName(Process: THandle; Flags: DWORD; ExeName: String; var Size: DWORD): BOOL;
  external 'QueryFullProcessImageNameW@kernel32.dll stdcall';
function WinWaitForSingleObject(Handle: THandle; Milliseconds: DWORD): DWORD;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function WinCloseHandle(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';
function WinPostMessage(Window: HWND; Msg: UINT; WParam: Longint; LParam: Longint): BOOL;
  external 'PostMessageW@user32.dll stdcall';
function WinThreadProcessId(Window: HWND; var ProcessId: DWORD): DWORD;
  external 'GetWindowThreadProcessId@user32.dll stdcall';
function WinGetLastError: DWORD;
  external 'GetLastError@kernel32.dll stdcall';

{ True only once the process object is signaled: all its threads, windows and
  handles are gone and the exe is no longer locked by that process.
  OpenProcess failure is NOT success: access denied means liveness could not
  be verified. Only "no such process" counts as already exited. }
function WaitForPidToExit(ProcessId: DWORD; TimeoutMs: DWORD): Boolean;
var
  ProcessHandle: THandle;
  WaitResult: DWORD;
  LastError: DWORD;
begin
  Result := False;
  if ProcessId = 0 then
  begin
    Result := True;
    Exit;
  end;
  ProcessHandle := WinOpenProcess(PROCESS_SYNCHRONIZE, False, ProcessId);
  if ProcessHandle = 0 then
  begin
    LastError := WinGetLastError;
    Result := LastError = ERROR_INVALID_PARAMETER; { no such process: already exited }
    Exit;
  end;
  WaitResult := WinWaitForSingleObject(ProcessHandle, TimeoutMs);
  WinCloseHandle(ProcessHandle);
  Result := WaitResult = WAIT_SIGNALED;
end;

{ Ask a running ClaudeSwitch to leave gracefully, then wait for its process to
  end. Returns False on timeout OR when the app is alive but cannot be reached,
  so every caller aborts before touching locked files. Never signals by force. }
function AskAppToExit(TimeoutMs: DWORD): Boolean;
var
  Window: HWND;
  ProcessId: DWORD;
begin
  Window := FindWindowByClassName('{#AppWindowClass}');
  if Window = 0 then
  begin
    { No anchor window. The lifetime mutex distinguishes "genuinely not running"
      from "running without a top-level window" (CLI command, startup before
      window creation, shutdown after window destruction). The latter cannot be
      reached by PostMessage: refuse, do not guess. }
    Result := not CheckForMutexes('{#AppLivenessMutex}');
    Exit;
  end;
  ProcessId := 0;
  WinThreadProcessId(Window, ProcessId);
  if ProcessId = 0 then
  begin
    { Window vanished between the calls: fall back to the liveness probe. }
    Result := not CheckForMutexes('{#AppLivenessMutex}');
    Exit;
  end;
  if not WinPostMessage(Window, WM_EXIT_FOR_UPDATE, 0, 0) then
  begin
    Result := False; { not delivered (for example blocked by UIPI) }
    Exit;
  end;
  Result := WaitForPidToExit(ProcessId, TimeoutMs);
end;

{ True when ImagePath is an executable living inside the install directory. }
function IsInstalledImage(const ImagePath: String): Boolean;
var
  AppDir: String;
begin
  AppDir := AddBackslash(ExpandConstant('{app}'));
  Result := Pos(Lowercase(AppDir), Lowercase(ImagePath)) = 1;
end;

{ UNINSTALL POLICY: terminate, do not ask. Enumerates every process, keeps the
  ones whose executable image is under the install directory (main exe, hidden
  or tray-only instances, unresponsive older builds, helper executables),
  terminates each and waits until its process object is signaled. Inno's own
  uninstaller processes are skipped by name (unins*.exe). Returns False if a
  target could not be proven dead so the caller aborts before deleting files. }
function TerminateInstalledProcesses: Boolean;
var
  Snapshot: DWORD;
  Entry: TProcessEntry32W;
  CurrentPid: DWORD;
  ProcessHandle: THandle;
  ImagePath: String;
  ImageSize: DWORD;
  EntryName: String;
  FileName: String;
  WaitResult: DWORD;
  LastError: DWORD;
  I: Integer;
begin
  Result := True;
  Snapshot := WinCreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
  if Snapshot = INVALID_HANDLE_VALUE then
  begin
    Log('Uninstall cleanup: CreateToolhelp32Snapshot failed.');
    Result := False;
    Exit;
  end;
  CurrentPid := WinGetCurrentProcessId;
  Entry.dwSize := SizeOf(Entry);
  if WinProcess32First(Snapshot, Entry) then
  begin
    repeat
      if (Entry.th32ProcessID <> 0) and (Entry.th32ProcessID <> CurrentPid) then
      begin
        EntryName := '';
        for I := 0 to 259 do
          if Entry.szExeFile[I] <> #0 then
            EntryName := EntryName + Entry.szExeFile[I];
        ProcessHandle := WinOpenProcess(PROCESS_TERMINATE or PROCESS_SYNCHRONIZE or PROCESS_QUERY_LIMITED_INFORMATION, False, Entry.th32ProcessID);
        if ProcessHandle <> 0 then
        begin
          ImagePath := '';
          ImageSize := MAX_EXE_PATH;
          SetLength(ImagePath, MAX_EXE_PATH);
          if WinQueryFullProcessImageName(ProcessHandle, 0, ImagePath, ImageSize) then
          begin
            SetLength(ImagePath, ImageSize);
            FileName := Lowercase(ExtractFileName(ImagePath));
            if (Copy(FileName, 1, 5) <> 'unins') and IsInstalledImage(ImagePath) then
            begin
              Log('Uninstall cleanup: terminating ' + ImagePath);
              WinTerminateProcess(ProcessHandle, 1);
              WaitResult := WinWaitForSingleObject(ProcessHandle, KILL_WAIT_MS);
              if WaitResult <> WAIT_SIGNALED then
              begin
                Log('Uninstall cleanup: process still alive after termination.');
                Result := False;
              end;
            end;
          end
          else if Lowercase(EntryName) = Lowercase('{#AppExeName}') then
          begin
            { Could not read the image path. If the name is our main exe we
              cannot prove it is unrelated, so refuse to continue blindly. }
            Log('Uninstall cleanup: cannot query image path of ' + EntryName);
            Result := False;
          end;
          WinCloseHandle(ProcessHandle);
        end
        else if Lowercase(EntryName) = Lowercase('{#AppExeName}') then
        begin
          LastError := WinGetLastError;
          if LastError <> ERROR_INVALID_PARAMETER then
          begin
            { Typically a process running at a higher integrity level than this
              uninstaller. It is still alive, so do not pretend cleanup succeeded.
              ERROR_INVALID_PARAMETER means it exited between snapshot and open. }
            Log('Uninstall cleanup: cannot open ' + EntryName + ' for termination.');
            Result := False;
          end;
        end;
      end;
    until not WinProcess32Next(Snapshot, Entry);
  end;
  WinCloseHandle(Snapshot);
end;

{ Called by Setup before any file is installed. Returning a non-empty string
  aborts installation without modifying installed files. Never force-kills. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  LauncherPid: DWORD;
begin
  Result := '';
  NeedsRestart := False;
  { Self-upgrade: the verified installer was started with /WAITPID=<app pid>
    and the app is now exiting through its normal shutdown path. }
  LauncherPid := StrToIntDef(ExpandConstant('{param:WAITPID|}'), 0);
  if LauncherPid <> 0 then
  begin
    if not WaitForPidToExit(LauncherPid, SELF_UPDATE_WAIT_MS) then
    begin
      Result := CustomMessage('WaitForExitFailed');
      Exit;
    end;
  end;
  { Manual install / upgrade / reinstall: ask any remaining instance to exit. }
  if not AskAppToExit(INTERACTIVE_EXIT_WAIT_MS) then
    Result := CustomMessage('AppMustExit');
end;

{ No prompt and no early exit request: this runs before Inno asks the user to
  confirm. The forced stop happens after confirmation, before file deletion. }
function InitializeUninstall(): Boolean;
begin
  Result := True;
end;

function RelaunchRequested: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

{ Uninstall cleanup runs after the user confirmed and before Inno deletes any
  installed file. Terminating the app here is intentional: uninstall does not
  depend on the app cooperating, and a forced stop skips the app's own cleanup.
  If termination cannot be verified the exception aborts before any deletion.
  Then remove only registrations owned by this app. Provider vault, prefs,
  proxy settings and Claude Code configuration under user data folders stay. }
procedure CurUninstallStepChanged(UninstallStep: TUninstallStep);
begin
  if UninstallStep = usUninstall then
  begin
    if not TerminateInstalledProcesses then
      RaiseException(CustomMessage('UninstallKillFailed'));
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', '{#AutostartValueName}');
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run', '{#AutostartValueName}');
  end;
end;
