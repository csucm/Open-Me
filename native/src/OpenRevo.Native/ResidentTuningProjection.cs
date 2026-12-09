
#if !RESIDENT_PANEL_HOST
using OpenRevo.Core.Hal;
#endif

using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
    private static PanelTuningProfile EncodeTuning(TuningProfile p) => new(p.Pl1, p.Pl2, p.Pl4, p.TemperatureEnabled,
        p.TemperatureC, p.GpuSuperPerformance, p.GpuBoostEnabled, p.GpuBoostWatts, p.GpuBaseWatts,
        p.Offsets is { } o ? new(o.CoreMhz, o.MemoryMhz) : null, p.CustomFans, EncodeCurve(p.CpuCurve),
        EncodeCurve(p.GpuCurve), p.SmoothFans, p.FanStepMs);
    private static TuningProfile DecodeTuning(PanelTuningProfile p) => new(p.Pl1, p.Pl2, p.Pl4, p.TemperatureEnabled,
        p.TemperatureC, p.GpuSuperPerformance, p.GpuBoostEnabled, p.GpuBoostWatts, p.GpuBaseWatts,
        p.Offsets is { } o ? new(o.CoreMhz, o.MemoryMhz) : null, p.CustomFans, DecodeCurve(p.CpuCurve),
        DecodeCurve(p.GpuCurve), p.SmoothFans, p.FanStepMs);
    private static PanelFanPoint[] EncodeCurve(FanPoint[] curve) => curve.Select(p => new PanelFanPoint(p.Celsius, p.Percent)).ToArray();
    private static FanPoint[] DecodeCurve(PanelFanPoint[] curve) => curve.Select(p => new FanPoint(p.Celsius, p.Percent)).ToArray();
}
