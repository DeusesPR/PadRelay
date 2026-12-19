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

// Only PadRelay-Next.exe / PadRelay-Next-CLI.exe whose path is inside Dir are
// touched. Win32_Process paths work from 32-bit and 64-bit Setup alike.
function PadRelayCloseScript(): String;
begin
  Result :=
    'param([string]$Dir, [switch]$CheckWindow)' + #13#10 +
    '$ErrorActionPreference = ''SilentlyContinue''' + #13#10 +
    '$d = $Dir.TrimEnd(''\'') + ''\''' + #13#10 +
    'function Get-Mine {' + #13#10 +
    '  @(Get-CimInstance Win32_Process | Where-Object {' + #13#10 +
    '    ($_.Name -eq ''PadRelay-Next.exe'' -or $_.Name -eq ''PadRelay-Next-CLI.exe'') -and' + #13#10 +
    '    $_.ExecutablePath -and $_.ExecutablePath.StartsWith($d, [StringComparison]::OrdinalIgnoreCase) })' + #13#10 +
    '}' + #13#10 +
    '$mine = Get-Mine' + #13#10 +
    'if ($CheckWindow) {' + #13#10 +
    '  foreach ($p in $mine) {' + #13#10 +
    '    $g = Get-Process -Id $p.ProcessId' + #13#10 +
    '    if ($g -and $g.MainWindowHandle -ne [IntPtr]::Zero) { exit 2 }' + #13#10 +
    '  }' + #13#10 +
    '  exit 0' + #13#10 +
    '}' + #13#10 +
    '# Close front ends first: each relay child then sees its input end and' + #13#10 +
    '# releases its virtual controllers itself. Stop anything left after 4 s.' + #13#10 +
    '$mine | Where-Object { $_.CommandLine -notmatch ''(^|\s)--relay(\s|$)'' } |' + #13#10 +
    '  ForEach-Object { Stop-Process -Id $_.ProcessId -Force }' + #13#10 +
    '$deadline = (Get-Date).AddSeconds(4)' + #13#10 +
    'while ((Get-Mine).Count -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }' + #13#10 +
    'Get-Mine | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }' + #13#10 +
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
  if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
      '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File ' + AddQuotes(Script) +
      ' -Dir ' + AddQuotes(RemoveBackslashUnlessRoot(Dir)) + Extra, '',
      SW_HIDE, ewWaitUntilTerminated, Result) then
    Log('Could not start PowerShell to check or close PadRelay. Code=' + IntToStr(Result));
end;

// True when a PadRelay from Dir shows a window, so it may hold unsaved edits.
function PadRelayWindowOpenIn(Dir: String): Boolean;
begin
  Result := RunCloseScript(Dir, ' -CheckWindow') = 2;
end;

// Closes PadRelay processes from Dir, front ends first so relays end cleanly.
procedure ForceClosePadRelayIn(Dir: String);
begin
  Log('Closing PadRelay processes in ' + Dir + ' (exit ' + IntToStr(RunCloseScript(Dir, '')) + ').');
end;
