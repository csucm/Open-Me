using Windows.Graphics;

namespace OpenRevo.Native;

// The approved C timeline. Screen coordinates are physical pixels; the travel
// cap is converted once from DIP using the source window's rasterization scale.
internal static class PanelHandoffGeometry
{
    internal const int DurationMilliseconds = OpenRevo.Frontend.PanelTransitionGeometry.DurationMilliseconds;
    internal static double Smooth(double value) => OpenRevo.Frontend.PanelTransitionGeometry.Smooth(value);
    internal static (double X, double Y) Travel(RectInt32 large, RectInt32 small, double scale) =>
        OpenRevo.Frontend.PanelTransitionGeometry.Travel(new(large.X, large.Y, large.Width, large.Height),
            new(small.X, small.Y, small.Width, small.Height), scale);
    internal static (double Large, double Mini) Opacity(double progress) =>
        OpenRevo.Frontend.PanelTransitionGeometry.Opacity(progress);
}
