// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using OpenRevo.Frontend.Presentation;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;

namespace OpenRevo.Native.ResidentSupport;
// Operational diagnostics are independent of optional verbose/debug logging.
// Each process has its own file; a failed disk write never stops a hardware action.
public sealed class DiagnosticJournal
{
    private readonly object gate = new();
    private readonly Queue<JsonElement> recent = new();
    private readonly Dictionary<string, (DateTimeOffset at, int suppressed)> repeated = new();
    private readonly int maxBytes, retainedSessions;
    private bool diskWrites = true;
    public string Session { get; } = $"{DateTimeOffset.UtcNow:yyyyMMddTHHmmssfff}-{Environment.ProcessId}-{Guid.NewGuid():N}";
    public string? DirectoryPath { get; }
    public string? FilePath => DirectoryPath == null ? null : Path.Combine(DirectoryPath, "session-" + Session + ".jsonl");
    public string? LastWriteError { get; private set; }

    public DiagnosticJournal(string? directory, int maxBytes = 1024 * 1024, int retainedSessions = 8)
    {
        DirectoryPath = directory;
        this.maxBytes = Math.Max(1024, maxBytes);
        this.retainedSessions = Math.Clamp(retainedSessions, 1, 16);
    }

    public void SetDiskWrites(bool enabled)
    {
        lock (gate)
            diskWrites = enabled;
    }

    public void Write(string name, string level = "info", object? data = null, Exception? error = null, string? operation = null, bool throttle = false)
    {
        try
        {
            lock (gate)
            {
                int suppressed = 0;
                if (throttle)
                {
                    string key = name + ":" + error?.GetType().Name + ":" + error?.HResult + ":" + error?.Message;
                    if (repeated.TryGetValue(key, out var prior) && DateTimeOffset.UtcNow - prior.at < TimeSpan.FromSeconds(30))
                    {
                        repeated[key] = (prior.at, prior.suppressed + 1);
                        return;
                    }

                    if (repeated.TryGetValue(key, out prior))
                        suppressed = prior.suppressed;
                    if (repeated.Count > 128)
                        repeated.Clear();
                    repeated[key] = (DateTimeOffset.UtcNow, 0);
                }

                var fields = new JsonObject
                {
                    ["schema"] = 1,
                    ["at"] = DateTimeOffset.UtcNow,
                    ["session"] = Session,
                    ["pid"] = Environment.ProcessId,
                    ["thread"] = Environment.CurrentManagedThreadId,
                    ["level"] = level,
                    ["eventId"] = Limit(name, 100),
                    ["operation"] = operation,
                    ["suppressed"] = suppressed,
                    ["data"] = SafeData(data),
                    ["exception"] = ExceptionData(error)
                };
                var entry = JsonSerializer.SerializeToElement(fields, DiagnosticJsonContext.Default.JsonObject);
                if (recent.Count >= 256)
                    recent.Dequeue();
                recent.Enqueue(entry);
                if (!diskWrites || FilePath == null)
                    return;
                try
                {
                    Directory.CreateDirectory(DirectoryPath!);
                    bool newSession = !File.Exists(FilePath);
                    byte[] bytes = Encoding.UTF8.GetBytes(entry.GetRawText() + "\n");
                    if (File.Exists(FilePath) && new FileInfo(FilePath).Length + bytes.Length > maxBytes)
                    {
                        for (int i = 2; i >= 1; i--)
                        {
                            string old = FilePath + "." + i;
                            if (File.Exists(old))
                                File.Move(old, FilePath + "." + (i + 1), true);
                        }

                        File.Move(FilePath, FilePath + ".1", true);
                    }

                    using (var stream = new FileStream(FilePath, FileMode.Append, FileAccess.Write, FileShare.ReadWrite))
                    {
                        stream.Write(bytes);
                        stream.Flush();
                    }

                    LastWriteError = null;
                    if (newSession)
                        Prune();
                }
                catch (Exception e)when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
                {
                    LastWriteError = $"{e.GetType().Name} 0x{e.HResult:X8}: {Scrub(e.Message)}";
                }
            }
        }
        catch
        { /* Diagnostics must not replace the original error. */
        }
    }

    private void Prune()
    {
        var groups = Directory.GetFiles(DirectoryPath!, "session-*.jsonl*").GroupBy(p => p.Split(".jsonl", StringSplitOptions.None)[0]).OrderByDescending(g => g.Max(File.GetLastWriteTimeUtc)).ToArray();
        foreach (var group in groups.Skip(retainedSessions))
            if (!group.Key.EndsWith("session-" + Session, StringComparison.Ordinal))
                foreach (string path in group)
                    try
                    {
                        File.Delete(path);
                    }
                    catch (IOException)
                    {
                    }
                    catch (UnauthorizedAccessException)
                    {
                    }
    }

    public JsonObject Snapshot()
    {
        lock (gate)
        {
            int bytes = 0;
            var events = new List<JsonElement>();
            foreach (var entry in recent.Reverse())
            {
                int size = Encoding.UTF8.GetByteCount(entry.GetRawText());
                if (bytes + size > 256 * 1024)
                    break;
                bytes += size;
                events.Add(entry);
            }

            events.Reverse();
            var items = new JsonArray();
            foreach (var entry in events)
                items.Add(JsonNode.Parse(entry.GetRawText()));
            return new JsonObject
            {
                ["schema"] = 1,
                ["Session"] = Session,
                ["directory"] = DirectoryPath,
                ["file"] = FilePath,
                ["LastWriteError"] = LastWriteError,
                ["memoryCapacity"] = 256,
                ["eventsTruncated"] = events.Count < recent.Count,
                ["exportLimitBytes"] = 256 * 1024,
                ["events"] = items
            };
        }
    }

    public static string Scrub(string? text, int limit = 16000)
    {
        if (string.IsNullOrEmpty(text))
            return text ?? "";
        string value = Regex.Replace(text, @"(?i)[a-z]:[\\/]Users[\\/][^\\/\s""<>]+", "%USERPROFILE%");
        value = Regex.Replace(value, @"S-1-(?:\d+-){2,}\d+", "<user-sid>", RegexOptions.IgnoreCase);
        value = Regex.Replace(value, @"(?i)(password|token|secret|authorization|cookie)([""']?\s*[:=]\s*)([""'])(.*?)\3", "$1$2$3<redacted>$3");
        value = Regex.Replace(value, @"(?i)(password|token|secret|authorization|cookie)([""']?\s*[:=]\s*)[^\s,;""'}]+", "$1$2<redacted>");
        return Limit(value, limit);
    }

    private static string Limit(string text, int size) => text.Length <= size ? text : text[..size] + "…<truncated>";
    private static JsonArray? ExceptionData(Exception? error)
    {
        if (error == null)
            return null;
        var chain = new JsonArray();
        for (Exception? e = error; e != null && chain.Count < 8; e = e.InnerException)
            chain.Add((JsonNode)new JsonObject { ["type"] = e.GetType().FullName, ["message"] = Scrub(e.Message), ["hresult"] = $"0x{e.HResult:X8}", ["win32"] = e is System.ComponentModel.Win32Exception w ? (int? )w.NativeErrorCode : null, ["stack"] = Scrub(e.StackTrace) });
        return chain;
    }

    internal static JsonNode? DataNode(object? data)
    {
        if (data == null)
            return null;
        try
        {
            if (data is JsonNode json)
                return JsonSerializer.SerializeToNode(json, DiagnosticJsonContext.Default.JsonNode);
            if (data is JsonElement element)
                return JsonSerializer.SerializeToNode(element, DiagnosticJsonContext.Default.JsonElement);
            if (data is InternalDisplayCandidate candidate)
                return JsonSerializer.SerializeToNode(candidate, DiagnosticJsonContext.Default.InternalDisplayCandidate);
            if (data is InternalDisplayCandidate[] candidates)
                return JsonSerializer.SerializeToNode(candidates, DiagnosticJsonContext.Default.InternalDisplayCandidateArray);
            return JsonSerializer.SerializeToNode(data, new JsonSerializerOptions { MaxDepth = 16 });
        }
        catch (Exception e)
        {
            return new JsonObject
            {
                ["serializationFailed"] = e.GetType().Name
            };
        }
    }

    internal static JsonNode? SafeData(object? data)
    {
        if (data == null)
            return null;
        try
        {
            // Installed callers supply explicit JSON. The object path remains for
            // ordinary JIT consumers pending their separately tracked migration.
            var node = DataNode(data);
            JsonNode? Clean(JsonNode? current, int depth)
            {
                if (current == null)
                    return null;
                if (depth > 10)
                    return JsonValue.Create("<depth-limit>");
                if (current is JsonObject obj)
                {
                    foreach (string key in obj.Select(p => p.Key).ToArray())
                        obj[key] = Regex.IsMatch(key, "password|token|secret|cookie|authorization|credential|^(sid|userId|userName|account)$", RegexOptions.IgnoreCase) ? JsonValue.Create("<redacted>") : Clean(obj[key]?.DeepClone(), depth + 1);
                    return obj;
                }

                if (current is JsonArray array)
                {
                    var result = new JsonArray();
                    foreach (var item in array.Take(128))
                        result.Add(Clean(item?.DeepClone(), depth + 1));
                    return result;
                }

                if (current is JsonValue value && value.TryGetValue<string>(out var s))
                    return JsonValue.Create(Scrub(s));
                return current;
            }

            var clean = Clean(node, 0);
            if (clean?.ToJsonString().Length > 48000)
                return new JsonObject
                {
                    ["truncated"] = true,
                    ["summary"] = Scrub(clean.ToJsonString())
                };
            return clean;
        }
        catch (Exception e)
        {
            return new JsonObject
            {
                ["serializationFailed"] = e.GetType().Name
            };
        }
    }
}

public static class DiagnosticLog
{
    private static DiagnosticJournal journal = new(null);
    private static readonly AsyncLocal<string?> correlation = new();
    public static DiagnosticJournal Current => Volatile.Read(ref journal);

    // The panel uses only the fixed log path; it does not read settings or data pointers.
    public static void StartPanelProcess()
    {
        string? directory = null;
        try
        {
            directory = Path.Combine(PanelDiagnosticPaths.InstallationDirectory, "data", "diagnostics", "runtime");
            DiagnosticDirectory.ValidateDirectory(directory);
            Directory.CreateDirectory(directory);
        }
        catch
        {
            directory = null;
        }

        Interlocked.Exchange(ref journal, new(directory));
        Record("process.started", new JsonObject { ["mode"] = "resident-panel", ["version"] = System.Reflection.Assembly.GetEntryAssembly()?.GetName().Version?.ToString() });
    }

    public static void Record(string name, object? data = null) => Current.Write(name, data: data, operation: correlation.Value);
    internal static void RecordProjectionFailure(Exception error)
    {
        try
        {
            Record("projection.failure", new JsonObject { ["error"] = error?.ToString() ?? "" });
        }
        catch (Exception errorInDiagnostics)
        {
            try
            {
                Record("projection.failure", new JsonObject { ["serializationFailed"] = errorInDiagnostics.GetType().Name });
            }
            catch { /* Diagnostics must not replace the original error. */ }
        }
    }

    internal static void RecordDisplayMode(InternalDisplayCandidate selected, int width, int height, int bits, int hertz)
    {
        try
        {
            Record("display.mode", new JsonObject
            {
                ["selected"] = JsonSerializer.SerializeToNode(selected, DiagnosticJsonContext.Default.InternalDisplayCandidate),
                ["width"] = width,
                ["height"] = height,
                ["bits"] = bits,
                ["hertz"] = hertz
            });
        }
        catch (Exception errorInDiagnostics)
        {
            try
            {
                Record("display.mode", new JsonObject { ["serializationFailed"] = errorInDiagnostics.GetType().Name });
            }
            catch { /* Diagnostics must not alter the display operation. */ }
        }
    }

    public static void Event(string name, string level, object? data = null, bool throttle = false) => Current.Write(name, level, data, operation: correlation.Value, throttle: throttle);
    public static void Failure(string name, Exception error, object? data = null, bool throttle = false) => Current.Write(name, "error", data, error, correlation.Value, throttle);
    public static Operation Begin(string name, object? data = null) => new(name, data);
    public sealed class Operation : IDisposable
    {
        private readonly string name, id = Guid.NewGuid().ToString("N")[..12];
        private readonly string? parent = correlation.Value;
        private readonly Stopwatch timer = Stopwatch.StartNew();
        private bool finished;
        internal Operation(string name, object? data)
        {
            this.name = name;
            correlation.Value = id;
            Current.Write(name + ".started", data: new JsonObject { ["parent"] = parent, ["details"] = DiagnosticJournal.DataNode(data) }, operation: id);
        }

        public void Complete(object? data = null, string outcome = "success")
        {
            if (finished)
                return;
            finished = true;
            Current.Write(name + ".finished", data: new JsonObject { ["outcome"] = outcome, ["elapsedMs"] = timer.ElapsedMilliseconds, ["details"] = DiagnosticJournal.DataNode(data) }, operation: id);
        }

        public void Fail(Exception error, object? data = null)
        {
            if (finished)
                return;
            finished = true;
            Current.Write(name + ".failed", "error", new JsonObject { ["elapsedMs"] = timer.ElapsedMilliseconds, ["details"] = DiagnosticJournal.DataNode(data) }, error, id);
        }

        public void Dispose()
        {
            if (!finished)
                Complete(outcome: "interrupted");
            correlation.Value = parent;
        }
    }

    public static JsonObject Collect(string diagnosticsDirectory, bool includeSharedTemp = true)
    {
        var files = new JsonArray();
        int budget = 1024 * 1024;
        var names = new List<string>();
        string runtime = Path.Combine(diagnosticsDirectory, "runtime");
        string? shared = includeSharedTemp ? Path.Combine(PanelDiagnosticPaths.InstallationDirectory, "data", "diagnostics", "runtime") : null;
        foreach (string dir in new[]
        {
            runtime,
            Current.DirectoryPath,
            shared
        }.OfType<string>().Distinct())
        {
            try
            {
                if (!includeSharedTemp)
                    DiagnosticDirectory.ValidateDirectory(dir);
                if (Directory.Exists(dir))
                    names.AddRange(Directory.GetFiles(dir, "session-*.jsonl*").OrderByDescending(File.GetLastWriteTimeUtc).Take(8));
            }
            catch (Exception error)
            {
                Failure("logs.collect.enumeration", error);
            }
        }

        names = names.Distinct().OrderByDescending(File.GetLastWriteTimeUtc).Take(8).ToList();
        names.AddRange(new[] { "startup-failure.txt", "native.log", "core.log", "boot.log", "mini-runtime-failure.txt", "mini-startup-failure.txt" }.Select(n => Path.Combine(diagnosticsDirectory, n)));
        if (Directory.Exists(diagnosticsDirectory))
            names.AddRange(Directory.GetFiles(diagnosticsDirectory, "mini-presentation-*.log").OrderByDescending(File.GetLastWriteTimeUtc).Take(8));
        // HardwareSession writes the audit beside diagnostics, in the data root.
        string dataDirectory = Path.GetDirectoryName(Path.TrimEndingDirectorySeparator(Path.GetFullPath(diagnosticsDirectory))) ?? diagnosticsDirectory;
        names.InsertRange(0, Enumerable.Range(0, 4).Select(i => Path.Combine(dataDirectory, "hardware-audit.jsonl" + (i == 0 ? "" : "." + i))));
        foreach (string path in names)
        {
            if (budget <= 0)
                break;
            try
            {
                if (!File.Exists(path) || !includeSharedTemp && (File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0)
                    continue;
                using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                int size = (int)Math.Min(stream.Length, Math.Min(128 * 1024, budget));
                bool truncated = stream.Length > size;
                long offset = stream.Length - size;
                stream.Seek(offset, SeekOrigin.Begin);
                byte[] bytes = new byte[size];
                int count = 0;
                while (count < size)
                {
                    int read = stream.Read(bytes, count, size - count);
                    if (read == 0)
                        break;
                    count += read;
                }

                budget -= count;
                bool jsonLines = path.Contains(".jsonl", StringComparison.Ordinal);
                int start = 0, end = count;
                if (jsonLines)
                {
                    if (offset > 0)
                    {
                        int first = Array.IndexOf(bytes, (byte)'\n', 0, count);
                        start = first < 0 ? count : first + 1;
                    }

                    int last = Array.LastIndexOf(bytes, (byte)'\n', count - 1, count);
                    end = last < start ? start : last + 1;
                    truncated |= start > 0 || end < count;
                }

                string content = DiagnosticJournal.Scrub(Encoding.UTF8.GetString(bytes, start, end - start), int.MaxValue);
                files.Add((JsonNode)new JsonObject { ["name"] = Path.GetFileName(path), ["modifiedAtUtc"] = File.GetLastWriteTimeUtc(path), ["bytes"] = stream.Length, ["truncated"] = truncated, ["omittedPrefixBytes"] = offset + start, ["omittedSuffixBytes"] = count - end, ["exportedBytes"] = Encoding.UTF8.GetByteCount(content), ["content"] = content });
            }
            catch (Exception e)when (e is IOException or UnauthorizedAccessException)
            {
                files.Add((JsonNode)new JsonObject { ["name"] = Path.GetFileName(path), ["readError"] = DiagnosticJournal.Scrub(e.Message), ["hresult"] = $"0x{e.HResult:X8}" });
            }
        }

        return new JsonObject
        {
            ["schema"] = 2,
            ["collectorPid"] = Environment.ProcessId,
            ["collectedAtUtc"] = DateTimeOffset.UtcNow,
            ["current"] = Current.Snapshot(),
            ["files"] = files,
            ["totalReadLimitBytes"] = 1024 * 1024
        };
    }

    // Called only by the ordinary-privilege panel. Tools must not adopt or
    // enumerate an unauthenticated shared temporary directory on its behalf.
    public static JsonObject CollectPanel() => Current.DirectoryPath is { } directory ? Collect(Path.GetDirectoryName(directory)!, includeSharedTemp: false) : new JsonObject
    {
        ["schema"] = 1,
        ["current"] = Current.Snapshot(),
        ["files"] = new JsonArray(),
        ["totalReadLimitBytes"] = 1024 * 1024
    };
    public static void SanitizeReport(JsonNode? node)
    {
        if (node is JsonObject fields)
        {
            foreach (string key in fields.Select(p => p.Key).ToArray())
            {
                if (Regex.IsMatch(key, "password|token|secret|cookie|authorization|credential|^(sid|userId|userName|account|serial|serialNumber)$", RegexOptions.IgnoreCase))
                    fields[key] = "<redacted>";
                else if (fields[key] is JsonValue value && value.TryGetValue<string>(out var text))
                    // File content has already been bounded at complete-line
                    // boundaries by Collect. Redaction must not cut it again.
                    fields[key] = DiagnosticJournal.Scrub(text, key == "content" ? int.MaxValue : 8192);
                else
                    SanitizeReport(fields[key]);
            }
        }
        else if (node is JsonArray items)
            for (int i = 0; i < items.Count; i++)
                if (items[i] is JsonValue value && value.TryGetValue<string>(out var text))
                    items[i] = DiagnosticJournal.Scrub(text, 8192);
                else
                    SanitizeReport(items[i]);
    }
}
