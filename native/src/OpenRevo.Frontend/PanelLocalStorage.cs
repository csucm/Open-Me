namespace OpenRevo.ResidentProtocol;

// Fixed installation-relative diagnostic data, independent of preferences or
// environment overrides. Matches the original RC-109 no-reparse boundary.
public static class PanelLocalStorage
{
    public static string DiagnosticFile(string name)
    {
        if(Path.GetFileName(name)!=name||name.IndexOfAny(Path.GetInvalidFileNameChars())>=0)throw new ArgumentException("Invalid diagnostic name.");
        string folder=Path.GetFullPath(Path.Combine(AppContext.BaseDirectory,"..","data","diagnostics"));
        for(var item=new DirectoryInfo(folder);item!=null;item=item.Parent)
            if(item.Exists&&(item.Attributes&FileAttributes.ReparsePoint)!=0)throw new IOException("Diagnostic directory contains a reparse point.");
        Directory.CreateDirectory(folder);
        string path=Path.Combine(folder,name);
        if(File.Exists(path)&&(File.GetAttributes(path)&FileAttributes.ReparsePoint)!=0)throw new IOException("Diagnostic file is a link.");
        return path;
    }
}
