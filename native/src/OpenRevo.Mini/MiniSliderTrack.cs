namespace OpenRevo.Mini;

// The native trackbar stores the value and provides track dimensions. Input
// and GDI presentation share this mapping instead of its last painted thumb.
internal readonly record struct MiniSliderTrack(int Left,int Right,int Y,int Minimum,int Maximum)
{
    internal int Position(int value) => Left+(int)Math.Round((Right-Left)*
        ((double)(Math.Clamp(value,Minimum,Maximum)-Minimum)/(Maximum-Minimum)),MidpointRounding.AwayFromZero);

    internal int ValueAt(int x) => Minimum+(int)Math.Round((Maximum-Minimum)*
        ((double)Math.Clamp(x-Left,0,Right-Left)/(Right-Left)),MidpointRounding.AwayFromZero);
}
