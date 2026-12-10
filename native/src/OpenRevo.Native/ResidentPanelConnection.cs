using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif


#if !RESIDENT_PANEL_HOST
using OpenRevo.Core.Hal;
#endif

using OpenRevo.ResidentProtocol;
using OpenRevo.Frontend;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
    private readonly PanelClient? residentClient;
    private PanelNoticeQueue? residentNotices;
    private PanelSnapshot? residentSnapshot;
    private (int Hertz, string Panel)? residentRefreshReadback;
    private int residentDisplayGeneration;
    private bool residentDisplayVisible, residentDisplayRead, residentDisplayReading;
    private int? DisplayedRefreshHertz => displayState is { Active: true } display
        ? display.Hertz : residentRefreshReadback?.Hertz;
    private string? DisplayedRefreshPanel => displayState?.Panel ?? residentRefreshReadback?.Panel;
    private PanelLightingSnapshot? residentLighting;
    private PanelPowerSnapshot? residentPower;
    private PanelDraft? residentDraft;
    private OverviewTelemetry? residentOverviewTelemetry;
    private PanelOverviewTelemetry? residentOverview;
    private ResidentSensorReader? residentSensors;
    private PanelSensorPlan? lastQueuedSensorPlan, residentReadingPlan;
    private ResidentSensorFields lastQueuedSensorFields, residentReadingFields;
    private ResidentSensorReading? residentReading;
    private ResidentSensorCapabilities? residentGpuCapabilities;
    private PanelPresentationDemand residentSentDemand;
    private bool residentSendingDemand;
    private long residentWake;
    private readonly PanelPendingActions residentPending = new();
    private readonly RefreshTrialState residentRefreshTrials = new();
    private bool residentDetaching, residentAllowClose, residentActivated, residentRenderQueued, residentPowerReading;
    private bool residentGpuRead, residentLightingRead, residentFirstFrameReady;
    
#if RESIDENT_PANEL_HOST
private bool PanelHardwareActive => residentSnapshot?.Active == true;
#else
private bool PanelHardwareActive => residentClient != null ? residentSnapshot?.Active == true : hardware.Active;
#endif

    
#if RESIDENT_PANEL_HOST
private int? PanelMode => residentSnapshot?.Mode;
#else
private int? PanelMode => residentClient != null ? residentSnapshot?.Mode : hardware.CurrentMode;
#endif

    
#if RESIDENT_PANEL_HOST
private int? PanelBatteryLimit => residentSnapshot?.BatteryLimit;
#else
private int? PanelBatteryLimit => residentClient != null ? residentSnapshot?.BatteryLimit : hardware.State?.Upper;
#endif

    
#if RESIDENT_PANEL_HOST
private bool? PanelFanBoost => residentSnapshot?.FanBoost ?? ec.FanBoost;
#else
private bool? PanelFanBoost => residentClient != null ? residentSnapshot?.FanBoost ?? ec.FanBoost : hardware.State?.FanBoost ?? ec.FanBoost;
#endif

    
#if RESIDENT_PANEL_HOST
private bool PanelSupportsBattery => residentSnapshot?.CanSetBatteryLimit == true;
#else
private bool PanelSupportsBattery => residentClient != null ? residentSnapshot?.CanSetBatteryLimit == true : hardware.SupportsBattery;
#endif

    
#if RESIDENT_PANEL_HOST
private bool PanelSupportsPerformance => residentSnapshot?.CanSelectMode == true;
#else
private bool PanelSupportsPerformance => residentClient != null ? residentSnapshot?.CanSelectMode == true : hardware.SupportsPerformance;
#endif

    
#if RESIDENT_PANEL_HOST
private bool PanelSupportsCustom => residentSnapshot?.Device?.SupportsCustomTuning == true;
#else
private bool PanelSupportsCustom => residentClient != null ? residentSnapshot?.Device?.SupportsCustomTuning == true : hardware.SupportsCustomTuning;
#endif

    
#if RESIDENT_PANEL_HOST
private bool PanelSupportsBoost => residentSnapshot?.CanToggleFanBoost == true;
#else
private bool PanelSupportsBoost => residentClient != null ? residentSnapshot?.CanToggleFanBoost == true : hardware.SupportsFanBoost;
#endif

    
#if RESIDENT_PANEL_HOST
private bool PanelSupportsFn => residentSnapshot?.Device?.SupportsFnLock == true;
#else
private bool PanelSupportsFn => residentClient != null ? residentSnapshot?.Device?.SupportsFnLock == true : hardware.SupportsDeclaredFnLock;
#endif

    
#if RESIDENT_PANEL_HOST
private bool CanShowTouchpadControl => residentSnapshot?.Device?.SupportsTouchpad != false;
#else
private bool CanShowTouchpadControl => residentClient != null
        ? residentSnapshot?.Device?.SupportsTouchpad != false : hardware.SupportsTouchpad;
#endif

    private bool ResidentFrontendActive => residentClient?.Presentation.Phase == PanelFrontendPhase.Active
#if VISUAL_BOUNDARY_CANDIDATE
        && residentClient.Visual.ActivationReady
#endif
        ;
    private bool ResidentInputActive => residentClient?.Presentation.Phase == PanelFrontendPhase.Active
#if VISUAL_BOUNDARY_CANDIDATE
        && residentClient.Visual.InputReady
#endif
        ;
    private async Task AwaitResidentBusinessAsync(PanelOperation operation,long? expectedLease=null)
    {
#if VISUAL_BOUNDARY_CANDIDATE
        if(residentClient is {} client)
        {
            long lease=expectedLease??client.Presentation.Lease;
            await client.Visual.WaitForBusinessAsync(operation,lease);
            if(client.Presentation.Lease!=lease)throw new IOException("面板所有权已变更，旧操作未发送。");
        }
#endif
    }

#if RESIDENT_PANEL_HOST
private bool ResidentSessionChanging => residentExiting || residentDetaching || !ResidentInputActive || residentPending.Contains(new(PanelOperation.ExitResident)) || residentPending.Contains(new(PanelOperation.Maintenance, PanelMaintenanceAction.Migrate));
#else
private bool ResidentSessionChanging => residentExiting || residentDetaching || residentClient != null && !ResidentInputActive ||
        residentPending.Contains(new(PanelOperation.ExitResident)) ||
        residentPending.Contains(new(PanelOperation.Maintenance, PanelMaintenanceAction.Migrate));
#endif


    
#if RESIDENT_PANEL_HOST
private bool PanelActionBusy(PanelOperation operation, object? target = null) => ResidentSessionChanging || residentPending.Contains(new(operation, target));
#else
private bool PanelActionBusy(PanelOperation operation, object? target = null) => residentClient == null
        ? hardwareBusy : ResidentSessionChanging || residentPending.Contains(new(operation, target));
#endif


    private bool PanelHardwareActionBusy(PanelOperation operation, object? target = null) =>
        PanelActionBusy(operation, target) || PanelActionBusy(PanelOperation.Takeover);

    private bool PanelTuningBusy => PanelHardwareActionBusy(PanelOperation.Tuning) || PanelActionBusy(PanelOperation.SelectMode);

    private bool PanelPowerPolicyBusy(string key) =>
        PanelActionBusy(PanelOperation.Desktop, (typeof(PanelSetPowerPolicy), key));

    private void InitializeResidentState(PanelClient client)
    {
        residentWake = client.Attached.Wake!.Value;
        RestoreResidentDraft(client.Attached.Draft!, client.Attached.WakeTarget);
        ApplyResidentSnapshot(client.Attached.Snapshot!, updateUi: false);
    }

    private void RestoreResidentDraft(PanelDraft draft, PanelWakeTarget target)
    {
        residentDraft = draft;
#if VISUAL_BOUNDARY_CANDIDATE
        if(!(residentClient?.Visual.Adopted?.Presentation is {Phase:PanelFrontendPhase.Active,Lease:>0} activeColor&&
            activeColor.Lease==residentActiveLease&&activeColor.Epoch==residentClient.Visual.Context.Epoch))
#endif
        {residentColorEdit=draft.Color;colorDraft=null;++residentColorDraftRevision;}
        RestoreResidentTuningDraft(draft.Tuning);
        if (target is not (PanelWakeTarget.Settings or PanelWakeTarget.Updates) &&
            draft.View is { } view)
        {
            selectedLightingZone = view.LightingZone;
            customTuningOpen = view.Page == "tuning";
            colorTuningOpen = view.Page == "color";
            currentPage = view.Page switch
            {
                "updates" => "settings",
                "tuning" or "color" => "display",
                "lightingzone" => "devices",
                _ => view.Page
            };
            tuningReturnPage = view.TuningReturnPage;
            tuningReturnMini = view.TuningReturnMini;
        }
        if (draft.OverviewDraft != null) overviewDraft = [.. draft.OverviewDraft];
        if (draft.MiniDraft is { } miniEdit)
        {
            miniDraft = new(MiniLayout.CurrentVersion, miniEdit.Top, miniEdit.Quick);
            miniQuickPoolOrder = MiniLayout.QuickIds.Where(id => !miniEdit.Quick.Contains(id)).ToList();
            miniReplaceUnrecognized = draft.ReplaceMiniLayout;
        }
    }

    private void AttachResidentPanel()
    {
#if VISUAL_BOUNDARY_CANDIDATE
        AttachVisualResident();
#else

        residentNotices = new(action => DispatcherQueue.TryEnqueue(() => action()), notice =>
        {
            if (closed || residentDetaching) return;
            if (notice.Presentation is { } presentation)
            {
                _ = ApplyFrontendPresentationAsync(presentation, notice);
                return;
            }
            if (notice.Kind == PanelFrameKind.Raise)
            {
                residentWake = notice.Wake!.Value;
                if (ResidentFrontendActive) RaiseResidentPanel(notice.WakeTarget);
            }
            if (notice.Destination is { } destination) PresentResidentPluginNavigation(destination);
            if (notice.Snapshot is { } snapshot) ApplyResidentSnapshot(snapshot);
            if (notice.Kind == PanelFrameKind.TrayNotice) _ = ShowResidentTrayNoticeAsync(notice.Message!);
        });
        residentClient!.Notice += residentNotices.Post;
        residentClient.RequestWait += wait => DiagnosticLog.Record("resident.request.wait", new System.Text.Json.Nodes.JsonObject
        {
            ["Operation"]=(int)wait.Operation,["Stage"]=wait.Stage,["RequestId"]=wait.RequestId,
            ["ElapsedMs"]=wait.ElapsedMs,["State"]=wait.State
        });
        residentClient.Disconnected += () => DispatcherQueue.TryEnqueue(CloseResidentPanel);
        residentClient.StartReader();
        scroll.ViewChanged += (_, _) => QueueResidentSensors(residentSnapshot?.Details?.Sampling);
        Activated += (_, args) =>
        {
            residentActivated = args.WindowActivationState != WindowActivationState.Deactivated;
            if (residentActivated && residentFirstFrameReady) _ = PrepareAutomaticUpdateAsync();
            if (!residentActivated && CanAutoHideResident())
                DispatcherQueue.TryEnqueue(() => { if (!residentActivated && CanAutoHideResident()) HideToTray(); });
        };
    
#endif
}

    private async Task ShowResidentTrayNoticeAsync(string message)
    {
        if (!residentFirstFrameReady) await NextPanelFrame();
        // Keep an existing confirmation intact; show tray notices after it closes.
        while (!closed && !residentDetaching && dialogOpen && paintDialog is { } current)
        {
            var dismissed = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
            void OnClosed(object? sender, object args) => dismissed.TrySetResult(true);
            current.Closed += OnClosed;
            try { await dismissed.Task; }
            finally { current.Closed -= OnClosed; }
        }
        if (closed || residentDetaching) return;
        Activate();
        await ShowMessage("托盘提示", message);
    }

    private bool CanAutoHideResident() => mini && systemPreferences.MiniAutoHide && !closed && !dialogOpen &&
        !residentDetaching && !panelShapeChanging && !panelMinimizeQueued && AppWindow.IsVisible
#if VISUAL_BOUNDARY_CANDIDATE
        &&visualWindow?.Playing!=true&&residentClient!.Visual.InputReady
#endif
        ;

    internal void PrepareResidentPresentation()
    {
#if VISUAL_BOUNDARY_CANDIDATE
        var target=residentClient!.Attached.WakeTarget;
        if(target is PanelWakeTarget.Settings or PanelWakeTarget.Updates)
            PaintNavigate(target==PanelWakeTarget.Settings?"settings":"updates");
        else Render();
        AppWindow.Hide();
#else

        // Activate shows the HWND. Build and size the selected view before that call.
        var target = residentClient!.Attached.WakeTarget;
        if (target is PanelWakeTarget.Settings or PanelWakeTarget.Updates)
            PaintNavigate(target == PanelWakeTarget.Settings ? "settings" : "updates");
        else
            Render();
        if (mini)
            AppWindow.MoveAndResize(MiniPanelBounds());
        residentPreparationCloak ??= new PanelCompositionGuard(captionWindow);
    
#endif
}

    private async Task InitializeResidentPresentationAsync()
    {
        if (mini) PositionMiniAtBottomRight();
        AlignCaption();
        root.XamlRoot.Changed += (_, _) =>
        {
            if (Math.Abs(root.XamlRoot.RasterizationScale - captionScale) > 0.001)
            {
                AlignCaption();
#if VISUAL_BOUNDARY_CANDIDATE
                VisualExternalChanged(true);
#endif
            }
        };
        await NextPanelFrame();
        if (closed || residentDetaching) return;
        residentFirstFrameReady = true;
#if RESIDENT_PANEL_HOST
        if (Application.Current is App app) app.RecordResidentPanelPhase(
#if VISUAL_BOUNDARY_CANDIDATE
            "content-preparation-pending"
#else
            "first-frame-ready"
#endif
            );
#endif
        await PrepareFrontendFrameAsync(residentClient!.Presentation);
    }

    private void RaiseResidentPanel(PanelWakeTarget target)
    {
        if (target is PanelWakeTarget.Settings or PanelWakeTarget.Updates)
            PaintNavigate(target == PanelWakeTarget.Settings ? "settings" : "updates");
        bool? preferred = target switch
        {
            PanelWakeTarget.Mini => true,
            PanelWakeTarget.Default when systemPreferences.WakeMode == "remember" => null,
            PanelWakeTarget.Default => systemPreferences.WakeMode == "mini",
            _ => false
        };
        if (preferred is bool compact)
        {
            if (panelShapeChanging) SetPanelGoal(compact);
            else if (mini != compact) ToggleMini();
        }
        if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } presenter)
            presenter.Restore();
        if (mini && !panelShapeChanging) PositionMiniAtBottomRight();
        AppWindow.Show();
        Activate();
        SetForegroundWindow(captionWindow);
        if (residentFirstFrameReady) _ = PrepareAutomaticUpdateAsync();
    }

    private PanelPresentationDemand ResidentDemand()
    {
        if (!initialized || residentDetaching || residentSnapshot?.Ready != true || !IsVisibleNow())
            return PanelPresentationDemand.Hidden;
        if (mini)
            return !PaintIntegratedOnly && MiniSaved.Top.Contains("gpu") ? PanelPresentationDemand.MiniGpu : PanelPresentationDemand.Mini;
#if NATIVE_RESIDENT_CORE
        if (PaintRoute == "devices") return PanelPresentationDemand.Lighting;
#endif
        return PaintRoute == "overview" ? PanelPresentationDemand.Overview : PanelPresentationDemand.Controls;
    }

    
#if RESIDENT_PANEL_HOST
private async void PublishResidentDemand()
    {
        // Describe visible data needs; Core chooses cadence/capability and plan
        // generation. Card-to-demand coupling is retained, not a hardware write grant.
        if (!residentFirstFrameReady || !ResidentFrontendActive)
            return;
        PrimeResidentReads();
        if (closed || residentDetaching || residentSendingDemand)
            return;
        residentSendingDemand = true;
        try
        {
            while (!closed && !residentDetaching)
            {
                var demand = ResidentDemand();
                if (demand == residentSentDemand)
                    break;
                var result = await residentClient!.SendAsync(PanelOperation.PresentationDemand, demand: demand);
                if (result.Outcome != PanelOutcome.Applied)
                    break;
                residentSentDemand = demand;
                if (!closed && !residentDetaching && result.Snapshot is { } snapshot)
                    ApplyResidentSnapshot(snapshot);
            }
        }
        catch (Exception error)
        {
            if (!closed && !residentDetaching)
                actions.Add("后台读数订阅：" + error.Message);
        }
        finally
        {
            residentSendingDemand = false;
        }
    }
#else
private async void PublishResidentDemand()
    {
        // Describe visible data needs; Core chooses cadence/capability and plan
        // generation. Card-to-demand coupling is retained, not a hardware write grant.
        if (!residentFirstFrameReady || !ResidentFrontendActive) return;
        PrimeResidentReads();
        if (residentClient == null || closed || residentDetaching || residentSendingDemand) return;
        residentSendingDemand = true;
        try
        {
            while (!closed && !residentDetaching)
            {
                var demand = ResidentDemand();
                if (demand == residentSentDemand) break;
                var result = await residentClient.SendAsync(PanelOperation.PresentationDemand, demand: demand);
                if (result.Outcome != PanelOutcome.Applied) break;
                residentSentDemand = demand;
                if (!closed && !residentDetaching && result.Snapshot is { } snapshot) ApplyResidentSnapshot(snapshot);
            }
        }
        catch (Exception error) { if (!closed && !residentDetaching) actions.Add("后台读数订阅：" + error.Message); }
        finally { residentSendingDemand = false; }
    }
#endif


    private void ApplyResidentTelemetry(PanelDetailedTelemetry? detail)
    {
        ec = detail?.Ec is { } fans
            ? new(fans.CpuFan, fans.GpuFan, fans.BatteryLimit, fans.FanBoost, fans.Status)
            : new(null, null, null, null, "待读取");
        temperature = detail?.Temperature is { } thermal ? new(thermal.Cpu, thermal.Gpu, thermal.CpuSource) : new(null, null);
        var plan = detail?.Sampling;
        var priorPlan = residentReadingPlan;
        var prefix = projection.FullReadingPrefix(new(plan?.Generation, priorPlan?.Generation,
            plan is null ? null : (int)plan.Demand, priorPlan is null ? null : (int)priorPlan.Demand,
            plan?.AllowGpu, priorPlan?.AllowGpu, plan?.SampleGpu, priorPlan?.SampleGpu));
        ResidentSensorReading? reading = null;
        if (prefix.Next == 1)
        {
            var priorFields = residentReadingFields;
            var currentFields = VisibleSensorFields(plan!.Demand);
            var fields = projection.FullReadingFields(new(SensorFieldBits(priorFields), SensorFieldBits(currentFields)));
            if (fields.Next == 2 && projection.FullReadingAge(new(interval, priorPlan!.At.UtcTicks, DateTimeOffset.UtcNow.UtcTicks)).Accepted)
                reading = residentReading;
        }
        var baseline = detail?.Temperature;
        var shownPower = detail?.Power;
        var target = shownPower?.GpuTarget;
        var caps = residentGpuCapabilities;
        var derived = projection.FullDerive(new(reading is not null, baseline is not null,
            baseline?.Cpu, reading?.CpuTemperature, reading?.GpuTemperature, plan?.SampleGpu,
            target is not null, plan?.Generation, residentReadingPlan?.Generation, caps is not null,
            caps?.Supported, caps?.BaseMaxWatts, caps?.BoostMaxWatts, caps?.ConfigurableBase, caps?.FloorWatts,
            shownPower?.Mode, target?.BaseOffset, target?.BoostOn, target?.BoostWatts,
            reading?.Cpu is not null, reading?.Gpu is not null, plan?.AllowGpu));
        if (derived.TempRewrite)
            temperature = new(derived.Cpu, derived.Gpu,
                derived.Source == 1 ? baseline!.CpuSource : "Windows 处理器温区");
        if (derived.PowerRewrite)
            shownPower = shownPower! with { TgpWatts = derived.Tgp, BaseTgpWatts = derived.Base, MaximumBoostWatts = derived.Boost };
        overviewPowerTargets = shownPower is { } power
            ? new(power.Mode, power.Pl1Watts, power.TgpWatts, power.BaseTgpWatts, power.MaximumBoostWatts, power.Detail, power.At)
            : null;
        overviewPowerError = shownPower?.Detail ?? "后台尚未取得功耗目标。";
        residentOverviewTelemetry = null;
        residentOverview = derived.Overview == 0 ? detail?.Overview
            : derived.Overview == 2
                ? new(reading!.At, true, false,
                    derived.CpuObject == 0 ? reading.Cpu! : new(null, null, null, false),
                    derived.GpuObject == 1 ? reading.Gpu : null)
                : null;
        if (residentOverview is not { } overview) return;
        var cpu = overview.Cpu;
        var gpu = overview.Gpu;
        OverviewGpu adapter = gpu == null ? new(null, null, null, null, null, null, null)
            : new(gpu.Temperature, gpu.CoreMhz, gpu.MemoryMhz, gpu.Usage, gpu.MemoryTotalBytes, gpu.MemoryUsedBytes, gpu.PowerW)
            {
                AdapterName = gpu.AdapterName, AdapterKind = gpu.AdapterKind, SharedLimitBytes = gpu.SharedLimitBytes,
                SharedUsedBytes = gpu.SharedUsedBytes
            };
        residentOverviewTelemetry = new(new(cpu.Mhz, cpu.Usage, cpu.PowerW, cpu.PowerEstimated), adapter, gpu != null, "", "");
    }

    private static int SensorFieldBits(ResidentSensorFields fields) =>
        (fields.CpuMetrics ? 1 : 0) | (fields.CpuThermal ? 2 : 0) | (fields.GpuThermal ? 4 : 0) |
        (fields.GpuMetrics ? 8 : 0) | (fields.GpuMemory ? 16 : 0) | (fields.GpuTarget ? 32 : 0);

    private ResidentSensorFields VisibleSensorFields(PanelPresentationDemand demand)
    {
        if (demand is PanelPresentationDemand.Mini or PanelPresentationDemand.MiniGpu)
            return new(false, MiniSaved.Top.Contains("performance"), demand == PanelPresentationDemand.MiniGpu,
                false, false, false);
        if (demand != PanelPresentationDemand.Overview || overviewBoard?.XamlRoot == null || scroll.ActualHeight <= 0)
            return default;

        ResidentSensorFields fields = default;
        foreach (var child in overviewBoard.Children)
        {
            if (child is not OverviewTelemetryTile { SensorFields.Any: true } tile || tile.ActualHeight <= 0) continue;
            var point = tile.TransformToVisual(scroll).TransformPoint(new Windows.Foundation.Point(0, 0));
            if (point.Y >= scroll.ActualHeight || point.Y + tile.ActualHeight <= 0) continue;
            var requested = tile.SensorFields;
            fields = new(fields.CpuMetrics || requested.CpuMetrics, fields.CpuThermal || requested.CpuThermal,
                fields.GpuThermal || requested.GpuThermal, fields.GpuMetrics || requested.GpuMetrics,
                fields.GpuMemory || requested.GpuMemory, fields.GpuTarget || requested.GpuTarget);
        }
        return fields;
    }

    private void QueueResidentSensors(PanelSensorPlan? plan)
    {
        if (!residentFirstFrameReady || !ResidentInputActive || closed || residentDetaching) return;
        if (plan == null || ResidentDemand() != plan.Demand)
        {
            if (residentSensors != null && lastQueuedSensorPlan is { } previous &&
                lastQueuedSensorFields.Any && residentSensors.TryQueue(previous, default, _ => { }))
            {
                lastQueuedSensorPlan = null;
                lastQueuedSensorFields = default;
            }
            return;
        }
        var fields = VisibleSensorFields(plan.Demand);
        if (lastQueuedSensorPlan == plan && lastQueuedSensorFields == fields) return;
        if (!fields.Any && residentSensors == null) return;
        residentSensors ??= new ResidentSensorReader(sensorRoot!, sensorDescriptorSha256!);
        if (residentSensors.TryQueue(plan, fields, reading => DispatcherQueue.TryEnqueue(() =>
        {
            var current = residentSnapshot?.Details?.Sampling;
            if (closed || residentDetaching || !ResidentInputActive || current == null || ResidentDemand() != plan.Demand ||
                current.Generation != plan.Generation || current.Demand != plan.Demand ||
                current.AllowGpu != plan.AllowGpu || current.SampleGpu != plan.SampleGpu ||
                VisibleSensorFields(plan.Demand) != fields) return;
            if (residentReadingPlan?.Generation != plan.Generation || !plan.SampleGpu)
                residentGpuCapabilities = null;
            if (plan.ProbeCaps && fields.GpuTarget) residentGpuCapabilities = reading.Capabilities;
            residentReadingPlan = plan;
            residentReadingFields = fields;
            residentReading = reading;
            ApplyResidentTelemetry(residentSnapshot?.Details);
            UpdateOverviewValues();
        })))
        {
            lastQueuedSensorPlan = plan;
            lastQueuedSensorFields = fields;
        }
    }

    private void ApplyResidentSnapshot(PanelSnapshot next, bool updateUi = true)
    {
        var previous = residentSnapshot;
        if (previous != null && previous.Revision >= next.Revision) return;
        residentSnapshot = next;
        ApplyResidentTheme(next.Theme);
        var preferences = next.Preferences;
        selectedTheme = preferences.Theme;
        interval = preferences.SampleSeconds;
        lowRefreshOnBattery = next.LowRefreshOnBattery;
        osdEnabled = next.Osd.Enabled;
        systemPreferences = systemPreferences with
        {
            WakeMode = preferences.WakeMode, MiniAutoHide = preferences.MiniAutoHide, TrayTelemetry = preferences.TrayTelemetry, TrayContents = preferences.TrayContents,
            UnlockBatteryLimit = preferences.BatteryOverride, OsdTheme = next.Osd.Appearance.Theme,
            OsdScale = next.Osd.Appearance.Scale, OsdPosition = next.Osd.Appearance.Position,
            MotionSpeed = next.Osd.Appearance.Motion
        };
        var display = next.Display;
        if (previous?.Active != next.Active)
        {
            residentGpuRead = previous == null && next.Gpu.Fresh;
            residentLightingRead = false;
        }
        if (previous?.Display.Active == true && !display.Active)
            InvalidateResidentRefresh();
        displayState = display.Hertz is int hz && display.Device is { } device
            ? new(display.Width, display.Height, hz, display.Rates, device, display.Panel ?? "未知", display.Active)
            : null;
        screenBrightness = display.Brightness;
        if (displayState?.Active == true) residentRefreshReadback = null;
        if (next.Device is { } description)
            identity = new("未知", description.Product, description.Board, description.Processor, []);
        if (next.SystemSummary is { } sample)
            latest = new(sample.CpuPercent, sample.UsedMemoryGiB, sample.TotalMemoryGiB, sample.BatteryPercent,
                sample.OnAc, sample.Charging, 0, 0, sample.SampledAt);
        quickState = new(next.Switches.Camera, next.Switches.CameraAvailable, next.Switches.Microphone, next.Switches.WinLock);
        extraSwitches = new(next.Switches.Wifi, next.Switches.Bluetooth, next.Switches.Touchpad, next.Switches.FnLock)
        { MonochromeLevel = next.Switches.MonochromeLevel };
        ApplyResidentTelemetry(next.Details);
        gpuModeLabel = !next.Gpu.Fresh ? "待读取" : next.Gpu.RestartPending ? "待重启" : OriginalGpuName(next.Gpu.FirmwareMode);
        if (previous == null || !previous.Layouts.Overview.SequenceEqual(next.Layouts.Overview)) overviewSaved = [.. next.Layouts.Overview];
        var miniLayout = next.Layouts.Mini;
        if (previous == null || !previous.Layouts.Mini.Top.SequenceEqual(miniLayout.Top) ||
            !previous.Layouts.Mini.Quick.SequenceEqual(miniLayout.Quick) || previous.Layouts.MiniIssue != next.Layouts.MiniIssue)
            miniLayoutRead = new(new(MiniLayout.CurrentVersion, miniLayout.Top, miniLayout.Quick), next.Layouts.MiniIssue);
        if (!updateUi || !initialized || closed) return;
        if (root.RequestedTheme != (ElementTheme)selectedTheme) root.RequestedTheme = (ElementTheme)selectedTheme;
        MotionDesign.Configure(systemPreferences.MotionSpeed);
#if VISUAL_BOUNDARY_CANDIDATE
        if (previous?.Osd.Appearance.Motion != next.Osd.Appearance.Motion)
            VisualExternalChanged(false);
#endif
        UpdateThemeToggle();
        UpdateBrightnessValues();
        UpdateOverviewValues();
        RefreshResidentReads(next, becameReady: previous?.Ready != true);
        ObserveUpdateResult(updateChanged: previous?.Update != next.Update);
        if (previous?.Ready != true && residentFirstFrameReady) _ = PrepareAutomaticUpdateAsync();
        PublishResidentDemand();
        SyncResidentPluginPage();
    }

    private void RefreshResidentReads(PanelSnapshot? snapshot, bool becameReady)
    {
        if (!residentFirstFrameReady || !ResidentInputActive || closed || residentDetaching) return;
        QueueResidentSensors(snapshot?.Details?.Sampling);
        if (snapshot?.Ready != true || mini) return;
        if (PaintRoute is "power" or "sleep" or "settings") _ = ReadResidentPowerAsync();
        if (becameReady && PaintRoute == "settings") _ = ReadResidentStartupAsync();
        if (becameReady && customTuningOpen) _ = PaintReadTuning(automatic: true);
        if (PaintRoute is "display" or "color") _ = ReadResidentColorAsync();
        if (becameReady && PaintRoute is "storage" or "diagnostics") _ = ReadResidentMaintenanceSettingsAsync();
    }

    private bool CanReadResidentRefresh() =>
        initialized && !closed && !residentDetaching && ResidentFrontendActive && IsVisibleNow()
        && displayState?.Active != true
        && (mini ? MiniSaved.Top.Contains("refresh") :
            PaintRoute == "display" || PaintRoute == "overview" && overviewSaved.Contains("display"));

    private void InvalidateResidentRefresh()
    {
        residentDisplayGeneration++;
        residentDisplayRead = false;
        if (residentRefreshReadback.HasValue)
        {
            residentRefreshReadback = null;
            DispatcherQueue.TryEnqueue(() => { if (!closed && !residentDetaching) RefreshPaintedState(); });
        }
    }

    private async Task ReadResidentDisplayOnDemandAsync()
    {
        int generation = residentDisplayGeneration;
        residentDisplayRead = residentDisplayReading = true;
        try
        {
            await SendResidentAsync(PanelOperation.ReadDisplay, backgroundRead: true);
            if (generation != residentDisplayGeneration || !CanReadResidentRefresh()) return;
            var reading = await Task.Run(DisplayControl.ReadCurrentRefresh);
            if (generation != residentDisplayGeneration || !CanReadResidentRefresh()) return;
            residentRefreshReadback = reading;
            RefreshPaintedState();
            UpdateDisplayValues();
        }
        catch (Exception error) { DiagnosticLog.Failure("resident.display.read_only", error, throttle: true); }
        finally
        {
            residentDisplayReading = false;
            if (generation != residentDisplayGeneration) PrimeResidentReads();
        }
    }

    private void PrimeResidentReads()
    {
        if (residentSnapshot?.Ready != true || residentDetaching || !initialized || closed || !IsVisibleNow()) return;
        string route = PaintRoute;
        bool miniEditor = !mini && route == "minicustomization";
        bool showGpu = mini ? MiniSaved.Top.Contains("gpu") :
            miniEditor || route == "display" || route == "overview" && overviewSaved.Contains("gpu");
        bool showLighting = mini ? MiniSaved.Top.Contains("keyboard") :
            miniEditor || route is "devices" or "lightingzone";
        bool showDisplay = mini ? MiniSaved.Top.Contains("refresh") || MiniSaved.Top.Contains("brightness") :
            route is "display" or "color" || route == "overview" && overviewSaved.Contains("display");
        if (showDisplay != residentDisplayVisible)
        {
            residentDisplayVisible = showDisplay;
            InvalidateResidentRefresh();
        }
        if (showGpu && !residentGpuRead)
        {
            residentGpuRead = true;
            _ = ReadResidentDeviceAsync(PanelOperation.ReadGpu);
        }
        if (showLighting && !residentLightingRead)
        {
            residentLightingRead = true;
            _ = ReadResidentDeviceAsync(PanelOperation.Desktop, new PanelReadDesktop(PanelDesktopGroup.Lighting));
        }
        if (showDisplay && !residentDisplayRead && !residentDisplayReading &&
            (displayState?.Active != true || !screenBrightness.HasValue))
            _ = ReadResidentDisplayOnDemandAsync();
    }

    private async Task ReadResidentDeviceAsync(PanelOperation operation, PanelDesktopRequest? desktop = null)
    {
        try
        {
            if (residentDetaching || closed) return;
            await SendResidentAsync(operation, desktop: desktop, backgroundRead: true);
        }
        catch (Exception error) { if (!closed) actions.Add("后台状态读取：" + error.Message); }
    }

    private void ApplyResidentKeyboardReadback(PanelSetKeyboardRgb? rgb)
    {
        if (rgb == null) return;
        rgbLevel = rgb.Level;
        if (rgb.Level > 0)
        {
            lastLightingLevel = rgb.Level;
            if (!rgb.Rainbow) customRgb = rgb.Rgb;
        }
        rgbMode = rgb.Level == 0 ? "关闭背光" : rgb.Rainbow ? "彩虹循环" : "静态单色";
    }

    private void ApplyResidentLighting(PanelLightingSnapshot lights, bool keyboardReply)
    {
        string priorKind = keyboard.Kind;
        bool firstLighting = residentLighting == null;
        if (keyboardReply && lights.Zones.Length == 0 && residentLighting is { } previous)
            lights = lights with { Zones = previous.Zones };
        residentLighting = lights;
        if (lights.Keyboard is { } model)
        {
            keyboard = new(model.Kind, model.Name, model.Kind is "SingleZone" or "4Zone" or "PerKey", model.Kind == "4Zone");
            lightingReadFresh = model.ConfirmedRgb != null;
            if (!ResidentKeyboardEditing) ApplyResidentKeyboardReadback(model.ConfirmedRgb);
            monochromeLevels = model.MonochromeLevels;
        }
        bool showingKeyboard = mini ? MiniSaved.Top.Contains("keyboard") : currentPage == "devices";
        if (initialized && !closed && showingKeyboard && (keyboard.Kind != priorKind || firstLighting))
            QueueResidentRender();
        else if (initialized && !ResidentKeyboardEditing) RefreshPaintedState();
    }

    private void QueueResidentRender()
    {
        if (residentRenderQueued || closed || residentDetaching) return;
        residentRenderQueued = true;
        _ = RenderResidentWhenReadyAsync();
    }

    private async Task RenderResidentWhenReadyAsync()
    {
        try
        {
            while (!closed && !residentDetaching && (panelShapeChanging || dialogOpen)) await Task.Delay(80);
            if (!closed && !residentDetaching) Render();
        }
        catch (Exception error) { if (!closed) actions.Add("后台状态绘制：" + error.Message); }
        finally { residentRenderQueued = false; }
    }

    private async Task ReadResidentPowerAsync(bool force = false)
    {
        if (!residentFirstFrameReady || residentPowerReading || residentDetaching || closed || residentSnapshot?.Ready != true ||
            !force && residentPower != null) return;
        residentPowerReading = true;
        try
        {
            await SendResidentAsync(PanelOperation.Desktop, desktop: new PanelReadDesktop(PanelDesktopGroup.Power),
                backgroundRead: true);
        }
        catch (Exception error) { if (!closed) actions.Add("后台电源状态：" + error.Message); }
        finally { residentPowerReading = false; }
    }

    
#if RESIDENT_PANEL_HOST
private async Task<PanelFrame> SendResidentAsync(PanelOperation operation, int? value = null, int? expected = null, Guid? trial = null, PanelDesktopRequest? desktop = null, PanelPreferenceRequest? preference = null, PanelLayoutEdit? layout = null, PanelOsdAppearance? osdAppearance = null, bool backgroundRead = false, byte[]? icc = null, PanelTuningRequest? tuning = null, byte[]? tuningImport = null, PanelPluginRequest? plugin = null, PanelMaintenanceRequest? maintenance = null, PanelApplicationRequest? application = null, long? intentLease = null)
    {
        // UI busy families and backgroundRead only control local bookkeeping.
        // Every online request still uses the authenticated client and server
        // lease admission; returned outcomes/state are authoritative projections.
        bool keyboardEdit = operation == PanelOperation.Desktop && desktop is PanelSetKeyboardRgb or PanelSetMonochrome;
        bool settlingBrightness = operation == PanelOperation.SetBrightness && brightnessApplying;
        bool settlingColor = desktop is PanelSetColor && residentColorWrites.CurrentCount==0;
        bool settlingDraft = operation == PanelOperation.Layout && miniSaving && residentClient?.Presentation.Phase == PanelFrontendPhase.Yielding;
        bool settlingDisplay = displayBusy && operation is PanelOperation.KeepRefresh or PanelOperation.RestoreRefresh;
        if (closed || residentDetaching && !keyboardEdit && !settlingBrightness && !settlingColor)
            throw new IOException("面板正在关闭，请从托盘重新打开。");
        bool track = !backgroundRead && !keyboardEdit;
        var action = PanelActionKey.ForRequest(operation, desktop, preference, maintenance, application);
        using var diagnostic = backgroundRead ? null : DiagnosticLog.Begin("resident.command", new System.Text.Json.Nodes.JsonObject { ["operation"] = (int)operation, ["value"] = value, ["desktop"] = desktop?.GetType().Name });
        if (track)
        {
            // Color sliders already coalesce edits and can send a newer draft while the previous one settles.
            if (ResidentSessionChanging && !settlingBrightness && !settlingDraft && !settlingDisplay && !settlingColor && !(residentExiting && operation==PanelOperation.ExitResident) ||
                !residentPending.TryBegin(action, allowConcurrent: desktop is PanelSetColor))
            {
                diagnostic?.Complete(outcome: "Busy");
                return new(PanelProtocol.Revision, PanelFrameKind.Result, Outcome: PanelOutcome.Busy, Message: "此操作仍在处理，请等待回执。");
            }
        }

        try
        {
            await AwaitResidentBusinessAsync(operation,intentLease);
            if(operation==PanelOperation.SetBrightness&&(displayState?.Active!=true||!screenBrightness.HasValue||displayBusy))
                throw new IOException("亮度功能当前不可用，排队终值未发送。");
            var pendingResult = residentClient!.SendAsync(operation, value, expected: expected, trialId: trial, desktop: desktop, preference: preference, layout: layout, osdAppearance: osdAppearance, icc: icc, tuning: tuning, tuningImport: tuningImport, plugin: plugin, maintenance: maintenance, application: application, expectedFrontendLease: intentLease);
            if (track)
                RefreshPaintedState();
            var result = await pendingResult;
            if (track && operation == PanelOperation.SelectMode && !closed && result.Snapshot is { } modeSnapshot && (residentSnapshot == null || modeSnapshot.Revision > residentSnapshot.Revision))
            {
                residentPending.Complete(action);
                track = false;
            }

            if (!closed && result.Snapshot is { } snapshot)
                ApplyResidentSnapshot(snapshot);
            if (!closed && result.Desktop?.Lighting is { } lights)
                ApplyResidentLighting(lights, desktop is PanelSetKeyboardRgb or PanelUndoKeyboardRgb or PanelSetMonochrome);
            if (!closed && result.Desktop?.Color is { } color)
                ApplyResidentColor(color);
            if (!closed && result.Desktop?.Power is { } power)
            {
                residentPower = power;
                RefreshPaintedState();
            }

            diagnostic?.Complete(new System.Text.Json.Nodes.JsonObject { ["Outcome"] = result.Outcome is { } outcome ? (int)outcome : null, ["Message"] = result.Message, ["Settlement"] = result.ResultFacts is { } facts ? (int)facts.Settlement : null, ["Device"] = result.ResultFacts is { } deviceFacts ? (int)deviceFacts.Device : null, ["Persistence"] = result.ResultFacts is { } saveFacts ? (int)saveFacts.Persistence.State : null, ["Error"] = result.ResultFacts?.Error, ["Warning"] = result.ResultFacts?.Warning }, outcome: result.Outcome?.ToString() ?? "Unknown");
            return result;
        }
        catch (Exception error)
        {
            diagnostic?.Fail(error);
            throw;
        }
        finally
        {
            if (track)
            {
                residentPending.Complete(action);
                RefreshPaintedState();
            }
        }
    }
#else
private async Task<PanelFrame> SendResidentAsync(PanelOperation operation, int? value = null, int? expected = null,
        Guid? trial = null, PanelDesktopRequest? desktop = null, PanelPreferenceRequest? preference = null,
        PanelLayoutEdit? layout = null, PanelOsdAppearance? osdAppearance = null, bool backgroundRead = false, byte[]? icc = null,
        PanelTuningRequest? tuning = null, byte[]? tuningImport = null, PanelPluginRequest? plugin = null,
        PanelMaintenanceRequest? maintenance = null, PanelApplicationRequest? application = null, long? intentLease = null)
    {
        // UI busy families and backgroundRead only control local bookkeeping.
        // Every online request still uses the authenticated client and server
        // lease admission; returned outcomes/state are authoritative projections.
        bool keyboardEdit = operation == PanelOperation.Desktop && desktop is PanelSetKeyboardRgb or PanelSetMonochrome;
        bool settlingBrightness = operation == PanelOperation.SetBrightness && brightnessApplying;
        bool settlingColor = desktop is PanelSetColor && residentColorWrites.CurrentCount==0;
        bool settlingDraft = operation == PanelOperation.Layout && miniSaving && residentClient?.Presentation.Phase == PanelFrontendPhase.Yielding;
        bool settlingDisplay = displayBusy && operation is PanelOperation.KeepRefresh or PanelOperation.RestoreRefresh;
        if (residentClient == null || closed || residentDetaching && !keyboardEdit && !settlingBrightness && !settlingColor)
            throw new IOException("面板正在关闭，请从托盘重新打开。");
        bool track = !backgroundRead && !keyboardEdit;
        var action = PanelActionKey.ForRequest(operation, desktop, preference, maintenance, application);
        using var diagnostic = backgroundRead ? null : DiagnosticLog.Begin("resident.command",
            new System.Text.Json.Nodes.JsonObject{["operation"]=(int)operation,["value"]=value,["desktop"]=desktop?.GetType().Name});
        if (track)
        {
            // Color sliders already coalesce edits and can send a newer draft while the previous one settles.
            if (ResidentSessionChanging && !settlingBrightness && !settlingDraft && !settlingDisplay && !settlingColor && !(residentExiting && operation==PanelOperation.ExitResident) ||
                !residentPending.TryBegin(action, allowConcurrent: desktop is PanelSetColor))
            {
                diagnostic?.Complete(outcome:"Busy");
                return new(PanelProtocol.Revision, PanelFrameKind.Result, Outcome: PanelOutcome.Busy,
                    Message: "此操作仍在处理，请等待回执。");
            }
        }
        try
        {
            await AwaitResidentBusinessAsync(operation,intentLease);
            if(operation==PanelOperation.SetBrightness&&(displayState?.Active!=true||!screenBrightness.HasValue||displayBusy))
                throw new IOException("亮度功能当前不可用，排队终值未发送。");
            var pendingResult = residentClient.SendAsync(operation, value, expected: expected, trialId: trial, desktop: desktop,
                preference: preference, layout: layout, osdAppearance: osdAppearance, icc: icc,
                tuning: tuning, tuningImport: tuningImport, plugin: plugin, maintenance: maintenance, application: application, expectedFrontendLease: intentLease);
            if (track) RefreshPaintedState();
            var result = await pendingResult;
            if (track && operation == PanelOperation.SelectMode && !closed &&
                result.Snapshot is { } modeSnapshot && (residentSnapshot == null || modeSnapshot.Revision > residentSnapshot.Revision))
            {
                residentPending.Complete(action);
                track = false;
            }
            if (!closed && result.Snapshot is { } snapshot) ApplyResidentSnapshot(snapshot);
            if (!closed && result.Desktop?.Lighting is { } lights)
                ApplyResidentLighting(lights, desktop is PanelSetKeyboardRgb or PanelUndoKeyboardRgb or PanelSetMonochrome);
            if (!closed && result.Desktop?.Color is { } color) ApplyResidentColor(color);
            if (!closed && result.Desktop?.Power is { } power)
            {
                residentPower = power;
                RefreshPaintedState();
            }
            diagnostic?.Complete(new System.Text.Json.Nodes.JsonObject{["Outcome"]=result.Outcome is { } outcome ? (int)outcome : null,["Message"]=result.Message,
                ["Settlement"]=result.ResultFacts is { } facts ? (int)facts.Settlement : null,
                ["Device"]=result.ResultFacts is { } deviceFacts ? (int)deviceFacts.Device : null,
                ["Persistence"]=result.ResultFacts is { } saveFacts ? (int)saveFacts.Persistence.State : null,
                ["Error"]=result.ResultFacts?.Error,["Warning"]=result.ResultFacts?.Warning},outcome:result.Outcome?.ToString()??"Unknown");
            return result;
        }
        catch(Exception error)
        {
            diagnostic?.Fail(error);
            throw;
        }
        finally
        {
            if (track)
            {
                residentPending.Complete(action);
                RefreshPaintedState();
            }
        }
    }
#endif


    private async Task RunResidentActionAsync(PanelOperation operation, int? value = null, int? expected = null,
        PanelDesktopRequest? desktop = null)
    {
        var result = await SendResidentAsync(operation, value, expected, desktop: desktop);
        // RequestId=0 is the local busy result above, not a remote Core receipt.
        if (result.RequestId > 0 && PanelResultPresentation.RequiresFacts(operation, desktop))
        {
            if (PanelResultPresentation.Failed(operation, result))
                await ShowMessage(operation is PanelOperation.ReadGpu or PanelOperation.SelectGpu ? "显卡设置未完成" : "后台操作未完成",
                    PanelResultPresentation.Details(result, "请刷新设备状态后重试。"));
            else if (operation == PanelOperation.SetBatteryLimit && PanelResultPresentation.BatterySaveFailed(result))
                await ShowMessage("硬件操作已确认，保存存在提示",
                    PanelResultPresentation.Details(result, "硬件已回读确认，但目标值未保存。"));
            else if (result.ResultFacts?.Warning is { } warning)
                await ShowMessage("后台操作存在提示", warning);
            return;
        }
        if (result.Outcome is PanelOutcome.Rejected or PanelOutcome.Busy or PanelOutcome.Unknown or PanelOutcome.ConfigurationSaveFailed)
            await ShowMessage("后台操作未完成", result.Message ?? "请刷新设备状态后重试。");
        else if (result.Outcome == PanelOutcome.ReadbackConfirmed && result.Message is { Length: > 0 } message &&
            operation == PanelOperation.Takeover)
            await ShowMessage("硬件操作已确认，保存存在提示", message);
    }

    private async Task SetResidentPreferenceAsync(PanelPreferenceRequest preference) =>
        RequireResidentResult(await SendResidentAsync(PanelOperation.Preferences, preference: preference), PanelOutcome.ConfigurationSaved);

    private async Task SetResidentBrightnessAsync(int value) =>
        RequireResidentResult(await SendResidentAsync(PanelOperation.SetBrightness, value,intentLease:brightnessInFlightLease>0?brightnessInFlightLease:null), PanelOutcome.ReadbackConfirmed);

    private async Task SaveResidentLayoutAsync(PanelLayoutEdit layout) =>
        RequireResidentResult(await SendResidentAsync(PanelOperation.Layout, layout: layout), PanelOutcome.ConfigurationSaved);

    private static void RequireResidentResult(PanelFrame result, PanelOutcome expected)
    {
        if (result.Outcome != expected) throw new IOException(result.Message ?? "后台未确认此操作。");
    }

    private async Task ToggleResidentLowRefreshAsync() =>
        RequireResidentResult(await SendResidentAsync(PanelOperation.Desktop, desktop: new PanelSetLowRefresh(!lowRefreshOnBattery)),
            PanelOutcome.ConfigurationSaved);

    private bool QueueResidentDetach()
    {
        if (residentDetaching || residentAllowClose || closed || dialogOpen || settingsDataBusy ||
            dataStorageExitPending || diagnosticExportBusy) return false;
        if(!TryOwnResidentLifecycle(ResidentLifecycleKind.Detach,PanelWakeTarget.Full,out var owner))return false;
        _=DetachResidentPanelAsync(owner);
        return true;
    }

    private async Task DetachResidentPanelAsync(ResidentLifecycleOwner owner)
    {
        try
        {
            // A new local lifecycle cannot enter between final gesture and the flag.
            CommitActivePaintEdits();
            residentDetaching=true;
            await SettleResidentColorAsync();
            HidePanelHandoff();
            overviewDrag?.Cancel();
            CancelMiniDrags();
            await residentKeyboardWork;
            if (brightnessWork is { } brightness) await brightness;
            while (!closed && (residentPending.Count != 0 || miniSaving || panelShapeChanging)) await Task.Delay(20);
            if (closed) return;
            var draft = CaptureFrontendDraft();
            var result = await residentClient!.SendAsync(PanelOperation.Detach, draft: draft, observedWake: residentWake,expectedFrontendLease:owner.Lease);
            RequireResidentResult(result, PanelOutcome.Detached);
            CloseResidentPanel();
        }
        catch (Exception error)
        {
            if (residentKeyboardWork.IsFaulted) residentKeyboardWork = Task.CompletedTask;
            if(ReferenceEquals(residentLifecycleOwner,owner))residentDetaching=false;
            ReleaseResidentLifecycle(owner);
            if (!closed) await ShowMessage("藏盘交接未完成", error.Message);
        }
        finally
        {
            if(ReferenceEquals(residentLifecycleOwner,owner))residentDetaching=false;
            ReleaseResidentLifecycle(owner);
            if(!closed)RefreshPaintedState();
        }
    }

    private void CloseResidentPanel()
    {
        if (!residentAllowClose && !closed)
        {
            DiagnosticLog.Record("resident.panel.closing", new System.Text.Json.Nodes.JsonObject
            {
                ["phase"] = residentClient?.Presentation.Phase.ToString(),
                ["detaching"] = residentDetaching,
                ["exiting"] = residentExiting,
#if VISUAL_BOUNDARY_CANDIDATE
                ["visualFatal"] = Volatile.Read(ref visualFatal),
#endif
            });
        }
#if VISUAL_BOUNDARY_CANDIDATE
        visualWindow?.Disconnect();
#endif
        ReleaseOutgoingFrontend();
        if (residentAllowClose || closed) return;
        AppWindow.Hide();
        residentPreparationCloak?.Dispose(); residentPreparationCloak = null;
        residentAllowClose = true;
        Close();
    }

    private bool residentExiting,residentSettlingExitGesture;
    private async Task ExitResidentFromPanelAsync()
    {
        if(residentLifecycleOwner!=null||residentExiting||residentDetaching||
            residentClient?.Presentation.Phase!=PanelFrontendPhase.Active)return;
        if(miniDraft!=null&&!await CanLeaveMiniEditor())return;
        if(!TryOwnResidentLifecycle(ResidentLifecycleKind.Exit,PanelWakeTarget.Full,out var owner))return;
        // Only a confirmed exit owns admission. End gestures that already began
        // before closing the gate; no new input can enter between drain snapshots.
        residentExiting=true;
        try
        {
            residentSettlingExitGesture=true;
            try {CommitActivePaintEdits();}
            finally {residentSettlingExitGesture=false;}
            RefreshPaintedState();
            await SettleResidentColorAsync();
            await residentKeyboardWork;
            if(brightnessWork is {} brightness)await brightness;
            RequireResidentResult(await SendResidentAsync(PanelOperation.ExitResident,intentLease:owner.Lease),PanelOutcome.Applied);
            CloseResidentPanel();
        }
        finally
        {
            residentSettlingExitGesture=false;residentExiting=false;
            ReleaseResidentLifecycle(owner);
            if(!closed)RefreshPaintedState(); // Rejected/cancelled exit restores local admission.
        }
    }
}
