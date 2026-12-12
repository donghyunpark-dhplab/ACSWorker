; ACSWorker installer (Inno Setup 6)
; Do not compile this file directly: run installer\build.ps1, which builds the
; release executable, checks the third-party notices and passes the version.

#ifndef AppVersion
  #error AppVersion is not defined. Pass it on the command line: ISCC /DAppVersion=x.y.z installer\acsworker.iss
#endif
#define AppName "ACSWorker"
#define AppExe "acsworker.exe"

[Setup]
; AppId identifies the installed app for upgrades and uninstall.
; Never change this value.
AppId={{12ACEA95-44DB-4AA0-9AB5-916EF53E2E5E}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
VersionInfoVersion={#AppVersion}
AppPublisher=DHPLab Consulting
AppPublisherURL=https://dhplab.com
AppCopyright=Copyright (c) 2026 DHPLab Consulting
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; Per-user install by default (no administrator rights needed); the dialog lets
; the user choose an install for all users instead.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputDir=..\dist
OutputBaseFilename=ACSWorker-{#AppVersion}-windows-x64-setup
; The app icon is optional for now: it is used as soon as the file exists.
#ifexist "..\crates\app\assets\app-icon\icon.ico"
SetupIconFile=..\crates\app\assets\app-icon\icon.ico
#endif
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
; Close a running ACSWorker during an upgrade.
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "korean"; MessagesFile: "compiler:Languages\Korean.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion
; The Dhonomos NOTICE must ship with the binary (Apache-2.0 section 4(d)).
Source: "..\NOTICE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

; No file associations, no auto-start, no [UninstallDelete]: the per-user settings
; folder is left in place on uninstall.

[Run]
; Refresh the Explorer icon cache (the icon path stays the same across versions).
Filename: "{sys}\ie4uinit.exe"; Parameters: "-show"; Flags: runhidden waituntilterminated skipifdoesntexist
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
