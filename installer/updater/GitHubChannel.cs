using System.Net;
using System.Text.Json;

namespace OpenMe.Update;

// The catalog selects a version and digest. It never supplies a navigable URL.
internal sealed record NativeRelease(Version Version, long Size, string Sha256, string? Notes)
{
    internal string Tag => "v" + Version;
    internal string Name => $"Open-Me-{Version}-Setup-x64.exe";
    internal string Installer => $"{ReleaseUpdater.ReleasesPage}/download/{Tag}/{Name}";
}

internal sealed partial class ReleaseUpdater(HttpClient client)
{
    const string Repository = "csucm/Open-Me";
    internal const string ProjectPage = "https://github.com/" + Repository;
    internal const string ReleasesPage = ProjectPage + "/releases";
    internal const string Catalog = "https://api.github.com/repos/" + Repository + "/releases?per_page=100";
    const long MaximumSize = 512L * 1024 * 1024;
    const int CatalogLimit = 4 * 1024 * 1024;

    internal static NativeRelease? ParseReleases(string json, Version current)
    {
        using var doc = JsonDocument.Parse(json);
        if (doc.RootElement.ValueKind != JsonValueKind.Array) throw new IOException("发布列表无效。");
        Version latest = current;
        JsonElement selected = default;
        foreach (var item in doc.RootElement.EnumerateArray())
        {
            if (item.GetProperty("draft").GetBoolean()) continue;
            // A public prerelease may carry the same canonical three-part tag.
            string tag = item.GetProperty("tag_name").GetString() ?? "";
            if (!tag.StartsWith('v') || !Version.TryParse(tag.AsSpan(1), out var version)
                || version.Build < 0 || version.Revision >= 0 || tag != "v" + version
                || version <= latest) continue;
            latest = version;
            selected = item;
        }
        if (latest == current) return null;
        string? notes = selected.TryGetProperty("body", out var body) && body.ValueKind == JsonValueKind.String
            ? body.GetString() : null;
        var release = new NativeRelease(latest, 0, "", notes);
        var assets = selected.GetProperty("assets").EnumerateArray()
            .Where(a => a.GetProperty("name").GetString() == release.Name).Take(2).ToArray();
        if (assets.Length != 1) throw new IOException("需要唯一的 Open-Me x64 安装包。");
        var asset = assets[0];
        if (asset.GetProperty("browser_download_url").GetString() != release.Installer)
            throw new IOException("安装包地址与发布版本不符。");
        long size = asset.GetProperty("size").GetInt64();
        string? digest = asset.TryGetProperty("digest", out var hash) ? hash.GetString() : null;
        if (size is <= 0 or > MaximumSize || digest is not { Length: 71 }
            || !digest.StartsWith("sha256:", StringComparison.Ordinal) || !digest[7..].All(Uri.IsHexDigit))
            throw new IOException("安装包长度或摘要无效。");
        return release with { Size = size, Sha256 = digest[7..].ToUpperInvariant() };
    }

    sealed class TransientFailure(string message, Exception? cause = null) : IOException(message, cause);

    async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken token)
    {
        request.Headers.UserAgent.ParseAdd("Open-Me-Updater/0.7.5");
        using var headers = CancellationTokenSource.CreateLinkedTokenSource(token);
        headers.CancelAfter(TimeSpan.FromSeconds(15));
        HttpResponseMessage response;
        try { response = await client.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, headers.Token); }
        catch (OperationCanceledException e) when (!token.IsCancellationRequested)
        { throw new TransientFailure("连接更新源超时。", e); }
        catch (HttpRequestException e) { throw new TransientFailure("连接更新源失败。", e); }
        if ((int)response.StatusCode is 408 or 500 or 502 or 503 or 504)
        {
            response.Dispose();
            throw new TransientFailure("更新源暂时不可用。");
        }
        return response;
    }

    internal async Task<NativeRelease?> CheckAsync(Version current, CancellationToken token)
    {
        using var budget = CancellationTokenSource.CreateLinkedTokenSource(token);
        budget.CancelAfter(TimeSpan.FromSeconds(18));
        for (int attempt = 1; ; attempt++)
        {
            try
            {
                using var request = new HttpRequestMessage(HttpMethod.Get, Catalog);
                request.Headers.Accept.ParseAdd("application/vnd.github+json");
                using var response = await SendAsync(request, budget.Token);
                if (response.StatusCode != HttpStatusCode.OK) throw new IOException("无法读取 GitHub 版本列表。");
                await response.Content.LoadIntoBufferAsync(CatalogLimit, budget.Token);
                var result = ParseReleases(await response.Content.ReadAsStringAsync(budget.Token), current);
                budget.Token.ThrowIfCancellationRequested();
                return result;
            }
            catch (Exception e) when (attempt < 3 && !budget.IsCancellationRequested
                && e is TransientFailure or HttpRequestException)
            {
                await Task.Delay(TimeSpan.FromSeconds(attempt), budget.Token);
            }
        }
    }
}
