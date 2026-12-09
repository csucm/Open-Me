// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using System.Text.Json;

namespace OpenRevo.Frontend.Presentation;
public static class OverviewLayout
{
    public static readonly string[] BuiltIns = ["cpu", "gpu", "vram", "fan", "performance", "battery", "display"];
    public static string[] Normalize(IEnumerable<string> items) => items.Where(BuiltIns.Contains).Distinct().ToArray();
}
