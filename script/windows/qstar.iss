; QStar's Windows installer (Inno Setup 6). The Windows build compiles it:
;   iscc /DAppVersion=1.2.3 /DSourceExe=path\to\QStar.exe /Odist script\windows\qstar.iss
; It installs for the current user only (no administrator prompt) into
; %LOCALAPPDATA%\Programs\QStar, a folder QStar can write to, so QStar's own
; updates replace QStar.exe there.

#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif
#ifndef SourceExe
  #error Pass /DSourceExe=path\to\QStar.exe
#endif

[Setup]
; Never change AppId: upgrades and the uninstaller find QStar by it.
AppId={{C56906A2-AD7D-4008-B971-9F7E93DF22AD}
AppName=QStar
AppVersion={#AppVersion}
AppVerName=QStar {#AppVersion}
AppPublisher=QStar
AppPublisherURL=https://github.com/sathwik-e/qstar
AppSupportURL=https://github.com/sathwik-e/qstar/issues
AppUpdatesURL=https://github.com/sathwik-e/qstar/releases
VersionInfoVersion={#AppVersion}
VersionInfoProductName=QStar
VersionInfoDescription=QStar Setup
DefaultDirName={autopf}\QStar
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 1809, as for QStar itself.
MinVersion=10.0.17763
OutputBaseFilename=QStar-{#AppVersion}-windows-x64-setup
SetupIconFile=..\..\assets\windows\QStar.ico
UninstallDisplayName=QStar
UninstallDisplayIcon={app}\QStar.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
; Close a running QStar before replacing it.
CloseApplications=yes
RestartApplications=no
ChangesAssociations=yes

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked
Name: "explorermenu"; Description: "Add ""Open with QStar"" to the right-click menu of files and folders"

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "QStar.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\QStar"; Filename: "{app}\QStar.exe"
Name: "{autodesktop}\QStar"; Filename: "{app}\QStar.exe"; Tasks: desktopicon

[Registry]
; Listed under "Open with" for any file.
Root: HKA; Subkey: "Software\Classes\Applications\QStar.exe"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\QStar.exe\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\QStar.exe"" ""%1"""
; Right-click a file, a folder, or the inside of a folder.
Root: HKA; Subkey: "Software\Classes\*\shell\QStar"; ValueType: string; ValueName: ""; ValueData: "Open with QStar"; Tasks: explorermenu; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\*\shell\QStar"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\QStar.exe"""; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\*\shell\QStar\command"; ValueType: string; ValueName: ""; ValueData: """{app}\QStar.exe"" ""%1"""; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\QStar"; ValueType: string; ValueName: ""; ValueData: "Open with QStar"; Tasks: explorermenu; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Directory\shell\QStar"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\QStar.exe"""; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\QStar\command"; ValueType: string; ValueName: ""; ValueData: """{app}\QStar.exe"" ""%1"""; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\QStar"; ValueType: string; ValueName: ""; ValueData: "Open with QStar"; Tasks: explorermenu; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\QStar"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\QStar.exe"""; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\QStar\command"; ValueType: string; ValueName: ""; ValueData: """{app}\QStar.exe"" ""%V"""; Tasks: explorermenu

[Run]
; The `qstar` command (qstar.cmd in WindowsApps, which is on PATH).
Filename: "{app}\QStar.exe"; Parameters: "--install-shell-command"; Flags: runhidden waituntilterminated
Filename: "{app}\QStar.exe"; Parameters: "--review-tools"; Description: "Open QStar and review development tools"; Flags: postinstall nowait skipifsilent

[UninstallDelete]
Type: files; Name: "{localappdata}\Microsoft\WindowsApps\qstar.cmd"
; The copy QStar's last update replaced.
Type: files; Name: "{app}\QStar.old.exe"
