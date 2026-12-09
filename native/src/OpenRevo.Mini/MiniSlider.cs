using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private sealed record SliderControl(string Key,string Name,int Minimum,int Maximum)
    {
        internal int LastOfferedValue;
        internal bool GestureChanged;
        internal long Generation,Lease;
    }
    private readonly Dictionary<nint,SliderControl> sliders=[];
    private readonly Dictionary<nint,(bool Enabled,int Value,string Display)> sliderStates=[];
    private readonly HashSet<nint> editingSliders=[];
    private long sliderGeneration;
    private bool sliderLayoutPending;
    private const uint FinalRangeCommitMessage=0x8005;
    private void CommitMiniSliderEdits()
    {
        foreach(var handle in editingSliders.ToArray())CommitSliderEdit(handle);
    }
    private void CommitSliderEdit(nint handle)
    {
        if(!sliders.TryGetValue(handle,out var currentSlider)||!editingSliders.Remove(handle))return;
        if(pointerSlider==handle)
        {
            pointerSlider=0;
            InvalidateSliderHeading(currentSlider.Key);
            if(GetCapture()==handle)ReleaseCapture();
        }
        if(session.Online&&currentSlider.Lease!=session.Presentation?.Lease)
        {MiniSession.RecordFailure("mini.slider.authority-ended",new IOException("Old slider lease ended; final value not sent."));return;}
        SliderChanged(handle,finalCommit:true);
        currentSlider.GestureChanged=false;
        if(sliderLayoutPending&&editingSliders.Count==0){sliderLayoutPending=false;Layout();}
    }
    private nint pointerSlider;
    private int pointerGrabOffset;
    private static bool barsInitialized;
    [StructLayout(LayoutKind.Sequential)]private struct CommonControls{internal uint Size,Classes;}
    [StructLayout(LayoutKind.Sequential)]private struct NotifyHeader{internal nint Window;internal nuint Id;internal int Code;}
    private void AddSlider(string key,string name,int minimum,int maximum,int value,int x,int y,int width)
    {
        if(!barsInitialized){var controls=new CommonControls{Size=8,Classes=4};if(!InitCommonControlsEx(ref controls))throw new System.ComponentModel.Win32Exception();barsInitialized=true;}
        nint handle=CreateWindowExW(0,"msctls_trackbar32",name,0x50010050,Px(x),Px(y-32),Px(width),Px(28),viewport,0,GetModuleHandleW(null),0);
        if(handle==0)throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        sliders.Add(handle,new(key,name,minimum,maximum){LastOfferedValue=Math.Clamp(value,minimum,maximum),Generation=++sliderGeneration,Lease=session.Presentation?.Lease??0});
        AttachRange(handle,sliders[handle]);
        SendMessageW(handle,0x41B,(nuint)Px(16),0);
        SendMessageW(handle,0x406,1,(maximum<<16)|(minimum&0xffff));
        // PaintSlider uses SmallChange=1 and LargeChange=5 for these controls.
        // Native defaults are range/5 (including zero for the RGB range).
        SendMessageW(handle,0x417,0,1);
        SendMessageW(handle,0x415,0,5);
        SendMessageW(handle,0x405,1,Math.Clamp(value,minimum,maximum));
        Rect thumb=default,channel=default;SendMessageW(handle,0x419,0,(nint)(&thumb));SendMessageW(handle,0x41A,0,(nint)(&channel));
        // Native trackbar travel includes its thumb width. Compensate only
        // that measured inset, so its actual hit geometry and our 8-DIP
        // centers agree with the original XAML slider endpoints.
        int extra=Math.Max(0,channel.Left+(thumb.Right-thumb.Left)/2-Px(8));
        SetWindowPos(handle,0,Px(x)-extra,Px(y-32),Px(width)+2*extra,Px(28),0x14);
        contentControls.Add(handle,new(Px(x)-extra,Px(y-32),Px(x+width)+extra,Px(y-4)));
    }
    private bool SliderEditable(SliderControl slider) => slider.Key=="brightness"?session.CanEditBrightness:
        session.CanEditKeyboard&&!(slider.Key=="rgb"&&session.Keyboard?.CommandOnly==true);
    private bool SliderVisualCapability(SliderControl slider) => heldPaint is {} view
        ? slider.Key=="brightness"?view.Snapshot.Ready&&view.Snapshot.Display.Active&&view.Snapshot.Display.Brightness.HasValue:
            view.Snapshot.Ready&&view.Snapshot.Active&&(view.Keyboard?.Kind=="White"?view.Keyboard.MonochromeLevels.Length>1:view.Keyboard is {CanSetRgb:true,CommandOnly:false})
        : slider.Key=="brightness"?session.VisualCanEditBrightness:
            session.VisualCanEditKeyboard&&!(slider.Key=="rgb"&&session.Keyboard?.CommandOnly==true);
    private void SyncSliders(bool paletteChanged=false)
    {
        foreach(var (handle,slider) in sliders)
        {
            bool enabled=SliderEditable(slider);
            int value=slider.Key switch
            {
                "brightness"=>session.DisplayedBrightness??100,
                "white"=>Math.Max(0,Array.IndexOf(session.Keyboard?.MonochromeLevels??[],session.DisplayedMonochrome??-1)),
                _=>session.DisplayedRgb?.Level??3
            };
            bool editing=editingSliders.Contains(handle);
            value=editing?(int)SendMessageW(handle,0x400,0,0):Math.Clamp(value,slider.Minimum,slider.Maximum);
            string display=slider.Key switch
            {
                "brightness"=>session.DisplayedBrightness is {} brightness?brightness+"%":"状态未知",
                "white"=>session.DisplayedMonochrome is {} level?level==0?"关闭":level+" 档":"状态未知",
                _=>session.DisplayedRgb is {} rgb&&(session.Keyboard?.ConfirmedRgb!=null||session.EditsPending)?rgb.Level+" / 4":"状态未知"
            };
            bool known=sliderStates.TryGetValue(handle,out var previous);
            bool available=SliderVisualCapability(slider);
            if(!known||previous.Enabled!=enabled)SetWindowTextW(handle,slider.Name+(enabled?"":" · 暂不可用"));
            if(IsWindowEnabled(handle)!=available)EnableWindow(handle,available);
            if(!editing)
            {
                if((int)SendMessageW(handle,0x400,0,0)!=value)SendMessageW(handle,0x405,0,value);
                slider.LastOfferedValue=value;
            }
            if(!known||previous.Enabled!=enabled||previous.Display!=display)
            {
                AccessibleText(handle,AccessibleName,slider.Name);AccessibleText(handle,AccessibleValue,display);
                AccessibleText(handle,AccessibleDescription,display+(enabled?"":" · 暂不可用"));
                if(ranges.TryGetValue(handle,out var range))range.Update(value,enabled,display+(enabled?"":" · 暂不可用"));
            }
            if(!known||previous.Enabled!=enabled||previous.Value!=value||previous.Display!=display||paletteChanged)InvalidateRect(handle,0,false);
            sliderStates[handle]=(enabled,value,display);
        }
    }
    private void SliderChanged(nint handle,bool finalCommit=false)
    {
        if(!sliders.TryGetValue(handle,out var slider))return;
        bool settlingBrightness=finalCommit&&slider.Key=="brightness"&&slider.Lease==session.Presentation?.Lease;
        if(!SliderEditable(slider)&&!settlingBrightness)
        {if(finalCommit)MiniSession.RecordFailure("mini.slider.final-not-sent",new IOException("Control authority/capability ended."));return;}
        dialogRestoreFocus=handle;
        int value=(int)SendMessageW(handle,0x400,0,0);
        // Reading the thumb during SyncSliders must not consume a new input.
        // A release settles a changed gesture, including a return to its first value.
        bool changed=value!=slider.LastOfferedValue;
        if(!changed&&!(finalCommit&&slider.GestureChanged))return;
        slider.LastOfferedValue=value;
        slider.GestureChanged|=changed&&editingSliders.Contains(handle);
        switch(slider.Key)
        {
            case "brightness":
                session.QueueBrightness(value,finalCommit,finalCommit?slider.Lease:null);
                break;
            case "white":
                var levels=session.Keyboard?.MonochromeLevels??[];
                if(value>=0&&value<levels.Length)session.QueueMonochrome(levels[value],finalCommit);
                break;
            case "rgb":
                session.QueueRgbLevel(value, finalCommit);
                break;
        }
    }
    private bool HandleSliderPointer(nint handle,uint message,nint point)
    {
        if(message==0x0201&&sliders.TryGetValue(handle,out var slider)&&SliderEditable(slider))
        {
            if(pointerSlider!=0&&pointerSlider!=handle)CommitSliderEdit(pointerSlider);
            SetFocus(handle);
            editingSliders.Add(handle);
            slider.Lease=session.Presentation?.Lease??0;
            slider.GestureChanged=false;
            var track=ReadSliderTrack(handle,slider);
            int x=(short)(long)point,y=(short)((long)point>>16);
            int dx=x-track.Position(SliderPosition(handle)),dy=y-track.Y,radius=Px(8);
            pointerGrabOffset=(long)dx*dx+(long)dy*dy<(long)radius*radius?dx:0;
            SetCapture(handle);
            if(GetCapture()!=handle){editingSliders.Remove(handle);return true;}
            pointerSlider=handle;
            PreviewSliderPointer(handle,point);
            return true;
        }
        if(pointerSlider!=handle)return false;
        if(message==0x0200)
        {
            PreviewSliderPointer(handle,point);
            return true;
        }
        if(message==0x0202)
        {
            PreviewSliderPointer(handle,point);
            CommitSliderEdit(handle);
            return true;
        }
        if(message is 0x0215 or 0x001f or 0x0008)CommitSliderEdit(handle);
        return false;
    }
    private void PreviewSliderPointer(nint handle,nint point)
    {
        var slider=sliders[handle];
        var track=ReadSliderTrack(handle,slider);
        if(track.Right<=track.Left)return;
        int value=track.ValueAt((short)(long)point-pointerGrabOffset);
        if(SliderPosition(handle)!=value)
        {
            SendMessageW(handle,0x405,0,value);
            InvalidateRect(handle,0,false);
            InvalidateSliderHeading(slider.Key);
            SliderChanged(handle);
        }
    }
    private int? PointerSliderValue(string key) =>
        sliders.TryGetValue(pointerSlider,out var slider)&&slider.Key==key
            ? SliderPosition(pointerSlider) : null;
    private static int SliderPosition(nint handle) => (int)SendMessageW(handle,0x400,0,0);
    private static MiniSliderTrack ReadSliderTrack(nint handle,SliderControl slider)
    {
        Rect thumb=default,channel=default;
        SendMessageW(handle,0x419,0,(nint)(&thumb));
        SendMessageW(handle,0x41A,0,(nint)(&channel));
        int half=(thumb.Right-thumb.Left)/2;
        return new(channel.Left+half,channel.Right-half,(thumb.Top+thumb.Bottom)/2,slider.Minimum,slider.Maximum);
    }
    [DllImport("user32.dll")]private static extern nint GetCapture();
    [DllImport("user32.dll")]private static extern nint SetCapture(nint window);
    [DllImport("user32.dll")]private static extern bool ReleaseCapture();
    private void PaintSliderToDc(nint handle,nint target,bool forDialogBackdrop=false)
    {
        if(!sliders.TryGetValue(handle,out var slider))return;
        GetClientRect(handle,out var bounds);
        bool enabled=SliderVisualCapability(slider);
        nint dc=BeginDimmedPaint(target,bounds,out int saved);uint surface=Color("surface");
        try
        {
            Fill(dc,bounds,surface);
            var track=ReadSliderTrack(handle,slider);
            int value=SliderPosition(handle);
            bool showFocus=!forDialogBackdrop&&heldPaint==null&&GetFocus()==handle&&((uint)SendMessageW(handle,0x0129,0,0)&1)==0;
            if(showFocus){var focus=bounds;InflateRect(ref focus,-Px(1),-Px(1));NativeBox(dc,focus,surface,Color("accent"),6);}
            int center=track.Position(value),cy=track.Y;uint foreground=Color(enabled?"accent":"muted");
            NativeBox(dc,new(track.Left,cy-Px(2),track.Right,cy+Px(2)),Color("border"),Color("border"),2);
            if(center>track.Left)NativeBox(dc,new(track.Left,cy-Px(2),center,cy+Px(2)),foreground,foreground,2);
            if(slider.Key=="rgb")for(int i=slider.Minimum+1;i<slider.Maximum;i++)
            {
                if(value==i)continue;
                int tick=track.Position(i),tickWidth=Math.Max(1,Px(1));
                Fill(dc,new(tick-tickWidth/2,cy-Px(2),tick+(tickWidth+1)/2,cy+Px(2)),surface);
            }
            NativeBox(dc,new(center-Px(8),cy-Px(8),center+Px(8),cy+Px(8)),foreground,foreground,8);
        }
        finally{EndDimmedPaint(target,bounds,surface,!enabled,saved);}
    }
    [DllImport("comctl32.dll",SetLastError=true)]private static extern bool InitCommonControlsEx(ref CommonControls controls);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)]private static extern nint SendMessageW(nint window,uint message,nuint wparam,nint lparam);
}
