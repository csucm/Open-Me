using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private nint viewport;
    private readonly Dictionary<nint,Rect> contentControls=[];
    private int scrollX,scrollY;
    private bool placed;
    private (int X, int Y)? defaultPosition;
    private int FrameBorder=>GetSystemMetricsForDpi(32,GetDpiForWindow(window))+GetSystemMetricsForDpi(92,GetDpiForWindow(window));
    private double LayoutWidth=>400-2*FrameBorder/scale;
    private int InnerWidth=>(int)Math.Round(LayoutWidth-40);
    [StructLayout(LayoutKind.Sequential)]private struct ScrollInfo
    {internal uint Size,Mask;internal int Minimum,Maximum;internal uint Page;internal int Position,Track;}
    [StructLayout(LayoutKind.Sequential)]private struct Margins {internal int Left,Right,Top,Bottom;}
    private void CreateViewport(WindowClass wc)
    {
        viewport=CreateWindowExW(0x10000,wc.Name,"Mini 控制区域",0x56000000,0,32,400,400,window,0,wc.Instance,0);
        if(viewport==0)throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        ExtendCaptionFrame();
        SetWindowPos(window, 0, 0, 0, 0, 0, 0x37); // Recalculate the extended client frame.
    }
    private void ExtendCaptionFrame()
    {
        var margins = new Margins { Top = (int)Math.Round(32 * GetDpiForWindow(window) / 96d) };
        DwmExtendFrameIntoClientArea(window, ref margins);
    }
    private int ThemeButtonLeft(int clientWidth)
    {
        // DWM reports the three system buttons in window-relative coordinates.
        if (DwmGetWindowAttribute(window, 5, out Rect buttons, sizeof(Rect)) == 0 &&
            buttons.Right > buttons.Left && buttons.Bottom > buttons.Top)
            return Math.Max(0, buttons.Left - FrameBorder - Px(40));
        return Math.Max(0, clientWidth - Px(40) - Math.Max(Px(138),
            3 * GetSystemMetricsForDpi(30, GetDpiForWindow(window))));
    }
    private void PositionThemeButton()
    {
        var theme = buttons.Values.FirstOrDefault(button => button.Key == "theme");
        if (theme.Hwnd != 0 && GetClientRect(window, out var client))
            SetWindowPos(theme.Hwnd, 0, ThemeButtonLeft(client.Right), 0, 0, 0, 0x15);
    }
    private void FitViewport()
    {
        var monitor=new MonitorInfo{Size=(uint)Marshal.SizeOf<MonitorInfo>()};
        GetMonitorInfoW(MonitorFromWindow(window,2),ref monitor);
        int width=Math.Min(Px(400),Math.Max(1,monitor.Work.Right-monitor.Work.Left-40));
        int height=Math.Min((int)Math.Ceiling(contentHeight*scale)+FrameBorder,Math.Max(Px(96),monitor.Work.Bottom-monitor.Work.Top-40));
        GetWindowRect(window,out var old);
        // The first layout can precede device and lighting data. Keep the
        // default corner through content reflow while this window is still there.
        bool anchor = !placed || defaultPosition == (old.Left, old.Top);
        TryGetFrameInsets(old, out var frame);
        int minX = monitor.Work.Left - frame.Left;
        int minY = monitor.Work.Top - frame.Top;
        int maxX = Math.Max(minX, monitor.Work.Right - width + frame.Right);
        int maxY = Math.Max(minY, monitor.Work.Bottom - height + frame.Bottom);
        int x = Math.Clamp(anchor ? maxX - Px(2) : old.Left, minX, maxX);
        int y = Math.Clamp(anchor ? maxY - Px(2) : old.Top, minY, maxY);
        if (!placed || old.Left != x || old.Top != y || old.Right - old.Left != width || old.Bottom - old.Top != height)
            SetWindowPos(window, 0, x, y, width, height, 0x34);
        if (anchor && GetWindowRect(window, out var outer))
        {
            // DWM may first report the drawn frame after the initial resize.
            if (TryGetFrameInsets(outer, out frame))
            {
                x = Math.Max(monitor.Work.Left - frame.Left, monitor.Work.Right - (outer.Right - outer.Left) + frame.Right - Px(2));
                y = Math.Max(monitor.Work.Top - frame.Top, monitor.Work.Bottom - (outer.Bottom - outer.Top) + frame.Bottom - Px(2));
                if (outer.Left != x || outer.Top != y) SetWindowPos(window, 0, x, y, 0, 0, 0x35);
            }
            defaultPosition = GetWindowRect(window, out var resting) ? (resting.Left, resting.Top) : null;
        }
        else defaultPosition = null;
        placed=true;
        GetClientRect(window,out var client);
        SetWindowPos(viewport,0,0,Px(32),client.Right,Math.Max(1,client.Bottom-Px(32)),0x14);
        // Native scrollbars expose range/page and keyboard navigation to UIA.
        SetScrollRange(0,Px(LayoutWidth));SetScrollRange(1,Px(contentHeight-32));
        GetClientRect(viewport,out var body);
        SetScrollRange(0,Px(LayoutWidth));SetScrollRange(1,Px(contentHeight-32));
        scrollX=Math.Clamp(scrollX,0,Math.Max(0,Px(LayoutWidth)-body.Right));
        scrollY=Math.Clamp(scrollY,0,Math.Max(0,Px(contentHeight-32)-body.Bottom));
        PositionViewportControls();
        PositionThemeButton();
        dialogSurface?.Reflow();
    }

    private bool TryGetFrameInsets(Rect outer, out Rect insets)
    {
        insets = default;
        if (DwmGetWindowAttribute(window, 9, out Rect drawn, sizeof(Rect)) != 0 ||
            drawn.Left < outer.Left || drawn.Top < outer.Top || drawn.Right > outer.Right || drawn.Bottom > outer.Bottom ||
            drawn.Right <= drawn.Left || drawn.Bottom <= drawn.Top)
            return false;
        insets = new(drawn.Left - outer.Left, drawn.Top - outer.Top, outer.Right - drawn.Right, outer.Bottom - drawn.Bottom);
        return true;
    }
    private void SetScrollRange(int bar,int extent)
    {
        GetClientRect(viewport,out var bounds);
        var info=new ScrollInfo{Size=(uint)Marshal.SizeOf<ScrollInfo>(),Mask=7,Maximum=extent-1,
            Page=(uint)Math.Max(1,bar==0?bounds.Right:bounds.Bottom),Position=bar==0?scrollX:scrollY};
        SetScrollInfo(viewport,bar,ref info,true);
    }
    private void PositionViewportControls()
    {
        foreach(var (child,rect) in contentControls)
            SetWindowPos(child,0,rect.Left-scrollX,rect.Top-scrollY,0,0,0x15);
        SetScrollRange(0,Px(LayoutWidth));SetScrollRange(1,Px(contentHeight-32));
        InvalidateRect(viewport,0,false);
        RefreshTooltips();
    }
    private void ScrollViewport(bool horizontal,int command,int wheel=0)
    {
        GetClientRect(viewport,out var bounds);
        int page=horizontal?bounds.Right:bounds.Bottom,old=horizontal?scrollX:scrollY;
        var info=new ScrollInfo{Size=(uint)Marshal.SizeOf<ScrollInfo>(),Mask=0x10};
        GetScrollInfo(viewport,horizontal?0:1,ref info);
        int next=wheel!=0?old-wheel:command switch
        {0=>old-Px(24),1=>old+Px(24),2=>old-page,3=>old+page,4 or 5=>info.Track,6=>0,7=>int.MaxValue,_=>old};
        next=Math.Clamp(next,0,Math.Max(0,Px(horizontal?LayoutWidth:contentHeight-32)-page));
        if(next==old)return;
        if(horizontal)scrollX=next;else scrollY=next;
        PositionViewportControls();
    }
    private void RevealFocusedControl(nint child)
    {
        if(!contentControls.TryGetValue(child,out var bounds))return;
        // Updating native scroll ranges can introduce a scrollbar and reduce
        // the client extent. Re-evaluate once after that geometry settles.
        for(int pass=0;pass<2;pass++)
        {
        int oldX=scrollX,oldY=scrollY;
        GetClientRect(viewport,out var body);
        if(bounds.Top<scrollY)scrollY=bounds.Top;
        else if(bounds.Bottom>scrollY+body.Bottom)scrollY=bounds.Bottom-body.Bottom;
        if(bounds.Left<scrollX)scrollX=bounds.Left;
        else if(bounds.Right>scrollX+body.Right)scrollX=bounds.Right-body.Right;
        if(scrollX==oldX&&scrollY==oldY)return;
        PositionViewportControls();
        }
    }
    private void PaintCaption(nint dc,bool clearSystemButtons=false)
    {
        GetClientRect(window,out var bounds);bounds.Bottom=Math.Min(bounds.Bottom,Px(32));
        // The system owns the button strip. Paint our brand/theme area only;
        // DWM continues to draw and hit-test minimize/maximize/close itself.
        int clientRight=bounds.Right;
        bounds.Right=Math.Min(bounds.Right,ThemeButtonLeft(bounds.Right)+Px(40));
        // DWM bounds can settle after the fallback layout. Remove stale opaque
        // pixels from the live native strip, but preserve offscreen dialog backdrops.
        if(clearSystemButtons)captionSurface.Clear(dc,new(bounds.Right,0,clientRight,bounds.Bottom));
        nint target=dc;dc=captionSurface.Begin(target,bounds,out int saved);
        try
        {
        Fill(dc,bounds,Color("background"));
        SetBkMode(dc,1);SetTextColor(dc,Color("text"));
        // Fixed ASCII branding keeps r2's Segoe-only baseline.
        DrawTextRuns(dc,"Open-Revo",new(Px(38),Px(4),Px(132),Px(28)),captionFont,captionFont);
        nint previous=SelectObject(dc,captionFont);var measured=new Rect();DrawTextW(dc,"Open-Revo",-1,ref measured,0x400|0x20);
        SelectObject(dc,badgeFont);SetTextColor(dc,Color("muted"));SetBkMode(dc,1);
        var badge=new Rect(Px(38)+measured.Right+Px(4),Px(3),Px(38)+measured.Right+Px(44),Px(35));DrawTextW(dc,"MINI",-1,ref badge,0x824);SelectObject(dc,previous);
        PictureFile(dc,Path.Combine(AppContext.BaseDirectory,"Assets","Branding","OpenRevo.png"),12,8,16);
        }
        finally{captionSurface.Present(target,bounds,0,false,saved,opaque:true);}
    }
    private bool HandleWindowChrome(nint hwnd,uint message,nuint wp,nint lp,out nint result)
    {
        result=0;
        if(hwnd==window)
        {
            if(message==0x0083&&wp!=0)
            {
                // Keep the original WinUI Mini's side/bottom frame; only its
                // caption is client-rendered. Removing all NC insets made the
                // visible window and each card wider than the original.
                var rect=Marshal.PtrToStructure<Rect>(lp);int border=FrameBorder;
                rect.Left+=border;rect.Right-=border;rect.Bottom-=border;
                Marshal.StructureToPtr(rect,lp,false);return true;
            }
            if(message==0x0084)
            {
                if (dialogSurface != null) { result = 1; return true; }
                if (DwmDefWindowProc(hwnd, message, wp, lp, out result)) return true;
                GetWindowRect(window, out var rect);
                int x = (short)(long)lp - rect.Left - FrameBorder;
                int y = (short)((long)lp >> 16) - rect.Top;
                GetClientRect(window, out var client);
                if (y >= 0 && y < Px(32) && x >= 0 && x < client.Right)
                {
                    result = x < ThemeButtonLeft(client.Right) ? 2 : 1; // HTCAPTION or HTCLIENT.
                    return true;
                }
            }
            if (message == 0x0112 && (wp & 0xfff0) is 0xf030 or 0xf020)
            {
                if ((wp & 0xfff0) == 0xf020) PostMessageW(window, 0x0010, 0, 0);
                else if (!closePending && dialogSurface == null && session.Available("expand", null))
                    _ = session.InvokeAsync("expand");
                return true;
            }
            if (message is >= 0x00a0 and <= 0x00ad or 0x02a2)
                if (DwmDefWindowProc(hwnd, message, wp, lp, out result)) return true;
            if (message == 0x0018 && wp != 0) PositionThemeButton();
            if (message is 0x0214 or 0x0216) defaultPosition = null; // WM_SIZING / WM_MOVING
            if(message==0x007e&&font!=0){FitViewport();return true;}
        }
        if(message==0x0115){ScrollViewport(false,(int)(wp&0xffff));return true;}
        if(message==0x0114&&lp==0){ScrollViewport(true,(int)(wp&0xffff));return true;}
        if(message==0x020a){ScrollViewport(false,0,(short)(wp>>16)*Px(48)/120);return true;}
        if(message==0x020e){ScrollViewport(true,0,-(short)(wp>>16)*Px(48)/120);return true;}
        if(hwnd==viewport&&message==0x0002)return true;
        return false;
    }
    private nint brandIcon;
    [DllImport("user32.dll")]private static extern int GetSystemMetricsForDpi(int index,uint dpi);
    [DllImport("dwmapi.dll")]private static extern int DwmGetWindowAttribute(nint window,uint attribute,out Rect value,int size);
    [DllImport("user32.dll")]private static extern bool UpdateWindow(nint window);
    [DllImport("user32.dll")]private static extern int SetScrollInfo(nint window,int bar,ref ScrollInfo info,bool redraw);
    [DllImport("user32.dll")]private static extern bool GetScrollInfo(nint window,int bar,ref ScrollInfo info);
    [DllImport("gdi32.dll")]private static extern int SaveDC(nint dc);
    [DllImport("gdi32.dll")]private static extern bool RestoreDC(nint dc,int saved);
    [DllImport("gdi32.dll")]private static extern bool SetViewportOrgEx(nint dc,int x,int y,nint previous);
    [DllImport("dwmapi.dll")] private static extern bool DwmDefWindowProc(nint hwnd, uint message, nuint wp, nint lp, out nint result);
    [DllImport("dwmapi.dll")]private static extern int DwmExtendFrameIntoClientArea(nint window,ref Margins margins);
    [DllImport("user32.dll")]private static extern bool DrawIconEx(nint dc,int x,int y,nint icon,int width,int height,uint step,nint brush,uint flags);
}

