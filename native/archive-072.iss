var
  FormerPayloadArchive: String;

procedure ArchiveFormerFile(const RelativeName, ExpectedHash: String);
var
  Source, Backup: String;
begin
  Source := ExpandConstant('{app}\') + RelativeName;
  if not FileExists(Source) then Exit;
  if CompareText(GetSHA256OfFile(Source), ExpectedHash) <> 0 then
    RaiseException('旧程序文件与正式 0.7.2 不符，未移动：' + RelativeName);
  if FormerPayloadArchive = '' then Exit;
  Backup := AddBackslash(FormerPayloadArchive) + RelativeName;
  if FileExists(Backup) or not ForceDirectories(ExtractFileDir(Backup)) or not RenameFile(Source, Backup) then
    RaiseException('无法保留旧程序文件：' + RelativeName);
end;

procedure RestoreFormerFile(const RelativeName: String);
var
  Source, Backup: String;
begin
  Source := ExpandConstant('{app}\') + RelativeName;
  Backup := AddBackslash(FormerPayloadArchive) + RelativeName;
  if not FileExists(Backup) then Exit;
  if FileExists(Source) or not ForceDirectories(ExtractFileDir(Source)) or not RenameFile(Backup, Source) then
    Log('旧程序文件仍保存在：' + Backup);
end;

#include "verified-072-files.iss"

procedure ArchiveFormerPayload();
var
  OldVersion, Folder, Candidate: String;
  Index: Integer;
begin
  if CompareText(RegisteredPath(HKLM), ExpandConstant('{app}')) <> 0 then Exit;
  if not RegQueryStringValue(HKLM, '{#UninstallKey}', 'DisplayVersion', OldVersion) or (OldVersion <> '0.7.2') then Exit;
  FormerPayloadFiles(False);
  Folder := ExpandConstant('{app}\maintenance');
  if not ForceDirectories(Folder) then RaiseException('无法创建旧程序保留目录。');
  for Index := 0 to 99 do
  begin
    Candidate := AddBackslash(Folder) + 'retired-0.7.2-' + IntToStr(Index);
    if not DirExists(Candidate) and not FileExists(Candidate) and CreateDir(Candidate) then
    begin
      FormerPayloadArchive := Candidate;
      Break;
    end;
  end;
  if FormerPayloadArchive = '' then RaiseException('无法分配旧程序保留目录。');
  FormerPayloadFiles(False);
  RemoveFormerEmptyDirectories();
end;
