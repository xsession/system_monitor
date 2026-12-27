; Inno Setup script. Build with:
;   iscc /DAppVersion=0.1.0 packaging\windows\installer.iss
#ifndef AppVersion
  #error Pass the version with /DAppVersion=x.y.z
#endif

[Setup]
AppId={{6E0B8B0C-7F0B-4F57-9E2C-52A1C0B2D6A4}
AppName=System Monitor
AppVersion={#AppVersion}
AppPublisher=xsession
AppPublisherURL=https://github.com/xsession/system_monitor
DefaultDirName={autopf}\System Monitor
DefaultGroupName=System Monitor
DisableProgramGroupPage=yes
; Installs for the current user unless they choose otherwise.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=system-monitor-{#AppVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\system-monitor.exe
CloseApplications=yes

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\release\system-monitor.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\System Monitor"; Filename: "{app}\system-monitor.exe"
Name: "{autodesktop}\System Monitor"; Filename: "{app}\system-monitor.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\system-monitor.exe"; Description: "{cm:LaunchProgram,System Monitor}"; Flags: nowait postinstall skipifsilent
