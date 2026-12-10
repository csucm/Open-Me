#if VISUAL_BOUNDARY_CANDIDATE
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;
using OpenRevo.Frontend;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
    private OwnWindowGeometry? visualOwn;
    private ResidentOwnWindowSession? visualWindow;
    private Microsoft.UI.Dispatching.DispatcherQueueTimer? visualTimer;
    private long visualLayoutContext, visualReadyWork, visualBusinessEpoch, visualBusinessLease, visualForegroundAttemptLease;
    private PanelWakeTarget? pendingVisualRaiseTarget;
    private long pendingVisualRaiseLease;
    private long visualLoggedEdgeState;
    private int visualEdgeFrames;
    private bool visualReadyScheduled, visualRenderingHooked, visualStepQueued;
    private Action? completeVisualPreparationWithoutMotion;

    private static bool PanelMotionEnabled() => MotionDesign.Enabled && OwnWindowGeometry.SystemMotionEnabled();

    private void ReleaseVisualPreparationIfMotionOff()
    {
        if (!PanelMotionEnabled()) completeVisualPreparationWithoutMotion?.Invoke();
    }
    private int visualFatal;
    private uint visualObservedDpi;
    private void FailVisualResident(Exception error)
    {
        if(Interlocked.Exchange(ref visualFatal,1)!=0)return;
        residentClient?.Dispose(); // Dispose does not raise Disconnected.
        DiagnosticLog.Failure("resident.visual",error);
        if(!DispatcherQueue.TryEnqueue(CloseResidentPanel))
            DiagnosticLog.Failure("resident.visual.close-unobserved",new IOException("UI dispatcher rejected close.",error));
    }
    internal void PrepareVisualContentSurface()=>visualOwn!.PrepareContentSurface();
    private void AttachVisualResident()
    {
        visualOwn=new(captionWindow);
        if(!visualOwn.SystemTransitionsDisabled)
            DiagnosticLog.Record("resident.visual.dwm-transitions-not-disabled");
        visualObservedDpi=visualOwn.Read().Dpi;
        visualWindow=new(residentClient!,visualOwn,
            PanelMotionEnabled, FailVisualResident, action=>DispatcherQueue.TryEnqueue(()=>action()));
        visualOwn.MotionPreferenceChanged += ReleaseVisualPreparationIfMotionOff;
        residentNotices=new(action=>DispatcherQueue.TryEnqueue(()=>action()),
            (PanelWireFrame frame)=>ApplyVisualNotice(frame),FailVisualResident);
        residentClient!.VisualNotice+=residentNotices.Post;
        residentClient.Disconnected+=()=>DispatcherQueue.TryEnqueue(()=>{
            DiagnosticLog.Failure("resident.panel.disconnected",
                residentClient.LastDisconnectError??new IOException("Resident pipe disconnected without exception."));
            visualWindow.Disconnect();CloseResidentPanel();
        });
        visualTimer=DispatcherQueue.CreateTimer();
        visualTimer.Interval=TimeSpan.FromMilliseconds(8);
        visualTimer.Tick+=(_,_)=> StepVisualTransition();
        root.LayoutUpdated+=(_,_)=> {
            if(root.IsLoaded&&root.ActualWidth>0&&root.ActualHeight>0&&page.Children.Count>0&&page.ActualHeight>0)
            {
                visualLayoutContext=residentClient.Visual.Context.ContextSeq;
                if(!visualWindow.LocalContentReady)_=PrepareVisualContentAsync();
            }
        };
        root.ActualThemeChanged+=(_,_)=>VisualExternalChanged(true);

        AppWindow.Changed+=(_,args)=> {
            if(visualWindow.Playing)SyncVisualFramePump();
            if (!visualWindow.Playing && residentClient.Visual.Adopted?.Presentation.Phase == PanelFrontendPhase.Active)
            {
                if ((args.DidVisibilityChange || args.DidPresenterChange) && !visualOwn.IsCorrelatedOwnCallback)
                    RecordVisualWindowState("resident.visual.active-window-changed");
                else if (args.DidZOrderChange && PaintRoute is ("display" or "color"))
                    RecordVisualWindowState("resident.visual.color-z-order-changed", zOrderAtBottom: args.IsZOrderAtBottom);
            }
        };
        Activated+=(_,args)=> {
            residentActivated=args.WindowActivationState!=WindowActivationState.Deactivated;
            // Expected hiding of an outgoing tail is not an external focus loss.
            bool tail=residentClient.Visual.Adopted?.Presentation.Phase is
                PanelFrontendPhase.Parked or PanelFrontendPhase.Retiring;
            if(!residentActivated&&tail&&!AppWindow.IsVisible)return;
            if(!residentActivated&&residentClient.Visual.Adopted?.Presentation.Phase==PanelFrontendPhase.Active)
                RecordVisualWindowState("resident.visual.active-focus-lost");
            if(!residentActivated&&CanAutoHideResident())
                DispatcherQueue.TryEnqueue(()=>{if(!residentActivated&&CanAutoHideResident())HideToTray();});
        };
        Closed+=(_,_)=>{
            visualOwn.MotionPreferenceChanged -= ReleaseVisualPreparationIfMotionOff;
            UnhookVisualRendering();visualTimer.Stop();residentClient.VisualNotice-=residentNotices.Post;residentNotices.Dispose();visualWindow.Dispose();
        };
        residentClient.StartReader();
        visualWindow.Register();
    }
    private void ApplyVisualNotice(PanelWireFrame incoming)
    {
        if(closed||residentDetaching||Volatile.Read(ref visualFatal)!=0)return;
        switch(incoming)
        {
            case ContextWireFrame context:
                if(!residentClient!.Visual.Adopt(context.Frame))return;
                // Context owns editor/template content even at equal Snapshot Revision.
                RestoreResidentDraft(context.Frame.Draft,residentClient.Presentation.Target);
                ApplyResidentSnapshot(context.Frame.Snapshot);
                Render();
                visualLayoutContext=0;
                root.InvalidateArrange();
                _=PrepareVisualContentAsync();
                break;
            case AtomicWireFrame atomic:
                residentClient!.Visual.Adopt(atomic.Frame);
                bool wasPlaying=visualWindow!.Playing;
                visualWindow.ApplyAuthority(atomic.Frame);
                RecordVisualEdge(atomic.Frame,wasPlaying);
                SyncVisualFramePump();
                ApplyVisualPhase(atomic.Frame);
                break;
            case BusinessWireFrame business:
                var frame=business.Frame;
                if(frame.Snapshot is {} snapshot)
                {
                    bool changed=residentSnapshot!=null&&PanelVisualState.ContentDependenciesChanged(residentSnapshot,snapshot);
                    ApplyResidentSnapshot(snapshot);
                    if(changed)VisualExternalChanged(true);
                }
                if (frame.Kind == PanelFrameKind.Raise)
                {
                    // Detach must acknowledge wakes this window has already observed.
                    // The detach guard above leaves later wakes for Core to deliver.
                    residentWake = frame.Wake!.Value;
                    if (ResidentFrontendActive)
                    {
                        if (visualWindow!.Playing)
                        {
                            pendingVisualRaiseTarget = frame.WakeTarget;
                            pendingVisualRaiseLease = residentClient!.Visual.Adopted?.Presentation.Lease ?? 0;
                        }
                        else RaiseResidentPanel(frame.WakeTarget);
                    }
                }
                if(frame.Destination is {} destination)PresentResidentPluginNavigation(destination);
                if(frame.Kind==PanelFrameKind.TrayNotice)_=ShowResidentTrayNoticeAsync(frame.Message!);
                break;
        }
    }
    private void ApplyVisualPhase(PresentationAtomic atomic)
    {
        var state=atomic.Presentation;
        if(residentClient!.Visual.Authority?.StateSeq!=atomic.StateSeq)return;
        ObserveResidentLifecycleAuthority(state);
        if(state.Phase==PanelFrontendPhase.Preparing)
        {
            pendingVisualRaiseTarget=null; pendingVisualRaiseLease=0;
            residentFirstFrameReady=false;
            _=PrepareVisualContentAsync();
        }
        else if(state.Phase==PanelFrontendPhase.Active)
        {
            if(!residentClient!.Visual.ActivationReady)return;
            residentActiveEpoch=state.Epoch; residentActiveLease=state.Lease;
            residentFirstFrameReady=true;
            // The HWND can take foreground on its first input-capable incoming
            // frame. Business activation and route-changing raises still settle first.
            TryClaimVisualForeground();
            TryActivateVisualBusiness();
            TryFlushPendingVisualRaise();
        }
        else if(state.Phase==PanelFrontendPhase.Yielding)
        {
            pendingVisualRaiseTarget=null; pendingVisualRaiseLease=0;
            if(residentYieldEpoch==state.Epoch)return;
            residentYieldEpoch=state.Epoch; _=YieldVisualFrontendAsync(state);
        }
        else
        {
            pendingVisualRaiseTarget=null; pendingVisualRaiseLease=0;
            residentFirstFrameReady=false; timer.Stop();
            residentSensors?.Dispose();residentSensors=null;
            residentSentDemand=PanelPresentationDemand.Hidden;
            if(state.Phase==PanelFrontendPhase.Retiring)
            {
                if(!visualWindow!.Playing&&!visualWindow.PendingWork)CloseResidentPanel();
                else visualTimer!.Start();
            }
        }
    }
    private async Task YieldVisualFrontendAsync(PanelFrontendState state)
    {
        try
        {
            if(displayBusy&&paintDialog!=null)paintDialog.IsOpen=false;
            if(state.Target==PanelWakeTarget.Mini&&miniDraft!=null&&!await CanLeaveMiniEditor())
            {
                await ContinueResidentSwitchAsync(state.Epoch,PanelWakeTarget.Full);return;
            }
            await SettleFrontendEditsAsync();
            if(closed||residentClient!.Presentation is not {Phase:PanelFrontendPhase.Yielding} current||current.Epoch!=state.Epoch)return;
            OwnWindowGeometry.AllowCoreForeground(captionWindow,residentClient.CoreProcessId);
            RequireResidentResult(await residentClient.SendAsync(PanelOperation.Frontend,draft:CaptureFrontendDraft(),
                frontend:new(PanelFrontendAction.Yielded,state.Epoch)),PanelOutcome.Applied);
        }
        catch(Exception e){if(!closed)DiagnosticLog.Failure("resident.visual.yield",e);}
    }
    private async Task PrepareVisualContentAsync()
    {
        if(closed||visualWindow==null||visualReadyScheduled||paintRenderPending)return;
        visualReadyScheduled=true;
        long work=++visualReadyWork;
        var state=residentClient!.Visual;
        long context=state.Context.ContextSeq,observation=state.Observation;
        bool preparationTurn = await NextVisualPreparationTurnAsync();
        visualReadyScheduled=false;
        if(closed||!preparationTurn||work!=visualReadyWork)return;
        if(state.Context.ContextSeq!=context||state.Observation!=observation)
        {_=PrepareVisualContentAsync();return;}
        var geometry=visualOwn!.Read();
        bool ready=state.Context.ContextSeq==context&&root.IsLoaded&&root.XamlRoot!=null&&
            visualLayoutContext==context&&root.ActualWidth>0&&root.ActualHeight>0&&
            page.Children.Count>0&&page.ActualWidth>0&&page.ActualHeight>0&&
            geometry.Content.Width>0&&geometry.Content.Height>0&&!geometry.Iconic;
        visualWindow.ContentReady(context,observation,ready);
        residentFirstFrameReady=ready&&state.ActivationReady;
        if(ready&&Application.Current is App app)app.RecordResidentPanelPhase("logical-content-ready-not-present");
        if(state.Adopted is {} adopted&&state.ActivationReady)ApplyVisualPhase(adopted);
    }
    private Task<bool> NextVisualPreparationTurnAsync()
    {
        var completion = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        if (!PanelMotionEnabled())
        {
            // A transparent, static target can finish layout without producing a composition tick.
            // The owner still checks the current context, arranged content and window geometry.
            if (!DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low,
                () => completion.TrySetResult(true))) completion.TrySetResult(false);
            return completion.Task;
        }

        EventHandler<object>? rendering = null;
        Windows.Foundation.TypedEventHandler<object, WindowEventArgs>? closing = null;
        void Complete(bool prepared)
        {
            CompositionTarget.Rendering -= rendering;
            Closed -= closing;
            completeVisualPreparationWithoutMotion = null;
            completion.TrySetResult(prepared);
        }
        rendering = (_, _) => Complete(true);
        closing = (_, _) => Complete(false);
        completeVisualPreparationWithoutMotion = () => Complete(true);
        CompositionTarget.Rendering += rendering;
        Closed += closing;
        return completion.Task;
    }
    private bool ObserveVisualWindowChange(bool contentInvalidated)
    {
        if(visualOwn==null||visualWindow==null)return false;
        bool expected=visualOwn.IsCorrelatedOwnCallback;
        uint dpi=visualOwn.Read().Dpi;
        bool dpiChanged=dpi!=visualObservedDpi;
        visualObservedDpi=dpi;
        if(!expected)
        {
            if(visualWindow.Playing)
                DiagnosticLog.Record("resident.visual.abort-trigger",new System.Text.Json.Nodes.JsonObject
                {
                    ["phase"]=residentClient!.Visual.Adopted?.Presentation.Phase.ToString(),
                    ["contentInvalidated"]=contentInvalidated,["dpiChanged"]=dpiChanged,
                    ["diff"]=visualOwn.DescribeMismatch()
                });
            VisualExternalChanged(contentInvalidated||dpiChanged);
        }
        return expected;
    }
    private void VisualExternalChanged(bool contentInvalidated)
    {
        if(visualWindow==null||closed)return;
        visualWindow.Observe(contentInvalidated);
        ReleaseVisualPreparationIfMotionOff();
        if(contentInvalidated){visualLayoutContext=0;root.InvalidateArrange();_=PrepareVisualContentAsync();}
    }
    private void StepVisualTransition()
    {
        if(closed||visualWindow==null)return;
        bool wasPlaying=visualWindow.Playing;
        visualWindow.Tick();
        if(wasPlaying)visualEdgeFrames++;
        TryClaimVisualForeground();
        if(wasPlaying&&!visualWindow.Playing)
            RecordVisualWindowState("resident.visual.edge.ended",visualEdgeFrames);
        bool refreshed=TryActivateVisualBusiness();
        TryFlushPendingVisualRaise();
        if(!refreshed&&wasPlaying&&!visualWindow.Playing&&residentClient!.Visual.Adopted?.Presentation.Phase==PanelFrontendPhase.Active)
            RefreshPaintedState();
        if(residentClient!.Visual.Adopted?.Presentation.Phase==PanelFrontendPhase.Retiring&&
            !visualWindow.Playing&&!visualWindow.PendingWork&&visualOwn!.Hidden)
        {CloseResidentPanel();return;}
        SyncVisualFramePump();
    }
    private void OnVisualFrameRendering(object? sender,object args)
    {
        if(closed||visualStepQueued||visualWindow?.Playing!=true)return;
        visualStepQueued=true;
        if(!DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.High,()=>
        {
            visualStepQueued=false;
            StepVisualTransition();
        }))visualStepQueued=false;
    }
    private void SyncVisualFramePump()
    {
        if(closed||visualWindow==null||visualTimer==null)return;
        bool playing=visualWindow.Playing;
        if(playing&&!visualRenderingHooked){CompositionTarget.Rendering+=OnVisualFrameRendering;visualRenderingHooked=true;}
        else if(!playing&&visualRenderingHooked)UnhookVisualRendering();
        bool keepTimer=playing||visualWindow.PendingWork||
            residentClient!.Visual.Adopted?.Presentation.Phase==PanelFrontendPhase.Retiring;
        if(keepTimer&&!visualTimer.IsRunning)visualTimer.Start();
        else if(!keepTimer&&visualTimer.IsRunning)visualTimer.Stop();
    }
    private void UnhookVisualRendering()
    {
        if(!visualRenderingHooked)return;
        CompositionTarget.Rendering-=OnVisualFrameRendering;
        visualRenderingHooked=false;
    }
    private void TryClaimVisualForeground()
    {
        if(closed||visualWindow==null||visualOwn==null)return;
        var visual=residentClient!.Visual;
        if(!visual.ActivationReady||visual.Adopted is not {Presentation:{Phase:PanelFrontendPhase.Active,Lease:>0}} active)return;
        if(visualForegroundAttemptLease==active.Presentation.Lease)return;
        bool incoming=visualWindow.Playing;
        if(incoming&&active.Visual is not BeginEdge {TargetMini:false})return;
        const long wsExTransparent=0x20, wsExNoActivate=0x08000000;
        var window=visualOwn.Read();
        if(!window.Visible||window.Iconic||(window.ExtendedStyle&(wsExTransparent|wsExNoActivate))!=0)return;
        visualForegroundAttemptLease=active.Presentation.Lease;
        bool alreadyForeground=visualOwn.IsOwnForeground;
        bool? requested=alreadyForeground?null:SetForegroundWindow(captionWindow);
        bool foreground=visualOwn.IsOwnForeground;
        DiagnosticLog.Record("resident.visual.foreground-attempt", new JsonObject
        {
            ["lease"]=active.Presentation.Lease, ["renderSeq"]=active.Visual.RenderSequence,
            ["duringIncoming"]=incoming, ["alreadyForeground"]=alreadyForeground,
            ["nativeAccepted"]=requested, ["foreground"]=foreground
        });
    }
    private bool TryActivateVisualBusiness()
    {
        if(closed||visualWindow==null||visualOwn==null||visualWindow.Playing||visualOwn.Hidden)return false;
        var visual=residentClient!.Visual;
        if(!visual.ActivationReady||visual.Adopted is not {Presentation:{Phase:PanelFrontendPhase.Active,Lease:>0}} active)return false;
        var state=active.Presentation;
        if(visualBusinessEpoch==state.Epoch&&visualBusinessLease==state.Lease)return false;
        visualBusinessEpoch=state.Epoch; visualBusinessLease=state.Lease;
        residentSentDemand=PanelPresentationDemand.Hidden;
        RefreshResidentReads(residentSnapshot,becameReady:true);
        PublishResidentDemand(); SyncResidentPluginPage(); RefreshPaintedState();
        _ = PrepareAutomaticUpdateAsync();
        return true;
    }

    private void RecordVisualWindowState(string eventName, int? frames = null, bool? zOrderAtBottom = null)
    {
        if (closed || visualOwn == null || residentClient == null) return;
        try
        {
            var window = visualOwn.Read();
            var authority = residentClient.Visual.Adopted;
            const uint dwmwaCloaked = 14, lwaAlpha = 2;
            int? cloak = ReadVisualDwmAttribute(captionWindow, dwmwaCloaked, out int cloakFlags, sizeof(int)) == 0
                ? cloakFlags : null;
            int? opacity = GetLayeredWindowAttributes(captionWindow, out _, out byte alpha, out uint flags) && (flags & lwaAlpha) != 0
                ? alpha : null;
            DiagnosticLog.Record(eventName, new JsonObject
            {
                ["phase"] = authority?.Presentation.Phase.ToString(),
                ["epoch"] = authority?.Presentation.Epoch,
                ["lease"] = authority?.Presentation.Lease,
                ["renderSeq"] = authority?.Visual.RenderSequence,
                ["frames"] = frames, ["hidden"] = !window.Visible,
                ["minimized"] = window.Iconic, ["foreground"] = visualOwn.IsOwnForeground,
                ["cloak"] = cloak, ["layeredAlpha"] = opacity, ["zOrderAtBottom"] = zOrderAtBottom
            });
        }
        catch (IOException error) { DiagnosticLog.Failure("resident.visual.window-state-unavailable", error, throttle: true); }
    }

    [DllImport("dwmapi.dll", EntryPoint = "DwmGetWindowAttribute")]
    private static extern int ReadVisualDwmAttribute(nint hwnd, uint attribute, out int value, int size);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetLayeredWindowAttributes(nint hwnd, out uint key, out byte alpha, out uint flags);
    private void TryFlushPendingVisualRaise()
    {
        if(closed||visualWindow==null||visualOwn==null||visualWindow.Playing||pendingVisualRaiseTarget is not {} target)return;
        var visual=residentClient!.Visual;
        var adopted=visual.Adopted?.Presentation;
        if(adopted==null||adopted.Phase!=PanelFrontendPhase.Active||adopted.Lease!=pendingVisualRaiseLease)
        {pendingVisualRaiseTarget=null;pendingVisualRaiseLease=0;return;}
        if(!visual.ActivationReady||visualOwn.Hidden)return;
        pendingVisualRaiseTarget=null; pendingVisualRaiseLease=0;
        // A Full wake carried through its incoming edge shares that edge's
        // single native activation, even when Windows denied it.
        if(target==PanelWakeTarget.Full&&!mini&&(visualOwn.IsOwnForeground||visualForegroundAttemptLease==adopted.Lease)&&
            AppWindow.Presenter is not Microsoft.UI.Windowing.OverlappedPresenter{State:Microsoft.UI.Windowing.OverlappedPresenterState.Minimized})
        {
            if(residentFirstFrameReady)_=PrepareAutomaticUpdateAsync();
            return;
        }
        RaiseResidentPanel(target);
    }
    private void RecordVisualEdge(PresentationAtomic atomic,bool wasPlaying)
    {
        if(atomic.Visual is not (BeginEdge or HoldEdge)&&!wasPlaying)return;
        if(visualLoggedEdgeState==atomic.StateSeq)return;
        visualLoggedEdgeState=atomic.StateSeq;
        if(atomic.Visual is BeginEdge or HoldEdge)visualEdgeFrames=visualWindow!.Playing?1:0;
        double? lagMs=atomic.Visual is BeginEdge b&&b.QpcFrequency>0
            ?Math.Round((Stopwatch.GetTimestamp()-b.QpcStart)*1000d/b.QpcFrequency,1):null;
        DiagnosticLog.Record("resident.visual.edge",new System.Text.Json.Nodes.JsonObject
        {
            ["phase"]=atomic.Presentation.Phase.ToString(),["visual"]=atomic.Visual.GetType().Name,
            ["renderSeq"]=atomic.Visual.RenderSequence,["playing"]=visualWindow!.Playing,
            ["localReady"]=visualWindow.LocalContentReady,["motionReady"]=residentClient!.Visual.MotionReady,
            ["lagMs"]=lagMs
        });
    }
    private bool TryVisualReverse(PanelWakeTarget target)
    {
        if(target is not (PanelWakeTarget.Full or PanelWakeTarget.Mini))return false;
        return visualWindow?.TryReverse(target==PanelWakeTarget.Mini)==true;
    }
}
#endif

