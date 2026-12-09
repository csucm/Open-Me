using System.Runtime.InteropServices;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private const nuint AutoHideTimer=0x5257;
    private bool foregroundSeen,lightingMenuOpen;
    private sealed record AutoHideIntent(long Generation,long Epoch,long Lease,long DueAt)
    {internal bool Matured;}
    private sealed record AutoHideConfirmation(AutoHideIntent Intent,TaskCompletionSource<bool> Completion);
    private long autoHideGeneration;
    private AutoHideIntent? autoHideIntent,autoHideSending;
    private const uint AutoHideConfirmMessage=0x8006,AutoHideSettledMessage=0x8007;
    private AutoHideConfirmation? autoHideConfirmation;
    private bool HandleAutoHide(nint hwnd,uint message,nuint wp)
    {
        if(hwnd!=window)return false;
        if(message==0x0082){EndAutoHideOwner();return false;}
        if(message==AutoHideSettledMessage)
        {
            if(autoHideSending is {} sent&&sent.Generation==(long)wp)
            {
                autoHideSending=null;
                if(ReferenceEquals(autoHideIntent,sent))autoHideIntent=null;
                // A later, already mature loss is its own event, not a retry
                // of the completed generation. Old completion cannot consume it.
                SettleAutoHide();
            }
            return true;
        }
        if(message==AutoHideConfirmMessage)
        {
            var confirmation=Volatile.Read(ref autoHideConfirmation);
            if(confirmation!=null&&confirmation.Intent.Generation==(long)wp&&
                ReferenceEquals(Interlocked.CompareExchange(ref autoHideConfirmation,null,confirmation),confirmation))
            {
                bool accepted=AutoHideStillRequested(confirmation.Intent);
#if VISUAL_BOUNDARY_CANDIDATE
                accepted=accepted&&session.VisualClient.Visual.CanSendBusiness(PanelOperation.Detach);
#endif
                if(ReferenceEquals(autoHideIntent,confirmation.Intent))autoHideIntent=null;
                if(!accepted)MiniSession.RecordFailure("mini.autohide.cancelled",new IOException("Original focus generation, owned dialog, preference or authority changed before send."));
                confirmation.Completion.TrySetResult(accepted);
            }
            return true;
        }
        if(message==0x0006)
        {
            if((wp&0xffff)==0){lightingMenu?.Finish(false,false);HideTooltips();}
            if((wp&0xffff)!=0)
            {foregroundSeen=true;autoHideIntent=null;KillTimer(window,AutoHideTimer);}
            else if(foregroundSeen)
            {
                autoHideIntent=new(++autoHideGeneration,session.Presentation?.Epoch??0,
                    session.Presentation?.Lease??0,Environment.TickCount64+80);
                SetTimer(window,AutoHideTimer,80,0);
            }
        }
        if(message==0x0113&&wp==AutoHideTimer)
        {
            // A queued tick from the preceding timer cannot mature a newer loss.
            if(autoHideIntent is {} intent&&Environment.TickCount64<intent.DueAt)return true;
            KillTimer(window,AutoHideTimer);
            if(autoHideIntent is {} current)current.Matured=true;
            SettleAutoHide();return true;
        }
        return false;
    }
    private bool AutoHideStillRequested(AutoHideIntent intent)
    {
        if(!ReferenceEquals(autoHideIntent,intent)||!intent.Matured||windowPhase!=WindowPhase.Running||closing||
            !session.Snapshot.Preferences.MiniAutoHide||
            session.Presentation is not {Phase:PanelFrontendPhase.Active} active||
            active.Lease!=intent.Lease||active.Epoch!=intent.Epoch)return false;
#if VISUAL_BOUNDARY_CANDIDATE
        if(visualWindow?.Playing==true)return false;
#endif
        nint foreground=GetForegroundWindow();
        return foreground!=0&&GetAncestor(foreground,3)!=window&&
            !lightingMenuOpen&&dialogSurface==null&&incomingPlayback==null&&outgoingPixels==null;
    }
    private void SettleAutoHide()
    {
        if(autoHideSending!=null||autoHideIntent is not {Matured:true} intent)return;
        if(!session.Snapshot.Preferences.MiniAutoHide||session.Closing||
            session.Presentation is not {Phase:PanelFrontendPhase.Active} active||
            active.Lease!=intent.Lease||active.Epoch!=intent.Epoch)
        {if(ReferenceEquals(autoHideIntent,intent))autoHideIntent=null;return;}
        nint foreground=GetForegroundWindow();
        if(foreground==0)return;
        if(GetAncestor(foreground,3)==window)
        {if(ReferenceEquals(autoHideIntent,intent))autoHideIntent=null;return;}
        if(!AutoHideStillRequested(intent))return;
#if VISUAL_BOUNDARY_CANDIDATE
        if(!session.VisualClient.Visual.CanSendBusiness(PanelOperation.Detach))return;
#endif
        autoHideSending=intent;
        CommitMiniSliderEdits();
        _=SubmitAutoHideAsync(intent);
    }
    private Task<bool> ConfirmAutoHideAsync(AutoHideIntent intent)
    {
        var completion=new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        var confirmation=new AutoHideConfirmation(intent,completion);
        if(Interlocked.CompareExchange(ref autoHideConfirmation,confirmation,null)!=null)
            throw new InvalidOperationException("AutoHide already has a send-owner confirmation.");
        if(!PostMessageW(window,AutoHideConfirmMessage,(nuint)intent.Generation,0))
            if(ReferenceEquals(Interlocked.CompareExchange(ref autoHideConfirmation,null,confirmation),confirmation))
                completion.TrySetException(new IOException("Mini owner cannot confirm automatic detach."));
        return completion.Task;
    }
    private Task SubmitAutoHideAsync(AutoHideIntent intent) =>
        session.SubmitAutoHideAsync(intent.Epoch,intent.Lease,()=>ConfirmAutoHideAsync(intent),()=>
        {
            if(!PostMessageW(window,AutoHideSettledMessage,(nuint)intent.Generation,0))
                MiniSession.RecordFailure("mini.autohide.owner-ended",new IOException("Mini owner ended before detach completion."));
        });
    private void EndAutoHideOwner()
    {
        KillTimer(window,AutoHideTimer);autoHideIntent=null;autoHideSending=null;
        Interlocked.Exchange(ref autoHideConfirmation,null)?.Completion.TrySetResult(false);
    }
    [DllImport("user32.dll")]private static extern nint GetForegroundWindow();
    [DllImport("user32.dll")]private static extern nint GetAncestor(nint window,uint flags);
}

internal sealed partial class MiniSession
{
    // Await belongs to the safe session context; HWND state remains on its owner.
    internal async Task SubmitAutoHideAsync(long epoch,long lease,Func<Task<bool>> confirmDetach,Action completed)
    {
        try {await RequestCloseAsync(epoch,lease,confirmDetach);}
        catch(Exception error){RecordFailure("mini.autohide.detach",error);}
        finally {completed();}
    }
}
