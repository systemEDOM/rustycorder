; Rustycorder - Windows x64 per-user installer (Inno Setup 6 or newer).
;
; Built by scripts/package-windows.ps1 or the Release workflow:
;   ISCC.exe /DAppVersion=0.1.0 installers\windows\rustycorder.iss
; Output: ..\..\dist\rustycorder-<version>-windows-x64-setup.exe
;
; Design notes (docs/adr/0006):
; - Per-user install under %LOCALAPPDATA%\Programs\Rustycorder (PrivilegesRequired=lowest),
;   so the executable directory is writable by the user (needed by the M6 self-updater).
; - Uninstall removes only the installed files and shortcuts. It never touches user data in
;   %LOCALAPPDATA%\Rustycorder or the default library in %USERPROFILE%\Videos\Rustycorder.
; - FFmpeg is bundled unmodified as separate executables in {app}\ffmpeg (never linked).
; - Silent install: /VERYSILENT /SUPPRESSMSGBOXES /NORESTART (no elevation prompt).
;
; Prerequisite: scripts/package-windows.ps1 copies ffmpeg.exe/ffprobe.exe into
; target\package\ffmpeg\ before invoking ISCC.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

#define AppName "Rustycorder"
#define AppExeName "rustycorder.exe"
#define AppPublisher "Rustycorder contributors"
#define AppURL "https://github.com/systemEDOM/rustycorder"

[Setup]
AppId={{B7E4C2A1-3D9F-4A6B-8C2E-5F1D9A7B3E64}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
VersionInfoVersion={#AppVersion}
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} Setup
VersionInfoProductName={#AppName}
VersionInfoProductVersion={#AppVersion}
SetupIconFile=..\..\branding\favicon.ico

PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableWelcomePage=no
AllowNoIcons=yes

ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName} {#AppVersion}

OutputDir=..\..\dist
OutputBaseFilename=rustycorder-{#AppVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
ChangesAssociations=no
ShowLanguageDialog=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\package\stage\rustycorder.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\package\ffmpeg\ffmpeg.exe"; DestDir: "{app}\ffmpeg"; Flags: ignoreversion
Source: "..\..\target\package\ffmpeg\ffprobe.exe"; DestDir: "{app}\ffmpeg"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\CHANGELOG.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\LICENSE-MIT"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\..\LICENSE-APACHE"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\..\SECURITY.md"; DestDir: "{app}\licenses"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\apps\desktop\assets\fonts\OFL-*.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\docs\third-party.md"; DestDir: "{app}\licenses"; DestName: "third-party.md"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{group}\{cm:UninstallProgram,{#AppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

; No [UninstallDelete] entry: user data in %LOCALAPPDATA%\Rustycorder and the library
; in %USERPROFILE%\Videos\Rustycorder are never removed by the uninstaller.
