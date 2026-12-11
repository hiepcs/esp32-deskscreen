; Deskscreen for Windows: a per-user install (no admin rights).
; Built by CI: iscc /DVersion=X.Y.Z /DSourceDir=dist packaging\windows\deskscreen.iss
#ifndef Version
  #define Version "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\dist"
#endif

[Setup]
AppId={{7C1B9F2E-3D4A-4E8B-9C61-2A5F0D8E4B13}
AppName=Deskscreen
AppVersion={#Version}
AppPublisher=Hiep Bui
AppPublisherURL=https://github.com/hiepcs/esp32-deskscreen
DefaultDirName={localappdata}\Programs\Deskscreen
DefaultGroupName=Deskscreen
DisableProgramGroupPage=yes
DisableDirPage=yes
PrivilegesRequired=lowest
OutputBaseFilename=Deskscreen-Setup
OutputDir={#SourceDir}\..\installer
SetupIconFile=..\..\desktop\assets\AppIcon.ico
UninstallDisplayIcon={app}\Deskscreen.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=force
RestartApplications=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Tasks]
Name: "startup"; Description: "Start Deskscreen when I sign in"; GroupDescription: "Options:"

[Files]
Source: "{#SourceDir}\Deskscreen.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\Deskscreen.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; The AppUserModelID lets Deskscreen's notifications show under its own name.
Name: "{autoprograms}\Deskscreen"; Filename: "{app}\Deskscreen.exe"; AppUserModelID: "dev.buihie.deskscreen"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Deskscreen"; ValueData: """{app}\Deskscreen.exe"" --background"; Flags: uninsdeletevalue; Tasks: startup

[Run]
; Updates from the app pass /launch=--background (start in the tray only).
Filename: "{app}\Deskscreen.exe"; Parameters: "{param:launch|}"; Description: "Open Deskscreen"; Flags: nowait postinstall

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM Deskscreen.exe"; Flags: runhidden; RunOnceId: "StopDeskscreen"

[UninstallDelete]
Type: filesandordirs; Name: "{userappdata}\deskscreen\logs"
