// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
namespace OpenRevo.Frontend.Presentation;
public sealed record OverviewPowerTargets(int Mode, int? Pl1Watts, int? TgpWatts, int? BaseTgpWatts, int? MaximumBoostWatts, string Detail, DateTimeOffset At)
{
    public string Label => Mode == 4 ? "当前设定" : "原厂目标";
    public string Text => $"{Label} PL1: {Pl1Watts?.ToString() ?? "—"} W | TGP: {TgpWatts?.ToString() ?? "—"} W";
}
