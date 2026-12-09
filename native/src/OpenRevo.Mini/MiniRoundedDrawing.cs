using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private static uint Argb(uint color)=>0xff000000|(color&0xff)<<16|(color&0xff00)|(color>>16&0xff);
    private void NativeBox(nint dc,Rect rect,uint fill,uint line,double radius=9)
    {
        int saved=SaveDC(dc);nint graphics=0,path=0,brush=0,pen=0;
        try
        {
            Check(GdipCreateFromHDC(dc,out graphics),"rounded surface");GdipSetSmoothingMode(graphics,4);
            float stroke=(float)scale;
            float x=rect.Left+stroke/2,y=rect.Top+stroke/2,width=rect.Right-rect.Left-stroke,height=rect.Bottom-rect.Top-stroke;
            if(width<=0||height<=0)return;
            float diameter=(float)Math.Min(Px(radius)*2,Math.Min(width,height));
            Check(GdipCreatePath(0,out path),"rounded path");
            GdipAddPathArc(path,x,y,diameter,diameter,180,90);
            GdipAddPathArc(path,x+width-diameter,y,diameter,diameter,270,90);
            GdipAddPathArc(path,x+width-diameter,y+height-diameter,diameter,diameter,0,90);
            GdipAddPathArc(path,x,y+height-diameter,diameter,diameter,90,90);GdipClosePathFigure(path);
            Check(GdipCreateSolidFill(Argb(fill),out brush),"rounded fill");Check(GdipFillPath(graphics,brush,path),"fill path");
            Check(GdipCreatePen1(Argb(line),stroke,2,out pen),"rounded stroke");Check(GdipDrawPath(graphics,pen,path),"stroke path");
        }
        finally
        {
            if(pen!=0)GdipDeletePen(pen);if(brush!=0)GdipDeleteBrush(brush);if(path!=0)GdipDeletePath(path);
            if(graphics!=0)GdipDeleteGraphics(graphics);RestoreDC(dc,saved);
        }
    }
    [DllImport("gdiplus.dll")]private static extern int GdipSetSmoothingMode(nint graphics,int mode);
    [DllImport("gdiplus.dll")]private static extern int GdipCreatePath(int fill,out nint path);
    [DllImport("gdiplus.dll")]private static extern int GdipAddPathArc(nint path,float x,float y,float width,float height,float start,float sweep);
    [DllImport("gdiplus.dll")]private static extern int GdipClosePathFigure(nint path);
    [DllImport("gdiplus.dll")]private static extern int GdipCreateSolidFill(uint argb,out nint brush);
    [DllImport("gdiplus.dll")]private static extern int GdipFillPath(nint graphics,nint brush,nint path);
    [DllImport("gdiplus.dll")]private static extern int GdipCreatePen1(uint argb,float width,int unit,out nint pen);
    [DllImport("gdiplus.dll")]private static extern int GdipDrawPath(nint graphics,nint pen,nint path);
    [DllImport("gdiplus.dll")]private static extern int GdipDeletePath(nint path);
    [DllImport("gdiplus.dll")]private static extern int GdipDeleteBrush(nint brush);
    [DllImport("gdiplus.dll")]private static extern int GdipDeletePen(nint pen);
}
