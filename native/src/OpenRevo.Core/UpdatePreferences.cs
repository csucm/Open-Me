using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace OpenRevo.Core;

public sealed record UpdatePreferences(bool AutoCheck = false, DateTimeOffset? LastChecked = null,
    string? LastShownTag = null);

// This file belongs to the on-demand updater. It travels with the existing data directory.
public static class UpdatePreferenceStore
{
    public static UpdatePreferences Edit(string directory, Func<UpdatePreferences, UpdatePreferences>? change)
    {
        string root = UserDataStore.ValidateDirectory(directory);
        string path = Path.Combine(root, "update-preferences.json");
        string key = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(path.ToUpperInvariant())));
        using var mutex = new Mutex(false, "Local\\OpenRevo.UpdatePreferences." + key);
        bool acquired;
        try { acquired = mutex.WaitOne(TimeSpan.FromSeconds(3)); }
        catch (AbandonedMutexException) { acquired = true; }
        if (!acquired) throw new IOException("更新设置正在保存，请稍后重试。");
        try
        {
            var value = new UpdatePreferences();
            var file = new FileInfo(path);
            if (file.Exists)
            {
                if (file.Length > 4096 || (file.Attributes & FileAttributes.ReparsePoint) != 0)
                    throw new IOException("更新设置文件无效。");
                value = JsonSerializer.Deserialize(File.ReadAllText(path),PreferenceJsonContext.Default.UpdatePreferences)
                    ?? throw new IOException("更新设置文件为空。");
            }
            if (change == null) return value;
            var next = change(value);
            if (next.LastShownTag?.Length > 128) throw new IOException("更新标识超过长度限制。");
            Directory.CreateDirectory(root);
            AtomicPreferenceFile.Write(path, JsonSerializer.Serialize(next,PreferenceJsonContext.Default.UpdatePreferences));
            return next;
        }
        finally { mutex.ReleaseMutex(); }
    }
}
