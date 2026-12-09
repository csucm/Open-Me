// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using OpenRevo.Frontend.Presentation;
using System.Text.Json;

namespace OpenRevo.Native.ResidentSupport;
public static class DiagnosticDirectory
{
    public static string ValidateDirectory(string directory)
    {
        if (!Path.IsPathFullyQualified(directory))
            throw new ArgumentException("请选择绝对路径。");
        string path = Path.GetFullPath(directory).TrimEnd(Path.DirectorySeparatorChar);
        if (path.Length <= Path.GetPathRoot(path)!.Length || new DirectoryInfo(path).Parent == null)
            throw new ArgumentException("不能使用磁盘根目录。");
        for (var d = new DirectoryInfo(path); d != null; d = d.Parent)
            if (d.Exists && (d.Attributes & FileAttributes.ReparsePoint) != 0)
                throw new IOException("存储目录不能包含链接或重解析点。");
        return path;
    }
}
