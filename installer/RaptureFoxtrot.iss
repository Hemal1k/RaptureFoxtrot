; Rapture Foxtrot installer (Inno Setup 6), modelled on the HeMi apps' installers. Built by release.ps1:
;   ISCC /DAppVersion=0.2.0 /DSourceDir=<folder with the three exes> /DOutputDir=<folder> installer\RaptureFoxtrot.iss
; For the current user (default, no administrator) or for all users (asks for administrator); the folder can be
; chosen. For the current user the program goes to %LocalAppData%\Rapture Foxtrot, where the app also keeps its
; data in subfolders (config, profiles); for all users the program goes to Program Files and each user's
; data stays in their own %LocalAppData%\Rapture Foxtrot. Before files are replaced, the running app and service
; are stopped; the program files of an older version in another folder are removed, and so is the WebView data of
; the 1.x window (2.0 is a native window). Uninstall: its first page asks
; whether to remove the profiles and settings too (to the Recycle Bin).

#ifndef AppVersion
  #define AppVersion "0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\target\release"
#endif
#ifndef OutputDir
  #define OutputDir "..\releases"
#endif

[Setup]
AppId=RaptureFoxtrot
AppName=Rapture Foxtrot
AppVersion={#AppVersion}
AppVerName=Rapture Foxtrot {#AppVersion}
AppPublisher=Richard Hemala
AppCopyright=© 2026 Richard Hemala
VersionInfoVersion={#AppVersion}.0.0
VersionInfoCompany=Richard Hemala
VersionInfoDescription=Rapture Foxtrot Setup
DefaultDirName={code:DefaultDir}
; an older version's folder (%LocalAppData%\Programs\...) is not offered again; its program files are removed
UsePreviousAppDir=no
DisableDirPage=no
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
; the wizard's first page asks: for me only (no administrator) or for all users (Program Files, administrator); the
; latter starts Setup again elevated with /ALLUSERS. Inno's own small mode dialog is not used (it looked different
; and was skipped on upgrades).
PrivilegesRequiredOverridesAllowed=commandline
UsePreviousPrivileges=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir={#OutputDir}
OutputBaseFilename=RaptureFoxtrot-Setup
SetupIconFile=..\assets\rapture.ico
UninstallDisplayIcon={app}\foxtrot-gui.exe
UninstallDisplayName=Rapture Foxtrot
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern dynamic windows11
WizardSizePercent=120
CloseApplications=force
RestartApplications=no
ShowLanguageDialog=auto

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "cs"; MessagesFile: "compiler:Languages\Czech.isl"

[CustomMessages]
en.LaunchAfter=Start Rapture Foxtrot
en.AutoStart=Start after the computer starts
en.AppLanguage=Language of the app:
en.ModeTitle=Installation for
en.ModeDesc=Who will use Rapture Foxtrot on this computer?
en.ModeSub=Each user keeps their own profiles and settings in either case.
en.ModeMe=Only for me (recommended, no administrator needed)
en.ModeAll=For all users of this computer (needs administrator)
en.ModeNoAdmin=Setup could not be started as administrator. Choose "Only for me" or try again.
en.UninstallTitle=Uninstall Rapture Foxtrot
en.UninstallText=Rapture Foxtrot will be removed from this computer. The keyboard keeps its current lighting and keys.
en.DeleteSettings=Also delete my profiles and settings
en.DeleteSettingsHint=They go to the Recycle Bin. Keep them to use them again when you install the app later.
en.UninstallButton=Uninstall
cs.LaunchAfter=Spustit Rapture Foxtrot
cs.AutoStart=Spustit po spuštění počítače
cs.AppLanguage=Jazyk aplikace:
cs.ModeTitle=Instalace pro
cs.ModeDesc=Kdo bude Rapture Foxtrot na tomto počítači používat?
cs.ModeSub=Každý uživatel má v obou případech své vlastní profily a nastavení.
cs.ModeMe=Jen pro mě (doporučeno, bez oprávnění správce)
cs.ModeAll=Pro všechny uživatele počítače (vyžaduje oprávnění správce)
cs.ModeNoAdmin=Instalaci se nepodařilo spustit jako správce. Zvolte „Jen pro mě“ nebo to zkuste znovu.
cs.UninstallTitle=Odinstalovat Rapture Foxtrot
cs.UninstallText=Rapture Foxtrot bude odebrán z tohoto počítače. Klávesnice si ponechá současné podsvícení a klávesy.
cs.DeleteSettings=Smazat i moje profily a nastavení
cs.DeleteSettingsHint=Přesunou se do Koše. Když je ponecháte, použijí se znovu při pozdější instalaci.
cs.UninstallButton=Odinstalovat

[Files]
Source: "{#SourceDir}\foxtrot-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\foxtrotd.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\foxtrot.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\assets\ThirdPartyNotices.txt"; DestDir: "{app}"; Flags: ignoreversion

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "{cm:AutoStart}"
; the app's UI language (written to settings.toml); preselected: the current setting, else the installer's language
Name: "langcs"; Description: "Čeština"; GroupDescription: "{cm:AppLanguage}"; Flags: exclusive
Name: "langen"; Description: "English"; GroupDescription: "{cm:AppLanguage}"; Flags: exclusive unchecked

[Icons]
Name: "{autoprograms}\Rapture Foxtrot"; Filename: "{app}\foxtrot-gui.exe"
Name: "{autodesktop}\Rapture Foxtrot"; Filename: "{app}\foxtrot-gui.exe"; Tasks: desktopicon

[Registry]
; the start at login is a Startup shortcut made by foxtrotd.exe itself ([Run] below, [UninstallDelete]); nothing is
; written to the registry. These lines only remove the Run values of older versions with the app (HKLM: 2.0 all users)
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Rapture Foxtrot"; Flags: uninsdeletevalue dontcreatekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Rapture Foxtrot"; Flags: uninsdeletevalue dontcreatekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"; ValueType: none; ValueName: "Rapture Foxtrot"; Flags: uninsdeletevalue dontcreatekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder"; ValueType: none; ValueName: "Rapture Foxtrot.lnk"; Flags: uninsdeletevalue dontcreatekey

[Run]
; the installed program makes (or removes) its Startup shortcut for the user who installs, as HeMiDock does: the setup
; process itself writes no start at login. A silent installation leaves it as it is.
Filename: "{app}\foxtrotd.exe"; Parameters: "--autostart on"; Flags: runasoriginaluser runhidden waituntilterminated; Tasks: autostart; Check: not WizardSilent
Filename: "{app}\foxtrotd.exe"; Parameters: "--autostart off"; Flags: runasoriginaluser runhidden waituntilterminated; Tasks: not autostart; Check: not WizardSilent
Filename: "{app}\foxtrot-gui.exe"; Description: "{cm:LaunchAfter}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; the start at login of the user who uninstalls (crates/daemon/src/autostart.rs)
Type: files; Name: "{userstartup}\Rapture Foxtrot.lnk"

[UninstallRun]
; the service lights the keyboard again before it ends (Shutdown), then anything left is ended
Filename: "{app}\foxtrot.exe"; Parameters: "stop"; Flags: runhidden waituntilterminated; RunOnceId: "FoxtrotStop"
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM foxtrot-gui.exe /IM foxtrotd.exe"; Flags: runhidden waituntilterminated; RunOnceId: "FoxtrotKill"

[Code]
const
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\RaptureFoxtrot_is1';
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

var
  OldDir: String; { program folder of an installed older version, '' if none }
  ModePage: TInputOptionWizardPage;
  Relaunched: Boolean; { an elevated copy took over; this one closes quietly }

procedure InitializeWizard;
begin
  ModePage := CreateInputOptionPage(wpWelcome, CustomMessage('ModeTitle'), CustomMessage('ModeDesc'),
    CustomMessage('ModeSub'), True, False);
  ModePage.Add(CustomMessage('ModeMe'));
  ModePage.Add(CustomMessage('ModeAll'));
  { preselected: where it is installed now }
  if RegKeyExists(HKLM, UninstallKey) then
    ModePage.SelectedValueIndex := 1
  else
    ModePage.SelectedValueIndex := 0;
end;

{ the elevated copy started for all users has its answer already }
function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := (ModePage <> nil) and (PageID = ModePage.ID) and IsAdminInstallMode;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Code: Integer;
begin
  Result := True;
  if (ModePage = nil) or (CurPageID <> ModePage.ID) or IsAdminInstallMode then Exit;
  if ModePage.SelectedValueIndex <> 1 then Exit;
  Result := False;
  { Setup itself asks for administrator (UAC) when started with /ALLUSERS. Inno refuses to start its own
    setup exe from the script (error 5, tested), so cmd starts it. }
  if Exec(ExpandConstant('{cmd}'), '/c start "" "' + ExpandConstant('{srcexe}') + '" /ALLUSERS /LANG=' + ActiveLanguage,
    '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0) then
  begin
    Relaunched := True;
    WizardForm.Close;
  end
  else
  begin
    Log(Format('cannot start %s /ALLUSERS: %d', [ExpandConstant('{srcexe}'), Code]));
    if Code <> 1223 then { 1223: UAC cancelled by the user }
      MsgBox(CustomMessage('ModeNoAdmin') + #13#10#13#10 + SysErrorMessage(Code), mbError, MB_OK);
  end;
end;

procedure CancelButtonClick(CurPageID: Integer; var Cancel, Confirm: Boolean);
begin
  if Relaunched then Confirm := False;
end;

{ for me only: %LocalAppData%\Rapture Foxtrot (beside the data); for all users: Program Files }
function DefaultDir(Param: String): String;
begin
  if IsAdminInstallMode then
    Result := ExpandConstant('{commonpf}\Rapture Foxtrot')
  else
    Result := ExpandConstant('{localappdata}\Rapture Foxtrot');
end;

function InitializeSetup: Boolean;
begin
  Result := True;
  if not RegQueryStringValue(HKCU, UninstallKey, 'Inno Setup: App Path', OldDir) then
    if not RegQueryStringValue(HKLM, UninstallKey, 'Inno Setup: App Path', OldDir) then
      OldDir := '';
end;

{ the app and the service end before their files are replaced; a copy running from elsewhere (a portable test
  build) ends too, because it would own the keyboard and the service socket }
procedure StopRunning;
var
  Code: Integer;
begin
  if FileExists(ExpandConstant('{app}\foxtrot.exe')) then
  begin
    Exec(ExpandConstant('{app}\foxtrot.exe'), 'stop', '', SW_HIDE, ewWaitUntilTerminated, Code);
    Sleep(1000);
  end
  else if (OldDir <> '') and FileExists(OldDir + '\foxtrot.exe') then
  begin
    Exec(OldDir + '\foxtrot.exe', 'stop', '', SW_HIDE, ewWaitUntilTerminated, Code);
    Sleep(1000);
  end;
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM foxtrot-gui.exe /IM foxtrotd.exe', '', SW_HIDE,
    ewWaitUntilTerminated, Code);
  Sleep(500);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  StopRunning;
end;

{ the program files of an older version installed in another folder go; nothing else there is touched }
procedure ClearOldDir;
begin
  if OldDir = '' then Exit;
  if CompareText(RemoveBackslashUnlessRoot(OldDir), RemoveBackslashUnlessRoot(ExpandConstant('{app}'))) = 0 then Exit;
  if not FileExists(OldDir + '\foxtrotd.exe') then Exit;
  DeleteFile(OldDir + '\foxtrot-gui.exe');
  DeleteFile(OldDir + '\foxtrotd.exe');
  DeleteFile(OldDir + '\foxtrot.exe');
  DeleteFile(OldDir + '\LICENSE.txt');
  DeleteFile(OldDir + '\ThirdPartyNotices.txt');
  DeleteFile(OldDir + '\unins000.exe');
  DeleteFile(OldDir + '\unins000.dat');
  RemoveDir(OldDir); { only when empty }
  { a start at login that pointed into the old folder is pointed here by foxtrotd at its next start (take_over) }
end;

{ settings.toml of this user: the current place, else where an older version keeps it (the app moves it later) }
function SettingsFile: String;
begin
  Result := ExpandConstant('{localappdata}\Rapture Foxtrot\config\settings.toml');
  if FileExists(Result) then Exit;
  if FileExists(ExpandConstant('{userappdata}\Foxtrot\settings.toml')) then
    Result := ExpandConstant('{userappdata}\Foxtrot\settings.toml')
  else if FileExists(ExpandConstant('{userappdata}\Foxtrot\config\settings.toml')) then
    Result := ExpandConstant('{userappdata}\Foxtrot\config\settings.toml');
end;

{ index of the top-level line "language = ...", -1 if none }
function LanguageLine(const Lines: TArrayOfString): Integer;
var
  I: Integer;
  L: String;
begin
  Result := -1;
  for I := 0 to GetArrayLength(Lines) - 1 do
  begin
    L := Trim(Lines[I]);
    if (Copy(L, 1, 1) = '[') then Exit; { tables follow; top-level keys come first }
    if (Copy(L, 1, 8) = 'language') and (Pos('=', L) > 0) and (Trim(Copy(L, 9, Pos('=', L) - 9)) = '') then
    begin
      Result := I;
      Exit;
    end;
  end;
end;

{ 'cs', 'en' or '' when not set yet }
function CurrentLanguage: String;
var
  Lines: TArrayOfString;
  I: Integer;
begin
  Result := '';
  if not LoadStringsFromFile(SettingsFile, Lines) then Exit;
  I := LanguageLine(Lines);
  if I < 0 then Exit;
  if Pos('"cs"', Lines[I]) > 0 then Result := 'cs'
  else if Pos('"en"', Lines[I]) > 0 then Result := 'en';
end;

var
  LanguagePreset: Boolean;

{ a StartupApproved mark of Task Manager says on (none, or the first byte even) }
function StartupOn(Approved, Name: String): Boolean;
var
  Mark: AnsiString;
begin
  Result := True;
  if RegQueryBinaryValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\' + Approved, Name, Mark)
    and (Length(Mark) > 0) then
    Result := (Ord(Mark[1]) and 1) = 0;
end;

{ the start at login is on now: the Startup shortcut (2.2), else the Run value of an older version }
function AutostartIsOn: Boolean;
begin
  if FileExists(ExpandConstant('{userstartup}\Rapture Foxtrot.lnk')) then
    Result := StartupOn('StartupFolder', 'Rapture Foxtrot.lnk')
  else
    Result := (RegValueExists(HKCU, RunKey, 'Rapture Foxtrot') and StartupOn('Run', 'Rapture Foxtrot'))
      or RegValueExists(HKLM, RunKey, 'Rapture Foxtrot');
end;

procedure CurPageChanged(CurPageID: Integer);
var
  Lang: String;
begin
  if (CurPageID <> wpSelectTasks) or LanguagePreset or WizardSilent then Exit; { /TASKS decides when silent }
  LanguagePreset := True;
  { over an earlier installation the box shows the start at login as it is now (a new one: ticked) }
  if (RegKeyExists(HKLM, UninstallKey) or RegKeyExists(HKCU, UninstallKey)) and not AutostartIsOn then
    WizardSelectTasks('!autostart');
  Lang := CurrentLanguage;
  if Lang = '' then Lang := ActiveLanguage;
  if Lang = 'cs' then WizardSelectTasks('langcs,!langen') else WizardSelectTasks('langen,!langcs');
end;

procedure WriteLanguage;
var
  F, Lang: String;
  Lines: TArrayOfString;
  I, N: Integer;
begin
  if WizardIsTaskSelected('langcs') then Lang := 'cs'
  else if WizardIsTaskSelected('langen') then Lang := 'en'
  else Exit;
  F := SettingsFile;
  if not LoadStringsFromFile(F, Lines) then SetArrayLength(Lines, 0);
  I := LanguageLine(Lines);
  if I >= 0 then
    Lines[I] := 'language = "' + Lang + '"'
  else
  begin
    N := GetArrayLength(Lines);
    SetArrayLength(Lines, N + 1);
    for I := N downto 1 do Lines[I] := Lines[I - 1];
    Lines[0] := 'language = "' + Lang + '"';
  end;
  ForceDirectories(ExtractFileDir(F));
  if not SaveStringsToFile(F, Lines, False) then Log('cannot write ' + F);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  { the all-users entry 2.0 wrote in HKLM goes: from 2.1 on each user's own entry decides (written by foxtrotd.exe) }
  if (CurStep = ssInstall) and IsAdminInstallMode and not WizardSilent then
    RegDeleteValue(HKLM, RunKey, 'Rapture Foxtrot');
  if CurStep = ssPostInstall then
  begin
    ClearOldDir;
    WriteLanguage;
    { the WebView2 data of the 1.x window (only a cache; 2.0 has no WebView) }
    DelTree(ExpandConstant('{localappdata}\Rapture Foxtrot\webview'), True, True, True);
  end;
end;

{ Uninstall in one window: Windows' yes/no question is skipped by starting the uninstaller again with /SILENT (which
  still shows the uninstall window) and /ASK; its first page asks whether to delete the profiles too, then the same
  window shows the progress. }
var
  DeleteCheck: TNewCheckBox;

function ParamGiven(Name: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), Name) = 0 then Result := True;
end;

function InitializeUninstall: Boolean;
var
  Code: Integer;
begin
  Result := True;
  if UninstallSilent then Exit;
  Result := False;
  Exec(ExpandConstant('{uninstallexe}'), '/SILENT /ASK', '', SW_SHOW, ewNoWait, Code);
end;

procedure InitializeUninstallProgressForm;
var
  Page: TNewNotebookPage;
  Text, Hint: TNewStaticText;
  Next: TNewButton;
  Cancel: TNewButton;
begin
  if not ParamGiven('/ASK') then Exit;
  Page := TNewNotebookPage.Create(UninstallProgressForm);
  Page.Notebook := UninstallProgressForm.InnerNotebook;
  Page.Parent := UninstallProgressForm.InnerNotebook;
  Page.Align := alClient;

  Text := TNewStaticText.Create(UninstallProgressForm);
  Text.Parent := Page;
  Text.Top := UninstallProgressForm.StatusLabel.Top;
  Text.Left := UninstallProgressForm.StatusLabel.Left;
  Text.Width := UninstallProgressForm.StatusLabel.Width;
  Text.AutoSize := False;
  Text.WordWrap := True;
  Text.Height := ScaleY(40);
  Text.Caption := CustomMessage('UninstallText');

  DeleteCheck := TNewCheckBox.Create(UninstallProgressForm);
  DeleteCheck.Parent := Page;
  DeleteCheck.Top := Text.Top + Text.Height + ScaleY(12);
  DeleteCheck.Left := Text.Left;
  DeleteCheck.Width := Text.Width;
  DeleteCheck.Height := ScaleY(20);
  DeleteCheck.Caption := CustomMessage('DeleteSettings');
  DeleteCheck.Checked := False;

  Hint := TNewStaticText.Create(UninstallProgressForm);
  Hint.Parent := Page;
  Hint.Top := DeleteCheck.Top + DeleteCheck.Height + ScaleY(4);
  Hint.Left := Text.Left + ScaleX(18);
  Hint.Width := Text.Width - ScaleX(18);
  Hint.AutoSize := False;
  Hint.WordWrap := True;
  Hint.Height := ScaleY(32);
  Hint.Caption := CustomMessage('DeleteSettingsHint');

  UninstallProgressForm.InnerNotebook.ActivePage := Page;
  UninstallProgressForm.PageNameLabel.Caption := CustomMessage('UninstallTitle');
  UninstallProgressForm.PageDescriptionLabel.Caption := '';

  Cancel := UninstallProgressForm.CancelButton;
  Next := TNewButton.Create(UninstallProgressForm);
  Next.Parent := UninstallProgressForm;
  Next.Width := Cancel.Width;
  Next.Height := Cancel.Height;
  Next.Top := Cancel.Top;
  Next.Left := Cancel.Left - Next.Width - ScaleX(10);
  Next.Caption := CustomMessage('UninstallButton');
  Next.ModalResult := mrOk;
  Next.Default := True;
  Cancel.Enabled := True;
  Cancel.ModalResult := mrCancel;

  if UninstallProgressForm.ShowModal = mrCancel then Abort;

  { back to the progress page }
  UninstallProgressForm.InnerNotebook.ActivePage := UninstallProgressForm.InstallingPage;
  UninstallProgressForm.PageNameLabel.Caption := SetupMessage(msgWizardUninstalling);
  Next.Visible := False;
  Cancel.Enabled := False;
end;

function DeleteWanted: Boolean;
begin
  Result := ParamGiven('/DELSETTINGS') or ((DeleteCheck <> nil) and DeleteCheck.Checked);
end;

{ the data (%LocalAppData%\Rapture Foxtrot\config, profiles; up to 1.2: %AppData%\Foxtrot) goes only when
  asked for (the check box, or /DELSETTINGS), and into the Recycle Bin, never deleted for good: a mistake can be
  undone. Other files in the folder are not touched; a folder left empty is removed. }
procedure Recycle(Dir: String);
var
  Quoted: String;
  Code: Integer;
begin
  if not DirExists(Dir) then Exit;
  Quoted := Dir;
  StringChangeEx(Quoted, '''', '''''', True);
  if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -NonInteractive -Command "Add-Type -AssemblyName Microsoft.VisualBasic; ' +
    '[Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory(''' + Quoted + ''', ''OnlyErrorDialogs'', ''SendToRecycleBin'')"',
    '', SW_HIDE, ewWaitUntilTerminated, Code) then
    Log('Recycle Bin: cannot start PowerShell for ' + Dir);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Data: String;
begin
  if CurUninstallStep <> usPostUninstall then Exit;
  if DeleteWanted then
  begin
    Data := ExpandConstant('{localappdata}\Rapture Foxtrot');
    Recycle(Data + '\config');
    Recycle(Data + '\profiles');
    Recycle(ExpandConstant('{userappdata}\Foxtrot'));
    RemoveDir(Data);
  end;
  RemoveDir(ExpandConstant('{app}')); { only when empty }
end;
