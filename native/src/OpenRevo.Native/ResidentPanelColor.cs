
#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif

using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
    private PanelColorSnapshot? residentColor;
    private PanelSetColor? residentColorEdit;
    private (string? Device, bool Active)? residentColorDisplay;
    private bool residentColorReading;
    private readonly SemaphoreSlim residentColorWrites=new(1,1);
    private bool residentFlushingColor;
    // Draft/handoff text is not a queued command. Only explicit actions create commits.
    private sealed class ColorCommit(string preset,bool? explicitEnabled,bool factory,long lease,long revision,long dueAt)
    {
        internal readonly string Preset=preset;
        internal readonly bool? ExplicitEnabled=explicitEnabled;
        internal readonly bool Factory=factory;
        internal readonly long Lease=lease;
        internal long Revision=revision,DueAt=dueAt;
        internal bool Continuous;
        internal PanelColorValues? Values;
        internal readonly Dictionary<ColorParameter,double> Parameters=[];
        internal readonly TaskCompletionSource Completion=new(TaskCreationOptions.RunContinuationsAsynchronously);
    }
    private readonly List<ColorCommit> residentColorQueue=[];
    private bool residentColorDraining;
    private long residentColorDraftRevision;
    private bool? residentColorDesiredEnabled;
    private TaskCompletionSource colorQueueChanged=new(TaskCreationOptions.RunContinuationsAsynchronously);
    private string? residentColorFailure;
    private void SignalColorQueue()
    {
        var prior=colorQueueChanged;
        colorQueueChanged=new(TaskCreationOptions.RunContinuationsAsynchronously);
        prior.TrySetResult();
    }
    private Task QueueResidentColor(bool continuous,bool? enabledOverride,ColorParameter? parameter=null,bool factory=false)
    {
        if(colorDraft?.Id is not {} id||closed||residentExiting&&!(residentSettlingExitGesture&&parameter!=null&&!continuous)||residentDetaching&&!residentFlushingColor||
            residentClient is not {} client)return Task.CompletedTask;
        bool enabled=enabledOverride??residentColorDesiredEnabled??(PaintColorEnabled==true);
        residentColorDesiredEnabled=enabled;
        long revision=++residentColorDraftRevision,lease=client.Presentation.Lease;
        ColorCommit work;
        if(parameter!=null&&residentColorQueue.LastOrDefault() is {Continuous:true} tail&&
            tail.Preset==id&&tail.Lease==lease&&tail.ExplicitEnabled==enabledOverride)
        {work=tail;work.Revision=revision;if(!continuous)work.DueAt=0;}
        else
        {
            work=new(id,enabledOverride,factory,lease,revision,continuous?Environment.TickCount64+100:0);
            work.Continuous=parameter!=null;
            // Full values are only an explicit submit/import. Toggles, selection and
            // factory reset operate on ordered confirmed state, never restored text.
            if(!factory&&parameter==null&&enabledOverride==null)
                work.Values=ResidentColorIntent(colorDraft,enabled).Values;
            residentColorQueue.Add(work);
        }
        if(parameter is {} key&&colorDraft.Get(key) is double value)work.Parameters[key]=value;
        residentColorEdit=ResidentColorIntent(colorDraft,enabled); // handoff draft only
        residentColorFailure=null;colorPending=true;SignalColorQueue();
        if(!residentColorDraining)
        {
            residentColorDraining=true;
            var completion=new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            colorEditWork=completion.Task;
            _=DrainResidentColorAsync(completion);
        }
        return work.Completion.Task;
    }
    private async Task DrainResidentColorAsync(TaskCompletionSource completion)
    {
        try
        {
            while(residentColorQueue.Count>0)
            {
                var work=residentColorQueue[0];
                long delay=work.DueAt-Environment.TickCount64;
                if(delay>0&&!residentFlushingColor)
                {await Task.WhenAny(Task.Delay((int)delay),colorQueueChanged.Task);continue;}
                // Remove at the serial send boundary. New input coalesces only pending,
                // never mutates an in-flight command or crosses a discrete barrier.
                residentColorQueue.RemoveAt(0);
                try
                {
                    if(residentClient==null||residentClient.Presentation.Lease!=work.Lease)
                        throw new IOException("色彩操作原租约已结束，未发送旧意图。");
#if VISUAL_BOUNDARY_CANDIDATE
                    await residentClient.Visual.WaitForBusinessAsync(PanelOperation.Desktop,work.Lease);
#endif
                    if(!PaintColorEnabled.HasValue||residentSnapshot?.Ready!=true)
                        throw new IOException("色彩功能当前不可用，排队意图未发送。");
                    // Only an explicit switch/preset owns its enabled intent.
                    // Parameters/reset follow the preceding settled state, so a
                    // failed switch cannot be replayed by a later unrelated edit.
                    bool enabled=work.ExplicitEnabled??PaintColorEnabled.Value;
                    PanelColorValues? values=work.Values;
                    if(work.Parameters.Count>0)
                    {
                        var confirmed=residentColor?.Presets.FirstOrDefault(p=>p.Id==work.Preset);
                        var draft=CreateResidentColorDraft(confirmed)??throw new IOException("色彩预设当前值不可用，未发送排队编辑。");
                        foreach(var (key,value) in work.Parameters)draft.Set(key,value);
                        values=ResidentColorIntent(draft,enabled).Values;
                    }
                    await SendResidentColorAsync(new(work.Preset,enabled,Values:values,Factory:work.Factory),work.Lease);
                    if(work.Revision==residentColorDraftRevision&&residentColorQueue.Count==0)
                    {residentColorEdit=null;residentColorFailure=null;colorDraft=CreateResidentColorDraft(residentColor?.ActivePreset);}
                    work.Completion.TrySetResult();
                }
                catch(Exception error)
                {
                    if (work.Revision == residentColorDraftRevision) residentColorDesiredEnabled = null;
                    residentColorFailure=error.Message;
                    actions.Add("色彩提交未确认："+error.Message);
                    DiagnosticLog.Failure("resident.color.commit",error);
                    // This generation is terminally failed. It is not re-enqueued by
                    // leaving the page, yielding, hiding or exiting.
                    work.Completion.TrySetException(error);
                }
            }
        }
        finally
        {
            residentColorDraining=false;colorPending=false;
            residentColorDesiredEnabled=null;
            completion.TrySetResult(); // flush drains outcomes, not a failed task latch
            if(!closed)SyncColorServices();
        }
    }


    
#if RESIDENT_PANEL_HOST
private bool? PaintColorEnabled => residentColor?.RuntimeEnabled;
#else
private bool? PaintColorEnabled => residentClient != null ? residentColor?.RuntimeEnabled : serviceColor?.RuntimeEnabled;
#endif

    
#if RESIDENT_PANEL_HOST
private bool PaintColorAvailable => PaintColorEnabled.HasValue && colorDraft != null && !closed && !ResidentSessionChanging;
#else
private bool PaintColorAvailable => PaintColorEnabled.HasValue &&
        (residentClient != null ? colorDraft != null && !closed && !ResidentSessionChanging : !colorServicesBusy);
#endif

    private Microsoft.UI.Xaml.Controls.ToggleSwitch PaintResidentColorToggle(string name)
    {
        bool PresentedEnabled() => (residentColorDesiredEnabled ?? PaintColorEnabled) == true;

        var toggle = PaintSwitch.Create(name, PresentedEnabled(), async value =>
        {
            if (!PaintColorAvailable)
            {
                RefreshPaintedState();
                return;
            }

#if VISUAL_BOUNDARY_CANDIDATE
            RecordVisualWindowState("resident.visual.color-toggle.requested");
#endif
            try { await QueueResidentColor(false, value); }
            catch (Exception error) { if (!closed) await ShowMessage("设置未完成", error.Message); }
            finally
            {
#if VISUAL_BOUNDARY_CANDIDATE
                RecordVisualWindowState("resident.visual.color-toggle.settled");
#endif
                RefreshPaintedState();
            }
        });
        toggle.IsEnabled = PaintColorAvailable;
        paintBindings.Add(() =>
        {
            PaintSwitch.SetReadback(toggle, PresentedEnabled());
            toggle.IsEnabled = PaintColorAvailable;
        });
        return toggle;
    }

    private bool ResidentIccAvailable => residentColor?.Icc is { } icc && displayState is { Active: true } display &&
        icc.Device == display.DeviceName && !PanelActionBusy(PanelOperation.Desktop, typeof(PanelApplyIcc));

    private async Task ReadResidentColorAsync()
    {
        if (!residentFirstFrameReady || residentColorReading || residentDetaching || closed || residentSnapshot?.Ready != true) return;
        var display = residentSnapshot.Display;
        var key = (display.Device, display.Active);
        if (residentColorDisplay == key) return;
        residentColorReading = true;
        try
        {
            var result = await SendResidentAsync(PanelOperation.Desktop,
                desktop: new PanelReadDesktop(PanelDesktopGroup.Color), backgroundRead: true);
            if (result.Outcome == PanelOutcome.Applied && result.Desktop?.Color != null) residentColorDisplay = key;
        }
        catch (Exception error) { if (!closed) actions.Add("后台色彩读取：" + error.Message); }
        finally { residentColorReading = false; }
    }

    private void ApplyResidentColor(PanelColorSnapshot snapshot)
    {
        residentColor = snapshot;
        var edit = residentColorEdit;
        if (edit == null && !residentColorDraining) colorDraft = CreateResidentColorDraft(snapshot.ActivePreset);
        else if (colorDraft == null && edit != null)
        {
            var saved = snapshot.Presets.FirstOrDefault(preset => preset.Id == edit.PresetId);
            if (saved != null) colorDraft = CreateResidentColorDraft(saved, edit.Values);
        }
        if (initialized && !closed) RefreshPaintedState();
    }

    private async Task SendResidentColorAsync(PanelSetColor intent,long? lease=null)
    {
        await residentColorWrites.WaitAsync();
        try
        {
            var result=await SendResidentAsync(PanelOperation.Desktop,desktop:intent,intentLease:lease);
            RequireResidentResult(result,intent.Enabled?PanelOutcome.ReadbackConfirmed:PanelOutcome.ConfigurationSaved);
        }
        finally {residentColorWrites.Release();}
    }
    private Task ResetResidentColorAsync()
    {
        if(!PaintColorAvailable||colorDraft?.Id is not {} id||
            residentColor?.Presets.Any(p=>p.Id==id&&p.FactoryAvailable)!=true)return Task.CompletedTask;
        return QueueResidentColor(false,null,factory:true);
    }
    private async Task SettleResidentColorAsync()
    {
        residentFlushingColor=true;
        try {SignalColorQueue();await colorEditWork;}
        finally {residentFlushingColor=false;}
        // Never submit residentColorEdit here: it can be an unsubmitted/restored
        // draft or a failed generation. Explicit queued commits were drained above.
    }

    private PaintSelect ResidentColorChoice(string name)
    {
        PanelColorPreset[] Presets() => residentColor?.Presets ?? [];
        var choice = new PaintSelect(name, [], -1, async index =>
        {
            try
            {
                await SelectResidentColorPresetAsync(residentColor, index,
                    closed||ResidentSessionChanging,
                    async draft => { colorDraft = draft; await SubmitColor(enabledOverride: true); });
            }
            catch (Exception error) { if (!closed) await ShowMessage("设置未完成", error.Message); }
        }) { Width = 180 };
        paintBindings.Add(() =>
        {
            var presets = Presets();
            choice.Replace(presets.Select(preset => preset.Name).ToArray(), Array.FindIndex(presets, preset => preset.Id == colorDraft?.Id));
            choice.IsEnabled = CanSelectResidentColorPreset(residentColor,
                closed||ResidentSessionChanging);
        });
        return choice;
    }

    private PaintSelect ResidentIccChoice(string name)
    {
        PanelIccSnapshot? presented = null;
        var choice = new PaintSelect(name, [], -1, async index =>
        {
            if (!ResidentIccAvailable || presented is not { } icc || index < 0 || index >= icc.Profiles.Length) return;
            try { await ApplyIcc(icc.Profiles[index].Id); }
            catch (Exception error) { if (!closed) await ShowMessage("设置未完成", error.Message); }
        }) { Width = 180 };
        paintBindings.Add(() =>
        {
            var icc = residentColor?.Icc;
            if (!ResidentIccAvailable || icc?.Device != presented?.Device ||
                icc != null && presented != null && !icc.Profiles.SequenceEqual(presented.Profiles))
                choice.DismissPopup();
            presented = icc;
            choice.Replace(icc?.Profiles.Select(profile => profile.Name).ToArray() ?? [],
                icc == null ? -1 : Array.FindIndex(icc.Profiles, profile => profile.Id == icc.ActiveProfile));
            choice.IsEnabled = ResidentIccAvailable;
        });
        return choice;
    }
}
