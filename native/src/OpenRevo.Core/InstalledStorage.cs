using System.Security.Cryptography;
using System.Text.Json;

namespace OpenRevo.Core;

// Also compiled by the isolated launcher through a linked source file.
[System.Text.Json.Serialization.JsonSourceGenerationOptions(GenerationMode = System.Text.Json.Serialization.JsonSourceGenerationMode.Metadata)]
[System.Text.Json.Serialization.JsonSerializable(typeof(string))]
internal partial class InstalledStorageJsonContext : System.Text.Json.Serialization.JsonSerializerContext { }

// Shared by the installer and the short-lived Tools process. These paths never
// depend on the working directory or a user-selected external location.
public static class InstalledStorage
{
    internal const string DataMarker = "openrevo-native-data.json";
    internal static string Maintenance(string installation) => Path.Combine(installation, "maintenance");
    internal static string Updates(string installation) => Path.Combine(Maintenance(installation), "updates");
    internal static string Backups(string installation) => Path.Combine(Maintenance(installation), "data-backups");

    internal static string PrepareProtected(string path)
    {
        var folder = ProtectedInstallDirectory.CheckLocation(path);
        if (!folder.Exists) ProtectedInstallDirectory.CreateProtected(folder);
        ProtectedInstallDirectory.Check(folder);
        return folder.FullName;
    }

    internal static string PrepareMaintenance(string installation) => PrepareProtected(Maintenance(installation));

    public static void Consolidate(string installation, Action<Action> asDesktop)
    {
        string maintenance = PrepareMaintenance(installation);
        string complete = Path.Combine(maintenance, "storage-layout-v1.json");
        string data = Path.Combine(installation, "data");
        string pending = Path.Combine(maintenance, "data-import-pending.json");
        if (File.Exists(complete))
        {
            ProtectedInstallDirectory.Check(new FileInfo(complete));
            return;
        }
        bool recoveredImport = false;
        if (File.Exists(pending))
        {
            ProtectedInstallDirectory.Check(new FileInfo(pending));
            if (new FileInfo(pending).Length > 128 ||
                JsonSerializer.Deserialize(File.ReadAllText(pending),InstalledStorageJsonContext.Default.String) is not { } previousId ||
                !Guid.TryParseExact(previousId, "N", out _))
                throw new IOException("无法验证数据收束的恢复记录。");
            string previousBackup = Path.Combine(Backups(installation), previousId);
            string previousStage = Path.Combine(maintenance, "data-import-" + previousId);
            if (!Directory.Exists(data) && Directory.Exists(previousBackup))
            {
                ProtectedInstallDirectory.Check(new DirectoryInfo(previousBackup), writableContents: true);
                Directory.Move(previousBackup, data);
            }
            else if (Directory.Exists(data) && !Directory.Exists(previousStage))
            {
                asDesktop(() => ValidateData(data));
                recoveredImport = true;
            }
            if (!recoveredImport) File.Delete(pending);
        }

        string? source = null;
        asDesktop(() => source = recoveredImport ? data : FindLegacyData(installation));
        if (source != null && !source.Equals(data, StringComparison.OrdinalIgnoreCase))
        {
            string id = Guid.NewGuid().ToString("N");
            string stageName = "data-import-" + id;
            string stage = PrepareProtected(Path.Combine(maintenance, stageName));
            if (stage.StartsWith(source + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
                throw new IOException("旧数据目录包含安装目录，无法安全复制；原目录已保留。");
            ProtectedInstallDirectory.EnableDataFolder(maintenance, stageName);
            asDesktop(() => { CopyVerified(source, stage); ValidateData(stage); });
            string backups = PrepareProtected(Backups(installation));
            File.WriteAllText(pending + ".tmp", JsonSerializer.Serialize(id,InstalledStorageJsonContext.Default.String));
            File.Move(pending + ".tmp", pending, overwrite: true);
            if (Directory.Exists(data))
            {
                ProtectedInstallDirectory.Check(new DirectoryInfo(data), writableContents: true);
                Directory.Move(data, Path.Combine(backups, id));
            }
            try { Directory.Move(stage, data); }
            catch
            {
                string backup = Path.Combine(backups, id);
                if (!Directory.Exists(data) && Directory.Exists(backup)) Directory.Move(backup, data);
                throw;
            }
        }
        else if (!Directory.Exists(data)) PrepareProtected(data);
        ProtectedInstallDirectory.EnableDataFolder(installation, "data");
        asDesktop(() =>
        {
            string marker = Path.Combine(data, DataMarker);
            if (!File.Exists(marker)) File.WriteAllText(marker, "{\"application\":\"OpenRevo.Native\",\"schema\":1}");
            ValidateData(data);
            string oldPanel = Path.Combine(Path.GetTempPath(), "OpenRevoNative", "diagnostics", "runtime");
            if (Directory.Exists(oldPanel))
            {
                string archive = Path.Combine(data, "diagnostics", "legacy-panel-" + Guid.NewGuid().ToString("N"));
                Directory.CreateDirectory(archive);
                CopyVerified(oldPanel, archive);
            }
        });

        // Old logs are copied, never moved or deleted. Do not import downloaded
        // executables: a new update must still use the normal verified download.
        string oldUpdates = installation + ".openrevo-updates";
        if (Directory.Exists(oldUpdates))
        {
            ProtectedInstallDirectory.Check(ProtectedInstallDirectory.CheckLocation(oldUpdates));
            string updates = PrepareProtected(Updates(installation));
            string archive = Path.Combine(updates, "legacy-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(archive);
            CopyVerified(oldUpdates, archive, logsOnly: true, protectedSource: true);
        }
        Finish();

        void Finish()
        {
            string temporary = complete + ".tmp";
            File.WriteAllText(temporary, "{\"schema\":1,\"data\":\"data\",\"updates\":\"maintenance/updates\"}");
            File.Move(temporary, complete, overwrite: true);
            if (File.Exists(pending)) File.Delete(pending);
        }
    }

    private static string? FindLegacyData(string installation)
    {
        string legacy = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "OpenRevoNative");
        string committed = legacy + ".location.json.committed";
        string? ReadPointer(string pointer)
        {
            if (!File.Exists(pointer)) return null;
            ValidatePath(pointer);
            if (new FileInfo(pointer).Length >= 8192 ||
                JsonSerializer.Deserialize(File.ReadAllText(pointer),InstalledStorageJsonContext.Default.String) is not { } selected ||
                !Path.IsPathFullyQualified(selected)) throw new IOException("无法验证旧数据位置。");
            selected = Path.TrimEndingDirectorySeparator(Path.GetFullPath(selected));
            ValidateData(selected);
            return selected;
        }
        if (ReadPointer(committed) is { } saved) return saved;
        string portable = Path.Combine(installation, "data");
        if (File.Exists(Path.Combine(portable, DataMarker))) { ValidateData(portable); return portable; }
        if (ReadPointer(legacy + ".location.json") is { } redirected) return redirected;
        if (File.Exists(Path.Combine(legacy, DataMarker))) { ValidateData(legacy); return legacy; }
        return null;
    }

    private static void ValidatePath(string path)
    {
        for (FileSystemInfo? item = Directory.Exists(path) ? new DirectoryInfo(path) : new FileInfo(path); item != null;
            item = item is DirectoryInfo folder ? folder.Parent : ((FileInfo)item).Directory)
            if ((item.Exists && (item.Attributes & FileAttributes.ReparsePoint) != 0))
                throw new IOException("旧数据包含链接：" + item.FullName);
    }

    private static void ValidateData(string directory)
    {
        ValidatePath(directory);
        string path = Path.Combine(directory, DataMarker);
        ValidatePath(path);
        if (!File.Exists(path) || new FileInfo(path).Length > 4096) throw new IOException("旧数据缺少有效的应用标记。");
        using var doc = JsonDocument.Parse(File.ReadAllText(path));
        if (doc.RootElement.GetProperty("application").GetString() != "OpenRevo.Native" ||
            doc.RootElement.GetProperty("schema").GetInt32() != 1) throw new IOException("旧数据不属于本版控制台。");
    }

    private static void CopyVerified(string source, string destination, bool logsOnly = false, bool protectedSource = false)
    {
        long bytes = 0;
        int count = 0;
        Copy(source, destination);
        void Copy(string from, string to)
        {
            ValidatePath(from);
            foreach (var entry in new DirectoryInfo(from).EnumerateFileSystemInfos())
            {
                if (++count > 20000) throw new IOException("旧数据超过迁移边界（512 MiB / 20000 项）。");
                if ((entry.Attributes & FileAttributes.ReparsePoint) != 0) throw new IOException("旧数据包含链接：" + entry.FullName);
                if (protectedSource) ProtectedInstallDirectory.Check(entry);
                string target = Path.Combine(to, entry.Name);
                if (entry is DirectoryInfo)
                {
                    Directory.CreateDirectory(target);
                    Copy(entry.FullName, target);
                }
                else if (!logsOnly || entry.Name.EndsWith(".log", StringComparison.OrdinalIgnoreCase) ||
                    entry.Name.EndsWith(".txt", StringComparison.OrdinalIgnoreCase))
                {
                    using var original = new FileStream(entry.FullName, FileMode.Open, FileAccess.Read,
                        logsOnly ? FileShare.ReadWrite | FileShare.Delete : FileShare.Read);
                    long length = original.Length;
                    bytes += length;
                    if (bytes > 512L * 1024 * 1024) throw new IOException("旧数据超过迁移边界（512 MiB / 20000 项）。");
                    using var digest = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
                    using (var output = new FileStream(target, FileMode.CreateNew, FileAccess.Write, FileShare.None))
                    {
                        byte[] buffer = new byte[65536];
                        while (length > 0)
                        {
                            int read = original.Read(buffer, 0, (int)Math.Min(buffer.Length, length));
                            if (read == 0) throw new IOException("旧数据在复制期间发生变化。");
                            output.Write(buffer, 0, read);
                            digest.AppendData(buffer, 0, read);
                            length -= read;
                        }
                    }
                    using var copied = File.OpenRead(target);
                    if (!SHA256.HashData(copied).SequenceEqual(digest.GetHashAndReset())) throw new IOException("旧数据复制校验失败，原目录已保留。");
                }
            }
        }
    }
}
