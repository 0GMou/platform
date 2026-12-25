; The installer for Windows. It is made with Inno Setup 6.3 or later:
;
;   ISCC /DPackage=<folder with the program and the licenses> setup.iss
;
; To sign it, together with its uninstaller: /DSigned "/Ssign=<command> $f"
;
; It is for the whole computer because part of the program can run as administrator, so nobody else
; should be able to change it.

#define Program "platform.exe"
#define Path AddBackslash(Package) + Program
; The program says the brand.
#define Name GetStringFileInfo(Path, "ProductName")
#define Identifier GetStringFileInfo(Path, "InternalName")
#define Version GetStringFileInfo(Path, "ProductVersion")

[Setup]
AppId={#Identifier}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name} {#Version}
AppPublisher={#Name}
VersionInfoVersion={#Version}
DefaultDirName={autopf}\{#Name}
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=admin
MinVersion=10.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputBaseFilename=setup
OutputDir=.
SetupIconFile=..\..\brand\logo.ico
UninstallDisplayIcon={app}\{#Program}
UninstallDisplayName={#Name}
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
SetupLogging=yes
; The program closes itself, and saves the labs before.
CloseApplications=no
#ifdef Signed
SignTool=sign
#endif

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"

[CustomMessages]
en.Labs=Labs on this computer:
es.Labs=Laboratorios en este equipo:
en.HyperV=Prepare Hyper-V. It turns on this feature of Windows and lets your user manage virtual machines. You will have to restart, or to sign out if it was already on. It is not needed for containers, your own server or the cloud.
es.HyperV=Preparar Hyper-V. Activa esta función de Windows y permite a tu usuario administrar máquinas virtuales. Tendrás que reiniciar, o cerrar sesión si ya estaba activada. No hace falta para los contenedores, tu servidor o la nube.
en.PreparingHyperV=Preparing Hyper-V. It can take some minutes...
es.PreparingHyperV=Preparando Hyper-V. Puede tardar unos minutos...
en.SignOut=Sign out of Windows and sign in again before using the labs of Hyper-V: until then, your user does not have the permission.
es.SignOut=Cierra la sesión de Windows y vuelve a entrar antes de usar los laboratorios de Hyper-V: hasta entonces, tu usuario no tiene el permiso.
en.HyperVFailed=Hyper-V could not be prepared. The rest works. To try again, run this installer again.
es.HyperVFailed=No se ha podido preparar Hyper-V. Lo demás funciona. Para intentarlo otra vez, vuelve a abrir este instalador.
en.NotClosed=%1 is open and has not closed. Close it from its page and try again.
es.NotClosed=%1 está abierto y no se ha cerrado. Ciérralo desde su página y vuelve a intentarlo.
en.StillOpen=%1 is open, or is still turning off its labs. Close it from its page and try again.
es.StillOpen=%1 está abierto, o todavía está apagando sus laboratorios. Ciérralo desde su página y vuelve a intentarlo.
en.LabsLeft=There are labs that have not been deleted. If you go on, their machines stay where they are, and those of the cloud can go on costing money.%n%nTo delete them, open %1 and choose Settings, Delete everything.%n%nUninstall anyway?
es.LabsLeft=Hay laboratorios sin borrar. Si sigues, sus máquinas se quedan donde están, y las de la nube pueden seguir costando dinero.%n%nPara borrarlos, abre %1 y elige Ajustes, Borrar todo.%n%n¿Desinstalar de todas formas?
en.DataLeft=Your progress and your backups are still in this folder, in case you install %1 again:%n%n%2
es.DataLeft=Tu progreso y tus copias de seguridad siguen en esta carpeta, por si vuelves a instalar %1:%n%n%2

[Tasks]
Name: "hyperv"; Description: "{cm:HyperV}"; GroupDescription: "{cm:Labs}"; Check: HasHyperV

[InstallDelete]
Type: files; Name: "{app}\*.old"

[Files]
Source: "{#Path}"; DestDir: "{app}"; Flags: ignoreversion; BeforeInstall: SetAside
Source: "{#AddBackslash(Package)}*"; Excludes: "{#Program}"; DestDir: "{app}"; Flags: ignoreversion
Source: "hyper-v.ps1"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\{#Program}"

[Run]
Filename: "{app}\{#Program}"; Description: "{cm:LaunchProgram,{#Name}}"; Flags: postinstall nowait skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\*.old"

[Code]
const
  SignOut = 3;
  Restart = 4;

var
  HyperV: Integer;

{ The Home editions do not have it. }
function HasHyperV: Boolean;
var
  Edition: String;
begin
  RegQueryStringValue(HKLM, 'SOFTWARE\Microsoft\Windows NT\CurrentVersion', 'EditionID', Edition);
  Result := Pos('Core', Edition) <> 1;
end;

{ A new version closes the previous one, as the learner would do. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Installed: String;
  Code: Integer;
begin
  Installed := ExpandConstant('{app}\{#Program}');
  if FileExists(Installed) then
    if not ExecAsOriginalUser(Installed, '--close', '', SW_SHOWNORMAL, ewWaitUntilTerminated, Code)
      or (Code <> 0) then
      Result := FmtMessage(CustomMessage('NotClosed'), ['{#Name}']);
end;

{ The previous version can still be turning off labs of other computers. Windows does not let it be
  replaced, but does let it be renamed. }
procedure SetAside;
var
  Installed, Old: String;
  Number: Integer;
begin
  Installed := ExpandConstant('{app}\{#Program}');
  if not FileExists(Installed) or DeleteFile(Installed) then
    exit;
  repeat
    Number := Number + 1;
    Old := Installed + '.' + IntToStr(Number) + '.old';
  until not FileExists(Old);
  RenameFile(Installed, Old);
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if (Step <> ssPostInstall) or not WizardIsTaskSelected('hyperv') then
    exit;
  WizardForm.StatusLabel.Caption := CustomMessage('PreparingHyperV');
  WizardForm.FilenameLabel.Caption := '';
  if not ExecAndLogOutput(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + ExpandConstant('{app}\hyper-v.ps1') + '"',
    '', SW_HIDE, ewWaitUntilTerminated, HyperV, nil) then
    HyperV := 1;
end;

function NeedRestart: Boolean;
begin
  Result := HyperV = Restart;
end;

procedure CurPageChanged(Page: Integer);
var
  Notice: String;
begin
  if (Page <> wpFinished) or (HyperV = 0) or (HyperV = Restart) then
    exit;
  if HyperV = SignOut then
    Notice := CustomMessage('SignOut')
  else
    Notice := CustomMessage('HyperVFailed');
  WizardForm.FinishedLabel.Caption := Notice;
  WizardForm.AdjustLabelHeight(WizardForm.FinishedLabel);
end;

function DataFolder: String;
begin
  Result := ExpandConstant('{localappdata}\{#Identifier}');
end;

{ Windows does not let anyone write in a program that is running. }
function IsOpen: Boolean;
begin
  Result := False;
  try
    TFileStream.Create(ExpandConstant('{app}\{#Program}'), fmOpenReadWrite).Free;
  except
    Result := True;
  end;
end;

function HasLabs: Boolean;
var
  Found: TFindRec;
begin
  Result := False;
  if not FindFirst(DataFolder + '\labs\*', Found) then
    exit;
  try
    repeat
      if (Found.Name <> '.') and (Found.Name <> '..') then
        Result := True;
    until not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

{ Nothing of the learner is touched here: this runs as administrator, and perhaps as another person. }
function InitializeUninstall: Boolean;
begin
  Result := False;
  while IsOpen do
    if SuppressibleMsgBox(FmtMessage(CustomMessage('StillOpen'), ['{#Name}']), mbError,
      MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then
      exit;
  Result := not HasLabs or (SuppressibleMsgBox(FmtMessage(CustomMessage('LabsLeft'), ['{#Name}']),
    mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if (Step = usPostUninstall) and DirExists(DataFolder) then
    SuppressibleMsgBox(FmtMessage(CustomMessage('DataLeft'), ['{#Name}', DataFolder]),
      mbInformation, MB_OK, IDOK);
end;
