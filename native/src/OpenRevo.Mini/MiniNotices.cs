namespace OpenRevo.Mini;

internal sealed partial class MiniSession
{
    private readonly Queue<MiniNotice> notices=[];
    private bool noticeOpen;
    private bool uiDialogOpen;
    internal bool UiDialogPending {get{lock(stateGate)return uiDialogOpen;}}
    internal void BeginUiDialog(){lock(stateGate)uiDialogOpen=true;Changed?.Invoke();}
    internal void EndUiDialog(){lock(stateGate)uiDialogOpen=false;Changed?.Invoke();}
    internal bool NoticePending {get{lock(stateGate)return noticeOpen||notices.Count>0;}}
    private void QueueNotice(MiniNotice? notice)
    {
        if(notice==null)return;
        lock(stateGate)notices.Enqueue(notice);
        Changed?.Invoke();
    }
    internal MiniNotice? TakeNotice()
    {
        lock(stateGate)
        {
            if(noticeOpen||notices.Count==0)return null;
            noticeOpen=true;return notices.Dequeue();
        }
    }
    internal void CompleteNotice(){lock(stateGate)noticeOpen=false;Changed?.Invoke();}
}

internal sealed unsafe partial class MiniWindow
{
    private DialogSurface? dialogSurface;
    private nint dialogRestoreFocus;
    private sealed record ControlFocusTarget(string Key,int? Value,bool Slider,int Occurrence=0);
    private ControlFocusTarget? CaptureControlFocus(nint handle)
    {
        if(handle==0)return null;
        if(sliders.TryGetValue(handle,out var slider))return new(slider.Key,null,true);
        var button=buttons.Values.FirstOrDefault(b=>b.Hwnd==handle);
        if(button.Hwnd==0)return null;
        var matching=buttons.OrderBy(b=>b.Key).Select(b=>b.Value).Where(b=>b.Key==button.Key&&b.Value==button.Value).ToList();
        return new(button.Key,button.Value,false,matching.FindIndex(b=>b.Hwnd==handle));
    }
    private nint ResolveControlFocus(ControlFocusTarget? target)
    {
        if(target==null)return 0;
        if(target.Slider)return sliders.FirstOrDefault(s=>s.Value.Key==target.Key).Key;
        return buttons.OrderBy(b=>b.Key).Select(b=>b.Value).Where(b=>b.Key==target.Key&&b.Value==target.Value)
            .Skip(Math.Max(0,target.Occurrence)).Select(b=>b.Hwnd).FirstOrDefault();
    }
    private void RememberDialogFocus()
    {
        if(dialogSurface!=null||!session.NoticePending)return;
        nint focused=GetFocus();
        if(sliders.ContainsKey(focused)||buttons.Values.Any(button=>button.Hwnd==focused))dialogRestoreFocus=focused;
    }
    private void RestoreDialogFocus()
    {
        if(dialogRestoreFocus==0||dialogSurface!=null||lightingMenu!=null||session.Busy||session.RefreshTrial!=null||
            incomingPlayback!=null||outgoingPixels!=null||session.Online&&session.Presentation?.Phase!=OpenRevo.ResidentProtocol.PanelFrontendPhase.Active)return;
        nint focused=dialogRestoreFocus;
        bool alive=sliders.ContainsKey(focused)||buttons.Values.Any(button=>button.Hwnd==focused);
        if(!alive){dialogRestoreFocus=0;return;}
        // A reply can settle between Sync's enable pass and this check. Keep
        // the target until the queued repaint has actually enabled its HWND.
        if(!IsWindowEnabled(focused))return;
        dialogRestoreFocus=0;SetFocus(focused);
    }
    private void CheckNotice()
    {
        if(closing||session.ExitRequested){dialogSurface?.Finish();return;}
        if(dialogSurface!=null||refreshPrompt!=null||session.TakeNotice() is not{} notice)return;
        try
        {
            DialogSurface? surface=null;
            surface=new(this,notice,[new("完成")],_=>surface!.Finish(),session.CompleteNotice);
            dialogSurface=surface;surface.Open();
        }
        catch(Exception error)
        {
            dialogSurface?.Finish();dialogSurface=null;session.CompleteNotice();
            MiniSession.RecordFailure("mini.notice.surface",error);
            ShowError(notice.Title+Environment.NewLine+notice.Message);
        }
    }
    private void OpenFnDialog()
    {
        if(dialogSurface!=null||!session.Available("fn"))return;
        try
        {
            DialogSurface? surface=null;
            surface=new(this,new("F1–F12 模式","请选择命令。当前固件状态未知。"),
                [new("开启 Fn 锁",Enabled:()=>session.Available("fn",1)),new("关闭 Fn 锁",Enabled:()=>session.Available("fn",0)),new("完成")],
                index=>{if(index<2)_=session.InvokeAsync("fn",index==0?1:0);else surface!.Finish();},()=>{},commandCount:2);
            dialogSurface=surface;surface.Open();
        }
        catch(Exception error){dialogSurface?.Finish();MiniSession.RecordFailure("mini.fn.dialog",error);ShowError(error.Message);}
    }
    [System.Runtime.InteropServices.DllImport("user32.dll")]private static extern bool IsWindowEnabled(nint window);
}

