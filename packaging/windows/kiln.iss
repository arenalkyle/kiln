; Built by .github/workflows/package.yml: iscc /DAppVersion=x /DBinDir=y /DOutDir=z kiln.iss
; All binaries go in one folder: the app finds `kiln-hook` and `kiln` next to itself.
; Shortcuts start `kiln-launcher`, which starts the app without a console window.
[Setup]
AppId={{6F0B6B5E-3C0E-4C7B-9C55-1B7C2D9A4E31}
AppName=Kiln
AppVersion={#AppVersion}
AppPublisher=Kiln
; SignPath signs only a file that carries both (docs/SIGNING.md).
VersionInfoProductName=Kiln
VersionInfoVersion={#AppVersion}
VersionInfoProductTextVersion={#AppVersion}
DefaultDirName={autopf}\Kiln
DefaultGroupName=Kiln
DisableProgramGroupPage=yes
; Per-user install, no administrator rights.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutDir}
OutputBaseFilename=kiln-{#AppVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
UninstallDisplayIcon={app}\kiln-desktop.exe
; The setup program's own icon; the shortcuts take the one inside the executables.
SetupIconFile=..\..\assets\icons\kiln.ico

[Files]
Source: "{#BinDir}\kiln-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\kiln.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\kiln-hook.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\kiln-launcher.exe"; DestDir: "{app}"; Flags: ignoreversion
; The newer ConPTY (vendor/conpty): kiln-desktop loads it from its own folder.
Source: "{#BinDir}\conpty.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\OpenConsole.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\vendor\conpty\LICENSE.txt"; DestDir: "{app}\licenses"; DestName: "ConPTY-LICENSE.txt"; Flags: ignoreversion
; Mermaid, built into kiln-desktop.
Source: "..\..\vendor\mermaid\LICENSE"; DestDir: "{app}\licenses"; DestName: "Mermaid-LICENSE.txt"; Flags: ignoreversion
Source: "..\..\vendor\mermaid\THIRD_PARTY_NOTICES"; DestDir: "{app}\licenses"; DestName: "Mermaid-THIRD-PARTY-NOTICES.txt"; Flags: ignoreversion
; The icon on a notification.
Source: "..\..\assets\icons\hicolor\128x128\apps\kiln.png"; DestDir: "{app}"; Flags: ignoreversion
; Licences of the fonts built into kiln-desktop.
Source: "..\..\assets\fonts\*.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion

[Icons]
; The AppUserModelID is what Windows files Kiln's notifications (and its taskbar button) under;
; kiln-desktop uses the same one.
Name: "{group}\Kiln"; Filename: "{app}\kiln-launcher.exe"; AppUserModelID: "dev.kiln.app"
Name: "{autodesktop}\Kiln"; Filename: "{app}\kiln-launcher.exe"; Tasks: desktopicon; AppUserModelID: "dev.kiln.app"

[Registry]
; Names that ID for toasts from a program that is not a packaged app.
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\dev.kiln.app"; ValueType: string; ValueName: "DisplayName"; ValueData: "Kiln"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\dev.kiln.app"; ValueType: string; ValueName: "IconUri"; ValueData: "{app}\kiln.png"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Run]
Filename: "{app}\kiln-launcher.exe"; Description: "Start Kiln"; Flags: nowait postinstall skipifsilent
