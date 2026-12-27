// Open-Revo 0.7.4 ProtectedInstallDirectory policy adapted for the OpenMe payload.
using Microsoft.Win32;
using System;
using System.IO;
using System.Linq;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text.RegularExpressions;

internal static class InstallLocation {
    const string Acl="O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;GRGX;;;BU)(A;OICI;RC;;;OW)";
    static readonly string[] Trusted={"S-1-5-18","S-1-5-32-544","S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"};
    static void Require(bool ok) { if(!ok)throw new IOException("安装位置未通过检查。"); }
    internal static bool Ordinary(string path) {
        return !String.IsNullOrEmpty(path) && path.Length<=170 &&
            Regex.IsMatch(path,@"^[A-Za-z]:\\") &&
            path.Substring(3).Split('\\').All(p=>p.Length!=0 && p.TrimEnd(' ','.')==p &&
                p.IndexOfAny(Path.GetInvalidFileNameChars())<0 && p.IndexOfAny(new[]{'%','$'})<0 &&
                !Regex.IsMatch(p,@"^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\.|$)",RegexOptions.IgnoreCase));
    }
    internal static bool Owned(string value,string sid) {
        return Regex.IsMatch(value,@"\A"+Regex.Escape(sid)+@"\n[a-f0-9]{32}\z");
    }
    internal static bool Registered(string path) {
        return Ordinary(path) && String.Equals(path,
            Registry.GetValue(@"HKEY_LOCAL_MACHINE\SOFTWARE\OpenMe","InstallRoot",null) as string,
            StringComparison.OrdinalIgnoreCase);
    }
    static void Check(FileSystemInfo item,bool volume) {
        Require((File.GetAttributes(item.FullName)&FileAttributes.ReparsePoint)==0);
        const AccessControlSections parts=AccessControlSections.Owner|AccessControlSections.Access;
        var dir=item as DirectoryInfo;
        FileSystemSecurity sd=dir==null?(FileSystemSecurity)((FileInfo)item).GetAccessControl(parts):dir.GetAccessControl(parts);
        var rules=sd.GetAccessRules(true,true,typeof(SecurityIdentifier)).Cast<FileSystemAccessRule>()
            .Where(r=>r.AccessControlType==AccessControlType.Allow && (r.PropagationFlags&PropagationFlags.InheritOnly)==0).ToArray();
        Require(Trusted.Contains(sd.GetOwner(typeof(SecurityIdentifier)).Value) ||
            rules.Any(r=>r.IdentityReference.Value=="S-1-3-4"));
        int forbidden=0x10000000 | (int)(FileSystemRights.ChangePermissions|FileSystemRights.TakeOwnership|FileSystemRights.DeleteSubdirectoriesAndFiles);
        if(!volume)forbidden|=0x40000000 | (int)(FileSystemRights.Delete|FileSystemRights.Write);
        Require(!rules.Any(r=>!Trusted.Contains(r.IdentityReference.Value) && ((int)r.FileSystemRights & forbidden)!=0));
    }
    static DirectoryInfo Location(string path) {
        Require(Ordinary(path));
        var dir=new DirectoryInfo(path);
        var drive=new DriveInfo(dir.Root.FullName);
        Require(drive.DriveType==DriveType.Fixed && drive.DriveFormat=="NTFS");
        for(var p=dir.Parent;p!=null;p=p.Parent)Check(p,p.Parent==null);
        return dir;
    }
    static void Tree(DirectoryInfo dir) {
        Check(dir,false);
        foreach(var file in dir.EnumerateFileSystemInfos()) {
            if(file is DirectoryInfo)Tree((DirectoryInfo)file);
            else Check(file,false);
        }
    }
    internal static bool FreshContents(DirectoryInfo dir) {
        return dir.EnumerateFileSystemInfos().All(file=>file is DirectoryInfo && file.Name=="state" &&
            (file.Attributes & FileAttributes.ReparsePoint)==0);
    }
    internal static void Verify(string path) {
        var dir=Location(path);
        Check(dir,false);
        Check(new FileInfo(Path.Combine(path,"OpenMe.exe")),false);
        Check(new FileInfo(Path.Combine(path,"OpenMe.Update.exe")),false);
        Tree(new DirectoryInfo(Path.Combine(path,"Runtime")));
        var dirRuntime=Path.Combine(path,"Runtime");
        Require(Directory.GetFileSystemEntries(dirRuntime).Length==4 &&
            Upgrade.Runtime.Select(n=>Upgrade.Hash(Path.Combine(dirRuntime,n))).SequenceEqual(Package.RuntimeHashes));
    }
    internal static void Finish(string path,string sid,bool committed) {
        Require(new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator));
        Require(Registered(path));
        var dir=Location(path);
        Check(dir,false);
        var backup=new DirectoryInfo(Path.Combine(path,".OpenMe-rollback-"+Package.Build));
        Tree(backup);
        Require(Owned(File.ReadAllText(Path.Combine(backup.FullName,"launch-owner.txt")),sid));
        if(committed) {
            Verify(path);
            Require(File.ReadAllText(Path.Combine(path,"launch-owner.txt"))==sid+"\n"+Package.Build);
        }
        Upgrade.Finish(path,committed);
        if(committed) Upgrade.Collect(path);
    }
    internal static void Prepare(string path,string sid) {
        Require(new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator));
        var dir=Location(path);
        var existing=Registry.GetValue(@"HKEY_LOCAL_MACHINE\SOFTWARE\OpenMe","InstallRoot",null) as string;
        Require(existing==null || Registered(path));
        if(!dir.Exists) {
            var sd=new DirectorySecurity();
            sd.SetSecurityDescriptorSddlForm(Acl);
            dir.Create(sd);
        }
        dir.Refresh();
        Check(dir,false);
        var marker=Path.Combine(path,"launch-owner.txt");
        if(File.Exists(marker)) {
            Require(Registered(path) && Owned(File.ReadAllText(marker),sid));
            Tree(dir);
            var previous=File.ReadAllText(marker).Split('\n')[1];
            // Never claim an unrelated Runtime directory during migration.
            if(Directory.Exists(Path.Combine(path,previous,"candidate")))
                Require(!Directory.Exists(Path.Combine(path,"Runtime")));
            Upgrade.Preserve(path);
        } else {
            Require(FreshContents(dir));
            Tree(dir);
        }
    }
}
