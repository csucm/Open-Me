using OpenRevo.ResidentProtocol;

namespace OpenRevo.Frontend;

public enum BrightnessEditPolicy { Full, Mini }

// Pure UI intent. Callers own locks, workers, lease admission and confirmed state.
public sealed class BrightnessEdits(BrightnessEditPolicy policy)
{
    public const int CoalesceMilliseconds = 70;

    public int? PendingTarget { get; private set; }
    public int? InFlightTarget { get; private set; }
    public long DueAt { get; private set; }
    private long pendingRevision, inFlightRevision;
    private bool pendingRequiresWrite;
    public bool InFlightRequiresWrite {get;private set;}
    public bool HasNewerPending => PendingTarget!=null&&pendingRevision!=inFlightRevision;
    public int? ShownTarget => policy == BrightnessEditPolicy.Full
        ? PendingTarget : PendingTarget ?? InFlightTarget;

    public void Offer(int value, long dueAt, bool requireWrite=false)
    {
        // A release is a new final intent even when the endpoint equals a write
        // already in flight. That old completion cannot consume the new intent.
        bool waiting=PendingTarget!=null&&
            (policy==BrightnessEditPolicy.Mini||InFlightTarget==null||pendingRevision!=inFlightRevision);
        // A fixed merge window submits during a steady drag. New samples update
        // the target, not a trailing debounce deadline; a release brings it forward.
        if(!waiting||dueAt==0)DueAt=dueAt;
        else DueAt=Math.Min(DueAt,dueAt);
        if(PendingTarget!=value||requireWrite)++pendingRevision;
        pendingRequiresWrite|=requireWrite;
        PendingTarget = value;
    }

    // The Full topology adapter can clear its draft independently of an accepted write.
    public void ReplacePending(int? value)
    {PendingTarget=value;if(value==null)pendingRequiresWrite=false;}

    public bool TryTake(long now, bool bypassDelay, out int target, out long delay)
    {
        target = PendingTarget ?? 0;
        delay = PendingTarget == null || bypassDelay ? 0 : DueAt - now;
        if (PendingTarget == null) return false;
        if (delay <= 0)
        {
            InFlightTarget = target;
            inFlightRevision=pendingRevision;
            InFlightRequiresWrite=pendingRequiresWrite;
            pendingRequiresWrite=false;
            if (policy == BrightnessEditPolicy.Mini) PendingTarget = null;
        }
        return true;
    }

    public void Settle(int target)
    {
        // Full folds a repeated latest target into this completion. Mini keeps it
        // as another pending write, as its original continuous-input loop did.
        if (policy == BrightnessEditPolicy.Full && PendingTarget == target&&pendingRevision==inFlightRevision)
            PendingTarget = null;
        InFlightTarget = null;
        InFlightRequiresWrite=false;
    }
    public void ReleaseInFlight() {InFlightTarget=null;InFlightRequiresWrite=false;}
}

// The Core alone starts, confirms and times out the hardware trial. This state
// keeps its returned ticket; settling an old response cannot clear a newer one.
public sealed class RefreshTrialState
{
    public PanelRefreshTrial? Current { get; private set; }
    public PanelRefreshTrial? Adopt(PanelRefreshTrial? trial) => Current = trial;
    public void Settle(Guid id)
    {
        if (Current?.Id == id) Current = null;
    }
    public static int RemainingMilliseconds(PanelRefreshTrial trial, DateTimeOffset nowUtc,
        bool miniPolicy = false) => miniPolicy
        ? (int)Math.Clamp((trial.Deadline - nowUtc).TotalMilliseconds, 1, 15000)
        : Math.Clamp((int)(trial.Deadline - nowUtc).TotalMilliseconds, 1, 15000);
    public static PanelOperation Completion(bool keep) =>
        keep ? PanelOperation.KeepRefresh : PanelOperation.RestoreRefresh;
}

public readonly record struct PanelActionKey(PanelOperation Operation, object? Target = null)
{
    public static PanelActionKey ForRequest(PanelOperation operation, PanelDesktopRequest? desktop,
        PanelPreferenceRequest? preference, PanelMaintenanceRequest? maintenance,
        PanelApplicationRequest? application) => operation switch
    {
        PanelOperation.Release => new(PanelOperation.Takeover),
        PanelOperation.SetDeclaredFnLock => new(PanelOperation.ToggleFnLock),
        PanelOperation.ReadGpu => new(PanelOperation.SelectGpu),
        PanelOperation.KeepRefresh or PanelOperation.RestoreRefresh => new(PanelOperation.BeginRefresh),
        PanelOperation.Preferences => new(operation, preference?.Kind),
        PanelOperation.Application => new(operation, application?.Action),
        PanelOperation.Maintenance => new(operation, maintenance?.Action == PanelMaintenanceAction.Reset
            ? PanelMaintenanceAction.Migrate : maintenance?.Action),
        PanelOperation.Desktop => new(operation, desktop switch
        {
            PanelSetPowerPolicy policy => (typeof(PanelSetPowerPolicy), policy.Key),
            PanelSetLightingZone zone => (typeof(PanelSetLightingZone), zone.Zone),
            PanelSetKeyboardRgb => typeof(PanelUndoKeyboardRgb),
            PanelImportIcc => typeof(PanelApplyIcc),
            PanelRecoverPowerPlans => typeof(PanelSelectPowerPlan),
            _ => desktop?.GetType()
        }),
        _ => new(operation)
    };

    // Mini's existing admission families deliberately differ from Full's. In
    // particular all keyboard edits/reads/undo share one Mini family, while a
    // display read is independent of a brightness edit. Unknown UI keys are not
    // executable actions and must still be queryable as not pending.
    public static PanelActionKey? ForMiniKey(string key) => key switch
    {
        "performance" => new(PanelOperation.SelectMode),
        "battery" => new(PanelOperation.SetBatteryLimit),
        "gpu" => new(PanelOperation.SelectGpu),
        "refresh" => new(PanelOperation.BeginRefresh),
        "brightness" => new(PanelOperation.SetBrightness),
        "display" => new(PanelOperation.ReadDisplay),
        "keyboard" or "keyboard-undo" => new(PanelOperation.Desktop, typeof(PanelUndoKeyboardRgb)),
        "low-refresh" => new(PanelOperation.Desktop, typeof(PanelSetLowRefresh)),
        "theme" => new(PanelOperation.Preferences, PanelPreferenceKind.Theme),
        "touchpad" => new(PanelOperation.ToggleTouchpad),
        "win" => new(PanelOperation.ToggleWinLock),
        "fn" => new(PanelOperation.ToggleFnLock),
        "camera" => new(PanelOperation.ToggleCamera),
        "mic" => new(PanelOperation.ToggleMicrophone),
        "boost" => new(PanelOperation.ToggleFanBoost),
        "awake" => new(PanelOperation.ToggleKeepAwake),
        "osd" => new(PanelOperation.SetOsdEnabled),
        "screen" => new(PanelOperation.Desktop, typeof(PanelScreenOff)),
        _ => null
    };
}

public sealed class PanelPendingActions
{
    private readonly Dictionary<PanelActionKey, int> counts = [];
    public int Count => counts.Count;
    public bool Contains(PanelActionKey key) => counts.ContainsKey(key);
    public bool TryBegin(PanelActionKey key, bool allowConcurrent = false)
    {
        int count = counts.GetValueOrDefault(key);
        if (count != 0 && !allowConcurrent) return false;
        counts[key] = count + 1;
        return true;
    }
    public void Complete(PanelActionKey key)
    {
        if (!counts.TryGetValue(key, out int count)) return;
        if (count <= 1) counts.Remove(key);
        else counts[key] = count - 1;
    }
}
