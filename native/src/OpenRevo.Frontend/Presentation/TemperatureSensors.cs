// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using System.Runtime.InteropServices;

namespace OpenRevo.Frontend.Presentation;
public sealed record TemperatureReading(int? Cpu, int? Gpu, string CpuSource = "Windows 处理器温区");
