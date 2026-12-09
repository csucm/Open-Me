#if VISUAL_BOUNDARY_CANDIDATE
using System.Diagnostics;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Frontend;

// Exactly one local adapter; no dummy peer window and no lifecycle authority.
public sealed class ResidentTransitionSession
{
    private readonly PanelFrontendRole role;
    private readonly Action<PanelTransitionWindowFrame, long, long> apply;
    private long generation, applySequence, epoch, sequence, start, frequency, deadline;
    private double progress, rate, travelX, travelY;
    private bool targetMini, hold, playing;
    public bool Playing => playing;
    public long Generation => generation;
    public long RenderSequence => sequence;
    public long Epoch => epoch;
    public event Action<long, long, Reason>? Finished;
    public ResidentTransitionSession(PanelFrontendRole role,
        Action<PanelTransitionWindowFrame, long, long> apply)
    { this.role = role; this.apply = apply; }
    public bool Begin(PresentationAtomic authority, long connection, long registration,
        long geometry, long context, long now, bool motionEnabled)
    {
        Stop();
        var edge = authority.Visual;
        Participant full, mini;
        if (edge is BeginEdge b)
        { full=b.Full; mini=b.Mini; progress=b.StartProgress; targetMini=b.TargetMini;
          start=b.QpcStart; frequency=b.QpcFrequency; deadline=b.DeadlineQpc; rate=b.Rate; hold=false; }
        else if (edge is HoldEdge h)
        { full=h.Full; mini=h.Mini; progress=h.StartProgress; targetMini=h.TargetMini;
          start=h.QpcStart; frequency=h.QpcFrequency; deadline=h.DeadlineQpc; rate=h.Rate; hold=true; }
        else return false;
        epoch=authority.Presentation.Epoch; sequence=edge.RenderSequence;
        var own = role == PanelFrontendRole.Full ? full : mini;
        if (own.ConnectionGeneration != connection || own.RegistrationId != registration ||
            own.GeometrySeq != geometry || own.ContextSeq != context)
            return Fail(Reason.GeometryChanged);
        if (!motionEnabled) return Fail(Reason.MotionOff);
        if (frequency != Stopwatch.Frequency) return Fail(Reason.ClockMismatch);
        string clock = VisualTimelineMath.Clock(start, now, frequency, deadline);
        if (clock != "Valid") return Fail(clock switch {
            "ClockFuture"=>Reason.ClockFuture, "ClockStale"=>Reason.ClockStale,
            "Expired"=>Reason.Deadline, _=>Reason.ClockMismatch });
        (travelX,travelY)=PanelTransitionGeometry.Travel(
            new(full.Content.X,full.Content.Y,full.Content.Width,full.Content.Height),
            new(mini.Content.X,mini.Content.Y,mini.Content.Width,mini.Content.Height), (edge is BeginEdge bb ? bb.SourceDpi : ((HoldEdge)edge).SourceDpi)/96d);
        playing=true; ++generation; return Tick(generation,epoch,sequence,now);
    }
    public bool Tick(long expectedGeneration, long expectedEpoch, long expectedSequence, long now)
    {
        if (!playing || expectedGeneration != generation || expectedEpoch != epoch || expectedSequence != sequence) return false;
        string clock=VisualTimelineMath.Clock(start,now,frequency,deadline);
        if(clock!="Valid") return Fail(clock=="Expired"?Reason.Deadline:Reason.ClockStale);
        double current=hold?progress:VisualTimelineMath.Progress(progress,targetMini,start,now,frequency,rate);
        var frame=PanelTransitionGeometry.Frame(current,travelX,travelY);
        try { apply(role==PanelFrontendRole.Full?frame.Full:frame.Mini,generation,++applySequence); }
        catch { return Fail(Reason.NativeApplyFailure); }
        if(!playing||expectedGeneration!=generation)return false;
        if(!hold && current==(targetMini?1:0))
        { playing=false; Finished?.Invoke(epoch,sequence,Reason.Completed); }
        return true;
    }
    private bool Fail(Reason reason)
    { playing=false; ++generation; Finished?.Invoke(epoch,sequence,reason); return false; }
    public void Stop() { playing=false; ++generation; }
}
#endif

