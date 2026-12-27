#if OFFLINE_TEST
using System.Net;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text;
namespace OpenMe.Update;

static partial class Program
{
    static void Require(bool ok)
    {
        if (!ok) throw new InvalidOperationException("Offline assertion failed");
    }

    static async Task Reject<T>(Func<Task> run) where T : Exception
    {
        try { await run(); }
        catch (T) { return; }
        throw new InvalidOperationException($"Expected {typeof(T).Name}");
    }

    sealed class Fixture : HttpMessageHandler
    {
        public Func<HttpRequestMessage, HttpResponseMessage> Reply = _ => throw new InvalidOperationException();
        public int Calls;
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken token)
        {
            token.ThrowIfCancellationRequested();
            Calls++;
            Require(request.Method == HttpMethod.Get && request.Headers.Authorization == null &&
                request.Headers.UserAgent.ToString().StartsWith("Open-Me-Updater/", StringComparison.Ordinal));
            return Task.FromResult(Reply(request));
        }
    }

    sealed class CancelOnProgress(CancellationTokenSource source) : IProgress<double>
    {
        public void Report(double value) { if (value < 1) source.Cancel(); }
    }

    static HttpResponseMessage Redirect(string url) =>
        new(HttpStatusCode.Found) { Headers = { Location = new Uri(url) } };
    static HttpResponseMessage Data(byte[] bytes) =>
        new(HttpStatusCode.OK) { Content = new ByteArrayContent(bytes) };

    static async Task<int> OfflineTests()
    {
        string cache = UserDataStore.Cache;
        if (File.Exists(Path.Combine(AppContext.BaseDirectory,"launch-owner.txt")) || Directory.Exists(cache)) return 2;
        const string project = "https://github.com/csucm/Open-Me";
        const string url = project + "/releases/download/v0.7.6/Open-Me-0.7.6-Setup-x64.exe";
        const string cdn = "https://release-assets.githubusercontent.com/github-production-release-asset/test?part=1";
        byte[] data = "offline fixture"u8.ToArray();
        string hash = Convert.ToHexString(SHA256.HashData(data));
        string asset = $$"""{"name":"Open-Me-0.7.6-Setup-x64.exe","browser_download_url":"{{url}}","size":{{data.Length}},"digest":"sha256:{{hash.ToLowerInvariant()}}"}""";
        string item = $$"""{"draft":false,"prerelease":true,"tag_name":"v0.7.6","assets":[{{asset}}],"body":"notes"}""";
        string json = "[" + item + "]";
        NativeRelease? Parse(string text) => ReleaseUpdater.ParseReleases(text, Current);
        var release = Parse(json)!;
        Require(ReleaseUpdater.ProjectPage == project && ReleaseUpdater.ReleasesPage == project + "/releases");
        Require(release.Installer == url && release.Notes == "notes" && Key(release) == "0.7.6-" + hash);
        Require(!Due(DateTime.UnixEpoch, DateTime.UnixEpoch.AddHours(23)) &&
            Due(DateTime.UnixEpoch, DateTime.UnixEpoch.AddHours(24)) && CheckStamp != "checked");
        Console.WriteLine("PASS project, releases, canonical prerelease, digest normalization and 24h stamp");

        foreach (var tag in new[] { "native-v0.7.6", "V0.7.6", "v0.7.6.0", "v00.7.6", "v0.7.6-rc", "v0.7", "v0.7.5", "v0.7.4" })
            Require(Parse(json.Replace("v0.7.6", tag)) == null);
        Require(Parse(json.Replace("\"draft\":false", "\"draft\":true")) == null);
        Require(Parse("[" + item + "," + item.Replace("0.7.6","0.8.0") + "]")!.Version == new Version(0,8,0));
        Console.WriteLine("PASS tag exclusions, draft, highest version, no same version or downgrade");

        foreach (var bad in new[] {
            json.Replace(asset, asset + "," + asset), json.Replace("Open-Me-0.7.6-", "Open-Revo-0.7.6-"),
            json.Replace(url, url + "?other"), json.Replace(url, url.Replace("csucm", "foreign")),
            json.Replace("sha256:", "md5:"), json.Replace("\"digest\"", "\"other\""),
            json.Replace(hash.ToLowerInvariant(), new string('g',64)),
            json.Replace("\"size\":15", "\"size\":0"), json.Replace("\"size\":15", "\"size\":536870913")
        }) await Reject<IOException>(() => Task.FromResult(Parse(bad)));
        Console.WriteLine("PASS asset uniqueness, canonical URL, bounded size and mandatory digest");

        using var handler = new Fixture();
        using var http = new HttpClient(handler);
        var updater = new ReleaseUpdater(http);
        handler.Reply = req => {
            Require(req.RequestUri!.AbsoluteUri == "https://api.github.com/repos/csucm/Open-Me/releases?per_page=100");
            return Data(Encoding.UTF8.GetBytes(json));
        };
        Require(await updater.CheckAsync(Current, default) == release);
        handler.Reply = _ => Redirect(cdn);
        await Reject<IOException>(() => updater.CheckAsync(Current, default));
        Console.WriteLine("PASS fixed catalog request, no catalog redirects");

        foreach (var target in new[] { "http://github.com/a", "https://example.org/x", "https://github.com/other/repo",
            "https://github.com.evil.invalid/a", "https://user@release-assets.githubusercontent.com/a",
            "https://objects.githubusercontent.com:8443/a", "https://objects.githubusercontent.com/a#fragment" })
        {
            handler.Reply = req => { Require(req.RequestUri!.AbsoluteUri == url); return Redirect(target); };
            int calls = handler.Calls;
            await Reject<IOException>(() => updater.DownloadAsync(release, cache));
            Require(handler.Calls == calls + 1);
        }
        handler.Reply = _ => Redirect(cdn);
        int before = handler.Calls;
        await Reject<IOException>(() => updater.DownloadAsync(release, cache));
        Require(handler.Calls == before + 6);
        Console.WriteLine("PASS refused HTTP, foreign targets, credentials, ports, fragments and redirect loop");

        string directory = Directory.GetDirectories(cache).Single();
        string partial = Path.Combine(directory, "installer.partial");
        await Reject<IOException>(() => Task.FromResult(UserDataStore.ValidateDirectory(Path.Combine(cache,"other"))));
        await Reject<IOException>(() => { ReleaseUpdater.CheckCacheFile(directory); return Task.CompletedTask; });
        File.WriteAllBytes(partial, data[..4]);
        handler.Reply = req => {
            Require(req.Headers.Range?.ToString() == "bytes=4-");
            if (req.RequestUri!.AbsoluteUri == url) return Redirect(cdn);
            Require(req.RequestUri.AbsoluteUri == cdn);
            var response = Data(data[4..]);
            response.StatusCode = HttpStatusCode.PartialContent;
            response.Content.Headers.ContentRange = new ContentRangeHeaderValue(4, data.Length - 1, data.Length);
            return response;
        };
        string file = await updater.DownloadAsync(release, cache);
        Require(Path.GetFileName(file) == "Open-Me-Setup-x64.exe" && File.ReadAllBytes(file).SequenceEqual(data));
        using (VerifyBeforeLaunch(file, release)) { }
        File.WriteAllBytes(file, new byte[data.Length]);
        await Reject<IOException>(() => Task.FromResult(VerifyBeforeLaunch(file, release)));
        await Reject<IOException>(() => updater.DownloadAsync(release, cache));
        Require(!File.Exists(file) && !File.Exists(partial));
        Console.WriteLine("PASS restricted cache, 302 with Range, 206 resume, prelaunch recheck and corrupt cache removal");

        File.WriteAllBytes(partial, data[..4]);
        handler.Reply = _ => {
            var response = Data(data[4..]);
            response.StatusCode = HttpStatusCode.PartialContent;
            response.Content.Headers.ContentRange = new ContentRangeHeaderValue(3, data.Length - 1, data.Length);
            return response;
        };
        await Reject<IOException>(() => updater.DownloadAsync(release, cache));
        Require(!File.Exists(partial));
        handler.Reply = _ => Data(new byte[data.Length]);
        await Reject<IOException>(() => updater.DownloadAsync(release, cache));
        handler.Reply = _ => Data(new byte[data.Length+1]);
        await Reject<IOException>(() => updater.DownloadAsync(release, cache));
        Console.WriteLine("PASS mismatched range, incorrect content hash and response size rejected");

        using var cancellation = new CancellationTokenSource();
        handler.Reply = _ => Data(data);
        await Reject<OperationCanceledException>(() => updater.DownloadAsync(release,cache,
            new CancelOnProgress(cancellation),cancellation.Token));
        Require(!File.Exists(file) && !File.Exists(partial));
        await Reject<OperationCanceledException>(() => updater.DownloadAsync(release, cache, token:cancellation.Token));
        Console.WriteLine("PASS pre-cancel and transfer cancellation without partial or promoted file");

        File.WriteAllBytes(partial, data[..2]);
        int attempts = 0;
        handler.Reply = _ => ++attempts == 1 ? new HttpResponseMessage(HttpStatusCode.ServiceUnavailable) : Data(data);
        await updater.DownloadAsync(release, cache);
        Require(attempts == 2 && File.ReadAllBytes(file).SequenceEqual(data));
        File.Delete(file);
        File.Delete(Path.Combine(directory,"download.lock"));
        Directory.Delete(directory);
        Directory.Delete(cache);
        Console.WriteLine("PASS transient retry and full-response restart");
        return 0;
    }
}
#endif
