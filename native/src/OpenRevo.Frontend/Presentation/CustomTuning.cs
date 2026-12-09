// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
namespace OpenRevo.Frontend.Presentation;
public sealed record FanPoint(int Celsius, int Percent);
public sealed record TuningProfile(int Pl1, int Pl2, int Pl4, bool TemperatureEnabled, int TemperatureC, bool GpuSuperPerformance, bool GpuBoostEnabled, int GpuBoostWatts, int GpuBaseWatts, ClockOffsets? Offsets, bool CustomFans, FanPoint[] CpuCurve, FanPoint[] GpuCurve, bool SmoothFans, int FanStepMs)
{
    public static FanPoint[] DefaultCurve() => [new(40, 22), new(50, 30), new(60, 45), new(68, 55), new(75, 65), new(82, 75), new(88, 85), new(95, 100)];
    public TuningProfile Copy() => this with
    {
        CpuCurve = CpuCurve.ToArray(),
        GpuCurve = GpuCurve.ToArray()
    };
}

public enum CpuPowerLimit
{
    Pl1,
    Pl2,
    Pl4
}

public static class TuningDraftEditing
{
    public const int Pl4Headroom = 20;
    private static (int Pl1, int Pl2, int Pl4) AdaptCpuLimits(int pl1, int pl2, int pl4, int pl1Max, int pl2Max, int pl4Max)
    {
        int shortLimit = Math.Clamp(pl2, 15, pl2Max);
        int sustainedLimit = Math.Clamp(pl1, 15, Math.Min(pl1Max, shortLimit));
        int peakLimit = Math.Clamp(pl4, shortLimit + Pl4Headroom, pl4Max);
        return (sustainedLimit, shortLimit, peakLimit);
    }

    public static TuningProfile FitCpuDraft(TuningProfile draft, int pl1Max, int pl2Max, int pl4Max)
    {
        var(pl1, pl2, pl4) = AdaptCpuLimits(draft.Pl1, draft.Pl2, draft.Pl4, pl1Max, pl2Max, pl4Max);
        return draft with
        {
            Pl1 = pl1,
            Pl2 = pl2,
            Pl4 = pl4
        };
    }

    public static TuningProfile EditCpuDraft(TuningProfile draft, CpuPowerLimit limit, int value, int pl1Max, int pl2Max, int pl4Max) => FitCpuDraft(EditCpuValue(draft, limit, value), pl1Max, pl2Max, pl4Max);
    private static TuningProfile EditCpuValue(TuningProfile draft, CpuPowerLimit limit, int value)
    {
        return limit switch
        {
            CpuPowerLimit.Pl1 => draft with
            {
                Pl1 = value,
                Pl2 = Math.Max(value, draft.Pl2)
            },
            CpuPowerLimit.Pl2 => draft with
            {
                Pl2 = value
            },
            CpuPowerLimit.Pl4 => draft with
            {
                Pl4 = value,
                Pl2 = Math.Min(draft.Pl2, value - Pl4Headroom)
            },
            _ => throw new ArgumentOutOfRangeException(nameof(limit))};
    }
}
