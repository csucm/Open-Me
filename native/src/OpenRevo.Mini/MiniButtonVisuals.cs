using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private readonly PaintSurface controlSurface=new(),captionSurface=new(),bodySurface=new();
    [StructLayout(LayoutKind.Sequential,Pack=1)]private struct DimBlend{internal byte Operation,Flags,Alpha,Format;}
    private bool TuningHovered()=>buttons.Values.Any(b=>b.Key=="tuning"&&b.Hwnd==hoveredButton);
    private void RefreshTuningHover(nint next,nint previous)
    {
        var tuning=buttons.Values.FirstOrDefault(b=>b.Key=="tuning");
        var parent=buttons.Values.FirstOrDefault(b=>b.Key=="performance"&&b.Value==4);
        if(tuning.Hwnd==0||parent.Hwnd==0)return;
        if(tuning.Hwnd==next||tuning.Hwnd==previous)InvalidateRect(parent.Hwnd,0,false);
        if(parent.Hwnd==next||parent.Hwnd==previous)InvalidateRect(tuning.Hwnd,0,false);
    }
    private static bool QuickKey(string key)=>key is "touchpad" or "win" or "fn" or "camera" or "mic" or "osd" or "boost" or "awake" or "screen";
    private static uint MixColor(uint ink,uint background,double opacity)
    {
        uint result=0;for(int shift=0;shift<24;shift+=8)result|=(uint)Math.Round(((ink>>shift)&255)*opacity+((background>>shift)&255)*(1-opacity))<<shift;return result;
    }
    private uint ButtonBackdrop(string key,bool forDialogBackdrop=false)
    {
        if(key=="tuning")
        {
            var parent=buttons.Values.FirstOrDefault(b=>b.Key=="performance"&&b.Value==4);
            bool enabled=PaintButtonEnabled(parent.Hwnd,"performance",4),hover=!forDialogBackdrop&&heldPaint==null&&enabled&&(hoveredButton==parent.Hwnd||TuningHovered());
            uint fill=hover?HoverColor():Color(Data.Mode==4?"tint":"surface");
            return enabled?fill:MixColor(fill,Color("surface"),.6);
        }
        return Color(QuickKey(key)||key is "settings" or "theme"?"background":"surface");
    }
    private nint BeginDimmedPaint(nint dc,Rect bounds,out int saved)
    {
        // Enabled and disabled controls share the same offscreen paint path.
        return controlSurface.Begin(dc,bounds,out saved);
    }
    private void EndDimmedPaint(nint target,Rect bounds,uint backdrop,bool dim,int saved,bool opaque=false)
    {
        controlSurface.Present(target,bounds,backdrop,dim,saved,opaque);
    }
    private void DisposeButtonBuffer()
    {
        controlSurface.Dispose();captionSurface.Dispose();bodySurface.Dispose();
    }
    private bool PaintButtonEnabled(nint hwnd,string key,int? value) =>
        key=="rgb-color"&&ConfirmedPaintRgb is {Level:>0,Rainbow:true} ||
        (heldPaint!=null&&buttonStates.TryGetValue(hwnd,out var presented)?presented.Enabled:session.VisualAvailable(key,value));
    private void DrawButton(DrawItem item,bool forDialogBackdrop=false)
    {
        if(!buttons.TryGetValue((int)item.ControlId,out var button))return;
        bool enabled=PaintButtonEnabled(item.Window,button.Key,button.Value),dim=!enabled;
        uint backdrop=ButtonBackdrop(button.Key,forDialogBackdrop);nint target=item.Dc;Rect bounds=item.Bounds;
        int clipped=0;
        try
        {
            if(button.Key=="performance"&&button.Value==4)
            {
                var tuning=buttons.Values.FirstOrDefault(b=>b.Key=="tuning");
                var origin=new PixelPoint();
                if(forDialogBackdrop&&tuning.Hwnd!=0&&contentControls.TryGetValue(tuning.Hwnd,out var gearBounds)&&contentControls.TryGetValue(item.Window,out var parentBounds))
                {
                    clipped=SaveDC(target);if(clipped==0)throw new System.ComponentModel.Win32Exception();
                    ExcludeClipRect(target,gearBounds.Left-parentBounds.Left,gearBounds.Top-parentBounds.Top,gearBounds.Right-parentBounds.Left,gearBounds.Bottom-parentBounds.Top);
                }
                else if(!forDialogBackdrop&&tuning.Hwnd!=0&&GetWindowRect(tuning.Hwnd,out var gear)&&ClientToScreen(item.Window,ref origin))
                {
                    // Preserve the later tab-stop's pixels without changing HWND order.
                    clipped=SaveDC(target);if(clipped==0)throw new System.ComponentModel.Win32Exception();
                    ExcludeClipRect(target,gear.Left-origin.X,gear.Top-origin.Y,gear.Right-origin.X,gear.Bottom-origin.Y);
                }
            }
            item.Dc=BeginDimmedPaint(target,bounds,out int saved);
            try{PaintButtonContents(item,enabled,backdrop,forDialogBackdrop);}finally{EndDimmedPaint(target,bounds,backdrop,dim,saved,opaque:button.Key=="theme");}
        }
        finally{if(clipped!=0)RestoreDC(target,clipped);}
    }
    [DllImport("msimg32.dll",EntryPoint="AlphaBlend",SetLastError=true)]private static extern bool BlendControl(nint target,int x,int y,int width,int height,nint source,int sx,int sy,int sw,int sh,DimBlend blend);
    [DllImport("gdi32.dll")]private static extern int ExcludeClipRect(nint dc,int left,int top,int right,int bottom);
}
