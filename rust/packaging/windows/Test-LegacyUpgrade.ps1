# Offline checks for PadRelay Legacy upgrade detection and path validation.
# Compiles a probe that never modifies the registry or executes any uninstaller.
param(
    [string]$Iscc
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$packagingDir = $PSScriptRoot
$repoRoot = (Resolve-Path -LiteralPath (Join-Path $packagingDir '..\..\..')).Path
$helperSource = Join-Path $packagingDir 'LegacyUpgrade.iss'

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
$helperText = Get-Content -LiteralPath $helperSource -Raw
if ($helperText -match 'ShellExec\s*\(|\bExec\s*\(|\brunas\b|RegWrite|RegDelete') {
    throw 'LegacyUpgrade.iss must not execute processes or modify the registry.'
}

$root = Join-Path $env:TEMP ('padrelay-legacy-upgrade-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root | Out-Null
$validDir = Join-Path $root 'PadRelay'
$missingPadDir = Join-Path $root 'NoPadRelay'
$missingUninsDir = Join-Path $root 'NoUnins'
$wrongNameDir = Join-Path $root 'WrongName'
New-Item -ItemType Directory -Path $validDir, $missingPadDir, $missingUninsDir, $wrongNameDir | Out-Null
Set-Content -LiteralPath (Join-Path $validDir 'unins000.exe') -Value 'stub' -Encoding ASCII
Set-Content -LiteralPath (Join-Path $validDir 'PadRelay.exe') -Value 'stub' -Encoding ASCII
Set-Content -LiteralPath (Join-Path $missingPadDir 'unins000.exe') -Value 'stub' -Encoding ASCII
Set-Content -LiteralPath (Join-Path $missingUninsDir 'PadRelay.exe') -Value 'stub' -Encoding ASCII
Set-Content -LiteralPath (Join-Path $wrongNameDir 'cmd.exe') -Value 'stub' -Encoding ASCII
Set-Content -LiteralPath (Join-Path $wrongNameDir 'unins_bad.exe') -Value 'stub' -Encoding ASCII
Set-Content -LiteralPath (Join-Path $wrongNameDir 'unins00.exe') -Value 'stub' -Encoding ASCII
Set-Content -LiteralPath (Join-Path $wrongNameDir 'PadRelay.exe') -Value 'stub' -Encoding ASCII

$probeExe = Join-Path $root 'LegacyUpgradeProbe.exe'

try {
    Copy-Item -LiteralPath $helperSource -Destination (Join-Path $root 'LegacyUpgrade.iss')
    $script = Join-Path $root 'LegacyUpgradeProbe.iss'
    $probeSource = @'
[Setup]
AppId={{8D4F2E1A-5B6C-4D7E-9A01-2C3D4E5F6A7B}
AppName=PadRelay legacy upgrade probe
AppVersion=1
PrivilegesRequired=lowest
CreateAppDir=no
Uninstallable=no
CloseApplications=no
OutputDir=.
OutputBaseFilename=LegacyUpgradeProbe
[Code]
#include "LegacyUpgrade.iss"

function YesNo(Value: Boolean): String;
begin
  if Value then Result := 'yes' else Result := 'no';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Base, ValidDir, ValidUnins, MissingPadUnins, MissingUnins, WrongDir: String;
begin
  Result := 'probe-checked';
  Base := ExpandConstant('{param:BASE}');
  ValidDir := Base + '\PadRelay';
  ValidUnins := ValidDir + '\unins000.exe';
  MissingPadUnins := Base + '\NoPadRelay\unins000.exe';
  MissingUnins := Base + '\NoUnins\unins000.exe';
  WrongDir := Base + '\WrongName';

  Log('policy silent=' + PrepareLegacyAction(True, True, True));
  Log('policy absent=' + PrepareLegacyAction(False, False, True));
  Log('policy remove=' + PrepareLegacyAction(False, True, True));
  Log('policy keep=' + PrepareLegacyAction(False, True, False));

  Log('extract quoted=' + ExtractQuotedExePath('"C:\Program Files\PadRelay\unins000.exe"'));
  Log('extract quoted-args=' + ExtractQuotedExePath('"C:\Program Files\PadRelay\unins000.exe" /SILENT'));
  Log('extract spaces-exe=' + ExtractQuotedExePath('C:\Program Files\PadRelay\unins000.exe'));
  Log('extract spaces-args=' + ExtractQuotedExePath('C:\Program Files\PadRelay\unins000.exe /VERYSILENT'));
  Log('extract unterminated=[' + ExtractQuotedExePath('"C:\PadRelay\unins000.exe') + ']');

  Log('validate ok-match=' + YesNo(ValidateLegacyUninstaller(ValidDir, ValidUnins)));
  Log('validate ok-empty-dir=' + YesNo(ValidateLegacyUninstaller('', ValidUnins)));
  Log('validate bad-missing-pad=' + YesNo(ValidateLegacyUninstaller(Base + '\NoPadRelay', MissingPadUnins)));
  Log('validate bad-missing-unins=' + YesNo(ValidateLegacyUninstaller(Base + '\NoUnins', MissingUnins)));
  Log('validate bad-mismatch-dir=' + YesNo(ValidateLegacyUninstaller(Base + '\Other', ValidUnins)));
  Log('validate bad-cmd=' + YesNo(ValidateLegacyUninstaller(WrongDir, WrongDir + '\cmd.exe')));
  Log('validate bad-unins-bad=' + YesNo(ValidateLegacyUninstaller(WrongDir, WrongDir + '\unins_bad.exe')));
  Log('validate bad-unins-2digit=' + YesNo(ValidateLegacyUninstaller(WrongDir, WrongDir + '\unins00.exe')));
  Log('validate bad-dotdot=' + YesNo(ValidateLegacyUninstaller(ValidDir, ValidDir + '\..\PadRelay\unins000.exe')));
  Log('validate bad-relative=' + YesNo(ValidateLegacyUninstaller('PadRelay', 'PadRelay\unins000.exe')));
  Log('validate bad-unc=' + YesNo(ValidateLegacyUninstaller('\\server\share\PadRelay', '\\server\share\PadRelay\unins000.exe')));
  Log('Probe completed safely');
end;
'@
    if ($probeSource -match 'ShellExec\s*\(|\bExec\s*\(|RegWrite|RegDelete') {
        throw 'Probe script must not execute processes or modify the registry.'
    }
    Set-Content -LiteralPath $script -Encoding ASCII -Value $probeSource
    & $resolvedIscc /Q $script
    if ($LASTEXITCODE) { throw "Could not compile legacy upgrade probe (ISCC $LASTEXITCODE)." }
    if (-not (Test-Path -LiteralPath $probeExe)) { throw "Probe was not created: $probeExe" }

    $log = Join-Path $root 'probe.log'
    $options = '/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG="{0}" /BASE="{1}"' -f $log, $root
    $process = Start-Process -FilePath $probeExe -ArgumentList $options -WorkingDirectory $root -WindowStyle Hidden -PassThru
    if (-not $process.WaitForExit(90000)) {
        try { $process.Kill() } catch { }
        throw 'Legacy upgrade probe timed out.'
    }
    $messages = @(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue)
    $text = $messages -join "`n"
    $expected = @(
        'policy silent=skip-silent',
        'policy absent=absent',
        'policy remove=remove',
        'policy keep=keep',
        'extract quoted=C:\Program Files\PadRelay\unins000.exe',
        'extract quoted-args=C:\Program Files\PadRelay\unins000.exe',
        'extract spaces-exe=C:\Program Files\PadRelay\unins000.exe',
        'extract spaces-args=C:\Program Files\PadRelay\unins000.exe',
        'extract unterminated=[]',
        'validate ok-match=yes',
        'validate ok-empty-dir=yes',
        'validate bad-missing-pad=no',
        'validate bad-missing-unins=no',
        'validate bad-mismatch-dir=no',
        'validate bad-cmd=no',
        'validate bad-unins-bad=no',
        'validate bad-unins-2digit=no',
        'validate bad-dotdot=no',
        'validate bad-relative=no',
        'validate bad-unc=no',
        'Probe completed safely'
    )
    $missing = @($expected | Where-Object { $text -notmatch [regex]::Escape($_) })
    if ($process.ExitCode -eq 0 -or $process.ExitCode -eq 1 -or $missing.Count) {
        $messages | Select-Object -Last 40 | ForEach-Object { Write-Host $_ }
        throw "Legacy upgrade probe exited $($process.ExitCode). Missing: $($missing -join ', ')."
    }
    Write-Host 'Legacy upgrade probe passed'
} finally {
    $actual = (Resolve-Path -LiteralPath $root).Path
    $tempRoot = (Resolve-Path -LiteralPath $env:TEMP).Path
    $leaf = Split-Path -Leaf $actual
    if ($actual -ne $root -or $leaf -notlike 'padrelay-legacy-upgrade-*' -or
        -not $actual.StartsWith($tempRoot, [StringComparison]::OrdinalIgnoreCase) -or
        (Get-Item -LiteralPath $actual).LinkType -or
        (Get-ChildItem -LiteralPath $actual -Recurse -Force -Attributes ReparsePoint | Select-Object -First 1)) {
        throw "Refusing to remove unexpected test folder $actual"
    }
    Remove-Item -LiteralPath $actual -Recurse -Force
}
