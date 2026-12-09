using System.ComponentModel;
using System.Runtime.InteropServices;

namespace OpenRevo.ResidentProtocol;

// A bounded, non-activating pixel window. Caption actions are forwarded to the
// current frontend's lifecycle; bitmap coordinates never invoke device controls.
public sealed class PanelHandoffLayer : IDisposable
{
    private nint window,dc,bitmap,previous;
    private readonly PanelHandoffPixels image;
    private readonly Action<uint> command;
    private static readonly Dictionary<nint,PanelHandoffLayer> layers=[];
    private static readonly Procedure callback=Dispatch;
    private static ushort atom;
    public PanelHandoffLayer(PanelHandoffPixels image,Action<uint> command)
    {
        if(!image.Valid)throw new InvalidDataException("Invalid pixel surface.");
        this.image=image;this.command=command;
        try
        {
            dc=CreateCompatibleDC(0);if(dc==0)Throw();
            var info=new BitmapInfo{Size=40,Width=image.Bounds.Width,Height=-image.Bounds.Height,Planes=1,Bits=32};
            bitmap=CreateDIBSection(dc,ref info,0,out var bits,0,0);if(bitmap==0)Throw();
            previous=SelectObject(dc,bitmap);Marshal.Copy(image.Bgra,0,bits,image.Bgra.Length);
            if(atom==0)
            {
                var cls=new WindowClass{Size=(uint)Marshal.SizeOf<WindowClass>(),Procedure=callback,Instance=GetModuleHandleW(null),
                    Cursor=LoadCursorW(0,32512),Name="OpenRevo.CrossFrontendPixels.v1"};
                atom=RegisterClassExW(ref cls);if(atom==0)Throw();
            }
            window=CreateWindowExW(0x08080080,"OpenRevo.CrossFrontendPixels.v1","",0x80000000,
                image.Bounds.X,image.Bounds.Y,image.Bounds.Width,image.Bounds.Height,0,0,GetModuleHandleW(null),0);
            if(window==0)Throw();layers.Add(window,this);
        }
        catch{Dispose();throw;}
    }
    public void Paint(double alpha,double x=0,double y=0,bool input=false)
    {
        if(window==0)return;
        long style=GetWindowLongPtrW(window,-20).ToInt64();long next=input?style&~0x20L:style|0x20L;
        if(style!=next)SetWindowLongPtrW(window,-20,(nint)next);
        var position=new Point{X=image.Bounds.X+(int)Math.Round(x),Y=image.Bounds.Y+(int)Math.Round(y)};
        var size=new Point{X=image.Bounds.Width,Y=image.Bounds.Height};var source=new Point();
        var blend=new Blend{Alpha=(byte)Math.Round(Math.Clamp(alpha,0,1)*255),Format=1};
        if(!UpdateLayeredWindow(window,0,ref position,ref size,dc,ref source,0,ref blend,2))Throw();
        ShowWindow(window,4);
    }
    public void Raise()=>SetWindowPos(window,0,0,0,0,0,0x13);
    public void Hide(){if(window!=0)ShowWindow(window,0);}
    public void Dispose()
    {
        if(window!=0){layers.Remove(window);DestroyWindow(window);window=0;}
        if(dc!=0){if(previous!=0)SelectObject(dc,previous);if(bitmap!=0)DeleteObject(bitmap);DeleteDC(dc);dc=bitmap=previous=0;}
    }
    private static nint Dispatch(nint hwnd,uint message,nuint wp,nint lp)
    {
        try
        {
            if(layers.TryGetValue(hwnd,out var layer))
            {
                var content=layer.image.Content;var bounds=layer.image.Bounds;
                if(message==0x0084)
                {
                    int x=(short)((long)lp&0xffff),y=(short)((long)lp>>16);
                    return x>=content.X&&x<content.X+content.Width&&y>=content.Y&&y<content.Y+content.Height?1:-1;
                }
                if(message==0x0202)
                {
                    int x=(short)((long)lp&0xffff)+bounds.X,y=(short)((long)lp>>16)+bounds.Y;
                    if(y>=content.Y&&y<content.Y+32*layer.image.Scale)
                    {
                        double right=(content.X+content.Width-x)/layer.image.Scale;
                        if(right>0&&right<=138)layer.command(right<=46?0xf060u:right<=92?0xf030u:0xf020u);
                    }
                    return 0;
                }
            }
        }
        catch { /* Never unwind an exception through the native window procedure. */ }
        return DefWindowProcW(hwnd,message,wp,lp);
    }
    public static void Flush()=>DwmFlush();
    private static void Throw()=>throw new Win32Exception(Marshal.GetLastWin32Error());
    [UnmanagedFunctionPointer(CallingConvention.Winapi)]private delegate nint Procedure(nint window,uint message,nuint wp,nint lp);
    [StructLayout(LayoutKind.Sequential)]private struct Point{internal int X,Y;}
    [StructLayout(LayoutKind.Sequential,Pack=1)]private struct Blend{internal byte Operation,Flags,Alpha,Format;}
    [StructLayout(LayoutKind.Sequential)]private struct BitmapInfo{internal uint Size;internal int Width,Height;internal ushort Planes,Bits;internal uint Compression,Bytes;internal int X,Y;internal uint Used,Important;}
    [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)]private struct WindowClass
    {internal uint Size,Style;internal Procedure Procedure;internal int ClassExtra,WindowExtra;internal nint Instance,Icon,Cursor,Brush;internal string? Menu,Name;internal nint SmallIcon;}
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)]private static extern ushort RegisterClassExW(ref WindowClass cls);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)]private static extern nint CreateWindowExW(uint ex,string cls,string title,uint style,int x,int y,int width,int height,nint parent,nint menu,nint instance,nint parameter);
    [DllImport("user32.dll")]private static extern bool DestroyWindow(nint window);
    [DllImport("user32.dll")]private static extern bool ShowWindow(nint window,int show);
    [DllImport("user32.dll")]private static extern bool SetWindowPos(nint window,nint after,int x,int y,int width,int height,uint flags);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)]private static extern nint DefWindowProcW(nint window,uint message,nuint wp,nint lp);
    [DllImport("user32.dll")]private static extern nint GetWindowLongPtrW(nint window,int index);
    [DllImport("user32.dll")]private static extern nint SetWindowLongPtrW(nint window,int index,nint value);
    [DllImport("user32.dll")]private static extern nint LoadCursorW(nint instance,nint name);
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode)]private static extern nint GetModuleHandleW(string? name);
    [DllImport("gdi32.dll")]private static extern nint CreateCompatibleDC(nint dc);
    [DllImport("gdi32.dll",SetLastError=true)]private static extern nint CreateDIBSection(nint dc,ref BitmapInfo info,uint usage,out nint bits,nint section,uint offset);
    [DllImport("gdi32.dll")]private static extern nint SelectObject(nint dc,nint item);
    [DllImport("gdi32.dll")]private static extern bool DeleteObject(nint item);
    [DllImport("gdi32.dll")]private static extern bool DeleteDC(nint dc);
    [DllImport("user32.dll",SetLastError=true)]private static extern bool UpdateLayeredWindow(nint window,nint screen,ref Point position,ref Point size,nint dc,ref Point source,uint key,ref Blend blend,uint flags);
    [DllImport("dwmapi.dll")]private static extern int DwmFlush();
}

public sealed class PanelHandoffPlayback : IDisposable
{
    public const int DurationMilliseconds=OpenRevo.Frontend.PanelTransitionGeometry.DurationMilliseconds;
    private readonly PanelHandoffLayer full,mini;
    private readonly double travelX,travelY;
    public PanelHandoffPixels LargePixels {get;}
    public PanelHandoffPixels SmallPixels {get;}
    public double Progress {get;private set;}
    public PanelHandoffPlayback(PanelHandoffPixels large,PanelHandoffPixels small,Action<uint> command)
    {
        LargePixels=large;SmallPixels=small;
        full=new(large,command);
        try{mini=new(small,command);}catch{full.Dispose();throw;}
        (travelX,travelY)=OpenRevo.Frontend.PanelTransitionGeometry.Travel(
            new(large.Content.X,large.Content.Y,large.Content.Width,large.Content.Height),
            new(small.Content.X,small.Content.Y,small.Content.Width,small.Content.Height),large.Scale);
    }
    public void Paint(double progress)
    {
        Progress=Math.Clamp(progress,0,1);
        var frame=OpenRevo.Frontend.PanelTransitionGeometry.Frame(progress,travelX,travelY);
        full.Paint(frame.Full.Opacity,frame.Full.OffsetX,frame.Full.OffsetY,frame.Full.AcceptsInput);
        mini.Paint(frame.Mini.Opacity,frame.Mini.OffsetX,frame.Mini.OffsetY,frame.Mini.AcceptsInput);mini.Raise();
    }
    public void Dispose(){full.Dispose();mini.Dispose();}
}
