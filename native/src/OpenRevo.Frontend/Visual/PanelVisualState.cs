#if VISUAL_BOUNDARY_CANDIDATE
using System.Diagnostics;

namespace OpenRevo.ResidentProtocol;

// Connection authority is received by the sole reader; readiness is adopted on
// the local UI thread after all preceding Snapshot/Context barriers.
public sealed class PanelVisualState
{
    private readonly object gate = new();
    private long stateSeq, contextReceived, observation, geometrySeq = 1, pendingReverse;
    private PresentationAtomic? received, adopted;
    private PresentationContext context;
    private bool localReady, failed, motion;
    private long preparedObservation = -1, activatedLease;
    public VisualAttached Attached { get; }
    public PanelVisualState(VisualAttached attached)
    {
        if (!attached.Valid) throw new InvalidDataException("Invalid visual attachment.");
        Attached = attached;
        contextReceived = attached.ContextSeq;
        context = new(15, 8, attached.ConnectionGeneration, attached.Presentation.Epoch,
            attached.ContextSeq, attached.Snapshot, attached.Draft);
    }
    public long ConnectionGeneration => Attached.ConnectionGeneration;
    public long Observation { get { lock (gate) return observation; } }
    public long GeometrySequence { get { lock (gate) return geometrySeq; } }
    public PresentationAtomic? Authority { get { lock (gate) return received; } }
    public PresentationAtomic? Adopted { get { lock (gate) return adopted; } }
    public PresentationContext Context { get { lock (gate) return context; } }
    public bool MotionEnabled { get { lock (gate) return motion; } }
    public bool HasLocalContent { get { lock(gate)return localReady; } }
    public static bool ContentDependenciesChanged(PanelSnapshot prior,PanelSnapshot next) =>
        prior.Ready!=next.Ready||prior.Active!=next.Active||
        prior.Display.Active!=next.Display.Active||prior.Display.Device!=next.Display.Device||
        prior.Display.Panel!=next.Display.Panel||prior.Preferences.Theme!=next.Preferences.Theme||
        !prior.Layouts.Mini.Top.SequenceEqual(next.Layouts.Mini.Top)||
        !prior.Layouts.Mini.Quick.SequenceEqual(next.Layouts.Mini.Quick)||
        !prior.Layouts.Overview.SequenceEqual(next.Layouts.Overview)||
        !((prior.Theme?.Colors??[]).SequenceEqual(next.Theme?.Colors??[]));
    private bool PreparedBindingCurrent => adopted is {WindowStatus:WindowStatus.ContentPrepared} a &&
        a.PreparedContextSeq==context.ContextSeq && a.GeometrySeq==geometrySeq;
    public bool MotionReady {get{lock(gate)return !failed&&localReady&&PreparedBindingCurrent;}}
    public bool ActivationReady
    {
        get {
            lock(gate)
            {
                if(failed||!localReady||adopted==null||adopted.StateSeq!=received?.StateSeq||
                    adopted.Presentation is not {Phase:PanelFrontendPhase.Active,Lease:>0} owner||
                    adopted.WindowStatus==WindowStatus.Revoked)return false;
                if(PreparedBindingCurrent)activatedLease=owner.Lease;
                // Registered/0 echo invalidates transition qualification, not
                // an already adopted same-lease Active window or its input.
                return activatedLease==owner.Lease;
            }
        }
    }
    // An activated window keeps its last presentation while yielding input.
    // The subsequent render edge owns the fade; terminal authority owns hiding.
    public bool RetainsActiveWindow
    {
        get { lock(gate)return !failed&&adopted?.StateSeq==received?.StateSeq&&
            adopted is {WindowStatus:not WindowStatus.Revoked,
                Presentation:{Phase:PanelFrontendPhase.Active or PanelFrontendPhase.Yielding,Lease:>0}} a&&
            activatedLease==a.Presentation.Lease; }
    }
    // Input continuity belongs to an already activated, current active lease.
    // It is separate from preparation and from CanSendBusiness admission.
    public bool InputReady
    {
        get
        {
            lock(gate)
            {
                if(ActivationReady)return true;
                // Receiving a same-lease Active echo before UI adoption may hold
                // business sends, but cannot revoke an existing local gesture.
                // No first activation, new epoch/lease, Revoked or failure qualifies.
                return !failed&&adopted is {WindowStatus:not WindowStatus.Revoked,
                    Presentation:{Phase:PanelFrontendPhase.Active,Lease:>0}} local&&
                    received is {WindowStatus:not WindowStatus.Revoked,
                    Presentation:{Phase:PanelFrontendPhase.Active,Lease:>0}} current&&
                    activatedLease==local.Presentation.Lease&&
                    current.Presentation.Lease==local.Presentation.Lease&&
                    current.Presentation.Epoch==local.Presentation.Epoch;
            }
        }
    }
    private TaskCompletionSource businessChanged = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private void SignalBusinessChanged()
    {
        var previous=businessChanged;
        businessChanged=new(TaskCreationOptions.RunContinuationsAsynchronously);
        previous.TrySetResult();
    }
    public async Task WaitForBusinessAsync(PanelOperation operation,long lease)
    {
        while(true)
        {
            Task changed;
            lock(gate)
            {
                var current=received;
                if(failed||current==null||current.WindowStatus==WindowStatus.Revoked||
                    current.Presentation.Lease!=lease||lease<=0||
                    current.Presentation.Phase is not (PanelFrontendPhase.Active or PanelFrontendPhase.Yielding))
                    throw new IOException("Frontend authority ended; queued intent was not sent.");
                if(CanSendBusiness(operation))return;
                changed=businessChanged.Task;
            }
            // Authority/content adoption signals this; no readiness polling or focus timer.
            await changed.ConfigureAwait(false);
        }
    }
    public bool ApplyIfCurrent(long sequence,Action apply)
    {
        lock(gate)
        {
            if(received?.StateSeq!=sequence||adopted?.StateSeq!=sequence)return false;
            apply();return true;
        }
    }
    public void Receive(PresentationAtomic next)
    {
        lock (gate)
        {
            var previous = received?.Presentation ?? Attached.Presentation;
            if (!next.Valid || next.ConnectionGeneration != ConnectionGeneration ||
                next.StateSeq <= stateSeq || next.Presentation.Role != previous.Role ||
                next.Presentation.Epoch < previous.Epoch ||
                next.Presentation.Lease > 0 && next.Presentation.Lease < previous.Lease)
                throw new InvalidDataException("Visual authority identity/order mismatch.");
            received = next; stateSeq = next.StateSeq; SignalBusinessChanged();
            if (pendingReverse != next.Visual.RenderSequence) pendingReverse = 0;
        }
    }
    public void Receive(PresentationContext next)
    {
        lock (gate)
        {
            if (!next.Valid || next.ConnectionGeneration != ConnectionGeneration ||
                next.ContextSeq <= contextReceived)
                throw new InvalidDataException("Context identity/order mismatch.");
            contextReceived = next.ContextSeq;
        }
    }
    public void Adopt(PresentationAtomic next)
    {
        lock (gate)
        {
            if (adopted != null && next.StateSeq <= adopted.StateSeq) return;
            long previousEpoch = adopted?.Presentation.Epoch ?? Attached.Presentation.Epoch;
            adopted = next;
            if (next.Presentation.Phase == PanelFrontendPhase.Preparing && next.Presentation.Epoch != previousEpoch)
                preparedObservation = -1;
            else if (localReady && next.WindowStatus == WindowStatus.ContentPrepared &&
                next.PreparedContextSeq == context.ContextSeq && next.GeometrySeq == geometrySeq)
                preparedObservation = observation;
            if(received?.StateSeq==next.StateSeq)failed=false;
            if(next.WindowStatus==WindowStatus.Revoked||next.Presentation.Lease==0)activatedLease=0;
            // Registered/PreparedContext=0 removes the server binding only.
            // The adopted Context/ReadyKey and an actual local layout remain.
            if (next.Presentation.Phase != PanelFrontendPhase.Active) failed = false;
            SignalBusinessChanged();
        }
    }
    public bool Adopt(PresentationContext next)
    {
        lock(gate)
        {
            if(next.Epoch<(adopted?.Presentation.Epoch??Attached.Presentation.Epoch))return false;
            context=next; localReady=false;preparedObservation=-1;++observation;SignalBusinessChanged();return true;
        }
    }
    public long ObserveGeometry(bool enabled, bool contentInvalidated)
    {
        lock (gate)
        {
            motion = enabled; ++observation; ++geometrySeq; preparedObservation = -1;
            if (contentInvalidated) localReady = false;
            pendingReverse = 0;
            return observation;
        }
    }
    public void SetInitialMotion(bool enabled) { lock (gate) { motion = enabled; ++observation; } }
    public bool MarkContentReady(long contextSeq, long expectedObservation, bool actualReady)
    {
        lock (gate)
        {
            if (context.ContextSeq != contextSeq || observation != expectedObservation || !actualReady) return false;
            localReady = true; SignalBusinessChanged(); return true;
        }
    }
    public bool CanPrepare(long contextSeq, long geom, long epoch, long expectedObservation)
    {
        lock (gate)
        {
            var state = adopted?.Presentation ?? Attached.Presentation;
            return !failed && localReady && contextSeq == context.ContextSeq &&
                geom == geometrySeq && observation == expectedObservation &&
                state.Epoch == epoch && (state.Phase!=PanelFrontendPhase.Preparing || context.Epoch==epoch) &&
                state.Phase is
                    PanelFrontendPhase.Preparing or PanelFrontendPhase.Active or PanelFrontendPhase.Yielding;
        }
    }
    public VisualControl? BuildPrepared(PresentationAtomic expected,long contextSeq,long geom,
        long obs,bool enabled,long control)
    {
        lock(gate)
        {
            if(received?.StateSeq!=expected.StateSeq||adopted?.StateSeq!=expected.StateSeq||
                adopted.RegistrationId!=expected.RegistrationId||motion!=enabled||
                !CanPrepare(contextSeq,geom,expected.Presentation.Epoch,obs))return null;
            return new ContentPreparedControl(1,ConnectionGeneration,control,expected.Presentation.Epoch,
                VisualAction.ContentPrepared,Stopwatch.GetTimestamp(),new(expected.RegistrationId,geom,contextSeq,enabled));
        }
    }
    public bool IsCurrent(long sequence,long epoch,long renderSequence)
    {
        lock(gate)return received?.StateSeq==sequence&&adopted?.StateSeq==sequence&&
            adopted.Presentation.Epoch==epoch&&adopted.Visual.RenderSequence==renderSequence;
    }
    public bool NeedsPrepared { get { lock (gate) return preparedObservation != observation; } }
    public void PreparedWritten(long expectedObservation)
    { lock (gate) if (observation == expectedObservation) preparedObservation = observation; }
    public bool TryReverse(long sequence)
    {
        lock (gate)
        {
            if (failed || !motion || pendingReverse != 0 || received != adopted ||
                adopted?.Presentation.Phase is not (PanelFrontendPhase.Active or PanelFrontendPhase.Yielding) ||
                adopted.Visual is not (BeginEdge or HoldEdge) || adopted.Visual.RenderSequence != sequence) return false;
            pendingReverse = sequence; return true;
        }
    }
    public void Terminal(bool awaitAuthority)
    { lock (gate) { pendingReverse = 0; failed = awaitAuthority; SignalBusinessChanged(); } }
    public bool CanSendBusiness(PanelOperation operation)
    { lock(gate) return operation==PanelOperation.Frontend || ActivationReady ||
        !failed&&localReady&&adopted?.StateSeq==received?.StateSeq&&
        adopted?.Presentation is {Phase:PanelFrontendPhase.Yielding,Lease:>0}; }
}
#endif

