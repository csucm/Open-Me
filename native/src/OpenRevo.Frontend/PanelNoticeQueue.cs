#if VISUAL_BOUNDARY_CANDIDATE
namespace OpenRevo.ResidentProtocol;

public sealed class PanelNoticeQueue : IDisposable
{
    private readonly object gate=new();
    private readonly LinkedList<PanelWireFrame> queue=new();
    private readonly Func<Action,bool> enqueue;
    private readonly Action<PanelWireFrame> apply;
    private readonly Action<Exception> fatal;
    private bool scheduled,disposed,failed;
    public PanelNoticeQueue(Func<Action,bool> enqueue,Action<PanelWireFrame> apply,Action<Exception> fatal)
    { this.enqueue=enqueue; this.apply=apply; this.fatal=fatal; }
    public PanelNoticeQueue(Func<Action,bool> enqueue,Action<PanelFrame> apply)
        :this(enqueue,(PanelWireFrame f)=> { if(f is BusinessWireFrame b)apply(b.Frame); },_=>{}) {}
    public void Post(PanelFrame frame)=>Post(new BusinessWireFrame(frame));
    public void Post(PanelWireFrame frame)
    {
        bool schedule=false;
        try {
            lock(gate)
            {
                if(failed)throw new IOException("Panel notice queue failed.");
                if(disposed)return;
                if(frame is BusinessWireFrame {Frame.Kind:PanelFrameKind.Snapshot} stale &&
                    queue.Last?.Value is BusinessWireFrame {Frame.Kind:PanelFrameKind.Snapshot} prior &&
                    stale.Frame.Snapshot!.Revision<=prior.Frame.Snapshot!.Revision)return;
                if (frame is AtomicWireFrame atomic &&
                    queue.Last?.Value is AtomicWireFrame previousAtomic &&
                    ReplacesActivePreparation(previousAtomic.Frame, atomic.Frame))
                    queue.Last.Value = frame;
                else if(frame is BusinessWireFrame {Frame.Kind:PanelFrameKind.Snapshot} next &&
                    queue.Last?.Value is BusinessWireFrame {Frame.Kind:PanelFrameKind.Snapshot} previous &&
                    next.Frame.Snapshot!.Revision>previous.Frame.Snapshot!.Revision &&
                    next.Frame.Snapshot.Active==previous.Frame.Snapshot.Active &&
                    next.Frame.Snapshot.Display.Active==previous.Frame.Snapshot.Display.Active)
                    queue.Last.Value=frame;
                else {
                    if(queue.Count>=8)
                        throw new IOException($"Panel notice barrier backpressure. Incoming {Describe(frame)}; queued {string.Join(", ", queue.Select(Describe))}.");
                    queue.AddLast(frame);
                }
                if(!scheduled){scheduled=true;schedule=true;}
            }
            if(schedule&&!enqueue(Drain))throw new IOException("UI dispatcher rejected notice.");
        }
        catch(Exception error) {
            Fail(error);
            throw new IOException("Panel notice delivery failed.",error);
        }
    }
    private static bool ReplacesActivePreparation(PresentationAtomic prior, PresentationAtomic next) =>
        prior.Presentation is { Phase: PanelFrontendPhase.Active, Lease: > 0 } &&
        prior.Presentation == next.Presentation && prior.ConnectionGeneration == next.ConnectionGeneration &&
        prior.RegistrationId > 0 && prior.RegistrationId == next.RegistrationId &&
        next.StateSeq > prior.StateSeq && next.GeometrySeq >= prior.GeometrySeq &&
        prior.WindowStatus is (WindowStatus.Registered or WindowStatus.ContentPrepared) &&
        next.WindowStatus is (WindowStatus.Registered or WindowStatus.ContentPrepared) &&
        prior.Visual is NoMotionEdge oldEcho && next.Visual is NoMotionEdge newEcho &&
        oldEcho.Endpoint == newEcho.Endpoint &&
        ((oldEcho.Reason is (Reason.Initial or Reason.GeometryChanged) &&
          newEcho.Reason is (Reason.Initial or Reason.GeometryChanged)) ||
         oldEcho.Reason == Reason.MotionOff && newEcho.Reason == Reason.MotionOff);

    private static string Describe(PanelWireFrame frame) => frame switch
    {
        AtomicWireFrame atomic => $"authority/{atomic.Frame.Presentation.Phase}/{atomic.Frame.Visual.Mode}",
        ContextWireFrame => "context",
        BusinessWireFrame business => business.Frame.Kind.ToString(),
        _ => frame.GetType().Name
    };

    private void Fail(Exception error)
    {
        bool notify;
        lock(gate){notify=!failed;failed=true;scheduled=false;queue.Clear();}
        if(notify)fatal(error);
    }
    private void Drain()
    {
        try {
            while(true) {
                PanelWireFrame frame;
                lock(gate) {
                    if(failed||disposed||queue.First==null){scheduled=false;return;}
                    frame=queue.First.Value;queue.RemoveFirst();
                }
                apply(frame);
            }
        }
        catch(Exception error) { Fail(error); }
    }
    public void Dispose(){lock(gate){disposed=true;scheduled=false;queue.Clear();}}
}

#else
namespace OpenRevo.ResidentProtocol;

/// <summary>Coalesces state before UI dispatch, retaining control and lifecycle transitions.</summary>
public sealed class PanelNoticeQueue(Func<Action, bool> enqueue, Action<PanelFrame> apply) : IDisposable
{
    private sealed class Batch(PanelFrame frame) { public PanelFrame? Frame = frame; }
    private readonly object gate = new();
    private Batch? pending;
    private bool disposed;

    public void Post(PanelFrame frame)
    {
        lock (gate)
        {
            if (disposed) return;
            if (frame.Kind == PanelFrameKind.Snapshot)
            {
                if (pending is { } existing)
                {
                    var previous = existing.Frame!.Snapshot!;
                    var next = frame.Snapshot!;
                    if (next.Revision <= previous.Revision) return;
                    // ApplyResidentSnapshot uses these transitions to invalidate
                    // GPU/lighting caches and refresh trials; do not merge across them.
                    if (previous.Active == next.Active && previous.Display.Active == next.Display.Active)
                    {
                        existing.Frame = frame;
                        return;
                    }
                }
                var batch = pending = new Batch(frame);
                if (!enqueue(() => Drain(batch))) { batch.Frame = null; pending = null; }
            }
            else
            {
                // A Raise/navigation is a barrier: later state cannot overtake it.
                pending = null;
                enqueue(() => { if (!IsDisposed()) apply(frame); });
            }
        }
    }

    private void Drain(Batch batch)
    {
        PanelFrame? frame;
        lock (gate)
        {
            frame = disposed ? null : batch.Frame;
            batch.Frame = null;
            if (ReferenceEquals(pending, batch)) pending = null;
        }
        if (frame != null) apply(frame);
    }

    private bool IsDisposed() { lock (gate) return disposed; }

    public void Dispose()
    {
        lock (gate)
        {
            disposed = true;
            if (pending != null) pending.Frame = null;
            pending = null;
        }
    }
}

#endif
