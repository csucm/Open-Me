#if VISUAL_BOUNDARY_CANDIDATE
using System.Diagnostics;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Frontend;

// Both real hosts cross this seam on their UI thread. It grants no lifecycle
// state; every visibility/input decision is tied to received/adopted authority.
public sealed class ResidentOwnWindowSession : IDisposable
{
    private readonly Func<Func<long,VisualControl?>,Task<bool>> send;
    private readonly Func<Action,bool> postOwner;
    private readonly PanelVisualState state;
    private readonly WindowOperations own;
    private readonly ResidentTransitionSession render;
    private readonly Func<bool> localMotion;
    private readonly Action<Exception> fault;
    private bool registered;
    private volatile bool disposed;
    private int faulted;
    private long generation=1, nextTerminal;
    private bool preparing, prepareDirty, geometrySending;
    private (long RegistrationId, Geometry Geometry, bool Motion)? pendingGeometry;
    private readonly HashSet<long> terminals=new();
    private Exception? renderFailure;
    public bool PendingTerminal => terminals.Count!=0;
    public bool PendingWork => preparing || prepareDirty || geometrySending || pendingGeometry != null || PendingTerminal;
    internal int PendingTerminalCount => terminals.Count;
    private long preparedContext, preparedObservation=-1;
    private PresentationAtomic? activeTuple;
    private Geometry? lastReport;
    // The internal delegate boundary is also used by deterministic source-linked checks.
    internal sealed record WindowOperations(nint Window,uint ThreadId,
        Func<bool> Hidden,Func<bool> Correlated,Func<long,Geometry> Report,
        Action InvalidateExpected,Action CaptureResting,
        Action<PanelTransitionWindowFrame,long,long> Apply,Action<bool> Settle,
        Action PrepareContentSurface,Action<Action> Subscribe,Action<Action> Unsubscribe,Action Dispose);
    public ResidentOwnWindowSession(PanelClient client, OwnWindowGeometry own,
        Func<bool> localMotion, Action<Exception> fault, Func<Action,bool> postOwner)
        :this(client.Visual,client.Attached.Presentation!.Role,prepare=>client.SendVisualAsync(prepare),
            new(own.Window,own.ThreadId,()=>own.Hidden,()=>own.IsCorrelatedOwnCallback,
                own.Report,own.InvalidateExpected,own.CaptureResting,own.Apply,own.Settle,
                own.PrepareContentSurface,a=>own.MotionPreferenceChanged+=a,
                a=>own.MotionPreferenceChanged-=a,own.Dispose),localMotion,fault,postOwner) {}
    internal ResidentOwnWindowSession(PanelVisualState state,PanelFrontendRole role,
        Func<Func<long,VisualControl?>,Task<bool>> send,WindowOperations own,
        Func<bool> localMotion,Action<Exception> fault,Func<Action,bool> postOwner)
    {
        this.state=state; this.send=send; this.own=own;
        this.localMotion=localMotion; this.fault=fault; this.postOwner=postOwner;
        state.SetInitialMotion(localMotion());
        render=new(role,(frame,generation,sequence)=>
        {
            if(activeTuple is not {} tuple || !state.ApplyIfCurrent(tuple.StateSeq,
                ()=> {
                    try { own.Apply(frame,generation,sequence); }
                    catch(Exception error) { renderFailure=error; throw; }
                }))render!.Stop();
        });
        own.Subscribe(OnMotionPreferenceChanged);
        render.Finished+=Finish;
    }
    private void OnMotionPreferenceChanged()
    {try{Observe(false);}catch(Exception error){Fatal(error);}}
    public bool Playing => render.Playing;
    public bool CorrelatedOwnCallback => own.Correlated();
    public bool ActivationReady => state.ActivationReady;
    public bool LocalContentReady => preparedContext==state.Context.ContextSeq &&
        preparedObservation==state.Observation;
    public void Register()
    {
        if(disposed||Volatile.Read(ref faulted)!=0||registered)return; registered=true;
        var geometry=lastReport=own.Report(1);
        var body=new RegisterWindowBody((ulong)own.Window,own.ThreadId,
            state.Attached.ProcessCreationFileTime,1,Stopwatch.Frequency,geometry,localMotion());
        Send(seq=>new RegisterWindowControl(1,state.ConnectionGeneration,seq,
            (state.Authority?.Presentation.Epoch??state.Attached.Presentation.Epoch),VisualAction.RegisterWindow,Stopwatch.GetTimestamp(),body));
    }
    public void ApplyAuthority(PresentationAtomic atomic)
    {
        if(disposed||Volatile.Read(ref faulted)!=0)return;
        if(activeTuple is { } prior && prior.Visual.RenderSequence!=atomic.Visual.RenderSequence && render.Playing)
            Finish(prior.Presentation.Epoch,prior.Visual.RenderSequence,Reason.Superseded);
        state.Adopt(atomic);
        if(state.Authority?.StateSeq!=atomic.StateSeq)return;
        Register();
        if(atomic.WindowStatus==WindowStatus.Revoked) { render.Stop(); state.ApplyIfCurrent(atomic.StateSeq,()=>own.Settle(false)); return; }
        if(atomic.Visual is BeginEdge or HoldEdge)
        {
            // Local content and all prior UI barriers must be adopted before any
            // destination reveal. A source may retain its adopted content.
            if(!LocalContentReady||!state.MotionReady)
            { activeTuple=atomic; Finish(atomic.Presentation.Epoch,atomic.Visual.RenderSequence,Reason.GeometryChanged); return; }
            bool sameActiveEdge=render.Playing && activeTuple is {} existing &&
                existing.Presentation.Epoch==atomic.Presentation.Epoch &&
                existing.Visual.RenderSequence==atomic.Visual.RenderSequence &&
                existing.Visual.GetType()==atomic.Visual.GetType();
            activeTuple=atomic;
            if(!sameActiveEdge)
                render.Begin(atomic,state.ConnectionGeneration,atomic.RegistrationId,
                    state.GeometrySequence,state.Context.ContextSeq,Stopwatch.GetTimestamp(),localMotion());
        }
        else
        {
            render.Stop(); activeTuple=null; state.Terminal(false);
            state.ApplyIfCurrent(atomic.StateSeq,()=> {
                if(atomic.Presentation.Phase==PanelFrontendPhase.Preparing)own.PrepareContentSurface();
                else own.Settle(state.ActivationReady||state.RetainsActiveWindow);
            });
        }
        ConfirmPrepared();
    }
    public void ContentReady(long contextSeq,long observation,bool actualPredicate)
    {
        if(!state.MarkContentReady(contextSeq,observation,actualPredicate))return;
        preparedContext=contextSeq; preparedObservation=observation;
        ConfirmPrepared();
        if(state.ActivationReady && !render.Playing && state.Adopted is {} a)
            state.ApplyIfCurrent(a.StateSeq,()=>own.Settle(true));
    }
    private void ConfirmPrepared()
    {
        if(disposed||Volatile.Read(ref faulted)!=0)return;
        prepareDirty=true;
        PumpPrepared();
    }
    private void PumpPrepared()
    {
        if(preparing||!prepareDirty||geometrySending||pendingGeometry!=null||disposed||Volatile.Read(ref faulted)!=0)return;
        prepareDirty=false;
        var authority=state.Adopted;
        if(authority is null||authority.RegistrationId<=0||!state.NeedsPrepared)return;
        long context=state.Context.ContextSeq,obs=state.Observation,geom=state.GeometrySequence;
        // Active preparation follows Core's geometry echo. Applying that
        // authority calls ConfirmPrepared again for the latest observation.
        if (authority.Presentation.Phase == PanelFrontendPhase.Active && authority.GeometrySeq != geom) return;
        bool enabled=localMotion();
        long epoch=authority.Presentation.Epoch, life=generation;
        if(!state.CanPrepare(context,geom,epoch,obs))return;
        preparing=true;
        _=Complete();
        async Task Complete()
        {
            bool written=false; Exception? failure=null;
            try { written=await send(seq=>state.BuildPrepared(authority,context,geom,obs,enabled,seq)).ConfigureAwait(false); }
            catch(Exception error) { failure=error; }
            PostCompletion(life,()=> {
                try {
                    if(failure!=null) { Fatal(failure); return; }
                    // Core echoes StateSeq+1 on receiving ContentPrepared, which routinely arrives
                    // before PostCompletion reaches the UI thread. Gate on registration/epoch and
                    // observation instead of exact StateSeq to avoid repeated ContentPrepared loops.
                    if(written&&state.Adopted is {} current&&
                        current.RegistrationId==authority.RegistrationId&&
                        current.Presentation.Epoch==epoch)
                        state.PreparedWritten(obs);
                }
                finally {
                    preparing=false;
                    // A new state event while awaiting owns the wake, not an animation timer.
                    if(!disposed&&Volatile.Read(ref faulted)==0)PumpPrepared();
                }
            });
        }
    }
    private void PostCompletion(long life,Action action)
    {
        if(disposed||life!=Volatile.Read(ref generation)||Volatile.Read(ref faulted)!=0)return;
        try {
            if(postOwner(()=> {
                if(!disposed&&life==generation&&Volatile.Read(ref faulted)==0)action();
            }))return;
        }
        catch(Exception error) { FaultWithoutNative(error); return; }
        FaultWithoutNative(new IOException("UI owner dispatcher rejected completion; native close unobserved."));
    }
    private void FaultWithoutNative(Exception error)
    {
        if(disposed)return;
        if(Interlocked.Exchange(ref faulted,1)==0)fault(error);
    }
    private void Fatal(Exception error)
    {
        if(disposed)return;
        prepareDirty=false; preparing=false; pendingGeometry=null;
        FaultWithoutNative(error);
    }
    public void Observe(bool contentInvalidated=false, bool reconcileResting=false)
    {
        if(disposed||Volatile.Read(ref faulted)!=0)return;
        bool enabled=localMotion();
        bool motionChange=enabled!=state.MotionEnabled;
        bool retainedReady=state.HasLocalContent;
        bool ownCallback=own.Correlated();
        if(!motionChange&&!contentInvalidated&&!reconcileResting&&ownCallback)return;
        var current=own.Report(state.GeometrySequence);
        if(!motionChange&&!contentInvalidated&&lastReport is {} last &&
            (current with {GeometrySeq=last.GeometrySeq})==last)return;
        // Capture genuine external state before stopping an old frame. Never
        // restore the previous baseline over a user's new size/position.
        if(!ownCallback){own.InvalidateExpected();own.CaptureResting();}
        if(render.Playing)Finish(render.Epoch,render.RenderSequence,
            motionChange&&!enabled?Reason.MotionOff:Reason.GeometryChanged);
        state.ObserveGeometry(enabled,contentInvalidated);
        var a=state.Adopted;
        if(a is null||a.RegistrationId<=0)return;
        var phase=a.Presentation.Phase;
        if(phase==PanelFrontendPhase.Retiring ||
           phase==PanelFrontendPhase.Parked && (a.TailDeadlineQpc is not {} tail||Stopwatch.GetTimestamp()>=tail))return;
        var geometry=lastReport=own.Report(state.GeometrySequence);
        pendingGeometry = (a.RegistrationId, geometry, enabled);
        PumpGeometry();
        if(!contentInvalidated)
        {
            // Eligibility-only reconfirmation does not render or request C2.
            ContentReady(state.Context.ContextSeq,state.Observation,retainedReady);
        }
    }
    private void PumpGeometry()
    {
        if (disposed || Volatile.Read(ref faulted) != 0 || geometrySending || pendingGeometry is not {} update) return;
        // Resize callbacks can arrive faster than the pipe drains. Keep one write
        // and only the latest unsent geometry. Prepared must follow its geometry.
        pendingGeometry = null;
        geometrySending = true;
        long life = generation;
        _ = Complete();

        async Task Complete()
        {
            Exception? failure = null;
            try
            {
                await send(seq => state.GeometrySequence == update.Geometry.GeometrySeq &&
                    state.Authority is { } current && current.RegistrationId == update.RegistrationId &&
                    current.Presentation.Phase != PanelFrontendPhase.Retiring &&
                    (current.Presentation.Phase != PanelFrontendPhase.Parked || current.TailDeadlineQpc > Stopwatch.GetTimestamp())
                    ? new GeometryControl(1, state.ConnectionGeneration, seq, current.Presentation.Epoch,
                        VisualAction.Geometry, Stopwatch.GetTimestamp(), new(update.RegistrationId, update.Geometry, update.Motion))
                    : null).ConfigureAwait(false);
            }
            catch (Exception error) { failure = error; }
            PostCompletion(life, () =>
            {
                geometrySending = false;
                if (failure != null) { Fatal(failure); return; }
                PumpGeometry();
                PumpPrepared();
            });
        }
    }

    public bool TryReverse(bool targetMini)
    {
        var a=state.Adopted;
        if(a is null||!render.Playing||!state.TryReverse(a.Visual.RenderSequence))return false;
        long seq=a.Visual.RenderSequence,epoch=a.Presentation.Epoch;
        Send(control=> state.Authority?.Visual.RenderSequence==seq ?
            new ReverseIntentControl(1,state.ConnectionGeneration,control,epoch,VisualAction.ReverseIntent,
                Stopwatch.GetTimestamp(),new(a.RegistrationId,seq,targetMini)):null);
        return true;
    }
    public void Tick()
    {
        if(disposed||Volatile.Read(ref faulted)!=0)return;
        if(render.Playing && activeTuple is {} a)
        {
            if(state.Authority?.StateSeq!=a.StateSeq){render.Stop();return;}
            render.Tick(render.Generation,a.Presentation.Epoch,a.Visual.RenderSequence,Stopwatch.GetTimestamp());
        }
        var authority=state.Adopted;
        if(authority?.Presentation.Phase is PanelFrontendPhase.Parked or PanelFrontendPhase.Retiring &&
            authority.TailDeadlineQpc is {} deadline && Stopwatch.GetTimestamp()>=deadline)
        {
            if(render.Playing)Finish(render.Epoch,render.RenderSequence,Reason.Deadline);
            else state.ApplyIfCurrent(authority.StateSeq,()=>own.Settle(false));
        }
        ConfirmPrepared();
    }
    private void Finish(long epoch,long seq,Reason reason)
    {
        var tuple=activeTuple;
        if(tuple==null||tuple.Visual.RenderSequence!=seq)return;
        render.Stop(); activeTuple=null;
        bool current=state.Authority?.StateSeq==tuple.StateSeq;
        Exception? nativeFailure=renderFailure; renderFailure=null;
        if(reason==Reason.NativeApplyFailure)
            nativeFailure??=new IOException("Native render apply failed.");
        if(!current)reason=Reason.Superseded;
        bool success=reason==Reason.Completed;
        bool visible=state.RetainsActiveWindow||
            state.Adopted?.Presentation.Phase==PanelFrontendPhase.Active && LocalContentReady;
        try { state.ApplyIfCurrent(tuple.StateSeq,()=>own.Settle(visible)); }
        catch(Exception error) { nativeFailure??=error; }
        bool hidden=false;
        try { hidden=own.Hidden(); } catch(Exception error) { nativeFailure??=error; }
        if(nativeFailure!=null) { reason=Reason.NativeApplyFailure; success=false; }
        state.ApplyIfCurrent(tuple.StateSeq,()=>state.Terminal(!success&&reason!=Reason.Superseded));
        if(nativeFailure!=null) { Fatal(nativeFailure); return; }
        long token=++nextTerminal,life=generation;
        terminals.Add(token);
        _=WriteTerminal();
        async Task WriteTerminal()
        {
            bool written=false; Exception? failure=null;
            try {
                written=await send(control=>state.IsCurrent(tuple.StateSeq,epoch,seq)?success?
                    new EndControl(1,state.ConnectionGeneration,control,epoch,VisualAction.End,Stopwatch.GetTimestamp(),
                        new(tuple.RegistrationId,seq,hidden,Reason.Completed)):
                    new AbortControl(1,state.ConnectionGeneration,control,epoch,VisualAction.Abort,Stopwatch.GetTimestamp(),
                        new(tuple.RegistrationId,seq,hidden,reason)):null).ConfigureAwait(false);
            }
            catch(Exception error) { failure=error; }
            PostCompletion(life,()=> {
                try {
                    // Supersession retires this token only, even if old I/O failed.
                    if(!state.IsCurrent(tuple.StateSeq,epoch,seq))return;
                    if(failure!=null||!written) {
                        state.ApplyIfCurrent(tuple.StateSeq,()=>state.Terminal(true));
                        Fatal(failure??new IOException("Current terminal was not committed."));
                    }
                }
                finally { terminals.Remove(token); }
            });
        }
    }
    private void Send(Func<long,VisualControl?> prepare)
    {
        long life=generation;
        _=Run();
        async Task Run() {
            try { await send(prepare).ConfigureAwait(false); }
            catch(Exception error) { PostCompletion(life,()=>Fatal(error)); }
        }
    }
    public void Disconnect()
    {
        if(disposed)return;
        ++generation; prepareDirty=false; preparing=false; geometrySending=false; pendingGeometry=null; terminals.Clear();
        render.Stop();state.Terminal(true);
        try { own.Settle(false); } catch(Exception error) { Fatal(error); }
    }
    public void Dispose()
    {
        if(disposed)return; disposed=true; ++generation;
        prepareDirty=false; preparing=false; geometrySending=false; pendingGeometry=null; terminals.Clear();
        own.Unsubscribe(OnMotionPreferenceChanged);render.Stop();own.Dispose();
    }
}
#endif
