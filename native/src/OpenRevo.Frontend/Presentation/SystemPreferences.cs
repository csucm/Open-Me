// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using System.Text.Json;

namespace OpenRevo.Frontend.Presentation;
public sealed record SystemPreferences(string WakeMode = "remember", bool MiniAutoHide = true, bool LastMini = false, bool UnlockBatteryLimit = false, string OsdTheme = "cinema", int OsdScale = 100, string OsdPosition = "top-left", int LogLevel = 1, string LogFilter = "", string MotionSpeed = "normal", bool TrayTelemetry = false, string TrayContents = "performance,gpu,battery,panel");
