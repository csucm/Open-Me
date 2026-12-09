using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private readonly Dictionary<nint,MiniRangeProvider> ranges=[];
    private void AttachRange(nint hwnd,SliderControl control)
    {
        ranges.Add(hwnd,new(control.Name,control.Minimum,control.Maximum,hwnd,window));
        if(!SetWindowSubclass(hwnd,(nint)(delegate* unmanaged[Stdcall]<nint,uint,nuint,nint,nuint,nuint,nint>)&RangeMessage,0x5256,0))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
    }
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]
    private static nint RangeMessage(nint hwnd,uint message,nuint wp,nint lp,nuint id,nuint data)
    {
        try
        {
            if(current is {} owner&&owner.ranges.TryGetValue(hwnd,out var range))
            {
                // Trackbar retains native value, keyboard and accessibility. The same
                // Mini renderer owns both the onscreen control and backdrop capture.
                if(message==0x0014)return 1;
                if(message==0x000f)
                {
                    nint dc=BeginPaint(hwnd,out var paint);
                    try{owner.PaintSliderToDc(hwnd,dc);}
                    finally{EndPaint(hwnd,ref paint);}
                    return 0;
                }
                if(message==0x0318){owner.PaintSliderToDc(hwnd,(nint)wp);return 0;}
                owner.UpdateFocusCues(message,wp);
                if(owner.DismissLightingMenu(hwnd,message))return 0;
                if(message==0x0007)owner.RevealFocusedControl(hwnd);
                if(owner.HandleSliderPointer(hwnd,message,lp))return 0;
                if(message is 0x0201 or 0x0203 or 0x020a or 0x0100 or 0x0104&&
                    owner.sliders.TryGetValue(hwnd,out var control)&&!owner.SliderEditable(control))return 0;
                if(message==0x0100&&wp is (>=33 and <=40)&&
                    owner.sliders.TryGetValue(hwnd,out var editing)&&owner.SliderEditable(editing)&&
                    owner.editingSliders.Add(hwnd))
                {
                    editing.Lease=owner.session.Presentation?.Lease??0;
                    editing.GestureChanged=false;
                }
                if(message is 0x0202 or 0x0215 or 0x0008 or 0x0101)
                    {
                    // Settle after native default processing, while this gesture
                    // still owns the control. A posted completion can overtake
                    // the next gesture on the same HWND.
                    owner.sliders.TryGetValue(hwnd,out var slider);
                    nint result=DefSubclassProc(hwnd,message,wp,lp);
                    if(slider!=null&&owner.sliders.TryGetValue(hwnd,out var currentSlider)&&ReferenceEquals(slider,currentSlider))
                        owner.CommitSliderEdit(hwnd);
                    return result;
                }
                if(message==0x0082)owner.editingSliders.Remove(hwnd);
                if(message==0x003d&&(int)lp==-25)
                {
                    nint unknown=range.Pointer;
                    try
                    {
                        Guid iid=new("d6dd68d1-86fd-4332-8666-9abedea2d24c");
                        Marshal.ThrowExceptionForHR(Marshal.QueryInterface(unknown,in iid,out var provider));
                        try{return UiaReturnRawElementProvider(hwnd,wp,lp,provider);}finally{Marshal.Release(provider);}
                    }
                    finally{Marshal.Release(unknown);}
                }
                if(message==0x0082){range.Close();owner.ranges.Remove(hwnd);}
            }
        }
        catch(Exception error)
        {
            MiniSession.RecordFailure("mini.range_provider",error);
            if(message is 0x000f or 0x0318)
            {
                if(current is {} failedOwner)
                    failedOwner.callbackFailure??=System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(error);
                return 0;
            }
        }
        return DefSubclassProc(hwnd,message,wp,lp);
    }
    [DllImport("comctl32.dll",SetLastError=true)]private static extern bool SetWindowSubclass(nint hwnd,nint callback,nuint id,nuint data);
    [DllImport("comctl32.dll")]private static extern nint DefSubclassProc(nint hwnd,uint message,nuint wp,nint lp);
    [DllImport("UIAutomationCore.dll")]private static extern nint UiaReturnRawElementProvider(nint hwnd,nuint wp,nint lp,nint provider);
}
