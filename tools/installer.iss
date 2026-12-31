; Built by package.ps1, which passes AppVersion and Source.
#define AppName "Compile Error Inheritance"
#define AppExe "Compile Error Inheritance.exe"

[Setup]
; Never change this: Windows uses it to recognise upgrades.
AppId={{A691EC2C-C055-49C5-895F-89AE64B31BD3}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName}
AppPublisher=fakeshady
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\{#AppName}
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile=..\crates\ce-game\assets\icon.ico
UninstallDisplayIcon={app}\{#AppExe}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
OutputDir=..\dist
OutputBaseFilename=Compile-Error-Inheritance-Setup

[Tasks]
Name: "desktopicon"; Description: "Put a shortcut on the desktop"; Flags: unchecked

[Files]
Source: "{#Source}\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Source}\README.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Source}\THIRD-PARTY.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "Accept the inheritance now"; Flags: nowait postinstall skipifsilent

[Code]
{ Windows cannot delete a running program, so half of it would be left behind. }
function InitializeUninstall(): Boolean;
begin
  Result := True;
  while Result and (FindWindowByWindowName('Compile Error: Inheritance') <> 0) do
    Result := SuppressibleMsgBox('The game is still running. Close it, then choose Retry.',
                                 mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;

{ Saves live outside the program folder. Only a clear Yes deletes them. }
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Saves: String;
begin
  Saves := ExpandConstant('{userappdata}\compile-error-inheritance');
  if (CurUninstallStep = usPostUninstall) and (not UninstallSilent) and DirExists(Saves) then
    if MsgBox('Delete your saved game as well?' + #13#10 + 'The dead will not remember you.',
              mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DelTree(Saves, True, True, True);
end;
