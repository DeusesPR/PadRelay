param([string]$Iscc = 'ISCC.exe')

# Exercise only initial settings generation, preservation, and task-list fit.
# Uses fake directories under dist/dev/update-probe with no registry, driver,
# network, real app data, or PadRelay launch.
$ErrorActionPreference = 'Stop'
$output = (New-Item -ItemType Directory -Path (Join-Path $PSScriptRoot '..\dist\dev\update-probe') -Force).FullName
$root = Join-Path $output ('initial-settings-' + [guid]::NewGuid())
$probe = Join-Path $root 'SettingsProbe.exe'

function Invoke-SettingsProbe([string]$Case, [string]$AppDir, [string]$ExtraArgs = '') {
    $log = Join-Path $root "$Case.log"
    $options = '/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR="{0}" /LOG="{1}"' -f $AppDir, $log
    if ($ExtraArgs) { $options += " $ExtraArgs" }
    $process = Start-Process -FilePath $probe -ArgumentList $options -WindowStyle Hidden -PassThru
    if (!$process.WaitForExit(15000)) { throw "$Case timed out" }
    if ($process.ExitCode -ne 0) {
        Get-Content -LiteralPath $log -Tail 25
        throw "$Case exited with $($process.ExitCode)"
    }
    return (Get-Content -LiteralPath $log)
}

function Assert-SettingsJson([string]$Case, [string]$Path, [bool]$Standalone, [bool]$AutoUpdate) {
    if (!(Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "$Case did not create $Path"
    }
    $bytes = [IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -lt 2 -or $bytes[0] -ne 0x7B) {
        throw "$Case wrote unexpected leading byte $($bytes[0]) (possible UTF-8 BOM)"
    }
    $text = [Text.Encoding]::UTF8.GetString($bytes)
    $parsed = $text | ConvertFrom-Json
    $names = @($parsed.PSObject.Properties.Name | Sort-Object)
    if (($names -join ',') -cne 'autoUpdate,controllerType,standalone') {
        throw "$Case wrote unexpected keys: $($names -join ', ')"
    }
    if ($parsed.controllerType -cne 'xbox360' -or
        $parsed.standalone -ne $Standalone -or
        $parsed.autoUpdate -ne $AutoUpdate) {
        throw "$Case wrote wrong values: $text"
    }
}

New-Item -ItemType Directory -Path $root | Out-Null
try {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'CheckFiles.iss') -Destination $root
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'InitialSettings.iss') -Destination $root
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'TaskHelp.iss') -Destination $root
    $script = Join-Path $root 'SettingsProbe.iss'
    # Use the real task descriptions and defaults, without the app payload,
    # registry entries, driver setup or launch commands.
    $setup = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'PadRelay.iss') -Raw -Encoding UTF8
    $tasks = [regex]::Match($setup, '(?ms)^\[Messages\]\r?\n.*?(?=^\[Files\])').Value
    if (!$tasks -or $tasks -notmatch '(?m)^Name: autoupdate;') { throw 'Missing installer choices' }
    $template = @'
[Setup]
AppName=PadRelay settings probe
AppVersion=1
DefaultDirName={tmp}\SettingsProbe
UsePreviousAppDir=no
UsePreviousTasks=no
PrivilegesRequired=lowest
Uninstallable=no
CloseApplications=no
WizardStyle=modern dynamic
OutputDir=.
OutputBaseFilename=SettingsProbe

@TASKS@
[Files]
Source: "{tmp}\padrelay-initial.json"; DestDir: "{app}\data"; DestName: "padrelay.json"; Check: IsFirstConfiguration; Flags: external onlyifdoesntexist

[Code]
var
  StartedInstall, FreshInstall: Boolean;

#include "CheckFiles.iss"
#include "InitialSettings.iss"
#include "TaskHelp.iss"

procedure InitializeWizard();
begin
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
  if ExpandConstant('{param:FORCEFIRST|0}') = '1' then
  begin
    Result := True;
    Exit;
  end;
  DataDir := AddBackslash(WizardDirValue()) + 'data\';
  Result := not IsUpdate() and
    not FileExists(AddBackslash(WizardDirValue()) + 'PadRelay.exe') and
    not HasModeSettings(DataDir);
end;

procedure LogTasksLayout();
var
  List: TNewCheckListBox;
  LastRect: TTaskRect;
begin
  List := WizardForm.TasksList;
  if List.Items.Count = 0 then
  begin
    Log('ProbeLayout: count=0');
    Exit;
  end;
  PositionHelp();
  GetTaskRect(List.Handle, LB_GETITEMRECT, List.Items.Count - 1, LastRect);
  Log(Format('ProbeLayout: count=%d listW=%d listH=%d lastBottom=%d steamHelp=%d powerHelp=%d', [
    List.Items.Count, List.Width, List.ClientHeight, LastRect.Bottom,
    Ord(SteamHelp.Visible), Ord(PowerHelp.Visible)
  ]));
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
  begin
    LogTasksLayout();
    FreshInstall := IsFirstConfiguration();
    StartedInstall := True;
    if FreshInstall then StageInitialSettings();
  end;
end;
'@
    Set-Content -LiteralPath $script -Encoding UTF8 -Value $template.Replace('@TASKS@', $tasks)
    & $Iscc /Q $script
    if ($LASTEXITCODE) { throw 'Could not compile initial settings probe' }

    # Fresh default (Standalone + AutoUpdate on) + layout check
    $dir = Join-Path $root 'fresh-default'
    $log = Invoke-SettingsProbe 'fresh-default' $dir
    Assert-SettingsJson 'fresh-default' (Join-Path $dir 'data\padrelay.json') $true $true
    $layoutLine = ($log | Where-Object { $_ -match 'ProbeLayout:' } | Select-Object -First 1)
    if ($layoutLine -notmatch 'count=9 listW=(\d+) listH=(\d+) lastBottom=(\d+) steamHelp=1 powerHelp=1') {
        throw "Unexpected tasks layout: $layoutLine"
    }
    if ([int]$Matches[3] -gt [int]$Matches[2]) {
        throw "Tasks list overflowed (lastBottom=$($Matches[3]) > listH=$($Matches[2])): $layoutLine"
    }
    Write-Host "fresh-default passed ($layoutLine)"

    foreach ($case in @(
        @{Name='standalone-manual'; Options='/MERGETASKS="!autoupdate"'; Standalone=$true; Auto=$false},
        @{Name='steam-auto'; Options='/MERGETASKS="steaminput"'; Standalone=$false; Auto=$true},
        @{Name='steam-manual'; Options='/TASKS="steaminput"'; Standalone=$false; Auto=$false}
    )) {
        $dir = Join-Path $root $case.Name
        [void](Invoke-SettingsProbe $case.Name $dir $case.Options)
        Assert-SettingsJson $case.Name (Join-Path $dir 'data\padrelay.json') $case.Standalone $case.Auto
        Write-Host "$($case.Name) passed"
    }

    $custom = '{"controllerType":"dualsense","gyroPassthrough":true,"overlay":true,"standalone":false,"autoUpdate":false,"lastUpdateCheck":1700000000}'
    foreach ($case in @(
        @{Name='update-no-prefs'; File='PadRelay.exe'; Options='/UPDATE'},
        @{Name='update-existing-prefs'; File='data\padrelay.json'; Options='/UPDATE'},
        @{Name='repair-existing-exe'; File='PadRelay.exe'; Options='/MERGETASKS="steaminput,!autoupdate"'},
        @{Name='repair-existing-prefs'; File='data\padrelay.json'; Options='/MERGETASKS="steaminput,!autoupdate"'},
        @{Name='existing-consent'; File='data\steam-cef-consent'; Options='/MERGETASKS="!autoupdate"'},
        @{Name='onlyifdoesntexist'; File='data\padrelay.json'; Options='/FORCEFIRST=1'}
    )) {
        $dir = Join-Path $root $case.Name
        New-Item -ItemType Directory -Path (Join-Path $dir 'data') | Out-Null
        $file = Join-Path $dir $case.File
        $prefs = Join-Path $dir 'data\padrelay.json'
        [IO.File]::WriteAllText($file, $custom, [Text.UTF8Encoding]::new($false))
        [void](Invoke-SettingsProbe $case.Name $dir $case.Options)
        if ([IO.File]::ReadAllText($file) -cne $custom -or ($file -ne $prefs -and (Test-Path -LiteralPath $prefs))) {
            throw "$($case.Name) changed existing settings"
        }
        Write-Host "$($case.Name) passed"
    }

    # Reinstall after uninstall with retained standalone-profiles.json
    $dir = Join-Path $root 'reinstall-retained-profiles'
    $data = Join-Path $dir 'data'
    New-Item -ItemType Directory -Path $data | Out-Null
    $profiles = Join-Path $data 'standalone-profiles.json'
    Set-Content -LiteralPath $profiles -Value 'retained-profile' -Encoding ASCII
    [void](Invoke-SettingsProbe 'reinstall-retained-profiles' $dir '/MERGETASKS="!autoupdate"')
    Assert-SettingsJson 'reinstall-retained-profiles' (Join-Path $data 'padrelay.json') $true $false
    if ((Get-Content -LiteralPath $profiles) -cne 'retained-profile') {
        throw 'reinstall-retained-profiles altered standalone-profiles.json'
    }
    Write-Host 'reinstall-retained-profiles passed'
} finally {
    $actual = (Resolve-Path -LiteralPath $root).Path
    if ($actual -ne $root -or (Split-Path $actual) -ne $output -or (Get-Item -LiteralPath $root).LinkType) {
        throw "Unexpected test folder $actual"
    }
    Remove-Item -LiteralPath $actual -Force -Recurse
}
