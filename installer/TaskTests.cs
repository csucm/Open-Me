using System;
using System.Xml.Linq;
using System.Threading;
using System.IO;
using System.IO.Pipes;
using System.Linq;
internal static class TaskTests {
    static void Check(bool value) { if(!value) throw new Exception("Unexpected task acceptance"); }
    public static void Main() {
        UpgradeTests();
        foreach(string path in new[]{@"D:\OpenMe",@"E:\应用 程序\OpenMe",@"C:\Program Files\OpenMe"})Check(InstallLocation.Ordinary(path));
        foreach(string path in new[]{@"D:\",@"\\server\share",@"D:\..\foo",@"X:\%VAR%",@"D:\NUL",@"D:\link:stream",@"D:\foo."})Check(!InstallLocation.Ordinary(path));
        Check(InstallLocation.Owned("abc\n"+Package.Build,"abc"));
        Check(!InstallLocation.Owned("abc\n"+Package.Build,"def"));
        Check(Launcher.StartupMessage(40).Contains("占用"));
        Check(Launcher.StartupMessage(41).Contains("档位") && !Launcher.StartupMessage(41).Contains("占用"));
        Check(Launcher.StartupMessage(61).Contains("面板显示"));
        Check(Launcher.StartupMessage(42).Contains("配置"));
        Check(Launcher.StartupMessage(1).Contains("代码 1") && !Launcher.StartupMessage(1).Contains("占用"));
        var messages=new System.Collections.Generic.HashSet<string>();
        for(int code=40;code<=67;code++) {
            string msg=Launcher.StartupMessage(code);
            Check(messages.Add(msg) && !msg.Contains("错误代码"));
        }
        LoginTests();
        using(var exited=new ManualResetEvent(false))
        using(var ready=new ManualResetEvent(false))
        using(var missing=new ManualResetEvent(false)) {
            Func<int,int> result=code=>Launcher.WaitStartup(exited,ready,missing,()=>code,0);
            Check(result(0)==62);
            missing.Set();
            Check(result(0)==61);
            missing.Reset();
            ready.Set();
            Check(result(52)==0);
            exited.Set();
            Check(result(0)==0);
            for(int code=40;code<=60;code++) Check(result(code)==code);
        }
        Console.WriteLine("S40-S67 mapping, login check, child binding, exit precedence, wake, resident, panel and timeout checks passed");
        Console.WriteLine("Install location, account and startup error mapping checks passed");
        foreach(bool login in new[]{true,false}) {
            string xml=Launcher.Definition(login);
            Check(Launcher.Matches(xml,login));
            Check(!Launcher.Matches(xml,!login));
            Check(!Launcher.Matches(xml.Replace("OpenMe.exe","Other.exe"),login));
            Check(!Launcher.Matches(xml.Replace("--scheduled-","--unknown-"),login));
            Check(!Launcher.Matches(xml.Replace("HighestAvailable","LeastPrivilege"),login));
            Check(!Launcher.Matches(xml.Replace("InteractiveToken","Password"),login));
            if(login)Check(!Launcher.Matches(xml.Replace("PT3S","PT0S"),true));
            Console.WriteLine((login?"logon":"open")+" task XML checks passed");
        }
    }
    static void LoginTests() {
        int reads=0;
        Check(Launcher.CheckLogin(()=>{ reads++; return true; },5000)==0 && reads==1);
        Check(Launcher.CheckLogin(()=>false,5000)==63);
        Check(Launcher.CheckLogin(()=>{ throw new InvalidOperationException(); },5000)==45);
        Check(Launcher.CheckLogin(()=>{ throw new IOException(); },5000)==66);
        using(var release=new ManualResetEvent(false))
        using(var done=new ManualResetEvent(false)) {
            Check(Launcher.CheckLogin(()=>{release.WaitOne();done.Set();return true;},10)==64);
            release.Set();
            Check(done.WaitOne(5000));
        }
        // Test-only names. No task registration, installed images or Core.
        int pid=System.Diagnostics.Process.GetCurrentProcess().Id;
        foreach(bool exact in new[]{true,false}) {
            string name="TaskTests-"+Guid.NewGuid().ToString("N");
            using(var pipe=Launcher.LoginPipe(name))
            using(var exited=new ManualResetEvent(false))
            using(var client=new NamedPipeClientStream(".",name,PipeDirection.InOut,
                     PipeOptions.Asynchronous,System.Security.Principal.TokenImpersonationLevel.Identification)) {
                client.Connect(3000);
                int status=Launcher.ConfirmChild(pipe,exited,()=>40,exact?pid:pid+1,3000);
                Check(status==(exact?0:67));
                if(!exact) continue;
                using(var reader=new BinaryReader(client)) {
                    var expected="logon-v1/"+Package.Build+"/"+pid;
                    Check(reader.ReadInt32()==expected.Length);
                    Check(System.Text.Encoding.ASCII.GetString(reader.ReadBytes(expected.Length))==expected);
                }
            }
        }
        using(var pipe=Launcher.LoginPipe("TaskTests-"+Guid.NewGuid().ToString("N")))
        using(var exited=new ManualResetEvent(true)) {
            Check(Launcher.ConfirmChild(pipe,exited,()=>44,pid,3000)==44);
        }
        using(var pipe=Launcher.LoginPipe("TaskTests-"+Guid.NewGuid().ToString("N")))
        using(var exited=new ManualResetEvent(false)) {
            Check(Launcher.ConfirmChild(pipe,exited,()=>0,pid,10)==67);
        }
    }
    static void UpgradeTests() {
        var root=Path.Combine(Path.GetTempPath(),"OpenMe-upgrade-"+Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        Check(InstallLocation.FreshContents(new DirectoryInfo(root)));
        var config=Path.Combine(root,"state","prefs.json");
        Directory.CreateDirectory(Path.GetDirectoryName(config));
        File.WriteAllText(config,"personal");
        Check(InstallLocation.FreshContents(new DirectoryInfo(root)));
        var runtime=Directory.CreateDirectory(Path.Combine(root,"Runtime")).FullName;
        Check(!InstallLocation.FreshContents(new DirectoryInfo(root)));
        var files=new[]{"OpenMe.exe","OpenMe.Update.exe","launch-owner.txt"}
            .Concat(Upgrade.Runtime.Select(n=>Path.Combine("Runtime",n))).Select(n=>Path.Combine(root,n)).ToArray();
        foreach(var file in files)File.WriteAllText(file,"old");
        Upgrade.Preserve(root);
        foreach(var file in files)File.WriteAllText(file,"new");
        Upgrade.Finish(root,false);
        Check(files.All(p=>File.ReadAllText(p)=="old"));
        Upgrade.Preserve(root);
        foreach(var file in files)File.WriteAllText(file,"new");
        Upgrade.Finish(root,true);
        Check(files.All(p=>File.ReadAllText(p)=="new"));
        var id=new string('a',32);
        var old=Directory.CreateDirectory(Path.Combine(root,id,"candidate")).FullName;
        foreach(var n in Upgrade.Legacy)File.WriteAllText(Path.Combine(old,n),n);
        var record=new[]{id}.Concat(Upgrade.Legacy.Select(n=>Upgrade.Hash(Path.Combine(old,n)))).ToArray();
        Check(!Upgrade.Retire(root,new[]{"..","1","2","3","4"}));
        var extra=Path.Combine(old,"other.txt");
        File.WriteAllText(extra,"keep");
        Check(!Upgrade.Retire(root,record) && File.Exists(extra));
        File.Delete(extra);
        var first=Path.Combine(old,Upgrade.Legacy[0]);
        File.WriteAllText(first,"changed");
        Check(!Upgrade.Retire(root,record) && Directory.GetFiles(old).Length==4);
        File.WriteAllText(first,Upgrade.Legacy[0]);
        using(var held=File.OpenRead(Path.Combine(old,Upgrade.Legacy[3]))) {
            try { Upgrade.Retire(root,record); Check(false); }
            catch(IOException) { Check(Directory.GetFiles(old).Length==4); }
        }
        Upgrade.Collect(root);
        Check(Directory.Exists(old));
        Check(Upgrade.Retire(root,record) && !Directory.Exists(old));
        Check(File.ReadAllText(config)=="personal");
        File.Delete(config);
        Directory.Delete(Path.GetDirectoryName(config));
        foreach(var file in files)File.Delete(file);
        Directory.Delete(runtime);
        Directory.Delete(root);
        Console.WriteLine("Upgrade rollback, commit, protected settings, foreign, changed and exact legacy groups passed");
    }
}
