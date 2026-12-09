// Short-lived installed file/update tools. Never constructs a hardware runtime or sensor reader.
using System.Buffers.Binary;
using System.Diagnostics;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using Microsoft.Win32.SafeHandles;
using OpenRevo.Core;
using OpenRevo.ResidentProtocol;
internal static class Program
{
    private static readonly string PublicReleaseVersion = typeof(Program).Assembly.GetCustomAttributes<AssemblyMetadataAttribute>()
        .Single(value => value.Key == "PublicReleaseVersion").Value ?? throw new InvalidOperationException("缺少公开发布版本。");
    private static readonly JsonSerializerOptions Json = new() { MaxDepth = 32, UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow, AllowDuplicateProperties = false, RespectRequiredConstructorParameters = true };
    private sealed record Request(string Operation, JsonElement Payload);
    private static readonly SemaphoreSlim writes = new(1,1);
    private static Stream? output;
    [STAThread]
    private static int Main(string[] args) => Run(args).GetAwaiter().GetResult();
    private static async Task<int> Run(string[] args)
    {
        Stream? stdout = null;
        string stage = "验证辅助进程身份";
        try
        {
            if(args is not ["--native-tools",var id]||!int.TryParse(id,out int parentId))return 2;
            using var input=Console.OpenStandardInput(); stdout=Console.OpenStandardOutput(); output=stdout;
            using var parent=RequireParent(parentId);
            stage = "读取辅助请求";
            var request=await Read(input);
            string installation=Path.TrimEndingDirectorySeparator(AppContext.BaseDirectory);
            bool candidate=request.Operation=="candidate-maintenance";
            PanelMaintenanceRequest? maintenance=null;
            if(request.Operation is "maintenance" or "candidate-maintenance")
            {
                maintenance=request.Payload.GetProperty("Request").Deserialize<PanelMaintenanceRequest>(Json)??throw new IOException("缺少维护请求。");
                if(!maintenance.Valid)throw new IOException("维护参数无效。");
                if(candidate&&maintenance.Action is not (PanelMaintenanceAction.Read or PanelMaintenanceAction.OpenDiagnostics or PanelMaintenanceAction.ReadReport or PanelMaintenanceAction.SetLogging))
                    throw new IOException("隔离候选仅开放本目录的只读与日志诊断。");
            }
            stage = "验证安装目录";
            if(!candidate)StartupRegistration.ValidateResidentInstallation(installation);
            // Validate/resolve exactly the current desktop user's existing data ownership.
            stage = "获取当前桌面令牌";
            using var desktop=await OpenDesktop(request.Operation == "context");
            stage = "执行辅助操作 " + request.Operation;
            T Desktop<T>(Func<T> work)=>WindowsIdentity.RunImpersonated(desktop,work);
            if(request.Operation=="context")
            {
                UserDataStore.RecoverInstalledPortableReset(installation);
                InstalledStorage.Consolidate(installation, work => Desktop(() => { work(); return true; }));
                string source=Desktop(()=>{UserDataStore.EnsureMarker();return AppData.DirectoryPath;});
                await Write(new { Done=true,Context=new { Installed=true,DataDirectory=source,DiagnosticsDirectory=Path.Combine(source,"diagnostics"),MigrationRoot=Path.GetDirectoryName(AppData.DefaultDirectoryPath)!,DebugAvailable=true,LogLevel=SystemPreferences.Load(source).LogLevel,LogFilter=SystemPreferences.Load(source).LogFilter } });
                return 0;
            }
            string directory=candidate
                ?Desktop(()=>CandidateMaintenanceStore.Validate(installation,request.Payload.GetProperty("CandidateDataDirectory").GetString()??throw new IOException("缺少候选数据上下文。")))
                :Desktop(()=>AppData.DirectoryPath);
            if(maintenance != null)
            {
                var r=maintenance;
                string diagnostics=UserDataStore.ValidateDirectory(candidate?Path.Combine(installation,"data","diagnostics"):Path.Combine(directory,"diagnostics"));
                string collected=UserDataStore.ValidateDirectory(Path.Combine(directory,"diagnostics"));
                var prefs=Desktop(()=>{if(candidate)CandidateMaintenanceStore.CheckPreferences(directory);return SystemPreferences.Load(directory);});
                PanelMaintenanceSnapshot Settings()=>new(directory,diagnostics,candidate?"":Path.GetDirectoryName(AppData.DefaultDirectoryPath)!,true,prefs.LogLevel,prefs.LogFilter,false);
                PanelMaintenanceReply reply;
                switch(r.Action)
                {
                    case PanelMaintenanceAction.Read:reply=new(Settings());break;
                    case PanelMaintenanceAction.OpenData:
                    case PanelMaintenanceAction.OpenDiagnostics:
                        string folder=Desktop(()=>{string p=UserDataStore.ValidateDirectory(r.Action==PanelMaintenanceAction.OpenData?directory:diagnostics);Directory.CreateDirectory(p);return p;});reply=new(Settings(),folder);break;
                    case PanelMaintenanceAction.ReadReport:
                        // Native owner supplies its own state. The tool only collects/scrubs existing logs.
                        var report=JsonSerializer.SerializeToNode(new { diagnosticsSchema=6,exportedAt=DateTimeOffset.UtcNow,host="OpenRevo.NativeCore",protocol=PanelProtocol.Revision,
                            toolsAssemblyVersion=typeof(Program).Assembly.GetName().Version?.ToString(),state=request.Payload.GetProperty("Snapshot"),logs=Desktop(()=>DiagnosticLog.Collect(collected,includeSharedTemp:false)) })!;
                        DiagnosticLog.SanitizeReport(report);string content=report.ToJsonString(new(){WriteIndented=true});if(Encoding.UTF8.GetByteCount(content)>6*1024*1024)throw new IOException("诊断报告超过边界。");reply=new(Report:content);break;
                    case PanelMaintenanceAction.PrepareMigration:
                    case PanelMaintenanceAction.Migrate:
                        throw new IOException("数据固定保存在安装目录的 data 子目录，不再支持单独迁移。");
                    case PanelMaintenanceAction.Reset:
                        string backup=directory.Equals(Path.Combine(installation,"data"),StringComparison.OrdinalIgnoreCase)?UserDataStore.ResetInstalledPortable(installation):Desktop(()=>UserDataStore.Reset(UserDataStore.ValidateInstalledDataLocation(directory,installation)));
                        reply=new(Directory:backup,ExitRequired:true);break;
                    case PanelMaintenanceAction.SetLogging:
                        prefs=prefs with{LogLevel=r.LogLevel!.Value,LogFilter=r.LogFilter!};
                        Desktop(()=>{if(candidate){CandidateMaintenanceStore.Validate(installation,directory);CandidateMaintenanceStore.CheckPreferences(directory);}prefs.Save(directory);return true;});
                        reply=new(Settings());break;
                    default:throw new IOException("当前会话未启用额外调试日志选项。");
                }
                await Write(new { Done=true,Outcome=r.Action is PanelMaintenanceAction.Migrate or PanelMaintenanceAction.Reset or PanelMaintenanceAction.SetLogging?9:1,Maintenance=reply });return 0;
            }
            if(request.Operation=="startup")
            {
                var r=request.Payload.Deserialize<PanelApplicationRequest>(Json)??throw new IOException("缺少启动请求。");if(!r.Valid||r.Action is not (PanelApplicationAction.ReadStartup or PanelApplicationAction.SetStartup))throw new IOException("无效启动操作。");
                bool enabled=r.Action==PanelApplicationAction.ReadStartup?StartupRegistration.ReadResidentLogon(installation):StartupRegistration.SetResidentLogon(installation,r.Enabled!.Value);
                await Write(new { Done=true,Outcome=r.Action==PanelApplicationAction.ReadStartup?1:2,Application=new PanelApplicationReply(StartupAvailable:true,StartupEnabled:enabled) });return 0;
            }
            if(request.Operation=="update-directory")
            {await Write(new { Done=true,Outcome=1,Application=new PanelApplicationReply(Directory:StartupRegistration.PrepareResidentUpdateCache(installation)) });return 0;}
            if (request.Operation == "update-preferences")
            {
                var edit = request.Payload.Deserialize<PanelApplicationRequest>(Json) ?? throw new IOException("缺少更新设置请求。");
                if (!edit.Valid || edit.Action is not (PanelApplicationAction.ReadUpdatePreferences or
                    PanelApplicationAction.SetUpdateAutoCheck or PanelApplicationAction.MarkUpdateShown))
                    throw new IOException("更新设置请求无效。");
                var saved = Desktop(() => UpdatePreferenceStore.Edit(directory, edit.Action switch
                {
                    PanelApplicationAction.SetUpdateAutoCheck => value => value with { AutoCheck = edit.Enabled!.Value },
                    PanelApplicationAction.MarkUpdateShown => value => value with { LastShownTag = edit.ReleaseTag },
                    _ => null
                }));
                await Write(new { Done = true, Outcome = 1, Application = new PanelApplicationReply(
                    UpdatePreferences: new(saved.AutoCheck, saved.LastChecked, saved.LastShownTag)) });
                return 0;
            }
            var current=ReleaseUpdater.InstalledUpdateVersion(new Version(PublicReleaseVersion));
            if(request.Operation=="update-check")
            {
                try { Desktop(() => UpdatePreferenceStore.Edit(directory, value => value with { LastChecked = DateTimeOffset.UtcNow })); }
                catch (Exception error) { DiagnosticLog.Failure("update.check_time.save", error); }
                using var http=new HttpClient{Timeout=TimeSpan.FromSeconds(20)};
                var release=await new ReleaseUpdater(http).CheckAsync(current);
                await Write(new { Done=true,Release=release,Update=new PanelUpdateSnapshot(PublicReleaseVersion,true,release==null?PanelUpdatePhase.Current:PanelUpdatePhase.Available,release?.Version.ToString(3),release?.Size,ReleaseTag:release?.Tag,ReleaseNotes:release?.Notes) });return 0;
            }
            if(request.Operation=="update-download")
            {
                var release=request.Payload.Deserialize<NativeRelease>(Json)??throw new IOException("缺少更新目标。");
                if(release.Version<=current)throw new IOException("更新版本无效。");
                string cache=StartupRegistration.PrepareResidentUpdateCache(installation);
                using var http=new HttpClient{Timeout=TimeSpan.FromMinutes(20)};
                var progress=new Progress(release);
                var download=await new ReleaseUpdater(http).DownloadAsync(release,cache,progress,status:progress);
                await Write(new { Done=true,Download=download,Update=new PanelUpdateSnapshot(PublicReleaseVersion,true,PanelUpdatePhase.Verified,release.Version.ToString(3),release.Size,100,ReleaseTag:release.Tag,ReleaseNotes:release.Notes) });return 0;
            }
            if(request.Operation=="update-cleanup")
            {
                ReleaseUpdater.CleanDownloadCache(StartupRegistration.PrepareResidentUpdateCache(installation));
                await Write(new { Done=true,Outcome=1 });return 0;
            }
            if(request.Operation=="update-install")
            {
                var download=request.Payload.Deserialize<DownloadedUpdate>(Json)??throw new IOException("缺少更新文件。");
                StartupRegistration.ValidateResidentUpdatePayload(installation,download.Path);
                var release=download.Release;
                if(release.Version<=current||release.Size<=0||release.Size>ReleaseUpdater.MaximumInstallerSize||release.Sha256.Length!=64||!release.Sha256.All(Uri.IsHexDigit))throw new IOException("更新身份无效。");
                using(var file=new FileStream(download.Path,FileMode.Open,FileAccess.Read,FileShare.Read))
                    if(file.Length!=release.Size||!Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(file)).Equals(release.Sha256,StringComparison.OrdinalIgnoreCase))throw new IOException("更新文件校验不一致。");
                string script=ReleaseUpdater.BuildInstallScript(download,installation,parent.Id,parent.StartTime.ToUniversalTime().Ticks);
                var info=new ProcessStartInfo(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System),"WindowsPowerShell/v1.0/powershell.exe")){UseShellExecute=false,CreateNoWindow=true,WindowStyle=ProcessWindowStyle.Hidden};
                foreach(string arg in new[]{"-NoProfile","-NonInteractive","-EncodedCommand",Convert.ToBase64String(Encoding.Unicode.GetBytes(script))})info.ArgumentList.Add(arg);
                using var helper=Process.Start(info)??throw new IOException("无法启动更新安装助手。");
                await Write(new { Done=true,Outcome=3 });return 0;
            }
            throw new IOException("未知辅助操作。");
        }
        catch(Exception error)
        {
            try{await Write(new { Done=true,Outcome=4,Error=DiagnosticJournal.Scrub($"{stage}失败（0x{error.HResult:X8}）：{error.Message}",1024) });}catch{}
            return 1;
        }
        finally
        {
            // Error replies use the same pipe, so its lifetime includes catch.
            output = null;
            stdout?.Dispose();
        }
    }
    private sealed class Progress(NativeRelease release):IProgress<double>,IProgress<string>
    {
        private int latest=-1;
        public void Report(double value)
        {
            int percent=Math.Clamp((int)(value*100),0,99);if(percent==latest)return;latest=percent;
            Write(new { Update=new PanelUpdateSnapshot(PublicReleaseVersion,true,PanelUpdatePhase.Downloading,release.Version.ToString(3),release.Size,percent,ReleaseTag:release.Tag,ReleaseNotes:release.Notes) }).GetAwaiter().GetResult();
        }
        public void Report(string message) => Write(new { Update=new PanelUpdateSnapshot(PublicReleaseVersion,true,
            PanelUpdatePhase.Downloading,release.Version.ToString(3),release.Size,Math.Max(0,latest),message,
            ReleaseTag:release.Tag,ReleaseNotes:release.Notes) }).GetAwaiter().GetResult();
    }
    private static async Task<Request> Read(Stream input)
    {
        using var deadline=new CancellationTokenSource(TimeSpan.FromSeconds(15));byte[] header=new byte[4];await input.ReadExactlyAsync(header,deadline.Token);int size=BinaryPrimitives.ReadInt32LittleEndian(header);if(size is <2 or >1024*1024)throw new IOException("辅助请求超过边界。");byte[] bytes=new byte[size];await input.ReadExactlyAsync(bytes,deadline.Token);return JsonSerializer.Deserialize<Request>(bytes,Json)??throw new IOException("辅助请求为空。");
    }
    private static async Task Write<T>(T reply)
    {
        byte[] bytes=JsonSerializer.SerializeToUtf8Bytes(reply);if(bytes.Length>7*1024*1024)throw new IOException("辅助结果超过边界。");await writes.WaitAsync();try{await output!.WriteAsync(BitConverter.GetBytes(bytes.Length));await output.WriteAsync(bytes);await output.FlushAsync();}finally{writes.Release();}
    }
    private static Process RequireParent(int id)
    {
        if(GetFileType(GetStdHandle(-10))!=3||GetFileType(GetStdHandle(-11))!=3)throw new IOException("辅助程序需要私有继承管道。");
        var basic=new BasicInfo();if(NtQueryInformationProcess(Process.GetCurrentProcess().Handle,0,ref basic,Marshal.SizeOf<BasicInfo>(),out _)!=0||basic.Parent.ToInt64()!=id)throw new IOException("辅助父进程不匹配。");
        var parent=Process.GetProcessById(id);using var current=Process.GetCurrentProcess();string expected=Path.Combine(AppContext.BaseDirectory,"RevoCore.exe");
        if(parent.SessionId==0||parent.SessionId!=current.SessionId||!string.Equals(parent.MainModule?.FileName,expected,StringComparison.OrdinalIgnoreCase)){parent.Dispose();throw new IOException("辅助程序仅接受同会话配对原生Core。");}
        using var identity=WindowsIdentity.GetCurrent();if(!new WindowsPrincipal(identity).IsInRole(WindowsBuiltInRole.Administrator)){parent.Dispose();throw new IOException("辅助操作缺少安装授权。");}return parent;
    }
    private static async Task<SafeAccessTokenHandle> OpenDesktop(bool waitForDesktop)
    {
        const int NotReady = unchecked((int)0x80070015);
        var started = Stopwatch.StartNew();
        while (true)
        {
            int code = OpenToken(out var token);
            if (code == 0 && !token.IsInvalid) return token;
            token.Dispose();
            // The logon task can run before Explorer creates its shell window.
            // Retry only that transient result, before resolving any user data.
            if (waitForDesktop && code == NotReady && started.Elapsed < TimeSpan.FromSeconds(10))
            {
                await Task.Delay(100);
                continue;
            }
            if (code == NotReady) throw new IOException("Windows 桌面尚未就绪，请在桌面加载完成后重新打开 Open-Revo。", code);
            Marshal.ThrowExceptionForHR(code, new IntPtr(-1));
            throw new IOException("无法取得普通桌面令牌。");
        }
    }
    [StructLayout(LayoutKind.Sequential)]private struct BasicInfo{public nint Reserved,Peb,Reserved2,Reserved3,Pid,Parent;}
    [DllImport("ntdll.dll")]private static extern int NtQueryInformationProcess(nint process,int type,ref BasicInfo info,int size,out int returned);
    [DllImport("kernel32.dll")]private static extern nint GetStdHandle(int kind);
    [DllImport("kernel32.dll")]private static extern uint GetFileType(nint handle);
    [DllImport("openrevo_native_bridge.dll",EntryPoint="or_native_resident_desktop_token",ExactSpelling=true,CallingConvention=CallingConvention.Cdecl)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.AssemblyDirectory)]private static extern int OpenToken(out SafeAccessTokenHandle token);
}
