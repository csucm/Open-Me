// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using System.Runtime.InteropServices;
using System.Text.Json;

namespace OpenRevo.Frontend.Presentation;
public enum OverviewSwitch : uint
{
    Wifi = 1,
    Bluetooth = 2,
    Touchpad = 3,
    FnLock = 4
}

public sealed record OverviewSwitches(bool? Wifi, bool? Bluetooth, bool? Touchpad, bool? FnLock)
{
    public string? FnLockSource { get; init; }
    public int? MonochromeLevel { get; init; }

    public bool? Get(OverviewSwitch key) => key switch
    {
        OverviewSwitch.Wifi => Wifi,
        OverviewSwitch.Bluetooth => Bluetooth,
        OverviewSwitch.Touchpad => Touchpad,
        OverviewSwitch.FnLock => FnLock,
        _ => null
    };
}

public sealed record OverviewCpu(int? Mhz, int? Usage, double? PowerW, bool PowerEstimated);
public sealed record OverviewGpu(int? Temperature, int? CoreMhz, int? MemoryMhz, int? Usage, ulong? MemoryTotalBytes, ulong? MemoryUsedBytes, double? PowerW)
{
    public string? AdapterName { get; init; }
    public string? AdapterLuid { get; init; }
    public string? AdapterKind { get; init; }
    public string? MachineKind { get; init; }
    public DateTimeOffset? SampledAt { get; init; }
    public ulong? SharedLimitBytes { get; init; }
    public ulong? SharedUsedBytes { get; init; }
    private bool HasCapacity => MemoryTotalBytes is> 0 and < 1099511627776;
    public bool HasMemory => HasCapacity && MemoryUsedBytes.HasValue && MemoryUsedBytes <= MemoryTotalBytes;
    public double? TotalGiB => HasCapacity ? MemoryTotalBytes / 1073741824d : null;
    public double? UsedGiB => HasMemory ? MemoryUsedBytes / 1073741824d : null;
    public double? MemoryPercent => HasMemory ? 100d * MemoryUsedBytes / MemoryTotalBytes : null;
    public bool ShowsSharedMemory => AdapterKind == "Integrated";
    private bool HasSharedUsage => SharedLimitBytes is> 0 && SharedUsedBytes.HasValue && SharedUsedBytes <= SharedLimitBytes;
    public double? DisplayMemoryTotalGiB => ShowsSharedMemory ? SharedLimitBytes / 1073741824d : TotalGiB;
    public double? DisplayMemoryUsedGiB => ShowsSharedMemory ? (HasSharedUsage ? SharedUsedBytes / 1073741824d : null) : UsedGiB;
    public double? DisplayMemoryPercent => ShowsSharedMemory ? (HasSharedUsage ? 100d * SharedUsedBytes / SharedLimitBytes : null) : MemoryPercent;
}

public sealed record OverviewTelemetry(OverviewCpu Cpu, OverviewGpu Gpu, bool GpuSampled, string CpuSource, string GpuSource)
{
    public int TopologyGeneration { get; init; }
}
