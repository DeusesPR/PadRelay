// Lets Setup close a running PadRelay 2 before it replaces files.
// Included by PadRelay-Next.iss and exercised by Test-CloseRunning.ps1.

const
  // Matches the editor's single-instance key plus '.Quit' (src/instance/windows.rs).
  PadRelayQuitEvent = 'Local\PadRelay.9D3AF7D3-1AC5-4942-81B8-57FB06A5772C.Quit';
  EventModifyState = 2;

function OpenEventW(Access: Cardinal; Inherit: BOOL; Name: String): THandle;
  external 'OpenEventW@kernel32.dll stdcall';
function SetEvent(Handle: THandle): BOOL;
  external 'SetEvent@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';

// PadRelay 2.0.4 and later (editor, background sign-in session and CLI run)
// stop the relay and exit when Setup signals this event. The editor refuses
// while it holds unsaved changes and shows them instead.
function AskPadRelayToQuit(): Boolean;
var
  Handle: THandle;
begin
  Result := False;
  Handle := OpenEventW(EventModifyState, False, PadRelayQuitEvent);
  if Handle = 0 then
    Exit;
  Result := SetEvent(Handle);
  CloseHandle(Handle);
end;

// Only processes whose path is inside Dir are touched. By default only the
// desktop app is closed: PadRelay-Next.exe with no arguments or only its own
// options (tray, editor, --play sign-in session) and its --relay children.
// Terminal commands (the Steam launch option `launch`, `configure`, `run`, ...)
// can hold an unsaved draft or a running game, so they, every
// PadRelay-Next-CLI.exe, and their relays are closed only with -All, when the
// player chooses to. Win32_Process works from 32-bit and 64-bit Setup alike.
function PadRelayCloseScript(): String;
begin
  Result :=
    'param([string]$Dir, [switch]$CheckWindow, [switch]$CheckTerminal, [switch]$All)' + #13#10 +
    '$ErrorActionPreference = ''SilentlyContinue''' + #13#10 +
    '$d = $Dir.TrimEnd(''\'') + ''\''' + #13#10 +
    '$desktopOptions = ''^--(relay|offline|steam-input|play|edit-profile|review-layout|review-sound|after-update)$''' + #13#10 +
    'function Get-FirstArg([string]$Line) {' + #13#10 +
    '  if ($Line -match ''^\s*("[^"]*"|\S+)\s*("[^"]*"|\S*)'') { return $Matches[2].Trim(''"'') }' + #13#10 +
    '  return $null' + #13#10 +
    '}' + #13#10 +
    '# The desktop app: PadRelay-Next.exe with no arguments or only its own options' + #13#10 +
    '# (tray, editor, --play sign-in session, --relay). Terminal commands such as' + #13#10 +
    '# launch (the Steam launch option), configure or run, every' + #13#10 +
    '# PadRelay-Next-CLI.exe, and relays started by them are left alone unless -All.' + #13#10 +
    'function Test-Desktop($p, $byId) {' + #13#10 +
    '  if ($p.Name -ne ''PadRelay-Next.exe'' -or $null -eq $p.CommandLine) { return $false }' + #13#10 +
    '  $first = Get-FirstArg $p.CommandLine' + #13#10 +
    '  if ($null -eq $first) { return $false }' + #13#10 +
    '  if ($first -eq '''') { return $true }' + #13#10 +
    '  if ($first -notmatch $desktopOptions) { return $false }' + #13#10 +
    '  if ($first -eq ''--relay'') {' + #13#10 +
    '    $parent = $byId[[uint32]$p.ParentProcessId]' + #13#10 +
    '    if ($parent -and -not (Test-Desktop $parent $byId)) { return $false }' + #13#10 +
    '  }' + #13#10 +
    '  return $true' + #13#10 +
    '}' + #13#10 +
    '# Every PadRelay process started from this install folder.' + #13#10 +
    'function Get-Found {' + #13#10 +
    '  @(Get-CimInstance -ErrorAction Stop Win32_Process | Where-Object {' + #13#10 +
    '    ($_.Name -eq ''PadRelay-Next.exe'' -or $_.Name -eq ''PadRelay-Next-CLI.exe'') -and' + #13#10 +
    '    $_.ExecutablePath -and $_.ExecutablePath.StartsWith($d, [StringComparison]::OrdinalIgnoreCase) })' + #13#10 +
    '}' + #13#10 +
    'function Split-Desktop($found) {' + #13#10 +
    '  $byId = @{}' + #13#10 +
    '  foreach ($q in $found) { $byId[[uint32]$q.ProcessId] = $q }' + #13#10 +
    '  $desktop = @(); $terminal = @()' + #13#10 +
    '  foreach ($q in $found) { if (Test-Desktop $q $byId) { $desktop += $q } else { $terminal += $q } }' + #13#10 +
    '  return ,@($desktop, $terminal)' + #13#10 +
    '}' + #13#10 +
    'function Get-Mine {' + #13#10 +
    '  $found = Get-Found' + #13#10 +
    '  if ($All -or $CheckWindow) { return $found }' + #13#10 +
    '  (Split-Desktop $found)[0]' + #13#10 +
    '}' + #13#10 +
    'if ($CheckTerminal) {' + #13#10 +
    '  # Exit 3 when a terminal session (a game started through the Steam launch' + #13#10 +
    '  # option, configure, run or the CLI) is running, 0 when none, 1 on error.' + #13#10 +
    '  $ErrorActionPreference = ''Stop''' + #13#10 +
    '  try {' + #13#10 +
    '    if (@((Split-Desktop (Get-Found))[1]).Count) { exit 3 }' + #13#10 +
    '    exit 0' + #13#10 +
    '  } catch {' + #13#10 +
    '    exit 1' + #13#10 +
    '  }' + #13#10 +
    '}' + #13#10 +
    'if ($CheckWindow) {' + #13#10 +
    '  # Exit 0 only when sure no PadRelay window is on screen; any error exits 1' + #13#10 +
    '  # and Setup then asks instead of closing PadRelay.' + #13#10 +
    '  $ErrorActionPreference = ''Stop''' + #13#10 +
    '  try {' + #13#10 +
    '    $ids = [uint32[]]@(Get-Mine | ForEach-Object { [uint32]$_.ProcessId })' + #13#10 +
    '    if ($ids.Count -eq 0) { exit 0 }' + #13#10 +
    '    Add-Type -TypeDefinition @''' + #13#10 +
    'using System;' + #13#10 +
    'using System.Text;' + #13#10 +
    'using System.Runtime.InteropServices;' + #13#10 +
    'public static class PadRelayWindows {' + #13#10 +
    '  delegate bool EnumProc(IntPtr hwnd, IntPtr data);' + #13#10 +
    '  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr data);' + #13#10 +
    '  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);' + #13#10 +
    '  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr hwnd, uint cmd);' + #13#10 +
    '  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);' + #13#10 +
    '  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder name, int size);' + #13#10 +
    '  // A visible, unowned top-level window other than PadRelay''s short status popups.' + #13#10 +
    '  public static bool AnyOpen(uint[] ids) {' + #13#10 +
    '    bool found = false;' + #13#10 +
    '    EnumWindows(delegate (IntPtr hwnd, IntPtr data) {' + #13#10 +
    '      uint pid;' + #13#10 +
    '      GetWindowThreadProcessId(hwnd, out pid);' + #13#10 +
    '      if (Array.IndexOf(ids, pid) < 0 || !IsWindowVisible(hwnd) || GetWindow(hwnd, 4) != IntPtr.Zero) return true;' + #13#10 +
    '      StringBuilder name = new StringBuilder(256);' + #13#10 +
    '      GetClassNameW(hwnd, name, name.Capacity);' + #13#10 +
    '      if (name.ToString().StartsWith("PadRelayNextPopup_", StringComparison.Ordinal)) return true;' + #13#10 +
    '      found = true;' + #13#10 +
    '      return false;' + #13#10 +
    '    }, IntPtr.Zero);' + #13#10 +
    '    return found;' + #13#10 +
    '  }' + #13#10 +
    '}' + #13#10 +
    '''@' + #13#10 +
    '    if ([PadRelayWindows]::AnyOpen($ids)) { exit 2 }' + #13#10 +
    '    exit 0' + #13#10 +
    '  } catch {' + #13#10 +
    '    exit 1' + #13#10 +
    '  }' + #13#10 +
    '}' + #13#10 +
    '$mine = @(Get-Mine)' + #13#10 +
    '# A process is identified by ID and start time, and re-checked by name and' + #13#10 +
    '# install path before each stop, so a reused process ID is never touched.' + #13#10 +
    'function Get-Key($q) { ''{0}|{1}'' -f $q.ProcessId, $q.CreationDate.Ticks }' + #13#10 +
    '$keys = @($mine | ForEach-Object { Get-Key $_ })' + #13#10 +
    'function Get-Left { @(Get-Found | Where-Object { $keys -contains (Get-Key $_) }) }' + #13#10 +
    '# Close front ends first: each relay child then sees its input end and' + #13#10 +
    '# releases its virtual controllers itself. Stop what is left after 4 s.' + #13#10 +
    '@(Get-Left) | Where-Object { $_.CommandLine -notmatch ''(^|\s)--relay(\s|$)'' } |' + #13#10 +
    '  ForEach-Object { Stop-Process -Id $_.ProcessId -Force }' + #13#10 +
    '$deadline = (Get-Date).AddSeconds(4)' + #13#10 +
    'while (@(Get-Left).Count -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }' + #13#10 +
    '@(Get-Left) | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }' + #13#10 +
    'exit 0';
end;

function RunCloseScript(Dir, Extra: String): Integer;
var
  Script: String;
begin
  Result := -1;
  // {tmp} is Setup's or Uninstall's private folder and is removed on exit.
  Script := ExpandConstant('{tmp}\padrelay-close.ps1');
  if not SaveStringToFile(Script, PadRelayCloseScript(), False) then
  begin
    Log('Could not write ' + Script);
    Exit;
  end;
  // Even for a drive root: a backslash before the quote would escape it.
  if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
      '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File ' + AddQuotes(Script) +
      ' -Dir ' + AddQuotes(RemoveBackslash(Dir)) + Extra, '',
      SW_HIDE, ewWaitUntilTerminated, Result) then
    Log('Could not start PowerShell to check or close PadRelay. Code=' + IntToStr(Result));
end;

// True when a PadRelay from Dir shows a window (so it may hold unsaved edits)
// or when the check itself fails. Status popups do not count.
function PadRelayWindowOpenIn(Dir: String): Boolean;
var
  Code: Integer;
begin
  Code := RunCloseScript(Dir, ' -CheckWindow');
  Result := Code <> 0;
  if Code <> 0 then
    Log('PadRelay window check returned ' + IntToStr(Code) + '; asking before closing.');
end;

// True when a terminal PadRelay session from Dir is running (a game started
// through the Steam launch option, configure, run or the CLI), or when the
// check fails. Setup then neither signals quit nor closes anything by itself.
function TerminalPadRelayRunningIn(Dir: String): Boolean;
var
  Code: Integer;
begin
  Code := RunCloseScript(Dir, ' -CheckTerminal');
  Result := Code <> 0;
  if Code <> 0 then
    Log('PadRelay terminal check returned ' + IntToStr(Code) + '; asking before closing.');
end;

// Closes PadRelay processes from Dir, front ends first so relays end cleanly.
// IncludeCommandLine also closes terminal and PadRelay-Next-CLI.exe sessions.
procedure ForceClosePadRelayIn(Dir: String; IncludeCommandLine: Boolean);
var
  Extra: String;
begin
  Extra := '';
  if IncludeCommandLine then
    Extra := ' -All';
  Log('Closing PadRelay processes in ' + Dir + Extra + ' (exit ' + IntToStr(RunCloseScript(Dir, Extra)) + ').');
end;
