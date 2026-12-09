// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using System.Text.Json;

namespace OpenRevo.Frontend.Presentation;
// Display preferences only. No service or device state is stored here.
public sealed record MiniLayout(int Version, string[] Top, string? [] Quick)
{
    public const int CurrentVersion = 1;
    public static readonly string[] TopIds = ["performance", "gpu", "refresh", "brightness", "keyboard", "battery"];
    public static readonly string[] QuickIds = ["touchpad", "win", "fn", "camera", "mic", "osd", "boost", "awake", "screen"];
    public static MiniLayout Default => new(CurrentVersion, [..TopIds], ["boost", "camera", "mic", "win", "awake", "screen"]);

    public MiniLayout Copy() => new(Version, [..Top], [..Quick]);
    public bool SameAs(MiniLayout other) => Version == other.Version && Top.SequenceEqual(other.Top) && Quick.SequenceEqual(other.Quick);
}

public sealed record MiniLayoutRead(MiniLayout Layout, string? Issue);
