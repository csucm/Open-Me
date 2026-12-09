#if VISUAL_BOUNDARY_CANDIDATE
using System.Diagnostics;
using OpenRevo.Frontend;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private const uint VisualDispatchMessage=0x8003;
    private const uint VisualDisconnectMessage=0x8004;
    private int visualDisconnectPending;
    private bool flushingVisualPaint;
    private const nuint VisualTickTimer=0x5258;
    private readonly object visualWorkGate=new();
    private readonly Queue<Action> visualWork=new();
    private bool visualWorkScheduled,visualWorkClosed;
    private bool PostVisualWork(Action action)
    {
        lock(visualWorkGate) {
            if(visualWorkClosed)return false;
            visualWork.Enqueue(action);
            if(visualWorkScheduled)return true;
            visualWorkScheduled=true;
        }
        if(PostMessageW(window,VisualDispatchMessage,0,0))return true;
        lock(visualWorkGate){visualWorkClosed=true;visualWorkScheduled=false;visualWork.Clear();}
        session.FailVisualConnection(new IOException("Mini owner dispatch rejected; native close unobserved."));
        return false;
    }
    private void DrainVisualWork()
    {
        while(true) {
            Action action;
            lock(visualWorkGate) {
                if(visualWorkClosed||visualWork.Count==0){visualWorkScheduled=false;return;}
                action=visualWork.Dequeue();
            }
            try { action(); }
            catch(Exception error) {
                lock(visualWorkGate){visualWorkClosed=true;visualWorkScheduled=false;visualWork.Clear();}
                session.FailVisualConnection(error);return;
            }
        }
    }
    private OwnWindowGeometry? visualOwn;
    private ResidentOwnWindowSession? visualWindow;
    private long visualAppliedState;
    private long visualForegroundAttemptLease;
    private bool visualLayoutPending;
    private int visualEdgeFrames;
    private void InitializeVisualWindow()
    {
        if(!session.Online)return;
        visualOwn=new(window);
        if(!visualOwn.SystemTransitionsDisabled)RecordMiniVisualEdge("dwm-transitions-not-disabled");
        visualWindow=new(session.VisualClient,visualOwn,
            ()=>session.Snapshot.Osd.Appearance.Motion!="off"&&OwnWindowGeometry.SystemMotionEnabled(),
            session.FailVisualConnection,PostVisualWork);
        session.VisualDispatch=PostVisualWork;
        session.VisualDisconnectSignal=()=> {
            Interlocked.Exchange(ref visualDisconnectPending,1);
            // Separate coalesced terminal signal cannot be rejected by an
            // occupied ordinary FIFO drain slot.
            if(!PostMessageW(window,VisualDisconnectMessage,0,0))
                PostMessageW(window,UpdateMessage,0,0);
        };
        session.VisualDisconnected=()=>visualWindow.Disconnect();
        session.VisualChanged+=ApplyMiniVisualNotice;
        session.VisualFramePainted=MiniVisualContentReady;
        session.VisualReverse=target=>visualWindow.TryReverse(target);
        session.VisualAllowCoreForeground=()=>OwnWindowGeometry.AllowCoreForeground(window,session.CoreProcessId);
        session.VisualTransitionPlaying=()=>visualWindow?.Playing==true;
        visualWindow.Register();
    }
    private void ApplyMiniVisualNotice(PanelWireFrame frame)
    {
        if(frame is ContextWireFrame)
        {
            if(buttons.Count==0||layoutSignature!=ControlLayoutSignature())Layout();
            else Sync();
            InvalidateVisualContent();
        }
        else if(frame is AtomicWireFrame)ApplyVisualWindowPresentation();
        else if(frame is BusinessWireFrame {Frame.Snapshot:not null})
        {
            visualWindow!.Observe(session.VisualContentInvalidated);
            if(session.VisualContentInvalidated)
            {
                if(layoutSignature!=ControlLayoutSignature())Layout();
                else Sync();
                InvalidateVisualContent();
            }
        }
    }
    private void ObserveMiniResultContent()
    {
        if(!session.Online||visualWindow==null)return;
        // Result may precede Business on the owner queue. Invalidate once from
        // the last UI-observed snapshot whichever notification arrives first.
        if(session.ObserveVisualSnapshot())
        {
            visualWindow.Observe(contentInvalidated:true);
            InvalidateVisualContent();
        }
    }
    private void ApplyVisualWindowPresentation()
    {
        var atomic=session.VisualClient.Visual.Adopted;
        if(atomic==null||atomic.StateSeq==visualAppliedState)return;
        visualAppliedState=atomic.StateSeq;
        var phase=atomic.Presentation.Phase;
        if(phase!=PanelFrontendPhase.Active)CommitMiniSliderEdits();
        bool wasPlaying=visualWindow!.Playing;
        if(phase==PanelFrontendPhase.Preparing)heldPaint=null;
        else if(phase is PanelFrontendPhase.Yielding or PanelFrontendPhase.Retiring&&!visualOwn!.Hidden)
            heldPaint??=CaptureMiniPaint();
        bool revealPrepared=visualOwn!.HasTransparentPreparation&&session.VisualClient.Visual.ActivationReady;
        if(revealPrepared)
        {
            heldPaint=null;
            PaintPreparedMiniSurface(syncControls:true);
            if(atomic.Visual is BeginEdge or HoldEdge)heldPaint=CaptureMiniPaint();
        }
        visualWindow.ApplyAuthority(atomic);
        if(atomic.Visual is BeginEdge or HoldEdge||wasPlaying)
        {
            if(atomic.Visual is BeginEdge or HoldEdge&&!wasPlaying)visualEdgeFrames=visualWindow.Playing?1:0;
            string lag=atomic.Visual is BeginEdge b&&b.QpcFrequency>0
                ?$" lagMs={(Stopwatch.GetTimestamp()-b.QpcStart)*1000d/b.QpcFrequency:F1}":"";
            RecordMiniVisualEdge($"edge phase={atomic.Presentation.Phase} visual={atomic.Visual.GetType().Name} seq={atomic.Visual.RenderSequence} playing={visualWindow.Playing} localReady={visualWindow.LocalContentReady} motionReady={session.VisualClient.Visual.MotionReady}{lag}");
        }
        if(atomic.Presentation.Phase!=PanelFrontendPhase.Active)
        {lightingMenu?.Finish(false,false);HideTooltips();}
        if(atomic.Presentation.Phase==PanelFrontendPhase.Preparing&&!visualWindow.LocalContentReady)
        {
            if(buttons.Count==0||layoutSignature!=ControlLayoutSignature())Layout();
            InvalidateVisualContent();
        }
        SyncMiniVisualTimer(visualWindow.Playing,atomic.Presentation.Phase==PanelFrontendPhase.Retiring);
        if(!revealPrepared)Sync();
        SettleAutoHide();
        TryClaimVisualForeground();
        FlushDeferredMiniVisualWork();
    }
    private void InvalidateVisualContent() => RedrawWindow(window,0,0,0xA1); // INVALIDATE | NOERASE | ALLCHILDREN

    private void FlushDeferredMiniVisualWork()
    {
        if(visualWindow==null||visualWindow.Playing)return;
        var state=session.VisualClient.Visual;
        var phase=state.Adopted?.Presentation.Phase;
        bool thaw=heldPaint!=null&&phase==PanelFrontendPhase.Active;
        if(thaw)heldPaint=null;
        if((thaw||visualLayoutPending)&&phase is PanelFrontendPhase.Preparing or PanelFrontendPhase.Active)
        {
            visualLayoutPending=false;
            if(layoutSignature!=ControlLayoutSignature())Layout();
            else Sync();
            InvalidateRect(window,0,false);InvalidateRect(viewport,0,false);
        }
        if(state.ActivationReady&&phase==PanelFrontendPhase.Active)session.VisualActivated();
    }
    private static void RecordMiniVisualEdge(string line)
    {
        try
        {
            string path=PanelLocalStorage.DiagnosticFile("mini-visual-edge.log");
            if(File.Exists(path)&&new FileInfo(path).Length>32768)File.Delete(path);
            File.AppendAllText(path,$"{DateTimeOffset.UtcNow:O} pid={Environment.ProcessId} {line}\n");
        }
        catch(Exception error)when(error is IOException or UnauthorizedAccessException){}
    }
    private void TryClaimVisualForeground()
    {
        if(visualWindow==null||visualOwn==null||visualWindow.Playing)return;
        var state=session.VisualClient.Visual;
        var authority=state.Adopted;
        if(!state.ActivationReady||authority is not {Presentation:{Phase:PanelFrontendPhase.Active,Lease:>0}} active)return;
        if(visualForegroundAttemptLease==active.Presentation.Lease||visualOwn.Hidden)return;
        visualForegroundAttemptLease=active.Presentation.Lease;
        if(!visualOwn.TryActivateOwnWindow())
            RecordMiniVisualEdge($"foreground-not-established lease={active.Presentation.Lease}");
    }
    private void MiniVisualContentReady()
    {
        if(visualWindow==null||visualOwn==null||sliderLayoutPending||flushingVisualPaint)return;
        if(!visualWindow.LocalContentReady)PaintPreparedMiniSurface(syncControls:false);
        var state=session.VisualClient.Visual;
        var actual=visualOwn.Read();
        bool ready=font!=0&&viewport!=0&&buttons.Count>0&&contentHeight>0&&
            actual.Content.Width>0&&actual.Content.Height>0&&!actual.Iconic;
        visualWindow.ContentReady(state.Context.ContextSeq,state.Observation,ready);
        SettleAutoHide();
        if(state.ActivationReady)session.VisualActivated();
        TryClaimVisualForeground();
    }
    private void PaintPreparedMiniSurface(bool syncControls)
    {
        // Adopted Active can update child text, icons and enabled state. Paint
        // those before the first visible alpha frame, under the same ready gate.
        flushingVisualPaint=true;
        try
        {
            if(syncControls)Sync();
            if(!RedrawWindow(window,0,0,syncControls?0x1A1u:0x180u)) // ALLCHILDREN | UPDATENOW, optionally INVALIDATE | NOERASE
                throw new IOException("Mini prepared surface paint failed.");
        }
        finally { flushingVisualPaint=false; }
        callbackFailure?.Throw();
    }
    private bool HandleVisualWindowMessage(nint hwnd,uint message,nuint wp,nint lp)
    {
        if(!session.Online||hwnd!=window)return false;
        // CreateWindow/initial Layout/DestroyWindow synchronously reenter this
        // procedure. Geometry belongs to the session only after content and the
        // visual objects exist; registration reads the final initial geometry.
        if(windowPhase!=WindowPhase.Running)return false;
        if(Interlocked.Exchange(ref visualDisconnectPending,0)!=0)session.DispatchVisualDisconnected();
        if(message==VisualDisconnectMessage)return true;
        if(message==VisualDispatchMessage){DrainVisualWork();return true;}
        if(message==0x0113&&wp==VisualTickTimer)
        {
            StepMiniVisualTick();
            return true;
        }
        if(message is 0x0047 or 0x02E0 or 0x001A)
        {
            // Read the current HWND, not the stale callback's supplied rectangle.
            // WM_SETTINGCHANGE uses the existing SPI predicate without polling.
            bool genuine=!visualOwn!.IsCorrelatedOwnCallback;
            if(genuine&&visualWindow!.Playing)
                RecordMiniVisualEdge($"abort-trigger msg=0x{message:X} phase={session.Presentation?.Phase} diff={visualOwn.DescribeMismatch()}");
            visualWindow!.Observe(contentInvalidated:message==0x02E0);
            if(genuine&&message!=0x001A){InvalidateRect(window,0,false);InvalidateRect(viewport,0,false);}
        }
        return false;
    }
    private void DisposeVisualWindow()
    {
        EndAutoHideOwner();
        lock(visualWorkGate){visualWorkClosed=true;visualWorkScheduled=false;visualWork.Clear();}
        KillTimer(window,VisualTickTimer);
        session.VisualChanged-=ApplyMiniVisualNotice;
        session.VisualDispatch=null;session.VisualFramePainted=null;session.VisualReverse=null;
        session.VisualAllowCoreForeground=null;
        session.VisualTransitionPlaying=null;
        session.VisualDisconnectSignal=null;session.VisualDisconnected=null;
        visualWindow?.Dispose();
        visualWindow=null;visualOwn=null;
    }
    private void StepMiniVisualTick()
    {
        if(visualWindow==null)return;
        bool wasPlaying=visualWindow.Playing;
        visualWindow.Tick();
        if(wasPlaying)visualEdgeFrames++;
        if(wasPlaying&&!visualWindow.Playing)
            RecordMiniVisualEdge($"ended phase={session.Presentation?.Phase} frames={visualEdgeFrames} hidden={visualOwn?.Hidden}");
        TryClaimVisualForeground();
        FlushDeferredMiniVisualWork();
        if(session.Presentation?.Phase==PanelFrontendPhase.Retiring&&
            !visualWindow.Playing&&!visualWindow.PendingWork&&visualOwn!.Hidden)
        {session.VisualRetired();PostMessageW(window,UpdateMessage,0,0);}
        bool retiring=session.Presentation?.Phase==PanelFrontendPhase.Retiring;
        if(!visualWindow.Playing&&!visualWindow.PendingWork&&!retiring)
            KillTimer(window,VisualTickTimer);
    }
    private void SyncMiniVisualTimer(bool playing,bool retiring)
    {
        if(playing||retiring)SetTimer(window,VisualTickTimer,16u,0);
    }
}
#endif

