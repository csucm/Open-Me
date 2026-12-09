using OpenRevo.ResidentProtocol;

namespace OpenRevo.Mini;

internal sealed partial class MiniSession
{
    private readonly PanelClient? client;
    private volatile bool connected;
    private bool closing, started;
    private long
#if !VISUAL_BOUNDARY_CANDIDATE
        readyEpoch,
#endif
        yieldEpoch;
    private PanelDraft draft = new(Compact: true);
    private long wake;
    internal bool Online => client != null;
    internal bool Closing => closing;
    internal bool ExitRequested { get; private set; }
    internal int CoreProcessId=>client?.CoreProcessId??0;
    internal Func<long,Task>? PrepareYield { get; set; }
    internal PanelFrontendState? Presentation =>
#if VISUAL_BOUNDARY_CANDIDATE
        client?.Visual.Adopted?.Presentation ?? client?.Attached.Presentation;
#else
        client?.Presentation;
#endif
#if VISUAL_BOUNDARY_CANDIDATE
    private PanelNoticeQueue? visualNotices;
    // UI-thread observation is separate from Result.Snapshot, which may advance
    // on the transport continuation before its Business notice is dispatched.
    private PanelSnapshot? visualObservedSnapshot;
    internal bool ObserveVisualSnapshot()
    {
        var next=Snapshot;
        bool changed=visualObservedSnapshot is {} prior&&PanelVisualState.ContentDependenciesChanged(prior,next);
        visualObservedSnapshot=next;
        return changed;
    }
    internal PanelClient VisualClient=>client!;
    internal Func<Action,bool>? VisualDispatch;
    internal Action? VisualFramePainted;
    internal Action? VisualDisconnectSignal;
    internal Action? VisualDisconnected;
    private Action? visualDisconnectHandler;
    private int visualFailed;
    internal void FailVisualConnection(Exception error)
    {
        connected=false;
        if(Interlocked.Exchange(ref visualFailed,1)!=0)return;
        RecordFailure("mini.visual",error);
        client?.Dispose();
        VisualDisconnectSignal?.Invoke();
    }
    internal Func<bool,bool>? VisualReverse;
    internal Action? VisualAllowCoreForeground;
    internal Func<bool>? VisualTransitionPlaying;
    internal event Action<PanelWireFrame>? VisualChanged;
    internal bool VisualContentInvalidated {get;private set;}
    private long visualBusinessEpoch,visualBusinessLease;
    internal void VisualActivated()
    {
        // The Active lease can request read-only samples while the prepared
        // window paints its held frame. Presentation applies them after the edge.
        var state=Presentation;
        if(state==null||!client!.Visual.ActivationReady||
            visualBusinessEpoch==state.Epoch&&visualBusinessLease==state.Lease)return;
        visualBusinessEpoch=state.Epoch;visualBusinessLease=state.Lease;
        _=PublishDemandAsync();_=ReadVisibleControlsAsync();QueueSensors();
    }
    internal void VisualRetired(){ExitRequested=true;Changed?.Invoke();}
    private void ApplyVisualSessionNotice(PanelWireFrame frame)
    {
        if(Volatile.Read(ref visualFailed)!=0)return;
        switch(frame)
        {
            case ContextWireFrame context:
                if(!client!.Visual.Adopt(context.Frame))return;
                if(context.Frame.Snapshot.Revision>=Snapshot.Revision)Snapshot=context.Frame.Snapshot;
                visualObservedSnapshot=Snapshot; // Context always invalidates the host below.
                draft=context.Frame.Draft;
                break;
            case AtomicWireFrame atomic:
                client!.Visual.Adopt(atomic.Frame);
                VisualChanged?.Invoke(frame);
                if(Volatile.Read(ref visualFailed)!=0)return;
                ApplyNotice(new PanelFrame(15,PanelFrameKind.Presentation,Presentation:atomic.Frame.Presentation));
                Changed?.Invoke();return;
            case BusinessWireFrame business:
                ApplyNotice(business.Frame);
                VisualContentInvalidated=business.Frame.Snapshot!=null&&ObserveVisualSnapshot();
                break;
        }
        if(Volatile.Read(ref visualFailed)!=0)return;
        VisualChanged?.Invoke(frame);
        if(Volatile.Read(ref visualFailed)==0)Changed?.Invoke();
    }
#endif
    private string Prefix => Online ? "" : "离线替身 · ";

    internal MiniSession(PanelClient client)
    {
        if (client.Attached.Presentation?.Role != PanelFrontendRole.Mini) throw new InvalidDataException("配对角色不是Mini。");
        this.client = client; Snapshot = client.Attached.Snapshot!;
#if VISUAL_BOUNDARY_CANDIDATE
        visualObservedSnapshot=Snapshot;
#endif
        replies = trace = "";
        draft = client.Attached.Draft!; wake = client.Attached.Wake!.Value;
        connected = true; Status = "正在准备界面…";
    }

    internal void Start()
    {
        if (client == null || started) return;
        started = true;
#if VISUAL_BOUNDARY_CANDIDATE
        visualNotices=new(action=>VisualDispatch?.Invoke(action)==true,(PanelWireFrame f)=>ApplyVisualSessionNotice(f),FailVisualConnection);
        client.VisualNotice+=visualNotices.Post;
#else
        client.Notice += ApplyNotice;
#endif
#if VISUAL_BOUNDARY_CANDIDATE
        visualDisconnectHandler=()=> {
            connected=false; // denies admission immediately; HWND work stays on UI.
            VisualDisconnectSignal?.Invoke();
        };
        client.Disconnected+=visualDisconnectHandler;
#else
        client.Disconnected += Disconnected;
#endif
        client.StartReader();
    }

    private void ApplyNotice(PanelFrame frame)
    {
        if (frame.Snapshot is { } next && next.Revision > Snapshot.Revision)
        {
            bool becameReady=!Snapshot.Ready&&next.Ready;
            Snapshot = next;
            QueueSensors();
            if(becameReady&&Presentation?.Phase==PanelFrontendPhase.Active
#if VISUAL_BOUNDARY_CANDIDATE
                && client!.Visual.ActivationReady && VisualTransitionPlaying?.Invoke()!=true
#endif
                ){_ = PublishDemandAsync();_ = ReadVisibleControlsAsync();}
        }
        if (frame.Wake is { } sequence) wake = sequence;
        if (frame.Draft is { } saved) draft = saved;
        if (frame.Kind == PanelFrameKind.TrayNotice) Status = frame.Message ?? "";
        if (frame.Presentation is { } state)
        {
            if (state.Phase == PanelFrontendPhase.Active
#if VISUAL_BOUNDARY_CANDIDATE
                && client!.Visual.ActivationReady
#endif
                )
            {
                closing = false; Status = "";
#if VISUAL_BOUNDARY_CANDIDATE
                VisualActivated();
#else
                _ = PublishDemandAsync();
                _ = ReadVisibleControlsAsync();
                QueueSensors();
#endif
            }
            else if (state.Phase == PanelFrontendPhase.Yielding) { ReleaseSensors(); _ = YieldAsync(state); }
            else if (state.Phase == PanelFrontendPhase.Retiring) { ReleaseSensors(); closing = true;
#if !VISUAL_BOUNDARY_CANDIDATE
                ExitRequested = true;
#endif
            }
        }
        Changed?.Invoke();
    }

    internal async Task FrameReadyAsync()
    {
#if VISUAL_BOUNDARY_CANDIDATE
        VisualFramePainted?.Invoke(); await Task.CompletedTask;
#else

        // Called after local WM_PAINT preparation. The coordinator validates
        // this epoch; Ready alone proves neither cloak success nor visible input.
        var state = Presentation;
        if (client == null || state?.Phase != PanelFrontendPhase.Preparing || readyEpoch == state.Epoch) return;
        readyEpoch = state.Epoch;
        try
        {
            Require(await client.SendAsync(PanelOperation.Frontend, frontend: new(PanelFrontendAction.Ready, state.Epoch, Contract: PanelProtocol.FrontendContract)).ConfigureAwait(false), PanelOutcome.Applied);
        }
        catch (Exception error) { Status = error.Message; Changed?.Invoke(); }
    
#endif
}

    private async Task YieldAsync(PanelFrontendState state)
    {
        // Keep the old lease while accepted edits/trials settle. Yielded carries
        // editor continuity only; the destination must not replay device writes.
        if (client == null || yieldEpoch == state.Epoch) return;
        yieldEpoch = state.Epoch;
        try
        {
            if(refreshTrial!=null)await CompleteRefreshAsync(false).ConfigureAwait(false);
            while (Busy && connected) await Task.Delay(20).ConfigureAwait(false);
            if (!connected || Presentation is not { Phase: PanelFrontendPhase.Yielding } current || current.Epoch != state.Epoch) return;
#if !VISUAL_BOUNDARY_CANDIDATE
            if(PrepareYield is {} prepare)await prepare(state.Epoch).ConfigureAwait(false);
#endif
            if(!connected||Presentation?.Phase!=PanelFrontendPhase.Yielding||Presentation.Epoch!=state.Epoch)return;
#if VISUAL_BOUNDARY_CANDIDATE
            VisualAllowCoreForeground?.Invoke();
#endif
            Require(await client.SendAsync(PanelOperation.Frontend, draft: draft with { Compact = true },
                frontend: new(PanelFrontendAction.Yielded, state.Epoch)).ConfigureAwait(false), PanelOutcome.Applied);
        }
        catch (Exception error) { Status = error.Message; Changed?.Invoke(); }
    }

    internal async Task SwitchAsync(PanelWakeTarget target, string? page = null)
    {
        var state=Presentation;
        bool cancel=state?.Phase==PanelFrontendPhase.Yielding&&target==PanelWakeTarget.Mini;
        if (client == null || closing || state==null || state.Phase!=PanelFrontendPhase.Active&&!cancel) return;
        if (page != null) draft = draft with { View = new(page, "keyboard", "overview", true) };
#if VISUAL_BOUNDARY_CANDIDATE
        VisualAllowCoreForeground?.Invoke();
        if(page==null&&target is PanelWakeTarget.Full or PanelWakeTarget.Mini&&
            VisualReverse?.Invoke(target==PanelWakeTarget.Mini)==true)return;
#endif
        try
        {
            Require(await client.SendAsync(PanelOperation.Frontend,
                frontend: new(PanelFrontendAction.Switch, state.Epoch, target)).ConfigureAwait(false), PanelOutcome.Applied);
        }
        catch (Exception error) { Status = error.Message; Changed?.Invoke(); }
    }

    private async Task PublishDemandAsync()
    {
        if (client == null) return;
        try
        {
            var demand = !Snapshot.Ready?PanelPresentationDemand.Hidden:VisibleDemand.Gpu ? PanelPresentationDemand.MiniGpu : PanelPresentationDemand.Mini;
            Require(await client.SendAsync(PanelOperation.PresentationDemand, demand: demand).ConfigureAwait(false), PanelOutcome.Applied);
        }
        catch (Exception error) { if (connected && !closing) { Status = error.Message; Changed?.Invoke(); } }
    }

    internal async Task RequestCloseAsync(long? expectedEpoch=null,long? expectedLease=null,Func<Task<bool>>? confirmDetach=null)
    {
        if(closing)return;
        long lease=expectedLease??Presentation?.Lease??0;
        closing=true;Changed?.Invoke();ReleaseSensors();
        try
        {
            if(refreshTrial!=null)await CompleteRefreshAsync(false).ConfigureAwait(false);
            while(Busy&&(client==null||connected))await Task.Delay(20).ConfigureAwait(false);
            if(client!=null&&connected&&Presentation?.Phase is PanelFrontendPhase.Active or PanelFrontendPhase.Yielding)
            {
#if VISUAL_BOUNDARY_CANDIDATE
                await client.Visual.WaitForBusinessAsync(PanelOperation.Detach,lease).ConfigureAwait(false);
#endif
                if(expectedEpoch.HasValue&&(Presentation?.Epoch!=expectedEpoch||Presentation.Lease!=lease))
                    throw new IOException("失焦藏盘的原世代已结束，未提交 Detach。");
                // PanelClient invokes this local-only owner confirmation only
                // after it holds requestGate, immediately before request creation/write.
                Require(await client.SendAsync(PanelOperation.Detach,draft:draft with {Compact=true},
                    observedWake:wake,expectedFrontendLease:lease,expectedFrontendEpoch:expectedEpoch,localSendConfirmation:confirmDetach).ConfigureAwait(false),PanelOutcome.Detached);
            }
            ExitRequested=true;
        }
        catch(Exception error)
        {
            Status="藏盘交接未完成："+error.Message;
            RecordFailure("mini.detach",error); // One failed intent is terminal; no blind resend.
        }
        finally
        {
            if(!ExitRequested)
            {
                closing=false;
                if(connected&&Presentation?.Phase==PanelFrontendPhase.Active){QueueSensors();_=PublishDemandAsync();}
            }
            Changed?.Invoke();
        }
    }

    private static void Require(PanelFrame reply, PanelOutcome expected)
    { if (reply.Outcome != expected) throw new IOException(reply.Message ?? "后台未确认操作。"); }
    private void Disconnected()
    {
        connected=false; Status="后台已断开，未确认结果保持未知。";ExitRequested=true;
#if VISUAL_BOUNDARY_CANDIDATE
        VisualDisconnected?.Invoke();
#endif
        Changed?.Invoke();
    }
#if VISUAL_BOUNDARY_CANDIDATE
    internal void DispatchVisualDisconnected()=>Disconnected();
#endif
    public void Dispose()
    {
        ReleaseSensors();
        projection?.Dispose();
        if (client == null) return;
        connected = false;
#if VISUAL_BOUNDARY_CANDIDATE
        if(visualNotices!=null){client.VisualNotice-=visualNotices.Post;visualNotices.Dispose();}
        if(visualDisconnectHandler!=null)client.Disconnected-=visualDisconnectHandler;
#else
        client.Notice -= ApplyNotice;
#endif
        client.Disconnected -= Disconnected; client.Dispose();
    }
}
