param(
    [string]$Iscc = 'ISCC.exe',
    [switch]$Online,
    [string]$OfflineFile
)

# Exercise only version detection, staging and verification. The probe has
# no registry actions, no elevation and no way to launch the staged file.
$ErrorActionPreference = 'Stop'
$output = (New-Item -ItemType Directory -Path (Join-Path $PSScriptRoot '..\dist') -Force).FullName
$root = Join-Path $output ('driver-check-' + [guid]::NewGuid())
$probe = Join-Path $root 'DriverProbe.exe'
$offline = Join-Path $root 'USBip-0.9.8.1-x64.exe'
$expected = '38cad6d4432b52d5bb9409d9ad03b72fdffc4ada4cd3a48fbeca1a2752a8518a'

function Invoke-DriverProbe([string]$Case, [string]$Version, [int]$ExitCode, [string]$Marker, [switch]$Download) {
    $log = Join-Path $root "$Case.log"
    $options = '/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG="{0}" /VERSION="{1}"' -f $log, $Version
    if ($Download) { $options += ' /ONLINE=1' }
    $process = Start-Process -FilePath $probe -ArgumentList $options -WindowStyle Hidden -PassThru
    if (!$process.WaitForExit(180000)) { throw "$Case timed out" }
    $messages = Get-Content -LiteralPath $log
    if ($process.ExitCode -ne $ExitCode -or !($messages -match $Marker)) {
        $messages | Select-Object -Last 25
        throw "$Case exited with $($process.ExitCode), expected $ExitCode and '$Marker'"
    }
    if (!$Download -and ($messages -match 'Getting the USB/IP driver')) {
        throw "$Case unexpectedly tried to download the driver"
    }
    if ($messages -match 'Probe found an unverified temporary file') {
        throw "$Case left an unverified driver in the staging folder"
    }
    Write-Host "$Case passed"
}

New-Item -ItemType Directory -Path $root | Out-Null
try {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'Driver.iss') -Destination $root
    $script = Join-Path $root 'DriverProbe.iss'
    Set-Content -LiteralPath $script -Encoding UTF8 -Value @'
[Setup]
AppName=PadRelay driver acquisition test
AppVersion=1
PrivilegesRequired=lowest
CreateAppDir=no
Uninstallable=no
CloseApplications=no
OutputDir=.
OutputBaseFilename=DriverProbe
[Code]
#include "Driver.iss"

procedure InitializeWizard();
begin
  InitializeDriverPages();
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Verified, Writer: TFileStream;
  Blocked, Online: Boolean;
  Sidecar: String;
begin
  Result := '';
  if DriverIsCurrent(ExpandConstant('{param:VERSION|}')) then
  begin
    Log('Probe skipped current driver');
    Exit;
  end;
  Sidecar := ExpandConstant('{src}\') + USBIPFile;
  Online := ExpandConstant('{param:ONLINE|0}') = '1';
  if not Online and not FileExists(Sidecar) then
  begin
    Result := 'Probe refused network access';
    Exit;
  end;
  Result := AcquireDriver(Verified);
  if Result <> '' then
  begin
    if FileExists(DriverTempPath()) then
      Log('Probe found an unverified temporary file');
    Log('Probe rejected the driver. ' + Result);
    Exit;
  end;
  try
    if CompareText(GetSHA256OfFile(DriverTempPath()), USBIPSHA256) <> 0 then
    begin
      Result := 'Unexpected temp file digest';
      Exit;
    end;
    Blocked := False;
    try
      Writer := TFileStream.Create(DriverTempPath(), fmOpenWrite or fmShareDenyNone);
      Writer.Free;
    except
      Blocked := True;
    end;
    if not Blocked then
    begin
      Result := 'Verified driver could still be written';
      Exit;
    end;
    if Online and not CopyFile(DriverTempPath(), Sidecar, True) then
    begin
      Result := 'Could not keep a verified file for the offline probe';
      Exit;
    end;
    Log('Probe verified and locked the staged driver');
  finally
    Verified.Free;
  end;
  if not Online then
  begin
    Result := AcquireDriver(Verified);
    if Result = '' then
    begin
      Verified.Free;
      Log('Probe repeated offline verification');
    end;
  end;
end;
'@
    & $Iscc /Q $script
    if ($LASTEXITCODE) { throw 'Could not compile driver probe' }

    Set-Content -LiteralPath $offline -Value 'invalid file' -Encoding ASCII
    Invoke-DriverProbe 'current' '0.9.8.1' 0 'Probe skipped current driver'
    Invoke-DriverProbe 'newer' '0.10.0.0' 0 'Probe skipped current driver'
    Invoke-DriverProbe 'missing' '' 7 'Offline driver verification failed'
    Invoke-DriverProbe 'unreadable-version' 'unknown' 7 'Offline driver verification failed'
    $fixture = [IO.File]::OpenWrite($offline)
    try { $fixture.SetLength(26083632) } finally { $fixture.Dispose() }
    Invoke-DriverProbe 'wrong-hash' '0.9.8.0' 7 'Driver verification failed'
    Remove-Item -LiteralPath $offline -Force

    if ($Online) {
        Invoke-DriverProbe 'download' '' 0 'Probe verified and locked' -Download
    } elseif ($OfflineFile) {
        if ((Get-FileHash -Algorithm SHA256 -LiteralPath $OfflineFile).Hash -ne $expected) {
            throw 'Incorrect offline fixture digest'
        }
        Copy-Item -LiteralPath $OfflineFile -Destination $offline
    }
    if ($Online -or $OfflineFile) {
        if ((Get-FileHash -Algorithm SHA256 -LiteralPath $offline).Hash -ne $expected) {
            throw 'Unexpected upstream digest'
        }
        $copy = Get-Item -LiteralPath $offline
        $copy.IsReadOnly = $true
        try {
            Invoke-DriverProbe 'offline-retry' '0.9.7.0' 0 'Probe repeated offline verification'
        } finally { $copy.IsReadOnly = $false }
        if ((Get-FileHash -Algorithm SHA256 -LiteralPath $offline).Hash -ne $expected) {
            throw 'The original offline file changed'
        }
    }
} finally {
    $actual = (Resolve-Path -LiteralPath $root).Path
    if ($actual -ne $root -or (Split-Path $actual) -ne $output -or (Get-Item -LiteralPath $root).LinkType) {
        throw "Unexpected test folder $actual"
    }
    Remove-Item -LiteralPath $actual -Recurse -Force
}
