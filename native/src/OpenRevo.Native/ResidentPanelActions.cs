using Microsoft.UI.Xaml;
using OpenRevo.Frontend;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
    private bool ResidentMiniSupported(string id)
    {
        if (id == "keyboard") return keyboard.Kind != "None";
        if (residentSnapshot?.Device?.Declared != true) return true;
        return id switch
        {
            "performance" => PanelSupportsPerformance || !PanelHardwareActive,
            "battery" => PanelSupportsBattery || !PanelHardwareActive,
            "boost" => PanelSupportsBoost || !PanelHardwareActive,
            "fn" => PanelSupportsFn,
            "touchpad" => CanShowTouchpadControl,
            _ => true
        };
    }

    private bool ResidentQuickAvailable(string key)
    {
        if (residentSnapshot?.Ready != true) return false;
        return key switch
        {
            "camera" => PanelHardwareActive && PaintQuickState(key).HasValue,
            "touchpad" => PanelHardwareActive && CanShowTouchpadControl && PaintQuickState(key).HasValue,
            "fn" => PanelHardwareActive && (extraSwitches.FnLock.HasValue || residentSnapshot.Device?.CanSendFnLock == true),
            "mic" or "win" or "wifi" or "bluetooth" => PaintQuickState(key).HasValue,
            "boost" => PanelHardwareActive && PanelSupportsBoost,
            "awake" or "osd" or "screen" => true,
            _ => false
        };
    }

    private async Task RunResidentQuickActionAsync(string key)
    {
        if (!ResidentQuickAvailable(key) || ResidentQuickBusy(key)) return;
        if (key == "screen")
        {
            await RunResidentActionAsync(PanelOperation.Desktop, desktop: new PanelScreenOff());
            return;
        }
        if (key == "fn" && !extraSwitches.FnLock.HasValue)
        {
            var controls = Paint.Inline(8, PB("开启 Fn 锁", () => RunResidentActionAsync(PanelOperation.SetDeclaredFnLock, 1), true),
                PB("关闭 Fn 锁", () => RunResidentActionAsync(PanelOperation.SetDeclaredFnLock, 0), true));
            await PaintDialog("F1–F12 模式", Paint.Stack(8, Paint.Text("请选择命令。当前固件状态未知。"), controls));
            return;
        }
        await RunResidentActionAsync(ResidentQuickOperation(key), key == "osd" ? (osdEnabled ? 0 : 1) : null);
    }

    private bool ResidentQuickBusy(string key) => key switch
    {
        "screen" => PanelActionBusy(PanelOperation.Desktop, typeof(PanelScreenOff)),
        "camera" or "touchpad" or "fn" or "boost" => PanelHardwareActionBusy(ResidentQuickOperation(key)),
        _ => PanelActionBusy(ResidentQuickOperation(key))
    };

    private static PanelOperation ResidentQuickOperation(string key) => key switch
        {
            "camera" => PanelOperation.ToggleCamera, "mic" => PanelOperation.ToggleMicrophone,
            "touchpad" => PanelOperation.ToggleTouchpad, "fn" => PanelOperation.ToggleFnLock,
            "win" => PanelOperation.ToggleWinLock, "boost" => PanelOperation.ToggleFanBoost,
            "awake" => PanelOperation.ToggleKeepAwake, "osd" => PanelOperation.SetOsdEnabled,
            "wifi" => PanelOperation.ToggleWifi, "bluetooth" => PanelOperation.ToggleBluetooth,
            _ => throw new ArgumentOutOfRangeException(nameof(key))
        };

    private async Task ChangeResidentRefreshAsync(int current, int target)
    {
        OpenRevo.ResidentProtocol.PanelRefreshTrial? acceptedTrial = null;
        displayBusy = true;
        UpdateDisplayValues();
        try
        {
            var result = await SendResidentAsync(PanelOperation.BeginRefresh, target, expected: current);
            if (residentRefreshTrials.Adopt(result.Trial) is not { } trial)
            {
                await ShowMessage("刷新率试切未完成", result.Message ?? "后台未确认试切。");
                return;
            }
            acceptedTrial = trial;
            if (closed || residentDetaching) return;
            int remaining = OpenRevo.Frontend.RefreshTrialState.RemainingMilliseconds(trial, DateTimeOffset.UtcNow);
            bool keep = await PaintDialog($"保留 {target} Hz？",
                Paint.Text("15 秒内确认，否则后台自动恢复原刷新率。"), "保留", "恢复", remaining);
            if (closed || residentDetaching) return;
            var outcome = await SendResidentAsync(OpenRevo.Frontend.RefreshTrialState.Completion(keep), trial: trial.Id);
            RequireResidentResult(outcome, PanelOutcome.ReadbackConfirmed);
        }
        catch (Exception error)
        {
            if (!closed && !residentDetaching) await ShowMessage("刷新率未确认", error.Message);
        }
        finally
        {
            if (acceptedTrial != null) residentRefreshTrials.Settle(acceptedTrial.Id);
            displayBusy = false;
            if (!closed) UpdateDisplayValues();
        }
    }

    
#if RESIDENT_PANEL_HOST
private bool PaintGpuBusy => gpuChanging || PanelHardwareActionBusy(PanelOperation.SelectGpu);
#else
private bool PaintGpuBusy => gpuChanging || residentClient != null && PanelHardwareActionBusy(PanelOperation.SelectGpu);
#endif


    private async Task RunResidentGpuAsync(int target)
    {
        if (closed || PaintGpuBusy || target != 0 && (!PanelHardwareActive || gpuState?.Known != true)) return;
        gpuChanging = true;
        try
        {
            if (target == 0) await RunResidentActionAsync(PanelOperation.ReadGpu);
            else
            {
                var reply = await SendResidentAsync(PanelOperation.SelectGpu, target, expected: gpuState!.Mode);
                if (PanelResultPresentation.Failed(PanelOperation.SelectGpu, reply))
                    await GpuMessage("显卡设置未完成", PanelResultPresentation.Details(reply, "请刷新显卡状态。"));
                else
                {
                    var facts = reply.ResultFacts!;
                    if (facts.Device == PanelDeviceExecution.ReadbackConfirmed)
                        await GpuMessage(GpuRestartPending ? "显卡模式已保存" : "显卡设置已确认",
                            PanelResultPresentation.WithWarning(reply, GpuRestartPending ? $"已选择{OriginalGpuName(target)}，重启后生效。" : $"已回读{OriginalGpuName(target)}。"));
                    else if (facts.Device == PanelDeviceExecution.CommandSent)
                        await GpuMessage("显卡命令已发送", PanelResultPresentation.WithWarning(reply, "设备尚未回读确认。"));
                    else if (facts.Warning is { } warning)
                        await GpuMessage("显卡操作存在提示", warning);
                }
            }
        }
        finally { gpuChanging = false; RefreshPaintedState(); }
    }

    private Task residentKeyboardWork = Task.CompletedTask;
    private readonly KeyboardEdits residentKeyboardEdits = new();
    private bool residentKeyboardDraining;
    private bool ResidentKeyboardEditing => residentKeyboardEdits.IsEditing;

    private void QueueResidentKeyboardEdit(bool immediate)
    {
        int level = rgbMode == "关闭背光" ? 0 : rgbLevel;
        if (level > 0 && residentLighting?.Keyboard?.CommandOnly == true) level = 1;
        var requested = new PanelSetKeyboardRgb(SelectedLightingColor, level, rgbMode == "彩虹循环");
        QueueResidentKeyboardRequest(requested, immediate);
    }

    private void QueueResidentKeyboardRequest(PanelDesktopRequest requested, bool immediate)
    {
        if(residentExiting)return; // Existing accepted work still drains below.

        if (!residentKeyboardEdits.Offer(requested, immediate ? 0 : Environment.TickCount64 + 100)) return;
        if (!residentKeyboardDraining) StartResidentKeyboardDrain();
        RefreshPaintedState();
    }

    private void StartResidentKeyboardDrain()
    {
        // Register the owner before an async body can complete or reenter inline.
        var completion = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        residentKeyboardDraining = true;
        residentKeyboardWork = completion.Task;
        _ = DrainResidentKeyboardEditsAsync(completion);
    }

    private async Task DrainResidentKeyboardEditsAsync(TaskCompletionSource completion)
    {
        Exception? failure = null;
        try
        {
            do
            {
                try
                {
                    while (!closed && residentKeyboardEdits.TryTake(Environment.TickCount64, residentDetaching,
                        out var requested, out long remaining))
                    {
                        if (remaining > 0)
                        {
                            await Task.Delay((int)remaining);
                            continue;
                        }
                        bool succeeded = false;
                        try
                        {
                            var result = await SendResidentAsync(PanelOperation.Desktop, desktop: requested);
                            if (requested is PanelSetMonochrome)
                            {
                                if (PanelResultPresentation.Failed(PanelOperation.Desktop, result))
                                    throw new IOException(PanelResultPresentation.Details(result, "后台未确认此操作。"));
                                monochromeNotice = PanelResultPresentation.WithWarning(result,
                                    result.ResultFacts!.Device == PanelDeviceExecution.CommandSent ? "命令已发送 · 尚未回读确认" : "已回读确认");
                            }
                            else if (result.Outcome != PanelOutcome.CommandSent)
                                RequireResidentResult(result, PanelOutcome.ReadbackConfirmed);
                            succeeded = true;
                        }
                        catch (Exception error)
                        {
                            if (closed) return;
                            if (residentKeyboardEdits.Pending != null) continue;
                            if (residentDetaching) throw;
                            await ShowMessage("背光设置未完成", error.Message);
                        }
                        finally { residentKeyboardEdits.Settle(succeeded); }
                    }
                }
                finally
                {
                    residentKeyboardEdits.ClearPending();
                    if (!closed)
                    {
                        ApplyResidentKeyboardReadback(residentLighting?.Keyboard?.ConfirmedRgb);
                        RefreshPaintedState();
                    }
                }
            }
            while (!closed && residentKeyboardEdits.Pending != null);
        }
        catch (Exception error) { failure = error; }
        finally
        {
            residentKeyboardDraining = false;
            // Cleanup callbacks may have accepted a new tail even on a fault.
            if (!closed && residentKeyboardEdits.Pending != null) StartResidentKeyboardDrain();
            if (failure == null) completion.TrySetResult();
            else completion.TrySetException(failure);
        }
    }

    private Task UndoResidentKeyboardAsync() => !ResidentKeyboardEditing
        ? RunResidentActionAsync(PanelOperation.Desktop, desktop: new PanelUndoKeyboardRgb())
        : Task.CompletedTask;
    private Task SetResidentMonochromeAsync(int level,bool finalCommit=false)
    {
        QueueResidentKeyboardRequest(new PanelSetMonochrome(level), immediate: finalCommit);
        return Task.CompletedTask;
    }

    private void RenderResidentDetails(string route)
    {
        switch (route)
        {
            case "minicustomization": RenderMiniCustomization(); break;
            case "devices": RenderPaintedLighting(); break;
            case "plugins": RenderResidentPlugins(); break;
            case "lightingzone": case "display": case "color":
            case "power": case "sleep": case "tuning": RenderPaintedDetails(route); break;
            case "storage": case "diagnostics":
                RenderPaintedDetails(route);
                _ = ReadResidentMaintenanceSettingsAsync();
                break;
            case "settings": case "osdsettings": case "updates": RenderPaintedDetails(route); break;
            default:
                page.Children.Add(Paint.Text("此页面仍在接入常驻后台。", 14, muted: true));
                break;
        }
    }
}
