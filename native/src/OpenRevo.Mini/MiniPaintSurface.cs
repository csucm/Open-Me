using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    // UI-thread-owned DIBs grow only when required and are reused across paints.
    // Disabled opacity is composed offscreen before the one screen copy.
    private sealed class PaintSurface : IDisposable
    {
        private nint dc,bitmap,previous,pixels;
        private int width,height;
        private PaintSurface? dimmed;
        internal nint Begin(nint target,Rect bounds,out int saved)
        {
            Ensure(target,bounds.Right-bounds.Left,bounds.Bottom-bounds.Top);
            saved=SaveDC(dc);SetViewportOrgEx(dc,-bounds.Left,-bounds.Top,0);return dc;
        }
        private void Ensure(nint target,int w,int h)
        {
            if(w<=0||h<=0||(long)w*h*4>64*1024*1024)throw new InvalidDataException("Invalid paint bounds.");
            if(dc==0){dc=CreateCompatibleDC(target);if(dc==0)throw new System.ComponentModel.Win32Exception();}
            if(bitmap!=0&&w<=width&&h<=height)return;
            if(bitmap!=0){SelectObject(dc,previous);DeleteObject(bitmap);bitmap=0;}
            width=Math.Max(width,w);height=Math.Max(height,h);
            var info=new PixelBitmapInfo{Size=40,Width=width,Height=-height,Planes=1,Bits=32};
            bitmap=CreateDIBSection(dc,ref info,0,out pixels,0,0);if(bitmap==0)throw new System.ComponentModel.Win32Exception();
            previous=SelectObject(dc,bitmap);
        }
        internal void Present(nint target,Rect bounds,uint backdrop,bool dim,int saved,bool opaque=false)
        {
            RestoreDC(dc,saved);int w=bounds.Right-bounds.Left,h=bounds.Bottom-bounds.Top;
            nint source=dc;
            if(dim)
            {
                dimmed??=new();dimmed.Ensure(target,w,h);Fill(dimmed.dc,new(0,0,w,h),backdrop);
                if(!BlendControl(dimmed.dc,0,0,w,h,dc,0,0,w,h,new DimBlend{Alpha=153}))throw new System.ComponentModel.Win32Exception();
                source=dimmed.dc;
            }
            if(opaque)
            {
                // GDI writes RGB but leaves zero alpha in a 32-bit DIB. The
                // extended DWM caption consumes that alpha, unlike normal client GDI.
                if(!GdiFlush())throw new IOException("Mini caption drawing could not be completed.");
                var surface=dim?dimmed!:this;
                for(int y=0;y<h;y++)
                {
                    uint* row=(uint*)surface.pixels+y*surface.width;
                    for(int x=0;x<w;x++)row[x]|=0xff000000;
                }
            }
            if(!CopyPaint(target,bounds.Left,bounds.Top,w,h,source,0,0,0x00CC0020))throw new System.ComponentModel.Win32Exception();
        }
        internal void Clear(nint target,Rect bounds)
        {
            int w=bounds.Right-bounds.Left,h=bounds.Bottom-bounds.Top;
            if(w<=0||h<=0)return;
            Begin(target,bounds,out int saved);RestoreDC(dc,saved);
            if(!GdiFlush())throw new IOException("Mini caption clear could not be completed.");
            for(int y=0;y<h;y++)
            {
                uint* row=(uint*)pixels+y*width;
                for(int x=0;x<w;x++)row[x]=0;
            }
            if(!CopyPaint(target,bounds.Left,bounds.Top,w,h,dc,0,0,0x00CC0020))throw new System.ComponentModel.Win32Exception();
        }
        public void Dispose()
        {
            dimmed?.Dispose();dimmed=null;
            if(dc!=0&&previous!=0)SelectObject(dc,previous);
            if(bitmap!=0)DeleteObject(bitmap);if(dc!=0)DeleteDC(dc);
            dc=bitmap=previous=pixels=0;width=height=0;
        }
    }
    [DllImport("gdi32.dll",EntryPoint="BitBlt")]private static extern bool CopyPaint(nint target,int x,int y,int width,int height,nint source,int sx,int sy,uint operation);
}
