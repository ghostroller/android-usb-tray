#define ProductName "Android USB Tray"
#define ProductExe "android-usb-tray.exe"

[Setup]
AppId={{26207F81-7049-4B5D-B26D-95B43B89EF82}
AppName={#ProductName}
AppVersion={#ProductVersion}
AppPublisher={#ProductName}
AppPublisherURL=https://github.com/ghostroller/android-usb-tray
DefaultDirName={userpf}\{#ProductName}
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\{#ProductExe}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
WizardStyle=modern
OutputBaseFilename={#PackageName}-setup
Compression=lzma2
SolidCompression=yes
LanguageDetectionMethod=uilanguage
ShowLanguageDialog=yes

[Languages]
Name: en; MessagesFile: "compiler:Default.isl,..\i18n\installer\en.isl"
#if FileExists(CompilerPath + "Languages\ChineseSimplified.isl")
Name: zh_CN; MessagesFile: "compiler:Languages\ChineseSimplified.isl,..\i18n\installer\zh-CN.isl"
#else
  #pragma warning "ChineseSimplified.isl is unavailable. Building the installer in English only."
#endif

[Files]
Source: "{#PayloadDir}\{#ProductExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\android-usb-tray-vpn.apk"; DestDir: "{localappdata}\AndroidUSBTray"; Flags: ignoreversion
Source: "{#PayloadDir}\licenses\*.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\{#ProductName}"; Filename: "{app}\{#ProductExe}"; WorkingDir: "{app}"

[Run]
Filename: "{app}\{#ProductExe}"; Description: "{cm:StartProduct,{#ProductName}}"; Flags: nowait postinstall skipifsilent

[Code]
const
  TrayWindowClass = 'AndroidUsbTray.NotificationWindow';
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  RunValue = '{#ProductName}';

function WindowProcessId(Window: HWND; var ProcessId: DWORD): DWORD;
  external 'GetWindowThreadProcessId@user32.dll stdcall';
function OpenProcess(Access: DWORD; InheritHandle: BOOL; ProcessId: DWORD): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function QueryProcessImage(Process: THandle; Flags: DWORD; FileName: String;
  var Size: DWORD): BOOL;
  external 'QueryFullProcessImageNameW@kernel32.dll stdcall';
function WaitForProcess(Process: THandle; Milliseconds: DWORD): DWORD;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';

function StopInstalledTray: Boolean;
var
  Window: HWND;
  ProcessId, Size: DWORD;
  Process: THandle;
  ImagePath: String;
begin
  Result := True;
  Window := FindWindowByClassName(TrayWindowClass);
  if (Window = 0) or (WindowProcessId(Window, ProcessId) = 0) then
    exit;

  Result := False;
  { PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE }
  Process := OpenProcess($101000, False, ProcessId);
  if Process = 0 then
    exit;

  try
    Size := 32768;
    SetLength(ImagePath, Size);
    if not QueryProcessImage(Process, 0, ImagePath, Size) then
      exit;
    SetLength(ImagePath, Size);
    if CompareText(ImagePath, ExpandConstant('{app}\{#ProductExe}')) <> 0 then
    begin
      Result := True;
      exit;
    end;

    { WM_CLOSE lets the tray finish its USB sessions before it exits. }
    PostMessage(Window, $0010, 0, 0);
    Result := WaitForProcess(Process, 30000) = 0;
  finally
    CloseHandle(Process);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not StopInstalledTray then
    Result := ExpandConstant('{cm:ExitProductAndRetry,{#ProductName}}');
end;

function InitializeUninstall: Boolean;
begin
  Result := StopInstalledTray;
  if not Result then
    SuppressibleMsgBox(ExpandConstant('{cm:ExitProductAndRetry,{#ProductName}}'),
      mbError, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Command, InstalledExe: String;
begin
  if Step <> usUninstall then
    exit;

  InstalledExe := '"' + ExpandConstant('{app}\{#ProductExe}') + '"';
  if RegQueryStringValue(HKCU, RunKey, RunValue, Command) and
     ((CompareText(Command, InstalledExe) = 0) or
      (CompareText(Copy(Command, 1, Length(InstalledExe) + 1), InstalledExe + ' ') = 0)) then
    if not RegDeleteValue(HKCU, RunKey, RunValue) then
      Log(CustomMessage('SignInEntryRemovalFailed'));
end;
