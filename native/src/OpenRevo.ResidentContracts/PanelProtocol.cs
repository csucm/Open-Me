namespace OpenRevo.ResidentProtocol;

public static partial class PanelProtocol
{
    public static bool ValidPipeName(string name) => name.StartsWith(PipePrefix, StringComparison.Ordinal) &&
        Guid.TryParseExact(name[PipePrefix.Length..], "N", out _);
}
