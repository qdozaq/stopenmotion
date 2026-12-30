; The installer for Windows, made with Inno Setup: iscc /DVersion=1.2.3 /DOut=FOLDER windows.iss
; For one user, without an administrator: so the app can later replace itself.
[Setup]
AppId={{6D0C1B9E-4E0B-4B7E-9C39-6E1F5B0C7A52}
AppName=stopenmotion
AppVersion={#Version}
; Without the version, as an update of the app does not come by here.
AppVerName=stopenmotion
UninstallDisplayName=stopenmotion
AppPublisherURL=https://github.com/qdozaq/stopenmotion
DefaultDirName={autopf}\stopenmotion
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SourceDir=..\..
SetupIconFile=crates\app\assets\icon.ico
UninstallDisplayIcon={app}\icon.ico
LicenseFile=LICENSE
OutputDir={#Out}
OutputBaseFilename=stopenmotion-{#Version}-windows-x86_64-setup
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "target\release\stopenmotion.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "crates\app\assets\icon.ico"; DestDir: "{app}"; Flags: ignoreversion

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Icons]
Name: "{autoprograms}\stopenmotion"; Filename: "{app}\stopenmotion.exe"; IconFilename: "{app}\icon.ico"
Name: "{autodesktop}\stopenmotion"; Filename: "{app}\stopenmotion.exe"; IconFilename: "{app}\icon.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\stopenmotion.exe"; Description: "{cm:LaunchProgram,stopenmotion}"; Flags: nowait postinstall skipifsilent
