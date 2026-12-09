// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using OpenRevo.Frontend.Presentation;
using System.Buffers.Binary;
using System.Runtime.InteropServices;

namespace OpenRevo.Native.ResidentSupport;
public sealed record DisplayState(int Width, int Height, int Hertz, int[] Rates, string DeviceName, string Panel = "未知", bool Active = true);
public static class DisplayControl
{
    internal static string AdapterDescription(string name)
    {
        for (uint i = 0; i < 64; i++)
        {
            var adapter = NewDevice();
            if (!EnumDisplayDevicesW(null, i, ref adapter, 0))
                break;
            if (adapter.Name.Equals(name, StringComparison.OrdinalIgnoreCase))
                return adapter.Description;
        }

        return "";
    }

    private static DisplayDevice NewDevice() => new()
    {
        Size = Marshal.SizeOf<DisplayDevice>(),
        Name = "",
        Description = "",
        Id = "",
        Key = ""
    };
    private static byte[] Mode(string device, int index)
    {
        var data = new byte[220];
        if (!TryReadMode(device, index, data))
            throw new IOException("无法读取内置显示模式。");
        return data;
    }

    private static void InitializeModeBuffer(byte[] data)
    {
        Array.Clear(data);
        BinaryPrimitives.WriteUInt16LittleEndian(data.AsSpan(68), (ushort)data.Length);
    }

    private static bool TryReadMode(string device, int index, byte[] data)
    {
        // Same extended enumeration as upstream; includes supported rotated
        // orientations, without EDS_RAWMODE (which ignores panel capability).
        InitializeModeBuffer(data);
        if (EnumDisplaySettingsExW(device, index, data, 4))
            return true;
        InitializeModeBuffer(data);
        return EnumDisplaySettingsW(device, index, data);
    }

    public static (int Hertz, string Panel) ReadCurrentRefresh()
    {
        var mode = ReadCurrentMode();
        return (mode.Hertz, mode.Panel.Panel);
    }

    private static (InternalDisplayCandidate Panel, byte[] Buffer, int Width, int Height, int Bits, int Hertz) ReadCurrentMode()
    {
        var selected = DisplayTopology.Internal();
        var buffer = Mode(selected.DeviceName, -1);
        int width = BitConverter.ToInt32(buffer, 172);
        int height = BitConverter.ToInt32(buffer, 176);
        int bits = BitConverter.ToInt32(buffer, 168);
        int hertz = BitConverter.ToInt32(buffer, 184);
        DiagnosticLog.RecordDisplayMode(selected, width, height, bits, hertz);
        if (width <= 0 || height <= 0 || hertz <= 1)
            throw new IOException("Windows未提供有效的当前内置屏显示模式。");
        return (selected, buffer, width, height, bits, hertz);
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct DisplayDevice
    {
        public int Size;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
        public string Name;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
        public string Description;
        public uint Flags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
        public string Id;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
        public string Key;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumDisplayDevicesW(string? adapter, uint index, ref DisplayDevice device, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumDisplaySettingsW(string? device, int mode, [In, Out] byte[] data);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumDisplaySettingsExW(string? device, int mode, [In, Out] byte[] data, uint flags);
}
