function JsonBool(Value: Boolean): String;
begin
  if Value then Result := 'true' else Result := 'false';
end;

// Stage the two choices before the first launch. The [Files] entry copies
// this only on new installs and never overwrites existing settings.
procedure StageInitialSettings();
var
  Settings: AnsiString;
begin
  Settings := '{"controllerType":"xbox360","standalone":' +
    JsonBool(not WizardIsTaskSelected('steaminput')) +
    ',"autoUpdate":' + JsonBool(WizardIsTaskSelected('autoupdate')) + '}' + #13#10;
  if not SaveStringToFile(ExpandConstant('{tmp}\padrelay-initial.json'), Settings, False) then
    RaiseException('Setup could not save your choices. Check your available disk space and try again.');
end;
