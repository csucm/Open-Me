using Microsoft.UI.Xaml;

#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif

using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
    private PanelCompositionGuard? residentPreparationCloak;
    private long residentReadyEpoch, residentYieldEpoch, residentActiveEpoch, residentActiveLease;
    private enum ResidentLifecycleKind { Exit,Detach,Switch }
    private sealed class ResidentLifecycleOwner(ResidentLifecycleKind kind,long epoch,long lease,PanelWakeTarget target)
    {
        internal readonly ResidentLifecycleKind Kind=kind;
        internal readonly long Epoch=epoch,Lease=lease;
        internal PanelWakeTarget Target=target;
        internal bool Sending;
    }
    // One UI-thread owner shared by all confirmed local lifecycle entrances.
    // Ready/Yielded, remote revocation and internal cancellation remain protocol advancement.
    private ResidentLifecycleOwner? residentLifecycleOwner;
    private bool residentSwitchPending => residentLifecycleOwner is {Kind:ResidentLifecycleKind.Switch,Sending:true};
    private bool TryOwnResidentLifecycle(ResidentLifecycleKind kind,PanelWakeTarget target,
        out ResidentLifecycleOwner owner,bool reversal=false)
    {
        owner=null!;
        if(closed||residentAllowClose||residentLifecycleOwner!=null||residentDetaching||residentExiting||
            residentClient?.Presentation is not {} state)return false;
        if(state.Phase!=PanelFrontendPhase.Active&&
            !(reversal&&kind==ResidentLifecycleKind.Switch&&state.Phase==PanelFrontendPhase.Yielding))return false;
        residentLifecycleOwner=owner=new(kind,state.Epoch,state.Lease,target);
        return true;
    }
    private void ReleaseResidentLifecycle(ResidentLifecycleOwner owner)
    {
        if(!ReferenceEquals(residentLifecycleOwner,owner))return;
        residentLifecycleOwner=null;
    }
    private void ObserveResidentLifecycleAuthority(PanelFrontendState state)
    {
        if(residentLifecycleOwner is not {Kind:ResidentLifecycleKind.Switch} owner||owner.Sending)return;
        // Applied is only a queue acknowledgement. A still-Active source may
        // never receive another frame if its unprepared target disappears;
        // retire the local submission owner without inventing target completion.
        // Keep actual observed Yielding under Core authority until a real frame
        // restores Active (any wake Target), retires it or changes the lease.
        if(state.Role==PanelFrontendRole.Full&&state.Lease==owner.Lease&&
            state.Phase==PanelFrontendPhase.Yielding)return;
        ReleaseResidentLifecycle(owner);
    }
    private Task<PanelFrame> ContinueResidentSwitchAsync(long epoch,PanelWakeTarget target)
    {
        // Cancellation of a Core-requested handoff is internal advancement,
        // not another competing local lifecycle entry.
        if(residentLifecycleOwner is {Kind:ResidentLifecycleKind.Switch} owner)owner.Target=target;
        return residentClient!.SendAsync(PanelOperation.Frontend,
            frontend:new(PanelFrontendAction.Switch,epoch,target));
    }

    private async Task PrepareFrontendFrameAsync(PanelFrontendState state)
    {
#if VISUAL_BOUNDARY_CANDIDATE
        await PrepareVisualContentAsync();
#else

        // Local layout/frame readiness is an epoch-bound protocol acknowledgement.
        // Actual reveal/focus follows Active and playback; DWM/first-click success
        // needs separate evidence even when the preparation cloak succeeds.
        if (closed || !residentFirstFrameReady || state.Phase != PanelFrontendPhase.Preparing ||
            state.Epoch == residentReadyEpoch) return;
        residentReadyEpoch = state.Epoch;
        residentPreparationCloak ??= new PanelCompositionGuard(captionWindow);
        root.UpdateLayout();
        await NextPanelFrame();
        if (closed || residentClient!.Presentation is not { Phase: PanelFrontendPhase.Preparing } current || current.Epoch != state.Epoch) return;
        try
        {
            RequireResidentResult(await residentClient.SendAsync(PanelOperation.Frontend,
                frontend: new(PanelFrontendAction.Ready, state.Epoch, Contract: PanelProtocol.FrontendContract)), PanelOutcome.Applied);
        }
        catch (Exception error) { if (!closed) DiagnosticLog.Failure("resident.frontend.prepare", error); }
    
#endif
}

    private async Task ApplyFrontendPresentationAsync(PanelFrontendState state, PanelFrame frame)
    {
#if VISUAL_BOUNDARY_CANDIDATE
        await Task.CompletedTask; // Visual atomic notices use ApplyVisualNotice exclusively.
#else

        if (closed || state.Role != PanelFrontendRole.Full) return;
        // UI dispatch may trail the authenticated reader during a rapid reversal.
        if (residentClient!.Presentation.Epoch != state.Epoch) return;
        ObserveResidentLifecycleAuthority(state);
        switch (state.Phase)
        {
            case PanelFrontendPhase.Preparing:
                residentPreparationCloak ??= new PanelCompositionGuard(captionWindow);
                if(residentPreparationCloak.Cloaked)AppWindow.Show(false);
                AlignCaption();
                if (frame.Snapshot is { } initial) ApplyResidentSnapshot(initial);
                await PrepareFrontendFrameAsync(state);
                break;
            case PanelFrontendPhase.Active:
                if (residentActiveEpoch == state.Epoch) return;
                residentActiveEpoch = state.Epoch;
                bool transferred = residentActiveLease != state.Lease;
                residentActiveLease = state.Lease;
                ReleaseOutgoingFrontend(keepPlayback:true);
                bool ready = residentFirstFrameReady;
                residentFirstFrameReady = false;
                try
                {
                    if (transferred && frame.Draft is { } draft) RestoreResidentDraft(draft, state.Target);
                    if (frame.Snapshot is { } snapshot) ApplyResidentSnapshot(snapshot);
                    if (state.Target is PanelWakeTarget.Settings or PanelWakeTarget.Updates)
                        PaintNavigate(state.Target == PanelWakeTarget.Settings ? "settings" : "updates");
                    else if (transferred) Render();
                }
                finally { residentFirstFrameReady = ready; }
                await AnimateIncomingFrontendAsync(state);
                if(closed||residentClient.Presentation.Epoch!=state.Epoch||residentClient.Presentation.Phase!=PanelFrontendPhase.Active)return;
                residentPreparationCloak?.Dispose(); residentPreparationCloak = null;
                AppWindow.Show(); Activate(); SetForegroundWindow(captionWindow);
                residentSentDemand = PanelPresentationDemand.Hidden;
                RefreshResidentReads(residentSnapshot, becameReady: true);
                PublishResidentDemand(); SyncResidentPluginPage();
                _ = PrepareAutomaticUpdateAsync();
                RefreshPaintedState();
                break;
            case PanelFrontendPhase.Yielding:
                if (residentYieldEpoch == state.Epoch) return;
                residentYieldEpoch = state.Epoch;
                try
                {
                    if(displayBusy&&paintDialog!=null)paintDialog.IsOpen=false;
                    if (state.Target == PanelWakeTarget.Mini && miniDraft != null && !await CanLeaveMiniEditor())
                    {
                        await ContinueResidentSwitchAsync(state.Epoch,PanelWakeTarget.Full);
                        return;
                    }
                    await SettleFrontendEditsAsync();
                    if (closed || residentClient.Presentation is not { Phase: PanelFrontendPhase.Yielding } current || current.Epoch != state.Epoch) return;
                    await PrepareOutgoingFrontendAsync(state);
                    if(closed||residentClient.Presentation.Phase!=PanelFrontendPhase.Yielding||residentClient.Presentation.Epoch!=state.Epoch)return;
                    var draft = CaptureFrontendDraft();
                    RequireResidentResult(await residentClient.SendAsync(PanelOperation.Frontend, draft: draft,
                        frontend: new(PanelFrontendAction.Yielded, state.Epoch)), PanelOutcome.Applied);
                }
                catch (Exception error) { if (!closed) DiagnosticLog.Failure("resident.frontend.yield", error); }
                break;
            case PanelFrontendPhase.Parked:
            case PanelFrontendPhase.Retiring:
                AppWindow.Hide();
                await SettleOutgoingPresentationAsync();
                if(closed||residentClient.Presentation.Epoch!=state.Epoch||residentClient.Presentation.Phase!=state.Phase)return;
                residentPreparationCloak?.Dispose(); residentPreparationCloak = null;
                residentSensors?.Dispose(); residentSensors = null;
                lastQueuedSensorPlan = null; lastQueuedSensorFields = default;
                residentReadingPlan = null; residentReading = null;
                residentSentDemand = PanelPresentationDemand.Hidden;
                residentPluginPageOpen = false;
                timer.Stop();
#if !RESIDENT_PANEL_HOST
                pollingActive = false;
#endif
                if (state.Phase == PanelFrontendPhase.Retiring) CloseResidentPanel();
                break;
        }
    
#endif
}

    private async Task RequestFrontendSwitchAsync(PanelWakeTarget target)
    {
        bool cancel=residentClient?.Presentation.Phase==PanelFrontendPhase.Yielding&&target==PanelWakeTarget.Full;
        if(closed||residentSwitchPending||!ResidentFrontendActive&&!cancel||dialogOpen||
            settingsDataBusy||dataStorageExitPending||diagnosticExportBusy)return;
        ResidentLifecycleOwner owner;
        if(residentLifecycleOwner is {} existing)
        {
            // Only the existing switch may reverse its own handoff. Exit or
            // Detach cannot be displaced by a titlebar toggle.
            if(existing.Kind!=ResidentLifecycleKind.Switch||!cancel)return;
            owner=existing;
        }
        else if(!TryOwnResidentLifecycle(ResidentLifecycleKind.Switch,target,out owner,reversal:cancel))return;
        owner.Target=target;
        owner.Sending=true;
        try
        {
#if VISUAL_BOUNDARY_CANDIDATE
            OpenRevo.Frontend.OwnWindowGeometry.AllowCoreForeground(captionWindow,residentClient!.CoreProcessId);
            if(TryVisualReverse(target))return;
#endif
            RequireResidentResult(await residentClient!.SendAsync(PanelOperation.Frontend,
                frontend:new(PanelFrontendAction.Switch,residentClient.Presentation.Epoch,target)),PanelOutcome.Applied);
            // Do not infer transition completion from Applied. The finally
            // retires only local submission ownership, according to actual phase.
        }
        catch(Exception error)
        {
            ReleaseResidentLifecycle(owner);
            if(!closed)await ShowMessage("面板切换未完成",error.Message);
        }
        finally
        {
            owner.Sending=false;
            if(ReferenceEquals(residentLifecycleOwner,owner)&&residentClient!=null)
                ObserveResidentLifecycleAuthority(residentClient.Presentation);
        }
    }

    private async Task SettleFrontendEditsAsync()
    {
        // Yielding finishes existing UI work under the old lease before grant.
        // Waiting or closing a dialog is not cancellation of an accepted transaction.
        // Flush the latest unsent color intent before yielding the old lease.
        // Cancellation would discard the final slider value during navigation.
        CommitActivePaintEdits();
        await SettleResidentColorAsync();
        overviewDrag?.Cancel(); CancelMiniDrags();
        await residentKeyboardWork;
        if (brightnessWork is { } brightness) await brightness;
        while (!closed && (residentPending.Count != 0 || miniSaving || panelShapeChanging ||
#if !VISUAL_BOUNDARY_CANDIDATE
            residentCrossMotion ||
#endif
 displayBusy || dialogOpen || residentSendingDemand || residentPluginSyncing))
            await Task.Delay(20);
    }

    private PanelDraft CaptureFrontendDraft()
    {
        // Transfer unsaved editor/navigation state, not an executable command log.
        // Device-value fields below stay null so restore cannot replay old writes.
        foreach (var field in DetailDescendants(page).OfType<PaintField>().ToArray()) field.SaveDraftOnHide();
        captureResidentDeclaredDraft?.Invoke();
        return (residentDraft ?? new()) with
        {
            Compact = mini, OverviewDraft = overviewDraft?.ToArray(),
            Keyboard = null, Zones = null, Brightness = null, Refresh = null, Monochrome = null,
            Color = residentColorEdit, Tuning = CaptureResidentTuningDraft(),
            MiniDraft = miniDraft is { } edit ? new(edit.Top, edit.Quick) : null,
            ReplaceMiniLayout = miniDraft != null && miniReplaceUnrecognized,
            View = new(PaintRoute, selectedLightingZone, tuningReturnPage == "overview" ? "overview" : "display", tuningReturnMini)
        };
    }
}
