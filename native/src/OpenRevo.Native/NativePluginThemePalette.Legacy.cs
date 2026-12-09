using OpenRevo.PluginHost;

namespace OpenRevo.Native;

internal static partial class NativePluginThemePalette
{
    private sealed class LegacyPalette(PluginThemePalette palette) : IPluginPalette
    {
        public bool IsEmpty => palette.IsEmpty;
        public string Resolve(string surface, bool dark, string token) => palette.Resolve(surface, dark, token);
        public bool HasSurface(string surface, bool dark) => palette.HasSurface(surface, dark);
    }

    internal static void Apply(PluginThemePalette palette) => Apply(new LegacyPalette(palette));
}
