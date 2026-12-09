using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;
using Microsoft.Win32.SafeHandles;

namespace OpenRevo.Projection;

/// <summary>One explicitly paired pure module. No legacy ABI initialization or sensors.</summary>
public sealed class ProjectionLibrary : IDisposable
{
    private readonly object gate = new();
    private nint module;
    private FileStream? retainedBridge;
    private FileStream? retainedDescriptor;
    private Project? project;
    private int calls;
    private bool closing;

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate int Project(nint input, nuint length, nint output, nuint capacity);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, uint share, nint security, uint creation, uint flags, nint template);
    [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetFileInformationByHandle(SafeFileHandle file, out FileInformation information);
    [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
    private static extern uint GetFileType(SafeFileHandle file);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern nint LoadLibraryExW(string path, nint reserved, uint flags);
    [StructLayout(LayoutKind.Sequential)]
    private struct FileInformation
    {
        public uint Attributes, CreationLow, CreationHigh, AccessLow, AccessHigh,
            WriteLow, WriteHigh, Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow;
    }

    private static ProjectionContractException LoadFailure(string message, Exception? inner = null) =>
        new(message, inner, "contract.load");

    // OPEN_REPARSE_POINT opens the leaf itself; checking its handle prevents
    // following a leaf symlink before the ordinary-file decision. Ancestor
    // replacement remains outside this trusted admitted-root guarantee.
    private static FileStream OpenLeaf(string path)
    {
        var handle = CreateFileW(path, 0x80000000, 1, 0, 3, 0x00200080, 0);
        try
        {
            if (handle.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error());
            if (!GetFileInformationByHandle(handle, out var info)) throw new Win32Exception(Marshal.GetLastWin32Error());
            if ((info.Attributes & (0x400u | 0x10u)) != 0 || GetFileType(handle) != 1)
                throw LoadFailure("Projection artifacts must be ordinary non-reparse leaf files.");
            return new FileStream(handle, FileAccess.Read);
        }
        catch { handle.Dispose(); throw; }
    }


    // These checks concern this process only. The trusted admitted ancestors
    // remain a precondition; leaf locks are not an atomic ancestor defense.
    private const int ModuleListBytes = 64 * 1024, ModulePathChars = 32768;
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern uint GetModuleFileNameW(nint module, System.Text.StringBuilder path, uint size);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern uint GetFinalPathNameByHandleW(SafeFileHandle file, System.Text.StringBuilder path, uint size, uint flags);
    [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool K32EnumProcessModules(nint process, [Out] nint[] modules, uint bytes, out uint needed);
    [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetModuleHandleExW(uint flags, nint address, out nint ownedModule);

    private static void AdmittedRoot(string root)
    {
        for (DirectoryInfo? directory = new(root); directory is not null; directory = directory.Parent)
            if (!directory.Exists || (directory.Attributes & FileAttributes.ReparsePoint) != 0)
                throw new IOException("The explicit native root and its ancestors must be ordinary directories.");
    }
    private static string ModulePath(nint loaded)
    {
        var path = new System.Text.StringBuilder(ModulePathChars);
        uint length = GetModuleFileNameW(loaded, path, (uint)path.Capacity);
        if (length == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
        if (length >= path.Capacity) throw new IOException("Loaded module path exceeds the supported bound.");
        return path.ToString();
    }
    private static string FinalPath(FileStream file)
    {
        var path = new System.Text.StringBuilder(ModulePathChars);
        uint length = GetFinalPathNameByHandleW(file.SafeFileHandle, path, (uint)path.Capacity, 0);
        if (length == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
        if (length >= path.Capacity) throw new IOException("Native final path exceeds the supported bound.");
        return path.ToString();
    }
    private static void ModuleIdentity(nint loaded, FileStream target, string expectedHash)
    {
        using var actual = OpenLeaf(ModulePath(loaded));
        if (!GetFileInformationByHandle(target.SafeFileHandle, out var expected) ||
            !GetFileInformationByHandle(actual.SafeFileHandle, out var found))
            throw new Win32Exception(Marshal.GetLastWin32Error());
        if (!FinalPath(actual).Equals(FinalPath(target), StringComparison.OrdinalIgnoreCase) ||
            found.Volume != expected.Volume || found.IndexHigh != expected.IndexHigh || found.IndexLow != expected.IndexLow ||
            actual.Length != target.Length)
            throw new IOException("Loaded native module path or file identity differs from the locked target.");
        actual.Position = 0;
        if (!HashMatches(actual, expectedHash)) throw new IOException("Loaded native module hash differs from the locked target.");
    }
    private static void ExistingModules(string basename, FileStream target, string expectedHash)
    {
        var modules = new nint[ModuleListBytes / IntPtr.Size];
        if (!K32EnumProcessModules(new nint(-1), modules, ModuleListBytes, out uint needed))
            throw new Win32Exception(Marshal.GetLastWin32Error());
        if (needed > ModuleListBytes || needed % IntPtr.Size != 0)
            throw new IOException("The complete own-process module list exceeds the supported 64KiB bound.");
        for (int i = 0; i < needed / IntPtr.Size; i++)
        {
            if (!Path.GetFileName(ModulePath(modules[i])).Equals(basename, StringComparison.OrdinalIgnoreCase)) continue;
            // FROM_ADDRESS takes our own reference. Never free the borrowed
            // enumeration handle or somebody else's independent owner reference.
            if (!GetModuleHandleExW(4, modules[i], out nint owned))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            try { ModuleIdentity(owned, target, expectedHash); }
            finally { NativeLibrary.Free(owned); }
        }
    }

    private static string RequiredString(JsonElement value, string name)
    {
        if (value.ValueKind != JsonValueKind.Object || !value.TryGetProperty(name, out var field) ||
            field.ValueKind != JsonValueKind.String || field.GetString() is not string result)
            throw LoadFailure("Projection descriptor field is missing or has the wrong type: " + name);
        return result;
    }
    private static long RequiredInteger(JsonElement value, string name)
    {
        if (value.ValueKind != JsonValueKind.Object || !value.TryGetProperty(name, out var field) ||
            field.ValueKind != JsonValueKind.Number || !field.TryGetInt64(out long result))
            throw LoadFailure("Projection descriptor integer is missing or invalid: " + name);
        return result;
    }
    private static bool IsHash(string? value)
    {
        if (value is null || value.Length != 64) return false;
        foreach (char c in value) if (!(c is >= '0' and <= '9' or >= 'a' and <= 'f' or >= 'A' and <= 'F')) return false;
        return true;
    }

    // The role's fixture/preview manifest supplies this expected descriptor hash.
    // No cwd/PATH/installed fallback and no negotiation to an older bridge.
    public ProjectionLibrary(string absoluteRoot, string expectedDescriptorSha256)
    {
        if (string.IsNullOrEmpty(absoluteRoot) || absoluteRoot.IndexOf('\0') >= 0 || !Path.IsPathFullyQualified(absoluteRoot) || !IsHash(expectedDescriptorSha256))
            throw LoadFailure("An explicit paired projection root and descriptor identity are required.");
        var root = Path.GetFullPath(absoluteRoot);
        var descriptorPath = Path.Combine(root, "projection-contract-manifest.json");
        var bridgePath = Path.Combine(root, "openrevo_native_bridge.dll");
        FileStream? descriptor = null, bridge = null;
        nint loaded = 0;
        try
        {
            AdmittedRoot(root);
            descriptor = OpenLeaf(descriptorPath);
            if (!HashMatches(descriptor, expectedDescriptorSha256))
                throw LoadFailure("Projection descriptor identity mismatch.");
            descriptor.Position = 0;
            using var document = JsonDocument.Parse(descriptor, new JsonDocumentOptions { MaxDepth = 8, AllowTrailingCommas = false, CommentHandling = JsonCommentHandling.Disallow });
            var value = document.RootElement;
            if (RequiredString(value, "schema") != "revocore.projection.native-candidate.v1" ||
                RequiredString(value, "sourceTableSha256") != TelemetryProjection.SourceTableSha256 ||
                RequiredString(value, "export") != "or_native_project_telemetry_v1" ||
                RequiredString(value, "bridgePath") != "openrevo_native_bridge.dll" ||
                RequiredInteger(value, "contractVersion") != 1)
                throw LoadFailure("Projection descriptor contract mismatch.");
            long nativeBytes = RequiredInteger(value, "bridgeBytes");
            string nativeHash = RequiredString(value, "bridgeSha256");
            if (nativeBytes <= 0 || !IsHash(nativeHash)) throw LoadFailure("Invalid native size or identity.");
            bridge = OpenLeaf(bridgePath);
            if (bridge.Length != nativeBytes || !HashMatches(bridge, nativeHash)) throw LoadFailure("Projection bridge size or identity mismatch.");
            ExistingModules(Path.GetFileName(bridgePath), bridge, nativeHash);
            loaded = LoadLibraryExW(bridgePath, 0, 0x00000900); // DLL_LOAD_DIR | SYSTEM32 only.
            if (loaded == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
            ModuleIdentity(loaded, bridge, nativeHash);
            project = Marshal.GetDelegateForFunctionPointer<Project>(NativeLibrary.GetExport(loaded, "or_native_project_telemetry_v1"));
            module = loaded; retainedBridge = bridge; retainedDescriptor = descriptor;
        }
        catch (Exception error)
        {
            if (loaded != 0) NativeLibrary.Free(loaded);
            bridge?.Dispose(); descriptor?.Dispose();
            if ((error is IOException or UnauthorizedAccessException or JsonException or Win32Exception or
                ArgumentException or NotSupportedException or EntryPointNotFoundException) && error is not ProjectionContractException)
                throw LoadFailure("Projection loading failed.", error);
            throw;
        }
    }

    private static bool HashMatches(Stream stream, string expected) =>
        expected.Length == 64 && Convert.ToHexString(SHA256.HashData(stream)).Equals(expected, StringComparison.OrdinalIgnoreCase);

    /// <summary>Only the synchronous foreign call is protected by an in-flight lease.</summary>
    public int Invoke(byte[] input, byte[] output)
    {
        ArgumentNullException.ThrowIfNull(input);
        ArgumentNullException.ThrowIfNull(output);
        return Invoke(input.AsSpan(), output.AsSpan());
    }

    public unsafe int Invoke(ReadOnlySpan<byte> input, Span<byte> output)
    {
        Project call;
        lock (gate)
        {
            if (closing || module == 0) throw new ObjectDisposedException(nameof(ProjectionLibrary));
            call = project ?? throw new ObjectDisposedException(nameof(ProjectionLibrary));
            calls++;
        }
        try
        {
            // Per-call spans can be stack memory or pinned managed memory. No
            // shared buffer/cache, GCHandle allocation or state lock across FFI.
            byte emptyInput = 0, emptyOutput = 0;
            fixed (byte* read = input)
            fixed (byte* write = output)
            {
                int length = call((nint)(read == null ? &emptyInput : read), (nuint)input.Length,
                    (nint)(write == null ? &emptyOutput : write), (nuint)output.Length);
                if (length is -1 or -2 or -3) throw NativeFailure(length);
                if (length <= 0 || length > output.Length || length > TelemetryProjection.OutputMaxBytes)
                    throw new ProjectionContractException($"Invalid projection response length ({length}).", nativeReturnCode: length);
                return length;
            }
        }
        finally { ReleaseCall(); }
    }

    private static Exception NativeFailure(int code)
    {
        string kind = code switch { -1 => "contract.input", -2 => "contract.capacity", _ => "contract.internal" };
        Exception error = code switch
        {
            -1 => new InvalidDataException("Projection input was rejected (native -1)."),
            -2 => new InvalidDataException("Projection output capacity is insufficient (native -2)."),
            _ => new InvalidOperationException("Projection internal failure (native -3).")
        };
        // InvalidDataException is sealed; structured metadata preserves the
        // required BCL type while supporting a narrow known-projection filter.
        error.Data["OpenRevo.Projection.FailureKind"] = kind;
        error.Data["OpenRevo.Projection.NativeReturnCode"] = code;
        return error;
    }

    private void ReleaseCall()
    {
        (nint Module, FileStream? Bridge, FileStream? Descriptor) release = default;
        lock (gate) { calls--; if (closing && calls == 0) release = Detach(); }
        Free(release);
    }

    private (nint, FileStream?, FileStream?) Detach()
    {
        var result = (module, retainedBridge, retainedDescriptor);
        module = 0; retainedBridge = null; retainedDescriptor = null;
        project = null;
        return result;
    }

    private static void Free((nint Module, FileStream? Bridge, FileStream? Descriptor) release)
    {
        try { if (release.Module != 0) NativeLibrary.Free(release.Module); }
        finally { release.Bridge?.Dispose(); release.Descriptor?.Dispose(); }
    }

    public void Dispose()
    {
        (nint Module, FileStream? Bridge, FileStream? Descriptor) release = default;
        lock (gate)
        {
            if (closing) return;
            closing = true;
            if (calls == 0) release = Detach();
        }
        Free(release);
    }
}
