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
$popupDir = Join-Path $root 'PopupOnly'
New-Item -ItemType Directory -Path $appDir, $otherDir, $visibleDir, $popupDir | Out-Null
$stand = @()
$quit = $null
try {
    # One stand-in program that sleeps, whatever its arguments. With no
    # arguments (desktop app) or `run` (terminal play) it also starts its own
    # `--relay` child, like PadRelay does.
    $standExe = Join-Path $root 'stand-in.exe'
    Add-Type -OutputType WindowsApplication -OutputAssembly $standExe -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Threading;
static class StandIn {
  static void Main(string[] args) {
    if (args.Length == 0 || args[0] == "run")
      Process.Start(Process.GetCurrentProcess().MainModule.FileName, "--relay");
    Thread.Sleep(120000);
  }
}
'@
    function Start-StandIn([string]$Path, [string]$Arguments) {
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $Path) | Out-Null
        Copy-Item -LiteralPath $standExe -Destination $Path -Force
        if ($Arguments) { Start-Process -WindowStyle Hidden -FilePath $Path -ArgumentList $Arguments -PassThru }
        else { Start-Process -WindowStyle Hidden -FilePath $Path -PassThru }
    }
    $stand += Start-StandIn (Join-Path $appDir 'PadRelay-Next.exe') ''                       # 0 desktop app
    $stand += Start-StandIn (Join-Path $appDir 'PadRelay-Next-CLI.exe') 'run'                # 1 CLI session
    $stand += Start-StandIn (Join-Path $otherDir 'PadRelay-Next.exe') ''                     # 2 other folder
    # 3: a relay with no PadRelay parent, alone in its own folder. It must count
    #    as desktop (not a terminal session). Keeping it out of the install
    #    folder leaves exactly one relay there, the case the 4 s grace covers.
    $orphanDir = Join-Path $root 'Orphan'
    $stand += Start-StandIn (Join-Path $orphanDir 'PadRelay-Next.exe') '--relay'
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
    # A tray-only PadRelay showing just a status popup (same window class prefix
    # as PadRelay's popups). It must not count as an open editor window.
    $popupScript = Join-Path $root 'popup.ps1'
    Set-Content -LiteralPath $popupScript -Encoding ASCII -Value @'
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class ProbePopup {
  public delegate IntPtr WndProc(IntPtr h, uint m, IntPtr w, IntPtr l);
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  public struct WNDCLASS { public uint style; public WndProc proc; public int cls; public int wnd; public IntPtr inst; public IntPtr icon; public IntPtr cursor; public IntPtr bg; public string menu; public string name; }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern ushort RegisterClassW(ref WNDCLASS c);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr CreateWindowExW(uint ex, string cls, string title, uint style, int x, int y, int w, int h, IntPtr parent, IntPtr menu, IntPtr inst, IntPtr p);
  [DllImport("user32.dll")] static extern IntPtr DefWindowProcW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr GetModuleHandleW(string name);
  static WndProc keep = DefWindowProcW;
  public static IntPtr Show() {
    WNDCLASS c = new WNDCLASS();
    c.proc = keep; c.inst = GetModuleHandleW(null); c.name = "PadRelayNextPopup_1_1";
    RegisterClassW(ref c);
    return CreateWindowExW(0x08000088, c.name, "PadRelay", 0x90000000, 0, 0, 40, 40, IntPtr.Zero, IntPtr.Zero, c.inst, IntPtr.Zero);
  }
}
"@
if ([ProbePopup]::Show() -eq [IntPtr]::Zero) { exit 3 }
Start-Sleep -Seconds 120
'@
    $popupExe = Join-Path $popupDir 'PadRelay-Next.exe'
    Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') -Destination $popupExe
    $stand += Start-Process -FilePath $popupExe -ArgumentList ('-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File "{0}"' -f $popupScript) -PassThru
    Start-Sleep -Seconds 4
    if ($stand[5].HasExited) { throw "Popup stand-in did not start (exit $($stand[5].ExitCode))." }
    # .NET picks the visible popup as MainWindowHandle; that was the old false positive.
    if ((Get-Process -Id $stand[5].Id).MainWindowHandle -eq [IntPtr]::Zero) { throw 'Popup stand-in window is not visible.' }
    $stand += Start-StandIn (Join-Path $appDir 'play\PadRelay-Next.exe') '--play'            # 6 sign-in session
    $stand += Start-StandIn (Join-Path $appDir 'launch\PadRelay-Next.exe') 'launch -- "C:\Games\Some Game\game.exe" -windowed'  # 7 Steam launch option
    $stand += Start-StandIn (Join-Path $appDir 'conf\PadRelay-Next.exe') 'configure'         # 8 unsaved draft
    $stand += Start-StandIn (Join-Path $appDir 'term\PadRelay-Next.exe') 'run'               # 9 terminal play
    Start-Sleep -Seconds 2
    function Get-Child([int]$ParentId) {
        $c = Get-CimInstance Win32_Process -Filter "ParentProcessId=$ParentId" | Select-Object -First 1
        if (-not $c) { throw "Stand-in $ParentId did not start its relay child." }
        $g = Get-Process -Id $c.ProcessId
        $null = $g.Handle  # keep a handle so ExitTime can be read later
        $g
    }
    $cliRelay = Get-Child $stand[1].Id
    $termRelay = Get-Child $stand[9].Id
    $desktopRelay = Get-Child $stand[0].Id
    $otherRelay = Get-Child $stand[2].Id
    $stand += $cliRelay, $termRelay, $desktopRelay, $otherRelay                               # 10, 11, 12, 13
    $stand += Start-StandIn (Join-Path $appDir 'reopen\PadRelay-Next.exe') '--after-update'  # 14 reopened by Setup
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
  Log('terminal app=' + YesNo(TerminalPadRelayRunningIn(ExpandConstant('{param:APP}'))));
  Log('terminal other=' + YesNo(TerminalPadRelayRunningIn(ExpandConstant('{param:OTHER}'))));
  Log('terminal orphan=' + YesNo(TerminalPadRelayRunningIn(ExpandConstant('{param:ORPHAN}'))));
  Log('quit signalled=' + YesNo(AskPadRelayToQuit()));
  Log('window app=' + YesNo(PadRelayWindowOpenIn(ExpandConstant('{param:APP}'))));
  Log('window visible=' + YesNo(PadRelayWindowOpenIn(ExpandConstant('{param:VIS}'))));
  Log('window popup=' + YesNo(PadRelayWindowOpenIn(ExpandConstant('{param:POP}'))));
  Log('window missing=' + YesNo(PadRelayWindowOpenIn(ExpandConstant('{param:POP}') + '\NoSuchFolder')));
  ForceClosePadRelayIn(ExpandConstant('{param:APP}'), ExpandConstant('{param:ALL|0}') = '1');
  Log('Probe completed safely');
end;
'@
    & $resolvedIscc /Q $script
    if ($LASTEXITCODE) { throw "Could not compile close-running probe (ISCC $LASTEXITCODE)." }
    $probeExe = Join-Path $root 'CloseRunningProbe.exe'

    function Invoke-Probe([string]$Label, [string]$All = '0') {
        $log = Join-Path $root "$Label.log"
        $options = '/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG="{0}" /APP="{1}" /VIS="{2}" /POP="{3}" /ALL={4} /OTHER="{5}" /ORPHAN="{6}"' -f $log, $appDir, $visibleDir, $popupDir, $All, $otherDir, $orphanDir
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
    if ($text -notmatch 'terminal app=yes') { throw 'Terminal sessions in the install folder must be detected.' }
    if ($text -notmatch 'terminal other=no') { throw 'A desktop app and its relay must not count as a terminal session.' }
    if ($text -notmatch 'terminal orphan=no') { throw 'A relay without a PadRelay parent must count as the desktop app.' }
    foreach ($i in 0, 6, 12, 14) {
        if (-not $stand[$i].WaitForExit(6000)) { Write-Host $text; throw "Desktop stand-in $i in the install folder was not closed." }
    }
    Start-Sleep -Milliseconds 500
    $names = @{ 1 = 'CLI session'; 2 = 'other-folder copy'; 3 = 'other-folder relay without parent'; 4 = 'visible-window copy'; 5 = 'popup copy';
                7 = 'Steam launch option (launch --)'; 8 = 'configure draft'; 9 = 'terminal run';
                10 = 'CLI relay'; 11 = 'relay of a terminal run'; 12 = 'desktop relay'; 13 = 'other-folder relay' }
    foreach ($i in $names.Keys) {
        if ($i -eq 12) { continue }
        if ($stand[$i].HasExited) { throw "Automatic close must leave the $($names[$i]) running." }
    }
    # One relay left after its front end closed: Setup must give it the full
    # 4 s to release its virtual controllers before stopping it.
    $grace = ($stand[12].ExitTime - $stand[0].ExitTime).TotalSeconds
    if ($grace -lt 3.5) { throw "The relay was stopped $grace s after its front end; it must get about 4 s." }
    if ($text -notmatch 'window app=no') { throw 'Background PadRelay processes must not count as an open window.' }
    if ($text -notmatch 'window visible=yes') { throw 'A PadRelay window on screen must be detected.' }
    if ($text -notmatch 'window popup=no') { throw 'A status popup alone must not count as an open window.' }
    if ($text -notmatch 'window missing=no') { throw 'A folder with no PadRelay running must not count as an open window.' }

    # 1b. The player's explicit choice closes every PadRelay in the folder.
    $text = Invoke-Probe 'all' '1'
    foreach ($i in 1, 7, 8, 9, 10, 11) {
        if (-not $stand[$i].WaitForExit(6000)) { throw "The $($names[$i]) was not closed on explicit request." }
    }
    if ($stand[2].HasExited -or $stand[3].HasExited -or $stand[4].HasExited -or $stand[5].HasExited -or $stand[13].HasExited) { throw 'A PadRelay copy outside the install folder was closed.' }

    # 2. A listening editor receives Setup's quit request.
    $name = 'Local\PadRelay.9D3AF7D3-1AC5-4942-81B8-57FB06A5772C.Quit'
    $created = $false
    $quit = New-Object System.Threading.EventWaitHandle($false, [System.Threading.EventResetMode]::AutoReset, $name, [ref]$created)
    if (-not $created) { throw "A running PadRelay already owns $name. Quit PadRelay and run this test again." }
    $text = Invoke-Probe 'quit'
    if ($text -notmatch 'terminal app=no') { throw 'No terminal session may be reported after every PadRelay closed.' }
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
        (Get-Item -LiteralPath $actual).LinkType -or
        (Get-ChildItem -LiteralPath $actual -Recurse -Force -Attributes ReparsePoint | Select-Object -First 1)) {
        throw "Refusing to remove unexpected test folder $actual"
    }
    Remove-Item -LiteralPath $actual -Recurse -Force
}
