using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

internal interface IPluginPalette
{
    bool IsEmpty { get; }
    string Resolve(string surface, bool dark, string token);
    bool HasSurface(string surface, bool dark);
}

// Colors are overrides. Missing slots retain the original light/dark defaults.
internal sealed class PanelPluginPalette : IPluginPalette
{
    private readonly Dictionary<(string Surface, string Mode, string Token), string> colors = new();
    private static readonly string[] Surfaces = ["main", "mini", "menu", "dialog"];
    private static readonly string[] Tokens = ["background", "surface", "border", "text", "muted", "tint", "subtle", "accent"];
    internal static PanelPluginPalette Empty { get; } = new();
    public bool IsEmpty => colors.Count == 0;
    private PanelPluginPalette() { }

    internal static string Default(string token, bool dark) => (token, dark) switch
    {
        ("background", false) => "ECEEF2", ("background", true) => "171B24",
        ("surface", false) => "F8F9FB", ("surface", true) => "252B37",
        ("border", false) => "DCDFE4", ("border", true) => "3D4451",
        ("text", false) => "242B38", ("text", true) => "EEF1F8",
        ("muted", false) => "5F697A", ("muted", true) => "ACB6C8",
        ("tint", false) => "DFE6F5", ("tint", true) => "333D51",
        ("subtle", false) => "E8ECF2", ("subtle", true) => "343C4B",
        ("accent", false) => "3468CE", ("accent", true) => "92B9FF",
        _ => throw new ArgumentException("Unknown color token.")
    };

    public string Resolve(string surface, bool dark, string token)
        => colors.GetValueOrDefault((surface, dark ? "dark" : "light", token)) ?? Default(token, dark);
    public bool HasSurface(string surface, bool dark)
        => colors.Keys.Any(k => k.Surface == surface && k.Mode == (dark ? "dark" : "light"));

    internal static PanelPluginPalette FromColors(PanelThemeColor[] values)
    {
        var palette = new PanelPluginPalette();
        foreach (var color in values)
        {
            if (!Surfaces.Contains(color.Surface) || color.Mode is not ("light" or "dark") ||
                !Tokens.Contains(color.Token) ||
                color.Value is not { Length: 6 } || !color.Value.All(char.IsAsciiHexDigit) ||
                !palette.colors.TryAdd((color.Surface, color.Mode, color.Token), color.Value.ToUpperInvariant()))
                throw new InvalidDataException("Invalid theme color.");
        }
        palette.ValidateContrast();
        return palette;
    }

    private void ValidateContrast()
    {
        foreach (string surface in Surfaces)
        foreach (bool dark in new[] { false, true })
        {
            string Get(string token) => Resolve(surface, dark, token);
            foreach (string fill in new[] { "background", "surface", "tint", "subtle" })
                if (Contrast(Get("text"), Get(fill)) < 4.5)
                    throw new InvalidDataException($"主题的{surface}文字与背景对比度不足。");
            foreach (string fill in new[] { "background", "surface" })
                if (Contrast(Get("muted"), Get(fill)) < 4.5)
                    throw new InvalidDataException($"主题的{surface}说明文字对比度不足。");
            if (Contrast(Get("accent"), dark ? "171B24" : "FFFFFF") < 4.5 ||
                Contrast(Get("accent"), Get("tint")) < 3)
                throw new InvalidDataException($"主题的{surface}按钮或选中状态对比度不足。");
        }
    }

    internal static double Contrast(string first, string second)
    {
        static double Luminance(string value)
        {
            double Channel(int at)
            {
                double c = Convert.ToInt32(value.Substring(at, 2), 16) / 255d;
                return c <= .04045 ? c / 12.92 : Math.Pow((c + .055) / 1.055, 2.4);
            }
            return .2126 * Channel(0) + .7152 * Channel(2) + .0722 * Channel(4);
        }
        double a = Luminance(first), b = Luminance(second);
        return (Math.Max(a, b) + .05) / (Math.Min(a, b) + .05);
    }
}
