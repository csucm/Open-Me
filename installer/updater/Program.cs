using Microsoft.Win32;
using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;
namespace OpenMe.Update;

static class UserDataStore
{
    internal static readonly string Cache = Path.Combine(AppContext.BaseDirectory, "state", "maintenance", "updates");
    public static string ValidateDirectory(string path)
    {
        if (path != Cache && (Path.GetDirectoryName(path) != Cache ||
            !Guid.TryParseExact(Path.GetFileName(path),"N",out _))) throw new IOException();
        for (var p = new DirectoryInfo(path); p != null; p = p.Parent)
            if (p.Exists && p.Attributes.HasFlag(FileAttributes.ReparsePoint)) throw new IOException();
        return path;
    }
}

static partial class Program
{
    static readonly Version Current = new(0,7,5);
    static string Key(NativeRelease r) => r.Version + "-" + r.Sha256;
    const string CheckStamp = "checked-github-open-me-v1";
    sealed class Meter : IProgress<double>
    {
        int last = -1;
        public void Report(double value)
        {
            int percent = Math.Clamp((int)(value * 100),0,100);
            if (last != percent) Console.WriteLine("progress " + (last = percent));
        }
    }
    static bool Due(DateTime last, DateTime now) => last > now || now - last >= TimeSpan.FromDays(1);
    static async Task<int> Main(string[] args)
    {
        Console.OutputEncoding = new UTF8Encoding(false);
#if OFFLINE_TEST
        if (args is ["--offline-test"]) return await OfflineTests();
#endif
        try
        {
            string root = Path.TrimEndingDirectorySeparator(AppContext.BaseDirectory);
            if (!root.Equals(Registry.GetValue(@"HKEY_LOCAL_MACHINE\SOFTWARE\OpenMe","InstallRoot",null) as string,
                    StringComparison.OrdinalIgnoreCase) || !File.Exists(Path.Combine(root,"launch-owner.txt"))) return 2;
            if (args is ["--repository"] or ["--releases"])
            {
                string url = args[0]=="--repository" ? ReleaseUpdater.ProjectPage : ReleaseUpdater.ReleasesPage;
                using var browser = Process.Start(new ProcessStartInfo(url){UseShellExecute=true});
                return 0;
            }
            if (args is not (["--auto"] or ["--check"] or ["--download",_,_])) return 2;
            using var resident = args.Length==3 ? Process.GetProcessById(int.Parse(args[2])) : null;
            if (resident != null && (resident.HasExited ||
                !string.Equals(resident.MainModule?.FileName, Path.Combine(root,"Runtime","OpenMe.Core.exe"),
                    StringComparison.OrdinalIgnoreCase))) return 2;
            string cache = UserDataStore.ValidateDirectory(UserDataStore.Cache);
            Directory.CreateDirectory(cache);
            string stamp = Path.Combine(cache,CheckStamp);
            ReleaseUpdater.CheckCacheFile(stamp);
            if (args[0]=="--auto" && File.Exists(stamp) && !Due(File.GetLastWriteTimeUtc(stamp),DateTime.UtcNow))
            {
                Console.WriteLine("skipped");
                return 0;
            }
            using var cancel = new CancellationTokenSource();
            var input = Task.Run(Console.ReadLine);
            _ = input.ContinueWith(t => { if (t.Result != "commit") cancel.Cancel(); },
                CancellationToken.None,TaskContinuationOptions.ExecuteSynchronously,TaskScheduler.Default);
            using var http = new HttpClient(new HttpClientHandler {
                AllowAutoRedirect = false, UseCookies = false, UseDefaultCredentials = false
            }) { Timeout = Timeout.InfiniteTimeSpan };
            var updater = new ReleaseUpdater(http);
            var release = await updater.CheckAsync(Current,cancel.Token);
            cancel.Token.ThrowIfCancellationRequested();
            if (args.Length == 1)
            {
                ReleaseUpdater.CheckCacheFile(stamp);
                File.WriteAllText(stamp,Current.ToString());
                if (release == null) Console.WriteLine("latest");
                else
                {
                    string notes = (release.Notes ?? "").Replace("\r","").Replace("\0","").Replace("\n","\t");
                    Console.WriteLine($"available {Key(release)} {notes[..Math.Min(notes.Length,4096)]}");
                }
                return 0;
            }
            if (release == null || Key(release) != args[1]) {Console.WriteLine("changed"); return 1;}
            var download = await updater.DownloadAsync(release,cache,new Meter(),cancel.Token);
            cancel.Token.ThrowIfCancellationRequested();
            Console.WriteLine("verified");
            if (await input.WaitAsync(TimeSpan.FromMinutes(2)) != "commit" ||
                resident == null || !resident.WaitForExit(30000) || resident.ExitCode != 0) return 1;
            // The resident has already drained the UI and released hardware. Hold the verified
            // image read-only across process creation and leave the installation wizard visible.
            using var stream = VerifyBeforeLaunch(download,release);
            using var setup = Process.Start(new ProcessStartInfo(download) {
                WorkingDirectory=root, UseShellExecute=false, Arguments="/NORESTART /NOCLOSEAPPLICATIONS /DIR=\""+root+"\""
            }) ?? throw new IOException();
            return 0;
        }
        catch (Exception ex) { Console.Error.WriteLine(ex.GetType().Name); return 1; }
    }
    static FileStream VerifyBeforeLaunch(string path, NativeRelease release)
    {
        UserDataStore.ValidateDirectory(Path.GetDirectoryName(path)!);
        ReleaseUpdater.CheckCacheFile(path);
        var stream = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        try
        {
            if (stream.Length != release.Size || Convert.ToHexString(SHA256.HashData(stream)) != release.Sha256)
                throw new IOException("安装包校验失败。");
            return stream;
        }
        catch { stream.Dispose(); throw; }
    }
}
