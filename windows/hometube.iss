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
Name: "docker"; Description: "Install Docker Desktop (only to run a video server of your own; free for personal use)"; GroupDescription: "Also download and install:"; Flags: unchecked; Check: Offer and not HasDocker
Name: "ffmpeg"; Description: "Install ffmpeg (for the best download quality)"; GroupDescription: "Also download and install:"; Check: Offer and not HasFfmpeg
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "stage\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\HomeTube"; Filename: "{app}\hometube.exe"; IconFilename: "{app}\hometube.ico"
Name: "{autodesktop}\HomeTube"; Filename: "{app}\hometube.exe"; IconFilename: "{app}\hometube.ico"; Tasks: desktopicon

; Links that begin with hometube:// open here. The browser asks before it follows one.
[Registry]
Root: HKCU; Subkey: "Software\Classes\hometube"; ValueType: string; ValueName: ""; ValueData: "URL:HomeTube"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\hometube"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\hometube\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\hometube.ico"
Root: HKCU; Subkey: "Software\Classes\hometube\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\hometube.exe"" ""%1"""

[Run]
Filename: "{code:DockerDesktop}"; Description: "Open Docker Desktop (it must be running for a video server of your own)"; Flags: nowait postinstall skipifsilent unchecked; Check: HasDockerDesktop
Filename: "{app}\hometube.exe"; Description: "{cm:LaunchProgram,HomeTube}"; Flags: nowait postinstall skipifsilent

[Code]
const
  SEE_MASK_NOCLOSEPROCESS = $00000040;
  WAIT_TIMEOUT = $00000102;

type
  TShellExecuteInfo = record
    cbSize: DWORD;
    fMask: DWORD;
    Wnd: HWND;
    lpVerb: String;
    lpFile: String;
    lpParameters: String;
    lpDirectory: String;
    nShow: Integer;
    hInstApp: THandle;
    lpIDList: DWORD;
    lpClass: String;
    hkeyClass: THandle;
    dwHotKey: DWORD;
    hMonitor: THandle;
    hProcess: THandle;
  end;

var
  ProgressPage: TOutputMarqueeProgressWizardPage;

function SetEnvironmentVariable(Name, Value: String): BOOL;
  external 'SetEnvironmentVariableW@kernel32.dll stdcall';
function ExpandEnvironmentStrings(Source, Dest: String; Size: DWORD): DWORD;
  external 'ExpandEnvironmentStringsW@kernel32.dll stdcall';
function ShellExecuteEx(var lpExecInfo: TShellExecuteInfo): BOOL;
  external 'ShellExecuteExW@shell32.dll stdcall';
function WaitForSingleObject(hHandle: THandle; dwMilliseconds: DWORD): DWORD;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function GetExitCodeProcess(hProcess: THandle; var lpExitCode: DWORD): BOOL;
  external 'GetExitCodeProcess@kernel32.dll stdcall';
function CloseHandle(hObject: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';

procedure InitializeWizard;
begin
  ProgressPage := CreateOutputMarqueeProgressPage('Installing extras', '');
end;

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

function CleanWingetLine(Raw: String): String;
var
  I, P: Integer;
  Ch: Char;
  S: String;
  HasInfo: Boolean;
begin
  Result := '';
  S := Raw;
  { Keep only the last carriage-return segment so spinner redraws collapse cleanly. }
  P := Pos(#13, S);
  while P > 0 do
  begin
    Delete(S, 1, P);
    P := Pos(#13, S);
  end;

  for I := 1 to Length(S) do
  begin
    Ch := S[I];
    if (Ord(Ch) >= 32) and (Ord(Ch) <= 126) then
      Result := Result + Ch;
  end;
  Result := Trim(Result);

  if Length(Result) < 4 then
  begin
    Result := '';
    exit;
  end;

  HasInfo := False;
  for I := 1 to Length(Result) do
  begin
    Ch := Result[I];
    if ((Ch >= 'a') and (Ch <= 'z')) or ((Ch >= 'A') and (Ch <= 'Z')) or (Ch = '%') then
    begin
      HasInfo := True;
      Break;
    end;
  end;
  if not HasInfo then
  begin
    Result := '';
    exit;
  end;

  if Length(Result) > 90 then
    Result := Copy(Result, 1, 87) + '...';
end;

function LastLogLine(LogFile: String): String;
var
  Lines: TArrayOfString;
  I: Integer;
  Candidate: String;
begin
  Result := '';
  if not FileExists(LogFile) then
    exit;
  if not LoadStringsFromFile(LogFile, Lines) then
    exit;
  for I := GetArrayLength(Lines) - 1 downto 0 do
  begin
    Candidate := CleanWingetLine(Lines[I]);
    if Candidate <> '' then
    begin
      Result := Candidate;
      exit;
    end;
  end;
end;

procedure LogTail(Title, LogFile: String);
var
  Lines: TArrayOfString;
  Count, StartIdx, I: Integer;
  Line: String;
begin
  if not FileExists(LogFile) then
    exit;
  if not LoadStringsFromFile(LogFile, Lines) then
    exit;
  Count := GetArrayLength(Lines);
  if Count = 0 then
    exit;
  StartIdx := Count - 30;
  if StartIdx < 0 then
    StartIdx := 0;
  for I := StartIdx to Count - 1 do
  begin
    Line := CleanWingetLine(Lines[I]);
    if Line <> '' then
      Log(Title + ' output: ' + Line);
  end;
end;

{ Uses Windows' own package tool quietly, showing animated progress inside the installer. }
procedure Fetch(Title, Id: String);
var
  Code, Tick: Integer;
  ExitCode: DWORD;
  LogFile, Params, Sub, LastSub: String;
  ExecInfo: TShellExecuteInfo;
begin
  LogFile := ExpandConstant('{tmp}\winget-') + Id + '.log';
  if FileExists(LogFile) then
    DeleteFile(LogFile);
  Params := '/c "winget install --exact --id ' + Id +
    ' --source winget --accept-package-agreements --accept-source-agreements --disable-interactivity > "' +
    LogFile + '" 2>&1"';

  ExecInfo.cbSize := SizeOf(ExecInfo);
  ExecInfo.fMask := SEE_MASK_NOCLOSEPROCESS;
  if not WizardSilent then
    ExecInfo.Wnd := WizardForm.Handle
  else
    ExecInfo.Wnd := 0;
  ExecInfo.lpVerb := 'open';
  ExecInfo.lpFile := ExpandConstant('{cmd}');
  ExecInfo.lpParameters := Params;
  ExecInfo.lpDirectory := '';
  ExecInfo.nShow := SW_HIDE;
  ExecInfo.hInstApp := 0;
  ExecInfo.lpIDList := 0;
  ExecInfo.lpClass := '';
  ExecInfo.hkeyClass := 0;
  ExecInfo.dwHotKey := 0;
  ExecInfo.hMonitor := 0;
  ExecInfo.hProcess := 0;

  if not WizardSilent then
  begin
    ProgressPage.SetText('Installing ' + Title + '...',
      'Downloading and setting up ' + Title + ' (this can take several minutes)...');
    ProgressPage.Show;
  end;
  try
    if ShellExecuteEx(ExecInfo) then
    begin
      if ExecInfo.hProcess <> 0 then
      begin
        Tick := 0;
        LastSub := '';
        while WaitForSingleObject(ExecInfo.hProcess, 80) = WAIT_TIMEOUT do
        begin
          if not WizardSilent then
          begin
            ProgressPage.Animate;
            if (Tick mod 10) = 0 then
            begin
              Sub := LastLogLine(LogFile);
              if (Sub <> '') and (Sub <> LastSub) then
              begin
                LastSub := Sub;
                ProgressPage.SetText('Installing ' + Title + '...', Sub);
              end;
            end;
            Tick := Tick + 1;
          end;
        end;
        if GetExitCodeProcess(ExecInfo.hProcess, ExitCode) then
          Code := Integer(ExitCode)
        else
          Code := -1;
        CloseHandle(ExecInfo.hProcess);
      end
      else
        Code := 0;
      LogTail(Title, LogFile);
      Log(Title + ': winget ended with ' + IntToStr(Code));
    end
    else
    begin
      if Exec(ExpandConstant('{cmd}'), Params, '', SW_HIDE, ewWaitUntilTerminated, Code) then
      begin
        LogTail(Title, LogFile);
        Log(Title + ': winget ended with ' + IntToStr(Code));
      end
      else
        Log(Title + ': winget could not be started');
    end;
  finally
    if not WizardSilent then
      ProgressPage.Hide;
  end;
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
    { The small package was broken once: then the whole one, which is larger. }
    if not HasFfmpeg then
      Fetch('ffmpeg', 'Gyan.FFmpeg');
    if not HasFfmpeg then
      Missed('ffmpeg', 'https://ffmpeg.org/download.html');
  end;
  if WizardIsTaskSelected('docker') then
  begin
    Fetch('Docker Desktop', 'Docker.DockerDesktop');
    if HasDocker then
      SuppressibleMsgBox('Docker Desktop is installed.' + #13#10#13#10 +
        'Open it once and accept its terms. If it asks you to restart the computer, do that first. ' +
        'Then open HomeTube, go to Video server and start the server.', mbInformation, MB_OK, IDOK)
    else
      Missed('Docker Desktop', 'https://docs.docker.com/desktop/setup/install/windows-install/');
  end;
end;
