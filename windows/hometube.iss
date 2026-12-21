; Makes HomeTube-Setup.exe. Built by .github/workflows/windows.yml, which fills the "stage" folder.
#ifndef Version
  #error Pass /DVersion=x.y.z
#endif

[Setup]
AppId={{7D1B0C1E-5E0B-4C55-9B7A-3B1E6A0F4D27}
AppName=HomeTube
AppVersion={#Version}
AppPublisher=Shrx
AppPublisherURL=https://github.com/shrx74/hometube
; For this user only, so Windows doesn't ask for an administrator.
PrivilegesRequired=lowest
DefaultDirName={autopf}\HomeTube
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile=hometube.ico
UninstallDisplayIcon={app}\hometube.ico
OutputDir=..\dist
OutputBaseFilename=HomeTube-Setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern

[Tasks]
Name: "docker"; Description: "Install Docker Desktop (needed for the video server; free for personal use)"; GroupDescription: "Also download and install:"; Check: Offer and not HasDocker
Name: "ffmpeg"; Description: "Install ffmpeg (for the best download quality)"; GroupDescription: "Also download and install:"; Check: Offer and not HasFfmpeg
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "stage\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\HomeTube"; Filename: "{app}\hometube.exe"; IconFilename: "{app}\hometube.ico"
Name: "{autodesktop}\HomeTube"; Filename: "{app}\hometube.exe"; IconFilename: "{app}\hometube.ico"; Tasks: desktopicon

[Run]
Filename: "{code:DockerDesktop}"; Description: "Open Docker Desktop (it must be running for the video server)"; Flags: nowait postinstall skipifsilent; Check: HasDockerDesktop
Filename: "{app}\hometube.exe"; Description: "{cm:LaunchProgram,HomeTube}"; Flags: nowait postinstall skipifsilent

[Code]
function SetEnvironmentVariable(Name, Value: String): BOOL;
  external 'SetEnvironmentVariableW@kernel32.dll stdcall';
function ExpandEnvironmentStrings(Source, Dest: String; Size: DWORD): DWORD;
  external 'ExpandEnvironmentStringsW@kernel32.dll stdcall';

{ A silent installation only gets extra programs when /TASKS= asks for them. }
function Offer: Boolean;
begin
  Result := (not WizardSilent) or (ExpandConstant('{param:TASKS|}') <> '');
end;

function OnPath(Name: String): Boolean;
begin
  Result := FileSearch(Name, GetEnv('PATH')) <> '';
end;

{ Docker can be installed for everyone or for one user. }
function DockerDesktop(Param: String): String;
begin
  Result := ExpandConstant('{commonpf64}\Docker\Docker\Docker Desktop.exe');
  if not FileExists(Result) then
    Result := ExpandConstant('{localappdata}\Programs\DockerDesktop\Docker Desktop.exe');
end;

function HasDockerDesktop: Boolean;
begin
  Result := FileExists(DockerDesktop(''));
end;

function HasDocker: Boolean;
begin
  Result := HasDockerDesktop or OnPath('docker.exe') or OnPath('podman.exe');
end;

function HasFfmpeg: Boolean;
begin
  Result := OnPath('ffmpeg.exe');
end;

function Expanded(Text: String): String;
var
  N: DWORD;
begin
  Result := StringOfChar(#0, 32767);
  N := ExpandEnvironmentStrings(Text, Result, 32767);
  if (N > 0) and (N <= 32767) then
    SetLength(Result, N - 1)
  else
    Result := Text;
end;

{ Programs that were just installed are on the saved PATH, not on the one this setup was
  started with, and HomeTube gets its PATH from this setup when it is opened at the end. }
procedure RefreshPath;
var
  Machine, User: String;
begin
  if not RegQueryStringValue(HKLM, 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment', 'Path', Machine) then
    exit;
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', User) then
    User := '';
  SetEnvironmentVariable('PATH', Expanded(Machine) + ';' + Expanded(User));
end;

{ Uses Windows' own package tool, in a window that shows how far it is. }
procedure Fetch(Title, Id: String);
var
  Code: Integer;
begin
  WizardForm.StatusLabel.Caption := 'Installing ' + Title + '. This can take several minutes...';
  WizardForm.FilenameLabel.Caption := '';
  if Exec(ExpandConstant('{cmd}'), '/c winget install --exact --id ' + Id + ' --source winget',
      '', SW_SHOWNORMAL, ewWaitUntilTerminated, Code) then
    Log(Title + ': winget ended with ' + IntToStr(Code))
  else
    Log(Title + ': winget could not be started');
  RefreshPath;
end;

procedure Missed(Title, Page: String);
var
  Code: Integer;
begin
  if SuppressibleMsgBox(Title + ' was not installed. HomeTube itself is ready.' + #13#10#13#10 +
      'Open the download page to install it yourself?', mbConfirmation, MB_YESNO, IDNO) = IDYES then
    ShellExec('open', Page, '', '', SW_SHOWNORMAL, ewNoWait, Code);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep <> ssPostInstall then
    exit;
  if WizardIsTaskSelected('ffmpeg') then
  begin
    Fetch('ffmpeg', 'Gyan.FFmpeg.Essentials');
    if not HasFfmpeg then
      Missed('ffmpeg', 'https://ffmpeg.org/download.html');
  end;
  if WizardIsTaskSelected('docker') then
  begin
    Fetch('Docker Desktop', 'Docker.DockerDesktop');
    if HasDocker then
      SuppressibleMsgBox('Docker Desktop is installed.' + #13#10#13#10 +
        'Open it once and accept its terms. If it asks you to restart the computer, do that first. ' +
        'Then open HomeTube, go to Server settings and start the server.', mbInformation, MB_OK, IDOK)
    else
      Missed('Docker Desktop', 'https://docs.docker.com/desktop/setup/install/windows-install/');
  end;
end;
