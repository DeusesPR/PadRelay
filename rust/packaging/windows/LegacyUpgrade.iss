// Detection, path validation, and policy helpers for optional PadRelay Legacy removal.
// This file validates only. It does not execute programs or modify the registry.
const
  LegacyUninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{9D3AF7D3-1AC5-4942-81B8-57FB06A5772C}_is1';
  LegacyAppKey = 'Software\PadRelay\Setup';
  LegacyUninstallOptions = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART';

// Silent setup never touches PadRelay Legacy.
function PrepareLegacyAction(Silent, LegacyFound, UserChoseRemove: Boolean): String;
begin
  if Silent then
    Result := 'skip-silent'
  else if not LegacyFound then
    Result := 'absent'
  else if UserChoseRemove then
    Result := 'remove'
  else
    Result := 'keep';
end;

function ExtractQuotedExePath(const Raw: String): String;
var
  S, Rest, LowerS: String;
  ClosePos, ExePos, SpacePos: Integer;
begin
  Result := '';
  S := Trim(Raw);
  if S = '' then
    Exit;
  if S[1] = '"' then
  begin
    Rest := Copy(S, 2, Length(S) - 1);
    ClosePos := Pos('"', Rest);
    if ClosePos <= 1 then
      Exit;
    Result := Copy(Rest, 1, ClosePos - 1);
    Exit;
  end;
  LowerS := Lowercase(S);
  if (Length(LowerS) >= 4) and (Copy(LowerS, Length(LowerS) - 3, 4) = '.exe') then
  begin
    Result := S;
    Exit;
  end;
  ExePos := Pos('.exe ', LowerS);
  if ExePos > 0 then
  begin
    Result := Copy(S, 1, ExePos + 3);
    Exit;
  end;
  SpacePos := Pos(' ', S);
  if SpacePos > 0 then
    Result := Copy(S, 1, SpacePos - 1)
  else
    Result := S;
end;

function IsLegacyUninsName(const Name: String): Boolean;
var
  LowerName: String;
  I: Integer;
begin
  Result := False;
  LowerName := Lowercase(Name);
  if Length(LowerName) <> 12 then
    Exit;
  if Copy(LowerName, 1, 5) <> 'unins' then
    Exit;
  if Copy(LowerName, 9, 4) <> '.exe' then
    Exit;
  for I := 6 to 8 do
  begin
    if (LowerName[I] < '0') or (LowerName[I] > '9') then
      Exit;
  end;
  Result := True;
end;

function ValidateLegacyUninstaller(const InstallDir, UninsPath: String): Boolean;
var
  DriveCh: Char;
  DirFromUnins, CleanInstallDir: String;
begin
  Result := False;
  if UninsPath = '' then
    Exit;
  if (Pos('..', UninsPath) > 0) or (Pos('..', InstallDir) > 0) then
    Exit;
  if Copy(UninsPath, 1, 2) = '\\' then
    Exit;
  if Length(UninsPath) < 15 then
    Exit;
  DriveCh := Lowercase(Copy(UninsPath, 1, 1))[1];
  if (DriveCh < 'a') or (DriveCh > 'z') or (UninsPath[2] <> ':') or (UninsPath[3] <> '\') then
    Exit;
  if not IsLegacyUninsName(ExtractFileName(UninsPath)) then
    Exit;
  DirFromUnins := RemoveBackslashUnlessRoot(ExtractFileDir(UninsPath));
  CleanInstallDir := RemoveBackslashUnlessRoot(Trim(InstallDir));
  if (CleanInstallDir <> '') and (CompareText(CleanInstallDir, DirFromUnins) <> 0) then
    Exit;
  Result := FileExists(UninsPath) and FileExists(AddBackslash(DirFromUnins) + 'PadRelay.exe');
end;

function DetectLegacyInstall(var Version, UninsPath, InstallDir: String): Boolean;
var
  RawUnins: String;
begin
  Version := '';
  UninsPath := '';
  InstallDir := '';
  Result := False;
  if not RegKeyExists(HKCU, LegacyUninstallKey) then
    Exit;
  if not RegQueryStringValue(HKCU, LegacyUninstallKey, 'UninstallString', RawUnins) then
    Exit;
  UninsPath := ExtractQuotedExePath(RawUnins);
  RegQueryStringValue(HKCU, LegacyUninstallKey, 'DisplayVersion', Version);
  RegQueryStringValue(HKCU, LegacyUninstallKey, 'InstallLocation', InstallDir);
  if Trim(InstallDir) = '' then
    InstallDir := ExtractFileDir(UninsPath);
  Result := ValidateLegacyUninstaller(InstallDir, UninsPath);
end;
