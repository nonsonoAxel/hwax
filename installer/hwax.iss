; HWAX installer (Inno Setup 6). Build with installer\build.ps1.
#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#define Root ".."
#define Rel Root + "\target\dist\release"
#define SdPlugin "com.hwax.monitor.streamDeckPlugin"
; The service runs as LocalSystem and the uninstaller elevated: both always go here, where only administrators can write,
; even if the user picks another folder for the UI (folders created under C:\ are writable by every signed-in user).
; Keep in sync with daemon_dir() in crates\hwax-ui\src\svc.rs.
#define SvcDir "{commonpf64}\HWAX"

[Setup]
AppId={{6E0B5C1A-3F7D-4C8E-9A51-0D2B7F4E8C31}
AppName=HWAX
AppVersion={#AppVersion}
AppVerName=HWAX {#AppVersion}
AppPublisher=HWAX
DefaultDirName={autopf}\HWAX
DefaultGroupName=HWAX
DisableProgramGroupPage=yes
PrivilegesRequired=admin
UninstallFilesDir={#SvcDir}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=Output
OutputBaseFilename=HWAX-Setup-{#AppVersion}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\assets\hwax.ico
WizardSmallImageFile=..\assets\hwax-256.png
CloseApplications=yes
RestartApplications=no
UninstallDisplayIcon={app}\hwax.exe
UninstallDisplayName=HWAX {#AppVersion}
VersionInfoVersion={#AppVersion}

[Languages]
Name: "it"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
it.TaskDesktop=Crea un'icona sul desktop
en.TaskDesktop=Create a desktop icon
it.TaskStartup=Avvia HWAX all'accesso a Windows
en.TaskStartup=Start HWAX when I sign in
it.RunUi=Apri HWAX
en.RunUi=Open HWAX
it.RunSd=Installa il plugin per Stream Deck
en.RunSd=Install the Stream Deck plugin
it.SvcInstall=Installazione del servizio HWAX...
en.SvcInstall=Installing the HWAX service...
it.TaskPawnIO=Installa il driver PawnIO (temperatura e potenza della CPU). Alcuni anti-cheat, come FACEIT, lo bloccano.
en.TaskPawnIO=Install the PawnIO driver (CPU temperature and power). Some anti-cheats, such as FACEIT, block it.
it.PawnInstall=Installazione del driver PawnIO...
en.PawnInstall=Installing the PawnIO driver...
it.PawnFailed=Installazione di PawnIO non riuscita (codice %1). Puoi installarlo da https://pawnio.eu: HWAX lo userà al prossimo avvio del servizio.
en.PawnFailed=PawnIO installation failed (code %1). You can install it from https://pawnio.eu: HWAX will use it at the next service start.
it.SvcFailed=Il servizio HWAX non si è avviato (codice %1). Il log è in %ProgramFiles%\HWAX\service-logs.
en.SvcFailed=The HWAX service did not start (code %1). See the log in %ProgramFiles%\HWAX\service-logs.

[Tasks]
Name: "desktopicon"; Description: "{cm:TaskDesktop}"; Flags: unchecked
Name: "startup"; Description: "{cm:TaskStartup}"; Flags: unchecked
Name: "pawnio"; Description: "{cm:TaskPawnIO}"; Flags: unchecked; Check: CanInstallPawnIO

[Dirs]
; The UI runs as the user and writes logs\hwax-ui.log; the service has its own admin-only {#SvcDir}\service-logs.
Name: "{app}\logs"; Permissions: users-modify

[InstallDelete]
; Service log up to 0.7.2.
Type: filesandordirs; Name: "{app}\logs\service"

[Files]
Source: "{#Rel}\hwax-daemon.exe"; DestDir: "{#SvcDir}"; Flags: ignoreversion
Source: "{#Rel}\hwax.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "build\{#SdPlugin}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\crates\hwax-daemon\pawnio\COPYING"; DestDir: "{app}\licenses"; DestName: "PawnIO-Modules-LGPL-2.1.txt"; Flags: ignoreversion
Source: "{#Root}\crates\hwax-daemon\pawnio\README.md"; DestDir: "{app}\licenses"; DestName: "PawnIO-Modules-README.md"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\HWAX"; Filename: "{app}\hwax.exe"
Name: "{autodesktop}\HWAX"; Filename: "{app}\hwax.exe"; Tasks: desktopicon

[Registry]
; Same value the UI's "Start with Windows" switch writes; removed on uninstall even when set from the UI.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "HWAX"; ValueType: string; ValueData: """{app}\hwax.exe"" --tray"; Tasks: startup
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "HWAX"; ValueType: none; Flags: uninsdeletevalue

[Run]
Filename: "{app}\hwax.exe"; Description: "{cm:RunUi}"; Flags: postinstall nowait skipifsilent runasoriginaluser
Filename: "{app}\hwax.exe"; Flags: nowait runasoriginaluser; Check: LaunchRequested
Filename: "{app}\{#SdPlugin}"; Description: "{cm:RunSd}"; Flags: postinstall shellexec nowait skipifsilent runasoriginaluser unchecked; Check: StreamDeckInstalled

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/IM hwax.exe /F"; Flags: runhidden; RunOnceId: "KillUi"
Filename: "{#SvcDir}\hwax-daemon.exe"; Parameters: "--uninstall-service"; Flags: runhidden waituntilterminated; RunOnceId: "DelService"

[UninstallDelete]
Type: filesandordirs; Name: "{commonappdata}\HWAX"
Type: filesandordirs; Name: "{app}\logs"
Type: filesandordirs; Name: "{#SvcDir}\service-logs"
Type: dirifempty; Name: "{app}\licenses"
Type: dirifempty; Name: "{app}"
Type: files; Name: "{userstartup}\HWAX.lnk"

[Code]
{ Silent self-update from the UI passes /LAUNCH so HWAX reopens afterwards (the normal postinstall entry is skipped when silent). }
function LaunchRequested: Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/LAUNCH') = 0 then Result := True;
end;

function StreamDeckInstalled: Boolean;
begin
  Result := FileExists(ExpandConstant('{commonpf64}\Elgato\StreamDeck\StreamDeck.exe'));
end;

function CanInstallPawnIO: Boolean;
begin
  Result := not RegKeyExists(HKLM, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO')
    and FileExists(ExpandConstant('{localappdata}\Microsoft\WindowsApps\winget.exe'));
end;

var
  { Uninstaller of the version being replaced, read before this setup overwrites the registry entry. }
  OldUninstaller: String;

{ Up to 0.7.2 service and uninstaller were in the folder chosen by the user: remove those copies if it was not SvcDir. }
procedure RemoveOldServiceFiles;
var
  Dir: String;
begin
  Dir := ExtractFileDir(OldUninstaller);
  if (Dir = '') or (CompareText(Dir, ExpandConstant('{#SvcDir}')) = 0) then Exit;
  DeleteFile(Dir + '\hwax-daemon.exe');
  DeleteFile(OldUninstaller);
  DeleteFile(ChangeFileExt(OldUninstaller, '.dat'));
  DeleteFile(ChangeFileExt(OldUninstaller, '.msg'));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  if RegQueryStringValue(HKLM, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{6E0B5C1A-3F7D-4C8E-9A51-0D2B7F4E8C31}_is1',
    'UninstallString', OldUninstaller) then
    OldUninstaller := RemoveQuotes(OldUninstaller);
  { Upgrade: the running service and UI lock the exes. net.exe waits for the service to stop (sc.exe does not): killing it
    halfway would make Windows restart the old copy. }
  Exec(ExpandConstant('{sys}\net.exe'), 'stop HWAX', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM hwax.exe /F', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM hwax-daemon.exe /F', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Code: Integer;
begin
  if CurStep = ssPostInstall then
  begin
    { PawnIO first, so the service probe finds the driver. winget verifies the publisher's installer hash.
      It lives in the user-writable %LOCALAPPDATA%: run it unelevated (it asks UAC for the PawnIO installer itself),
      never with this setup's administrator token. }
    if WizardIsTaskSelected('pawnio') then
    begin
      WizardForm.StatusLabel.Caption := CustomMessage('PawnInstall');
      if not ExecAsOriginalUser(ExpandConstant('{localappdata}\Microsoft\WindowsApps\winget.exe'),
        'install --id namazso.PawnIO --exact --silent --accept-source-agreements --accept-package-agreements',
        '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
        SuppressibleMsgBox(FmtMessage(CustomMessage('PawnFailed'), [IntToStr(Code)]), mbError, MB_OK, IDOK);
    end;
    WizardForm.StatusLabel.Caption := CustomMessage('SvcInstall');
    if not Exec(ExpandConstant('{#SvcDir}\hwax-daemon.exe'), '--install-service', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
      SuppressibleMsgBox(FmtMessage(CustomMessage('SvcFailed'), [IntToStr(Code)]), mbError, MB_OK, IDOK);
    RemoveOldServiceFiles;
  end;
end;
