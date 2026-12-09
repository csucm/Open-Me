using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;
using Microsoft.Win32.SafeHandles;

namespace OpenRevo.Sensors;

/// <summary>Owned only by the existing sensor worker, including Open and Dispose.</summary>
public sealed class SensorLibrary : IDisposable
{
    private nint module, state;
    private FileStream? retainedDescriptor, retainedBridge;
    private Open? open;
    private ReadEntry? read;
    private Close? close;
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate nint Open();
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int ReadEntry(nint state, byte[] input, nuint length, [Out] byte[] output, nuint capacity);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate void Close(nint state);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, uint share, nint security, uint creation, uint flags, nint template);
    [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetFileInformationByHandle(SafeFileHandle file, out FileInformation info);
    [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
    private static extern uint GetFileType(SafeFileHandle file);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern nint LoadLibraryExW(string path, nint reserved, uint flags);
    [StructLayout(LayoutKind.Sequential)] private struct FileInformation
    {
        public uint Attributes, CreationLow, CreationHigh, AccessLow, AccessHigh,
            WriteLow, WriteHigh, Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow;
    }
    // Leaf handles reject reparse points and retain read-sharing locks. An
    // admitted trusted ancestor is still required; this is not an ancestor lock.
    private static FileStream OpenLeaf(string path)
    {
        var handle = CreateFileW(path, 0x80000000, 1, 0, 3, 0x00200080, 0);
        try
        {
            if (handle.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error());
            if (!GetFileInformationByHandle(handle, out var info)) throw new Win32Exception(Marshal.GetLastWin32Error());
            if ((info.Attributes & (0x400u | 0x10u)) != 0 || GetFileType(handle) != 1)
                throw new InvalidDataException("Sensor artifacts must be ordinary non-reparse leaf files.");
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

    private static bool IsHash(string? text)
    {
        if (text is null || text.Length != 64) return false;
        foreach (char c in text) if (!(c is >= '0' and <= '9' or >= 'a' and <= 'f')) return false;
        return true;
    }
    private static bool HashMatches(Stream input, string expected) =>
        Convert.ToHexString(SHA256.HashData(input)).Equals(expected, StringComparison.OrdinalIgnoreCase);
    private static InvalidDataException Invalid(string field) => new("Invalid sensor descriptor: " + field);
    private static string Text(JsonElement value, string key)
    {
        if (!value.TryGetProperty(key, out var field) || field.ValueKind != JsonValueKind.String || field.GetString() is not string text) throw Invalid(key);
        return text;
    }
    private static long Number(JsonElement value, string key)
    {
        if (!value.TryGetProperty(key, out var field) || field.ValueKind != JsonValueKind.Number || !field.TryGetInt64(out long number)) throw Invalid(key);
        string raw = field.GetRawText();
        foreach (char c in raw) if (c is < '0' or > '9') throw Invalid(key);
        return number;
    }
    private static void Exports(JsonElement root, string key, string[] expected)
    {
        if (!root.TryGetProperty(key, out var list) || list.ValueKind != JsonValueKind.Array || list.GetArrayLength() != expected.Length) throw Invalid(key);
        int at = 0;
        foreach (var item in list.EnumerateArray())
            if (item.ValueKind != JsonValueKind.String || item.GetString() != expected[at++]) throw Invalid(key);
    }
    private static void Fields(JsonElement value)
    {
        string[] names = { "schema", "contractId", "contractVersion", "contractSha256", "bridgePath", "bridgeBytes", "bridgeSha256", "architecture", "pointerBits", "callingConvention", "sensorExports", "combinedExports", "requestMinBytes", "requestMaxBytes", "outputCapacityMinBytes", "outputCapacityMaxBytes", "returnSemantics" };
        if (value.ValueKind != JsonValueKind.Object) throw Invalid("root");
        uint seen = 0;
        foreach (var property in value.EnumerateObject())
        {
            int index = Array.IndexOf(names, property.Name);
            if (index < 0 || (seen & (1u << index)) != 0) throw Invalid("unknown/duplicate field");
            seen |= 1u << index;
        }
        if (seen != (1u << names.Length) - 1) throw Invalid("missing field");
    }
    public SensorLibrary(string absoluteRoot, string expectedSensorDescriptorSha256)
    {
        try
        {
            if (string.IsNullOrEmpty(absoluteRoot) || absoluteRoot.IndexOf('\0') >= 0 || !Path.IsPathFullyQualified(absoluteRoot) || !IsHash(expectedSensorDescriptorSha256))
                throw Invalid("explicit root and descriptor identity required");
            string root = Path.GetFullPath(absoluteRoot);
            AdmittedRoot(root);
            string bridgePath = Path.Combine(root, SensorContract.BridgePath);
            retainedDescriptor = OpenLeaf(Path.Combine(root, SensorContract.DescriptorPath));
            if (retainedDescriptor.Length is < 1 or > 16384 || !HashMatches(retainedDescriptor, expectedSensorDescriptorSha256)) throw Invalid("descriptor hash/size");
            retainedDescriptor.Position = 0;
            byte[] raw = new byte[(int)retainedDescriptor.Length];
            retainedDescriptor.ReadExactly(raw);
            if (raw.Length >= 3 && raw[0] == 0xef && raw[1] == 0xbb && raw[2] == 0xbf) throw Invalid("BOM");
            using var document = JsonDocument.Parse(raw, new JsonDocumentOptions { MaxDepth = 8, AllowTrailingCommas = false, CommentHandling = JsonCommentHandling.Disallow });
            var value = document.RootElement;
            Fields(value);
            if (Text(value, "schema") != SensorContract.Schema || Text(value, "contractId") != SensorContract.ContractId ||
                Number(value, "contractVersion") != SensorContract.ContractVersion || Text(value, "contractSha256") != SensorContract.ContractSha256 ||
                Text(value, "bridgePath") != SensorContract.BridgePath || Text(value, "architecture") != "amd64" || Number(value, "pointerBits") != 64 ||
                Text(value, "callingConvention") != "cdecl" || Text(value, "returnSemantics") != SensorContract.ReturnSemantics ||
                Number(value, "requestMinBytes") != SensorContract.RequestMinBytes || Number(value, "requestMaxBytes") != SensorContract.RequestMaxBytes ||
                Number(value, "outputCapacityMinBytes") != SensorContract.OutputMinBytes || Number(value, "outputCapacityMaxBytes") != SensorContract.OutputMaxBytes) throw Invalid("ABI contract");
            Exports(value, "sensorExports", new[] { SensorContract.OpenExport, SensorContract.ReadExport, SensorContract.CloseExport });
            Exports(value, "combinedExports", new[] { SensorContract.PureExport, SensorContract.OpenExport, SensorContract.ReadExport, SensorContract.CloseExport });
            long bytes = Number(value, "bridgeBytes");
            string hash = Text(value, "bridgeSha256");
            if (bytes <= 0 || !IsHash(hash)) throw Invalid("native identity");
            retainedBridge = OpenLeaf(bridgePath);
            if (retainedBridge.Length != bytes || !HashMatches(retainedBridge, hash)) throw Invalid("native size/hash");
            ExistingModules(Path.GetFileName(bridgePath), retainedBridge, hash);
            module = LoadLibraryExW(bridgePath, 0, 0x00000900);
            if (module == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
            ModuleIdentity(module, retainedBridge, hash);
            close = Marshal.GetDelegateForFunctionPointer<Close>(NativeLibrary.GetExport(module, SensorContract.CloseExport));
            open = Marshal.GetDelegateForFunctionPointer<Open>(NativeLibrary.GetExport(module, SensorContract.OpenExport));
            read = Marshal.GetDelegateForFunctionPointer<ReadEntry>(NativeLibrary.GetExport(module, SensorContract.ReadExport));
            state = open();
            if (state == 0) throw new IOException("Unable to open panel sensors.");
        }
        catch (Exception error)
        {
            Dispose();
            if (error is InvalidDataException) throw;
            if (error is JsonException) throw new InvalidDataException("Invalid sensor descriptor JSON.", error);
            if (error is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException or Win32Exception or EntryPointNotFoundException)
                throw new IOException("Sensor loading failed.", error);
            throw;
        }
    }
    // The owning worker serializes requests and owns the original output buffer.
    // Native negative returns remain ints; there is no capacity retry/replay.
    public int Read(byte[] request, byte[] output)
    {
        if (state == 0 || read is null) throw new ObjectDisposedException(nameof(SensorLibrary));
        return read(state, request, (nuint)request.Length, output, (nuint)output.Length);
    }
    public void Dispose()
    {
        nint releaseState = state, releaseModule = module;
        Close? releaseClose = close;
        state = 0; module = 0; open = null; read = null; close = null;
        try { if (releaseState != 0) releaseClose?.Invoke(releaseState); }
        finally
        {
            try { if (releaseModule != 0) NativeLibrary.Free(releaseModule); }
            finally
            {
                try { retainedBridge?.Dispose(); }
                finally { retainedBridge = null; retainedDescriptor?.Dispose(); retainedDescriptor = null; }
            }
        }
    }
}
