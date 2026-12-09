// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using System.Runtime.InteropServices;

namespace OpenRevo.Frontend.Presentation;
public sealed record SystemSnapshot(double? CpuPercent, double? UsedMemoryGiB, double? TotalMemoryGiB, int? BatteryPercent, bool? OnAc, bool? Charging, double WorkingSetMiB, double PrivateMiB, DateTimeOffset At);
