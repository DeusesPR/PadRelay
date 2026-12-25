#ifndef StageDir
  #define StageDir "..\..\..\dist\rust-next"
#endif
#ifndef OutDir
  #define OutDir "..\..\..\dist\rust-next"
#endif
#ifndef RepoRoot
  #define RepoRoot "..\..\.."
#endif
#ifndef AppVersion
  #define AppVersion "2.3.0"
#endif
#ifndef VersionInfoVersion
  #define VersionInfoVersion "2.3.0.0"
#endif

[Setup]
; Distinct AppId for PadRelay (never collides with PadRelay Legacy).
AppId={{5A7E9C4B-2D8F-4E31-B6A4-8C1F3E72D905}
AppName=PadRelay
AppVersion={#AppVersion}
AppVerName=PadRelay {#AppVersion}
UninstallDisplayName=PadRelay {#AppVersion}
VersionInfoVersion={#VersionInfoVersion}
VersionInfoProductName=PadRelay
VersionInfoProductVersion={#VersionInfoVersion}
VersionInfoProductTextVersion={#AppVersion}
VersionInfoTextVersion={#AppVersion}
VersionInfoDescription=PadRelay {#AppVersion} Setup for Windows x64
VersionInfoCompany=PadRelay contributors
AppPublisher=PadRelay contributors
AppPublisherURL=https://deusespr.github.io/PadRelay/
AppSupportURL=https://github.com/DeusesPR/PadRelay/issues
AppUpdatesURL=https://github.com/DeusesPR/PadRelay/releases
AppCopyright=Copyright 2025-2026 Peter Repukat and PadRelay contributors
DefaultDirName={localappdata}\PadRelay-Next
DefaultGroupName=PadRelay
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.18362
OutputDir={#OutDir}
OutputBaseFilename=PadRelay-Next-Setup-x64
WizardStyle=modern dynamic
WizardSmallImageFile={#RepoRoot}\assets\logo\padrelay-256.png
WizardSmallImageFileDynamicDark={#RepoRoot}\assets\logo\padrelay-256.png
WizardSmallImageBackColor=none
WizardSmallImageBackColorDynamicDark=none
WizardImageFile=
WizardImageFileDynamicDark=
WizardImageBackColor=#FFF0EC
WizardImageBackColorDynamicDark=#1B1C23
UsePreviousTasks=yes
Compression=lzma2
SolidCompression=yes
SetupIconFile={#RepoRoot}\assets\logo\padrelay.ico
UninstallDisplayIcon={app}\PadRelay-Next.exe
; Check only the installed PadRelay 2 binaries before replacing or removing files.
CloseApplications=no
; PadRelay reads the result of an in-app update only once this is gone.
SetupMutex=PadRelayNextSetup

[Messages]
WizardSelectDir=Where should PadRelay go?
SelectDirDesc=The suggested folder is right for most PCs.
WizardSelectTasks=Shortcuts
SelectTasksDesc=PadRelay is always in the Start menu.
SelectTasksLabel2=To start PadRelay with Windows, turn that on later in its Settings.
; Shown only when an update has nothing to ask.
WizardReady=Update PadRelay
ReadyLabel1=Setup installs PadRelay {#AppVersion}. A running PadRelay closes by itself. Your profiles and settings stay.
ReadyLabel2b=Choose Install to continue.
FinishedHeadingLabel=PadRelay is installed

[Tasks]
Name: desktopicon; Description: "Add a &desktop shortcut"; Flags: unchecked

[Files]
Source: "{#StageDir}\PadRelay-Next.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\PadRelay-Next-CLI.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\SDL3.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\NOTICE.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\FIRST-USE-GUIDE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs createallsubdirs

[Dirs]
; The root PadRelay.lnk may still launch Legacy.
Name: "{userprograms}\PadRelay"

[Icons]
Name: "{userprograms}\PadRelay\PadRelay"; Filename: "{app}\PadRelay-Next.exe"; WorkingDir: "{app}"; Comment: "PadRelay {#AppVersion}"; Check: ShortcutAvailable('{userprograms}\PadRelay\PadRelay'); BeforeInstall: UpgradeShortcut('{userprograms}', 'PadRelay\PadRelay')
Name: "{userdesktop}\PadRelay"; Filename: "{app}\PadRelay-Next.exe"; WorkingDir: "{app}"; Comment: "PadRelay {#AppVersion}"; Tasks: desktopicon; Check: ShortcutAvailable('{userdesktop}\PadRelay'); BeforeInstall: UpgradeShortcut('{userdesktop}', 'PadRelay')
; Only use a versioned desktop link if that name belongs to another app.
Name: "{userdesktop}\PadRelay (2.0)"; Filename: "{app}\PadRelay-Next.exe"; WorkingDir: "{app}"; Comment: "PadRelay {#AppVersion}"; Tasks: desktopicon; Check: NeedSeparateDesktopIcon; BeforeInstall: UpgradeShortcut('{userdesktop}', 'PadRelay (2.0)')

[Run]
; Optional launch of PadRelay 2 only. The usbip-win2 installer is not a [Run] entry.
; Setup started by Check setup (/CHANGE=) reopens PadRelay itself when it closes.
Filename: "{app}\PadRelay-Next.exe"; Description: "Open PadRelay"; WorkingDir: "{app}"; Flags: postinstall nowait skipifsilent; Check: OfferLaunch
; PadRelay 2.0.4 and earlier open the downloaded Setup without arguments.
; That Setup reopens PadRelay itself and skips the Finished page.
Filename: "{app}\PadRelay-Next.exe"; Parameters: "--after-update"; WorkingDir: "{app}"; Flags: nowait skipifsilent; Check: ReopenForOldUpdater
; PadRelay's in-app updater runs Setup with /SILENT /UPDATE=1: reopen PadRelay when done.
; A visible wizard has the Open PadRelay checkbox instead, so never both.
; Quiet updates keep the player's earlier driver and Legacy answers: silent
; Setup never downloads the driver or removes Legacy (see DriverOffer.iss).
; PadRelay's Check setup starts this Setup with /CHANGE=driver or
; /CHANGE=legacy for that one question instead.
; --after-update lets it wait for the old editor to finish shutting down.
Filename: "{app}\PadRelay-Next.exe"; Parameters: "--after-update"; WorkingDir: "{app}"; Flags: nowait skipifnotsilent; Check: RelaunchAfterUpdate

; Setup leaves sign-in entries unchanged during installation.
; Intentionally no [UninstallDelete] or [UninstallRun] section: uninstall keeps
; %APPDATA%\PadRelay-Next, PadRelay Legacy, and any usbip-win2 driver.

[Code]
var
  DriverChoicePage: TInputOptionWizardPage;
  LegacyChoicePage: TInputOptionWizardPage;
  DriverPresentAtStart: Boolean;
  DriverVersionAtStart: String;
  DriverOutcome: String;
  LegacyPresentAtStart: Boolean;
  LegacyVersionAtStart: String;
  LegacyUninsAtStart: String;
  LegacyDirAtStart: String;
  LegacyOutcome: String;
  RestartRequired: Boolean;
  // An existing PadRelay 2 install: Setup skips the pages already answered.
  UpgradeAtStart: Boolean;
  UpgradeDir: String;
  // Started by PadRelay's in-app updater (/SILENT /UPDATE=1).
  UpdateMode: Boolean;
  InstallFinished: Boolean;
  // Opened by the in-app updater of PadRelay 2.0.4 or earlier, which starts
  // the verified download from its update folder without arguments.
  OldUpdater: Boolean;
  // Started by Check setup in PadRelay (/CHANGE=driver or /CHANGE=legacy) to
  // add the USB/IP driver or remove PadRelay Legacy: Setup asks only that
  // question, shows what happened, and reopens PadRelay when it closes.
  ChangeMode: String;
  // Windows restarts as Setup closes, or PadRelay was already reopened.
  RestartNow: Boolean;
  Reopened: Boolean;
  // The player chose Keep on the Legacy page: PadRelay will not ask again.
  LegacyKeptByChoice: Boolean;

#include "DriverOffer.iss"
#include "LegacyUpgrade.iss"
#include "CloseRunning.iss"

// Read the existing link through the Windows shell, without resolving or
// launching it. The unused methods preserve the COM vtable positions.
type
  IShellLinkW = interface(IUnknown)
    '{000214F9-0000-0000-C000-000000000046}'
    function GetPath(Path: String; Size: Integer; FindData: THandle; Flags: DWORD): HResult;
    procedure GetIDList;
    procedure SetIDList;
    procedure GetDescription;
    procedure SetDescription;
    procedure GetWorkingDirectory;
    procedure SetWorkingDirectory;
    function GetArguments(Args: String; Size: Integer): HResult;
  end;
  IPersistFile = interface(IUnknown)
    '{0000010B-0000-0000-C000-000000000046}'
    procedure GetClassID;
    procedure IsDirty;
    function Load(Path: String; Mode: DWORD): HResult;
  end;

// Never replace a Legacy or custom shortcut, even if the name matches.
function OwnedShortcut(const Path: String): Boolean;
var
  Target, Args: String;
  Link: IShellLinkW;
begin
  Result := False;
  try
    Link := IShellLinkW(CreateComObject(StringToGuid('{00021401-0000-0000-C000-000000000046}')));
    OleCheck(IPersistFile(Link).Load(Path, 0));
    SetLength(Target, 32768);
    SetLength(Args, 32768);
    OleCheck(Link.GetPath(Target, Length(Target), 0, 4));
    OleCheck(Link.GetArguments(Args, Length(Args)));
    Target := Copy(Target, 1, Pos(#0, Target) - 1);
    Result := (Args[1] = #0) and
      (CompareText(Target, ExpandConstant('{app}\PadRelay-Next.exe')) = 0);
  except
    Log('Kept the existing shortcut because its target could not be verified.');
  end;
end;

function ShortcutAvailable(const Name: String): Boolean;
var
  Path: String;
begin
  Path := ExpandConstant(Name + '.lnk');
  Result := not FileExists(Path) or OwnedShortcut(Path);
end;

function NeedSeparateDesktopIcon(): Boolean;
begin
  Result := not ShortcutAvailable('{userdesktop}\PadRelay') and
    ShortcutAvailable('{userdesktop}\PadRelay (2.0)');
end;

procedure UpgradeShortcut(const Folder, Name: String);
var
  OldLink, NewLink: String;
begin
  NewLink := ExpandConstant(Folder + '\' + Name + '.lnk');
  if FileExists(NewLink) then
    Exit;
  OldLink := ExpandConstant(Folder + '\PadRelay (Preview).lnk');
  if not (FileExists(OldLink) and OwnedShortcut(OldLink)) then
    OldLink := ExpandConstant(Folder + '\PadRelay Next.lnk');
  if FileExists(OldLink) and OwnedShortcut(OldLink) then
    if not RenameFile(OldLink, NewLink) then
      Log('Kept the previous shortcut because it could not be renamed.');
end;

function UserChoseDriverInstall(): Boolean;
begin
  if WizardSilent or (DriverChoicePage = nil) or (ChangeMode = 'legacy') then
    Result := False
  else
    Result := DriverChoicePage.SelectedValueIndex = 0;
end;

function UserChoseLegacyRemove(): Boolean;
begin
  if WizardSilent or (not LegacyPresentAtStart) or (LegacyChoicePage = nil) or (ChangeMode = 'driver') then
    Result := False
  else
    Result := LegacyChoicePage.SelectedValueIndex = 0;
end;

// The Finished page: whether games can use the controller yet, and what to do.
function FinishedText(): String;
begin
  if (DriverOutcome = 'success') or (DriverOutcome = 'unchanged') then
    Result := 'Connect your controller, open PadRelay and switch to your game.'
  else if DriverOutcome = 'skip-choice' then
    Result := 'You can set up and test your controls now. To play, add the driver from Settings > Fix a problem > Check everything in PadRelay.'
  else if DriverOutcome = 'canceled' then
    Result := 'The driver was not added, because you canceled it or Windows was not given permission. To play, add it from Settings > Fix a problem > Check everything in PadRelay.'
  else
    Result := 'The driver setup did not finish. To play, try again from Settings > Fix a problem > Check everything in PadRelay.';
  if (DriverOutcome = 'unchanged') and (DriverVersionAtStart <> '') and (not DriverIsCurrent(DriverVersionAtStart)) then
    Result := Result + #13#10#13#10 + 'Your usbip-win2 ' + DriverVersionAtStart + ' is older than ' + USBIPVersion +
      ' and was left as it is. If games do not see the controller, update that driver.';
  if LegacyOutcome = 'removed' then
    Result := Result + #13#10#13#10 + 'PadRelay Legacy was removed. Copy its controls from Settings > Fix a problem in PadRelay.'
  else if (LegacyOutcome = 'busy') or (LegacyOutcome = 'failed') then
    Result := Result + #13#10#13#10 +
      'PadRelay Legacy was not removed. Quit it from the tray icon near the clock, then choose Remove Legacy in Settings > Fix a problem > Check everything.';
  if RestartRequired then
    Result := Result + #13#10#13#10 + 'Windows needs to restart before games can use the driver.';
end;

// The Finished page after a Check setup change: what changed, nothing else.
function FinishedChangeText(): String;
begin
  if ChangeMode = 'driver' then
  begin
    if DriverOutcome = 'success' then
      Result := 'The driver is installed. Games now see your controller as an Xbox pad.'
    else if DriverOutcome = 'unchanged' then
      Result := 'The driver is already installed. Setup left it unchanged.'
    else if DriverOutcome = 'skip-choice' then
      Result := 'The driver was not installed. You can add it later from Settings > Fix a problem > Check everything in PadRelay.'
    else if DriverOutcome = 'canceled' then
      Result := 'The driver was not installed, because you canceled it or Windows was not given permission. You can try again from Settings > Fix a problem > Check everything in PadRelay.'
    else
      Result := 'The driver setup did not finish. You can try again from Settings > Fix a problem > Check everything in PadRelay.';
  end
  else if LegacyOutcome = 'removed' then
    Result := 'PadRelay Legacy was removed. Copy its controls from Settings > Fix a problem in PadRelay.'
  else if LegacyOutcome = 'keep' then
    Result := 'PadRelay Legacy stays installed.'
  else if (LegacyOutcome = 'busy') or (LegacyOutcome = 'failed') then
    Result := 'PadRelay Legacy was not removed. Quit it from the tray icon near the clock, then choose Remove Legacy in Settings > Fix a problem > Check everything again.'
  else
    Result := 'PadRelay Legacy is no longer installed.';
  if RestartRequired then
    Result := Result + #13#10#13#10 + 'Windows needs to restart before games can use the driver. If you restart later, PadRelay reopens when you choose Finish.'
  else
    Result := Result + #13#10#13#10 + 'PadRelay reopens when you choose Finish.';
end;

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

const
  PadRelayUninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{5A7E9C4B-2D8F-4E31-B6A4-8C1F3E72D905}_is1';

procedure ReopenPadRelay();
var
  Code: Integer;
begin
  Reopened := True;
  if not Exec(AddBackslash(UpgradeDir) + 'PadRelay-Next.exe', '--after-update', UpgradeDir, SW_SHOWNORMAL, ewNoWait, Code) then
    Log('Could not reopen PadRelay. Code=' + IntToStr(Code));
end;

// A Check setup change with nothing left to do (the driver arrived or Legacy
// went away since PadRelay checked): say so and reopen PadRelay, no wizard.
function NothingToChange(): String;
var
  Version, Unins, Dir: String;
begin
  Result := '';
  if (ChangeMode = 'driver') and UsbipDriverPresent(Version) then
    Result := 'usbip-win2 is already installed, so Setup has nothing to add. PadRelay reopens now.'
  else if (ChangeMode = 'legacy') and not DetectLegacyInstall(Version, Unins, Dir) then
    Result := 'PadRelay Legacy is no longer installed, so Setup has nothing to remove. PadRelay reopens now.';
end;

function InitializeSetup(): Boolean;
var
  Dir, Nothing: String;
begin
  Result := True;
  UpdateMode := ExpandConstant('{param:UPDATE|0}') = '1';
  ChangeMode := Lowercase(ExpandConstant('{param:CHANGE|}'));
  UpgradeDir := '';
  if RegQueryStringValue(HKCU, PadRelayUninstallKey, 'InstallLocation', Dir) and
     (Dir <> '') and FileExists(AddBackslash(Dir) + 'PadRelay-Next.exe') then
    UpgradeDir := RemoveBackslashUnlessRoot(Dir);
  UpgradeAtStart := UpgradeDir <> '';
  InstallFinished := False;
  RestartNow := False;
  Reopened := False;
  LegacyKeptByChoice := False;
  // Only an installed PadRelay asks for a change, and only with a wizard.
  if ((ChangeMode <> 'driver') and (ChangeMode <> 'legacy')) or UpdateMode or
     (not UpgradeAtStart) or WizardSilent then
    ChangeMode := '';
  OldUpdater := UpgradeAtStart and (not UpdateMode) and (not WizardSilent) and (ChangeMode = '') and
    (Pos(Lowercase(AddBackslash(ExpandConstant('{localappdata}')) + 'PadRelay-Next\updates\v-'),
         Lowercase(ExpandConstant('{srcexe}'))) = 1);
  Log('Upgrade: ' + IntToStr(Ord(UpgradeAtStart)) + ' ' + UpgradeDir + '; in-app update: ' + IntToStr(Ord(UpdateMode)) +
    '; older updater: ' + IntToStr(Ord(OldUpdater)) + '; change: ' + ChangeMode);
  if ChangeMode <> '' then
  begin
    Nothing := NothingToChange();
    if Nothing <> '' then
    begin
      Log(Nothing);
      SuppressibleMsgBox(Nothing, mbInformation, MB_OK, IDOK);
      ReopenPadRelay();
      Result := False;
    end;
  end;
end;

function ReopenForOldUpdater(): Boolean;
begin
  Result := OldUpdater;
end;

function OfferLaunch(): Boolean;
begin
  Result := (not OldUpdater) and (ChangeMode = '');
end;

function RelaunchAfterUpdate(): Boolean;
begin
  Result := UpdateMode;
end;

// Remembered beside the profiles, so PadRelay does not ask about Legacy again.
procedure RememberLegacyKept();
var
  Marker: String;
begin
  Marker := ExpandConstant('{userappdata}\PadRelay-Next\legacy-question.seen');
  if not (ForceDirectories(ExtractFileDir(Marker)) and SaveStringToFile(Marker, '', False)) then
    Log('Could not remember that PadRelay Legacy was kept.');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    InstallFinished := True;
    if LegacyKeptByChoice and (LegacyOutcome = 'keep') then
      RememberLegacyKept();
  end;
end;

// An in-app update that did not finish (canceled, or PadRelay stayed open)
// reopens the PadRelay that is still installed, so the player is never left
// without it. A Check setup change always reopens PadRelay, finished or not,
// unless Windows restarts now. A running copy just comes to the front.
// A change from Check setup leaves PadRelay installed as it was, so Cancel
// before installing closes Setup without the warning about an unfinished
// installation. PadRelay then reopens.
procedure CancelButtonClick(CurPageID: Integer; var Cancel, Confirm: Boolean);
begin
  if (ChangeMode <> '') and (CurPageID <> wpInstalling) then
    Confirm := False;
end;

procedure DeinitializeSetup();
begin
  if Reopened then
    Exit;
  if (UpdateMode and UpgradeAtStart and (not InstallFinished)) or
     ((ChangeMode <> '') and (not RestartNow)) then
    ReopenPadRelay();
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := False;
  // The last question installs, so there is no summary to confirm. Inno still
  // shows Ready when it would be the first page: an update with nothing to ask
  // is one click. A missing driver or a PadRelay Legacy copy still asks.
  // PadRelay reopens by itself after an update from an older updater.
  if OldUpdater and (PageID = wpFinished) and (not RestartRequired) then
    Result := True
  // A Check setup change asks only its own question; the Finished page says
  // what happened.
  else if (ChangeMode <> '') and (DriverChoicePage <> nil) and (PageID = DriverChoicePage.ID) then
    Result := (ChangeMode <> 'driver') or DriverPresentAtStart
  else if (ChangeMode <> '') and (LegacyChoicePage <> nil) and (PageID = LegacyChoicePage.ID) then
    Result := (ChangeMode <> 'legacy') or (not LegacyPresentAtStart)
  else if PageID = wpReady then
    Result := True
  // Updating: skip what the player already answered on the first install.
  else if UpgradeAtStart and ((PageID = wpSelectDir) or (PageID = wpSelectTasks)) then
    Result := True
  else if (DriverChoicePage <> nil) and (PageID = DriverChoicePage.ID) then
    Result := DriverPresentAtStart
  else if (LegacyChoicePage <> nil) and (PageID = LegacyChoicePage.ID) then
    Result := not LegacyPresentAtStart;
end;

// Next on this page starts the installation.
function LastQuestion(PageID: Integer): Boolean;
begin
  if not UpgradeAtStart then
    Result := PageID = wpSelectTasks
  else if PageID = LegacyChoicePage.ID then
    Result := True
  else
    Result := (PageID = DriverChoicePage.ID) and ShouldSkipPage(LegacyChoicePage.ID);
end;

// Only an update sees this page, and its folder is already settled: no list.
function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo, MemoTypeInfo,
  MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
begin
  Result := '';
end;

// These texts differ in length, so move what is below them.
procedure ShowFinished(const Text: String);
var
  Grown: Integer;
begin
  WizardForm.FinishedLabel.Caption := Text;
  Grown := WizardForm.AdjustLabelHeight(WizardForm.FinishedLabel) + ScaleY(12);
  WizardForm.IncTopDecHeight(WizardForm.RunList, Grown);
  WizardForm.YesRadio.Top := WizardForm.YesRadio.Top + Grown;
  WizardForm.NoRadio.Top := WizardForm.NoRadio.Top + Grown;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if (CurPageID = wpFinished) and (ChangeMode <> '') then
  begin
    WizardForm.FinishedHeadingLabel.Caption := 'Setup is done';
    ShowFinished(FinishedChangeText());
  end
  else if CurPageID = wpFinished then
  begin
    if UpgradeAtStart then
      WizardForm.FinishedHeadingLabel.Caption := 'PadRelay is updated';
    ShowFinished(FinishedText());
  end;
  if LastQuestion(CurPageID) then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
end;

procedure InitializeWizard();
begin
  DriverVersionAtStart := '';
  DriverPresentAtStart := UsbipDriverPresent(DriverVersionAtStart);
  DriverOutcome := '';
  LegacyVersionAtStart := '';
  LegacyUninsAtStart := '';
  LegacyDirAtStart := '';
  LegacyOutcome := '';
  LegacyPresentAtStart := DetectLegacyInstall(LegacyVersionAtStart, LegacyUninsAtStart, LegacyDirAtStart);
  RestartRequired := False;
  BrandWizard();
  InitializeDriverPages();
  DriverChoicePage := CreateInputOptionPage(wpLicense,
    'Play in games',
    'Games need a small free driver to see your controller as an Xbox pad.',
    'Setup gets usbip-win2 ' + USBIPVersion + ' from its project on GitHub and checks the file. Windows then asks for permission once. PadRelay itself never needs administrator rights.',
    True, False);
  DriverChoicePage.Add('Install the driver (recommended)');
  DriverChoicePage.Add('Not now. I can still set up and test my controls');
  DriverChoicePage.SelectedValueIndex := 0;
  LegacyChoicePage := CreateInputOptionPage(DriverChoicePage.ID,
    'PadRelay Legacy is installed',
    'Two copies can compete for the same controller.',
    'Your Legacy profiles and sounds stay either way. You can copy them from Settings > Fix a problem. The usbip-win2 driver stays too.',
    True, False);
  LegacyChoicePage.Add('Remove PadRelay Legacy (recommended)');
  LegacyChoicePage.Add('Keep both');
  LegacyChoicePage.SelectedValueIndex := 0;
  WizardForm.TasksList.Offset := ScaleX(10);
  WizardForm.RunList.Offset := ScaleX(10);
  WizardForm.TasksList.MinItemHeight := ScaleY(24);
  WizardForm.RunList.MinItemHeight := ScaleY(24);
end;

procedure ClearTempDriver();
begin
  if FileExists(DriverTempPath()) and not DeleteFile(DriverTempPath()) then
    Log('Could not clear the temporary driver installer.');
end;

procedure OfferDriverInstall();
var
  Action, Kind, Outcome, VersionNow: String;
  Verified: TFileStream;
  ExecOk, Registered: Boolean;
  Status: Integer;
begin
  RestartRequired := False;
  Action := PrepareDriverChange(WizardSilent, DriverPresentAtStart, UserChoseDriverInstall());
  Log('Driver action: ' + Action);
  if Action <> 'install' then
  begin
    DriverOutcome := Action;
    if Action = 'unchanged' then
      Log('Existing usbip-win2 driver left unchanged.');
    Exit;
  end;

  Verified := nil;
  Kind := ClassifyAcquire(AcquireDriver(Verified));
  if Kind <> 'verified' then
  begin
    DriverOutcome := InterpretDriverSetup(Kind, False, 0);
    Log('Driver outcome: ' + DriverOutcome);
    if Verified <> nil then
      Verified.Free;
    ClearTempDriver();
    Exit;
  end;

  Status := 0;
  try
    if UsbipDriverPresent(VersionNow) then
    begin
      Log('Existing usbip-win2 driver left unchanged.');
      DriverOutcome := 'unchanged';
      Exit;
    end;
    DriverProgress.SetText('Installing USB/IP ' + USBIPVersion + '...', '');
    DriverProgress.Show;
    try
      DriverProgress.Animate;
      ExecOk := ShellExec('runas', DriverTempPath(), DriverOptions, ExpandConstant('{tmp}'), SW_SHOWNORMAL, ewWaitUntilTerminated, Status);
    finally
      DriverProgress.Hide;
    end;
    if ExecOk then
      Outcome := InterpretDriverSetup('verified', True, Status)
    else
      Outcome := InterpretDriverSetup('verified', False, Status);
    if Outcome = 'success' then
    begin
      Registered := UsbipDriverPresent(VersionNow) and DriverIsCurrent(VersionNow);
      Outcome := FinalizeDriverOutcome(Outcome, Registered);
    end;
    DriverOutcome := Outcome;
    RestartRequired := DriverSetupNeedsRestart(DriverOutcome, Status);
    Log('Driver outcome: ' + DriverOutcome);
  finally
    Verified.Free;
    ClearTempDriver();
  end;
end;

function CanOpenPathForWrite(const Path: String; var Reason: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := True;
  if not FileExists(Path) then
    Exit;
  try
    // Open an existing file without creating, truncating, or writing to it.
    Stream := TFileStream.Create(Path, fmOpenWrite or fmShareDenyNone);
    Stream.Free();
  except
    Reason := GetExceptionMessage();
    Result := False;
  end;
end;

function CanReplaceFile(const Name: String; var Reason: String): Boolean;
begin
  Result := CanOpenPathForWrite(ExpandConstant('{app}\') + Name, Reason);
end;

procedure RetryLegacyClosed();
var
  VersionNow, UninsNow, DirNow, Reason: String;
begin
  while UserChoseLegacyRemove() and DetectLegacyInstall(VersionNow, UninsNow, DirNow) do
  begin
    Reason := '';
    if CanOpenPathForWrite(AddBackslash(DirNow) + 'PadRelay.exe', Reason) then
      Exit;
    if SuppressibleMsgBox(
        'PadRelay Legacy is currently running.' + #13#10#13#10 +
        'Quit PadRelay Legacy from the tray icon near the clock, then choose Retry. Choose Cancel to keep PadRelay Legacy for now and continue installing PadRelay.',
        mbInformation, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then
    begin
      LegacyChoicePage.SelectedValueIndex := 1;
      Exit;
    end;
  end;
end;

procedure PreserveUsbipBeforeLegacyUninstall();
begin
  // Prevent Legacy's driver cleanup from prompting UAC or uninstalling usbip-win2.
  RegDeleteValue(HKCU, LegacyAppKey, 'DriverVersion');
  RegDeleteValue(HKCU, LegacyAppKey, 'DriverUninstaller');
  RegDeleteKeyIfEmpty(HKCU, LegacyAppKey);
end;

procedure RemoveLegacyIfChosen();
var
  Action, VersionNow, UninsNow, DirNow, Reason: String;
  ExecOk: Boolean;
  Status: Integer;
begin
  Action := PrepareLegacyAction(WizardSilent, LegacyPresentAtStart, UserChoseLegacyRemove());
  Log('Legacy action: ' + Action);
  if Action <> 'remove' then
  begin
    LegacyOutcome := Action;
    Exit;
  end;
  if not DetectLegacyInstall(VersionNow, UninsNow, DirNow) then
  begin
    LegacyOutcome := 'absent';
    Exit;
  end;
  Reason := '';
  if not CanOpenPathForWrite(AddBackslash(DirNow) + 'PadRelay.exe', Reason) then
  begin
    Log('Skipping Legacy removal because PadRelay.exe is in use: ' + Reason);
    LegacyOutcome := 'busy';
    Exit;
  end;
  PreserveUsbipBeforeLegacyUninstall();
  Status := 0;
  ExecOk := Exec(UninsNow, LegacyUninstallOptions, '', SW_HIDE, ewWaitUntilTerminated, Status);
  if ExecOk and (Status = 0) and (not RegKeyExists(HKCU, LegacyUninstallKey)) then
    LegacyOutcome := 'removed'
  else
  begin
    Log('Legacy uninstall did not complete cleanly. Status=' + IntToStr(Status));
    LegacyOutcome := 'failed';
  end;
end;

function CheckInstallFiles(): String;
var
  Busy, Reason: String;
begin
  Result := '';
  if not CanReplaceFile('PadRelay-Next.exe', Reason) then
    Busy := 'PadRelay-Next.exe'
  else if not CanReplaceFile('PadRelay-Next-CLI.exe', Reason) then
    Busy := 'PadRelay-Next-CLI.exe'
  else if not CanReplaceFile('SDL3.dll', Reason) then
    Busy := 'SDL3.dll'
  else
    Exit;

  Log('Cannot replace ' + Busy + '. ' + Reason);
  Result :=
    'PadRelay cannot update ' + Busy + ' because the file is currently in use.' + #13#10#13#10 +
    'Close PadRelay (and save any unsaved profile changes), then try again.' + #13#10#13#10 +
    Reason;
end;

// Poll briefly: PadRelay's own updater quits right after starting Setup.
function WaitForInstallFiles(Milliseconds: Integer): String;
var
  Waited: Integer;
begin
  Result := CheckInstallFiles();
  Waited := 0;
  while (Result <> '') and (Waited < Milliseconds) do
  begin
    Sleep(250);
    Waited := Waited + 250;
    Result := CheckInstallFiles();
  end;
end;

procedure ForceClosePadRelay(IncludeCommandLine: Boolean);
begin
  ForceClosePadRelayIn(ExpandConstant('{app}'), IncludeCommandLine);
end;

// Close the desktop PadRelay without asking. PadRelay 2.0.4 and later exit cleanly on
// Setup's quit request and keep unsaved editor changes by refusing to quit.
// Older versions cannot be asked: Setup closes the desktop app directly only
// when no PadRelay window is on screen (tray or background sign-in only).
// Terminal sessions (an unsaved `configure` draft, a game started through the
// Steam launch option) are never closed without the player's choice.
function CloseRunningPadRelay(): String;
begin
  Result := WaitForInstallFiles(3000);
  if Result = '' then
    Exit;
  // A terminal session may be driving a game. Never interrupt it, not even
  // through the quit request a terminal `run` owner would obey: ask instead.
  if TerminalPadRelayRunningIn(ExpandConstant('{app}')) then
    Exit;
  if AskPadRelayToQuit() then
    Result := WaitForInstallFiles(10000)
  else if not PadRelayWindowOpenIn(ExpandConstant('{app}')) then
  begin
    Log('PadRelay does not support a clean quit request; closing the desktop app directly.');
    ForceClosePadRelay(False);
    Result := WaitForInstallFiles(5000);
  end;
end;

function RetryFileCheck(Problem: String): Boolean;
var
  Labels: TArrayOfString;
begin
  Result := True;
  if Problem = '' then
    Exit;
  Problem := CloseRunningPadRelay();
  SetArrayLength(Labels, 2);
  Labels[0] := 'Try again';
  Labels[1] := 'Close PadRelay and continue';
  while Problem <> '' do
  begin
    case TaskDialogMsgBox('PadRelay is still open',
        'Setup closes PadRelay automatically, but PadRelay is still open. It may have changes that are not saved yet, ' +
        'a PadRelay command-line session may be running, or a game started through PadRelay''s Steam launch option may still be running.' + #13#10#13#10 +
        'To keep your work, save it (or quit the game), then choose Try again. ' +
        'Choose Close PadRelay and continue to close every PadRelay now and discard unsaved changes. Saved profiles are always kept.' + #13#10#13#10 +
        Problem,
        mbConfirmation, MB_YESNOCANCEL, Labels, 0) of
      IDYES:
        Problem := CloseRunningPadRelay();
      IDNO:
        begin
          ForceClosePadRelay(True);
          Problem := WaitForInstallFiles(5000);
        end;
    else
      begin
        Result := False;
        Exit;
      end;
    end;
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (LegacyChoicePage <> nil) and (CurPageID = LegacyChoicePage.ID) then
    LegacyKeptByChoice := LegacyChoicePage.SelectedValueIndex = 1;
  if CurPageID = wpFinished then
    RestartNow := RestartRequired and WizardForm.YesRadio.Checked;
  // Ask about a PadRelay that is still open while Back and Cancel still work.
  if ((CurPageID = wpReady) or (CurPageID = wpSelectTasks)) and not WizardSilent then
    Result := RetryFileCheck(CheckInstallFiles());
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  // A skipped, canceled, or failed driver check or Legacy removal must not abort installation.
  // An in-app update runs with only a progress window but may still ask the
  // player (unsaved changes, a game or terminal session), so it uses the
  // interactive path. Other silent installs never prompt.
  Result := CheckInstallFiles();
  if (Result <> '') and WizardSilent and (not UpdateMode) then
    Result := CloseRunningPadRelay()
  else if Result <> '' then
  begin
    if RetryFileCheck(Result) then
      Result := CheckInstallFiles()
    else
      // The player chose Cancel: say so instead of repeating a file check
      // that may be out of date by now.
      Result := 'Setup was canceled. PadRelay was not changed.';
  end;
  if Result <> '' then
    Exit;
  if not WizardSilent then
    RetryLegacyClosed();
  RemoveLegacyIfChosen();
  OfferDriverInstall();
  NeedsRestart := RestartRequired;
end;

function NeedRestart(): Boolean;
begin
  Result := RestartRequired;
end;

function InitializeUninstall(): Boolean;
var
  Problem: String;
begin
  Problem := CheckInstallFiles();
  if UninstallSilent then
  begin
    if Problem <> '' then
      Problem := CloseRunningPadRelay();
    Result := (Problem = '');
  end
  else
    Result := RetryFileCheck(Problem);
  if Result and (not UninstallSilent) and
     RegKeyExists(HKLM, 'SYSTEM\CurrentControlSet\Services\PadRelaySignIn') then
  begin
    if SuppressibleMsgBox(
      'Optional Windows sign-in controller support (PadRelaySignIn) is currently enabled in Program Files.' + #13#10#13#10 +
      'Choose Cancel to disable it first in PadRelay -> Settings, or choose OK to uninstall only this per-user copy of PadRelay.',
      mbInformation, MB_OKCANCEL, IDOK) = IDCANCEL then
      Result := False;
  end;
end;

// Remove only the sign-in command created by this installation.
procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Key, Command, Expected: String;
begin
  if Step <> usPostUninstall then
    Exit;
  Key := 'Software\Microsoft\Windows\CurrentVersion\Run';
  Expected := '"' + ExpandConstant('{app}\PadRelay-Next.exe') + '" --play';
  if RegQueryStringValue(HKCU, Key, 'PadRelay Next', Command) and
     (CompareText(Command, Expected) = 0) then
    RegDeleteValue(HKCU, Key, 'PadRelay Next');
  RegDeleteValue(HKCU, 'Software\PadRelay Next\Couch', ExpandConstant('{app}\PadRelay-Next.exe'));
end;
