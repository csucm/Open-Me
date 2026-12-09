// Generated VisualBoundary1; DO NOT EDIT.
#nullable enable
using System;
using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;
namespace OpenRevo.ResidentProtocol;

public enum VisualAction { RegisterWindow = 1, Geometry = 2, ContentPrepared = 3, ReverseIntent = 4, End = 5, Abort = 6 }
public enum VisualMode { Begin = 1, Hold = 2, NoMotion = 3, Abort = 4 }
public enum WindowStatus { Missing = 0, Registered = 1, ContentPrepared = 2, Revoked = 3 }
public enum RetireMode { NotRetiring = 0, Immediate = 1, VisualTail = 2 }
public enum Reason { Initial = 1, MotionOff = 2, Completed = 3, Superseded = 4, PreparationCancelled = 5, Deadline = 6, WindowLost = 7, Disconnected = 8, ForceStop = 9, GeometryChanged = 10, ClockMismatch = 11, ClockFuture = 12, ClockStale = 13, QueueOverflow = 14, Backpressure = 15, NativeApplyFailure = 16, ProtocolViolation = 17, HiddenProofMissing = 18 }
public enum Endpoint { Full = 0, Mini = 1 }
[JsonConverter(typeof(VisualControlConverter))]
public abstract record VisualControl(int VisualContract,long ConnectionGeneration,long ControlSeq,long Epoch,VisualAction Action,long ObservedQpc) { [JsonIgnore] public abstract bool Valid { get; } }
[JsonConverter(typeof(VisualEdgeConverter))]
public abstract record VisualEdge(VisualMode Mode,long RenderSequence) { [JsonIgnore] public abstract bool Valid { get; } [JsonIgnore] public virtual long? Deadline => null; }
public sealed record Rect(int X, int Y, int Width, int Height) {
[JsonIgnore] public bool Valid => ((Width > 0) && (Height > 0) && ((long)X + Width <= int.MaxValue && (long)Y + Height <= int.MaxValue));
}
public sealed record Geometry(long GeometrySeq, Rect Outer, Rect Content, uint Dpi, bool Zoom, bool Iconic, bool Visible) {
[JsonIgnore] public bool Valid => ((GeometrySeq > 0) && (Outer is not null && Outer.Valid) && (Content is not null && Content.Valid) && (Dpi > 0));
}
public sealed record Participant(long ConnectionGeneration, long RegistrationId, long GeometrySeq, long ContextSeq, Rect Outer, Rect Content, uint Dpi, bool Zoom) {
[JsonIgnore] public bool Valid => ((ConnectionGeneration > 0) && (RegistrationId > 0) && (GeometrySeq > 0) && (ContextSeq > 0) && (Outer is not null && Outer.Valid) && (Content is not null && Content.Valid) && (Dpi > 0));
}
public sealed record RegisterWindowBody(ulong WindowBits, uint ThreadId, ulong ProcessCreationFileTime, long AdapterGeneration, long QpcFrequency, Geometry Geometry, bool MotionEnabled) {
[JsonIgnore] public bool Valid => ((WindowBits > 0) && (ThreadId > 0) && (AdapterGeneration == 1) && (QpcFrequency > 0) && (Geometry is not null && Geometry.Valid) && Geometry.GeometrySeq == 1);
}
public sealed record GeometryBody(long RegistrationId, Geometry Geometry, bool MotionEnabled) {
[JsonIgnore] public bool Valid => ((RegistrationId > 0) && (Geometry is not null && Geometry.Valid));
}
public sealed record ContentPreparedBody(long RegistrationId, long GeometrySeq, long ContextSeq, bool MotionEnabled) {
[JsonIgnore] public bool Valid => ((RegistrationId > 0) && (GeometrySeq > 0) && (ContextSeq > 0));
}
public sealed record ReverseIntentBody(long RegistrationId, long RenderSequence, bool TargetMini) {
[JsonIgnore] public bool Valid => ((RegistrationId > 0) && (RenderSequence > 0));
}
public sealed record EndBody(long RegistrationId, long RenderSequence, bool Hidden, Reason Reason) {
[JsonIgnore] public bool Valid => ((RegistrationId > 0) && (RenderSequence > 0) && ((int)Reason == 3));
}
public sealed record AbortBody(long RegistrationId, long RenderSequence, bool Hidden, Reason Reason) {
[JsonIgnore] public bool Valid => ((RegistrationId >= 0) && (RenderSequence >= 0) && Enum.IsDefined(Reason) && ((RenderSequence>0 && RegistrationId>0) || (RenderSequence==0 && (Reason is Reason.WindowLost or Reason.NativeApplyFailure or Reason.ProtocolViolation))));
}
public sealed record RegisterWindowControl(int VisualContract, long ConnectionGeneration, long ControlSeq, long Epoch, VisualAction Action, long ObservedQpc, RegisterWindowBody Body) : VisualControl(VisualContract,ConnectionGeneration,ControlSeq,Epoch,Action,ObservedQpc) {
[JsonIgnore] public override bool Valid => ((VisualContract == 1) && (ConnectionGeneration > 0) && (ControlSeq > 0) && (Epoch > 0) && ((int)Action == 1) && (ObservedQpc >= 0) && (Body is not null && Body.Valid));
}
public sealed record GeometryControl(int VisualContract, long ConnectionGeneration, long ControlSeq, long Epoch, VisualAction Action, long ObservedQpc, GeometryBody Body) : VisualControl(VisualContract,ConnectionGeneration,ControlSeq,Epoch,Action,ObservedQpc) {
[JsonIgnore] public override bool Valid => ((VisualContract == 1) && (ConnectionGeneration > 0) && (ControlSeq > 0) && (Epoch > 0) && ((int)Action == 2) && (ObservedQpc >= 0) && (Body is not null && Body.Valid));
}
public sealed record ContentPreparedControl(int VisualContract, long ConnectionGeneration, long ControlSeq, long Epoch, VisualAction Action, long ObservedQpc, ContentPreparedBody Body) : VisualControl(VisualContract,ConnectionGeneration,ControlSeq,Epoch,Action,ObservedQpc) {
[JsonIgnore] public override bool Valid => ((VisualContract == 1) && (ConnectionGeneration > 0) && (ControlSeq > 0) && (Epoch > 0) && ((int)Action == 3) && (ObservedQpc >= 0) && (Body is not null && Body.Valid));
}
public sealed record ReverseIntentControl(int VisualContract, long ConnectionGeneration, long ControlSeq, long Epoch, VisualAction Action, long ObservedQpc, ReverseIntentBody Body) : VisualControl(VisualContract,ConnectionGeneration,ControlSeq,Epoch,Action,ObservedQpc) {
[JsonIgnore] public override bool Valid => ((VisualContract == 1) && (ConnectionGeneration > 0) && (ControlSeq > 0) && (Epoch > 0) && ((int)Action == 4) && (ObservedQpc >= 0) && (Body is not null && Body.Valid));
}
public sealed record EndControl(int VisualContract, long ConnectionGeneration, long ControlSeq, long Epoch, VisualAction Action, long ObservedQpc, EndBody Body) : VisualControl(VisualContract,ConnectionGeneration,ControlSeq,Epoch,Action,ObservedQpc) {
[JsonIgnore] public override bool Valid => ((VisualContract == 1) && (ConnectionGeneration > 0) && (ControlSeq > 0) && (Epoch > 0) && ((int)Action == 5) && (ObservedQpc >= 0) && (Body is not null && Body.Valid));
}
public sealed record AbortControl(int VisualContract, long ConnectionGeneration, long ControlSeq, long Epoch, VisualAction Action, long ObservedQpc, AbortBody Body) : VisualControl(VisualContract,ConnectionGeneration,ControlSeq,Epoch,Action,ObservedQpc) {
[JsonIgnore] public override bool Valid => ((VisualContract == 1) && (ConnectionGeneration > 0) && (ControlSeq > 0) && (Epoch > 0) && ((int)Action == 6) && (ObservedQpc >= 0) && (Body is not null && Body.Valid));
}
public sealed record BeginEdge(VisualMode Mode, long RenderSequence, double StartProgress, bool TargetMini, long QpcStart, long QpcFrequency, long DeadlineQpc, double Rate, uint SourceDpi, Participant Full, Participant Mini) : VisualEdge(Mode,RenderSequence) {
[JsonIgnore] public override bool Valid => (((int)Mode == 1) && (RenderSequence > 0) && (StartProgress >= 0.0 && StartProgress <= 1.0) && (QpcFrequency > 0) && (QpcStart >= 0) && (DeadlineQpc > 0) && (Rate == 1.5 || Rate == 1.0 || Rate == 0.625) && (SourceDpi > 0) && (Full is not null && Full.Valid) && (Mini is not null && Mini.Valid) && DeadlineQpc >= QpcStart && Full.ConnectionGeneration != Mini.ConnectionGeneration);
[JsonIgnore] public override long? Deadline => DeadlineQpc;
}
public sealed record HoldEdge(VisualMode Mode, long RenderSequence, double StartProgress, bool TargetMini, long QpcStart, long QpcFrequency, long DeadlineQpc, double Rate, uint SourceDpi, Participant Full, Participant Mini, Reason Reason) : VisualEdge(Mode,RenderSequence) {
[JsonIgnore] public override bool Valid => (((int)Mode == 2) && (RenderSequence > 0) && (StartProgress >= 0.0 && StartProgress <= 1.0) && (QpcFrequency > 0) && (QpcStart >= 0) && (DeadlineQpc > 0) && (Rate == 1.5 || Rate == 1.0 || Rate == 0.625) && (SourceDpi > 0) && (Full is not null && Full.Valid) && (Mini is not null && Mini.Valid) && DeadlineQpc >= QpcStart && Full.ConnectionGeneration != Mini.ConnectionGeneration && Enum.IsDefined(Reason));
[JsonIgnore] public override long? Deadline => DeadlineQpc;
}
public sealed record NoMotionEdge(VisualMode Mode, long RenderSequence, Endpoint Endpoint, Reason Reason) : VisualEdge(Mode,RenderSequence) {
[JsonIgnore] public override bool Valid => (((int)Mode == 3) && (RenderSequence > 0) && ((int)Endpoint >= 0 && (int)Endpoint <= 1) && Enum.IsDefined(Reason));
}
public sealed record AbortEdge(VisualMode Mode, long RenderSequence, Endpoint Endpoint, Reason Reason) : VisualEdge(Mode,RenderSequence) {
[JsonIgnore] public override bool Valid => (((int)Mode == 4) && (RenderSequence > 0) && ((int)Endpoint >= 0 && (int)Endpoint <= 1) && Enum.IsDefined(Reason));
}
public sealed record PresentationAtomic(int Version, int Kind, long StateSeq, long ConnectionGeneration, PanelFrontendState Presentation, WindowStatus WindowStatus, long RegistrationId, long GeometrySeq, long PreparedContextSeq, RetireMode RetireMode, VisualEdge Visual, [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] long? TailDeadlineQpc = null) {
[JsonIgnore] public bool Valid => ((Version == 15) && (Kind == 7) && (StateSeq > 0) && (ConnectionGeneration > 0) && (Presentation is not null && Presentation.Valid) && Enum.IsDefined(WindowStatus) && Enum.IsDefined(RetireMode) && (Visual is not null && Visual.Valid) && VisualBoundaryRules.ValidAtomic(this));
}
public sealed record PresentationContext(int Version, int Kind, long ConnectionGeneration, long Epoch, long ContextSeq, PanelSnapshot Snapshot, PanelDraft Draft) {
[JsonIgnore] public bool Valid => ((Version == 15) && (Kind == 8) && (ConnectionGeneration > 0) && (Epoch > 0) && (ContextSeq > 0) && (Snapshot is not null && ((Snapshot.Osd is not null && (Snapshot.Osd.Appearance is { Valid: true })) && (Snapshot.Preferences is { Valid: true }) && (Snapshot.Layouts is not null && ((Snapshot.Layouts.Mini is { Valid: true }) && PanelContractRules.OverviewItems(Snapshot.Layouts.Overview))))) && (Draft is not null && Draft.Valid));
}
public sealed record VisualAttached(int Version, int Kind, PanelSnapshot Snapshot, PanelDraft Draft, long Wake, PanelWakeTarget WakeTarget, PanelFrontendState Presentation, string Profile, int VisualContract, long ConnectionGeneration, ulong ProcessCreationFileTime, long ContextSeq, VisualEdge Visual, long QpcFrequency) {
[JsonIgnore] public bool Valid => ((Version == 15) && (Kind == 1) && (Snapshot is not null && ((Snapshot.Osd is not null && (Snapshot.Osd.Appearance is { Valid: true })) && (Snapshot.Preferences is { Valid: true }) && (Snapshot.Layouts is not null && ((Snapshot.Layouts.Mini is { Valid: true }) && PanelContractRules.OverviewItems(Snapshot.Layouts.Overview))))) && (Draft is not null && Draft.Valid) && (Wake >= 0) && Enum.IsDefined(WakeTarget) && (Presentation is not null && Presentation.Valid) && (Profile == "V15VisualBoundary1") && (VisualContract == 1) && (ConnectionGeneration > 0) && (ContextSeq == 1) && (QpcFrequency > 0) && Visual is NoMotionEdge { Valid: true });
}
public sealed record VisualEnvelope(int Version, VisualControl Visual);
public abstract record PanelIngress;
public sealed record BusinessIngress(PanelRequest Request) : PanelIngress;
public sealed record VisualIngress(VisualControl Control) : PanelIngress;
public abstract record PanelWireFrame;
public sealed record BusinessWireFrame(PanelFrame Frame):PanelWireFrame;
public sealed record AttachedWireFrame(VisualAttached Frame):PanelWireFrame;
public sealed record AtomicWireFrame(PresentationAtomic Frame):PanelWireFrame;
public sealed record ContextWireFrame(PresentationContext Frame):PanelWireFrame;
public sealed class VisualControlConverter : JsonConverter<VisualControl> {
public override VisualControl Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options) { using var d=JsonDocument.ParseValue(ref reader); int tag=d.RootElement.GetProperty("Action").GetInt32(); return tag switch {
1 => JsonSerializer.Deserialize(d.RootElement, VisualBoundaryCodec.Context.RegisterWindowControl) ?? throw new JsonException(),
2 => JsonSerializer.Deserialize(d.RootElement, VisualBoundaryCodec.Context.GeometryControl) ?? throw new JsonException(),
3 => JsonSerializer.Deserialize(d.RootElement, VisualBoundaryCodec.Context.ContentPreparedControl) ?? throw new JsonException(),
4 => JsonSerializer.Deserialize(d.RootElement, VisualBoundaryCodec.Context.ReverseIntentControl) ?? throw new JsonException(),
5 => JsonSerializer.Deserialize(d.RootElement, VisualBoundaryCodec.Context.EndControl) ?? throw new JsonException(),
6 => JsonSerializer.Deserialize(d.RootElement, VisualBoundaryCodec.Context.AbortControl) ?? throw new JsonException(),
_ => throw new JsonException("Unknown closed visual tag") }; }
public override void Write(Utf8JsonWriter writer,VisualControl value,JsonSerializerOptions options) { switch(value) {
case RegisterWindowControl x: JsonSerializer.Serialize(writer,x,VisualBoundaryCodec.Context.RegisterWindowControl); break;
case GeometryControl x: JsonSerializer.Serialize(writer,x,VisualBoundaryCodec.Context.GeometryControl); break;
case ContentPreparedControl x: JsonSerializer.Serialize(writer,x,VisualBoundaryCodec.Context.ContentPreparedControl); break;
case ReverseIntentControl x: JsonSerializer.Serialize(writer,x,VisualBoundaryCodec.Context.ReverseIntentControl); break;
case EndControl x: JsonSerializer.Serialize(writer,x,VisualBoundaryCodec.Context.EndControl); break;
case AbortControl x: JsonSerializer.Serialize(writer,x,VisualBoundaryCodec.Context.AbortControl); break;
default: throw new JsonException(); } }
}
public sealed class VisualEdgeConverter : JsonConverter<VisualEdge> {
public override VisualEdge Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options) { using var d=JsonDocument.ParseValue(ref reader); int tag=d.RootElement.GetProperty("Mode").GetInt32(); return tag switch {
1 => JsonSerializer.Deserialize(d.RootElement, VisualBoundaryCodec.Context.BeginEdge) ?? throw new JsonException(),
2 => JsonSerializer.Deserialize(d.RootElement, VisualBoundaryCodec.Context.HoldEdge) ?? throw new JsonException(),
3 => JsonSerializer.Deserialize(d.RootElement, VisualBoundaryCodec.Context.NoMotionEdge) ?? throw new JsonException(),
4 => JsonSerializer.Deserialize(d.RootElement, VisualBoundaryCodec.Context.AbortEdge) ?? throw new JsonException(),
_ => throw new JsonException("Unknown closed visual tag") }; }
public override void Write(Utf8JsonWriter writer,VisualEdge value,JsonSerializerOptions options) { switch(value) {
case BeginEdge x: JsonSerializer.Serialize(writer,x,VisualBoundaryCodec.Context.BeginEdge); break;
case HoldEdge x: JsonSerializer.Serialize(writer,x,VisualBoundaryCodec.Context.HoldEdge); break;
case NoMotionEdge x: JsonSerializer.Serialize(writer,x,VisualBoundaryCodec.Context.NoMotionEdge); break;
case AbortEdge x: JsonSerializer.Serialize(writer,x,VisualBoundaryCodec.Context.AbortEdge); break;
default: throw new JsonException(); } }
}
[JsonSourceGenerationOptions(GenerationMode=JsonSourceGenerationMode.Metadata)]
[JsonSerializable(typeof(Rect))]
[JsonSerializable(typeof(Geometry))]
[JsonSerializable(typeof(Participant))]
[JsonSerializable(typeof(RegisterWindowBody))]
[JsonSerializable(typeof(GeometryBody))]
[JsonSerializable(typeof(ContentPreparedBody))]
[JsonSerializable(typeof(ReverseIntentBody))]
[JsonSerializable(typeof(EndBody))]
[JsonSerializable(typeof(AbortBody))]
[JsonSerializable(typeof(RegisterWindowControl))]
[JsonSerializable(typeof(GeometryControl))]
[JsonSerializable(typeof(ContentPreparedControl))]
[JsonSerializable(typeof(ReverseIntentControl))]
[JsonSerializable(typeof(EndControl))]
[JsonSerializable(typeof(AbortControl))]
[JsonSerializable(typeof(BeginEdge))]
[JsonSerializable(typeof(HoldEdge))]
[JsonSerializable(typeof(NoMotionEdge))]
[JsonSerializable(typeof(AbortEdge))]
[JsonSerializable(typeof(PresentationAtomic))]
[JsonSerializable(typeof(PresentationContext))]
[JsonSerializable(typeof(VisualAttached))]
[JsonSerializable(typeof(VisualEnvelope))]
[JsonSerializable(typeof(VisualControl))]
[JsonSerializable(typeof(VisualEdge))]
internal partial class VisualJsonContext : JsonSerializerContext { }

public static class VisualBoundaryRules
{
    public static bool ValidAtomic(PresentationAtomic x)
    {
        bool registered=x.WindowStatus is WindowStatus.Registered or WindowStatus.ContentPrepared;
        if (registered ? x.RegistrationId<=0 || x.GeometrySeq<=0 : x.RegistrationId!=0 || x.GeometrySeq!=0) return false;
        if ((x.WindowStatus==WindowStatus.ContentPrepared) != (x.PreparedContextSeq>0) || x.PreparedContextSeq<0) return false;
        bool retiring=x.Presentation.Phase==PanelFrontendPhase.Retiring;
        if (retiring ? x.RetireMode==RetireMode.NotRetiring : x.RetireMode!=RetireMode.NotRetiring) return false;
        bool motion=x.Visual is BeginEdge or HoldEdge;
        bool tail=motion && (x.Presentation.Phase==PanelFrontendPhase.Parked || x.RetireMode==RetireMode.VisualTail);
        if (tail != x.TailDeadlineQpc.HasValue) return false;
        if (tail && (x.TailDeadlineQpc<0 || x.TailDeadlineQpc>x.Visual.Deadline)) return false;
        return x.RetireMode!=RetireMode.VisualTail || (x.Presentation.Role==PanelFrontendRole.Mini && motion);
    }
}

/// <summary>Pure classification only. C2 still owns actual auth, epochs, leases and resources.</summary>
public enum VisualAdmission { Reject, IgnoreStale, Register, Geometry, PreparingReady, ReadonlyPrepared, Reverse, Terminal }
public static class VisualControlPolicy
{
    public static VisualAdmission Classify(VisualControl c, PanelFrontendPhase phase,
        long currentEpoch, bool authenticated, bool currentRegistration, bool knownTerminalTuple=false)
    {
        if (!c.Valid || !authenticated || !Enum.IsDefined(phase)) return VisualAdmission.Reject;
        bool registrationFailure=c is AbortControl { Body.RenderSequence:0 };
        if(c is not RegisterWindowControl && !registrationFailure && !currentRegistration) return VisualAdmission.Reject;
        if(registrationFailure && phase!=PanelFrontendPhase.Preparing) return VisualAdmission.Reject;
        if (c.Epoch<currentEpoch) return c is EndControl or AbortControl && currentRegistration ? VisualAdmission.Terminal : VisualAdmission.IgnoreStale;
        if (c.Epoch!=currentEpoch) return VisualAdmission.Reject;
        if (c is ReverseIntentControl && knownTerminalTuple && currentRegistration) return VisualAdmission.IgnoreStale;
        return c switch
        {
            RegisterWindowControl when phase==PanelFrontendPhase.Preparing => VisualAdmission.Register,
            GeometryControl when currentRegistration && phase is not PanelFrontendPhase.Retiring => VisualAdmission.Geometry,
            ContentPreparedControl when currentRegistration && phase==PanelFrontendPhase.Preparing => VisualAdmission.PreparingReady,
            ContentPreparedControl when currentRegistration && phase is PanelFrontendPhase.Active or PanelFrontendPhase.Yielding => VisualAdmission.ReadonlyPrepared,
            ReverseIntentControl when currentRegistration && phase is PanelFrontendPhase.Active or PanelFrontendPhase.Yielding => VisualAdmission.Reverse,
            EndControl or AbortControl when currentRegistration => VisualAdmission.Terminal,
            AbortControl { Body.RenderSequence:0 } when phase==PanelFrontendPhase.Preparing => VisualAdmission.Terminal,
            _ => VisualAdmission.Reject
        };
    }
}

public static class VisualBoundaryCodec
{
    internal static readonly VisualJsonContext Context=new(Options());
    internal static readonly PanelJsonContext BusinessContext=new(Options());
    private static JsonSerializerOptions Options()=>new()
    {
        MaxDepth=12, RespectRequiredConstructorParameters=true, RespectNullableAnnotations=true,
        AllowDuplicateProperties=false, UnmappedMemberHandling=JsonUnmappedMemberHandling.Disallow
    };
    private static InvalidDataException Invalid(Exception? e=null)=>new("Invalid V15VisualBoundary1 frame.",e);
    // Inspect before DOM/tag dispatch: rejects duplicates also within nested polymorphic bodies.
    private static void Strict(ReadOnlySpan<byte> bytes,int max)
    {
        if (bytes.IsEmpty || bytes.Length>max) throw Invalid();
        var r=new Utf8JsonReader(bytes,new JsonReaderOptions { MaxDepth=12 });
        var objects=new System.Collections.Generic.Stack<System.Collections.Generic.HashSet<string>>();
        while(r.Read())
        {
            if(r.TokenType==JsonTokenType.StartObject)objects.Push(new(StringComparer.Ordinal));
            else if(r.TokenType==JsonTokenType.EndObject)objects.Pop();
            else if(r.TokenType==JsonTokenType.PropertyName && !objects.Peek().Add(r.GetString()!))throw Invalid();
            else if(r.TokenType==JsonTokenType.Number && (!r.TryGetDouble(out double number)||!double.IsFinite(number)))throw Invalid();
        }
    }
    private static T Read<T>(JsonElement e,System.Text.Json.Serialization.Metadata.JsonTypeInfo<T> type)=>
        JsonSerializer.Deserialize(e,type) ?? throw Invalid();
    public static PanelIngress DecodeIngress(ReadOnlySpan<byte> bytes)
    {
        try
        {
            Strict(bytes,1024*1024);
            using var d=JsonDocument.Parse(bytes.ToArray());
            if(d.RootElement.TryGetProperty("Visual",out _))
            {
                if(bytes.Length>2048)throw Invalid();
                var v=Read(d.RootElement,Context.VisualEnvelope);
                if(v.Version!=15||v.Visual is null||!v.Visual.Valid)throw Invalid();
                return new VisualIngress(v.Visual);
            }
            var b=Read(d.RootElement,BusinessContext.PanelRequest);
            if(!b.Valid||bytes.Length>RequestLimit(b))throw Invalid();
            return new BusinessIngress(b);
        }
        catch(Exception e) when(e is JsonException or InvalidOperationException or KeyNotFoundException or FormatException or OverflowException) { throw Invalid(e); }
    }
    public static byte[] EncodeIngress(PanelIngress input)
    {
        byte[] bytes=input switch
        {
            BusinessIngress { Request.Valid:true } b => JsonSerializer.SerializeToUtf8Bytes(b.Request,BusinessContext.PanelRequest),
            VisualIngress { Control.Valid:true } v => JsonSerializer.SerializeToUtf8Bytes(new VisualEnvelope(15,v.Control),Context.VisualEnvelope),
            _ => throw Invalid()
        };
        _=DecodeIngress(bytes);return bytes;
    }
    public static PanelWireFrame DecodeFrame(ReadOnlySpan<byte> bytes)
    {
        try
        {
            Strict(bytes,8*1024*1024);
            using var d=JsonDocument.Parse(bytes.ToArray());var root=d.RootElement;
            int kind=root.GetProperty("Kind").GetInt32();
            switch(kind)
            {
                case 1:
                    var a=Read(root,Context.VisualAttached);
                    if(!a.Valid||bytes.Length>ContextLimit(a.Draft))throw Invalid();
                    return new AttachedWireFrame(a);
                case 7:
                    if(bytes.Length>2048 || root.TryGetProperty("TailDeadlineQpc",out var tail)&&tail.ValueKind==JsonValueKind.Null)throw Invalid();
                    var atomic=Read(root,Context.PresentationAtomic);
                    if(!atomic.Valid)throw Invalid();return new AtomicWireFrame(atomic);
                case 8:
                    var ctx=Read(root,Context.PresentationContext);
                    if(!ctx.Valid||bytes.Length>ContextLimit(ctx.Draft))throw Invalid();return new ContextWireFrame(ctx);
                case >=2 and <=6:
                    var b=Read(root,BusinessContext.PanelFrame);
                    if(!b.Valid||bytes.Length>BusinessLimit(b))throw Invalid();return new BusinessWireFrame(b);
                default:throw Invalid();
            }
        }
        catch(Exception e) when(e is JsonException or InvalidOperationException or KeyNotFoundException or FormatException or OverflowException) { throw Invalid(e); }
    }
    public static byte[] EncodeFrame(PanelWireFrame frame)
    {
        byte[] bytes=frame switch
        {
            AttachedWireFrame a => JsonSerializer.SerializeToUtf8Bytes(a.Frame,Context.VisualAttached),
            AtomicWireFrame a => JsonSerializer.SerializeToUtf8Bytes(a.Frame,Context.PresentationAtomic),
            ContextWireFrame a => JsonSerializer.SerializeToUtf8Bytes(a.Frame,Context.PresentationContext),
            BusinessWireFrame a => JsonSerializer.SerializeToUtf8Bytes(a.Frame,BusinessContext.PanelFrame),
            _=>throw Invalid()
        };
        _=DecodeFrame(bytes);return bytes;
    }
    private static int ContextLimit(PanelDraft draft)=>draft.Tuning is {Valid:true}?1024*1024:32*1024;
    private static int RequestLimit(PanelRequest r)=>r is {Operation:PanelOperation.Frontend,Frontend.Action:PanelFrontendAction.Yielded,Draft.Tuning.Valid:true} or {Operation:PanelOperation.Detach,Draft.Tuning.Valid:true}?1024*1024:32*1024;
    private static int BusinessLimit(PanelFrame f)=>f is {Kind:PanelFrameKind.Result,Maintenance.Report.Length:>0}?8*1024*1024:
        f is {Kind:PanelFrameKind.Result,Desktop:not null} or {Kind:PanelFrameKind.Result,Plugins:not null} or {Kind:PanelFrameKind.Result,Tuning:not null}?1024*1024:32*1024;
}

