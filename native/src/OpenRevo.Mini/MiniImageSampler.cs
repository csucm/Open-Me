using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

// Uses the exact source pixel extent rather than the PNG's authoring DPI.
// Prefiltered reduction keeps thin SVG-derived strokes; half-pixel centers
// align the destination grid, and mirrored sampling avoids a transparent rim.
internal sealed class MiniImageSampler : IDisposable
{
    private nint attributes;
    internal MiniImageSampler()
    {
        Check(GdipCreateImageAttributes(out attributes));
        try{Check(GdipSetImageAttributesWrapMode(attributes,3,0,false));}
        catch{Dispose();throw;}
    }
    internal void Draw(nint graphics,nint image,int x,int y,int width,int height)
    {
        if(attributes==0)throw new ObjectDisposedException(nameof(MiniImageSampler));
        Check(GdipSetInterpolationMode(graphics,7)); // HighQualityBicubic, with prefiltering.
        Check(GdipSetPixelOffsetMode(graphics,4)); // Half: physical pixel centers at n + .5.
        Check(GdipGetImageWidth(image,out uint sourceWidth));Check(GdipGetImageHeight(image,out uint sourceHeight));
        if(sourceWidth==0||sourceHeight==0||sourceWidth>int.MaxValue||sourceHeight>int.MaxValue)
            throw new InvalidDataException("无效图标像素范围。");
        Check(GdipDrawImageRectRectI(graphics,image,x,y,width,height,0,0,(int)sourceWidth,(int)sourceHeight,2,attributes,0,0));
    }
    public void Dispose(){if(attributes!=0){GdipDisposeImageAttributes(attributes);attributes=0;}}
    private static void Check(int status){if(status!=0)throw new InvalidOperationException("图标像素采样 / GDI+ "+status);}
    [DllImport("gdiplus.dll")]private static extern int GdipCreateImageAttributes(out nint attributes);
    [DllImport("gdiplus.dll")]private static extern int GdipDisposeImageAttributes(nint attributes);
    [DllImport("gdiplus.dll")]private static extern int GdipSetImageAttributesWrapMode(nint attributes,int mode,uint color,[MarshalAs(UnmanagedType.Bool)]bool clamp);
    [DllImport("gdiplus.dll")]private static extern int GdipSetInterpolationMode(nint graphics,int mode);
    [DllImport("gdiplus.dll")]private static extern int GdipSetPixelOffsetMode(nint graphics,int mode);
    [DllImport("gdiplus.dll")]private static extern int GdipGetImageWidth(nint image,out uint width);
    [DllImport("gdiplus.dll")]private static extern int GdipGetImageHeight(nint image,out uint height);
    [DllImport("gdiplus.dll")]private static extern int GdipDrawImageRectRectI(nint graphics,nint image,int x,int y,int width,int height,
        int sourceX,int sourceY,int sourceWidth,int sourceHeight,int sourceUnit,nint attributes,nint callback,nint data);
}
