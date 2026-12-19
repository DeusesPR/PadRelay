# End-to-end check that Setup can close a running PadRelay 2 before replacing files.
# Runs stand-in PadRelay-Next.exe processes in a temp folder; touches nothing else.
param(
    [string]$Iscc
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$packagingDir = $PSScriptRoot
$repoRoot = (Resolve-Path -LiteralPath (Join-Path $packagingDir '..\..\..')).Path
$helperSource = Join-Path $packagingDir 'CloseRunning.iss'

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
$root = Join-Path $env:TEMP ('padrelay-close-running-' + [guid]::NewGuid().ToString('N'))
# An apostrophe in the install folder must not break the PowerShell command.
$appDir = Join-Path $root "Pad'Relay App"
$otherDir = Join-Path $root 'OtherCopy'
$visibleDir = Join-Path $root 'Visible'
New-Item -ItemType Directory -Path $appDir, $otherDir, $visibleDir | Out-Null
$ping = Join-Path $env:SystemRoot 'System32\PING.EXE'
$stand = @()
$quit = $null
try {
    foreach ($dir in @($appDir, $otherDir)) {
        Copy-Item -LiteralPath $ping -Destination (Join-Path $dir 'PadRelay-Next.exe')
    }
    Copy-Item -LiteralPath $ping -Destination (Join-Path $appDir 'PadRelay-Next-CLI.exe')
    foreach ($exe in @((Join-Path $appDir 'PadRelay-Next.exe'), (Join-Path $appDir 'PadRelay-Next-CLI.exe'), (Join-Path $otherDir 'PadRelay-Next.exe'))) {
        $stand += Start-Process -FilePath $exe -ArgumentList '-n 120 127.0.0.1' -WindowStyle Hidden -PassThru
    }
    # A stand-in relay child: a renamed cmd.exe looping on built-ins only,
    # whose command line ends with --relay like PadRelay's real relay.
    $relayExe = Join-Path $appDir 'relay\PadRelay-Next.exe'
    New-Item -ItemType Directory -Path (Split-Path -Parent $relayExe) | Out-Null
    Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\cmd.exe') -Destination $relayExe
    $stand += Start-Process -FilePath $relayExe -ArgumentList '/d /c for /l %i in (1,0,2) do @rem --relay' -WindowStyle Hidden -PassThru
    # A PadRelay copy with a window on screen (renamed Windows PowerShell).
    $visibleExe = Join-Path $visibleDir 'PadRelay-Next.exe'
    Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') -Destination $visibleExe
    $stand += Start-Process -FilePath $visibleExe -ArgumentList '-NoProfile -WindowStyle Hidden -Command "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object System.Windows.Forms.Form; $f.Text = ''PadRelay probe''; [void]$f.ShowDialog()"' -PassThru
    $deadline = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $deadline) {
        $g = Get-Process -Id $stand[4].Id -ErrorAction SilentlyContinue
        if ($g -and $g.MainWindowHandle -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 200
    }
    Start-Sleep -Milliseconds 300

    Copy-Item -LiteralPath $helperSource -Destination (Join-Path $root 'CloseRunning.iss')
    $script = Join-Path $root 'CloseRunningProbe.iss'
    Set-Content -LiteralPath $script -Encoding ASCII -Value @'
[Setup]
AppId={{5E0A51C2-3C55-4A7B-9C0E-6B1F3D2E4A10}
AppName=PadRelay close running probe
AppVersion=1
PrivilegesRequired=lowest
CreateAppDir=no
Uninstallable=no
CloseApplications=no
OutputDir=.
OutputBaseFilename=CloseRunningProbe
[Code]
#include "CloseRunning.iss"

function YesNo(Value: Boolean): String;
begin
  if Value then Result := 'yes' else Result := 'no';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := 'probe-checked';
  Log('quit signalled=' + YesNo(AskPadRelayToQuit()));
  Log('window app=' + YesNo(PadRelayWindowOpenIn(ExpandConstant('{param:APP}'))));
  Log('window visible=' + YesNo(PadRelayWindowOpenIn(ExpandConstant('{param:VIS}'))));
  ForceClosePadRelayIn(ExpandConstant('{param:APP}'));
  Log('Probe completed safely');
end;
'@
    & $resolvedIscc /Q $script
    if ($LASTEXITCODE) { throw "Could not compile close-running probe (ISCC $LASTEXITCODE)." }
    $probeExe = Join-Path $root 'CloseRunningProbe.exe'

    function Invoke-Probe([string]$Label) {
        $log = Join-Path $root "$Label.log"
        $options = '/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG="{0}" /APP="{1}" /VIS="{2}"' -f $log, $appDir, $visibleDir
        $process = Start-Process -FilePath $probeExe -ArgumentList $options -WorkingDirectory $root -WindowStyle Hidden -PassThru
        if (-not $process.WaitForExit(90000)) {
            try { $process.Kill() } catch { }
            throw "Close-running probe ($Label) timed out."
        }
        $text = @(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue) -join "`n"
        if ($text -notmatch 'Probe completed safely') {
            Write-Host $text
            throw "Close-running probe ($Label) did not finish."
        }
        return $text
    }

    # 1. No editor listening: the quit request reports no, and only this
    #    install folder's processes are closed.
    $text = Invoke-Probe 'force'
    if ($text -notmatch 'quit signalled=no') { throw 'Quit request must report no when no editor listens.' }
    if (-not $stand[0].WaitForExit(5000)) { Write-Host $text; throw 'PadRelay-Next.exe in the install folder was not closed.' }
    if (-not $stand[1].WaitForExit(5000)) { throw 'PadRelay-Next-CLI.exe in the install folder was not closed.' }
    if (-not $stand[3].WaitForExit(5000)) { throw 'A leftover --relay child in the install folder was not closed.' }
    if ($stand[2].HasExited) { throw 'A PadRelay copy outside the install folder was closed.' }
    if ($stand[4].HasExited) { throw 'A PadRelay copy outside the install folder was closed.' }
    if ($text -notmatch 'window app=no') { throw 'Background PadRelay processes must not count as an open window.' }
    if ($text -notmatch 'window visible=yes') { throw 'A PadRelay window on screen must be detected.' }

    # 2. A listening editor receives Setup's quit request.
    $name = 'Local\PadRelay.9D3AF7D3-1AC5-4942-81B8-57FB06A5772C.Quit'
    $created = $false
    $quit = New-Object System.Threading.EventWaitHandle($false, [System.Threading.EventResetMode]::AutoReset, $name, [ref]$created)
    if (-not $created) { throw "A running PadRelay already owns $name. Quit PadRelay and run this test again." }
    $text = Invoke-Probe 'quit'
    if ($text -notmatch 'quit signalled=yes') { throw 'Quit request must report yes when an editor listens.' }
    if (-not $quit.WaitOne(0)) { throw 'The editor quit event was not signalled.' }
    Write-Host 'Close-running probe passed'
} finally {
    if ($quit) { $quit.Dispose() }
    foreach ($p in $stand) { if (-not $p.HasExited) { try { $p.Kill(); $p.WaitForExit(5000) | Out-Null } catch { } } }
    $actual = (Resolve-Path -LiteralPath $root).Path
    $tempRoot = (Resolve-Path -LiteralPath $env:TEMP).Path
    $leaf = Split-Path -Leaf $actual
    if ($actual -ne $root -or $leaf -notlike 'padrelay-close-running-*' -or
        -not $actual.StartsWith($tempRoot, [StringComparison]::OrdinalIgnoreCase) -or
        (Get-Item -LiteralPath $actual).LinkType) {
        throw "Refusing to remove unexpected test folder $actual"
    }
    Remove-Item -LiteralPath $actual -Recurse -Force
}
