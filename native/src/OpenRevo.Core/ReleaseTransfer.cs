using System.Net;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text;

namespace OpenRevo.Core;

// Transport belongs to the brief updater, shared by Tools and the compatibility host.
public sealed partial class ReleaseUpdater
{
    private const string MirrorRepository = "ysrx2004/open-revo-winui3";
    private class UpdateSourceException(string message, Exception? inner = null) : IOException(message, inner);
    private sealed class TransientUpdateException(string message, Exception? inner = null) : UpdateSourceException(message, inner);

    private async Task<HttpResponseMessage> SendUpdateRequestAsync(HttpRequestMessage request, CancellationToken token)
    {
        using var headers = CancellationTokenSource.CreateLinkedTokenSource(token);
        headers.CancelAfter(TimeSpan.FromSeconds(request.RequestUri?.Host == "gitee.com" ? 8 : 15));
        HttpResponseMessage response;
        try { response = await client.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, headers.Token); }
        catch (OperationCanceledException error) when (!token.IsCancellationRequested)
        { throw new TransientUpdateException("连接更新源超时。", error); }
        catch (HttpRequestException error)
        { throw new TransientUpdateException("无法连接更新源，请检查网络。", error); }
        if (response.IsSuccessStatusCode) return response;
        var code = response.StatusCode;
        response.Dispose();
        if (code is HttpStatusCode.Forbidden or HttpStatusCode.TooManyRequests)
            throw new UpdateSourceException("更新源暂时限制访问，请稍后重试或打开发布页。无需提供账号令牌。");
        if (code is HttpStatusCode.RequestTimeout or HttpStatusCode.InternalServerError or
            HttpStatusCode.BadGateway or HttpStatusCode.ServiceUnavailable or HttpStatusCode.GatewayTimeout)
            throw new TransientUpdateException($"更新源暂时不可用（HTTP {(int)code}）。");
        throw new UpdateSourceException($"更新源返回 HTTP {(int)code}，请打开发布页查看。");
    }

    public async Task<DownloadedUpdate> DownloadAsync(NativeRelease release, string cache,
        IProgress<double>? progress = null, CancellationToken token = default, IProgress<string>? status = null)
    {
        // A mirror may transport bytes; the existing GitHub release remains their authority.
        string expected = $"https://github.com/{Repository}/releases/download/{release.Tag}/Open-Revo-{release.Version.ToString(3)}-Setup-x64.exe";
        if (release.Tag != "native-v" + release.Version || release.Installer.AbsoluteUri != expected ||
            release.Size <= 0 || release.Size > MaximumInstallerSize || release.Sha256.Length != 64 ||
            !release.Sha256.All(Uri.IsHexDigit)) throw new IOException("更新目标无效。");
        token.ThrowIfCancellationRequested();
        cache = UserDataStore.ValidateDirectory(cache);
        string identity = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(
            release.Installer.AbsoluteUri + "|" + release.Size + "|" + release.Sha256.ToUpperInvariant())))[..32].ToLowerInvariant();
        string directory = UserDataStore.ValidateDirectory(Path.Combine(cache, identity));
        Directory.CreateDirectory(directory);
        string partial = Path.Combine(directory, "installer.partial");
        string destination = Path.Combine(directory, "Open-Revo-Setup-x64.exe");
        string leasePath = Path.Combine(directory, "download.lock");
        foreach (string file in new[] { partial, destination, leasePath }) CheckCacheFile(file);
        using var lease = new FileStream(leasePath, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None);
        if (File.Exists(destination)) File.Move(destination, partial, true);
        if (File.Exists(partial) && new FileInfo(partial).Length > release.Size) File.Delete(partial);
        bool keepForRetry = false;
        using var budget = CancellationTokenSource.CreateLinkedTokenSource(token);
        budget.CancelAfter(TimeSpan.FromMinutes(20));
        try
        {
            // Fixed project-owned mirror, no user-provided proxy or mirror digest.
            var mirror = new Uri($"https://gitee.com/{MirrorRepository}/releases/download/{release.Tag}/Open-Revo-{release.Version.ToString(3)}-Setup-x64.exe");
            bool transferred = File.Exists(partial) && new FileInfo(partial).Length == release.Size;
            if (!transferred) try
            {
                status?.Report(File.Exists(partial) ? "正在从国内镜像继续下载…" : "正在从国内镜像下载…");
                await TransferSourceAsync(release, mirror, partial, progress, status, budget.Token);
                transferred = true;
            }
            catch (UpdateSourceException error) when (!budget.IsCancellationRequested)
            {
                // Keep only bytes from this verified release; GitHub may resume them.
                status?.Report("国内镜像暂不可用，正在切换 GitHub…");
                DiagnosticLog.Record("update.mirror.fallback", new System.Text.Json.Nodes.JsonObject { ["Tag"] = release.Tag, ["reason"] = error.Message });
            }
            if (!transferred) await TransferSourceAsync(release, release.Installer, partial, progress, status, budget.Token);
            status?.Report("下载完成，正在校验安装包…");
            await using (var input = new FileStream(partial, FileMode.Open, FileAccess.Read, FileShare.Read, 65536, true))
            {
                if (input.Length != release.Size || !Convert.ToHexString(await SHA256.HashDataAsync(input, budget.Token))
                    .Equals(release.Sha256, StringComparison.OrdinalIgnoreCase))
                    throw new IOException("安装包 SHA256 校验失败，未运行安装程序。请重试或打开发布页。");
            }
            budget.Token.ThrowIfCancellationRequested();
            File.Move(partial, destination);
            progress?.Report(1);
            return new(release, destination);
        }
        catch (TransientUpdateException) when (!token.IsCancellationRequested)
        {
            // Only a temporary transport failure keeps this release's bounded partial file.
            keepForRetry = true;
            throw;
        }
        catch (OperationCanceledException error) when (!token.IsCancellationRequested)
        {
            keepForRetry = true;
            throw new IOException("更新下载已超过 20 分钟，进度已暂存，可继续下载；取消或退出会清理。", error);
        }
        finally
        {
            if ((!keepForRetry || token.IsCancellationRequested) && File.Exists(partial)) File.Delete(partial);
        }
    }

    private async Task TransferSourceAsync(NativeRelease release, Uri source, string partial,
        IProgress<double>? progress, IProgress<string>? status, CancellationToken token)
    {
        for (int attempt = 0; ; attempt++)
        {
            try
            {
                if (!File.Exists(partial) || new FileInfo(partial).Length != release.Size)
                    await TransferAttemptAsync(release, source, partial, progress, status, token);
                return;
            }
            catch (TransientUpdateException) when (attempt < 2 && !token.IsCancellationRequested)
            {
                status?.Report($"{(source.Host == "gitee.com" ? "国内镜像" : "GitHub")}连接中断，正在续传（{attempt + 2}/3）…");
                await Task.Delay(TimeSpan.FromSeconds(attempt + 1), token);
            }
        }
    }

    private static void CheckCacheFile(string path)
    {
        if ((File.Exists(path) || Directory.Exists(path)) &&
            (File.GetAttributes(path) & (FileAttributes.ReparsePoint | FileAttributes.Directory)) != 0)
            throw new IOException("更新临时文件不是普通文件。");
    }

    public static void CleanDownloadCache(string cache)
    {
        cache = UserDataStore.ValidateDirectory(cache);
        if (!Directory.Exists(cache)) return;
        foreach (string directory in Directory.EnumerateDirectories(cache))
        {
            if (!Guid.TryParseExact(Path.GetFileName(directory), "N", out _)) continue;
            UserDataStore.ValidateDirectory(directory);
            string leasePath = Path.Combine(directory, "download.lock");
            CheckCacheFile(leasePath);
            using (var lease = new FileStream(leasePath, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None))
                foreach (string name in new[] { "installer.partial", "Open-Revo-Setup-x64.exe" })
                {
                    string file = Path.Combine(directory, name);
                    CheckCacheFile(file);
                    if (File.Exists(file)) File.Delete(file);
                }
            File.Delete(leasePath);
            // Retain diagnostics and unknown files. Never recursively remove a directory.
            if (!Directory.EnumerateFileSystemEntries(directory).Any()) Directory.Delete(directory, false);
        }
    }

    private async Task TransferAttemptAsync(NativeRelease release, Uri source, string partial,
        IProgress<double>? progress, IProgress<string>? status, CancellationToken token)
    {
        long offset = File.Exists(partial) ? new FileInfo(partial).Length : 0;
        using var request = new HttpRequestMessage(HttpMethod.Get, source);
        request.Headers.UserAgent.ParseAdd("OpenRevo-Native-Updater/" + release.Version.ToString(3));
        request.Headers.AcceptEncoding.ParseAdd("identity");
        if (offset > 0) request.Headers.Range = new RangeHeaderValue(offset, null);
        using var response = await SendUpdateRequestAsync(request, token);
        long responseEnd = release.Size - 1;
        long received = offset;
        if (response.StatusCode == HttpStatusCode.PartialContent)
        {
            var range = response.Content.Headers.ContentRange;
            if (range?.Unit != "bytes" || range.From != offset || range.Length != release.Size ||
                range.To is not long end || end < offset || end >= release.Size)
                throw new UpdateSourceException("续传范围与发布信息不符，已停止下载。");
            responseEnd = end;
        }
        else if (response.StatusCode == HttpStatusCode.OK)
        {
            if (offset > 0) status?.Report("更新源暂不支持范围请求，正在恢复到已下载位置…");
            // Some mirrors return the full body even for Range. Preserve the local
            // prefix through further interruptions; discard duplicate network bytes.
            received = 0;
        }
        else throw new UpdateSourceException("更新源返回了无效的下载响应。");
        if (response.Content.Headers.ContentLength is long length && length != responseEnd - received + 1)
            throw new UpdateSourceException("下载长度与发布信息不符。");
        if (response.Content.Headers.ContentEncoding.Any(e => !e.Equals("identity", StringComparison.OrdinalIgnoreCase)) ||
            response.Content.Headers.ContentType?.MediaType is "text/html" or "application/xhtml+xml")
            throw new UpdateSourceException("更新源未返回安装包，可能需要登录。请打开发布页。");
        await using var input = await response.Content.ReadAsStreamAsync(token);
        await using var output = new FileStream(partial, FileMode.OpenOrCreate, FileAccess.Write, FileShare.None, 65536, true);
        output.SetLength(offset);
        output.Position = offset;
        progress?.Report(Math.Min(.99, (double)offset / release.Size));
        byte[] buffer = new byte[65536];
        using var idle = CancellationTokenSource.CreateLinkedTokenSource(token);
        while (true)
        {
            int count;
            idle.CancelAfter(TimeSpan.FromSeconds(30));
            try { count = await input.ReadAsync(buffer, idle.Token); }
            catch (OperationCanceledException error) when (!token.IsCancellationRequested)
            { throw new TransientUpdateException("下载连续 30 秒没有响应。", error); }
            catch (IOException error) { throw new TransientUpdateException("下载连接已中断。", error); }
            catch (HttpRequestException error) { throw new TransientUpdateException("下载连接已中断。", error); }
            finally { idle.CancelAfter(Timeout.InfiniteTimeSpan); }
            if (count == 0) break;
            if (received + count > responseEnd + 1) throw new UpdateSourceException("下载超过声明长度。");
            int skip = (int)Math.Min(count, Math.Max(0, offset - received));
            received += count;
            // Disk errors are not network errors: never retry them as a transfer failure.
            if (skip < count) await output.WriteAsync(buffer.AsMemory(skip, count - skip), token);
            progress?.Report(Math.Min(.99, (double)output.Position / release.Size));
        }
        if (received != responseEnd + 1 || output.Position != release.Size)
            throw new TransientUpdateException("下载尚未完成，尝试恢复连接。");
    }
}
