// Lets Setup close a running PadRelay 2 before it replaces files.
// Included by PadRelay-Next.iss and exercised by Test-CloseRunning.ps1.

const
  // Matches the editor's single-instance key plus '.Quit' (src/instance/windows.rs).
  PadRelayQuitEvent = 'Local\PadRelay.9D3AF7D3-1AC5-4942-81B8-57FB06A5772C.Quit';
  EventModifyState = 2;

function OpenEventW(Access: Cardinal; Inherit: Boolean; Name: String): THandle;
  external 'OpenEventW@kernel32.dll stdcall';
function SetEvent(Handle: THandle): Boolean;
  external 'SetEvent@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

// PadRelay 2.0.4 and later stop the relay and exit when Setup signals this
// event, unless the editor holds unsaved changes (then it shows them instead).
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

// Ends only PadRelay processes started from this install folder, including a
// hidden relay or background sign-in session. Other copies are left alone.
// Win32_Process paths work from 32-bit and 64-bit Setup alike.
procedure ForceClosePadRelayIn(Dir: String);
var
  Params: String;
  Code: Integer;
begin
  Dir := AddBackslash(Dir);
  StringChangeEx(Dir, '''', '''''', True);
  Params := '-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "' +
    '$d = ''' + Dir + '''; ' +
    'Get-CimInstance Win32_Process | Where-Object { ' +
    '($_.Name -eq ''PadRelay-Next.exe'' -or $_.Name -eq ''PadRelay-Next-CLI.exe'') -and ' +
    '$_.ExecutablePath -and $_.ExecutablePath.StartsWith($d, [StringComparison]::OrdinalIgnoreCase) } | ' +
    'ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }"';
  if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), Params, '',
      SW_HIDE, ewWaitUntilTerminated, Code) then
    Log('Could not start PowerShell to close PadRelay. Code=' + IntToStr(Code))
  else
    Log('Closed PadRelay processes in ' + Dir + ' (PowerShell exit ' + IntToStr(Code) + ').');
end;
