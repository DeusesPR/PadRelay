// Use the checklist's actual row bounds. Font size and line wrapping can
// change their position, especially when moving Setup between monitors.
const
  LB_GETITEMRECT = $0198;

type
  TTaskRect = record
    Left, Top, Right, Bottom: Integer;
  end;

var
  SteamHelp, PowerHelp: TNewButton;
  OriginalResize: TNotifyEvent;

function GetTaskRect(Wnd: HWND; Msg, Index: Cardinal; var R: TTaskRect): Integer;
  external 'SendMessageW@user32.dll stdcall setuponly';
function MapTaskRect(Source, Dest: HWND; var R: TTaskRect; Count: Cardinal): Integer;
  external 'MapWindowPoints@user32.dll stdcall setuponly';

procedure ShowTaskHelp(Sender: TObject);
var
  Title: String;
begin
  if Sender = SteamHelp then
    Title := 'Steam at sign-in'
  else
    Title := 'USB power saving';
  TaskDialogMsgBox(Title, TNewButton(Sender).Hint, mbInformation, MB_OK, [], IDOK);
end;

function NewHelpButton(Explanation: String): TNewButton;
begin
  Result := TNewButton.Create(WizardForm);
  Result.Parent := WizardForm.TasksList.Parent;
  Result.Visible := False;
  Result.Caption := '?';
  Result.Hint := Explanation;
  Result.ShowHint := True;
  Result.TabStop := True;
  Result.Cursor := crHandPoint;
  Result.OnClick := @ShowTaskHelp;
end;

procedure PlaceHelp(Button: TNewButton; Caption: String);
var
  List: TNewCheckListBox;
  I, Size: Integer;
  R: TTaskRect;
begin
  List := WizardForm.TasksList;
  for I := 0 to List.Items.Count - 1 do
    if List.ItemCaption[I] = Caption then
    begin
      if GetTaskRect(List.Handle, LB_GETITEMRECT, I, R) = -1 then Break;
      if (R.Top < 0) or (R.Bottom > List.ClientHeight) then Break;
      MapTaskRect(List.Handle, List.Parent.Handle, R, 2);
      Size := ScaleY(21);
      Button.SetBounds(List.Left + List.Width + ScaleX(5),
        (R.Top + R.Bottom - Size) div 2, Size, Size);
      Button.Visible := True;
      Exit;
    end;
  Button.Visible := False;
end;

procedure PositionHelp();
var
  Width, Available: Integer;
begin
  // Keep the two buttons just past the longer caption at the current font size.
  Width := WizardForm.CalculateButtonWidth([CustomMessage('SteamTask'),
    CustomMessage('PowerTask')]) + ScaleX(42);
  Available := WizardForm.SelectTasksLabel.Width - ScaleX(28);
  if Width > Available then Width := Available;
  WizardForm.TasksList.Width := Width;
  PlaceHelp(SteamHelp, CustomMessage('SteamTask'));
  PlaceHelp(PowerHelp, CustomMessage('PowerTask'));
end;

procedure ResizeWizard(Sender: TObject);
begin
  if OriginalResize <> nil then OriginalResize(Sender);
  if WizardForm.CurPageID = wpSelectTasks then PositionHelp();
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpSelectTasks then PositionHelp();
end;

procedure InitializeTaskHelp();
begin
  SteamHelp := NewHelpButton(
    'Leave this off for Standalone.' + #13#10 +
    'If Steam already starts with Windows, local debugging lets PadRelay' + #13#10 +
    'open the Steam Input layout editor. This also turns off graphics' + #13#10 +
    'acceleration for Steam web pages and may increase CPU use.');
  PowerHelp := NewHelpButton(
    'Try this if your puck or USB controller disconnects after sitting idle.' + #13#10 +
    'It keeps all USB devices awake on the current power plan, even on' + #13#10 +
    'battery. Leave it off if your controller stays connected.');
  OriginalResize := WizardForm.OnResize;
  WizardForm.OnResize := @ResizeWizard;
end;
