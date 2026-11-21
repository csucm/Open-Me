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
