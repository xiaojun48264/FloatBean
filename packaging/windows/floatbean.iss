; FloatBean Windows x64 Inno Setup 6 installer script.
; Expected preprocessor defines from CI / release packaging:
;   AppVersion     - Semantic version string (e.g. 0.1.0 or 0.1.0-rc.1)
;   NumericVersion - 4-part numeric version for PE VersionInfo (e.g. 0.1.0.0)
;   BundleDir      - Staged directory containing floatbean.exe, fb-language.exe, fb_win.dll, manifest.json, etc.
;   OutputDir      - Destination directory for the generated setup executable
;   OutputBaseName - Output filename without .exe extension (e.g. floatbean-0.1.0-windows-x64-setup)
;   AppIconPath    - Path to assets\brand\FloatBean-app.ico

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef NumericVersion
  #define NumericVersion "0.1.0.0"
#endif
#ifndef BundleDir
  #define BundleDir "..\..\target\release"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\artifacts\release"
#endif
#ifndef OutputBaseName
  #define OutputBaseName "floatbean-" + AppVersion + "-windows-x64-setup"
#endif
#ifndef AppIconPath
  #define AppIconPath "..\..\assets\brand\FloatBean-app.ico"
#endif

[Setup]
AppId={{D67A4B1A-8D1E-4C48-A553-2D8F2E7B6A01}
AppName=FloatBean
AppVerName=FloatBean {#AppVersion}
AppVersion={#AppVersion}
VersionInfoVersion={#NumericVersion}
AppPublisher=FloatBean
AppPublisherURL=https://github.com/xiaojun48264/FloatBean
AppSupportURL=https://github.com/xiaojun48264/FloatBean/issues
AppUpdatesURL=https://github.com/xiaojun48264/FloatBean/releases
DefaultDirName={autopf}\FloatBean
DefaultGroupName=FloatBean
AllowNoIcons=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
SetupIconFile={#AppIconPath}
UninstallDisplayIcon={app}\floatbean.exe
UninstallDisplayName=FloatBean
CloseApplications=yes
CloseApplicationsFilter=floatbean.exe,fb-language.exe
RestartApplications=no
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseName}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "Start FloatBean automatically when Windows starts"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#BundleDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\FloatBean"; Filename: "{app}\floatbean.exe"
Name: "{autodesktop}\FloatBean"; Filename: "{app}\floatbean.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "FloatBean"; ValueData: """{app}\floatbean.exe"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\floatbean.exe"; Description: "{cm:LaunchProgram,FloatBean}"; Flags: nowait postinstall skipifsilent
