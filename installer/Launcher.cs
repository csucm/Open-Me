// .NET Framework desktop helper. No task paths, arguments or accounts from IPC.
using System;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Linq;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using System.Threading;
using System.Windows.Forms;
using System.Xml.Linq;
[assembly: AssemblyTitle("Open-Me")]
[assembly: AssemblyProduct("Open-Me")]
[assembly: AssemblyVersion("0.7.7.0")]
[assembly: AssemblyFileVersion("0.7.7.0")]

internal static class Launcher {
    static readonly XNamespace Ns = "http://schemas.microsoft.com/windows/2004/02/mit/task";
    static readonly string Root = Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location);
    static readonly string Image = Path.Combine(Root, "OpenMe.exe");
    static readonly string Owner = Path.Combine(Root, "launch-owner.txt");
    static readonly string Sid = WindowsIdentity.GetCurrent().User.Value;
    static readonly string Stamp = Sid + "\n" + Package.Build;
    static string Name(bool login) { return "OpenMe-" + (login ? "Logon-" : "Open-") + Sid; }
    static string Arg(bool login) { return login ? "--scheduled-logon" : "--scheduled-open"; }
    static void Require(bool value) {
        if (!value) throw new InvalidOperationException("安装身份、权限或登录任务不匹配。");
    }
    static XElement E(string name, params object[] values) { return new XElement(Ns + name,values); }
    internal static string Definition(bool login) {
        return E("Task", new XAttribute("version","1.2"),
            E("RegistrationInfo", E("Description",login ? "Open-Me 登录后驻留托盘" : "Open-Me 打开面板")),
            login ? E("Triggers",E("LogonTrigger",E("Enabled",true),E("UserId",Sid),E("Delay","PT3S"))) : null,
            E("Principals",E("Principal",new XAttribute("id","Owner"),E("UserId",Sid),
                E("LogonType","InteractiveToken"),E("RunLevel","HighestAvailable"))),
            E("Settings",E("MultipleInstancesPolicy","Parallel"),E("DisallowStartIfOnBatteries",false),
                E("StopIfGoingOnBatteries",false),E("AllowStartOnDemand",!login),E("Enabled",true),E("ExecutionTimeLimit","PT0S")),
            E("Actions",new XAttribute("Context","Owner"),E("Exec",E("Command",Image),
                E("Arguments",Arg(login)),E("WorkingDirectory",Root)))).ToString();
    }
    static bool SameUser(XElement element) {
        string user=(string)element;
        if (user==Sid) return true;
        return !String.IsNullOrEmpty(user) && new NTAccount(user).Translate(typeof(SecurityIdentifier)).Value==Sid;
    }
    internal static bool Matches(string xml, bool login) {
        var t=XElement.Parse(xml);
        var a=t.Element(Ns+"Actions").Elements().Single();
        var p=t.Element(Ns+"Principals").Elements().Single();
        var settings=t.Element(Ns+"Settings");
        var triggers=t.Elements(Ns+"Triggers").Elements().ToArray();
        return t.Name==Ns+"Task" && a.Name==Ns+"Exec" && p.Name==Ns+"Principal" &&
            SameUser(p.Element(Ns+"UserId")) && (string)p.Element(Ns+"LogonType")=="InteractiveToken" &&
            (string)p.Element(Ns+"RunLevel")=="HighestAvailable" &&
            String.Equals((string)a.Element(Ns+"Command"),Image,StringComparison.OrdinalIgnoreCase) &&
            (string)a.Element(Ns+"Arguments")==Arg(login) &&
            String.Equals((string)a.Element(Ns+"WorkingDirectory"),Root,StringComparison.OrdinalIgnoreCase) &&
            (bool?)settings.Element(Ns+"DisallowStartIfOnBatteries")==false &&
            (bool?)settings.Element(Ns+"StopIfGoingOnBatteries")==false &&
            ((bool?)settings.Element(Ns+"AllowStartOnDemand")??true)==!login &&
            (login ? triggers.Length==1 && triggers[0].Name==Ns+"LogonTrigger" &&
                SameUser(triggers[0].Element(Ns+"UserId")) && (string)triggers[0].Element(Ns+"Delay")=="PT3S" &&
                ((bool?)triggers[0].Element(Ns+"Enabled")??true) : triggers.Length==0);
    }
    static bool LaunchOnly(string acl) {
        var sd=new RawSecurityDescriptor(acl);
        if (sd.Owner==null || sd.Owner.Value!="S-1-5-32-544" || sd.DiscretionaryAcl==null) return false;
        bool run=false;
        foreach (GenericAce item in sd.DiscretionaryAcl) {
            var ace=item as CommonAce;
            if (ace==null || ace.AceQualifier!=AceQualifier.AccessAllowed) return false;
            var who=ace.SecurityIdentifier.Value;
            if (who=="S-1-5-18" || who=="S-1-5-32-544") continue;
            if (who!=Sid || (ace.AccessMask & 0x500D0156)!=0) return false;
            run|=(ace.AccessMask & 0x20000020)!=0;
        }
        return run;
    }
    static dynamic Read(dynamic folder,bool login) {
        dynamic task;
        try { task=folder.GetTask(Name(login)); }
        catch (FileNotFoundException) { return null; }
        catch (COMException e) { if(e.ErrorCode==unchecked((int)0x80070002))return null; throw; }
        Require(Matches((string)task.Xml,login) && LaunchOnly((string)task.GetSecurityDescriptor(5)));
        return task;
    }
    static void Set(dynamic folder,bool login,bool enabled) {
        dynamic previous=Read(folder,login);
        if(enabled && previous==null) {
            string acl="O:BAG:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;GRGX;;;"+Sid+")";
            // Create only. A conflicting task must never be overwritten.
            folder.RegisterTask(Name(login),Definition(login),0x12,Sid,null,3,acl);
        } else if(!enabled && previous!=null) {
            folder.DeleteTask(Name(login),0);
        } else if(enabled && !(bool)previous.Enabled) {
            previous.Enabled=true;
        }
        dynamic after=Read(folder,login);
        Require(enabled ? after!=null && (bool)after.Enabled : after==null);
    }
    // Read once in the already-running task entry. Cold logon must never
    // launch another CLR just to ask the same scheduler about this task.
    static bool LoginEnabled() {
        dynamic service=Activator.CreateInstance(Type.GetTypeFromProgID("Schedule.Service",true));
        service.Connect();
        dynamic task=Read(service.GetFolder(@"\"),true);
        return task!=null && (bool)task.Enabled;
    }
    internal static int CheckLogin(Func<bool> read,int timeout) {
        // Only the caller can start Core. A late RPC completion has no effect.
        int status=66;
        var worker=new Thread(delegate() {
            try { status=read()?0:63; }
            catch(InvalidOperationException) { status=45; }
            catch(Exception) { status=66; }
        });
        worker.IsBackground=true;
        worker.Start();
        return worker.Join(timeout)?status:64;
    }
    [DllImport("kernel32.dll",SetLastError=true)]
    static extern bool GetNamedPipeClientProcessId(Microsoft.Win32.SafeHandles.SafePipeHandle pipe,out uint pid);
    internal static NamedPipeServerStream LoginPipe(string name) {
        var acl=new PipeSecurity();
        acl.SetAccessRuleProtection(true,false);
        acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(WellKnownSidType.NetworkSid,null),
            PipeAccessRights.FullControl,AccessControlType.Deny));
        acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(Sid),
            PipeAccessRights.FullControl,AccessControlType.Allow));
        return new NamedPipeServerStream(name,PipeDirection.InOut,1,PipeTransmissionMode.Byte,
            PipeOptions.Asynchronous,256,256,acl);
    }
    // Never hand a successful task check to a different process. The child
    // independently authenticates the server image, logon token and session.
    internal static int ConfirmChild(NamedPipeServerStream pipe,WaitHandle exited,Func<int> exitCode,
                                     int expectedPid,int timeout) {
        // EndWaitForConnection owns the completion event. On early child exit
        // or timeout the pipe is disposed by our caller. Do not close the
        // event underneath the asynchronous cancellation callback.
        var connection=pipe.BeginWaitForConnection(null,null);
        switch(WaitHandle.WaitAny(new[]{exited,connection.AsyncWaitHandle},timeout)) {
            case 0: return exitCode();
            case 1: break;
            default: return 67;
        }
        pipe.EndWaitForConnection(connection);
        uint pid;
        if(!GetNamedPipeClientProcessId(pipe.SafePipeHandle,out pid) || pid!=expectedPid) return 67;
        var data=Encoding.ASCII.GetBytes("logon-v1/"+Package.Build+"/"+pid.ToString(System.Globalization.CultureInfo.InvariantCulture));
        var frame=BitConverter.GetBytes(data.Length).Concat(data).ToArray();
        pipe.Write(frame,0,frame.Length);
        return 0;
    }
    internal static string StartupMessage(int code) {
        switch(code) {
            case 40: return "设备管理会话已被占用，请退出其他设备管理程序后重试。";
            case 41: return "无法确认设备当前的性能档位。请稍后重试，已保存的方案不会被清除。";
            case 42: return "无法读取本地配置，请检查安装目录的访问权限。";
            case 43: return "无法确认管理员权限，请从已安装的 Open-Me 入口启动。";
            case 44: return "安装路径或程序文件校验失败，请检查安装是否完整。";
            case 45: return "启动账户或登录任务与当前安装不匹配。";
            case 46: return "无法唤醒已运行的后台程序，请检查托盘。";
            case 47: return "无法建立设备管理会话，未取得硬件访问权。";
            case 48: return "无法建立受支持的 EC 硬件接口。";
            case 49: return "无法读取 EC 平台标识。";
            case 50: return "显卡检测线程启动失败或异常退出。";
            case 51: return "显示设备初始化失败。";
            case 52: return "硬件能力信息不一致，无法安全加载。";
            case 53: return "无法建立后台控制通道。";
            case 54: return "无法初始化系统托盘。";
            case 55: return "无法初始化按键监听。";
            case 56: return "面板连接或程序身份校验失败。";
            case 57: return "后台程序运行异常。";
            case 58: return "当前 EC 平台暂不支持此操作。";
            case 59: return "无法将设备状态与本地配置安全合并。";
            case 60: return "无法识别启动参数。";
            case 61: return "后台已启动，但未能确认面板显示。请从托盘重新打开面板。";
            case 62: return "尚未收到启动结果。请先检查托盘，避免重复启动。";
            case 63: return "登录任务已关闭或不存在。";
            case 64: return "等待 Windows 登录任务状态超时。";
            case 65: return "无法启动或等待登录任务助手。";
            case 66: return "无法读取 Windows 登录任务状态。";
            case 67: return "未能确认登录启动器与后台程序的身份。";
            default: return "后台服务启动失败，错误代码 "+code+"。";
        }
    }
    internal static int WaitStartup(WaitHandle exited,WaitHandle ready,WaitHandle missing,Func<int> code,int timeout) {
        switch(WaitHandle.WaitAny(new[]{exited,ready,missing},timeout)) {
            case 0: return code(); // Includes a successful handoff to a running resident.
            case 1: return 0;
            case 2: return 61;
            default: return 62;
        }
    }
    static EventWaitHandle LaunchSignal(string id,string result) {
        bool created;
        var signal=new EventWaitHandle(false,EventResetMode.ManualReset,
            @"Local\OpenMe.Launch."+id+"."+result,out created);
        if(!created) {
            signal.Dispose();
            throw new IOException("无法创建独立的启动通知。");
        }
        return signal;
    }
    static int StartCore(bool login) {
        var dir=Path.Combine(Root,"Runtime");
        var si=new ProcessStartInfo(Path.Combine(dir,"OpenMe.Core.exe"),login?"--installed-logon":"--installed-open");
        si.WorkingDirectory=dir;
        si.UseShellExecute=false;
        si.CreateNoWindow=true;
        si.EnvironmentVariables.Clear();
        string win=Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        si.EnvironmentVariables["SystemRoot"]=win;
        si.EnvironmentVariables["WINDIR"]=win;
        si.EnvironmentVariables["PATH"]=Environment.SystemDirectory+";"+win;
        si.EnvironmentVariables["COMSPEC"]=Path.Combine(Environment.SystemDirectory,"cmd.exe");
        foreach(string key in new[]{"USERPROFILE","LOCALAPPDATA","APPDATA","PROGRAMDATA","PROGRAMFILES","PROGRAMFILES(X86)",
            "PROGRAMW6432","USERNAME","USERDOMAIN","COMPUTERNAME","PROCESSOR_ARCHITECTURE","NUMBER_OF_PROCESSORS","PROCESSOR_IDENTIFIER"}) {
            var value=Environment.GetEnvironmentVariable(key);
            if(!String.IsNullOrEmpty(value))si.EnvironmentVariables[key]=value;
        }
        si.EnvironmentVariables["TMP"]=si.EnvironmentVariables["TEMP"]=Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"Temp");
        string id=Guid.NewGuid().ToString("N");
        si.EnvironmentVariables["OPENME_LAUNCH_ID"]=id;
        int code;
        using(var proof=login?LoginPipe("OpenMe.Logon."+id):null)
        using(var ready=LaunchSignal(id,"Ready"))
        using(var missing=LaunchSignal(id,"PanelFailed"))
        using(var core=Process.Start(si))
        using(var exited=new ManualResetEvent(false)) {
            exited.SafeWaitHandle=new Microsoft.Win32.SafeHandles.SafeWaitHandle(core.Handle,false);
            var elapsed=Stopwatch.StartNew();
            Func<int> exitCode=delegate {return core.ExitCode;};
            if(login) {
                int check=ConfirmChild(proof,exited,exitCode,core.Id,30000);
                if(check!=0) return check;
            }
            code=WaitStartup(exited,ready,missing,exitCode,(int)Math.Max(0,30000-elapsed.ElapsedMilliseconds));
        }
        if(code!=0 && !login) {
            string heading=code==61 || code==62 ? "Open-Me 启动提示" : "Open-Me 无法启动";
            MessageBox.Show(StartupMessage(code)+"\n\n构建 "+Package.Build.Substring(0,8)+"  ·  S"+code,
                heading+" 0.7.7",MessageBoxButtons.OK,MessageBoxIcon.Warning);
        }
        return code;
    }
    [STAThread]
    static int Main(string[] args) {
        string op=args.Length==0?"--open":args.Length==1?args[0]:"";
        try {
            if (args.Length==2 && (args[0]=="--rollback" || args[0]=="--commit")) {
                InstallLocation.Finish(args[1],Sid,args[0]=="--commit");
                return 0;
            }
            if (args.Length==2 && args[0]=="--prepare") {
                InstallLocation.Prepare(args[1], Sid);
                return 0;
            }
            Require(String.Equals(Assembly.GetExecutingAssembly().Location,Image,StringComparison.OrdinalIgnoreCase));
            Require(InstallLocation.Registered(Root));
            Require((File.GetAttributes(Root)&FileAttributes.ReparsePoint)==0 && Process.GetCurrentProcess().SessionId!=0);
            if(op!="--open") Require(new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator));
            if(op!="--install")Require(File.ReadAllText(Owner)==Stamp);
            if(op=="--scheduled-logon") {
                int check=CheckLogin(LoginEnabled,25000);
                if(check!=0) return check;
                return StartCore(true);
            }
            if(op=="--scheduled-open") return StartCore(false);
            dynamic service=Activator.CreateInstance(Type.GetTypeFromProgID("Schedule.Service",true));
            service.Connect();
            dynamic folder=service.GetFolder(@"\");
            switch(op) {
                case "--check-uninstall":
                    Read(folder,true);
                    Read(folder,false);
                    return 0;
                case "--install":
                    InstallLocation.Verify(Root);
                    if (File.Exists(Owner)) {
                        var old=File.ReadAllText(Owner);
                        Require(InstallLocation.Owned(old,Sid));
                        Read(folder,true);
                        Set(folder,false,true);
                        string pending=Owner+".new";
                        using(var f=new FileStream(pending,FileMode.CreateNew,FileAccess.Write))
                        using(var w=new StreamWriter(f,new UTF8Encoding(false)))w.Write(Stamp);
                        File.Replace(pending,Owner,null);
                        return 0;
                    }
                    Require(Read(folder,false)==null && Read(folder,true)==null);
                    using(var stream=new FileStream(Owner,FileMode.CreateNew,FileAccess.Write))
                    using(var writer=new StreamWriter(stream,new UTF8Encoding(false)))writer.Write(Stamp);
                    try { Set(folder,false,true); }
                    catch { try { Set(folder,false,false); } finally { File.Delete(Owner); } throw; }
                    return 0;
                case "--remove":
                    Set(folder,true,false);
                    Set(folder,false,false);
                    File.Delete(Owner);
                    return 0;
                case "--open":
                    dynamic manual=Read(folder,false);
                    Require(manual!=null && (bool)manual.Enabled);
                    Require(manual.RunEx(null,4,Process.GetCurrentProcess().SessionId,null)!=null);
                    return 0;
                case "--enable": case "--disable": case "--query":
                    if(op!="--query") Set(folder,true,op=="--enable");
                    dynamic login=Read(folder,true);
                    return login!=null && (bool)login.Enabled ? 11 : 10;
                default:return 2;
            }
        } catch(Exception e) {
            if(op=="--open" || op=="--scheduled-open")
                MessageBox.Show("Open-Me 无法启动。\n"+e.Message,"Open-Me 0.7.7",MessageBoxButtons.OK,MessageBoxIcon.Warning);
            return 1;
        }
    }
}
