using OpenRevo.ResidentProtocol;
using OpenRevo.Frontend;

namespace OpenRevo.Mini;

internal sealed partial class MiniSession
{
    // Edit/in-flight values belong to this UI. Only a returned snapshot or
    // lighting readback supplies confirmed state; white-light freshness is
    // limited by the existing 8-second TTL, not refreshed by a clicked level.
    private PanelLightingSnapshot? lighting;
    private PanelSetKeyboardRgb? lastLitRgb;
    private uint? lastStaticRgb;
    private readonly RefreshTrialState refreshTrials = new();
    private readonly BrightnessEdits brightnessEdits = new(BrightnessEditPolicy.Mini);
    private readonly KeyboardEdits keyboardEdits = new();
    private Task brightnessEditWork = Task.CompletedTask, keyboardEditWork = Task.CompletedTask;
    private long brightnessPendingLease;
    private bool pendingRgbModeReadback;
    private bool keyboardUndoing, keyboardDraining, brightnessDraining;
    private int? themeRequested;
    private long themeRevision,themeLease;
    private bool themeDraining;
    private Task themeWork=Task.CompletedTask;
    internal int NextThemeTarget(bool currentlyDark)
    {
        lock(stateGate)
        {
            int confirmed=Snapshot.Preferences.Theme;
            return (themeRequested??(confirmed is 1 or 2?confirmed:currentlyDark?2:1))==2?1:2;
        }
    }
    private Task QueueThemeAsync(int? value)
    {
        if(value is not (1 or 2))return Task.CompletedTask;
        TaskCompletionSource? completion=null;
        Task work;
        lock(stateGate)
        {
            // A later lease never joins a worker that still owns the old one.
            if(themeDraining&&themeLease!=(Presentation?.Lease??1))return Task.CompletedTask;
            themeRequested=value;themeRevision++;
            if(!themeDraining)
            {
                themeLease=Presentation?.Lease??1;
                completion=new(TaskCreationOptions.RunContinuationsAsynchronously);
                themeWork=completion.Task;themeDraining=true;
            }
            work=themeWork;
        }
        if(completion!=null)_=DrainThemeAsync(completion);
        return work;
    }
    private async Task DrainThemeAsync(TaskCompletionSource completion)
    {
        try
        {
            while(true)
            {
                int value;long revision,lease;
                lock(stateGate){value=themeRequested!.Value;revision=themeRevision;lease=themeLease;}
                // Keep the originating lease. WaitForBusiness inside the shared
                // transport still enforces current phase/context/prepared ACK.
                var result=await ExecuteRequestAsync("theme",
                    Request(PanelOperation.Preferences,preference:new(PanelPreferenceKind.Theme,Number:value)) with {FrontendLease=lease},
                    waitForFamily:true,superseded:()=>{lock(stateGate)return themeRevision!=revision;}).ConfigureAwait(false);
                lock(stateGate)
                {
                    bool confirmed=result?.Outcome==PanelOutcome.ConfigurationSaved;
                    if(!confirmed||themeRevision==revision||themeRequested==value&&Snapshot.Preferences.Theme==value)
                    {
                        themeRequested=null;themeDraining=false;completion.TrySetResult();return;
                    }
                }
                // A distinct newer click may follow a successful confirmation;
                // a failed request is terminal and is never replayed here.
            }
        }
        catch(Exception error)
        {
            lock(stateGate){themeRequested=null;themeDraining=false;completion.TrySetException(error);}
            Status=Prefix+"主题设置未完成："+error.Message;
            RecordFailure("mini.theme",error);
        }
        finally{Changed?.Invoke();}
    }
    internal int LastKeyboardLevel { get; private set; }=3;
    internal bool EditsPending { get { lock(stateGate) return brightnessEdits.PendingTarget != null || keyboardEdits.Pending != null || !brightnessEditWork.IsCompleted || !keyboardEditWork.IsCompleted; } }
    internal PanelKeyboardSnapshot? Keyboard => lighting?.Keyboard;
    private PanelRefreshTrial? refreshTrial => refreshTrials.Current;
    internal PanelRefreshTrial? RefreshTrial => refreshTrials.Current;
    internal int? DisplayedBrightness { get { lock(stateGate) return brightnessEdits.ShownTarget ?? Snapshot.Display.Brightness; } }
    internal int? DisplayedMonochrome { get { lock(stateGate) return keyboardEdits.ShownRequest is PanelSetMonochrome edit ? edit.Level : MonochromeLevel; } }
    internal PanelSetKeyboardRgb? DisplayedRgb
    {
        get
        {
            lock (stateGate)
            {
                return keyboardEdits.ShownRequest is PanelSetKeyboardRgb rgb
                    ? (keyboardEdits.ShownLevelOnly ? ResolveRgbLevel(rgb) : rgb)
                    : Keyboard?.ConfirmedRgb;
            }
        }
    }
    internal int? MonochromeLevel => ResolveMonochromeLevel(Snapshot, DateTimeOffset.UtcNow);
    // Current read facts come from the adopted snapshot. A late command payload
    // may settle its request, but receiving it cannot renew a device sample.
    internal static int? ResolveMonochromeLevel(PanelSnapshot snapshot, DateTimeOffset nowUtc) =>
        snapshot.Switches.MonochromeAt is { } at && nowUtc-at <= TimeSpan.FromSeconds(8)
            ? snapshot.Switches.MonochromeLevel : null;
    internal static readonly (string Name,uint Rgb)[] ColorPresets =
    [ ("冰晶蓝",0x29b6f2),("机械青",0x12c7bf),("电竞紫",0x9662ed),("极光绿",0x13af7d),
      ("烈焰红",0xf5436a),("暖阳金",0xffc83d),("幻影粉",0xed4ba0),("纯净白",0xe7ecf2) ];

    private PanelRequest Request(PanelOperation operation,int? value=null,int? expected=null,Guid? trial=null,
        PanelDesktopRequest? desktop=null,PanelPreferenceRequest? preference=null) =>
        new(PanelProtocol.Revision,Interlocked.Increment(ref nextId),operation,value,Expected:expected,TrialId:trial,
            Desktop:desktop,Preference:preference,FrontendLease:client?.Presentation.Lease??1);

    private void ApplyLighting(PanelLightingSnapshot value)
    {
        lock (stateGate)
        {
            lighting = value;
            if (value.Keyboard?.ConfirmedRgb is { Level: > 0 } rgb)
            {
                lastLitRgb = rgb;
                if (!rgb.Rainbow) lastStaticRgb = rgb.Rgb;
                LastKeyboardLevel = rgb.Level;
            }
        }
    }
    private async Task ReadVisibleControlsAsync()
    {
        if (client != null && Presentation?.Phase != PanelFrontendPhase.Active || !Snapshot.Ready) return;
        if (VisibleDemand.Lighting)
            await ExecuteRequestAsync("keyboard",Request(PanelOperation.Desktop,desktop:new PanelReadDesktop(PanelDesktopGroup.Lighting))).ConfigureAwait(false);
        if (VisibleDemand.Gpu)
        {
            if (client != null && Presentation?.Phase != PanelFrontendPhase.Active) return;
            await ExecuteRequestAsync("gpu",Request(PanelOperation.ReadGpu)).ConfigureAwait(false);
        }
        if (VisibleDemand.Display && (!Snapshot.Display.Active || !Snapshot.Display.Brightness.HasValue))
            await ExecuteRequestAsync("display",Request(PanelOperation.ReadDisplay)).ConfigureAwait(false);
    }
    private async Task InvokeControlAsync(string key,int? value)
    {
        PanelRequest request = key switch
        {
            "gpu" => Request(PanelOperation.SelectGpu,value,Snapshot.Gpu.FirmwareMode),
            "refresh" => Request(PanelOperation.BeginRefresh,value,Snapshot.Display.Hertz),
            "brightness" => Request(PanelOperation.SetBrightness,value),
            "low-refresh" => Request(PanelOperation.Desktop,desktop:new PanelSetLowRefresh(!Snapshot.LowRefreshOnBattery)),
            "keyboard-undo" => Request(PanelOperation.Desktop,desktop:new PanelUndoKeyboardRgb()),
            _ => throw new ArgumentOutOfRangeException(nameof(key))
        };
        if(key=="keyboard-undo")keyboardUndoing=true;
        try { await ExecuteRequestAsync(key=="keyboard-undo"?"keyboard":key,request).ConfigureAwait(false); }
        finally { if(key=="keyboard-undo"){keyboardUndoing=false;Changed?.Invoke();} }
    }
    internal async Task CompleteRefreshAsync(bool keep)
    {
        var trial=refreshTrial;
        if(trial==null)return;
        try
        {
            await ExecuteRequestAsync("refresh",Request(RefreshTrialState.Completion(keep),trial:trial.Id)).ConfigureAwait(false);
        }
        finally { refreshTrials.Settle(trial.Id); Changed?.Invoke(); }
    }
    internal async Task CompleteRefreshResponseAsync(Task<bool> response)
    {
        try { await CompleteRefreshAsync(await response.ConfigureAwait(false)).ConfigureAwait(false); }
        catch(Exception error){Status="刷新率未确认："+error.Message;Changed?.Invoke();}
    }
    internal bool CanEditBrightness => CanEditBrightnessCore(false);
    internal bool VisualCanEditBrightness => Snapshot.Ready&&Snapshot.Display.Active&&Snapshot.Display.Brightness.HasValue;
    private bool CanEditBrightnessCore(bool allowYielding,bool ignoreNotice=false) => !closing &&
        (!NoticePending || allowYielding && ignoreNotice) && PhaseAllows(allowYielding) &&
        VisualCanEditBrightness&&refreshTrial==null;
    internal bool CanEditKeyboard => CanEditKeyboardCore(false);
    internal bool VisualCanEditKeyboard => Snapshot.Ready&&Snapshot.Active&&
        (Keyboard?.Kind=="White"?Keyboard.MonochromeLevels.Length>1:Keyboard?.CanSetRgb==true);
    private bool CanEditKeyboardCore(bool allowYielding) => !closing&&!NoticePending&&PhaseAllows(allowYielding)&&
        VisualCanEditKeyboard&&refreshTrial==null&&!keyboardUndoing;
    internal void QueueBrightness(int value,bool finalCommit=false,long? editingLease=null)
    {
        bool settling=finalCommit&&editingLease==Presentation?.Lease&&CanEditBrightnessCore(true,true)
#if VISUAL_BOUNDARY_CANDIDATE
            &&(!Online||client!.Visual.Authority?.WindowStatus!=WindowStatus.Revoked)
#endif
            ;
        if((!CanEditBrightness&&!settling)||value is <10 or >100)
        {if(finalCommit)RecordFailure("mini.brightness.final-not-sent",new IOException("Brightness capability or editing authority ended."));return;}
        TaskCompletionSource? completion;
        lock(stateGate)
        {
            brightnessPendingLease=Presentation?.Lease??1;
            long due = finalCommit ? 0 : Environment.TickCount64 + BrightnessEdits.CoalesceMilliseconds;
            brightnessEdits.Offer(value, due, finalCommit);
            completion=RegisterBrightnessDrain();
        }
        if(completion!=null)_=DrainBrightnessAsync(completion);
        Changed?.Invoke();
    }
    internal void QueueMonochrome(int level,bool finalCommit=false)
    {
        if(!CanEditKeyboard || Keyboard?.Kind!="White" || !Keyboard.MonochromeLevels.Contains(level))return;
        QueueKeyboard(new PanelSetMonochrome(level),finalCommit);
    }
    private void QueueRgb(uint rgb,int level,bool rainbow,bool finalCommit=false,bool levelOnly=false,
        bool modeChange=false)
    {
        if(!CanEditKeyboard||Keyboard?.Kind=="White"||rgb>0xffffff||level is <0 or >4)return;
        if(level==0&&DisplayedRgb is{Level:>0} previous)LastKeyboardLevel=previous.Level;
        if(Keyboard?.CommandOnly==true&&level>0)level=1;
        if(level>0)LastKeyboardLevel=level;
        QueueKeyboard(new PanelSetKeyboardRgb(rgb, level, rainbow), finalCommit, levelOnly, modeChange);
    }
    internal void QueueRgbLevel(int level, bool finalCommit)
    {
        // Queue the level intent, then resolve its color after preceding writes and reads settle.
        QueueRgb(0, level, false, finalCommit, levelOnly: true);
    }
    private void QueueKeyboard(PanelDesktopRequest value,bool finalCommit,bool levelOnly=false,
        bool modeChange=false)
    {
        TaskCompletionSource? completion;
        lock(stateGate)
        {
            if(!keyboardEdits.Offer(value,finalCommit?0:Environment.TickCount64+100,levelOnly))return;
            pendingRgbModeReadback=modeChange;
            completion=RegisterKeyboardDrain();
        }
        if(completion!=null)_=DrainKeyboardAsync(completion);
        Changed?.Invoke();
    }
    // Called under stateGate; no callbacks or async work begin under this lock.
    private TaskCompletionSource? RegisterKeyboardDrain()
    {
        if(keyboardDraining||keyboardEdits.Pending==null)return null;
        var completion=new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        keyboardDraining=true;
        keyboardEditWork=completion.Task;
        return completion;
    }
    // stateGate owns queue-empty and worker retirement together, as for keyboard.
    private TaskCompletionSource? RegisterBrightnessDrain()
    {
        if(brightnessDraining||brightnessEdits.PendingTarget==null)return null;
        var completion=new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        brightnessDraining=true;brightnessEditWork=completion.Task;return completion;
    }
    private bool BrightnessIntentSuperseded()
    {lock(stateGate)return brightnessEdits.HasNewerPending;}
    private async Task DrainBrightnessAsync(TaskCompletionSource completion)
    {
        try
        {
            while(true)
            {
                int value;long delay,lease;
                lock(stateGate)
                {
                    lease=brightnessPendingLease;
                    if(!brightnessEdits.TryTake(Environment.TickCount64,
                        closing||Presentation?.Phase==PanelFrontendPhase.Yielding,out value,out delay))
                    {
                        brightnessDraining=false;completion.TrySetResult();return;
                    }
                }
                if(delay>0){await Task.Delay((int)delay).ConfigureAwait(false);continue;}
                try {await ExecuteRequestAsync("brightness",Request(PanelOperation.SetBrightness,value) with {FrontendLease=lease},
                    waitForFamily:true,superseded:BrightnessIntentSuperseded).ConfigureAwait(false);}
                finally {lock(stateGate)brightnessEdits.Settle(value);Changed?.Invoke();}
            }
        }
        catch(Exception error)
        {
            TaskCompletionSource? successor;
            lock(stateGate){brightnessDraining=false;successor=RegisterBrightnessDrain();}
            if(successor!=null)_=DrainBrightnessAsync(successor);
            completion.TrySetException(error);
        }
    }
    private async Task DrainKeyboardAsync(TaskCompletionSource completion)
    {
        try
        {
            while(true)
            {
                PanelDesktopRequest? value; long delay; bool readColor = false;
                lock(stateGate)
                {
                    if(!keyboardEdits.TryTake(Environment.TickCount64,
                        closing||Presentation?.Phase==PanelFrontendPhase.Yielding,out value,out delay))
                    {
                        keyboardDraining=false;
                        completion.TrySetResult();
                        return;
                    }
                    if (delay <= 0 && value is PanelSetKeyboardRgb rgb)
                    {
                        var confirmed = Keyboard?.ConfirmedRgb;
                        if (keyboardEdits.InFlightLevelOnly) value = ResolveRgbLevel(rgb);
                        else if (pendingRgbModeReadback && confirmed?.Rainbow == true &&
                            !rgb.Rainbow && rgb.Level > 0 && lastStaticRgb is { } color)
                            value = rgb with { Rgb = color };
                        readColor = Keyboard?.CommandOnly == false &&
                            (pendingRgbModeReadback || confirmed?.Level == 0 && rgb.Level > 0);
                    }
                }
                if(delay>0){await Task.Delay((int)delay).ConfigureAwait(false);continue;}
                var request = Request(PanelOperation.Desktop, desktop: value);
                try
                {
                    var result = await ExecuteRequestAsync("keyboard", request, waitForFamily: true).ConfigureAwait(false);
                    if (readColor && result?.Outcome == PanelOutcome.ReadbackConfirmed &&
                        !closing && PhaseAllows(false) && Presentation?.Lease == request.FrontendLease)
                    {
                        // A mode or power-on acknowledgement can precede the firmware restoring color.
                        var refresh = Request(PanelOperation.Desktop, desktop: new PanelReadDesktop(PanelDesktopGroup.Lighting))
                            with { FrontendLease = request.FrontendLease };
                        await ExecuteRequestAsync("keyboard", refresh, waitForFamily: true).ConfigureAwait(false);
                    }
                }
                finally
                {
                    lock (stateGate) keyboardEdits.Settle(discardRepeatedEdit: false);
                    Changed?.Invoke();
                }
            }
        }
        catch(Exception error)
        {
            TaskCompletionSource? successor;
            lock(stateGate)
            {
                keyboardDraining=false;
                successor=RegisterKeyboardDrain();
            }
            if(successor!=null)_=DrainKeyboardAsync(successor);
            completion.TrySetException(error);
        }
    }
    // The state gate keeps the selected level and the confirmed color coherent.
    private PanelSetKeyboardRgb ResolveRgbLevel(PanelSetKeyboardRgb level)
    {
        var confirmed = Keyboard?.ConfirmedRgb;
        var color = confirmed is { Level: > 0 } ? confirmed : lastLitRgb ?? confirmed;
        return level with { Rgb = color?.Rgb ?? 0x12c7bf,
            Rainbow = level.Level > 0 && (color?.Rainbow ?? true) };
    }
    internal void QueueRgb(PanelSetKeyboardRgb requested,bool finalCommit=false,bool modeChange=false)
    {
        if(requested.Valid)QueueRgb(requested.Rgb,requested.Level,requested.Rainbow,finalCommit,modeChange:modeChange);
    }
    private static string OutcomeText(PanelOutcome? outcome)=>outcome switch
    {
        PanelOutcome.Applied=>"已完成",PanelOutcome.ReadbackConfirmed=>"已回读确认",PanelOutcome.CommandSent=>"命令已发送 · 尚未回读确认",
        PanelOutcome.Rejected=>"操作未受理",PanelOutcome.Busy=>"后台忙",PanelOutcome.Unknown=>"实际结果未知",
        PanelOutcome.ConfigurationSaved=>"配置已保存",PanelOutcome.ConfigurationSaveFailed=>"配置保存失败",
        PanelOutcome.TrialStarted=>"刷新率正在试用",PanelOutcome.Detached=>"已藏盘",_=>"实际结果未知"
    };
}
