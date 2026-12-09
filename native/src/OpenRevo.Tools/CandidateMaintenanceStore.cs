using OpenRevo.Core;

// Private Tools context supplied by the authenticated resident parent, never a panel DTO.
internal static class CandidateMaintenanceStore
{
    internal static string Validate(string installation, string directory)
    {
        // GetFullPath removes these components, so check the supplied context first.
        if (directory.Split(new[] { '\\', '/' }).Any(component => component is "." or ".."))
            throw new IOException("候选数据目录不得包含相对分量。");
        string root = UserDataStore.ValidateDirectory(installation);
        string path = UserDataStore.ValidateDirectory(directory);
        string fallback = Path.Combine(root, "resident-data");
        string storage = Path.Combine(root, "resident-storage") + Path.DirectorySeparatorChar;
        if (!path.Equals(fallback, StringComparison.OrdinalIgnoreCase) &&
            !path.StartsWith(storage, StringComparison.OrdinalIgnoreCase))
            throw new IOException("候选数据目录超出本次 Core 的允许根。");

        // Require the existing chain itself, including links that Exists could hide.
        for (var entry = new DirectoryInfo(path); entry != null; entry = entry.Parent)
        {
            var attributes = File.GetAttributes(entry.FullName);
            if ((attributes & FileAttributes.Directory) == 0 || (attributes & FileAttributes.ReparsePoint) != 0)
                throw new IOException("候选数据目录必须是普通目录且不能包含重解析点。");
        }
        UserDataStore.ValidateManaged(path);
        return path;
    }

    internal static void CheckPreferences(string directory)
    {
        // Enumerating the literal entry also finds dangling links; File.Exists does not.
        foreach (string entry in Directory.EnumerateFileSystemEntries(directory, "system-settings.json"))
        {
            var attributes = File.GetAttributes(entry);
            if ((attributes & (FileAttributes.ReparsePoint | FileAttributes.Directory)) != 0)
                throw new IOException("隔离候选日志设置必须是普通文件，不能通过链接访问其他目录。");
        }
    }
}
