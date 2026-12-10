var
  FormerPayloadArchive: String;
  FormerPayloadVersion: String;
  FormerPayloadPlan: TStringList;

function FormerFileAttributes(const Path: String): LongWord;
  external 'GetFileAttributesW@kernel32.dll stdcall';

function ReadFormerAttributes(const Path: String): LongWord;
var
  ErrorCode: Integer;
begin
  Result := FormerFileAttributes(Path);
  ErrorCode := DLLGetLastError;
  if (Result = $FFFFFFFF) and (ErrorCode <> 2) and (ErrorCode <> 3) then
    RaiseException('无法检查旧程序路径：' + Path + ' (' + IntToStr(ErrorCode) + ')');
end;

function FormerDirectoryExists(const Path: String): Boolean;
var
  Attributes: LongWord;
begin
  Attributes := ReadFormerAttributes(Path);
  Result := Attributes <> $FFFFFFFF;
  if Result and ((Attributes and $410) <> $10) then
    RaiseException('旧程序目录不是普通目录：' + Path);
end;

procedure CheckFormerAncestors(const Path: String);
var
  Parent: String;
begin
  Parent := ExtractFileDir(Path);
  if (Parent = '') or (CompareText(Parent, Path) = 0) then Exit;
  CheckFormerAncestors(Parent);
  FormerDirectoryExists(Parent);
end;

function FormerFileExists(const Path: String): Boolean;
var
  Attributes: LongWord;
begin
  CheckFormerAncestors(Path);
  Attributes := ReadFormerAttributes(Path);
  Result := Attributes <> $FFFFFFFF;
  if Result and ((Attributes and $410) <> 0) then
    RaiseException('旧程序文件不是普通文件：' + Path);
end;

procedure PlanFormerFile(const RelativeName, ExpectedHashes: String);
var
  Source, Hash: String;
begin
  Source := AddBackslash(ExpandConstant('{app}')) + RelativeName;
  if not FormerFileExists(Source) then Exit;
  Hash := Lowercase(GetSHA256OfFile(Source));
  if (Length(Hash) <> 64) or (Pos('|' + Hash + '|', ExpectedHashes) = 0) then
  begin
    Log('Unrecognized former payload SHA-256: ' + RelativeName + ' ' + Hash);
    RaiseException('旧程序文件与已知 ' + FormerPayloadVersion + ' 包不符，未移动：' + RelativeName);
  end;
  FormerPayloadPlan.Add(RelativeName);
end;

procedure MoveFormerFile(const RelativeName: String);
var
  Source, Backup: String;
begin
  Source := AddBackslash(ExpandConstant('{app}')) + RelativeName;
  Backup := AddBackslash(FormerPayloadArchive) + RelativeName;
  if not FormerFileExists(Source) or FormerFileExists(Backup) or
    not ForceDirectories(ExtractFileDir(Backup)) or
    not RenameFile(Source, Backup) then
    RaiseException('无法保留旧程序文件：' + RelativeName);
end;

procedure RestoreFormerFile(const RelativeName: String);
var
  Source, Backup: String;
begin
  Source := AddBackslash(ExpandConstant('{app}')) + RelativeName;
  Backup := AddBackslash(FormerPayloadArchive) + RelativeName;
  try
    if not FormerFileExists(Backup) then Exit;
    if FormerFileExists(Source) or not ForceDirectories(ExtractFileDir(Source)) or
      not RenameFile(Backup, Source) then
      Log('旧程序文件仍保存在：' + Backup);
  except
    Log('未还原旧程序文件，保留归档：' + Backup + ' (' + GetExceptionMessage + ')');
  end;
end;

procedure RemoveFormerDirectory(const RelativePath: String);
var
  Path: String;
begin
  Path := AddBackslash(ExpandConstant('{app}')) + RelativePath;
  CheckFormerAncestors(Path);
  if FormerDirectoryExists(Path) and not RemoveDir(Path) then
    RaiseException('旧程序目录仍含未识别的文件：' + Path);
end;

procedure HandleFormerFile(Restore: Boolean; const RelativeName, ExpectedHashes: String);
begin
  if Restore then RestoreFormerFile(RelativeName)
  else PlanFormerFile(RelativeName, ExpectedHashes);
end;

#include "verified-072-files.iss"

procedure VisitFormerPayloadFiles(Restore: Boolean);
begin
  if FormerPayloadVersion = '0.7.2' then
    FormerPayloadFiles(Restore)
  else if FormerPayloadVersion = '0.7.3' then
    HandleFormerFile(Restore, 'RELEASE-0.7.3.md',
      '|e5fc62e14992cb50061771966b59fd62bdff3a4830b6525b9511cccdf40a73d0|');
end;

procedure ArchiveFormerPayload();
var
  OldVersion, Folder, Candidate: String;
  Index: Integer;
begin
  if CompareText(RemoveBackslashUnlessRoot(RegisteredPath(HKLM)), ExpandConstant('{app}')) <> 0 then Exit;
  if not RegQueryStringValue(HKLM, '{#UninstallKey}', 'DisplayVersion', OldVersion) or
    ((OldVersion <> '0.7.2') and (OldVersion <> '0.7.3')) then Exit;
  FormerPayloadVersion := OldVersion;
  FormerPayloadPlan := TStringList.Create;
  try
    VisitFormerPayloadFiles(False);
    if (FormerPayloadVersion = '0.7.3') and (FormerPayloadPlan.Count = 0) then Exit;
    Log('Known ' + FormerPayloadVersion + ' retirement files verified: ' + IntToStr(FormerPayloadPlan.Count));
    Folder := ExpandConstant('{app}\maintenance');
    CheckFormerAncestors(Folder);
    if not FormerDirectoryExists(Folder) and not CreateDir(Folder) then
      RaiseException('无法创建旧程序保留目录。');
    for Index := 0 to 99 do
    begin
      Candidate := AddBackslash(Folder) + 'retired-' + FormerPayloadVersion + '-' + IntToStr(Index);
      if (ReadFormerAttributes(Candidate) = $FFFFFFFF) and CreateDir(Candidate) then
      begin
        FormerPayloadArchive := Candidate;
        Break;
      end;
    end;
    if FormerPayloadArchive = '' then RaiseException('无法分配旧程序保留目录。');
    for Index := 0 to FormerPayloadPlan.Count - 1 do
      MoveFormerFile(FormerPayloadPlan.Strings[Index]);
    if FormerPayloadVersion = '0.7.2' then
    begin
      RemoveFormerDirectory('licenses\interactive-experiences');
      RemoveFormerDirectory('licenses\windows-app-sdk');
      RemoveFormerDirectory('licenses\winui');
      RemoveFormerDirectory('licenses');
    end;
    Log('Known ' + FormerPayloadVersion + ' retirement files archived: ' + IntToStr(FormerPayloadPlan.Count));
  finally
    FormerPayloadPlan.Free;
  end;
end;
