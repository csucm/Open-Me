using System.Text.Json;
using OpenRevo.ResidentProtocol;
using OpenRevo.Frontend;

namespace OpenRevo.Mini;

// UI state and input only; the authenticated client is the sole online transport.
// Snapshot is a Core projection, never writable device truth. The explicit
// offline constructor/reply files are fixtures, not a production fallback.
internal sealed partial class MiniSession : IDisposable
{
    private sealed record VisibleSnapshot(PanelSnapshot Snapshot, MiniVisibleDemand Demand);
    private VisibleSnapshot snapshot = null!;
    internal PanelSnapshot Snapshot
    {
        get => Volatile.Read(ref snapshot).Snapshot;
        private set => Volatile.Write(ref snapshot, new VisibleSnapshot(value, MiniVisibleDemand.FromTop(value.Layouts.Mini.Top)));
    }
    private MiniVisibleDemand VisibleDemand => Volatile.Read(ref snapshot).Demand;
    internal string Status { get; private set; } = "离线替身 · 未连接设备";
    private readonly object stateGate = new();
    private readonly PanelPendingActions pending = new();
    private readonly SemaphoreSlim requestGate = new(1, 1);
    internal bool Busy { get { lock (stateGate) return pending.Count != 0 || themeDraining || EditsPending || NoticePending || UiDialogPending; } }
    private bool Pending(string key) { lock (stateGate) return PanelActionKey.ForMiniKey(key) is {} action && pending.Contains(action); }
    private long nextId;
    private readonly string replies, trace;
    internal event Action? Changed;

    internal MiniSession(string snapshot, string replies, string trace)
    {
        var frame = ReadFrame(snapshot);
        if (!frame.Valid || frame.Kind != PanelFrameKind.Attached) throw new InvalidDataException("需要有效的 Attached 协议快照。");
        Snapshot = frame.Snapshot!;
        this.replies = Path.GetFullPath(replies);
        this.trace = Path.GetFullPath(trace);
        // Keep all candidate data under its workspace, including manual preview traces.
        var root = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "..", "..")) + Path.DirectorySeparatorChar;
        if (!this.trace.StartsWith(root, StringComparison.OrdinalIgnoreCase)) throw new InvalidDataException("候选日志必须位于 RevoUI 内。");
        Directory.CreateDirectory(Path.GetDirectoryName(this.trace)!);
    }

    private static PanelFrame ReadFrame(string path)
    {
        if (new FileInfo(path).Length > 32 * 1024) throw new InvalidDataException("离线快照过长。");
#if VISUAL_BOUNDARY_CANDIDATE
        return JsonSerializer.Deserialize(File.ReadAllBytes(path),MiniOfflineJsonContext.Default.PanelFrame)
            ?? throw new InvalidDataException("Empty offline fixture.");
#else
        return PanelWire.DecodeFrame<PanelFrame>(File.ReadAllBytes(path));
#endif
    }

    internal bool Supported(string key) => key == "keyboard" ? Keyboard?.Kind != "None" : Snapshot.Device?.Declared != true || key switch
    {
        "performance" => Snapshot.CanSelectMode || !Snapshot.Active,
        "battery" => Snapshot.CanSetBatteryLimit || !Snapshot.Active,
        "boost" => Snapshot.CanToggleFanBoost || !Snapshot.Active,
        "fn" => Snapshot.Device.SupportsFnLock,
        "touchpad" => Snapshot.Device.SupportsTouchpad != false,
        _ => true
    };

    internal bool? State(string key) => State(key,Snapshot);
    internal static bool? State(string key,PanelSnapshot snapshot) => key switch
    {
        "touchpad" => snapshot.Switches.Touchpad, "win" => snapshot.Switches.WinLock,
        "fn" => snapshot.Switches.FnLock, "camera" => snapshot.Switches.Camera,
        "mic" => snapshot.Switches.Microphone, "boost" => snapshot.FanBoost,
        "osd" => snapshot.Osd.Enabled, "awake" => snapshot.KeepAwake, _ => null
    };

    private bool PhaseAllows(bool allowYielding) => client == null || connected && Presentation?.Phase is {} phase &&
        (phase == PanelFrontendPhase.Active || allowYielding && phase == PanelFrontendPhase.Yielding)
#if VISUAL_BOUNDARY_CANDIDATE
        && (allowYielding || client!.Visual.InputReady)
#endif
        ;
    internal bool Available(string key, int? value = null) => !closing && !NoticePending && PhaseAllows(false) &&
        refreshTrial==null && (key=="theme" || !Pending(key)) && AvailableCore(key,value) && key switch
        {
            "rgb-color" => Keyboard?.ConfirmedRgb?.Rainbow!=true && CanEditKeyboard,
            "rgb-effect" => CanEditKeyboard,
            "keyboard-undo" => !EditsPending && !Pending("keyboard"),
            _ => true
        };
    // Visual capability is stable across another control's in-flight request.
    internal bool VisualAvailable(string key,int? value=null) => AvailableCore(key,value);
    private bool AvailableCore(string key,int? value) => Supported(key) &&
        (key is "expand" or "settings" or "customize" or "theme" or "lighting-more" or "tuning" or "caption-minimize" or "caption-close" || Snapshot.Ready) && key switch
    {
        "performance" => Snapshot.Active && (value == 4 ? Snapshot.Device?.SupportsCustomTuning == true : Snapshot.CanSelectMode),
        "battery" => Snapshot.Active && Snapshot.CanSetBatteryLimit,
        "gpu" => Snapshot.Active && Snapshot.Gpu.Fresh && Snapshot.Gpu.FirmwareMode is >=1 and <=3 && value switch
        { 1 => Snapshot.Gpu.Integrated, 2 => Snapshot.Gpu.Hybrid, 3 => Snapshot.Gpu.Discrete, _ => false },
        "refresh" => Snapshot.Display.Active && Snapshot.Display.Hertz is >1 && value is >1 && Snapshot.Display.Rates.Contains(value.Value),
        "brightness" => Snapshot.Display.Active && Snapshot.Display.Brightness.HasValue,
        "low-refresh" => true,
        "keyboard" => Snapshot.Active && (Keyboard?.Kind == "White" ? Keyboard.MonochromeLevels.Length > 1 : Keyboard?.CanSetRgb == true),
        "keyboard-undo" => Snapshot.Active && Keyboard?.CanUndoRgb == true,
        "expand" or "settings" or "customize" or "theme" or "lighting-more" or "caption-minimize" or "caption-close" => true,
        "tuning" => Snapshot.Device?.SupportsCustomTuning == true,
        "rgb-effect" or "rgb-color" => VisualCanEditKeyboard && Keyboard?.Kind != "White",
        "camera" or "touchpad" => Snapshot.Active && State(key).HasValue,
        "fn" => Snapshot.Active && (State(key).HasValue || Snapshot.Device?.CanSendFnLock == true),
        "mic" or "win" => State(key).HasValue,
        "boost" => Snapshot.Active && Snapshot.CanToggleFanBoost,
        "osd" or "awake" or "screen" => true,
        _ => false
    };

    internal async Task InvokeAsync(string key, int? value = null)
    {
        if (!Available(key, value)) return;
        if(key=="theme") { await QueueThemeAsync(value); return; }
        if (key is "expand" or "settings" or "customize" or "tuning" or "lighting-more")
        { await SwitchAsync(key == "settings" ? PanelWakeTarget.Settings : PanelWakeTarget.Full,
            key switch { "customize"=>"minicustomization", "tuning"=>"tuning", "lighting-more"=>"devices", _=>null }); return; }
        if (key is "gpu" or "brightness" or "refresh" or "low-refresh" or "keyboard-undo")
        { await InvokeControlAsync(key,value); return; }
        var operation = key switch
        {
            "performance" => PanelOperation.SelectMode, "battery" => PanelOperation.SetBatteryLimit,
            "touchpad" => PanelOperation.ToggleTouchpad, "win" => PanelOperation.ToggleWinLock,
            "fn" => value.HasValue ? PanelOperation.SetDeclaredFnLock : PanelOperation.ToggleFnLock,
            "camera" => PanelOperation.ToggleCamera,
            "mic" => PanelOperation.ToggleMicrophone, "boost" => PanelOperation.ToggleFanBoost,
            "awake" => PanelOperation.ToggleKeepAwake, "osd" => PanelOperation.SetOsdEnabled,
            "screen" => PanelOperation.Desktop, _ => throw new ArgumentOutOfRangeException(nameof(key))
        };
        if (key == "osd") value = Snapshot.Osd.Enabled ? 0 : 1;
        var request = new PanelRequest(PanelProtocol.Revision, Interlocked.Increment(ref nextId), operation, value,
            Desktop: key == "screen" ? new PanelScreenOff() : null, FrontendLease: client?.Presentation.Lease ?? 1);
        if (!request.Valid) throw new InvalidDataException("输入参数不合法。");
        var result = await ExecuteRequestAsync(key,request);
        if (key == "performance" && value == 4 && result is { Outcome: PanelOutcome.Rejected, Tuning.Declared.Saved: null })
            await SwitchAsync(PanelWakeTarget.Full,"tuning");
    }

    private async Task<PanelFrame?> ExecuteRequestAsync(string key, PanelRequest request, bool waitForFamily = false,
        Func<bool>? superseded = null)
    {
        // Pending keys prevent duplicate UI work; they do not replace Actor
        // admission or cancel an accepted device transaction during handoff.
        var operation = request.Operation; var value = request.Value;
        if (!request.Valid) throw new InvalidDataException("输入参数不合法。");
        var action = PanelActionKey.ForMiniKey(key) ?? throw new ArgumentOutOfRangeException(nameof(key));
        while (true)
        {
            lock (stateGate) { if (pending.TryBegin(action)) break; }
            if (!waitForFamily) return null;
            await Task.Delay(10).ConfigureAwait(false);
        }
        PanelFrame? completed = null;
        Status = Prefix + "等待回执";
        Changed?.Invoke();
        await requestGate.WaitAsync().ConfigureAwait(false);
        try
        {
            if (client != null && request.FrontendLease != client.Presentation.Lease)
                throw new IOException("面板所有权已变更，未发送排队的旧操作。");
#if VISUAL_BOUNDARY_CANDIDATE
            if(client!=null)await client.Visual.WaitForBusinessAsync(operation,request.FrontendLease??0).ConfigureAwait(false);
#endif
            if(operation==PanelOperation.SetBrightness&&
                (!Snapshot.Ready||!Snapshot.Display.Active||!Snapshot.Display.Brightness.HasValue||refreshTrial!=null))
                throw new IOException("亮度能力已变化，排队终值未发送。");
            Append("request", request, null);
            PanelFrame result;
            if (client != null)
                result = await client.SendAsync(operation, value, expected: request.Expected, trialId: request.TrialId,
                    desktop: request.Desktop, preference: request.Preference,expectedFrontendLease:request.FrontendLease).ConfigureAwait(false);
            else
            {
                await Task.Delay(150).ConfigureAwait(false); // Explicit offline fixture latency only.
                string file = Path.Combine(replies, operation + (value.HasValue ? "-" + value : "") + ".json");
                result = File.Exists(file) ? ReadFrame(file) with { RequestId = request.Id } :
                    new PanelFrame(PanelProtocol.Revision, PanelFrameKind.Result, request.Id,
                        Outcome: PanelOutcome.Unknown, Message: "本动作尚无离线回执样本，实际状态保持未知。");
            }
            if (!result.Valid || result.Kind != PanelFrameKind.Result) throw new InvalidDataException("离线回执不合法。");
            // A template is supplied by the explicit offline source, never inferred from a clicked value.
            // Even CommandSent/failed replies may contain authoritative partial state, as in the old panel.
            if (result.Snapshot is { } snapshot && snapshot.Revision >= Snapshot.Revision) Snapshot = snapshot;
            if (result.Desktop?.Lighting is { } lights) ApplyLighting(lights);
            if (result.Outcome == PanelOutcome.TrialStarted) refreshTrials.Adopt(result.Trial);
            Status = Prefix + (PanelResultPresentation.RequiresFacts(operation, request.Desktop)
                ? PanelResultPresentation.Status(operation, result)
                : OutcomeText(result.Outcome) + (string.IsNullOrEmpty(result.Message) ? "" : " · " + result.Message));
            if(superseded?.Invoke()!=true)QueueNotice(MiniFeedback.FromResult(request,result));
            completed = result;
            Append("result", request, result);
        }
        catch (Exception error)
        {
            Status = Prefix + "失败：" + error.Message;
            if(superseded?.Invoke()!=true&&!MiniFeedback.IsBackground(request))QueueNotice(new("后台操作未完成",error.Message));
            try { Append("failure", request, new(PanelProtocol.Revision, PanelFrameKind.Result, request.Id,
                Outcome: PanelOutcome.Unknown, Message: error.Message)); }
            catch (IOException) { Status += " · 日志写入失败"; }
            catch (UnauthorizedAccessException) { Status += " · 日志无写入权限"; }
        }
        finally
        {
            requestGate.Release();
            lock (stateGate) pending.Complete(action);
            Changed?.Invoke();
        }
        return completed;
    }

    private void Append(string stage, PanelRequest request, PanelFrame? result)
    {
        if (client != null) return; // The Core already owns the actual transaction audit.
        using var buffer = new MemoryStream();
        using (var writer = new Utf8JsonWriter(buffer))
        {
            writer.WriteStartObject();
            writer.WriteString("At", DateTimeOffset.UtcNow);
            writer.WriteString("Source", "offline-fixture");
            writer.WriteString("Stage", stage);
            writer.WritePropertyName("Request"); writer.WriteRawValue(PanelWire.EncodeFrame(request));
            if (result != null) { writer.WritePropertyName("Result"); writer.WriteRawValue(PanelWire.EncodeFrame(result)); }
            writer.WriteEndObject();
        }
        File.AppendAllText(trace, System.Text.Encoding.UTF8.GetString(buffer.ToArray()) + Environment.NewLine);
    }
}

#if VISUAL_BOUNDARY_CANDIDATE
[System.Text.Json.Serialization.JsonSourceGenerationOptions(
    GenerationMode=System.Text.Json.Serialization.JsonSourceGenerationMode.Metadata,
    UnmappedMemberHandling=System.Text.Json.Serialization.JsonUnmappedMemberHandling.Disallow,
    RespectRequiredConstructorParameters=true,RespectNullableAnnotations=true,AllowDuplicateProperties=false)]
[System.Text.Json.Serialization.JsonSerializable(typeof(PanelFrame))]
internal partial class MiniOfflineJsonContext : System.Text.Json.Serialization.JsonSerializerContext { }
#endif
