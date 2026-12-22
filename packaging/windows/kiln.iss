; Built by .github/workflows/package.yml: iscc /DAppVersion=x /DBinDir=y /DOutDir=z kiln.iss
; All binaries go in one folder: the app finds `kiln-hook` and `kiln` next to itself.
; Shortcuts start `kiln-launcher`, which starts the app without a console window.
[Setup]
AppId={{6F0B6B5E-3C0E-4C7B-9C55-1B7C2D9A4E31}
AppName=Kiln
AppVersion={#AppVersion}
AppPublisher=Kiln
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
; Licences of the fonts built into kiln-desktop.
Source: "..\..\assets\fonts\*.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion

[Icons]
Name: "{group}\Kiln"; Filename: "{app}\kiln-launcher.exe"
Name: "{autodesktop}\Kiln"; Filename: "{app}\kiln-launcher.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Run]
Filename: "{app}\kiln-launcher.exe"; Description: "Start Kiln"; Flags: nowait postinstall skipifsilent
