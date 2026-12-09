#if RESIDENT_PANEL_HOST && NATIVE_RESIDENT_CORE
using System.Security.Cryptography;
using System.Text.Json;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

// Checks this frontend's loaded identity. Core owns complete payload admission.
internal static partial class PayloadIdentity
{
    private const int ManifestLimit = 4 * 1024 * 1024;

    internal static void Check()
    {
        string panel = Path.TrimEndingDirectorySeparator(Path.GetFullPath(AppContext.BaseDirectory));
        string root = Path.GetDirectoryName(panel) ?? throw Fail("manifest", "Missing payload root.");
        if (!string.Equals(Path.GetFileName(panel), "panel-native", StringComparison.OrdinalIgnoreCase))
            throw Fail("manifest", "Full panel is outside panel-native.");

        using JsonDocument composition = Read(Path.Combine(root, "composition-manifest.json"), out _);
        using JsonDocument manifest = Read(Path.Combine(root, "ui-payload-manifest.json"), out byte[] uiBytes);
        JsonElement combined = composition.RootElement, ui = manifest.RootElement;
        Header(combined, "composition");
        Header(ui, "ui");

        JsonElement component = One(Prop(combined, "components"), "component", "ui");
        Match(component, "path", "ui-payload-manifest.json", "manifest");
        string inputId = Text(ui, "input_id");
        if (inputId.Length != 70 || !inputId.StartsWith("ui-v1-", StringComparison.Ordinal) ||
            inputId.Skip(6).Any(c => c is not (>= '0' and <= '9' or >= 'a' and <= 'f')))
            throw Fail("manifest", "Invalid UI component input_id.");
        Match(component, "input_id", inputId, "manifest");
        VerifyBytes(uiBytes, component, "manifest");
        Match(ui, "public_version", PublicVersion, "contract");
        _ = Text(ui, "internal_version"); // Required trace field, not a compatibility label.
        Match(combined, "public_version", PublicVersion, "contract");
        Match(ui, "frontend_assembly_name", "OpenRevo.Frontend", "contract");

        JsonElement contract = Prop(ui, "required_contract");
        JsonElement coreContract = Prop(combined, "contract");
#if VISUAL_BOUNDARY_CANDIDATE
        CheckVisualContract(contract, coreContract);
#else
        if (!JsonElement.DeepEquals(contract, coreContract))
            throw Fail("contract", "Composition and frontend contract differ.");
        Match(contract, "assembly_name", "OpenRevo.ResidentContracts", "contract");
        Match(contract, "namespace", "OpenRevo.ResidentProtocol", "contract");
        Match(contract, "target_framework", "net10.0", "contract");
        Match(contract, "profile", PanelTransportCodec.Profile, "contract");
        Match(contract, "schema_sha256", PanelTransportCodec.TransportSchemaDigest, "contract");
        Match(contract, "generator_sha256", PanelProtocol.TransportGeneratorDigest, "contract");
        Match(contract, "artifact_sha256", ContractsHash, "contract");
        Match(contract, "input_manifest_sha256", ContractsManifestHash, "contract");
        if (Number(contract, "device_protocol") != PanelTransportCodec.DeviceProtocol ||
            Number(contract, "frontend_contract") != PanelTransportCodec.FrontendContract)
            throw Fail("contract", "Compiled protocol identity differs.");
#endif

        JsonElement full = Prop(Prop(ui, "roles"), "full");
        Match(full, "runtime_kind", RuntimeKind, "runtime");
        Match(full, "executable", "panel-native/Open Revo.exe", "runtime");
        string variant = "full-" + RuntimeKind + "+mini-aot";
        Match(ui, "variant", variant, "runtime");
        Match(combined, "variant", variant, "runtime");
#if PAYLOAD_JIT
        // Location is read only in the explicit JIT build. AOT never infers mode from it.
        JsonElement files = Prop(ui, "files");
        Loaded(panel, typeof(PanelTransportCodec).Assembly.Location,
            One(files, "path", "panel-native/OpenRevo.ResidentContracts.dll"), "contracts-assembly", ContractsHash);
        Loaded(panel, typeof(PanelClient).Assembly.Location,
            One(files, "path", "panel-native/OpenRevo.Frontend.dll"), "frontend-assembly", null);
#endif
    }

#if VISUAL_BOUNDARY_CANDIDATE
    private static void CheckVisualContract(JsonElement contract, JsonElement coreContract)
    {
        RequireVisualContractShape(contract);
        RequireVisualContractShape(coreContract);
        int compiledVisualContract = PanelTransportCodec.VisualContract;
        if (compiledVisualContract != 1 ||
            !string.Equals(PanelTransportCodec.Profile, "V15VisualBoundary1", StringComparison.Ordinal))
            throw Fail("contract", "Compiled visual contract identity differs.");
        if (!JsonElement.DeepEquals(contract, coreContract))
            throw Fail("contract", "Composition and frontend contract differ.");
        Match(contract, "assembly_name", "OpenRevo.ResidentContracts", "contract");
        Match(contract, "namespace", "OpenRevo.ResidentProtocol", "contract");
        Match(contract, "target_framework", "net10.0", "contract");
        Match(contract, "profile", PanelTransportCodec.Profile, "contract");
        Match(contract, "schema_sha256", PanelTransportCodec.TransportSchemaDigest, "contract");
        Match(contract, "generator_sha256", PanelProtocol.TransportGeneratorDigest, "contract");
        Match(contract, "artifact_sha256", ContractsHash, "contract");
        Match(contract, "input_manifest_sha256", ContractsManifestHash, "contract");
        if (Number(contract, "device_protocol") != PanelTransportCodec.DeviceProtocol ||
            Number(contract, "frontend_contract") != PanelTransportCodec.FrontendContract)
            throw Fail("contract", "Compiled protocol identity differs.");
    }

    private static void RequireVisualContractShape(JsonElement contract)
    {
        if (contract.ValueKind != JsonValueKind.Object)
            throw Fail("contract", "Expected a contract object.");
        int seen = 0;
        foreach (JsonProperty property in contract.EnumerateObject())
        {
            int bit = property.Name switch
            {
                "assembly_name" => 1,
                "namespace" => 2,
                "profile" => 4,
                "device_protocol" => 8,
                "frontend_contract" => 16,
                "schema_sha256" => 32,
                "generator_sha256" => 64,
                "artifact_sha256" => 128,
                "input_manifest_sha256" => 256,
                "target_framework" => 512,
                _ => 0
            };
            if (bit == 0 || (seen & bit) != 0)
                throw Fail("contract", "Unexpected or duplicate contract field.");
            seen |= bit;
        }
        if (seen != 1023) throw Fail("contract", "Missing contract field.");
    }
#endif

    private static JsonDocument Read(string path, out byte[] bytes)
    {
        Ordinary(path, "manifest");
        try
        {
            using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
            long length = stream.Length;
            if (length <= 0 || length > ManifestLimit) throw Fail("manifest", "Identity document length is invalid.");
            bytes = new byte[(int)length];
            stream.ReadExactly(bytes);
            // Bound actual I/O to the admitted length + 1, even if the source changes.
            if (stream.ReadByte() != -1) throw Fail("manifest", "Identity document length changed.");
        }
        catch (IOException error)
        {
            throw new InvalidDataException("payload.manifest: Cannot read identity document.", error);
        }
        if (bytes.Length == 0 || bytes.AsSpan().StartsWith(new byte[] { 0xef, 0xbb, 0xbf }) ||
            bytes.AsSpan().IndexOf((byte)'\r') >= 0)
            throw Fail("manifest", "Expected nonempty UTF-8 without BOM, with LF lines.");
        try
        {
            return JsonDocument.Parse(bytes, new JsonDocumentOptions
            {
                AllowDuplicateProperties = false,
                MaxDepth = 16
            });
        }
        catch (JsonException error)
        {
            throw new InvalidDataException("payload.manifest: Invalid identity document.", error);
        }
    }

    private static void Header(JsonElement value, string component)
    {
        if (Number(value, "format_version") != 1)
            throw Fail("manifest", "Unsupported manifest format.");
        Match(value, "component", component, "manifest");
    }

    private static JsonElement One(JsonElement values, string key, string expected)
    {
        if (values.ValueKind != JsonValueKind.Array) throw Fail("manifest", "Identity entries must be an array.");
        JsonElement result = default;
        int count = 0;
        foreach (JsonElement value in values.EnumerateArray())
            if (Text(value, key) == expected) { result = value; count++; }
        if (count != 1) throw Fail("manifest", "Missing or duplicate identity entry: " + expected);
        return result;
    }

    private static JsonElement Prop(JsonElement value, string key) =>
        value.ValueKind == JsonValueKind.Object && value.TryGetProperty(key, out JsonElement found)
            ? found : throw Fail("manifest", "Missing identity field: " + key);

    private static string Text(JsonElement value, string key)
    {
        JsonElement field = Prop(value, key);
        return field.ValueKind == JsonValueKind.String ? field.GetString()!
            : throw Fail("manifest", "Expected identity text: " + key);
    }

    private static long Number(JsonElement value, string key)
    {
        JsonElement field = Prop(value, key);
        return field.ValueKind == JsonValueKind.Number && field.TryGetInt64(out long number) ? number
            : throw Fail("manifest", "Expected identity integer: " + key);
    }

    private static void Match(JsonElement value, string key, string expected, string category)
    {
        if (Text(value, key) != expected) throw Fail(category, "Identity mismatch: " + key);
    }

    private static void VerifyBytes(byte[] bytes, JsonElement entry, string category)
    {
        if (Number(entry, "bytes") != bytes.LongLength ||
            Text(entry, "sha256") != Convert.ToHexStringLower(SHA256.HashData(bytes)))
            throw Fail(category, "Manifest bytes differ from composition entry.");
    }

#if PAYLOAD_JIT
    private static void Loaded(string panel, string location, JsonElement entry, string role, string? pinnedHash)
    {
        if (string.IsNullOrEmpty(location) || !Path.IsPathFullyQualified(location))
            throw Fail("assembly", "JIT assembly has no absolute Location.");
        string expected = Path.Combine(panel, Path.GetFileName(Text(entry, "path")));
        if (!string.Equals(Path.GetFullPath(location), expected, StringComparison.OrdinalIgnoreCase))
            throw Fail("assembly", "JIT assembly loaded outside its declared path.");
        Match(entry, "role", role, "assembly");
        if (pinnedHash != null) Match(entry, "sha256", pinnedHash, "assembly");
        Ordinary(location, "assembly");
        using var stream = new FileStream(location, FileMode.Open, FileAccess.Read, FileShare.Read);
        if (stream.Length <= 0 || stream.Length != Number(entry, "bytes") ||
            Convert.ToHexStringLower(SHA256.HashData(stream)) != Text(entry, "sha256"))
            throw Fail("assembly", "Loaded JIT assembly file differs from manifest.");
    }
#endif

    private static void Ordinary(string path, string category)
    {
        string full = Path.GetFullPath(path);
        string anchor = Path.GetPathRoot(full) ?? throw Fail(category, "Missing filesystem root.");
        string current = anchor;
        string[] parts = full[anchor.Length..].Split(Path.DirectorySeparatorChar, StringSplitOptions.RemoveEmptyEntries);
        for (int index = 0; index < parts.Length; index++)
        {
            current = Path.Combine(current, parts[index]);
            FileAttributes attributes;
            try { attributes = File.GetAttributes(current); }
            catch (FileNotFoundException) { throw Fail(category, "Identity file is missing."); }
            catch (DirectoryNotFoundException) { throw Fail(category, "Identity directory is missing."); }
            if ((attributes & FileAttributes.ReparsePoint) != 0 ||
                ((attributes & FileAttributes.Directory) != 0) == (index == parts.Length - 1))
                throw Fail(category, "Identity path contains a reparse point or wrong file kind.");
        }
    }

    private static InvalidDataException Fail(string category, string message) =>
        new("payload." + category + ": " + message);
}
#endif
