using System.Runtime.InteropServices;
using System.Security.Principal;
using OpenRevo.Core;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        // This mode is shared by the offline layout tool. It owns no installed
        // identity, elevation, dialog, process launch or filesystem mutation.
        if (args.Length > 0 && args[0] == "--inspect-resident-payload")
        {
            try
            {
                if (args is not [_, var input]) throw new ArgumentException("只读检查需要一个绝对目录。");
                Payload.Inspect(input).Write(Console.OpenStandardOutput());
                return 0;
            }
            catch (Exception error) { Console.Error.WriteLine(error.Message); return 1; }
        }
        // Installation/task adaptation owns no hardware session. The validated
        // resident bootstrap selects the actual owner; do not route maintenance
        // or a second UI launch through a new control runtime here.
        try
        {
            if (args.Length == 0)
            {
                InstalledLaunchTasks.Open(AppContext.BaseDirectory.TrimEnd(Path.DirectorySeparatorChar));
                return 0;
            }

            InstalledLaunchTasks.RequireAdministrator();
            RequireInteractiveUser();
            if (args is not [var operation, var path] || !Path.IsPathFullyQualified(path))
                throw new ArgumentException("安装维护参数无效。");
            if (path.Split(['/', '\\']).Any(part => part is "." or ".."))
                throw new ArgumentException("原始安装路径不能含点段。");
            path = Path.TrimEndingDirectorySeparator(Path.GetFullPath(path));
            switch (operation)
            {
                case "--prepare":
                    if (NeedsLegacyUpgrade(path)) LegacyUpgrade.Validate(path);
                    else ProtectedInstallDirectory.Prepare(path, create: true, preflight: true);
                    break;
                case "--begin-upgrade":
                    if (NeedsLegacyUpgrade(path)) LegacyUpgrade.Begin(path);
                    break;
                case "--require-stopped":
                    ResidentTransition.RequireStopped();
                    break;
                case "--register":
                    ProtectedInstallDirectory.Prepare(path, create: true);
                    if (!InstalledLaunchTasks.HasInstallation(path)) ProtectedInstallDirectory.EnableDataFolder(path, "plugins");
                    LegacyUpgrade.CopyUserData(path);
                    InstalledStorage.Consolidate(path, LegacyUpgrade.RunAsDesktopUser);
                    InstalledLaunchTasks.Install(path);
                    break;
                case "--validate-resident-payload":
                    ProtectedInstallDirectory.Prepare(path, create: true);
                    Payload.CheckInstalled(path, beforeRetire: true);
                    break;
                case "--retire-legacy-console":
                    ProtectedInstallDirectory.Prepare(path, create: false);
                    Payload.CheckInstalled(path, beforeRetire: true);
                    ResidentTransition.RetireLegacyConsole(path);
                    Payload.CheckInstalled(path, beforeRetire: false);
                    break;
                case "--commit-upgrade":
                    LegacyUpgrade.Commit(path);
                    break;
                case "--migrate-legacy-logon":
                    StartupRegistration.MigrateInstalledLogon(
                        Path.TrimEndingDirectorySeparator(AppContext.BaseDirectory), path);
                    break;
                case "--restore-upgrade":
                    LegacyUpgrade.Restore(path);
                    break;
                case "--check-uninstall":
                    ProtectedInstallDirectory.Prepare(path, create: false);
                    break;
                case "--remove":
                    ProtectedInstallDirectory.Prepare(path, create: false);
                    InstalledLaunchTasks.Remove(path);
                    break;
                default:
                    throw new ArgumentException("未知的安装维护操作。");
            }
            return 0;
        }
        catch (Exception error)
        {
            MessageBox(0, error.Message, "Open-Revo", 0x10);
            return 1;
        }
    }

    private static bool NeedsLegacyUpgrade(string path) =>
        LegacyUpgrade.IsPending(path) ||
        (LegacyUpgrade.IsRegistered(path) && !InstalledLaunchTasks.HasInstallation(path));

    private static void RequireInteractiveUser()
    {
        string user = ReadSessionString(5);
        string domain = ReadSessionString(7);
        using var identity = WindowsIdentity.GetCurrent();
        if (user.Length == 0 || domain.Length == 0 ||
            new NTAccount(domain, user).Translate(typeof(SecurityIdentifier)) != identity.User)
            throw new UnauthorizedAccessException("请从当前具有管理员资格的 Windows 登录账户运行安装程序。");
    }

    private static string ReadSessionString(int information)
    {
        if (!WTSQuerySessionInformation(0, -1, information, out nint buffer, out _))
            throw new IOException("无法识别当前 Windows 交互会话。");
        try { return Marshal.PtrToStringUni(buffer) ?? ""; }
        finally { WTSFreeMemory(buffer); }
    }

    [DllImport("wtsapi32.dll", EntryPoint = "WTSQuerySessionInformationW")]
    private static extern bool WTSQuerySessionInformation(nint server, int session, int information, out nint buffer, out int bytes);
    [DllImport("wtsapi32.dll")]
    private static extern void WTSFreeMemory(nint memory);
    [DllImport("user32.dll", EntryPoint = "MessageBoxW", CharSet = CharSet.Unicode)]
    private static extern int MessageBox(nint parent, string text, string caption, uint type);
}
