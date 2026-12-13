// Keep acquisition separate from elevation. This file can be tested without
// invoking the driver installer or touching the machine's installation state.
const
  USBIPVersion = '0.9.8.1';
  USBIPFile = 'USBip-' + USBIPVersion + '-x64.exe';
  USBIPURL = 'https://github.com/vadimgrn/usbip-win2/releases/download/v.' + USBIPVersion + '/' + USBIPFile;
  USBIPSHA256 = '38cad6d4432b52d5bb9409d9ad03b72fdffc4ada4cd3a48fbeca1a2752a8518a';
  USBIPBytes = 26083632;

var
  DriverDownload: TDownloadWizardPage;
  DriverProgress: TOutputMarqueeProgressWizardPage;

procedure InitializeDriverPages();
begin
  DriverDownload := CreateDownloadPage('Downloading the USB/IP driver',
    'PadRelay needs this driver so games can see your controller.', nil);
  DriverDownload.ShowBaseNameInsteadOfUrl := True;
  DriverProgress := CreateOutputMarqueeProgressPage('Setting up the USB/IP driver',
    'Windows may ask for permission to install this driver.');
end;

function DriverIsCurrent(const Version: String): Boolean;
var
  Installed, Required: Int64;
begin
  Result := StrToVersion(Version, Installed) and StrToVersion(USBIPVersion, Required) and
    (ComparePackedVersion(Installed, Required) >= 0);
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

// The caller holds this exact file open through ShellExec. Neither source
// can be substituted between the final SHA-256 check and the UAC prompt.
function AcquireDriver(var Verified: TFileStream): String;
var
  OfflineFile, TempFile: String;
  Offline: Boolean;
begin
  Verified := nil;
  OfflineFile := ExpandConstant('{src}\') + USBIPFile;
  TempFile := DriverTempPath();
  repeat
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
      finally
        DriverProgress.Hide;
      end;
      Result := '';
      Exit;
    except
      Log('Could not prepare USB/IP. ' + GetExceptionMessage());
      if Verified <> nil then
      begin
        Verified.Free;
        Verified := nil;
      end;
      // A retry may switch from the offline copy to the upstream download.
      if FileExists(TempFile) and not DeleteFile(TempFile) then
        Log('Could not clear the unverified temporary driver.');
      if not Offline and DriverDownload.AbortedByUser then
      begin
        Result := 'The USB/IP download was canceled. PadRelay needs this driver to continue.';
        Exit;
      end;
      if Offline then
        Result := 'Setup could not verify the copy of ' + USBIPFile + ' next to PadRelay Setup. ' +
          'Replace it with the original file or remove it so Setup can download a fresh copy.'
      else
        Result := 'Setup could not download and verify the USB/IP driver. Check your internet connection. ' +
          'To install offline, put ' + USBIPFile + ' next to PadRelay Setup.';
    end;
    if WizardSilent then
      Exit;
  until SuppressibleMsgBox(Result + #13#10#13#10 + 'Choose Retry to try again.',
    mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY;
end;
