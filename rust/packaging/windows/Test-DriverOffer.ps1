# Offline checks for the PadRelay usbip-win2 offer.
# Compiles a probe that cannot elevate or start the driver installer.
# Does not run PadRelay-Next-Setup, download a driver, or change the machine.
param(
    [string]$Iscc
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$packagingDir = $PSScriptRoot
$repoRoot = (Resolve-Path -LiteralPath (Join-Path $packagingDir '..\..\..')).Path
$offerSource = Join-Path $packagingDir 'DriverOffer.iss'

function Resolve-IsccPath([string]$Requested, [string]$RepoRootPath) {
    if ($Requested) {
        if (Test-Path -LiteralPath $Requested -PathType Leaf) {
            return (Resolve-Path -LiteralPath $Requested).Path
        }
        $cmd = Get-Command -Name $Requested -ErrorAction SilentlyContinue
        if ($cmd) { return $cmd.Source }
        throw "ISCC compiler not found at '$Requested'."
    }
    $localToolchain = Join-Path (Split-Path -Parent $RepoRootPath) '.toolchain\inno\ISCC.exe'
    if (Test-Path -LiteralPath $localToolchain -PathType Leaf) {
        return (Resolve-Path -LiteralPath $localToolchain).Path
    }
    $onPath = Get-Command -Name 'ISCC.exe' -ErrorAction SilentlyContinue
    if ($onPath) { return $onPath.Source }
    throw "ISCC.exe not found. Pass -Iscc <path>."
}

$resolvedIscc = Resolve-IsccPath -Requested $Iscc -RepoRootPath $repoRoot
$offerText = Get-Content -LiteralPath $offerSource -Raw
if ($offerText -match 'ShellExec\s*\(|\bExec\s*\(|\brunas\b') {
    throw 'DriverOffer.iss must not elevate or start a process.'
}

$root = Join-Path $env:TEMP ('padrelay-driver-offer-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root | Out-Null
$probeExe = Join-Path $root 'DriverOfferProbe.exe'

function Invoke-OfferProbe([string]$Case, [string[]]$Present, [string[]]$Absent) {
    $log = Join-Path $root "$Case.log"
    $options = '/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG="{0}" /CASE={1}' -f $log, $Case
    $process = Start-Process -FilePath $probeExe -ArgumentList $options -WorkingDirectory $root -WindowStyle Hidden -PassThru
    if (-not $process.WaitForExit(90000)) {
        try { $process.Kill() } catch { }
        throw "$Case timed out"
    }
    $messages = @(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue)
    $text = $messages -join "`n"
    $missing = @($Present | Where-Object { $text -notmatch [regex]::Escape($_) })
    $forbidden = @($Absent | Where-Object { $text -match [regex]::Escape($_) })
    # A completed install exits 0. Initialization failure exits 1. Any other code
    # means PrepareToInstall stopped Setup before it copied files or wrote keys.
    if ($process.ExitCode -eq 0 -or $process.ExitCode -eq 1 -or $missing.Count -or $forbidden.Count) {
        $messages | Select-Object -Last 30 | ForEach-Object { Write-Host $_ }
        throw "$Case exited $($process.ExitCode). Missing: $($missing -join ', '). Forbidden: $($forbidden -join ', ')."
    }
    $uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{B7E4A1C2-8F0D-4C55-9A11-6D0E5F3A2B17}_is1'
    if (Test-Path -LiteralPath $uninstallKey) {
        throw "$Case wrote an uninstall key."
    }
    Write-Host "$Case passed"
}

try {
    Copy-Item -LiteralPath $offerSource -Destination (Join-Path $root 'DriverOffer.iss')
    $script = Join-Path $root 'DriverOfferProbe.iss'
    $probeSource = @'
[Setup]
AppId={{B7E4A1C2-8F0D-4C55-9A11-6D0E5F3A2B17}
AppName=PadRelay driver offer probe
AppVersion=1
PrivilegesRequired=lowest
CreateAppDir=no
Uninstallable=no
CloseApplications=no
OutputDir=.
OutputBaseFilename=DriverOfferProbe
[Code]
#include "DriverOffer.iss"

function YesNo(Value: Boolean): String;
begin
  if Value then Result := 'yes' else Result := 'no';
end;

procedure LogPolicy();
begin
  Log('policy silent-despite-choice=' + PrepareDriverChange(True, False, True));
  Log('policy unchanged-even-if-chosen=' + PrepareDriverChange(False, True, True));
  Log('policy unchanged-not-chosen=' + PrepareDriverChange(False, True, False));
  Log('policy skip-choice=' + PrepareDriverChange(False, False, False));
  Log('policy install-when-chosen=' + PrepareDriverChange(False, False, True));
  Log('policy classify-ok=' + ClassifyAcquire(''));
  Log('policy classify-cancel=' + ClassifyAcquire('cancel'));
  Log('policy classify-other=' + ClassifyAcquire('fail'));
  Log('policy outcome-success=' + InterpretDriverSetup('verified', True, 0));
  Log('policy outcome-restart=' + InterpretDriverSetup('verified', True, 3010));
  Log('policy outcome-cancel-download=' + InterpretDriverSetup('canceled', False, 0));
  Log('policy outcome-cancel-uac=' + InterpretDriverSetup('verified', False, 1223));
  Log('policy outcome-fail-acquire=' + InterpretDriverSetup('failed', False, 0));
  Log('policy outcome-fail-exit=' + InterpretDriverSetup('verified', True, 1));
  Log('policy outcome-fail-exec=' + InterpretDriverSetup('verified', False, 1));
  Log('policy outcome-unregistered=' + FinalizeDriverOutcome('success', False));
  Log('policy outcome-registered=' + FinalizeDriverOutcome('success', True));
  Log('policy restart-success=' + YesNo(DriverSetupNeedsRestart('success', 3010)));
  Log('policy restart-failed=' + YesNo(DriverSetupNeedsRestart('failed', 3010)));
  Log('policy restart-canceled=' + YesNo(DriverSetupNeedsRestart('canceled', 3010)));
  Log('policy restart-zero=' + YesNo(DriverSetupNeedsRestart('success', 0)));
  Log('policy current-required=' + YesNo(DriverIsCurrent(USBIPVersion)));
  Log('policy current-newer=' + YesNo(DriverIsCurrent('0.10.0.0')));
  Log('policy current-older=' + YesNo(DriverIsCurrent('0.9.8.0')));
  Log('policy current-empty=' + YesNo(DriverIsCurrent('')));
  Log('policy current-unknown=' + YesNo(DriverIsCurrent('unknown')));
  Log('Probe did not start the driver installer');
end;

procedure InitializeWizard();
begin
  InitializeDriverPages();
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Verified: TFileStream;
  CaseName, Sidecar, AcquireResult: String;
begin
  // Stop Setup before it copies files or writes an uninstall key.
  Result := 'probe-checked';
  CaseName := ExpandConstant('{param:CASE|policy}');
  Log('Probe case ' + CaseName);
  if CaseName = 'policy' then
  begin
    LogPolicy();
    Exit;
  end;
  if CaseName = 'nonetwork' then
  begin
    Log('Driver action: ' + PrepareDriverChange(True, False, True));
    Sidecar := ExpandConstant('{src}\') + USBIPFile;
    if FileExists(Sidecar) then
      Log('Probe saw an unexpected sidecar')
    else
      Log('Probe refused network access');
    Log('Probe did not start the driver installer');
    Exit;
  end;
  Sidecar := ExpandConstant('{src}\') + USBIPFile;
  if not FileExists(Sidecar) then
  begin
    Log('Probe refused network access');
    Log('Probe did not start the driver installer');
    Exit;
  end;
  AcquireResult := AcquireDriver(Verified);
  if AcquireResult <> '' then
  begin
    if FileExists(DriverTempPath()) then
      Log('Probe found an unverified temporary file');
    Log('Probe rejected the driver. ' + AcquireResult);
    Log('Probe did not start the driver installer');
    if Verified <> nil then
      Verified.Free;
    Exit;
  end;
  try
    Log('Probe verified and locked the staged driver');
  finally
    if Verified <> nil then
      Verified.Free;
  end;
  Log('Probe did not start the driver installer');
end;
'@
    if ($probeSource -match 'ShellExec\s*\(') {
        throw 'Probe script must not start a process.'
    }
    Set-Content -LiteralPath $script -Encoding ASCII -Value $probeSource
    & $resolvedIscc /Q $script
    if ($LASTEXITCODE) { throw "Could not compile driver offer probe (ISCC $LASTEXITCODE)." }
    if (-not (Test-Path -LiteralPath $probeExe)) { throw "Probe was not created: $probeExe" }

    $absentNetwork = @(
        'Getting the USB/IP driver',
        'Verified USB/IP',
        'Probe found an unverified temporary file',
        'Probe verified and locked'
    )
    Invoke-OfferProbe 'policy' @(
        'policy silent-despite-choice=skip-silent',
        'policy unchanged-even-if-chosen=unchanged',
        'policy unchanged-not-chosen=unchanged',
        'policy skip-choice=skip-choice',
        'policy install-when-chosen=install',
        'policy classify-ok=verified',
        'policy classify-cancel=canceled',
        'policy classify-other=failed',
        'policy outcome-success=success',
        'policy outcome-restart=success',
        'policy outcome-cancel-download=canceled',
        'policy outcome-cancel-uac=canceled',
        'policy outcome-fail-acquire=failed',
        'policy outcome-fail-exit=failed',
        'policy outcome-fail-exec=failed',
        'policy outcome-unregistered=failed',
        'policy outcome-registered=success',
        'policy restart-success=yes',
        'policy restart-failed=no',
        'policy restart-canceled=no',
        'policy restart-zero=no',
        'policy current-required=yes',
        'policy current-newer=yes',
        'policy current-older=no',
        'policy current-empty=no',
        'policy current-unknown=no',
        'Probe did not start the driver installer'
    ) $absentNetwork

    Invoke-OfferProbe 'nonetwork' @(
        'Driver action: skip-silent',
        'Probe refused network access',
        'Probe did not start the driver installer'
    ) $absentNetwork

    $sidecar = Join-Path $root 'USBip-0.9.8.1-x64.exe'
    Set-Content -LiteralPath $sidecar -Value 'invalid file' -Encoding ASCII
    try {
        Invoke-OfferProbe 'bad-size' @(
            'Offline driver verification failed',
            'Probe rejected the driver. fail',
            'Probe did not start the driver installer'
        ) $absentNetwork
    } finally {
        Remove-Item -LiteralPath $sidecar -Force
    }

    $bytes = [int64]([regex]::Match($offerText, '(?m)^\s*USBIPBytes = (\d+);')).Groups[1].Value
    if ($bytes -le 0) { throw 'USBIPBytes was not read from DriverOffer.iss.' }
    $stream = [IO.File]::Open($sidecar, [IO.FileMode]::Create, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $stream.SetLength($bytes) } finally { $stream.Dispose() }
    try {
        Invoke-OfferProbe 'bad-hash' @(
            'Driver verification failed',
            'Probe rejected the driver. fail',
            'Probe did not start the driver installer'
        ) $absentNetwork
    } finally {
        Remove-Item -LiteralPath $sidecar -Force
    }

    # Exercise the successful acquisition path if a prior build cached the
    # pinned file. The probe has no code that can execute the staged file.
    $cached = Join-Path $repoRoot 'dist\usbip-win2.exe'
    if (Test-Path -LiteralPath $cached -PathType Leaf) {
        $known = '38cad6d4432b52d5bb9409d9ad03b72fdffc4ada4cd3a48fbeca1a2752a8518a'
        if ((Get-FileHash -LiteralPath $cached -Algorithm SHA256).Hash -ne $known) {
            throw 'Cached driver does not match the pin.'
        }
        Copy-Item -LiteralPath $cached -Destination $sidecar
        Invoke-OfferProbe 'verified-file' @(
            'Verified USB/IP 0.9.8.1 before elevation.',
            'Probe verified and locked the staged driver',
            'Probe did not start the driver installer'
        ) @('Getting the USB/IP driver', 'Probe rejected the driver')
    } else {
        Write-Host 'Skipped verified-file probe (no cached driver).'
    }
} finally {
    $actual = (Resolve-Path -LiteralPath $root).Path
    $tempRoot = (Resolve-Path -LiteralPath $env:TEMP).Path
    $leaf = Split-Path -Leaf $actual
    if ($actual -ne $root -or $leaf -notlike 'padrelay-driver-offer-*' -or
        -not $actual.StartsWith($tempRoot, [StringComparison]::OrdinalIgnoreCase) -or
        (Get-Item -LiteralPath $actual).LinkType -or
        (Get-ChildItem -LiteralPath $actual -Recurse -Force -Attributes ReparsePoint | Select-Object -First 1)) {
        throw "Refusing to remove unexpected test folder $actual"
    }
    Remove-Item -LiteralPath $actual -Recurse -Force
}
