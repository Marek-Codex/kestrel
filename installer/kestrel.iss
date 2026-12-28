#ifndef AppVersion
  #define AppVersion "1.5.2"
#endif
#ifndef StageRoot
  #define StageRoot "..\dist\stage"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

#define MyAppName "Kestrel Studio (Plexus Forge)"
#define MyAppId "{{A4F2D8C1-9E35-4B70-8D12-6C5E0F3A7B21}"

[Setup]
AppId={#MyAppId}
AppName={#MyAppName}
AppVersion={#AppVersion}
AppPublisher=Plexus Forge (MarekCodex)
AppPublisherURL=https://marekcodex.tv
AppSupportURL=https://github.com/Marek-Codex
LicenseFile=..\LICENSE
DefaultDirName={autopf}\Plexus Forge\Kestrel
DisableProgramGroupPage=yes
UninstallFilesDir={app}
UninstallDisplayName={#MyAppName}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
WizardStyle=modern
Compression=lzma2/ultra64
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=kestrel-{#AppVersion}-windows-x64-installer
SetupIconFile=..\crates\kestrel-app\icons\icon.ico
UninstallDisplayIcon={app}\kestrel.exe

[Files]
Source: "{#StageRoot}\kestrel\kestrel.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageRoot}\kestrel\kestrel-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageRoot}\kestrel\kestrel.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageRoot}\kestrel\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageRoot}\kestrel\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageRoot}\kestrel\integrations\warudo\KestrelWarudoPlugin.cs"; DestDir: "{app}\integrations\warudo"; Flags: ignoreversion
Source: "{#StageRoot}\kestrel\integrations\warudo\install-warudo-plugin.ps1"; DestDir: "{app}\integrations\warudo"; Flags: ignoreversion
Source: "{#StageRoot}\kestrel\integrations\warudo\README.md"; DestDir: "{app}\integrations\warudo"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Plexus Forge\Kestrel Studio"; Filename: "{app}\kestrel.exe"

[Run]
Filename: "{app}\kestrel.exe"; Description: "Launch Kestrel Studio"; Flags: nowait postinstall skipifsilent
