// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using OpenRevo.Frontend.Presentation;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Text.Json.Nodes;

namespace OpenRevo.Native.ResidentSupport;
public sealed record TuningPreset(string Id, string Name, string Icon, bool BuiltIn, TuningProfile Profile, string[] Adjustments)
{
    public override string ToString() => Name;
}

public sealed class PresetName
{
    public static string ValidName(string? name)
    {
        name = name?.Trim() ?? "";
        if (name.Length is < 1 or > 12 || name.Any(char.IsControl))
            throw new ArgumentException("方案名需为1–12个字符。");
        return name;
    }
}
