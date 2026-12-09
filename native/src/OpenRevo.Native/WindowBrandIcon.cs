using System.Runtime.InteropServices;

namespace OpenRevo.Native;

// Explicit HWND icons avoid reliance on the WinUI class icon. Own only loaded handles.
internal sealed class WindowBrandIcon : IDisposable
{
    internal const string ApplicationId = "OpenRevo.Native.ControlPanel";
    private readonly nint window;
    private readonly string path;
    private nint small, large;
    private uint loadedDpi;
    private bool disposed;
    internal WindowBrandIcon(nint window, string path)
    {
        this.window = window;
        this.path = path;
        Apply();
    }
    internal static void SetProcessIdentity() => SetCurrentProcessExplicitAppUserModelID(ApplicationId);
    internal void Apply()
    {
        if(disposed||!IsWindow(window))return;
        uint dpi=GetDpiForWindow(window);
        if(dpi==0)dpi=96;
        if(loadedDpi!=dpi)
        {
            int smallSize=Math.Max(16,(int)Math.Round(16*dpi/96d));
            int largeSize=Math.Max(32,(int)Math.Round(32*dpi/96d));
            nint nextSmall=LoadImage(0,path,1,smallSize,smallSize,0x10);
            int smallError=nextSmall==0?Marshal.GetLastWin32Error():0;
            nint nextLarge=LoadImage(0,path,1,largeSize,largeSize,0x10);
            int largeError=nextLarge==0?Marshal.GetLastWin32Error():0;
            if(nextSmall==0||nextLarge==0)
            {
                if(nextSmall!=0)DestroyIcon(nextSmall);
                if(nextLarge!=0)DestroyIcon(nextLarge);
                
#if RESIDENT_PANEL_HOST
OpenRevo.Native.ResidentSupport.DiagnosticLog
#else
OpenRevo.Core.DiagnosticLog
#endif
.Failure("window.brand.icon.load",new System.ComponentModel.Win32Exception(
                    nextSmall==0?smallError:largeError,$"Cannot load window brand icons ({smallSize}/{largeSize}px; small error {smallError}, large error {largeError}); retaining previous icons."),throttle:true);
                return;
            }
            nint oldSmall=small,oldLarge=large;
            small=nextSmall;large=nextLarge;loadedDpi=dpi;
            SendMessage(window,0x80,0,small);SendMessage(window,0x80,1,large);
            if(oldSmall!=0)DestroyIcon(oldSmall);
            if(oldLarge!=0)DestroyIcon(oldLarge);
        }
        if(SendMessage(window,0x7F,0,0)!=small)SendMessage(window,0x80,0,small);
        if(SendMessage(window,0x7F,1,0)!=large)SendMessage(window,0x80,1,large);
    }
    public void Dispose()
    {
        if(disposed)return;
        disposed=true;
        if(IsWindow(window)){
            if(SendMessage(window,0x7F,0,0)==small)SendMessage(window,0x80,0,0);
            if(SendMessage(window,0x7F,1,0)==large)SendMessage(window,0x80,1,0);
        }
        if(small!=0)DestroyIcon(small);
        if(large!=0)DestroyIcon(large);
        small=large=0;
    }
    [DllImport("shell32.dll",CharSet=CharSet.Unicode)]private static extern int SetCurrentProcessExplicitAppUserModelID(string id);
    [DllImport("user32.dll")]private static extern uint GetDpiForWindow(nint window);
    [DllImport("user32.dll")]private static extern bool IsWindow(nint window);
    [DllImport("user32.dll")]private static extern nint SendMessage(nint window,uint msg,nuint wp,nint lp);
    [DllImport("user32.dll",EntryPoint="LoadImageW",CharSet=CharSet.Unicode,SetLastError=true)]private static extern nint LoadImage(nint instance,string path,uint type,int cx,int cy,uint flags);
    [DllImport("user32.dll")]private static extern bool DestroyIcon(nint icon);
}

