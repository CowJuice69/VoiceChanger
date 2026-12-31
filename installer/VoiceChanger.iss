; VoiceChanger - Inno Setup 6 script
; Built by the GitHub Actions "Release" workflow (installs Inno Setup with
; choco) or locally with: powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
; (requires Inno Setup 6: winget install --id JRSoftware.InnoSetup -e)

#define MyAppName "VoiceChanger"
#define MyAppVersion "0.8.0-beta.11"
#define MyAppPublisher "VoiceChanger contributors"
#define MyAppExeName "voicechanger.exe"

[Setup]
AppId={{7E3B6E64-2E9A-4A2E-9E4C-6B1F2E3A9C57}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
; Installs per-user (no admin needed). VB-CABLE is installed later by the app
; itself through VB-Audio's own setup, which elevates on demand.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=VoiceChanger-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\crates\vc-app\assets\icon.ico
InfoBeforeFile=INFO-BEFORE.txt
UninstallDisplayIcon={app}\{#MyAppExeName}

[Languages]
; The default wizard language is English (Default.isl); Brazilian Portuguese
; can be picked in the language dialog.
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; The app embeds the official VB-CABLE package; the vendor folder is also
; copied next to it for transparency and attribution (AS IS, unmodified).
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\vendor\vb-cable\VBCABLE_Driver_Pack46.zip"; DestDir: "{app}\vendor\vb-cable"; Flags: ignoreversion
Source: "..\vendor\vb-cable\README.md"; DestDir: "{app}\vendor\vb-cable"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_LICENSES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
