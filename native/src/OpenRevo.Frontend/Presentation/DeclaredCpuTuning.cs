// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using System.Text.Json;

namespace OpenRevo.Frontend.Presentation;
public sealed record DeclaredCpuTuningLimits(int Pl1Min, int Pl1Max, int Pl2Min, int Pl2Max, bool FanCurve);
