#if VISUAL_BOUNDARY_CANDIDATE
using System.Runtime.InteropServices;
using OpenRevo.ResidentProtocol;
using WireRect=OpenRevo.ResidentProtocol.Rect;

namespace OpenRevo.Frontend;

public readonly record struct OwnWindowState(WireRect Outer, WireRect Content, uint Dpi,
    bool Zoom, bool Iconic, bool Visible, long Style, long ExtendedStyle);

// Own HWND only. The stable baseline never follows animation frames. Delayed
// callbacks read current state and must match this generation's actual apply.
public sealed class OwnWindowGeometry : IDisposable
{
    private readonly nint hwnd;
    private readonly uint thread;
    private const long Layered = 0x80000L, Transparent = 0x20L;
    private readonly long presentationStyle;
    private readonly WindowSubclass callback;
    private readonly nuint subclassId;
    private static long nextSubclass;
    public event Action? MotionPreferenceChanged;
    private OwnWindowState stable, expected;
    private long generation, sequence;
    private int lastAlpha = -1;
    private bool expectedValid, destroyed, disposed, preparingSurface;
    public OwnWindowGeometry(nint hwnd)
    {
        this.hwnd=hwnd; thread=GetCurrentThreadId();
        Check(); stable=expected=Read(); presentationStyle=(stable.ExtendedStyle|Layered)&~Transparent;
        callback=WindowMessage;subclassId=(nuint)Interlocked.Increment(ref nextSubclass);
        if(!SetWindowSubclass(hwnd,callback,subclassId,0))throw new IOException("Own window OS notification hook failed.");
        // This adapter owns presentation for the lifetime of this HWND. The
        // DWM attribute is set-only and disappears when the window is destroyed.
        const uint transitionsForceDisabled=3;
        int disabled=1;
        SystemTransitionsDisabled=DwmSetWindowAttribute(hwnd,transitionsForceDisabled,ref disabled,sizeof(int))==0;
    }
    public bool SystemTransitionsDisabled { get; }
    private nint WindowMessage(nint h,uint message,nuint wp,nint lp,nuint id,nuint data)
    {
        if(h==hwnd&&message==0x0082) // WM_NCDESTROY: detach while this HWND still owns the hook.
        {
            destroyed=true; expectedValid=false;
            RemoveWindowSubclass(h,callback,subclassId);
            return DefSubclassProc(h,message,wp,lp);
        }
        nint result=DefSubclassProc(h,message,wp,lp);
        // A real own-HWND WM_SETTINGCHANGE, never an OS polling loop.
        if(!disposed&&!destroyed&&message==0x001A)MotionPreferenceChanged?.Invoke();
        return result;
    }
    public static bool MatchesAppliedState(OwnWindowState actual,OwnWindowState expected,
        long renderGeneration,long applySequence,bool expectedValid) =>
        expectedValid&&renderGeneration>0&&applySequence>0&&actual==expected;
    public nint Window => hwnd;
    public uint ThreadId => thread;
    public bool Hidden => !Read().Visible;
    public bool HasTransparentPreparation => preparingSurface;
    public bool IsCorrelatedOwnCallback
    {
        get { Check(); return MatchesAppliedState(Read(),expected,generation,sequence,expectedValid); }
    }
    public string DescribeMismatch()
    {
        Check();
        if(!expectedValid||generation<=0||sequence<=0)return $"invalid(valid={expectedValid},gen={generation},seq={sequence})";
        var a=Read();
        if(a==expected)return "match";
        var diffs=new List<string>(4);
        if(a.Outer!=expected.Outer)diffs.Add($"outer({a.Outer.X},{a.Outer.Y},{a.Outer.Width}x{a.Outer.Height}!={expected.Outer.X},{expected.Outer.Y},{expected.Outer.Width}x{expected.Outer.Height})");
        if(a.Content!=expected.Content)diffs.Add($"content({a.Content.X},{a.Content.Y},{a.Content.Width}x{a.Content.Height}!={expected.Content.X},{expected.Content.Y},{expected.Content.Width}x{expected.Content.Height})");
        if(a.Dpi!=expected.Dpi)diffs.Add($"dpi({a.Dpi}!={expected.Dpi})");
        if(a.Zoom!=expected.Zoom)diffs.Add($"zoom({a.Zoom}!={expected.Zoom})");
        if(a.Iconic!=expected.Iconic)diffs.Add($"iconic({a.Iconic}!={expected.Iconic})");
        if(a.Visible!=expected.Visible)diffs.Add($"vis({a.Visible}!={expected.Visible})");
        if(a.Style!=expected.Style)diffs.Add($"style(0x{a.Style:X}!=0x{expected.Style:X})");
        if(a.ExtendedStyle!=expected.ExtendedStyle)diffs.Add($"ex(0x{a.ExtendedStyle:X}!=0x{expected.ExtendedStyle:X})");
        return string.Join(';',diffs);
    }
    public OwnWindowState Stable => stable;
    public OwnWindowState Read()
    {
        Check();
        if(!GetWindowRect(hwnd,out var outer)||!GetClientRect(hwnd,out var client))
            throw new IOException("Own window geometry unavailable.");
        var origin=new Point();
        if(!ClientToScreen(hwnd,ref origin)) throw new IOException("Own client origin unavailable.");
        return new(new(outer.Left,outer.Top,outer.Right-outer.Left,outer.Bottom-outer.Top),
            new(origin.X,origin.Y,client.Right-client.Left,client.Bottom-client.Top),
            GetDpiForWindow(hwnd),IsZoomed(hwnd),IsIconic(hwnd),IsWindowVisible(hwnd),
            GetWindowLongPtrW(hwnd,-16).ToInt64(),GetWindowLongPtrW(hwnd,-20).ToInt64());
    }
    public Geometry Report(long seq)
    {
        var value=Read();
        return new(seq,value.Outer,value.Content,value.Dpi,value.Zoom,value.Iconic,value.Visible);
    }
    public void CaptureResting()
    { stable=Read(); expectedValid=false; }
    public void Apply(PanelTransitionWindowFrame frame,long renderGeneration,long applySequence)
    {
        Check();
        generation=renderGeneration; sequence=applySequence;
        int x=stable.Zoom?stable.Outer.X:stable.Outer.X+(int)Math.Round(frame.OffsetX);
        int y=stable.Zoom?stable.Outer.Y:stable.Outer.Y+(int)Math.Round(frame.OffsetY);
        bool wasPreparing=preparingSurface;
        byte alpha=(byte)Math.Round(Math.Clamp(frame.Opacity,0,1)*255);
        bool visible=alpha!=0||wasPreparing;
        if(alpha!=0)preparingSurface=false;
        long ex=frame.AcceptsInput?presentationStyle:presentationStyle|Transparent;
        // Stage each expected mutation before its native call. Synchronous
        // intermediate style/position callbacks are part of this exact apply,
        // not a blanket reentry suppression.
        var beforeStyle=Read();
        bool styleChanged=beforeStyle.ExtendedStyle!=ex;
        expected=beforeStyle with {ExtendedStyle=ex};
        expectedValid=true;
        if(styleChanged)SetPresentationStyle(beforeStyle.ExtendedStyle,ex);
        var beforePosition=Read();
        expected=beforePosition with {
            Outer=new(x,y,beforePosition.Outer.Width,beforePosition.Outer.Height),
            Content=new(beforePosition.Content.X+x-beforePosition.Outer.X,
                beforePosition.Content.Y+y-beforePosition.Outer.Y,
                beforePosition.Content.Width,beforePosition.Content.Height)};
        if(beforePosition.Outer.X!=x||beforePosition.Outer.Y!=y)
        {
            if(!SetWindowPos(hwnd,0,x,y,0,0,0x15))throw new IOException("Own position apply failed.");
        }
        ApplyOpacity(alpha);
        var beforeShow=Read();
        expected=beforeShow with {Visible=visible,
            Style=visible?beforeShow.Style|0x10000000L:beforeShow.Style&~0x10000000L};
        if(beforeShow.Visible!=visible)ShowWindow(hwnd,visible?4:0);
        if(alpha!=0&&(wasPreparing||!beforeShow.Visible))
            RaiseWithoutActivation();
        var actual=Read();
        if(actual!=expected)throw new IOException("Own frame apply/readback mismatch.");
    }
    private void SetPresentationStyle(long actual,long desired)
    {
        if((actual&Layered)==0)lastAlpha=-1;
        SetWindowLongPtrW(hwnd,-20,(nint)desired);
    }
    private void ApplyOpacity(byte alpha)
    {
        if(lastAlpha==alpha)return;
        if(!SetLayeredWindowAttributes(hwnd,0,alpha,2))
            throw new IOException("Own opacity apply failed.");
        lastAlpha=alpha;
    }
    public void PrepareContentSurface()
    {
        if(preparingSurface&&Read().Visible)return;
        preparingSurface=true;
        Apply(new(0,0,0,false),Math.Max(1,generation+1),Math.Max(1,sequence+1));
    }
    public void Settle(bool visible)
    {
        Check();
        // An in-place refresh of an already settled window owns no movement,
        // visibility or z-order change. In particular do not re-show a live HWND.
        var current=Read();
        bool reveal=visible&&(preparingSurface||!current.Visible);
        preparingSurface=false;
        int restingAlpha=visible?255:0;
        if(current==stable&&current.Visible==visible&&current.ExtendedStyle==presentationStyle&&lastAlpha==restingAlpha)return;
        // Keep the same layered redirection surface across the idle-to-motion seam.
        // Only the temporary input style and offset are settled here.
        generation=Math.Max(1,generation+1); sequence++;
        if(!visible&&current.Visible)
        {
            // Keep alpha and the temporary style until the outgoing window is hidden.
            expected=current with {Visible=false,Style=current.Style&~0x10000000L};
            expectedValid=true;
            ShowWindow(hwnd,0);
        }
        var beforeStyle=Read();
        expected=beforeStyle with {ExtendedStyle=presentationStyle};
        expectedValid=true;
        if(beforeStyle.ExtendedStyle!=presentationStyle)
            SetPresentationStyle(beforeStyle.ExtendedStyle,presentationStyle);
        var beforePosition=Read();
        expected=beforePosition with {
            Outer=new(stable.Outer.X,stable.Outer.Y,beforePosition.Outer.Width,beforePosition.Outer.Height),
            Content=new(beforePosition.Content.X+stable.Outer.X-beforePosition.Outer.X,
                beforePosition.Content.Y+stable.Outer.Y-beforePosition.Outer.Y,
                beforePosition.Content.Width,beforePosition.Content.Height)};
        if(beforePosition.Outer.X!=stable.Outer.X||beforePosition.Outer.Y!=stable.Outer.Y)
        {
            if(!SetWindowPos(hwnd,0,stable.Outer.X,stable.Outer.Y,0,0,0x15))
                throw new IOException("Own resting position apply failed.");
        }
        ApplyOpacity((byte)restingAlpha);
        var beforeShow=Read();
        expected=beforeShow with {Visible=visible,
            Style=visible?beforeShow.Style|0x10000000L:beforeShow.Style&~0x10000000L};
        if(beforeShow.Visible!=visible)ShowWindow(hwnd,visible?8:0);
        if(reveal)RaiseWithoutActivation();
        expected=Read(); stable=expected;
    }
    private bool RaiseWithoutActivation() => SetWindowPos(hwnd,0,0,0,0,0,0x13);
    public bool IsOwnForeground
    {
        get { Check(); return GetForegroundWindow()==hwnd; }
    }
    public bool TryActivateOwnWindow()
    {
        Check();
        if(IsOwnForeground)return true;
        SetForegroundWindow(hwnd);
        return IsOwnForeground;
    }
    public static void AllowCoreForeground(nint hwnd,int coreProcessId)
    {
        if(coreProcessId<=0||hwnd==0||GetWindowThreadProcessId(hwnd,out uint pid)==0||pid!=(uint)Environment.ProcessId)return;
        nint foreground=GetForegroundWindow();
        if(foreground!=0&&GetAncestor(foreground,3)==hwnd)AllowSetForegroundWindow((uint)coreProcessId);
    }
    public void InvalidateExpected() { expectedValid=false; }
    public static bool SystemMotionEnabled()
    { return !SystemParametersInfoW(0x1042,0,out int enabled,0)||enabled!=0; }
    private void Check()
    {
        if(disposed||destroyed||GetCurrentThreadId()!=thread||!IsWindow(hwnd)||
            GetAncestor(hwnd,2)!=hwnd||GetWindowThreadProcessId(hwnd,out uint pid)==0||pid!=(uint)Environment.ProcessId)
            throw new IOException("Own HWND/thread identity lost.");
    }
    public void Dispose()
    {
        if(disposed)return;
        if(GetCurrentThreadId()!=thread)throw new IOException("Own HWND/thread identity lost.");
        // Destruction already detached the native hook. Never restore geometry
        // on a dead (or subsequently recycled) HWND during managed teardown.
        if(destroyed){disposed=true;return;}
        Check();
        try { Settle(false); }
        finally
        {
            expectedValid=false;
            if(!destroyed)RemoveWindowSubclass(hwnd,callback,subclassId);
            disposed=true;
        }
    }
    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    private delegate nint WindowSubclass(nint hwnd,uint message,nuint wp,nint lp,nuint id,nuint data);
    [DllImport("comctl32.dll")]private static extern bool SetWindowSubclass(nint h,WindowSubclass proc,nuint id,nuint data);
    [DllImport("comctl32.dll")]private static extern bool RemoveWindowSubclass(nint h,WindowSubclass proc,nuint id);
    [DllImport("comctl32.dll")]private static extern nint DefSubclassProc(nint h,uint message,nuint wp,nint lp);
    [StructLayout(LayoutKind.Sequential)]private struct Bounds {public int Left,Top,Right,Bottom;}
    [StructLayout(LayoutKind.Sequential)]private struct Point {public int X,Y;}
    [DllImport("kernel32.dll")]private static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")]private static extern bool IsWindow(nint h);
    [DllImport("user32.dll")]private static extern nint GetAncestor(nint h,uint flags);
    [DllImport("user32.dll")]private static extern uint GetWindowThreadProcessId(nint h,out uint pid);
    [DllImport("user32.dll")]private static extern bool GetWindowRect(nint h,out Bounds r);
    [DllImport("user32.dll")]private static extern bool GetClientRect(nint h,out Bounds r);
    [DllImport("user32.dll")]private static extern bool ClientToScreen(nint h,ref Point p);
    [DllImport("user32.dll")]private static extern uint GetDpiForWindow(nint h);
    [DllImport("user32.dll")]private static extern bool IsZoomed(nint h);
    [DllImport("user32.dll")]private static extern bool IsIconic(nint h);
    [DllImport("user32.dll")]private static extern bool IsWindowVisible(nint h);
    [DllImport("user32.dll")]private static extern nint GetWindowLongPtrW(nint h,int i);
    [DllImport("user32.dll")]private static extern nint SetWindowLongPtrW(nint h,int i,nint value);
    [DllImport("user32.dll")]private static extern bool SetWindowPos(nint h,nint after,int x,int y,int w,int height,uint flags);
    [DllImport("user32.dll")]private static extern bool SetLayeredWindowAttributes(nint h,uint key,byte alpha,uint flags);
    [DllImport("user32.dll")]private static extern bool ShowWindow(nint h,int command);
    [DllImport("user32.dll")]private static extern bool SetForegroundWindow(nint h);
    [DllImport("user32.dll")]private static extern nint GetForegroundWindow();
    [DllImport("user32.dll")]private static extern bool AllowSetForegroundWindow(uint processId);
    [DllImport("user32.dll")]private static extern bool SystemParametersInfoW(uint action,uint param,out int value,uint flags);
    [DllImport("dwmapi.dll")]private static extern int DwmSetWindowAttribute(nint h,uint attribute,ref int value,int size);
}
#endif

