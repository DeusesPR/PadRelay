// Uninstall keeps saved games, layouts and sounds. They are personal data,
// not an indication that a controller mode was chosen for this installation.
function HasModeSettings(const Dir: String): Boolean;
begin
  Result := FileExists(AddBackslash(Dir) + 'padrelay.json') or
    FileExists(AddBackslash(Dir) + 'steam-cef-consent');
end;

function IsUpdate(): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/UPDATE') = 0 then
    begin
      Result := True;
      Exit;
    end;
end;

#ifndef AppInstanceName
  #define AppInstanceName "Local\PadRelay.9D3AF7D3-1AC5-4942-81B8-57FB06A5772C"
#endif

function OpenQuitEvent(Access: Cardinal; Inherit: Boolean; Name: String): THandle;
  external 'OpenEventW@kernel32.dll stdcall';
function SignalQuitEvent(Event: THandle): Boolean;
  external 'SetEvent@kernel32.dll stdcall';
function CloseQuitEvent(Event: THandle): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

// The tray handles this exactly like Quit, including any unsaved edits.
// Never terminate a process, send global window messages or start the app.
function RequestPadRelayQuit(): Boolean;
var
  Event: THandle;
begin
  Result := False;
  Event := OpenQuitEvent(2, False, '{#AppInstanceName}.QuitForSetup');
  if Event = 0 then
    Exit;
  try
    Result := SignalQuitEvent(Event);
  finally
    CloseQuitEvent(Event);
  end;
end;

function CanReplaceFile(const Name: String; var Reason: String): Boolean;
var
  Path: String;
  Stream: TFileStream;
begin
  Path := ExpandConstant('{app}\') + Name;
  Result := True;
  if not FileExists(Path) then
    Exit;
  try
    // Open an existing file without creating, truncating or writing to it.
    Stream := TFileStream.Create(Path, fmOpenWrite or fmShareDenyNone);
    Stream.Free();
  except
    Reason := GetExceptionMessage();
    Result := False;
  end;
end;

function CheckInstallFiles(WaitForExit: Boolean): String;
var
  Busy, Reason: String;
  Remaining: Integer;
begin
  Result := '';
  Remaining := 0;
  // The in-app updater launches Setup just before it quits. Allow up to
  // five seconds for cleanup, with no fixed delay when the files are free.
  if WaitForExit then
    Remaining := 50;
  while True do
  begin
    if not CanReplaceFile('PadRelay.exe', Reason) then
      Busy := 'PadRelay.exe'
    else if not CanReplaceFile('SDL3.dll', Reason) then
      Busy := 'SDL3.dll'
    else
      Exit;
    if Remaining = 0 then
      Break;
    if Remaining = 50 then
      Log('Waiting for PadRelay to finish closing.');
    Sleep(100);
    Remaining := Remaining - 1;
  end;
  Log('Cannot replace ' + Busy + '. ' + Reason);
  if CheckForMutexes('{#AppInstanceName}') then
    Result := 'PadRelay is still open. Check for a save prompt, then choose Quit from the PadRelay menu near the clock.' + #13#10#13#10 +
      'If the icon is hidden, click the arrow next to the clock. You can also open PadRelay from Start to review your edits.'
  else
    Result := 'Windows could not open ' + Busy + ' for writing. ' +
      'Check that the file is writable and no other app is using it.' + #13#10#13#10 + Reason;
end;

function RetryFileCheck(Problem: String): Boolean;
begin
  Result := True;
  while Problem <> '' do
  begin
    if SuppressibleMsgBox(Problem + #13#10#13#10 + 'Then choose Retry to continue.',
        mbInformation, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then
    begin
      Result := False;
      Exit;
    end;
    Problem := CheckInstallFiles(False);
  end;
end;

function CloseForSetup(): Boolean;
var
  Problem: String;
begin
  Problem := CheckInstallFiles(False);
  if (Problem <> '') and CheckForMutexes('{#AppInstanceName}') then
  begin
    Result := False;
    if SuppressibleTaskDialogMsgBox('Close PadRelay to continue?',
        'Game input will stop. PadRelay will ask you to save any unsaved changes.',
        mbInformation, MB_OKCANCEL, ['Close PadRelay'], 0, IDCANCEL) <> IDOK then
      Exit;
    Problem := CheckInstallFiles(RequestPadRelayQuit());
  end;
  Result := RetryFileCheck(Problem);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (CurPageID = wpReady) and not WizardSilent then
    Result := CloseForSetup();
end;
