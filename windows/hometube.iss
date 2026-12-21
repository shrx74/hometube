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
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "stage\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\HomeTube"; Filename: "{app}\hometube.exe"; IconFilename: "{app}\hometube.ico"
Name: "{autodesktop}\HomeTube"; Filename: "{app}\hometube.exe"; IconFilename: "{app}\hometube.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\hometube.exe"; Description: "{cm:LaunchProgram,HomeTube}"; Flags: nowait postinstall skipifsilent
