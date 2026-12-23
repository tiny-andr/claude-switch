; ClaudeSwitch per-user Windows installer (Inno Setup 6.5+).
;
; Build from the repository root after `cargo build --release --locked`:
;   ISCC.exe /DAppVersion=<version> installer\ClaudeSwitch.iss
;
; Output: dist\ClaudeSwitch-v<version>-win-x64.exe
; Installs for the current user under %LOCALAPPDATA%\Programs\ClaudeSwitch with no UAC
; prompt. User data in %LOCALAPPDATA%\ClaudeSwitch (vault, prefs, proxy, update cache) is
; never touched by setup or uninstall.

#ifndef AppVersion
  #define AppVersion "1.2.2"
#endif

#define AppName "ClaudeSwitch"
#define AppExe "ClaudeSwitch.exe"
#define AppPublisher "tiny-andr"
#define AppUrl "https://github.com/tiny-andr/claude-switch"

[Setup]
; AppId is stable across versions: it is how setup finds an existing installation to
; upgrade in place and how Apps & Features groups its uninstall entry.
AppId={{7D3C5A1E-2B64-4F08-9E51-6A0B8D4C2F17}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases
VersionInfoVersion={#AppVersion}.0
VersionInfoProductVersion={#AppVersion}
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} Setup
VersionInfoProductName={#AppName}
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
UsedUserAreasWarning=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir=..\dist
OutputBaseFilename=ClaudeSwitch-v{#AppVersion}-win-x64
SetupIconFile=..\resources\app.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; The app owns its own exit handshake below; Restart Manager's WM_CLOSE would merely hide
; the tray-resident window and leave every executable file locked.
CloseApplications=no
RestartApplications=no
AllowUNCPath=no
DisableWelcomePage=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[CustomMessages]
english.WaitForExitTimedOut=ClaudeSwitch did not finish closing in time. Nothing was installed. Run the installer again.
english.RunningAppBlocked=ClaudeSwitch is still running. Right-click its icon in the system tray, choose Exit, and then run the installer again.
chinesesimplified.WaitForExitTimedOut=ClaudeSwitch 未能在限定时间内退出，未安装任何内容。请重新运行安装程序。
chinesesimplified.RunningAppBlocked=ClaudeSwitch 仍在运行。请右键单击系统托盘中的 ClaudeSwitch 图标并选择“退出”，然后重新运行安装程序。

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; One executable serves both the GUI and the console control surface (ClaudeSwitch.exe <command>).
Source: "..\target\release\ClaudeSwitch.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; Upgrades from builds that shipped a separate console binary drop that stale copy, so scripts
; cannot keep launching an outdated ClaudeSwitchCli.exe next to the merged executable.
Type: files; Name: "{app}\ClaudeSwitchCli.exe"

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent
; Self-upgrade passes /RELAUNCH=1 so the new version starts again after a silent install.
Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"; Flags: nowait; Check: ShouldRelaunchSilently

[Code]
const
  ClaudeWindowClass = 'ClaudeSwitch.Ui.Main';
  WM_EXIT_FOR_UPDATE = $8072; { WM_APP + 0x72, shared with src/instance.rs }
  SYNCHRONIZE = $00100000;
  WAIT_OBJECT_0 = 0;
  AUTO_EXIT_TIMEOUT_MS = 120000;
  MANUAL_EXIT_TIMEOUT_MS = 30000;

function ApiOpenProcess(dwDesiredAccess: DWORD; bInheritHandle: BOOL; dwProcessId: DWORD): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function ApiWaitForSingleObject(hHandle: THandle; dwMilliseconds: DWORD): DWORD;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function ApiCloseHandle(hObject: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';
function ApiPostMessageW(hWnd: HWND; Msg: UINT; wParam: Longint; lParam: Longint): BOOL;
  external 'PostMessageW@user32.dll stdcall';
procedure ApiSleep(dwMilliseconds: DWORD);
  external 'Sleep@kernel32.dll stdcall';

{ Wait for the process started by our verified self-upgrade to close normally. }
function WaitForProcessExit(Pid: DWORD; TimeoutMs: DWORD): Boolean;
var
  H: THandle;
  WaitResult: DWORD;
begin
  Result := True;
  if Pid = 0 then
    Exit;
  H := ApiOpenProcess(SYNCHRONIZE, False, Pid);
  if H = 0 then
    Exit; { already gone }
  WaitResult := ApiWaitForSingleObject(H, TimeoutMs);
  ApiCloseHandle(H);
  Result := WaitResult = WAIT_OBJECT_0;
end;

{ Ask a running ClaudeSwitch to exit through its graceful installer handshake. Older
  portable builds ignore this private message; the timeout then gives the user the
  actionable tray-Exit instruction instead of killing the process mid-write. }
function WaitForWindowExit(TimeoutMs: DWORD): Boolean;
var
  Remaining: DWORD;
  Hwnd: HWND;
begin
  Remaining := TimeoutMs;
  while True do
  begin
    Hwnd := FindWindowByClassName(ClaudeWindowClass);
    if Hwnd = 0 then
    begin
      Result := True;
      Exit;
    end;
    if Remaining = 0 then
      Break;
    ApiSleep(100);
    if Remaining >= 100 then
      Remaining := Remaining - 100
    else
      Remaining := 0;
  end;
  Result := FindWindowByClassName(ClaudeWindowClass) = 0;
end;

function RequestedWaitPid: DWORD;
var
  Raw: String;
begin
  Raw := ExpandConstant('{param:WAITPID|}');
  Result := StrToIntDef(Raw, 0);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Pid: DWORD;
  Hwnd: HWND;
begin
  Result := '';
  NeedsRestart := False;
  Pid := RequestedWaitPid;
  if Pid <> 0 then
  begin
    if not WaitForProcessExit(Pid, AUTO_EXIT_TIMEOUT_MS) then
    begin
      Result := CustomMessage('WaitForExitTimedOut');
      Exit;
    end;
  end;
  { Manual upgrade/reinstall/uninstall of a newer build: ask any remaining window to close
    cleanly and wait for every executable handle to be released. }
  Hwnd := FindWindowByClassName(ClaudeWindowClass);
  if Hwnd <> 0 then
  begin
    ApiPostMessageW(Hwnd, WM_EXIT_FOR_UPDATE, 0, 0);
    if not WaitForWindowExit(MANUAL_EXIT_TIMEOUT_MS) then
    begin
      Result := CustomMessage('RunningAppBlocked');
      Exit;
    end;
  end;
end;

function InitializeUninstall(): Boolean;
var
  Hwnd: HWND;
begin
  Result := True;
  Hwnd := FindWindowByClassName(ClaudeWindowClass);
  if Hwnd <> 0 then
  begin
    ApiPostMessageW(Hwnd, WM_EXIT_FOR_UPDATE, 0, 0);
    if not WaitForWindowExit(MANUAL_EXIT_TIMEOUT_MS) then
    begin
      MsgBox(CustomMessage('RunningAppBlocked'), mbError, MB_OK);
      Result := False;
    end;
  end;
end;

function ShouldRelaunchSilently: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

{ Uninstalling removes only the app's own sign-in registration. Provider vault, prefs,
  proxy settings and Claude Code configuration under the user's data folders are kept.
  Deleting the Run value on uninstall (not during setup) mirrors autostart::disable. }
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'ClaudeSwitch');
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run', 'ClaudeSwitch');
  end;
end;
