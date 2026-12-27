using System.Net;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text;

namespace OpenMe.Update;

internal sealed partial class ReleaseUpdater
{
    internal static void CheckCacheFile(string path)
    {
        try
        {
            if ((File.GetAttributes(path) & (FileAttributes.Directory | FileAttributes.ReparsePoint)) != 0)
                throw new IOException("更新缓存必须是普通文件。");
        }
        catch (FileNotFoundException) { }
    }

    static string DownloadDirectory(NativeRelease release, string cache)
    {
        UserDataStore.ValidateDirectory(cache);
        var key = FormattableString.Invariant($"{release.Installer}|{release.Size}|{release.Sha256}");
        var leaf = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(key)))[..32].ToLowerInvariant();
        var directory = UserDataStore.ValidateDirectory(Path.Combine(cache, leaf));
        Directory.CreateDirectory(directory);
        return UserDataStore.ValidateDirectory(directory);
    }

    internal async Task<string> DownloadAsync(NativeRelease release, string cache,
        IProgress<double>? progress = null, CancellationToken token = default)
    {
        if (release.Version.Build < 0 || release.Version.Revision >= 0 ||
            release.Size is <= 0 or > MaximumSize || release.Sha256.Length != 64 ||
            !release.Sha256.All(Uri.IsHexDigit)) throw new IOException("无效的更新目标。");
        token.ThrowIfCancellationRequested();
        string directory = DownloadDirectory(release, cache);
        string partial = Path.Combine(directory, "installer.partial");
        string destination = Path.Combine(directory, "Open-Me-Setup-x64.exe");
        string lockFile = Path.Combine(directory, "download.lock");
        CheckCacheFile(lockFile);
        using var lease = new FileStream(lockFile, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None);
        CheckCacheFile(partial);
        CheckCacheFile(destination);
        if (File.Exists(destination)) File.Move(destination, partial, true);
        if (File.Exists(partial) && new FileInfo(partial).Length > release.Size) File.Delete(partial);
        using var budget = CancellationTokenSource.CreateLinkedTokenSource(token);
        budget.CancelAfter(TimeSpan.FromMinutes(20));
        bool resume = false;
        try
        {
            for (int attempt = 1; ; attempt++)
            {
                budget.Token.ThrowIfCancellationRequested();
                long offset = File.Exists(partial) ? new FileInfo(partial).Length : 0;
                if (offset == release.Size) break;
                try
                {
                    await TransferAsync(release, partial, offset, progress, budget.Token);
                    break;
                }
                catch (TransientFailure) when (attempt < 3 && !budget.IsCancellationRequested)
                {
                    await Task.Delay(TimeSpan.FromSeconds(attempt), budget.Token);
                }
            }
            await using (var stream = File.Open(partial, FileMode.Open, FileAccess.Read, FileShare.Read))
            {
                if (stream.Length != release.Size ||
                    Convert.ToHexString(await SHA256.HashDataAsync(stream, budget.Token)) != release.Sha256)
                    throw new IOException("安装包摘要或长度不符。");
            }
            budget.Token.ThrowIfCancellationRequested();
            File.Move(partial, destination);
            progress?.Report(1);
            return destination;
        }
        catch (Exception e) when (!token.IsCancellationRequested && e is TransientFailure or OperationCanceledException)
        {
            resume = true;
            throw;
        }
        finally
        {
            if (!resume || token.IsCancellationRequested) File.Delete(partial);
        }
    }

    // Follow only GitHub asset delivery redirects. Never forward cookies or arbitrary headers.
    async Task<HttpResponseMessage> OpenAssetAsync(NativeRelease release, long offset, CancellationToken token)
    {
        var uri = new Uri(release.Installer);
        for (int hop = 0; ; hop++)
        {
            using var request = new HttpRequestMessage(HttpMethod.Get, uri);
            request.Headers.AcceptEncoding.ParseAdd("identity");
            if (offset > 0) request.Headers.Range = new RangeHeaderValue(offset, null);
            var response = await SendAsync(request, token);
            if ((int)response.StatusCode is not (301 or 302 or 303 or 307 or 308)) return response;
            using (response)
            {
                var next = response.Headers.Location;
                if (hop >= 5 || next is not { IsAbsoluteUri: true } || next.Scheme != "https"
                    || !next.IsDefaultPort || next.UserInfo.Length != 0 || next.Fragment.Length != 0
                    || !(next.IdnHost is "release-assets.githubusercontent.com" or "objects.githubusercontent.com"
                        || (next.IdnHost == "github.com" && next.AbsolutePath == new Uri(release.Installer).AbsolutePath)))
                    throw new IOException("拒绝非 GitHub 安装包跳转。");
                uri = next;
            }
        }
    }

    async Task TransferAsync(NativeRelease release, string path, long offset, IProgress<double>? progress,
        CancellationToken token)
    {
        using var response = await OpenAssetAsync(release, offset, token);
        var headers = response.Content.Headers;
        long end = release.Size - 1;
        if (response.StatusCode == HttpStatusCode.PartialContent)
        {
            var range = headers.ContentRange;
            if (range?.Unit != "bytes" || range.From != offset || range.Length != release.Size ||
                range.To is not long last || last < offset || last > end) throw new IOException("续传范围不符。");
            end = last;
        }
        else if (response.StatusCode == HttpStatusCode.OK)
        {
            // A server ignoring Range returned the full image. Start over, never append it.
            offset = 0;
        }
        else throw new IOException("未收到安装包。");
        if ((headers.ContentLength is long size && size != end + 1 - offset) ||
            headers.ContentEncoding.Any(e => !e.Equals("identity", StringComparison.OrdinalIgnoreCase)) ||
            headers.ContentType?.MediaType is "text/html" or "application/xhtml+xml")
            throw new IOException("安装包响应无效。");
        await using var input = await response.Content.ReadAsStreamAsync(token);
        await using var output = new FileStream(path, FileMode.OpenOrCreate, FileAccess.Write, FileShare.None, 65536, true);
        output.SetLength(offset);
        output.Position = offset;
        byte[] buffer = new byte[65536];
        using var idle = CancellationTokenSource.CreateLinkedTokenSource(token);
        while (true)
        {
            int n;
            idle.CancelAfter(TimeSpan.FromSeconds(30));
            try { n = await input.ReadAsync(buffer.AsMemory(), idle.Token); }
            catch (Exception e) when (!token.IsCancellationRequested &&
                e is HttpRequestException or IOException or OperationCanceledException)
            { throw new TransientFailure("下载中断。", e); }
            finally { idle.CancelAfter(Timeout.InfiniteTimeSpan); }
            if (n == 0) break;
            if (output.Position + n > end + 1) throw new IOException("安装包超出声明长度。");
            await output.WriteAsync(buffer.AsMemory(0, n), token);
            progress?.Report(Math.Min(.99, (double)output.Position / release.Size));
        }
        if (output.Position != release.Size) throw new TransientFailure("下载不完整。");
    }
}
