#ifndef Stage
  #define Stage "..\dist"
#endif

[Setup]
AppId={{9D3AF7D3-1AC5-4942-81B8-57FB06A5772C}
AppName=PadRelay
AppVersion=1.2.2
VersionInfoVersion=1.2.2.0
AppPublisher=PadRelay contributors
AppPublisherURL=https://deusespr.github.io/PadRelay/
AppSupportURL=https://github.com/DeusesPR/PadRelay/issues
AppUpdatesURL=https://github.com/DeusesPR/PadRelay/releases
VersionInfoDescription=PadRelay Setup for Windows x64
AppCopyright=Copyright 2025-2026 Peter Repukat and PadRelay contributors
#ifdef SignedBuild
SignTool=padrelay
SignedUninstaller=yes
#endif
DefaultDirName={localappdata}\PadRelay
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.18362
OutputDir={#Stage}
OutputBaseFilename=PadRelay-Setup-x64
WizardStyle=modern dynamic
WizardSmallImageFile=..\assets\logo\padrelay-256.png
WizardSmallImageFileDynamicDark=..\assets\logo\padrelay-256.png
WizardSmallImageBackColor=none
WizardSmallImageBackColorDynamicDark=none
WizardImageFile=
WizardImageFileDynamicDark=
WizardImageBackColor=#FFF0EC
WizardImageBackColorDynamicDark=#1B1C23
UsePreviousTasks=no
Compression=lzma2
SolidCompression=yes
LicenseFile=..\LICENSE.txt
SetupIconFile=..\assets\logo\padrelay.ico
UninstallDisplayIcon={app}\PadRelay.exe
; Restart Manager can remove the old tray icon without stopping the relay.
; Check only the installed binaries before changing the driver or files.
CloseApplications=no

[Messages]
WizardSelectDir=Install folder
SelectDirDesc=Choose where to install PadRelay.
WizardSelectTasks=Set up PadRelay
SelectTasksDesc=Choose how you want to play.
SelectTasksLabel2=During update checks, GitHub sees your app version and IP address. Your controls and game activity stay on this PC.
WizardReady=Ready to install PadRelay
ReadyLabel1=Setup may download the USB/IP driver and ask to install it with the Visual C++ runtime.
ReadyLabel2a=Choose Install to continue or Back to review your choices.
ReadyLabel2b=Choose Install to continue.
ReadyMemoTasks=Your choices
FinishedHeadingLabel=PadRelay is installed
FinishedLabel=You can open PadRelay from the Start menu.
FinishedLabelNoIcons=You can open PadRelay from the folder you chose during setup.
FinishedRestartLabel=Restart Windows to finish setting up the controller driver. After restarting, open PadRelay from Start.%n%nRestart now?
ClickFinish=Right-click the PadRelay icon near the clock to switch modes or quit.

[CustomMessages]
SteamTask=At sign-in, enable Steam local debugging and turn off web GPU acceleration
PowerTask=Keep USB devices awake on this power plan (may reduce battery life)

[Tasks]
Name: standalone; Description: "Use Standalone mode to play without Steam (recommended)"; GroupDescription: "Controller mode"; Check: IsFirstConfiguration; Flags: exclusive
Name: steaminput; Description: "Use Steam Input layouts while Steam is open"; GroupDescription: "Controller mode"; Check: IsFirstConfiguration; Flags: exclusive unchecked
Name: startup; Description: "Start PadRelay in the background when I sign in"; GroupDescription: "Startup and updates"; Check: IsFirstConfiguration; Flags: unchecked
Name: autoupdate; Description: "Check GitHub for updates automatically (at most once a day)"; GroupDescription: "Startup and updates"; Check: IsFirstConfiguration
Name: steam; Description: "{cm:SteamTask}"; GroupDescription: "Advanced settings (optional)"; Check: IsFirstConfiguration; Flags: unchecked
Name: power; Description: "{cm:PowerTask}"; GroupDescription: "Advanced settings (optional)"; Check: IsFirstConfiguration; Flags: unchecked

[Files]
Source: "{tmp}\padrelay-initial.json"; DestDir: "{userappdata}\PadRelay\data"; DestName: "padrelay.json"; Check: IsFirstConfiguration; Flags: external onlyifdoesntexist
Source: "{#Stage}\PadRelay.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\SDL3.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\runtime-licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs
Source: "SetupSettings.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\NOTICE.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\PadRelay"; Filename: "{app}\PadRelay.exe"; Parameters: "--steam.wait-for-login --open-editor"; WorkingDir: "{app}"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "PadRelay"; ValueData: """{app}\PadRelay.exe"" --steam.wait-for-login"; Tasks: startup; Check: IsFirstConfiguration; Flags: uninsdeletevalue
; "Start with Windows" in the tray menu writes the same value; remove it on uninstall.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "PadRelay"; Flags: dontcreatekey uninsdeletevalue

[Run]
Filename: "{app}\PadRelay.exe"; Parameters: "--steam.wait-for-login --open-editor"; Description: "Open PadRelay"; WorkingDir: "{app}"; Check: IsFirstConfiguration; Flags: postinstall nowait skipifsilent
Filename: "{app}\PadRelay.exe"; Parameters: "--steam.wait-for-login --open-editor"; Description: "Open PadRelay"; WorkingDir: "{app}"; Check: not IsFirstConfiguration and not IsUpdate; Flags: postinstall nowait skipifsilent unchecked
; The in-app updater passes /UPDATE. Relaunch even though the install is silent.
Filename: "{app}\PadRelay.exe"; Parameters: "--steam.wait-for-login --after-update"; WorkingDir: "{app}"; Check: IsUpdate; Flags: nowait runasoriginaluser

[UninstallDelete]
Type: files; Name: "{userappdata}\PadRelay\data\PadRelay.log"
Type: files; Name: "{userappdata}\PadRelay\data\PadRelay.log.1"
Type: files; Name: "{userappdata}\PadRelay\data\crash.log"
Type: files; Name: "{userappdata}\PadRelay\data\diagnose.txt"
Type: files; Name: "{userappdata}\PadRelay\data\padrelay.json"
Type: files; Name: "{userappdata}\PadRelay\data\steam-cef-consent"
Type: files; Name: "{userappdata}\PadRelay\data\standalone-guide.seen"
Type: dirifempty; Name: "{userappdata}\PadRelay\data"
Type: dirifempty; Name: "{userappdata}\PadRelay"

[Code]
const
  DriverKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{199505b0-b93d-4521-a8c7-897818e0205a}_is1';
  PadRelayKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{9D3AF7D3-1AC5-4942-81B8-57FB06A5772C}_is1';
  AppKey = 'Software\PadRelay\Setup';
  DriverOptions = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /RESTARTEXITCODE=3010 /COMPONENTS="main,client" /TASKS="vcredist"';

var
  RestartRequired: Boolean;
  StartedInstall, FreshInstall: Boolean;

#include "Driver.iss"
#include "CheckFiles.iss"
#include "InitialSettings.iss"
#include "TaskHelp.iss"

procedure BrandWizard();
var
  Header, Banner, Mark: TBitmapImage;
  Inset, Size: Integer;
begin
  Header := WizardForm.WizardSmallBitmapImage;
  Inset := Header.Width div 8;
  Header.SetBounds(Header.Left + Inset, Header.Top + Inset,
    Header.Width - 2 * Inset, Header.Height - 2 * Inset);

  // Keep the logo square in the tall finish-page banner at every DPI.
  Banner := WizardForm.WizardBitmapImage2;
  Size := Banner.Width div 2;
  Mark := TBitmapImage.Create(WizardForm);
  Mark.Parent := Banner.Parent;
  Mark.BackColor := Banner.BackColor;
  Mark.Stretch := True;
  Mark.PngImage.Assign(Header.PngImage);
  Mark.SetBounds(Banner.Left + (Banner.Width - Size) div 2,
    Banner.Top + (Banner.Height - Size) div 2, Size, Size);
end;

procedure InitializeWizard();
begin
  BrandWizard();
  InitializeDriverPages();
  // Inno 6.7 can measure the checkbox on a lower-DPI display than the
  // one drawing it. Reserve space inside both lists for the full glyph.
  WizardForm.TasksList.Offset := ScaleX(10);
  WizardForm.RunList.Offset := ScaleX(10);
  WizardForm.TasksList.MinItemHeight := ScaleY(24);
  WizardForm.RunList.MinItemHeight := ScaleY(24);
  InitializeTaskHelp();
end;

function IsFirstConfiguration(): Boolean;
var
  DataDir: String;
begin
  if StartedInstall then
  begin
    Result := FreshInstall;
    Exit;
  end;
  // Standalone works without a settings file. Preserve the mode and startup
  // choice during a repair even if no preferences have been saved yet.
  DataDir := ExpandConstant('{userappdata}\PadRelay\data\');
  Result := not IsUpdate() and
    not RegKeyExists(HKCU, PadRelayKey) and not RegKeyExists(HKCU32, PadRelayKey) and
    not RegKeyExists(HKLM64, PadRelayKey) and not RegKeyExists(HKLM32, PadRelayKey) and
    not RegValueExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'PadRelay') and
    not FileExists(ExpandConstant('{localappdata}\PadRelay\PadRelay.exe')) and
    not FileExists(AddBackslash(WizardDirValue()) + 'PadRelay.exe') and
    not HasModeSettings(DataDir);
end;

function DriverAlreadyInstalled(var HadDriver: Boolean): Boolean;
var
  Version: String;
begin
  HadDriver := RegKeyExists(HKLM64, DriverKey);
  Result := HadDriver and RegQueryStringValue(HKLM64, DriverKey, 'DisplayVersion', Version) and
    DriverIsCurrent(Version);
end;

function PrepareDriver(): String;
var
  Status: Integer;
  Version, Uninstaller: String;
  HadDriver: Boolean;
  Verified: TFileStream;
begin
  Result := CheckInstallFiles(IsUpdate());
  if Result <> '' then
    Exit;
  if DriverAlreadyInstalled(HadDriver) then
    Exit;

  Result := AcquireDriver(Verified);
  if Result <> '' then
    Exit;
  try
    // The app or another driver setup could have started during the download.
    Result := CheckInstallFiles(False);
    if (Result <> '') or DriverAlreadyInstalled(HadDriver) then
      Exit;
    DriverProgress.SetText('Installing USB/IP ' + USBIPVersion + '...', '');
    DriverProgress.Show;
    try
      DriverProgress.Animate;
      if not ShellExec('runas', DriverTempPath(), DriverOptions,
                       ExpandConstant('{tmp}'), SW_SHOWNORMAL, ewWaitUntilTerminated, Status) then
      begin
        if Status = 1223 then
          Result := 'Windows did not get permission to install the USB/IP driver. PadRelay needs this driver to continue.'
        else
          Result := 'Windows could not start the USB/IP driver installer. Error ' + IntToStr(Status) + '.';
        Exit;
      end;
    finally
      DriverProgress.Hide;
    end;
  finally
    Verified.Free;
  end;
  if (Status <> 0) and (Status <> 3010) then
  begin
    Result := 'USB/IP driver setup exited with code ' + IntToStr(Status) + '.';
    Exit;
  end;
  if not RegQueryStringValue(HKLM64, DriverKey, 'DisplayVersion', Version) or
     not DriverIsCurrent(Version) or
     not RegQueryStringValue(HKLM64, DriverKey, 'UninstallString', Uninstaller) then
  begin
    Result := 'USB/IP setup did not register a driver installation.';
    Exit;
  end;
  if not HadDriver then
  begin
    if not RegWriteStringValue(HKCU, AppKey, 'DriverVersion', Version) or
       not RegWriteStringValue(HKCU, AppKey, 'DriverUninstaller', Uninstaller) then
      Log('Could not record ownership of the USB/IP driver installation.');
  end;
  RestartRequired := Status = 3010;
  // PadRelay could have started while the driver installer was running.
  Result := CheckInstallFiles(False);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := PrepareDriver();
end;

function NeedRestart(): Boolean;
begin
  Result := RestartRequired;
end;

procedure RunSettings(Options: String);
var
  Status: Integer;
  Params: String;
begin
  Params := '-NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File ' +
    AddQuotes(ExpandConstant('{app}\SetupSettings.ps1')) + ' ' + Options;
  if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), Params,
              '', SW_HIDE, ewWaitUntilTerminated, Status) or (Status <> 0) then
    SuppressibleMsgBox('Windows could not apply or restore all selected settings. See PadRelay-SetupSettings.log in your TEMP folder.', mbInformation, MB_OK, IDOK);
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Options: String;
begin
  // Capture the decision before Setup creates files and uninstall entries.
  if CurStep = ssInstall then
  begin
    FreshInstall := IsFirstConfiguration();
    StartedInstall := True;
    if FreshInstall then StageInitialSettings();
  end;
  if (CurStep <> ssPostInstall) or not FreshInstall then
    Exit;
  Options := '-Install';
  if WizardIsTaskSelected('steam') then
    Options := Options + ' -Steam';
  if WizardIsTaskSelected('power') then
    Options := Options + ' -Power';
  if Options <> '-Install' then
    RunSettings(Options);
end;

procedure RemoveOwnedDriver();
var
  OwnedVersion, OwnedCommand, Version, Command, Path: String;
  QuoteEnd, Status: Integer;
begin
  if not RegQueryStringValue(HKCU, AppKey, 'DriverVersion', OwnedVersion) or
     not RegQueryStringValue(HKCU, AppKey, 'DriverUninstaller', OwnedCommand) or
     not RegQueryStringValue(HKLM64, DriverKey, 'DisplayVersion', Version) or
     not RegQueryStringValue(HKLM64, DriverKey, 'UninstallString', Command) or
     (Version <> OwnedVersion) or (Command <> OwnedCommand) then
    Exit;

  Path := Command;
  if Copy(Command, 1, 1) = '"' then
  begin
    Path := Copy(Command, 2, Length(Command));
    QuoteEnd := Pos('"', Path);
    if QuoteEnd > 0 then
      Path := Copy(Path, 1, QuoteEnd - 1);
  end;
  if not ShellExec('runas', Path, '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /RESTARTEXITCODE=3010',
                   '', SW_SHOWNORMAL, ewWaitUntilTerminated, Status) or
     ((Status <> 0) and (Status <> 3010)) then
    SuppressibleMsgBox('USB/IP could not be removed. You can remove USBip from Windows Installed apps.',
                      mbInformation, MB_OK, IDOK)
  else
    RestartRequired := Status = 3010;
end;

function InitializeUninstall(): Boolean;
begin
  // Do not remove the driver or restore system settings under a live relay.
  if UninstallSilent then
    Result := CheckInstallFiles(False) = ''
  else
    Result := CloseForSetup();
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    RunSettings('-Uninstall');
    RemoveOwnedDriver();
    RegDeleteValue(HKCU, AppKey, 'DriverVersion');
    RegDeleteValue(HKCU, AppKey, 'DriverUninstaller');
    RegDeleteKeyIfEmpty(HKCU, AppKey);
  end;
end;

function UninstallNeedRestart(): Boolean;
begin
  Result := RestartRequired;
end;
