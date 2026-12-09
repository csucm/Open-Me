// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
namespace OpenRevo.Native.ResidentSupport;

public sealed record InternalDisplayCandidate(string DeviceName, string Panel, string Name, string Adapter, int Technology, bool Active, bool Available, bool SharedSource = false)
{
    public string? SourceAdapterLuid { get; init; }
    public string? TargetAdapterLuid { get; init; }
}
