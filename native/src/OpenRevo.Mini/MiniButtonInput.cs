using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private nint hoveredButton;

    private void SetHoveredButton(nint next, bool previousDestroyed = false)
    {
        nint previous = hoveredButton;
        hoveredButton = next;
        if (previous != 0 && !previousDestroyed) InvalidateRect(previous, 0, false);
        if (next != 0) InvalidateRect(next, 0, false);
        if (!previousDestroyed) RefreshTuningHover(next, previous);
    }

    [StructLayout(LayoutKind.Sequential)]private struct MouseTracking
    {internal uint Size,Flags;internal nint Window;internal uint HoverTime;}
    private void AttachButtonInput(nint child)
    {
        if(!SetWindowSubclass(child,(nint)(delegate* unmanaged[Stdcall]<nint,uint,nuint,nint,nuint,nuint,nint>)&ButtonInput,0x5258,0))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
    }
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]
    private static nint ButtonInput(nint child,uint message,nuint wp,nint lp,nuint id,nuint data)
    {
        if(message==0x0014)return 1; // Owner-drawn buttons fill their complete bounds.
        try
        {
            if(current is{} owner)
            {
                owner.UpdateFocusCues(message,wp);
                if(owner.DismissLightingMenu(child,message))return 0;
                if(message==0x0084&&owner.buttons.Values.Any(b=>b.Hwnd==child&&b.Key=="performance"&&b.Value==4))
                {
                    var tuning=owner.buttons.Values.FirstOrDefault(b=>b.Key=="tuning");
                    if(tuning.Hwnd!=0&&GetWindowRect(tuning.Hwnd,out var gear))
                    {
                        int x=(short)(long)lp,y=(short)((long)lp>>16);
                        if(x>=gear.Left&&x<gear.Right&&y>=gear.Top&&y<gear.Bottom)return -1;
                    }
                }
                if(message==0x0007)owner.RevealFocusedControl(child);
                if(message==0x0200&&owner.hoveredButton!=child)
                {
                    var tracking=new MouseTracking{Size=(uint)sizeof(MouseTracking),Flags=2,Window=child};TrackMouseEvent(ref tracking);
                    owner.SetHoveredButton(child);
                }
                else if(message is 0x02a3 or 0x0082&&owner.hoveredButton==child)
                    owner.SetHoveredButton(0, previousDestroyed: message == 0x0082);
            }
        }
        catch(Exception error){MiniSession.RecordFailure("mini.button.input",error);}
        return DefSubclassProc(child,message,wp,lp);
    }
    [DllImport("user32.dll")]private static extern bool TrackMouseEvent(ref MouseTracking tracking);
}
