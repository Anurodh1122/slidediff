; SlideDiff installer (Inno Setup 6.3 or newer). Per user, no administrator rights.
; From the repository root: pwsh tools/release-build.ps1; pwsh installer/build.ps1
; Output: installer/out/slidediff-setup-<version>.exe
; The version comes from Cargo.toml through iscc /DAppVersion=... (build.ps1 passes it).

#define AppName "SlideDiff"
#define ExeName "slidediff.exe"
#define Exe "..\target\dist\release\" + ExeName
#ifndef AppVersion
  #error AppVersion is not set: run installer\build.ps1
#endif
#if !FileExists(AddBackslash(SourcePath) + Exe)
  #error target\dist\release\slidediff.exe is missing: run tools\release-build.ps1
#endif

[Setup]
; Never change AppId: upgrades and the uninstaller are found by it.
AppId={{5E0B7D3A-9C41-4A68-8F25-1B6D0C93E7A4}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
VersionInfoVersion={#AppVersion}
AppPublisher=SlideDiff contributors
PrivilegesRequired=lowest
DefaultDirName={autopf}\{#AppName}
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
LicenseFile=..\LICENSE
SetupIconFile=slidediff.ico
UninstallDisplayIcon={app}\{#ExeName}
OutputDir=out
OutputBaseFilename=slidediff-setup-{#AppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; A running copy is closed by Setup's Restart Manager (SlideDiff is a normal window).
CloseApplications=yes

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "out\THIRD_PARTY_NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#ExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#ExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#ExeName}"; Description: "Start {#AppName}"; Flags: nowait postinstall skipifsilent
