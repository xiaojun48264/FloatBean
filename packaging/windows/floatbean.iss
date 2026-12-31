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
PrivilegesRequiredOverridesAllowed=dialog commandline
UsePreviousPrivileges=yes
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
Filename: "{app}\floatbean.exe"; Description: "{cm:LaunchProgram,FloatBean}"; Flags: nowait postinstall skipifsilent runasoriginaluser
Filename: "{app}\floatbean.exe"; Flags: nowait skipifnotsilent runasoriginaluser; Check: ShouldRelaunchAfterUpdate

[Code]
const
  SYNCHRONIZE = $00100000;
  WAIT_OBJECT_0 = $00000000;

var
  UpdateReadySignaled: Boolean;
  UpdateInstallCompleted: Boolean;

function OpenProcess(dwDesiredAccess: Cardinal; bInheritHandle: Boolean; dwProcessId: Cardinal): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function WaitForSingleObject(hHandle: THandle; dwMilliseconds: Cardinal): Cardinal;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function CloseHandle(hObject: THandle): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

function ParseCardinalParam(const Raw: String; var Value: Cardinal): Boolean;
var
  I: Integer;
  Ch: Char;
  Digit: Cardinal;
begin
  Result := False;
  Value := 0;
  if Length(Raw) = 0 then
    Exit;
  for I := 1 to Length(Raw) do
  begin
    Ch := Raw[I];
    if (Ch < '0') or (Ch > '9') then
      Exit;
    Digit := Ord(Ch) - Ord('0');
    if (Value > 429496729) or ((Value = 429496729) and (Digit > 5)) then
      Exit;
    Value := Value * 10 + Digit;
  end;
  Result := Value > 0;
end;

function GetSwitchValue(const Prefix: String): String;
var
  I: Integer;
  Param: String;
begin
  Result := '';
  for I := 1 to ParamCount do
  begin
    Param := ParamStr(I);
    if (Length(Param) > Length(Prefix)) and
       (CompareText(Copy(Param, 1, Length(Prefix)), Prefix) = 0) then
    begin
      Result := Copy(Param, Length(Prefix) + 1, MaxInt);
      Exit;
    end;
  end;
end;

function ShouldRelaunchAfterUpdate: Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
  begin
    if CompareText(ParamStr(I), '/RELAUNCH') = 0 then
    begin
      Result := True;
      Exit;
    end;
  end;
end;

function InitializeSetup(): Boolean;
var
  ReadyFile, AbortFile, WaitPidStr: String;
  Pid, WaitRes: Cardinal;
  ProcHandle: THandle;
begin
  Result := True;
  UpdateReadySignaled := False;
  UpdateInstallCompleted := False;
  // Abort cleanly if FloatBean already timed out waiting for UAC so a late UAC approval never
  // force-closes an active session.
  AbortFile := GetSwitchValue('/ABORTFILE=');
  if (AbortFile <> '') and FileExists(AbortFile) then
  begin
    DeleteFile(AbortFile);
    Result := False;
    Exit;
  end;
  // Signal FloatBean only after UAC/privilege initialization succeeds so it exits gracefully
  // instead of vanishing if UAC was declined or setup failed to start.
  ReadyFile := GetSwitchValue('/READYFILE=');
  if (ReadyFile <> '') and SaveStringToFile(ReadyFile, 'ready', False) then
    UpdateReadySignaled := True;

  WaitPidStr := GetSwitchValue('/WAITPID=');
  if ParseCardinalParam(WaitPidStr, Pid) then
  begin
    ProcHandle := OpenProcess(SYNCHRONIZE, False, Pid);
    if ProcHandle <> 0 then
    begin
      try
        WaitRes := WaitForSingleObject(ProcHandle, 15000);
        if WaitRes <> WAIT_OBJECT_0 then
          Log('FloatBean graceful exit wait did not finish within 15s; falling back to CloseApplications');
      finally
        CloseHandle(ProcHandle);
      end;
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    UpdateInstallCompleted := True;
end;

procedure DeinitializeSetup();
var
  FallbackExe: String;
  ErrorCode: Integer;
begin
  // If an in-app silent upgrade fails after FloatBean was signaled to exit, relaunch the
  // existing FloatBean binary as the original non-elevated user so the app never disappears.
  if ShouldRelaunchAfterUpdate and UpdateReadySignaled and (not UpdateInstallCompleted) then
  begin
    FallbackExe := GetSwitchValue('/FALLBACKEXE=');
    if (FallbackExe <> '') and FileExists(FallbackExe) then
      ExecAsOriginalUser(FallbackExe, '', '', SW_SHOWNORMAL, ewNoWait, ErrorCode);
  end;
end;
