#if VISUAL_BOUNDARY_CANDIDATE
using System.Security.Cryptography;
using System.Text.Json;

namespace OpenRevo.Frontend;

public static class AdmittedReadonlyRoot
{
    private const int ManifestLimit = 4 * 1024 * 1024;
    private const string BridgeName = "openrevo_native_bridge.dll";
    private const string NarrowBridgeHash = "11b0ea06c435bbc1fe4b04d00f89554a30bb1c3e7b14e4062b047d18e88f6808";
    private static readonly (string Leaf, string Role, long Bytes, string Hash)[] leaves = [
        (BridgeName, "native-library", 365056, NarrowBridgeHash),
        ("projection-contract-manifest.json", "resource", 385, "59602461c17783dc8e051e7392c1b6135676108a54b9d994fa9b22b39c0b5fd9"),
        ("sensor-contract-manifest.json", "resource", 946, "459096f165e352d2521b972b90c8e4d221092516b2b4ae6939cd41e8439b05d9")];

    public static string Resolve(string admittedComposition)
    {
        if (!Path.IsPathFullyQualified(admittedComposition) ||
            Path.GetFullPath(admittedComposition) != Path.TrimEndingDirectorySeparator(admittedComposition))
            throw Fail("An explicit canonical admitted composition is required.");
        for (var ancestor = new DirectoryInfo(admittedComposition); ancestor != null; ancestor = ancestor.Parent)
            Ordinary(ancestor.FullName, true);

        using var document = ReadManifest(Path.Combine(admittedComposition, "composition-manifest.json"), out _);
        JsonElement composition = document.RootElement;
        Header(composition, "composition");
        JsonElement files = Array(composition, "files");
        JsonElement anchor = Unique(Array(composition, "components"), "component", "core");
        Match(anchor, "component", "core");
        Match(anchor, "path", "core-manifest.json");
        string coreId = Text(anchor, "input_id");
        if (coreId.Length == 0) throw Fail("Core component identity is empty.");
        var coreIdentity = Identity(anchor);
        if (coreIdentity.Bytes > ManifestLimit) throw Fail("Core manifest length invalid.");

        using var coreDocument = ReadManifest(Path.Combine(admittedComposition, "core-manifest.json"), out byte[] coreBytes);
        if (coreBytes.LongLength != coreIdentity.Bytes ||
            Convert.ToHexStringLower(SHA256.HashData(coreBytes)) != coreIdentity.Hash)
            throw Fail("Core manifest differs from its composition anchor.");
        JsonElement core = coreDocument.RootElement;
        Header(core, "core");
        Match(core, "input_id", coreId);
        if (!JsonElement.DeepEquals(Property(core, "contract"), Property(composition, "contract")))
            throw Fail("Core and composition contracts differ.");

        JsonElement parent = Unique(files, "path", BridgeName, path: true);
        Match(parent, "path", BridgeName);
        Match(parent, "role", "bridge-library");
        Match(parent, "source_component", "core");
        Match(parent, "source_path", BridgeName);
        var parentIdentity = Identity(parent);
        if (parentIdentity.Hash == NarrowBridgeHash) throw Fail("The parent bridge cannot be the readonly module.");
        JsonElement coreParent = Unique(Array(core, "files"), "path", BridgeName, path: true);
        Match(coreParent, "path", BridgeName);
        Match(coreParent, "role", "bridge-library");
        if (Identity(coreParent) != parentIdentity) throw Fail("Parent bridge is not anchored to Core.");

        string[] rootEntries = Directory.GetFileSystemEntries(admittedComposition);
        if (rootEntries.Count(p => string.Equals(Path.GetFileName(p), BridgeName, StringComparison.OrdinalIgnoreCase)) != 1)
            throw Fail("Parent bridge disk entry is missing or duplicated.");
        VerifyFile(Path.Combine(admittedComposition, BridgeName), parentIdentity.Bytes, parentIdentity.Hash);
        RejectPanelCopies(rootEntries, files);

        string root = Path.Combine(admittedComposition, "ui-readonly");
        Ordinary(root, true);
        var entries = Directory.GetFileSystemEntries(root);
        if (entries.Length != 3 || entries.Any(p => !leaves.Any(l =>
                string.Equals(l.Leaf, Path.GetFileName(p), StringComparison.Ordinal))))
            throw Fail("Readonly subtree must contain exactly three leaves.");
        int readonlyCount = 0;
        foreach (JsonElement file in files.EnumerateArray())
            if (WindowsPath(Text(file, "path")).StartsWith("ui-readonly/", StringComparison.OrdinalIgnoreCase))
                readonlyCount++;
        if (readonlyCount != 3) throw Fail("Readonly manifest must enumerate exactly three leaves.");
        foreach (var leaf in leaves)
        {
            string relative = "ui-readonly/" + leaf.Leaf;
            JsonElement entry = Unique(files, "path", relative, path: true);
            Match(entry, "path", relative);
            Match(entry, "role", leaf.Role);
            Match(entry, "source_component", "ui");
            if (Identity(entry) != (leaf.Bytes, leaf.Hash)) throw Fail("Readonly composition identity differs.");
            VerifyFile(Path.Combine(root, leaf.Leaf), leaf.Bytes, leaf.Hash);
        }
        return root;
    }

    private static void RejectPanelCopies(string[] rootEntries, JsonElement files)
    {
        foreach (JsonElement file in files.EnumerateArray())
        {
            string path = WindowsPath(Text(file, "path"));
            if (IsPanelPath(path) && string.Equals(path[(path.LastIndexOf('/') + 1)..], BridgeName, StringComparison.OrdinalIgnoreCase))
                throw Fail("A panel manifest contains a duplicate native bridge basename.");
        }
        // Startup admission only: include unlisted disk copies and case variants,
        // without traversing reparse points or loading either native module.
        foreach (string entry in rootEntries)
        {
            string name = Path.GetFileName(entry);
            if (!string.Equals(name, "panel-native", StringComparison.OrdinalIgnoreCase) &&
                !string.Equals(name, "panel-mini", StringComparison.OrdinalIgnoreCase)) continue;
            Ordinary(entry, true);
            var directories = new Stack<string>();
            directories.Push(entry);
            while (directories.Count != 0)
            {
                string directory = directories.Pop();
                foreach (string child in Directory.EnumerateFileSystemEntries(directory))
                {
                    FileAttributes attributes = File.GetAttributes(child);
                    if ((attributes & FileAttributes.ReparsePoint) != 0)
                        throw Fail("A panel path contains a reparse point.");
                    if (string.Equals(Path.GetFileName(child), BridgeName, StringComparison.OrdinalIgnoreCase))
                        throw Fail("A panel directory contains a duplicate native bridge basename.");
                    if ((attributes & FileAttributes.Directory) != 0) directories.Push(child);
                }
            }
        }
    }

    private static bool IsPanelPath(string path) =>
        path.StartsWith("panel-native/", StringComparison.OrdinalIgnoreCase) ||
        path.StartsWith("panel-mini/", StringComparison.OrdinalIgnoreCase);

    private static string WindowsPath(string path) => path.Replace('\\', '/');

    private static JsonDocument ReadManifest(string path, out byte[] bytes)
    {
        Ordinary(path, false);
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        if (stream.Length is <= 0 or > ManifestLimit) throw Fail("Manifest length invalid.");
        bytes = new byte[(int)stream.Length];
        stream.ReadExactly(bytes);
        if (stream.ReadByte() != -1) throw Fail("Manifest length changed.");
        return JsonDocument.Parse(bytes, new JsonDocumentOptions { AllowDuplicateProperties = false, MaxDepth = 16 });
    }

    private static void VerifyFile(string path, long length, string expectedHash)
    {
        Ordinary(path, false);
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        if (length <= 0 || stream.Length != length) throw Fail("Admitted file length differs.");
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        Span<byte> buffer = stackalloc byte[8192];
        long remaining = length;
        while (remaining > 0)
        {
            int count = stream.Read(buffer[..(int)Math.Min(remaining, buffer.Length)]);
            if (count == 0) throw Fail("Admitted file ended early.");
            hash.AppendData(buffer[..count]);
            remaining -= count;
        }
        if (stream.ReadByte() != -1 || Convert.ToHexStringLower(hash.GetHashAndReset()) != expectedHash)
            throw Fail("Admitted file differs from its anchored bytes.");
    }

    private static (long Bytes, string Hash) Identity(JsonElement value)
    {
        JsonElement size = Property(value, "bytes");
        string hash = Text(value, "sha256");
        if (size.ValueKind != JsonValueKind.Number || !size.TryGetInt64(out long bytes) || bytes <= 0 ||
            hash.Length != 64 || hash.Any(c => c is not (>= '0' and <= '9' or >= 'a' and <= 'f')))
            throw Fail("Invalid file identity.");
        return (bytes, hash);
    }

    private static JsonElement Unique(JsonElement values, string key, string expected, bool path = false)
    {
        JsonElement result = default;
        int count = 0;
        foreach (JsonElement value in values.EnumerateArray())
        {
            string text = Text(value, key);
            if (string.Equals(path ? WindowsPath(text) : text, expected, StringComparison.OrdinalIgnoreCase))
            { result = value; count++; }
        }
        if (count != 1) throw Fail("Missing or duplicate admitted entry: " + expected);
        return result;
    }

    private static void Header(JsonElement value, string component)
    {
        JsonElement format = Property(value, "format_version");
        if (format.ValueKind != JsonValueKind.Number || !format.TryGetInt32(out int version) || version != 1)
            throw Fail("Invalid manifest header.");
        Match(value, "component", component);
    }

    private static JsonElement Property(JsonElement value, string key) =>
        value.ValueKind == JsonValueKind.Object && value.TryGetProperty(key, out JsonElement found)
            ? found : throw Fail("Missing admitted field: " + key);

    private static string Text(JsonElement value, string key)
    {
        JsonElement field = Property(value, key);
        return field.ValueKind == JsonValueKind.String ? field.GetString()! : throw Fail("Expected admitted text: " + key);
    }

    private static JsonElement Array(JsonElement value, string key)
    {
        JsonElement field = Property(value, key);
        return field.ValueKind == JsonValueKind.Array ? field : throw Fail("Expected admitted array: " + key);
    }

    private static void Match(JsonElement value, string key, string expected)
    {
        if (!string.Equals(Text(value, key), expected, StringComparison.Ordinal))
            throw Fail("Admitted identity differs: " + key);
    }

    private static void Ordinary(string path, bool directory)
    {
        FileAttributes attributes = File.GetAttributes(path);
        if ((attributes & FileAttributes.ReparsePoint) != 0 || ((attributes & FileAttributes.Directory) != 0) != directory)
            throw Fail("Non-ordinary admitted input.");
    }

    private static InvalidDataException Fail(string message) => new(message);
}
#endif

