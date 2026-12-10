using System.Diagnostics;
using System.Net.Http;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace OpenRevo.Core;

public sealed record NativeRelease(Version Version, string Tag, Uri Installer, long Size, string Sha256,
    string? Notes = null);
public sealed record DownloadedUpdate(NativeRelease Release, string Path);

public sealed partial class ReleaseUpdater
{
    public const string Repository = "csucm/open-revo-winUI3";
    public const string ReleasesPage = "https://github.com/" + Repository + "/releases";
    public const long MaximumInstallerSize = 512L * 1024 * 1024;
    private readonly HttpClient client;
    public ReleaseUpdater(HttpClient client) => this.client = client;

    // The installed 0.7.0 updater accepts an explicit zero revision and treats
    // it as newer than an omitted revision. Keep that identity after upgrading.
    public static Version InstalledUpdateVersion(Version publicVersion) =>
        publicVersion == new Version(0, 7, 0) ? new Version(0, 7, 0, 0) : publicVersion;

    public static NativeRelease? ParseReleases(string json, Version current)
    {
        using var doc = JsonDocument.Parse(json);
        if (doc.RootElement.ValueKind != JsonValueKind.Array) throw new IOException("发布信息格式无效。");
        JsonElement? latest = null; Version? version = null;
        var currentPublicVersion = (current.Major, current.Minor, current.Build);
        foreach (var release in doc.RootElement.EnumerateArray())
        {
            if (release.GetProperty("draft").GetBoolean()) continue;
            string tag = release.GetProperty("tag_name").GetString() ?? "";
            // Native community releases currently use GitHub's prerelease flag.
            if (!tag.StartsWith("native-v", StringComparison.Ordinal) || !Version.TryParse(tag[8..], out var candidate)) continue;
            if (candidate.Build < 0 || candidate.Revision > 0) continue;
            if ((candidate.Major, candidate.Minor, candidate.Build).CompareTo(currentPublicVersion) <= 0 ||
                version != null && candidate <= version) continue;
            latest = release; version = candidate;
        }
        if (latest == null || version == null) return null;
        var selected = latest.Value;
        string expectedName = $"Open-Revo-{version.ToString(3)}-Setup-x64.exe";
        var assets = selected.GetProperty("assets").EnumerateArray().Where(a => a.GetProperty("name").GetString() == expectedName).ToArray();
        if (assets.Length != 1) throw new IOException("新版缺少唯一的 x64 安装包，请查看发布页。");
        var asset = assets[0]; string releaseTag = selected.GetProperty("tag_name").GetString()!;
        string expectedUrl = $"https://github.com/{Repository}/releases/download/{releaseTag}/{expectedName}";
        string? actualUrl = asset.GetProperty("browser_download_url").GetString();
        if (!Uri.TryCreate(actualUrl, UriKind.Absolute, out var actual) || actual.Scheme != "https" ||
            !actual.Host.Equals("github.com", StringComparison.OrdinalIgnoreCase) || !actual.IsDefaultPort ||
            actual.UserInfo.Length != 0 || actual.Query.Length != 0 || actual.Fragment.Length != 0 ||
            !actual.AbsolutePath.StartsWith("/" + Repository + "/", StringComparison.OrdinalIgnoreCase) ||
            actual.AbsolutePath[(Repository.Length + 2)..] != $"releases/download/{releaseTag}/{expectedName}")
            throw new IOException("安装包地址不属于本软件发布源。");
        long size = asset.GetProperty("size").GetInt64();
        string digest = asset.TryGetProperty("digest", out var d) ? d.GetString() ?? "" : "";
        if (size <= 0 || size > MaximumInstallerSize || !digest.StartsWith("sha256:", StringComparison.Ordinal) || digest.Length != 71 || !digest[7..].All(Uri.IsHexDigit))
            throw new IOException("安装包长度或 SHA256 信息不完整，已停止更新。");
        string? notes = selected.TryGetProperty("body", out var body) && body.ValueKind == JsonValueKind.String
            ? body.GetString() : null;
        if (notes?.Length > 32768) notes = notes[..32768] + "\n\n完整说明请查看发布页。";
        return new(version, releaseTag, new Uri(expectedUrl), size, digest[7..], notes);
    }

    public async Task<NativeRelease?> CheckAsync(Version current, CancellationToken token = default)
    {
        token.ThrowIfCancellationRequested();
        Exception? domesticFailure = null;
        try
        {
            var domestic = await CheckDomesticCatalogAsync(current, token);
            token.ThrowIfCancellationRequested();
            if (domestic != null) return domestic;
        }
        catch (Exception error) when (!token.IsCancellationRequested && IsCatalogFailure(error))
        {
            domesticFailure = error;
        }
        DiagnosticLog.Record("update.catalog.github.fallback", new System.Text.Json.Nodes.JsonObject {
            ["reason"] = domesticFailure is null ? "domestic-current" : CatalogError(domesticFailure),
        });

        token.ThrowIfCancellationRequested();
        // The domestic source owns its 8-second deadline. Give the fallback a
        // separate budget, with both deadlines inside the resident's 30 seconds.
        using var githubBudget = CancellationTokenSource.CreateLinkedTokenSource(token);
        githubBudget.CancelAfter(TimeSpan.FromSeconds(18));
        try
        {
            for (int attempt = 0; ; attempt++)
            {
                try
                {
                    using var request = new HttpRequestMessage(HttpMethod.Get, $"https://api.github.com/repos/{Repository}/releases?per_page=100");
                    request.Headers.UserAgent.ParseAdd("OpenRevo-Native/" + current);
                    request.Headers.Accept.ParseAdd("application/vnd.github+json");
                    using var response = await SendUpdateRequestAsync(request, githubBudget.Token);
                    await response.Content.LoadIntoBufferAsync(4 * 1024 * 1024, githubBudget.Token);
                    var release = ParseReleases(await response.Content.ReadAsStringAsync(githubBudget.Token), current);
                    token.ThrowIfCancellationRequested();
                    return release;
                }
                catch (Exception error) when (attempt < 2 && !githubBudget.IsCancellationRequested &&
                    error is TransientUpdateException or HttpRequestException)
                {
                    await Task.Delay(TimeSpan.FromSeconds(attempt + 1), githubBudget.Token);
                }
            }
        }
        catch (Exception error) when (!token.IsCancellationRequested && IsCatalogFailure(error))
        {
            string githubError = CatalogError(error);
            DiagnosticLog.Record("update.catalog.github.failed", new System.Text.Json.Nodes.JsonObject { ["reason"] = githubError });
            token.ThrowIfCancellationRequested();
            if (domesticFailure is null) return null;
            throw new IOException($"Gitee：{CatalogError(domesticFailure)} GitHub：{githubError}",
                new AggregateException(domesticFailure, error));
        }
    }

    private static bool IsCatalogFailure(Exception error) => error is IOException or HttpRequestException or
        OperationCanceledException or JsonException or FormatException or CryptographicException or KeyNotFoundException or InvalidOperationException;

    private static string CatalogError(Exception error) =>
        error is OperationCanceledException ? "读取超时。" : error.Message;

    public static void StartInstallerAfterExit(DownloadedUpdate update, string installDirectory)
    {
        installDirectory = System.IO.Path.TrimEndingDirectorySeparator(System.IO.Path.GetFullPath(installDirectory));
        if (!File.Exists(System.IO.Path.Combine(installDirectory, "unins000.exe"))) throw new IOException("当前为源码预览。请先安装社区版，再使用自动安装更新。");
        // The helper lives outside the installed files, verifies again after the
        // parent exits, and never force-closes this or another running instance.
        string script = BuildInstallScript(update, installDirectory, Environment.ProcessId, Process.GetCurrentProcess().StartTime.ToUniversalTime().Ticks);
        var start = new ProcessStartInfo(System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), "WindowsPowerShell/v1.0/powershell.exe"))
        { UseShellExecute = false, CreateNoWindow = true, WindowStyle = ProcessWindowStyle.Hidden };
        foreach (string arg in new[] { "-NoProfile", "-NonInteractive", "-EncodedCommand", Convert.ToBase64String(Encoding.Unicode.GetBytes(script)) }) start.ArgumentList.Add(arg);
        using var process = Process.Start(start) ?? throw new IOException("无法启动更新安装助手。");
    }

    public static string BuildInstallScript(DownloadedUpdate update, string directory, int pid, long startedTicks)
    {
        static string Quote(string value) => "'" + value.Replace("'", "''") + "'";
        return $$"""
            $ErrorActionPreference='Stop'
            $installer={{Quote(update.Path)}}
            $target={{Quote(directory)}}
            $log=[IO.Path]::Combine([IO.Path]::GetDirectoryName($installer),'install.log')
            $ordinary=$false
            try {
              $parent=Get-Process -Id {{pid}} -ErrorAction SilentlyContinue
              if($parent -and $parent.StartTime.ToUniversalTime().Ticks -eq {{startedTicks}}) {
                if(-not $parent.WaitForExit(120000)) { throw 'Application did not exit. Update cancelled.' }
              }
              $file=Get-Item -LiteralPath $installer -Force
              if($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Installer is not an ordinary file.' }
              $ordinary=$true
              $sha=[System.Security.Cryptography.SHA256]::Create()
              try {
                $stream=[IO.File]::Open($installer,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
                try {
                  if($stream.Length -ne {{update.Release.Size}}) { throw 'Installer size mismatch.' }
                  $actualHash=([System.BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-','')
                  if($actualHash -ne {{Quote(update.Release.Sha256)}}) { throw 'Installer SHA256 mismatch.' }
                  $arguments='/NORESTART /NOCLOSEAPPLICATIONS /DIR="'+$target+'" /LOG="'+$log+'"'
                  $setup=Start-Process -FilePath $installer -ArgumentList $arguments -PassThru -Wait -WindowStyle Normal
                  if($setup.ExitCode -ne 0) { throw ('Setup exit code: '+$setup.ExitCode) }
                }
                finally { $stream.Dispose() }
              } finally { $sha.Dispose() }
            } catch { $_ | Out-String | Add-Content -LiteralPath ($log+'.error.txt'); exit 1 }
            finally {
              for($cleanupTry=0;$ordinary -and $cleanupTry -lt 5;$cleanupTry++) {
                try {
                  if(Test-Path -LiteralPath $installer) { Remove-Item -LiteralPath $installer -Force -ErrorAction Stop }
                  break
                } catch {
                  if($cleanupTry -eq 4) { $_ | Out-String | Add-Content -LiteralPath ($log+'.cleanup-error.txt') }
                  else { Start-Sleep -Milliseconds 200 }
                }
              }
            }
            """;
    }
}
