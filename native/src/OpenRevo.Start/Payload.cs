using System.Diagnostics;
using System.Globalization;
using System.Reflection;
using System.Reflection.PortableExecutable;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Microsoft.Win32;
using OpenRevo.Core;

// Installation/layout verification owns no process, ACL change or user data.
internal static class Payload
{
    private const int ManifestLimit = 4 * 1024 * 1024;
    private const string VisualProfile = "V15VisualBoundary1";
    // External B1/Readonly384b pins, not self-asserted descriptor identities.
    private static readonly (string Path, ulong Bytes, string Sha, string Role)[] ReadonlyLeaves = [
        ("ui-readonly/openrevo_native_bridge.dll", 365056, "11b0ea06c435bbc1fe4b04d00f89554a30bb1c3e7b14e4062b047d18e88f6808", "native-library"),
        ("ui-readonly/projection-contract-manifest.json", 385, "59602461c17783dc8e051e7392c1b6135676108a54b9d994fa9b22b39c0b5fd9", "resource"),
        ("ui-readonly/sensor-contract-manifest.json", 946, "459096f165e352d2521b972b90c8e4d221092516b2b4ae6939cd41e8439b05d9", "resource"),
    ];
    private const string Registration = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\{8626505B-AD8A-45AA-B1EB-8AB75B60524A}_is1";
    private static readonly string[] ContractKeys = ["assembly_name", "namespace", "profile", "device_protocol", "frontend_contract", "schema_sha256", "generator_sha256", "artifact_sha256", "input_manifest_sha256", "target_framework"];
    private static readonly string[] BuildKeys = ["source_manifest_sha256", "compilation_manifest_sha256", "dependency_manifest_sha256", "verification_manifest_sha256"];
    private static readonly string[] CoreRoles = ["resident-executable", "bridge-library", "contracts-assembly", "tools-executable", "tools-assembly", "managed-library", "worker-executable", "worker-assembly", "launcher-executable", "launcher-assembly", "task-entry", "runtime-config", "dependency-config", "branding", "license"];
    private static readonly string[] UiRoles = ["full-executable", "full-assembly", "mini-executable", "frontend-assembly", "contracts-assembly", "managed-library", "native-library", "runtime-config", "dependency-config", "resource", "branding", "license"];
    private static readonly string[] JitRoles = ["full-assembly", "frontend-assembly", "contracts-assembly", "runtime-config", "dependency-config"];
    private static readonly string[] StateDirectories = ["plugins", "data", "maintenance", "resident-data", "resident-storage"];
    private static readonly string[] StateLeaves = ["resident-data.location.json", "data.location.json", "data.location.json.committed", "launch-owner.sid"];
    private static readonly string[] Manifests = ["core-manifest.json", "ui-payload-manifest.json", "composition-manifest.json"];
    private static readonly StringComparer Windows = StringComparer.OrdinalIgnoreCase;
    private static readonly UTF8Encoding Utf8 = new(false, true);
    private sealed record Entry(string Path, ulong Bytes, string Sha, string Role, string Owner);
    internal sealed record Result(string Profile, string Variant, string CoreInput, string UiInput, string PairInput, int Files)
    {
        internal void Write(Stream output)
        {
            using var writer = new Utf8JsonWriter(output);
            writer.WriteStartObject();
            writer.WriteNumber("format_version", 1);
            writer.WriteString("profile", Profile);
            writer.WriteString("variant", Variant);
            writer.WriteString("core_input_id", CoreInput);
            writer.WriteString("ui_input_id", UiInput);
            writer.WriteString("composition_input_id", PairInput);
            writer.WriteNumber("fixed_files", Files);
            writer.WriteBoolean("staticVerified", true);
            writer.WriteBoolean("runtimeVerified", false);
            writer.WriteEndObject();
        }
    }

    internal static Result Inspect(string path) => Check(path, installed: false, []);

    internal static void CheckInstalled(string path, bool beforeRetire)
    {
        // The existing installation entry owns administrator/ACL/owner checks.
        // This read-only check additionally authenticates exactly the Inno pair.
        Check(path, installed: true, beforeRetire ? ResidentTransition.Retiring : []);
        if (InstalledLaunchTasks.RequireResidentBootstrap(path) != "RevoCore.exe")
            throw new IOException("安装任务入口未配对到原生Core。");
    }

    private static Result Check(string path, bool installed, IReadOnlyList<string> retiring)
    {
        string root = Root(path);
        using var coreDoc = Read(root, Manifests[0], out byte[] coreBytes);
        using var uiDoc = Read(root, Manifests[1], out byte[] uiBytes);
        using var pairDoc = Read(root, Manifests[2], out _);
        using var lockDoc = JsonDocument.Parse(Resource("OpenRevo.InputLock"));
        var core = Obj(coreDoc.RootElement, "format_version", "component", "input_id", "public_version", "internal_version", "contract", "build", "files");
        var ui = Obj(uiDoc.RootElement, "format_version", "component", "input_id", "public_version", "internal_version", "variant", "required_contract", "frontend_assembly_name", "roles", "build", "files");
        var pair = Obj(pairDoc.RootElement, "format_version", "component", "input_id", "public_version", "variant", "contract", "components", "files");
        foreach (var item in new[] { (core, "core"), (ui, "ui"), (pair, "composition") })
            Need(item.Item1.GetProperty("format_version").GetInt32() == 1 && S(item.Item1, "component") == item.Item2, "运行清单格式或组件无效。");
        var expected = Obj(lockDoc.RootElement, ContractKeys);
        Contract(core.GetProperty("contract"), expected);
        Contract(ui.GetProperty("required_contract"), expected);
        Contract(pair.GetProperty("contract"), expected);
        string publicVersion = S(core, "public_version");
        _ = S(core, "internal_version");
        _ = S(ui, "internal_version");
        Need(Version(publicVersion), "公开版本格式无效。");
        Need(publicVersion == S(ui, "public_version") && publicVersion == S(pair, "public_version"), "组件公共版本未配对。");
        var identity = typeof(Payload).Assembly.GetCustomAttributes<AssemblyMetadataAttribute>().ToArray();
        Need(publicVersion == identity.Single(v => v.Key == "PublicReleaseVersion").Value, "Start与Core公开版本未配对。");
        Need(S(ui, "frontend_assembly_name") == "OpenRevo.Frontend" && S(ui, "variant") == S(pair, "variant"), "前端或变体声明无效。");
        foreach (var item in new[] { core, ui })
            foreach (string key in BuildKeys) Need(Digest(S(Obj(item.GetProperty("build"), BuildKeys), key)), "四份构建证明摘要无效。");
        bool visual = S(expected, "profile") == VisualProfile;
        Entry[] coreFiles = Entries(core.GetProperty("files"), "core", CoreRoles, visual);
        Entry[] uiFiles = Entries(ui.GetProperty("files"), "ui", UiRoles, visual);
        if (visual)
            foreach (var leaf in ReadonlyLeaves)
                Need(Required(uiFiles, leaf.Path, leaf.Role) is var f && f.Bytes == leaf.Bytes && f.Sha == leaf.Sha, "只读共享输入未精确配对。");
        Roles(ui, uiFiles, S(expected, "artifact_sha256"));
        CoreFiles(coreFiles, S(expected, "artifact_sha256"));
        Need(S(core, "input_id") == ComponentId(core, coreFiles, false)
            && S(ui, "input_id") == ComponentId(ui, uiFiles, true), "运行组件ID与实际声明不符。");
        var files = new Dictionary<string, Entry>(Windows);
        foreach (var entry in coreFiles.Concat(uiFiles)) Need(files.TryAdd(entry.Path, entry), "两个组件占用了同一文件。");
        var components = pair.GetProperty("components");
        Need(components.ValueKind == JsonValueKind.Array && components.GetArrayLength() == 2, "组合必须精确包含两个来源。");
        foreach (var item in new[] { ("core", Manifests[0], core, coreBytes), ("ui", Manifests[1], ui, uiBytes) })
        {
            var matches = components.EnumerateArray().Where(v => S(Obj(v, "component", "path", "bytes", "sha256", "input_id"), "component") == item.Item1).ToArray();
            Need(matches.Length == 1, "组合来源不唯一。");
            var source = matches[0];
            string hash = Hash(item.Item4);
            Need(S(source, "path") == item.Item2 && N(source, "bytes") == (ulong)item.Item4.Length
                && S(source, "sha256") == hash && S(source, "input_id") == S(item.Item3, "input_id"), "原组件清单身份不一致。");
            Need(files.TryAdd(item.Item2, new(item.Item2, (ulong)item.Item4.Length, hash, "component-manifest", item.Item1)), "原清单与普通文件冲突。");
        }
        var mappings = pair.GetProperty("files");
        Need(mappings.ValueKind == JsonValueKind.Array && mappings.GetArrayLength() == files.Count, "组合文件集合不完整。");
        var mapped = new HashSet<string>(Windows);
        foreach (var value in mappings.EnumerateArray())
        {
            var v = Obj(value, "path", "bytes", "sha256", "role", "source_component", "source_path");
            string name = S(v, "path");
            Need(mapped.Add(name) && files.TryGetValue(name, out _), "组合文件重复或没有来源。");
            var f = files[name];
            Need(name == f.Path && S(v, "source_path") == name && S(v, "source_component") == f.Owner
                && S(v, "role") == f.Role && S(v, "sha256") == f.Sha && N(v, "bytes") == f.Bytes, "组合不是精确同路径映射。");
        }
        Need(S(pair, "input_id") == PairId(pair), "组合ID与来源映射不符。");
        ValidatePaths(files.Keys);
        var extras = new HashSet<string>(Windows);
        if (installed)
        {
            InstalledExtras(root, publicVersion, files, extras);
            foreach (string name in retiring)
            {
                Relative(name);
                Need(!files.ContainsKey(name) && extras.Add(name), "迁退项与新输入冲突。");
                string candidate = Join(root, name);
                if (File.Exists(candidate) || Directory.Exists(candidate)) Ordinary(root, name);
            }
        }
        Inventory(root, files, extras, installed);
        foreach (var f in files.Values) Verify(root, f, ui, publicVersion);
        return new(S(expected, "profile"), S(ui, "variant"), S(core, "input_id"), S(ui, "input_id"), S(pair, "input_id"), files.Count + 1);
    }

    private static void InstalledExtras(string root, string version, Dictionary<string, Entry> files, HashSet<string> extras)
    {
        // Setup uses admin privileges and 64-bit installation mode; legacy HKCU
        // registration cannot authenticate the current installer-generated pair.
        using var hive = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64);
        using var key = hive.OpenSubKey(Registration);
        Need(key is not null && key.GetValue("Inno Setup: App Path") is string registered && Path.IsPathFullyQualified(registered)
            && Windows.Equals(Root(registered), root) && key.GetValue("UninstallString") is string command
            && Windows.Equals(command.Trim('"'), Path.Combine(root, "unins000.exe")), "安装卸载登记与目录不符。");
        foreach (string name in new[] { "unins000.exe", "unins000.dat" })
        {
            Need(!files.ContainsKey(name) && extras.Add(name), "安装登记文件与程序清单冲突。");
            ProtectedInstallDirectory.Check(new FileInfo(Ordinary(root, name)));
        }
        // These two exact installer-owned documents are not runtime component
        // files. Preserve their delivery and authenticate the embedded inputs.
        foreach (var item in new[] { ("INSTALL-NOTES.txt", "OpenRevo.InstallNotes"), ($"RELEASE-{version}.md", "OpenRevo.ReleaseNotes") })
        {
            Need(!files.ContainsKey(item.Item1) && extras.Add(item.Item1), "安装文档与程序清单冲突。");
            string name = Ordinary(root, item.Item1);
            ProtectedInstallDirectory.Check(new FileInfo(name));
            using var stream = File.OpenRead(name);
            Need(Convert.ToHexStringLower(SHA256.HashData(stream)) == Hash(Resource(item.Item2)), "安装说明文件与本次输入不符。");
        }
    }

    private static void Inventory(string root, Dictionary<string, Entry> files, HashSet<string> extras, bool installed)
    {
        var directories = new HashSet<string>(Windows);
        foreach (string name in files.Keys.Concat(extras))
            for (int at = name.IndexOf('/'); at >= 0; at = name.IndexOf('/', at + 1)) directories.Add(name[..at]);
        void Visit(string directory, string prefix)
        {
            foreach (var entry in new DirectoryInfo(directory).EnumerateFileSystemInfos())
            {
                Need((entry.Attributes & FileAttributes.ReparsePoint) == 0, "载荷包含重解析点。");
                string relative = prefix + entry.Name;
                bool dir = (entry.Attributes & FileAttributes.Directory) != 0;
                if (prefix.Length == 0 && StateDirectories.Contains(entry.Name, Windows))
                {
                    Need(dir, "状态目录被普通文件占用。");
                    if (!installed) Need(!((DirectoryInfo)entry).EnumerateFileSystemInfos().Any(), "新鲜载荷不能包含用户数据或插件包。");
                    continue;
                }
                if (installed && prefix.Length == 0 && StateLeaves.Contains(entry.Name, Windows))
                { Need(!dir, "状态叶不能是目录。"); continue; }
                if (dir)
                {
                    Need(directories.Contains(relative), "载荷包含额外目录：" + relative);
                    Visit(entry.FullName, relative + "/");
                }
                else Need(files.ContainsKey(relative) || extras.Contains(relative) || Windows.Equals(relative, Manifests[2]), "载荷包含额外文件：" + relative);
            }
        }
        Visit(root, "");
    }

    private static Entry[] Entries(JsonElement values, string owner, string[] roles, bool visual)
    {
        Need(values.ValueKind == JsonValueKind.Array, "files必须是数组。");
        var files = values.EnumerateArray().Select(v =>
        {
            Obj(v, "path", "bytes", "sha256", "role");
            string path = S(v, "path"), hash = S(v, "sha256"), role = S(v, "role");
            Relative(path);
            string first = path.Split('/')[0];
            Need(!Manifests.Contains(first, Windows) && !StateDirectories.Contains(first, Windows) && !StateLeaves.Contains(first, Windows), "普通文件占用了保留根。");
            bool panel = Windows.Equals(first, "panel-native") || Windows.Equals(first, "panel-mini");
            bool shared = Windows.Equals(first, "ui-readonly");
            bool exactPanel = path.StartsWith("panel-native/", StringComparison.Ordinal) || path.StartsWith("panel-mini/", StringComparison.Ordinal);
            Need(owner == "ui" ? exactPanel || (visual && shared) : !panel && !shared, "组件文件路径归属无效。");
            if (owner == "ui" && visual && ReadonlyLeaves.Any(leaf => Windows.Equals(Path.GetFileName(leaf.Path), Path.GetFileName(path))))
                Need(shared, "只读native叶不能复制到panel或其他根。");
            if (shared)
                Need(ReadonlyLeaves.Any(leaf => path == leaf.Path && role == leaf.Role && hash == leaf.Sha && N(v, "bytes") == leaf.Bytes), "只读共享根必须为精确三叶。");
            Need(Digest(hash) && roles.Contains(role, StringComparer.Ordinal), "文件角色或摘要无效。");
            return new Entry(path, N(v, "bytes"), hash, role, owner);
        }).ToArray();
        ValidatePaths(files.Select(v => v.Path));
        return files;
    }

    private static void ValidatePaths(IEnumerable<string> paths)
    {
        var names = new HashSet<string>(Windows);
        var directories = new HashSet<string>(Windows);
        foreach (string name in paths)
        {
            Relative(name);
            Need(!directories.Contains(name) && names.Add(name), "路径大小写碰撞或文件目录冲突。");
            for (int at = name.IndexOf('/'); at >= 0; at = name.IndexOf('/', at + 1))
            { string parent = name[..at]; Need(!names.Contains(parent), "文件占用了必要祖先。"); directories.Add(parent); }
        }
    }

    private static void Roles(JsonElement ui, Entry[] files, string contractSha)
    {
        var roles = Obj(ui.GetProperty("roles"), "full", "mini");
        var full = Obj(roles.GetProperty("full"), "runtime_kind", "executable");
        var mini = Obj(roles.GetProperty("mini"), "runtime_kind", "executable");
        string kind = S(full, "runtime_kind");
        Need(kind is "jit" or "aot" && S(mini, "runtime_kind") == "aot"
            && S(full, "executable") == "panel-native/Open Revo.exe" && S(mini, "executable") == "panel-mini/OpenRevo.Mini.Candidate.exe"
            && S(ui, "variant") == (kind == "jit" ? "full-jit+mini-aot" : "full-aot+mini-aot"), "Full/Mini角色与变体不符。");
        Required(files, "panel-native/Open Revo.exe", "full-executable");
        Required(files, "panel-mini/OpenRevo.Mini.Candidate.exe", "mini-executable");
        foreach (string prefix in new[] { "panel-native/", "panel-mini/" })
        {
            bool isMini = prefix == "panel-mini/", jit = !isMini && kind == "jit";
            var selected = files.Where(v => v.Path.StartsWith(prefix, StringComparison.Ordinal)).ToArray();
            Need(selected.Count(v => v.Role == (isMini ? "mini-executable" : "full-executable")) == 1
                && selected.All(v => v.Role != (isMini ? "full-executable" : "mini-executable")), "面板入口不唯一或混角色。");
            foreach (string role in JitRoles) Need(selected.Count(v => v.Role == role) == (jit ? 1 : 0), "JIT/AOT文件角色混合。");
            if (!jit) Need(selected.All(v => v.Role != "managed-library"), "AOT目录包含托管库。");
        }
        if (kind == "jit")
        {
            Need(Required(files, "panel-native/OpenRevo.ResidentContracts.dll", "contracts-assembly").Sha == contractSha, "UI契约程序集身份不符。");
            Required(files, "panel-native/OpenRevo.Frontend.dll", "frontend-assembly");
            Required(files, "panel-native/Open Revo.dll", "full-assembly");
            Required(files, "panel-native/Open Revo.deps.json", "dependency-config");
            Required(files, "panel-native/Open Revo.runtimeconfig.json", "runtime-config");
        }
    }

    private static void CoreFiles(Entry[] files, string contractSha)
    {
        foreach (var item in new (string, string)[] {
            ("RevoCore.exe","resident-executable"),("openrevo_native_bridge.dll","bridge-library"),
            ("OpenRevo.ResidentContracts.dll","contracts-assembly"),("OpenRevo.Tools.exe","tools-executable"),
            ("OpenRevo.Tools.dll","tools-assembly"),("OpenRevo.Core.dll","managed-library"),
            ("PluginWorker/OpenRevo.PluginWorker.exe","worker-executable"),("PluginWorker/OpenRevo.PluginWorker.dll","worker-assembly"),
            ("PluginWorker/OpenRevo.PluginSdk.dll","managed-library"),("OpenRevo.Start.exe","launcher-executable"),
            ("OpenRevo.Start.dll","launcher-assembly"),("OpenRevo.TaskEntry.exe","task-entry"),
            ("OpenRevo.Tools.deps.json","dependency-config"),("OpenRevo.Tools.runtimeconfig.json","runtime-config"),
            ("PluginWorker/OpenRevo.PluginWorker.deps.json","dependency-config"),("PluginWorker/OpenRevo.PluginWorker.runtimeconfig.json","runtime-config"),
            ("OpenRevo.Start.deps.json","dependency-config"),("OpenRevo.Start.runtimeconfig.json","runtime-config"),
            ("App.ico","branding"),("LICENSE","license") }) Required(files, item.Item1, item.Item2);
        Need(files.Count(v => v.Role == "contracts-assembly") == 1
            && Required(files, "OpenRevo.ResidentContracts.dll", "contracts-assembly").Sha == contractSha, "Core契约程序集身份不符。");
    }

    private static Entry Required(Entry[] files, string path, string role) =>
        files.SingleOrDefault(v => v.Path == path && v.Role == role) ?? throw new IOException("缺少必需角色文件：" + path);

    private static void Verify(string root, Entry entry, JsonElement ui, string publicVersion)
    {
        string path = Ordinary(root, entry.Path);
        using var stream = File.OpenRead(path);
        Need((ulong)stream.Length == entry.Bytes && Convert.ToHexStringLower(SHA256.HashData(stream)) == entry.Sha
            && (ulong)stream.Position == entry.Bytes, "文件摘要或长度不符：" + entry.Path);
        bool executable = entry.Role is "resident-executable" or "tools-executable" or "worker-executable" or "launcher-executable" or "task-entry" or "full-executable" or "mini-executable";
        bool entryAssembly = entry.Role is "tools-assembly" or "worker-assembly" or "launcher-assembly" or "full-assembly";
        bool library = entry.Role is "bridge-library" or "native-library" or "managed-library" or "contracts-assembly" or "frontend-assembly";
        bool exeExt = entry.Path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase), dllExt = entry.Path.EndsWith(".dll", StringComparison.OrdinalIgnoreCase);
        if (executable || entryAssembly || library || entry.Role is "runtime-config" or "dependency-config")
            Need(entry.Bytes > 0, "执行或配置输入不能为空。");
        bool aot = entry.Path.StartsWith("panel-mini/", StringComparison.Ordinal) || (entry.Path.StartsWith("panel-native/", StringComparison.Ordinal)
            && S(ui.GetProperty("roles").GetProperty("full"), "runtime_kind") == "aot");
        // Signature probing ignores ordinary resources merely beginning with MZ;
        // every genuine PE in an AOT directory is inspected, whatever its name.
        bool image = IsPe(stream);
        bool shared = entry.Path.StartsWith("ui-readonly/", StringComparison.Ordinal);
        if ((aot || shared) && image) Need(executable || entryAssembly || library, "受限目录中的PE不能伪装为资源角色。");
        if (executable || entryAssembly || library || exeExt || dllExt || (aot && image))
        {
            Need(image, "执行输入不是PE：" + entry.Path);
            stream.Position = 0;
            using var pe = new PEReader(stream, PEStreamOptions.LeaveOpen);
            var headers = pe.PEHeaders;
            bool native = headers.CorHeader == null, dll = (headers.CoffHeader.Characteristics & Characteristics.Dll) != 0;
            if (executable || entryAssembly || library || exeExt || dllExt)
            {
                Need((executable && exeExt && !dll) || (entryAssembly && dllExt && !dll) || (library && dllExt && dll), "PE角色或扩展名不符。");
                Need(!entryAssembly || !native, "托管入口程序集不能由原生文件冒充。");
                bool nativeRole = executable || entry.Role is "bridge-library" or "native-library" || aot;
                Need(nativeRole ? native : !native, "PE托管形状与角色不符。");
            }
            if (aot || executable || entry.Role is "bridge-library" or "native-library")
                Need(native && headers.CoffHeader.Machine == Machine.Amd64 && headers.PEHeader?.Magic == PEMagic.PE32Plus, "原生输入必须为无CLR的x64 PE32+。");
            if (entry.Role is "resident-executable" or "launcher-executable" or "task-entry" or "full-executable" or "mini-executable")
                Need(headers.PEHeader?.Subsystem == Subsystem.WindowsGui, "入口必须为Windows GUI程序。");
        }
        if (entry.Role is "resident-executable" or "launcher-executable" or "tools-executable" or "worker-executable" or "full-executable" or "mini-executable")
        {
            var version = FileVersionInfo.GetVersionInfo(path);
            Need(version.ProductVersion == publicVersion, "入口公开版本与组合不符：" + entry.Path);
        }
        if (entry.Role == "task-entry")
        {
            Need(entry.Bytes <= ManifestLimit, "任务入口超出既有4MiB限制。");
            string text = Encoding.Unicode.GetString(File.ReadAllBytes(path));
            Need(text.Contains("RevoCore.exe", StringComparison.Ordinal) && text.Contains("--installed-open", StringComparison.Ordinal)
                && text.Contains("--installed-logon", StringComparison.Ordinal) && !text.Contains("OpenRevo.Resident.exe", StringComparison.Ordinal)
                && !text.Contains("OpenRevo.Native.exe", StringComparison.Ordinal), "任务入口未配对原生Core。");
        }
    }

    private static bool IsPe(Stream stream)
    {
        if (stream.Length < 64) return false;
        Span<byte> head = stackalloc byte[64]; stream.Position = 0; stream.ReadExactly(head);
        if (head[0] != 'M' || head[1] != 'Z') return false;
        uint offset = System.Buffers.Binary.BinaryPrimitives.ReadUInt32LittleEndian(head[60..]);
        if (offset > stream.Length - 24) return false;
        stream.Position = offset; stream.ReadExactly(head[..24]);
        if (head[0] != 'P' || head[1] != 'E' || head[2] != 0 || head[3] != 0) return false;
        ushort size = System.Buffers.Binary.BinaryPrimitives.ReadUInt16LittleEndian(head[20..]);
        if (size < 96 || offset + 24L + size > stream.Length) return false;
        stream.ReadExactly(head[..2]);
        ushort magic = System.Buffers.Binary.BinaryPrimitives.ReadUInt16LittleEndian(head);
        return magic == 0x10b || (magic == 0x20b && size >= 112);
    }

    private static string ComponentId(JsonElement c, Entry[] files, bool ui)
    {
        var b = new StringBuilder("runtime-component-id-v1\n");
        foreach (string k in new[] { "format_version", "component", "public_version", "internal_version" }) Line(b, k, Scalar(c.GetProperty(k)));
        foreach (string k in new[] { "variant", "frontend_assembly_name" }) Line(b, k, ui ? S(c, k) : "");
        foreach (string role in new[] { "full", "mini" })
            foreach (string k in new[] { "runtime_kind", "executable" }) Line(b, $"roles.{role}.{k}", ui ? S(c.GetProperty("roles").GetProperty(role), k) : "");
        foreach (string k in ContractKeys) Line(b, "contract." + k, Scalar(c.GetProperty(ui ? "required_contract" : "contract").GetProperty(k)));
        b.Append("files\n");
        foreach (var f in files.OrderBy(v => v.Path, StringComparer.Ordinal))
            b.AppendJoin('|', f.Path, f.Bytes.ToString(CultureInfo.InvariantCulture), f.Sha, f.Role).Append('\n');
        return (ui ? "ui-v1-" : "core-v1-") + Hash(Utf8.GetBytes(b.ToString()));
    }

    private static string PairId(JsonElement c)
    {
        var b = new StringBuilder("composition-id-v1\n");
        foreach (string k in new[] { "public_version", "variant" }) Line(b, k, S(c, k));
        foreach (string k in ContractKeys) Line(b, "contract." + k, Scalar(c.GetProperty("contract").GetProperty(k)));
        b.Append("components\n");
        foreach (string owner in new[] { "core", "ui" })
        {
            var item = c.GetProperty("components").EnumerateArray().Single(v => S(v, "component") == owner);
            b.AppendJoin('|', owner, S(item, "path"), N(item, "bytes").ToString(CultureInfo.InvariantCulture), S(item, "sha256"), S(item, "input_id")).Append('\n');
        }
        b.Append("files\n");
        foreach (var item in c.GetProperty("files").EnumerateArray().OrderBy(v => S(v, "path"), StringComparer.Ordinal))
            b.AppendJoin('|', S(item, "path"), N(item, "bytes").ToString(CultureInfo.InvariantCulture), S(item, "sha256"), S(item, "role"), S(item, "source_component"), S(item, "source_path")).Append('\n');
        return "pair-v1-" + Hash(Utf8.GetBytes(b.ToString()));
    }

    private static void Line(StringBuilder b, string key, string value) => b.Append(key).Append('|').Append(value).Append('\n');
    private static string Hash(byte[] bytes) => Convert.ToHexStringLower(SHA256.HashData(bytes));
    private static void Contract(JsonElement c, JsonElement expected)
    {
        Obj(c, ContractKeys);
        foreach (string k in ContractKeys) Need(c.GetProperty(k).ValueKind == expected.GetProperty(k).ValueKind
            && Scalar(c.GetProperty(k)) == Scalar(expected.GetProperty(k)), "契约锁不一致：" + k);
    }
    private static JsonElement Obj(JsonElement value, params string[] names)
    {
        Need(value.ValueKind == JsonValueKind.Object, "清单对象类型无效。");
        var actual = new HashSet<string>(StringComparer.Ordinal);
        foreach (var p in value.EnumerateObject()) Need(actual.Add(p.Name) && names.Contains(p.Name, StringComparer.Ordinal), "清单包含重复或未知键：" + p.Name);
        Need(actual.Count == names.Length, "清单缺少必选键。"); return value;
    }
    private static string S(JsonElement value, string key)
    {
        var p = value.GetProperty(key); Need(p.ValueKind == JsonValueKind.String, "字段须为非空引用字符串：" + key);
        string s = p.GetString()!; Need(s.IndexOfAny(['\0', '\r', '\n', '|']) < 0, "身份字段含非法分隔符。");
        Utf8.GetByteCount(s); return s;
    }
    private static string Scalar(JsonElement value) => value.ValueKind == JsonValueKind.String ? value.GetString()! : value.GetInt64().ToString(CultureInfo.InvariantCulture);
    private static ulong N(JsonElement value, string key) => value.GetProperty(key).GetUInt64();
    private static bool Digest(string s) => s.Length == 64 && s.All(c => c is >= '0' and <= '9' or >= 'a' and <= 'f');
    private static bool Version(string s) => s.Split('.') is [var a, var b, var c] && new[] { a, b, c }.All(v => ushort.TryParse(v, NumberStyles.None, CultureInfo.InvariantCulture, out ushort n) && n.ToString(CultureInfo.InvariantCulture) == v);
    private static void Need(bool test, string message) { if (!test) throw new IOException(message); }
    private static string Join(string root, string name) => name.Split('/').Aggregate(root, Path.Combine);
    private static void Relative(string name)
    {
        Need(name.Length > 0 && !name.StartsWith('/') && !name.Contains('\\'), "路径须为正斜线相对路径。");
        foreach (string part in name.Split('/'))
        {
            Need(part.Length > 0 && part is not "." and not ".." && !part.EndsWith('.') && !part.EndsWith(' ')
                && !part.Any(c => c <= 31 || "<>:\"|?*".Contains(c)), "路径分量无效。");
            string stem = part.Split('.')[0].TrimEnd(' ').ToUpperInvariant();
            Need(stem is not "CON" and not "PRN" and not "AUX" and not "NUL" and not "CONIN$" and not "CONOUT$"
                && !(stem.Length == 4 && (stem.StartsWith("COM", StringComparison.Ordinal) || stem.StartsWith("LPT", StringComparison.Ordinal)) && "123456789¹²³".Contains(stem[3])), "路径使用了Windows设备名。");
        }
    }
    private static string Root(string path)
    {
        Need(Path.IsPathFullyQualified(path), "载荷目录须为绝对路径。");
        foreach (string part in path.Split(['/', '\\'])) Need(part is not "." and not "..", "原始目录不能含点段。");
        string full = Path.TrimEndingDirectorySeparator(Path.GetFullPath(path));
        for (DirectoryInfo? item = new(full); item != null; item = item.Parent)
            Need(item.Exists && (item.Attributes & FileAttributes.ReparsePoint) == 0, "载荷目录或祖先不是普通目录。");
        return full;
    }
    private static string Ordinary(string root, string name)
    {
        Relative(name); string file = Join(root, name);
        Root(Path.GetDirectoryName(file)!);
        var attrs = File.GetAttributes(file);
        Need((attrs & (FileAttributes.Directory | FileAttributes.ReparsePoint)) == 0, "输入不是普通文件：" + name); return file;
    }
    private static JsonDocument Read(string root, string name, out byte[] bytes)
    {
        using var input = File.OpenRead(Ordinary(root, name));
        Need(input.Length > 0 && input.Length <= ManifestLimit, "运行清单大小无效。");
        using var output = new MemoryStream();
        byte[] buffer = new byte[8192]; int count;
        while ((count = input.Read(buffer, 0, Math.Min(buffer.Length, ManifestLimit + 1 - (int)output.Length))) > 0)
        { output.Write(buffer, 0, count); Need(output.Length <= ManifestLimit, "运行清单超限。"); }
        bytes = output.ToArray(); Utf8.GetCharCount(bytes);
        Need(!bytes.AsSpan().StartsWith(new byte[] { 239, 187, 191 }) && !bytes.Contains((byte)13), "运行清单须为无BOM的UTF-8/LF。");
        return JsonDocument.Parse(bytes);
    }
    private static byte[] Resource(string name)
    {
        using var stream = typeof(Payload).Assembly.GetManifestResourceStream(name) ?? throw new IOException("缺少编译输入：" + name);
        using var output = new MemoryStream(); stream.CopyTo(output); return output.ToArray();
    }
}
