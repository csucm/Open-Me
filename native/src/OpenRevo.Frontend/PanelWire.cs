using System.Buffers.Binary;

namespace OpenRevo.ResidentProtocol;

/// <summary>Frames on a previously verified local pipe, with one read owner.</summary>
public sealed class PanelWire(Stream pipe) : IDisposable
{
    private readonly SemaphoreSlim writeGate = new(1, 1);
    private int closed;

    public async Task<T> ReadAsync<T>(CancellationToken cancellationToken) where T : class
    {
        try
        {
            byte[] prefix = new byte[sizeof(int)];
            await pipe.ReadExactlyAsync(prefix, cancellationToken).ConfigureAwait(false);
            int size = BinaryPrimitives.ReadInt32LittleEndian(prefix);
            int limit = typeof(T) == typeof(PanelFrame) ? PanelTransportCodec.MaximumFrameReadBytes :
                typeof(T) == typeof(PanelRequest) ? PanelTransportCodec.MaximumRequestReadBytes :
#if VISUAL_BOUNDARY_CANDIDATE
                throw new NotSupportedException("Unsupported visual wire root.");
#else
                PanelTransportCodec.FrameLimit((PanelFrame)null!);
#endif
            if (size < 1 || size > limit) throw new InvalidDataException("面板消息长度不合法。");
            byte[] frame = new byte[size];
            await pipe.ReadExactlyAsync(frame, cancellationToken).ConfigureAwait(false);
            return DecodeFrame<T>(frame);
        }
        catch { Dispose(); throw; }
    }

#if VISUAL_BOUNDARY_CANDIDATE
    private long controlSequence;
    private int waitingControls;
    public async Task<PanelWireFrame> ReadVisualAsync(CancellationToken cancellationToken)
    {
        try {
            byte[] prefix=new byte[4]; await pipe.ReadExactlyAsync(prefix,cancellationToken).ConfigureAwait(false);
            int size=BinaryPrimitives.ReadInt32LittleEndian(prefix);
            if(size<=0||size>8*1024*1024)throw new InvalidDataException("Visual frame length invalid.");
            byte[] frame=new byte[size]; await pipe.ReadExactlyAsync(frame,cancellationToken).ConfigureAwait(false);
            return VisualBoundaryCodec.DecodeFrame(frame);
        } catch { Dispose(); throw; }
    }
    public async Task<bool> WriteVisualAsync(Func<long,VisualControl?> prepare,
        CancellationToken cancellationToken)
    {
        if(Interlocked.Increment(ref waitingControls)>8)
        { Interlocked.Decrement(ref waitingControls); Dispose(); throw new IOException("Visual control backpressure."); }
        bool entered=false, writing=false;
        try {
            await writeGate.WaitAsync(cancellationToken).ConfigureAwait(false); entered=true;
            // Recheck observation/deadline under this gate, before allocating seq.
            VisualControl? control=prepare(controlSequence+1);
            if(control==null)return false;
            byte[] frame=VisualBoundaryCodec.EncodeIngress(new VisualIngress(control));
            controlSequence++;
            byte[] prefix=new byte[4]; BinaryPrimitives.WriteInt32LittleEndian(prefix,frame.Length);
            writing=true;
            await pipe.WriteAsync(prefix,cancellationToken).ConfigureAwait(false);
            await pipe.WriteAsync(frame,cancellationToken).ConfigureAwait(false);
            await pipe.FlushAsync(cancellationToken).ConfigureAwait(false);
            return true;
        } catch { if(writing)Dispose(); throw; }
        finally { if(entered)writeGate.Release(); Interlocked.Decrement(ref waitingControls); }
    }
#endif

    public static int PayloadBytes(PanelRequest request) =>
#if VISUAL_BOUNDARY_CANDIDATE
        request switch {
            { Desktop: PanelImportIcc {Valid:true} import }=>import.Bytes,
            { Tuning: {Action:PanelTuningAction.ImportPreset,Valid:true,Bytes:int bytes} }=>bytes,
            _=>0
        };
#else
        PanelTransportCodec.PayloadBytes(request);
#endif

    public async Task WriteAsync<T>(T message, CancellationToken cancellationToken, byte[]? payload = null)
    {
        int bytes = message is PanelRequest request ? PayloadBytes(request) : 0;
        if (bytes == 0 ? payload != null : payload?.Length != bytes)
            throw new InvalidDataException("面板文件上传长度不匹配。");
        byte[] frame =
#if VISUAL_BOUNDARY_CANDIDATE
            message is PanelRequest visualBusiness ? VisualBoundaryCodec.EncodeIngress(new BusinessIngress(visualBusiness)) :
#endif
            EncodeFrame(message);
        await writeGate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            byte[] prefix = new byte[sizeof(int)];
            BinaryPrimitives.WriteInt32LittleEndian(prefix, frame.Length);
            await pipe.WriteAsync(prefix, cancellationToken).ConfigureAwait(false);
            await pipe.WriteAsync(frame, cancellationToken).ConfigureAwait(false);
            if (payload != null) await pipe.WriteAsync(payload, cancellationToken).ConfigureAwait(false);
            await pipe.FlushAsync(cancellationToken).ConfigureAwait(false);
        }
        catch { Dispose(); throw; }
        finally { writeGate.Release(); }
    }

    public void Dispose()
    {
        if (Interlocked.Exchange(ref closed, 1) == 0) pipe.Dispose();
    }

    public static T DecodeFrame<T>(ReadOnlySpan<byte> frame) where T : class
    {
#if VISUAL_BOUNDARY_CANDIDATE
        if(typeof(T)==typeof(PanelRequest)&&VisualBoundaryCodec.DecodeIngress(frame) is BusinessIngress request)
            return (T)(object)request.Request;
        if(typeof(T)==typeof(PanelFrame))
        {
            var decoded=VisualBoundaryCodec.DecodeFrame(frame);
            if(decoded is BusinessWireFrame business)return (T)(object)business.Frame;
            if(decoded is AttachedWireFrame attached)
            {
                var a=attached.Frame;
                return (T)(object)new PanelFrame(15,PanelFrameKind.Attached,Snapshot:a.Snapshot,Draft:a.Draft,
                    Wake:a.Wake,WakeTarget:a.WakeTarget,Presentation:a.Presentation);
            }
        }
#else
        if (typeof(T) == typeof(PanelRequest))
            return (T)(object)PanelTransportCodec.DecodeRequest(frame);
        if (typeof(T) == typeof(PanelFrame))
            return (T)(object)PanelTransportCodec.DecodeFrame(frame);
#endif
        throw new NotSupportedException("面板线路仅支持 PanelRequest 与 PanelFrame。");
    }

    public static byte[] EncodeFrame<T>(T message)
    {
#if VISUAL_BOUNDARY_CANDIDATE
        if(typeof(T)==typeof(PanelRequest))
            return VisualBoundaryCodec.EncodeIngress(new BusinessIngress((PanelRequest)(object)message!));
        if(typeof(T)==typeof(PanelFrame))
            return VisualBoundaryCodec.EncodeFrame(new BusinessWireFrame((PanelFrame)(object)message!));
#else
        if (typeof(T) == typeof(PanelRequest))
            return PanelTransportCodec.EncodeRequest((PanelRequest)(object)message!);
        if (typeof(T) == typeof(PanelFrame))
            return PanelTransportCodec.EncodeFrame((PanelFrame)(object)message!);
#endif
        throw new NotSupportedException("面板线路仅支持 PanelRequest 与 PanelFrame。");
    }
}
