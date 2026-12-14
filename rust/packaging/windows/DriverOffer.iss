// Pinned usbip-win2 0.9.8.1 acquisition for PadRelay Next.
// File name, URL, size, and SHA-256 match installer/Driver.iss.
// This file verifies only. It does not elevate or start the driver installer.
const
  USBIPVersion = '0.9.8.1';
  USBIPFile = 'USBip-' + USBIPVersion + '-x64.exe';
  USBIPURL = 'https://github.com/vadimgrn/usbip-win2/releases/download/v.' + USBIPVersion + '/' + USBIPFile;
  USBIPSHA256 = '38cad6d4432b52d5bb9409d9ad03b72fdffc4ada4cd3a48fbeca1a2752a8518a';
  USBIPBytes = 26083632;
  UsbipUninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{199505b0-b93d-4521-a8c7-897818e0205a}_is1';
  DriverOptions = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /RESTARTEXITCODE=3010 /COMPONENTS="main,client" /TASKS="vcredist"';

var
  DriverDownload: TDownloadWizardPage;
  DriverProgress: TOutputMarqueeProgressWizardPage;

procedure InitializeDriverPages();
begin
  DriverDownload := CreateDownloadPage('Downloading usbip-win2 ' + USBIPVersion,
    'The download page shows the upstream installer address. The file is checked before Windows asks for permission.', nil);
  // Keep the URL visible. The download is a user-chosen step, not a background fetch.
  DriverDownload.ShowBaseNameInsteadOfUrl := False;
  DriverProgress := CreateOutputMarqueeProgressPage('Checking usbip-win2 ' + USBIPVersion,
    'Setup is verifying the installer. Windows may later ask for permission to run it.');
end;

function DriverIsCurrent(const Version: String): Boolean;
var
  Installed, Required: Int64;
begin
  Result := StrToVersion(Version, Installed) and StrToVersion(USBIPVersion, Required) and
    (ComparePackedVersion(Installed, Required) >= 0);
end;

function UsbipDriverPresent(var Version: String): Boolean;
begin
  Version := '';
  Result := RegKeyExists(HKLM64, UsbipUninstallKey) or
    RegKeyExists(HKLM64, 'SYSTEM\CurrentControlSet\Services\usbip2_ude');
  if Result then
    RegQueryStringValue(HKLM64, UsbipUninstallKey, 'DisplayVersion', Version);
end;

// Silent setup never reaches a download. An existing driver is never replaced.
// Install is returned only for an interactive choice when no driver is present.
function PrepareDriverChange(Silent, DriverPresent, UserChoseInstall: Boolean): String;
begin
  if Silent then
    Result := 'skip-silent'
  else if DriverPresent then
    Result := 'unchanged'
  else if not UserChoseInstall then
    Result := 'skip-choice'
  else
    Result := 'install';
end;

function ClassifyAcquire(const AcquireResult: String): String;
begin
  if AcquireResult = '' then
    Result := 'verified'
  else if AcquireResult = 'cancel' then
    Result := 'canceled'
  else
    Result := 'failed';
end;

function InterpretDriverSetup(const Kind: String; ExecOk: Boolean; Status: Integer): String;
begin
  if Kind = 'canceled' then
    Result := 'canceled'
  else if Kind <> 'verified' then
    Result := 'failed'
  else if (not ExecOk) and (Status = 1223) then
    Result := 'canceled'
  else if (not ExecOk) or ((Status <> 0) and (Status <> 3010)) then
    Result := 'failed'
  else
    Result := 'success';
end;

function FinalizeDriverOutcome(const ExecOutcome: String; Registered: Boolean): String;
begin
  if (ExecOutcome = 'success') and (not Registered) then
    Result := 'failed'
  else
    Result := ExecOutcome;
end;

function DriverSetupNeedsRestart(const Outcome: String; Status: Integer): Boolean;
begin
  Result := (Outcome = 'success') and (Status = 3010);
end;

function DriverTempPath(): String;
begin
  Result := ExpandConstant('{tmp}\') + USBIPFile;
end;

procedure DownloadDriver();
begin
  DriverDownload.Clear;
  DriverDownload.Add(USBIPURL, USBIPFile, USBIPSHA256);
  DriverDownload.Show;
  try
    DriverDownload.Download;
  finally
    DriverDownload.Hide;
  end;
end;

// Copy just the bytes. CopyFile preserves the read-only attribute from
// removable media, which prevents a retry after a canceled UAC prompt.
procedure StageOfflineDriver(const Source, Target: String);
var
  Reader, Writer: TFileStream;
  Size: Int64;
begin
  Reader := TFileStream.Create(Source, fmOpenRead or fmShareDenyWrite);
  try
    if not FileSize64(Source, Size) or (Size <> USBIPBytes) then
      RaiseException('Offline driver verification failed.');
    Writer := TFileStream.Create(Target, fmCreate);
    try
      if Writer.CopyFrom(Reader, USBIPBytes, 65536) <> USBIPBytes then
        RaiseException('Could not copy the offline driver.');
    finally
      Writer.Free;
    end;
  finally
    Reader.Free;
  end;
end;

// Holds the verified file open. The caller starts it only after this returns
// an empty string, and only from the elevated driver-installer step.
function AcquireDriver(var Verified: TFileStream): String;
var
  OfflineFile, TempFile, Reason: String;
  Offline, Done: Boolean;
begin
  Verified := nil;
  OfflineFile := ExpandConstant('{src}\') + USBIPFile;
  TempFile := DriverTempPath();
  Done := False;
  repeat
    Result := 'fail';
    Reason := '';
    Offline := FileExists(OfflineFile);
    try
      if not Offline then
      begin
        Log('Getting the USB/IP driver from the upstream release.');
        DownloadDriver();
      end;
      DriverProgress.SetText('Checking the USB/IP driver...', USBIPFile);
      DriverProgress.Show;
      try
        DriverProgress.Animate;
        if Offline then
        begin
          Log('Checking the offline USB/IP driver next to Setup.');
          StageOfflineDriver(OfflineFile, TempFile);
        end;
        Verified := TFileStream.Create(TempFile, fmOpenRead or fmShareDenyWrite);
        if CompareText(GetSHA256OfStream(Verified), USBIPSHA256) <> 0 then
          RaiseException('Driver verification failed.');
        Log('Verified USB/IP ' + USBIPVersion + ' before elevation.');
        Result := '';
        Done := True;
      finally
        DriverProgress.Hide;
      end;
    except
      Log('Could not prepare USB/IP. ' + GetExceptionMessage());
      if Verified <> nil then
      begin
        Verified.Free;
        Verified := nil;
      end;
      if FileExists(TempFile) and not DeleteFile(TempFile) then
        Log('Could not clear the unverified temporary driver.');
      if (not Offline) and DriverDownload.AbortedByUser then
      begin
        Result := 'cancel';
        Done := True;
      end
      else if Offline then
        Reason := 'Setup could not verify the copy of ' + USBIPFile +
          ' next to PadRelay Next Setup. Replace it with the original file, or remove it so Setup can download a fresh copy.'
      else
        Reason := 'Setup could not download and verify the USB/IP driver. Check your internet connection. ' +
          'To install offline, put ' + USBIPFile + ' next to PadRelay Next Setup.';
    end;
    if Done or WizardSilent then
      Exit;
  until SuppressibleMsgBox(Reason + #13#10#13#10 +
      'Choose Retry to try again, or Cancel to continue without the driver. The editor and mapping tester still work.',
      mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY;
  Result := 'cancel';
  Log('Driver download or verification was canceled. Setup will continue without it.');
end;
