using System;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Security.Cryptography;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

// Runs only under Setup, after the directory and the installing account
// have been checked. No recursion, wildcard deletion or paths from manifests.
internal static class Upgrade {
    internal static readonly string[] Runtime={"OpenMe.UI.exe","OpenMe.Core.exe","pair.sha256","manifest.json"};
    static readonly string[] RootFiles={"OpenMe.exe","OpenMe.Update.exe","launch-owner.txt"};
    internal static readonly string[] Legacy={"openme-ui.exe","RevoCore.exe","openme-pair.sha256","single-ui.json"};
    [StructLayout(LayoutKind.Sequential)]
    struct Info {
        public uint Attributes, CreationLow, CreationHigh, AccessLow, AccessHigh, WriteLow, WriteHigh;
        public uint Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow;
    }
    [DllImport("kernel32.dll")]
    static extern bool GetFileInformationByHandle(SafeFileHandle handle, out Info info);
    static void Require(bool ok) { if(!ok) throw new IOException("安装文件不完整或无法安全处理，原文件已保留。"); }
    static bool Plain(string path) { return (File.GetAttributes(path)&FileAttributes.ReparsePoint)==0; }
    internal static string Hash(string path) {
        Require(Plain(path));
        using(var f=new FileStream(path,FileMode.Open,FileAccess.Read,FileShare.Read))
        using(var hash=SHA256.Create()) {
            Info info;
            Require(GetFileInformationByHandle(f.SafeFileHandle,out info) && info.Links==1 && f.Length<=64L*1024*1024);
            return BitConverter.ToString(hash.ComputeHash(f)).Replace("-","");
        }
    }
    static bool Exact(string dir,string[] expected) {
        return Directory.Exists(dir) && Plain(dir) &&
            Directory.GetFileSystemEntries(dir).Select(Path.GetFileName).OrderBy(x=>x,StringComparer.Ordinal)
                .SequenceEqual(expected.OrderBy(x=>x,StringComparer.Ordinal));
    }
    internal static bool Retire(string root,string[] record) {
        if(record.Length!=5 || !System.Text.RegularExpressions.Regex.IsMatch(record[0],@"\A[a-f0-9]{32}\z"))return false;
        var group=Path.Combine(root,record[0]);
        var dir=Path.Combine(group,"candidate");
        if(!Exact(group,new[]{"candidate"}) || !Exact(dir,Legacy))return false;
        for(int i=0;i<Legacy.Length;i++) {
            string path=Path.Combine(dir,Legacy[i]);
            if(Hash(path)!=record[i+1])return false;
            // Reject a group still in use before deleting its first file.
            using(var check=new FileStream(path,FileMode.Open,FileAccess.Read,FileShare.None)) {}
        }
        foreach(string name in Legacy)File.Delete(Path.Combine(dir,name));
        Directory.Delete(dir,false);
        Directory.Delete(group,false);
        return true;
    }
    internal static void Collect(string root) {
        using(var input=Assembly.GetExecutingAssembly().GetManifestResourceStream("LegacyPackages.txt"))
        using(var r=new StreamReader(input)) {
            string line;
            while((line=r.ReadLine())!=null) {
                try { Retire(root,line.Split(' ')); }
                catch(IOException) { /* A locked or changed group stays in place. */ }
                catch(UnauthorizedAccessException) {}
            }
        }
    }
    static string Backup(string root) { return Path.Combine(root,".OpenMe-rollback-"+Package.Build); }
    static string[] Targets() {
        return RootFiles.Concat(Runtime.Select(n=>Path.Combine("Runtime",n))).ToArray();
    }
    internal static void Preserve(string root) {
        var dir=Backup(root);
        Require(!Directory.Exists(dir) && !File.Exists(dir));
        var runtime=Path.Combine(root,"Runtime");
        if(Directory.Exists(runtime)) {
            Require(Plain(runtime));
            Require(Directory.GetFileSystemEntries(runtime).All(p=>Runtime.Contains(Path.GetFileName(p)) && File.Exists(p)));
        }
        var files=Targets().Where(n=>File.Exists(Path.Combine(root,n))).ToArray();
        var sums=files.Select(n=>Hash(Path.Combine(root,n))).ToArray();
        Directory.CreateDirectory(dir);
        try {
            for(int i=0;i<files.Length;i++) {
                var dst=Path.Combine(dir,Path.GetFileName(files[i]));
                File.Copy(Path.Combine(root,files[i]),dst,false);
                Require(Hash(dst)==sums[i]);
            }
            File.WriteAllLines(Path.Combine(dir,"saved.txt"),files.Select((n,i)=>sums[i]+" "+n));
        } catch {
            foreach(var n in files) File.Delete(Path.Combine(dir,Path.GetFileName(n)));
            File.Delete(Path.Combine(dir,"saved.txt"));
            Directory.Delete(dir,false);
            throw;
        }
    }
    internal static void Finish(string root,bool committed) {
        var dir=Backup(root);
        Require(Directory.Exists(dir) && Plain(dir));
        var list=Path.Combine(dir,"saved.txt");
        Require(Plain(list));
        var entries=File.ReadAllLines(list).Select(l=>l.Split(' ')).ToArray();
        var allowed=Targets();
        Require(entries.All(e=>e.Length==2 && allowed.Contains(e[1])));
        var names=entries.Select(e=>Path.GetFileName(e[1])).ToArray();
        Require(Exact(dir,names.Concat(new[]{"saved.txt"}).ToArray()));
        foreach(var e in entries)Require(Hash(Path.Combine(dir,Path.GetFileName(e[1])))==e[0]);
        if(!committed) {
            var runtime=Path.Combine(root,"Runtime");
            if(Directory.Exists(runtime))Require(Plain(runtime));
            for(int i=0;i<Runtime.Length;i++) {
                var file=Path.Combine(runtime,Runtime[i]);
                if(!names.Contains(Runtime[i]) && File.Exists(file) && Hash(file)==Package.RuntimeHashes[i])
                    File.Delete(file);
            }
            if(Directory.Exists(runtime) && Directory.GetFileSystemEntries(runtime).Length==0)
                Directory.Delete(runtime,false);
            // Restore the entry point last. Never follow links or truncate a linked file.
            foreach(var e in entries.Reverse()) {
                var dst=Path.Combine(root,e[1]);
                if(File.Exists(dst) && Hash(dst)==e[0])continue;
                Directory.CreateDirectory(Path.GetDirectoryName(dst));
                var source=Path.Combine(dir,Path.GetFileName(dst));
                if(File.Exists(dst))File.Delete(dst);
                File.Copy(source,dst,false);
                Require(Hash(dst)==e[0]);
            }
        }
        foreach(var n in names) File.Delete(Path.Combine(dir,n));
        File.Delete(list);
        Directory.Delete(dir,false);
    }
}
