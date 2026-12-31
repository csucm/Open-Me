#ifndef BuildId
#error BuildId is required
#endif
#define Payload "..\build-out\" + BuildId
#define AppFiles "{app}\Runtime"
#define SetupName "Open-Me-0.7.7-Setup-x64"
#define UninstallKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\{8626505B-AD8A-45AA-B1EB-8AB75B60524A}_is1"
[Setup]
SetupArchitecture=x86
AppId={{8626505B-AD8A-45AA-B1EB-8AB75B60524A}
AppName=Open-Me
AppVerName=Open-Me 0.7.7
AppVersion=0.7.7
VersionInfoVersion=0.7.7.0
VersionInfoProductVersion=0.7.7.0
VersionInfoDescription=Open-Me 0.7.7 安装程序
DefaultDirName={code:DefaultInstallDirectory}
UsePreviousAppDir=no
DisableDirPage=no
; PrepareToInstall checks retained state and rejects unrelated contents.
DirExistsWarning=no
DisableProgramGroupPage=yes
UsePreviousTasks=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputDir={#Payload}\setup
OutputBaseFilename={#SetupName}
SetupIconFile=..\crates\openme-ui-core\assets\Branding\App.ico
UninstallDisplayIcon={app}\OpenMe.exe
UninstallDisplayName=Open-Me 0.7.7
AppMutex=Local\OpenRevo.Native.InstalledPreview,Global\OpenRevo.RevoCore.HardwareOwner
LicenseFile=..\LICENSE
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=no
RestartApplications=no
[Languages]
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"
[Files]
Source: "folder-filter\InstallerFolderFilter.dll"; Flags: dontcopy
Source: "{#Payload}\installer\OpenMe.exe"; DestName: "OpenMe.Prepare.exe"; Flags: dontcopy
Source: "{#Payload}\Runtime\OpenMe.Core.exe"; DestDir: "{#AppFiles}"; Flags: ignoreversion
Source: "{#Payload}\Runtime\OpenMe.UI.exe"; DestDir: "{#AppFiles}"; Flags: ignoreversion
Source: "{#Payload}\Runtime\pair.sha256"; DestDir: "{#AppFiles}"; Flags: ignoreversion
Source: "{#Payload}\Runtime\manifest.json"; DestDir: "{#AppFiles}"; Flags: ignoreversion
Source: "{#Payload}\installer\OpenMe.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Payload}\updater\OpenMe.Update.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}\licenses"; DestName: "GPL-3.0.txt"
Source: "..\crates\openme-ui-core\assets\Approved\LUCIDE-LICENSE.txt"; DestDir: "{app}\licenses"; DestName: "Lucide-Approved.txt"
Source: "..\crates\openme-ui-core\assets\Nav\LUCIDE-LICENSE.txt"; DestDir: "{app}\licenses"; DestName: "Lucide-Nav.txt"
[Registry]
Root: HKLM64; Subkey: "SOFTWARE\OpenMe"; ValueType: string; ValueName: "InstallRoot"; ValueData: "{app}"; Flags: uninsdeletevalue uninsdeletekeyifempty
[Icons]
Name: "{commonprograms}\Open-Me"; Filename: "{app}\OpenMe.exe"; WorkingDir: "{app}"
Name: "{commondesktop}\Open-Me"; Filename: "{app}\OpenMe.exe"; WorkingDir: "{app}"; Tasks: desktopicon
[Code]
#include "InstallerDirectoryPicker.iss"
var
  PreparedUpgrade: Boolean;
  PreviousDir: String;

function ExistingInstall(var Dir: String): Boolean;
begin
  Result := RegQueryStringValue(HKLM64, 'SOFTWARE\OpenMe', 'InstallRoot', Dir) and
            FileExists(AddBackslash(Dir) + 'launch-owner.txt');
end;

function ShouldSkipPage(PageID: Integer): Boolean;
var Dir: String;
begin
  Result := (PageID = wpSelectDir) and ExistingInstall(Dir);
end;

function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo, MemoTypeInfo,
  MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
var Dir, Banner: String;
    Owner: AnsiString;
begin
  Banner := '全新安装 Open-Me';
  if ExistingInstall(Dir) then begin
    Banner := '升级 Open-Me，保留个人设置和登录任务';
    if LoadStringFromFile(AddBackslash(Dir) + 'launch-owner.txt', Owner) and
       (Copy(String(Owner), Length(Owner)-31, 32) = '{#BuildId}') then
      Banner := '重新安装并修复当前版本，保留个人设置和登录任务';
  end else if DirExists(ExpandConstant('{app}\state')) then
    Banner := '重新安装 Open-Me，保留已有个人设置';
  Result := Banner + NewLine + NewLine + MemoDirInfo + NewLine + MemoTasksInfo;
end;

function FinishUpgrade(Verb: String): Boolean;
var Helper: String;
    Code: Integer;
begin
  Helper := ExpandConstant('{tmp}\OpenMe.Prepare.exe');
  Result := FileExists(Helper) and (CompareText(GetSHA256OfFile(Helper), '{#LauncherHash}') = 0) and
    Exec(Helper, Verb + ' "' + PreviousDir + '"', ExpandConstant('{tmp}'), SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
end;

procedure DeinitializeSetup();
begin
  if PreparedUpgrade and not FinishUpgrade('--rollback') then
    Log('Previous files could not be restored. Keep the protected backup for recovery.');
end;
function DefaultInstallDirectory(Param: String): String;
begin
  if not RegQueryStringValue(HKLM64, 'SOFTWARE\OpenMe', 'InstallRoot', Result) then
    Result := ExpandConstant('{autopf}\Open-Me');
end;

function Maintain(Verb: String): Boolean;
var ExitCode: Integer;
begin
  Result := Exec(ExpandConstant('{app}\OpenMe.exe'), Verb, ExpandConstant('{app}'),
    SW_HIDE, ewWaitUntilTerminated, ExitCode) and (ExitCode = 0);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Dir, Helper, Previous: String;
  Code: Integer;
begin
  Result := '';
  Dir := ExpandConstant('{app}');
  if RegKeyExists(HKLM64, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{27A20CA0-80BC-4CB7-BE03-DA75764BA5B4}_is1') then begin
    Result := '请先卸载独立安装的 OpenMe 0.7.5。卸载会保留配置。';
    exit;
  end;
  if RegQueryStringValue(HKLM64, '{#UninstallKey}', 'Inno Setup: App Path', Previous) and
      FileExists(AddBackslash(Previous) + 'OpenRevo.Start.exe') then begin
    Result := '请先卸载旧版 Open-Revo。不会自动删除或迁移旧数据。';
    exit;
  end;
  if ExistingInstall(PreviousDir) and (CompareText(PreviousDir, Dir) <> 0) then begin
    Result := '升级或修复必须使用原安装目录。';
    exit;
  end;
  if not FileExists(ExpandConstant('{tmp}\OpenMe.Prepare.exe')) then
    ExtractTemporaryFile('OpenMe.Prepare.exe');
  Helper := ExpandConstant('{tmp}\OpenMe.Prepare.exe');
  if (CompareText(GetSHA256OfFile(Helper), '{#LauncherHash}') <> 0) or
     (not Exec(Helper, '--prepare "' + Dir + '"', ExpandConstant('{tmp}'), SW_HIDE, ewWaitUntilTerminated, Code)) or (Code <> 0) then
    Result := '无法安全准备安装。请确认使用原安装账户，目录位于受保护的本地 NTFS 盘且不含链接。若有未完成的回退，请先保留备份。'
  else
    PreparedUpgrade := ExistingInstall(PreviousDir);
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if Step = ssPostInstall then begin
    if (CompareText(GetSHA256OfFile(ExpandConstant('{app}\OpenMe.exe')), '{#LauncherHash}') <> 0) or
       (CompareText(GetSHA256OfFile(ExpandConstant('{app}\OpenMe.Update.exe')), '{#UpdaterHash}') <> 0) or
       (CompareText(GetSHA256OfFile(ExpandConstant('{#AppFiles}\manifest.json')), '{#ManifestHash}') <> 0) or
       (CompareText(GetSHA256OfFile(ExpandConstant('{#AppFiles}\pair.sha256')), '{#PairHash}') <> 0) or
       (CompareText(GetSHA256OfFile(ExpandConstant('{#AppFiles}\OpenMe.UI.exe')), '{#UIHash}') <> 0) or
       (CompareText(GetSHA256OfFile(ExpandConstant('{#AppFiles}\OpenMe.Core.exe')), '{#CoreHash}') <> 0) then
      RaiseException('安装文件与本次构建不匹配。');
    if not Maintain('--install') then
      RaiseException('无法登记本账户的手动启动任务，请检查任务计划程序及安装目录。');
    if PreparedUpgrade then begin
      PreparedUpgrade := False;
      if not FinishUpgrade('--commit') then
        Log('Installation verified. Previous files retained for inspection.');
    end;
  end;
end;

function InitializeUninstall(): Boolean;
begin
  Result := Maintain('--check-uninstall');
  if not Result then MsgBox('无法核实安装账户和启动任务。请使用原安装账户卸载。', mbError, MB_OK);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then begin
    if CheckForMutexes('Local\OpenRevo.Native.InstalledPreview,Global\OpenRevo.RevoCore.HardwareOwner') then
      RaiseException('请先从托盘完全退出设备管理程序。');
    if not Maintain('--remove') then
      RaiseException('无法确认本版本的任务已移除，卸载已停止。');
  end;
end;
