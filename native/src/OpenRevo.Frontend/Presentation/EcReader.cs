// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
namespace OpenRevo.Frontend.Presentation;
public sealed record EcSnapshot(int? CpuFan, int? GpuFan, int? BatteryLimit, bool? FanBoost, string Status);
