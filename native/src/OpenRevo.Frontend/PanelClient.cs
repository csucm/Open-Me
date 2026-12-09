using System.Diagnostics;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace OpenRevo.ResidentProtocol;

public sealed record PanelRequestWait(PanelOperation Operation, string Stage, long RequestId, double ElapsedMs, string State);

public sealed class PanelClient : IDisposable
{
    private readonly PanelWire wire;
    // Per-connection request/reply ordering; the Rust Actor owns business admission.
    private readonly SemaphoreSlim requestGate = new(1, 1);
    private readonly object pendingGate = new();
    private readonly CancellationTokenSource disconnected = new();
    private PanelSnapshot latestSnapshot;
    private PanelFrontendState presentation;
    private TaskCompletionSource<PanelFrame>? pending;
    private long nextId;
    private PanelRequest? pendingRequest;
    private int disposed, readerStarted;

    private PanelClient(PanelWire wire, PanelFrame attached, int parentId)
    {
        this.wire = wire;
        Attached = attached;
        latestSnapshot = attached.Snapshot!;
        presentation = attached.Presentation!;
        CoreProcessId=parentId;
    }

#if VISUAL_BOUNDARY_CANDIDATE
    public PanelVisualState Visual { get; private set; } = null!;
    public event Action<PanelWireFrame>? VisualNotice;
    public async Task<bool> SendVisualAsync(Func<long,VisualControl?> prepare, CancellationToken cancellationToken = default)
    {
        ObjectDisposedException.ThrowIf(Volatile.Read(ref disposed)!=0,this);
        using var bound=CancellationTokenSource.CreateLinkedTokenSource(cancellationToken,disconnected.Token);
        return await wire.WriteVisualAsync(prepare,bound.Token).ConfigureAwait(false);
    }
#endif
    public PanelFrame Attached { get; }
    public int CoreProcessId { get; }
    public PanelFrontendState Presentation => Volatile.Read(ref presentation);
    public event Action<PanelFrame>? Notice;
    public event Action? Disconnected;
    public Exception? LastDisconnectError { get; private set; }
    public event Action<PanelRequestWait>? RequestWait;

    public static async Task<PanelClient> ConnectAsync(string name, int parentId, bool nativeCore = false,
        PanelFrontendRole expectedRole = PanelFrontendRole.Full)
    {
        if (!PanelProtocol.ValidPipeName(name)) throw new ArgumentException("候选面板地址无效。");
        const uint queryLimitedInformation = 0x1000;
        using var parent = OpenProcess(queryLimitedInformation, false, parentId);
        using var current = Process.GetCurrentProcess();
        string host = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "..", nativeCore ? "RevoCore.exe" : "OpenRevo.Resident.exe"));
        var image = new StringBuilder(32768);
        int length = image.Capacity;
        if (parent.IsInvalid || !QueryFullProcessImageName(parent, 0, image, ref length) ||
            !string.Equals(image.ToString(), host, StringComparison.OrdinalIgnoreCase))
            throw new UnauthorizedAccessException("候选后台身份不匹配。");
        var pipe = new NamedPipeClientStream(".", name, PipeDirection.InOut,
            PipeOptions.Asynchronous, TokenImpersonationLevel.Identification);
        try
        {
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(12));
            await pipe.ConnectAsync(timeout.Token).ConfigureAwait(false);
            if (!PanelPipe.IsServer(pipe, parentId, current.SessionId))
                throw new UnauthorizedAccessException("候选后台的实际管道身份不匹配。");
            // The server sets its owner to the account SID. An elevated token's
            // default owner can be Administrators, which CurrentUserOnly compares.
            using var identity = WindowsIdentity.GetCurrent();
            var owner = pipe.GetAccessControl().GetOwner(typeof(SecurityIdentifier));
            if (identity.User == null || owner != identity.User)
                throw new UnauthorizedAccessException("候选后台的管道所有者与当前账户不匹配。");
            var wire = new PanelWire(pipe);
#if VISUAL_BOUNDARY_CANDIDATE
            if(await wire.ReadVisualAsync(timeout.Token).ConfigureAwait(false) is not AttachedWireFrame visualAttached ||
                visualAttached.Frame.Presentation.Role!=expectedRole ||
                visualAttached.Frame.ProcessCreationFileTime!=(ulong)current.StartTime.ToFileTimeUtc())
                throw new InvalidDataException("Visual attachment/process identity mismatch.");
            var va=visualAttached.Frame;
            var attached=new PanelFrame(15,PanelFrameKind.Attached,Snapshot:va.Snapshot,Draft:va.Draft,
                Wake:va.Wake,WakeTarget:va.WakeTarget,Presentation:va.Presentation);
#else
            var attached = await wire.ReadAsync<PanelFrame>(timeout.Token).ConfigureAwait(false);
#endif
            if (!attached.Valid || attached.Kind != PanelFrameKind.Attached || attached.Presentation?.Role != expectedRole)
                throw new InvalidDataException("候选后台与面板版本不配对。");
            var result=new PanelClient(wire,attached,parentId);
#if VISUAL_BOUNDARY_CANDIDATE
            result.Visual=new(va);
#endif
            return result;
        }
        catch { pipe.Dispose(); throw; }
    }

    [DllImport("kernel32.dll")]
    private static extern SafeProcessHandle OpenProcess(uint access, bool inherit, int processId);
    [DllImport("kernel32.dll", EntryPoint = "QueryFullProcessImageNameW", CharSet = CharSet.Unicode)]
    private static extern bool QueryFullProcessImageName(SafeProcessHandle process, uint flags, StringBuilder image, ref int length);

    public void StartReader()
    {
        if (Interlocked.Exchange(ref readerStarted, 1) == 0) _ = Task.Run(ReadNoticesAsync);
    }

    public async Task<PanelFrame> SendAsync(PanelOperation operation, int? value = null, PanelDraft? draft = null,
        int? expected = null, Guid? trialId = null, long? observedWake = null, PanelOsdAppearance? osdAppearance = null,
        PanelDesktopRequest? desktop = null, byte[]? icc = null, PanelPluginRequest? plugin = null,
        PanelPreferenceRequest? preference = null, PanelLayoutEdit? layout = null, PanelPresentationDemand? demand = null,
        PanelTuningRequest? tuning = null, byte[]? tuningImport = null, PanelMaintenanceRequest? maintenance = null,
        PanelApplicationRequest? application = null, PanelFrontendRequest? frontend = null, long? expectedFrontendLease = null, long? expectedFrontendEpoch = null, Func<Task<bool>>? localSendConfirmation = null)
    {
        // The generated contract owns request/result association and the four
        // migrated domains carry independent facts. Unmigrated operations keep
        // their existing Outcome projection; never infer execution from it.
        if (Volatile.Read(ref readerStarted) == 0) throw new InvalidOperationException("面板接收器尚未启动。");
        if (icc != null && tuningImport != null) throw new ArgumentException("面板请求只接受一个文件。");
        ObjectDisposedException.ThrowIf(Volatile.Read(ref disposed) != 0, this);
        // Capture before waiting on the single send gate: a queued old action
        // retains its original lease and can never acquire a newer UI's grant.
        if(localSendConfirmation!=null&&operation!=PanelOperation.Detach)
            throw new ArgumentException("Local send confirmation is only valid for Detach.");
        var owner = Presentation;
        if(expectedFrontendEpoch.HasValue&&owner.Epoch!=expectedFrontendEpoch.Value)
            throw new IOException("Queued input epoch ended before admission.");
        if(expectedFrontendLease.HasValue&&owner.Lease!=expectedFrontendLease.Value)
            throw new IOException("Queued input lease ended; the intent was not retargeted.");
#if VISUAL_BOUNDARY_CANDIDATE
        if(!Visual.CanSendBusiness(operation))throw new IOException("UI activation barriers are not adopted.");
#endif
        long? lease = operation == PanelOperation.Frontend && frontend?.Action is PanelFrontendAction.Ready or PanelFrontendAction.Yielded
            ? null : owner.Lease;
        if (operation != PanelOperation.Frontend && owner.Phase is not (PanelFrontendPhase.Active or PanelFrontendPhase.Yielding))
            throw new IOException("面板尚未取得活动输入，请等待交接完成。");
        try
        {
            await ObserveWaitAsync(requestGate.WaitAsync(disconnected.Token), operation, "queue", 0).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (Volatile.Read(ref disposed) != 0)
        {
            throw new IOException("后台已断开，请重新读取实际状态。");
        }
        try
        {
            ObjectDisposedException.ThrowIf(Volatile.Read(ref disposed) != 0, this);
            if(expectedFrontendEpoch.HasValue&&Presentation.Epoch!=expectedFrontendEpoch.Value)
                throw new IOException("Queued input epoch changed while awaiting the send owner.");
            // Own the actual request/reply sender before the last local decision.
            // The callback only posts to its HWND owner; it must not send any
            // nested PanelClient request while this gate is held.
            if(localSendConfirmation!=null&&!await localSendConfirmation().ConfigureAwait(false))
                throw new OperationCanceledException("Local detach intent was cancelled before any request write.");
            ObjectDisposedException.ThrowIf(Volatile.Read(ref disposed)!=0,this);
            if(expectedFrontendEpoch.HasValue&&Presentation.Epoch!=expectedFrontendEpoch.Value||
                expectedFrontendLease.HasValue&&Presentation.Lease!=expectedFrontendLease.Value)
                throw new IOException("Detach authority changed inside the send owner.");
#if VISUAL_BOUNDARY_CANDIDATE
            // Only AutoHide's confirmed Detach needs this extra final local
            // check. Regular requests retain their original pre-gate admission,
            // captured lease and server decision; transient same-lease content
            // invalidation while waiting for the send owner is not a failed tail.
            if(operation==PanelOperation.Detach&&localSendConfirmation!=null&&!Visual.CanSendBusiness(operation))
                throw new IOException("UI activation barriers changed before automatic detach.");
#endif
            var reply = new TaskCompletionSource<PanelFrame>(TaskCreationOptions.RunContinuationsAsynchronously);
            long id = ++nextId;
            var request = new PanelRequest(PanelProtocol.Revision, id, operation, value, draft, expected, trialId,
                observedWake, osdAppearance, desktop, plugin, preference, layout, demand, tuning, maintenance, application, lease, frontend);
            if (!request.Valid) throw new ArgumentException("候选面板请求参数不合法。", nameof(operation));
            lock (pendingGate)
            {
                ObjectDisposedException.ThrowIf(Volatile.Read(ref disposed) != 0, this);
                pending = reply;
                pendingRequest = request;
            }
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
            long writeStarted = Stopwatch.GetTimestamp();
            try { await wire.WriteAsync(request, timeout.Token, icc ?? tuningImport).ConfigureAwait(false); }
            catch { ReportWait(operation, "write", id, writeStarted, "failed"); throw; }
            // A late receipt still settles the original transaction. Never replay it on a timer.
            await ObserveWaitAsync(reply.Task, operation, "receipt", id).ConfigureAwait(false);
            return await reply.Task.ConfigureAwait(false);
        }
        finally
        {
            lock (pendingGate) { pending = null; pendingRequest = null; }
            requestGate.Release();
        }
    }

    private async Task ObserveWaitAsync(Task task, PanelOperation operation, string stage, long id)
    {
        long started = Stopwatch.GetTimestamp();
        bool delayed = false;
        try
        {
            try { await task.WaitAsync(TimeSpan.FromSeconds(5)).ConfigureAwait(false); }
            catch (TimeoutException)
            {
                delayed = !task.IsCompleted;
                if (delayed) ReportWait(operation, stage, id, started, "waiting");
                await task.ConfigureAwait(false);
            }
        }
        catch { if (!delayed) ReportWait(operation, stage, id, started, "failed"); throw; }
        finally { if (delayed) ReportWait(operation, stage, id, started, task.IsCompletedSuccessfully ? "completed" : "failed"); }
    }

    private void ReportWait(PanelOperation operation, string stage, long id, long started, string state)
    {
        // Diagnostic consumers must not change request completion or connection lifetime.
        try { RequestWait?.Invoke(new(operation, stage, id, Stopwatch.GetElapsedTime(started).TotalMilliseconds, state)); }
        catch { }
    }

    private async Task ReadNoticesAsync()
    {
        // The paired writer omits only an already-sent unchanged Revision.
        // Restore that ordered cached projection for compact receipts; it is
        // neither a new hardware read nor an optimistic copy of the input.
        try
        {
            while (Volatile.Read(ref disposed) == 0)
            {
#if VISUAL_BOUNDARY_CANDIDATE
                var incoming=await wire.ReadVisualAsync(CancellationToken.None).ConfigureAwait(false);
                if(incoming is AtomicWireFrame atomic)
                {
                    Visual.Receive(atomic.Frame);
                    Volatile.Write(ref presentation,atomic.Frame.Presentation);
                    VisualNotice?.Invoke(incoming); continue;
                }
                if(incoming is ContextWireFrame context)
                { Visual.Receive(context.Frame); VisualNotice?.Invoke(incoming); continue; }
                if(incoming is not BusinessWireFrame business)throw new InvalidDataException("Duplicate visual Attached.");
                var frame=business.Frame;
#else
                var frame = await wire.ReadAsync<PanelFrame>(CancellationToken.None).ConfigureAwait(false);
#endif
                if (!frame.Valid || frame.Kind == PanelFrameKind.Attached)
                    throw new InvalidDataException("候选后台消息无效。");
                lock (pendingGate)
                {
                    // Validate the original request before accepting state or
                    // completing it. A duplicate must not mutate cached state.
                    if (frame.Kind == PanelFrameKind.Result &&
                        (pending == null || pendingRequest == null || pending.Task.IsCompleted ||
                         !PanelContractRules.ValidResultForRequest(pendingRequest, frame)))
                        throw new InvalidDataException("候选后台回执与原请求不匹配。");
                    if (frame.Snapshot is { } received && received.Revision > latestSnapshot.Revision)
                        latestSnapshot = received;
                    if (frame.Presentation is { } next)
                    {
                        var prior = Presentation;
                        if (next.Role != prior.Role || next.Epoch < prior.Epoch || next.Lease > 0 && next.Lease < prior.Lease)
                            throw new InvalidDataException("面板交接消息身份或序号无效。");
                        Volatile.Write(ref presentation, next);
                    }
                    if (frame.Kind == PanelFrameKind.Result)
                    {
                        // Raw wire size/structure was already validated before
                        // hydration. Do not re-encode the restored memory frame.
                        if (frame.Snapshot == null && frame.Outcome != PanelOutcome.Detached &&
                            pendingRequest!.Operation != PanelOperation.ExitResident)
                            frame = frame with { Snapshot = latestSnapshot };
                        if (!pending!.TrySetResult(frame))
                            throw new InvalidDataException("候选后台回执序号无效。");
                    }
                }
                if (frame.Kind != PanelFrameKind.Result)
                {
#if VISUAL_BOUNDARY_CANDIDATE
                    VisualNotice?.Invoke(new BusinessWireFrame(frame));
                    Notice?.Invoke(frame);
#else
                    Notice?.Invoke(frame);
#endif
                }
            }
        }
        catch (Exception) when (Volatile.Read(ref disposed) != 0) { }
        catch (Exception error)
        {
            LastDisconnectError = error;
            Dispose();
            Disconnected?.Invoke();
        }
    }

    public void Dispose()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        disconnected.Cancel();
        #if VISUAL_BOUNDARY_CANDIDATE
        Visual?.Terminal(true);
#endif
        wire.Dispose();
        lock (pendingGate) pending?.TrySetException(new IOException("后台已断开。请在重开后读取状态。"));
    }
}
