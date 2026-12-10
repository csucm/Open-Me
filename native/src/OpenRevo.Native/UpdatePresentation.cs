using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif

using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
    private UpdatePreferences? updatePreferences;
    private bool loadingUpdatePreferences, savingUpdatePreferences, checkingUpdate;
    private ResidentUpdateCheck? residentUpdateCheck;
    private bool? automaticUpdateTarget;
    private bool updatePromptQueued, updatePromptManual;
    private string? updatePromptedTag;
    private PanelUpdateSnapshot? updatePrompt;

    
#if RESIDENT_PANEL_HOST
private PanelUpdateSnapshot? PresentedUpdate => ResidentUpdate;
#else
private PanelUpdateSnapshot? PresentedUpdate => residentClient != null ? ResidentUpdate : availableUpdate is { } release
        ? new(BuildInfo.PublicReleaseVersion.ToString(3), File.Exists(Path.Combine(AppContext.BaseDirectory, "unins000.exe")),
            PanelUpdatePhase.Available, release.Version.ToString(3), release.Size, ReleaseTag: release.Tag, ReleaseNotes: release.Notes)
        : null;
#endif


    
#if RESIDENT_PANEL_HOST
private bool CanCheckUpdate => !closed && !residentDetaching && !exitRequested && !checkingUpdate && residentUpdateCheck == null && !PaintUpdateBusy && (residentSnapshot?.Ready == true && !ResidentUpdateRequestBusy);
#else
private bool CanCheckUpdate => !closed && !residentDetaching && !exitRequested && !checkingUpdate && residentUpdateCheck == null && !PaintUpdateBusy &&
        (residentClient == null || residentSnapshot?.Ready == true && !ResidentUpdateRequestBusy);
#endif


    
#if RESIDENT_PANEL_HOST
private async Task<UpdatePreferences> UpdateSettingsAsync(PanelApplicationAction action, bool? enabled = null, string? tag = null)
    {
        var reply = await SendResidentAsync(PanelOperation.Application, backgroundRead: action == PanelApplicationAction.ReadUpdatePreferences, application: new(action, enabled, tag));
        RequireResidentResult(reply, PanelOutcome.Applied);
        var saved = reply.Application?.UpdatePreferences ?? throw new IOException("后台未返回更新设置。");
        return new(saved.AutoCheck, saved.LastChecked, saved.LastShownTag);
    }
#else
private async Task<UpdatePreferences> UpdateSettingsAsync(PanelApplicationAction action, bool? enabled = null, string? tag = null)
    {
        if (residentClient == null)
            return await Task.Run(() => UpdatePreferenceStore.Edit(AppData.DirectoryPath, action switch
            {
                PanelApplicationAction.SetUpdateAutoCheck => value => value with { AutoCheck = enabled!.Value },
                PanelApplicationAction.MarkUpdateShown => value => value with { LastShownTag = tag },
                _ => null
            }));
        var reply = await SendResidentAsync(PanelOperation.Application,
            backgroundRead: action == PanelApplicationAction.ReadUpdatePreferences,
            application: new(action, enabled, tag));
        RequireResidentResult(reply, PanelOutcome.Applied);
        var saved = reply.Application?.UpdatePreferences ?? throw new IOException("后台未返回更新设置。");
        return new(saved.AutoCheck, saved.LastChecked, saved.LastShownTag);
    }
#endif


    
#if RESIDENT_PANEL_HOST
private async Task PrepareAutomaticUpdateAsync()
    {
        if (closed || residentDetaching || !IsVisibleNow() || loadingUpdatePreferences || (!residentFirstFrameReady || residentSnapshot?.Ready != true))
            return;
        loadingUpdatePreferences = true;
        try
        {
            if (updatePreferences == null)
            {
                var saved = await UpdateSettingsAsync(PanelApplicationAction.ReadUpdatePreferences);
                updatePreferences ??= saved;
            }
            RefreshPaintedState();
            if (closed || residentDetaching || !IsVisibleNow() || savingUpdatePreferences || !updatePreferences.AutoCheck)
                return;
            var last = updatePreferences.LastChecked;
            if (last == null || DateTimeOffset.UtcNow - last >= TimeSpan.FromHours(24) || last > DateTimeOffset.UtcNow)
                await CheckForUpdatesAsync(automatic: true);
            else if (PresentedUpdate is { Phase: PanelUpdatePhase.Available } found)
                QueueUpdatePrompt(found, false);
        }
        catch (Exception error)
        {
            DiagnosticLog.Failure("update.preferences.read", error, throttle: true);
        }
        finally
        {
            loadingUpdatePreferences = false;
        }
    }
#else
private async Task PrepareAutomaticUpdateAsync()
    {
        if (uiReviewMode || closed || residentDetaching || !IsVisibleNow() || loadingUpdatePreferences ||
            residentClient != null && (!residentFirstFrameReady || residentSnapshot?.Ready != true)) return;
        loadingUpdatePreferences = true;
        try
        {
            if (updatePreferences == null)
            {
                var saved = await UpdateSettingsAsync(PanelApplicationAction.ReadUpdatePreferences);
                updatePreferences ??= saved;
            }
            RefreshPaintedState();
            if (closed || residentDetaching || !IsVisibleNow() || savingUpdatePreferences || !updatePreferences.AutoCheck) return;
            var last = updatePreferences.LastChecked;
            if (last == null || DateTimeOffset.UtcNow - last >= TimeSpan.FromHours(24) || last > DateTimeOffset.UtcNow)
                await CheckForUpdatesAsync(automatic: true);
            else if (PresentedUpdate is { Phase: PanelUpdatePhase.Available } found) QueueUpdatePrompt(found, false);
        }
        catch (Exception error) { DiagnosticLog.Failure("update.preferences.read", error, throttle: true); }
        finally { loadingUpdatePreferences = false; }
    }
#endif


    
    private async Task SetAutomaticUpdateAsync(bool enabled)
    {
#if !RESIDENT_PANEL_HOST
        if (uiReviewMode) return;
#endif
        automaticUpdateTarget = enabled;
        if (savingUpdatePreferences) return;
        savingUpdatePreferences = true;
        bool enabledByThisEdit = false;
        Exception? failure = null;
        try
        {
            while (automaticUpdateTarget is { } target && !closed && !residentDetaching)
            {
                if (updatePreferences?.AutoCheck != target)
                {
                    updatePreferences = await UpdateSettingsAsync(PanelApplicationAction.SetUpdateAutoCheck, target);
                    enabledByThisEdit = updatePreferences.AutoCheck;
                }
                if (automaticUpdateTarget == target) automaticUpdateTarget = null;
            }
        }
        catch (Exception error)
        {
            automaticUpdateTarget = null;
            failure = error;
        }
        finally
        {
            savingUpdatePreferences = false;
            if (!closed) RefreshPaintedState();
        }
        if (failure != null && !closed && !residentDetaching)
            await ShowMessage("更新设置未保存", failure.Message);
        else if (enabledByThisEdit && updatePreferences?.AutoCheck == true)
            _ = CheckForUpdatesAsync(automatic: true);
    }

    private ToggleSwitch PaintAutomaticUpdateToggle()
    {
        bool Value() => automaticUpdateTarget ?? updatePreferences?.AutoCheck ?? false;
        var toggle = PaintSwitch.Create("自动检查更新", Value(), enabled => _ = SetAutomaticUpdateAsync(enabled));
        paintBindings.Add(() =>
        {
            PaintSwitch.SetReadback(toggle, Value());
#if RESIDENT_PANEL_HOST
            toggle.IsEnabled = !ResidentSessionChanging && ResidentUpdate?.CanInstall == true;
#else
            toggle.IsEnabled = !uiReviewMode && !ResidentSessionChanging &&
                (residentClient == null || ResidentUpdate?.CanInstall == true);
#endif
        });
        return toggle;
    }


    
    private async Task CheckForUpdatesAsync(bool automatic)
    {
#if !RESIDENT_PANEL_HOST
        if (uiReviewMode) return;
#endif
        if (!CanCheckUpdate || automatic && (!IsVisibleNow() || updatePreferences?.AutoCheck != true))
            return;
        checkingUpdate = true;
        updateCheckNotice = null;
#if !RESIDENT_PANEL_HOST
        if (residentClient == null)
        {
            await CheckForLegacyUpdatesAsync(automatic);
            return;
        }
#endif
        var check = new ResidentUpdateCheck(residentSnapshot?.Revision ?? 0, manual: !automatic);
        residentUpdateCheck = check;
        SyncUpdateControls();
        try
        {
            var reply = await SendResidentApplicationAsync(PanelApplicationAction.CheckUpdate);
            RequireResidentResult(reply, PanelOutcome.CommandSent);
            updatePreferences = (updatePreferences ?? new()) with { LastChecked = DateTimeOffset.UtcNow };
            check.Accept(reply.Snapshot);
            ObserveUpdateResult();
        }
        catch (Exception error)
        {
            residentUpdateCheck = null;
            updateCheckNotice = (ResidentUpdate, UpdateCheckIncomplete);
            DiagnosticLog.Failure("update.check.failed", error);
        }
        finally
        {
            checkingUpdate = false;
            SyncUpdateControls();
        }
    }

#if !RESIDENT_PANEL_HOST
    private async Task CheckForLegacyUpdatesAsync(bool automatic)
    {
        updateBusy = true;
        updateMessage = UpdateCheckInProgress;
        SyncUpdateControls();
        try
        {
            try
            {
                updatePreferences = await Task.Run(() => UpdatePreferenceStore.Edit(AppData.DirectoryPath,
                    value => value with { LastChecked = DateTimeOffset.UtcNow }));
            }
            catch (Exception error) { DiagnosticLog.Failure("update.check_time.save", error); }
            using var http = new HttpClient { Timeout = TimeSpan.FromSeconds(20) };
            availableUpdate = await new ReleaseUpdater(http).CheckAsync(ReleaseUpdater.InstalledUpdateVersion(BuildInfo.PublicReleaseVersion));
            updateMessage = availableUpdate == null ? UpdateIsCurrent : $"发现 {availableUpdate.Version.ToString(3)}，可查看更新日志。";
        }
        catch (Exception error)
        {
            availableUpdate = null;
            updateMessage = UpdateCheckIncomplete;
            DiagnosticLog.Failure("update.check.failed", error);
        }
        finally
        {
            checkingUpdate = false;
            updateBusy = false;
            SyncUpdateControls();
        }
        if (PresentedUpdate is { } found) QueueUpdatePrompt(found, !automatic);
    }
#endif

    private sealed class ResidentUpdateCheck(long initialRevision, bool manual)
    {
        private bool accepted, sawChecking;
        private long? replyRevision;
        public bool Manual { get; } = manual;

        // The transport captures state for CommandSent after Core publishes
        // Checking. A newer terminal in that reply also covers fast checks.
        public void Accept(PanelSnapshot? snapshot)
        {
            accepted = true;
            if (snapshot is { } reply && reply.Revision > initialRevision &&
                (reply.Update?.Phase == PanelUpdatePhase.Checking || IsTerminal(reply.Update)))
                replyRevision = reply.Revision;
        }

        public bool Observe(PanelSnapshot? snapshot)
        {
            if (snapshot is not { } next || next.Revision <= initialRevision) return false;
            if (next.Update?.Phase == PanelUpdatePhase.Checking) sawChecking = true;
            return accepted && IsTerminal(next.Update) &&
                (replyRevision is long revision ? next.Revision >= revision : sawChecking);
        }

        private static bool IsTerminal(PanelUpdateSnapshot? update) => update is
            { Phase: PanelUpdatePhase.Available or PanelUpdatePhase.Current or PanelUpdatePhase.Cancelled }
            or { Phase: PanelUpdatePhase.Failed, AvailableVersion: null };
    }

    private void ObserveUpdateResult(bool updateChanged = false)
    {
        bool manual = false;
        if (residentUpdateCheck is { } check)
        {
            if (!check.Observe(residentSnapshot))
            {
                if (updateChanged) SyncUpdateControls();
                return;
            }
            manual = check.Manual;
            residentUpdateCheck = null;
            updateChanged = true;
        }
        if (updateChanged) SyncUpdateControls();
        if (updateChanged && ResidentUpdate is { Phase: PanelUpdatePhase.Available } result)
            QueueUpdatePrompt(result, manual);
    }

    private void QueueUpdatePrompt(PanelUpdateSnapshot release, bool manual)
    {
        if (closed || residentDetaching || residentUpdateCheck != null || release.ReleaseTag is not { Length: > 0 } tag) return;
        if (!manual && (updatePreferences?.AutoCheck != true || updatePreferences.LastShownTag == tag || updatePromptedTag == tag)) return;
        updatePrompt = release;
        updatePromptManual |= manual;
        if (updatePromptQueued) return;
        updatePromptQueued = true;
        _ = ShowQueuedUpdateAsync();
    }

    private async Task ShowQueuedUpdateAsync()
    {
        try
        {
            // Only the UI waits for a place to present a pending result. Hidden panels start no checks.
            while (!closed && !residentDetaching &&
                (dialogOpen || panelShapeChanging || !IsVisibleNow() || root.XamlRoot == null))
                await Task.Delay(100);
            var release = updatePrompt;
            bool manual = updatePromptManual;
            updatePrompt = null;
            updatePromptManual = false;
            if (closed || residentDetaching || release == null || !IsCurrentUpdateOffer(release) ||
                !manual && updatePreferences?.AutoCheck != true) return;
            updatePromptedTag = release.ReleaseTag;
            bool install = await ShowUpdateDialogAsync(release);
            if (closed || residentDetaching) return;
            try { updatePreferences = await UpdateSettingsAsync(PanelApplicationAction.MarkUpdateShown, tag: release.ReleaseTag); }
            catch (Exception error) { DiagnosticLog.Failure("update.prompt.save", error); }
            if (install && release.CanInstall && !closed && !residentDetaching && IsCurrentUpdateOffer(release))
                await DownloadNativeUpdate();
        }
        catch (Exception error) { DiagnosticLog.Failure("update.prompt.failed", error); }
        finally
        {
            var next = updatePrompt;
            bool manual = updatePromptManual;
            updatePromptQueued = false;
            updatePromptManual = false;
            updatePrompt = null;
            if (next != null && IsCurrentUpdateOffer(next)) QueueUpdatePrompt(next, manual);
        }
    }

    private bool IsCurrentUpdateOffer(PanelUpdateSnapshot release) => residentUpdateCheck == null && !PaintUpdateBusy &&
        PresentedUpdate is { Phase: PanelUpdatePhase.Available } current && current == release;

    private async Task<bool> ShowUpdateDialogAsync(PanelUpdateSnapshot release)
    {
        var notes = Paint.Text("", 13);
        string body = string.IsNullOrWhiteSpace(release.ReleaseNotes) ? "此版本未提供更新说明。" : release.ReleaseNotes;
        foreach (string line in body.Replace("\r", "").Split('\n'))
        {
            string text = line.TrimEnd();
            bool heading = text.StartsWith('#');
            if (heading) text = text.TrimStart('#', ' ');
            if (text.StartsWith("- ") || text.StartsWith("* ")) text = "• " + text[2..];
            text = text.Replace("**", "").Replace("`", "");
            notes.Inlines.Add(new Microsoft.UI.Xaml.Documents.Run
            {
                Text = text + "\n",
                FontWeight = heading ? Microsoft.UI.Text.FontWeights.SemiBold : Microsoft.UI.Text.FontWeights.Normal
            });
        }
        notes.IsTextSelectionEnabled = true;
        var scrollNotes = new ScrollViewer
        {
            Content = notes, VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            VerticalScrollMode = ScrollMode.Enabled, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            HorizontalScrollMode = ScrollMode.Disabled, IsTabStop = true
        };
        void Resize(object? sender, object args) => scrollNotes.MaxHeight = Math.Clamp(root.XamlRoot.Size.Height - 240, 48, 360);
        Resize(null, EventArgs.Empty);
        var surface = root.XamlRoot;
        surface.Changed += Resize;
        try
        {
            return await PaintDialog($"发现新版本 {release.AvailableVersion}", Paint.Stack(12,
                Paint.Text($"当前 {release.CurrentVersion}  ·  安装包 {release.Size / 1048576d:F1} MiB", 12, muted: true),
                scrollNotes), release.CanInstall ? "下载并安装" : "", "稍后");
        }
        finally { surface.Changed -= Resize; }
    }

    
#if RESIDENT_PANEL_HOST
private FrameworkElement PaintUpdateSection()
    {
        var automatic = PaintAutomaticUpdateToggle();
        var check = PB("检查更新", CheckNativeUpdate);
        var notes = PB("查看说明", () =>
        {
            if (PresentedUpdate is { } release)
                QueueUpdatePrompt(release, true);
            return Task.CompletedTask;
        });
        var resume = PB("继续下载", DownloadNativeUpdate);
        var cancel = PB("取消下载", async () =>
        {
            await RunResidentUpdateActionAsync(PanelApplicationAction.CancelUpdate);
        });
        var progress = new ProgressBar
        {
            Minimum = 0,
            Maximum = 100,
            Height = 4
        };
        var releasePage = PB("打开发布页", () => OpenSettings(ReleaseUpdater.ReleasesPage));
        foreach (var button in new[]
        {
            check,
            notes,
            resume,
            cancel,
            releasePage
        }

        )
        {
            button.Width = 112;
            button.MinHeight = 36;
        }

        var notesRow = PaintSetting("版本更新说明", "查看新版本的改动和安装提示。", notes);
        var downloadRow = PaintSetting("下载管理", "中断后可继续；取消后清理本次下载。", Paint.Inline(8, resume, cancel));
        paintBindings.Add(() =>
        {
            check.IsEnabled = CanCheckUpdate;
            notesRow.Visibility = PresentedUpdate?.ReleaseTag != null ? Visibility.Visible : Visibility.Collapsed;
            notes.IsEnabled = !PaintUpdateBusy && !updatePromptQueued;
            resume.Visibility = ResidentUpdate is { Phase: PanelUpdatePhase.Failed, AvailableVersion: not null, CanInstall: true } ? Visibility.Visible : Visibility.Collapsed;
            resume.IsEnabled = !PaintUpdateBusy && !ResidentUpdateRequestBusy && !checkingUpdate;
            bool downloading = ResidentUpdate?.Phase == PanelUpdatePhase.Downloading;
            cancel.Visibility = downloading || resume.Visibility == Visibility.Visible ? Visibility.Visible : Visibility.Collapsed;
            downloadRow.Visibility = cancel.Visibility;
            progress.Visibility = downloading || PaintCheckingUpdate ? Visibility.Visible : Visibility.Collapsed;
            progress.IsIndeterminate = PaintCheckingUpdate;
            progress.Value = ResidentUpdate?.Percent ?? 0;
        });
        return Paint.Stack(0, PaintSetting("自动检查更新", "打开或唤醒面板时，每 24 小时检查一次。", automatic), Paint.Rule(Paint.Between(Paint.Stack(4, Paint.Text("软件更新"), Paint.Text("优先国内镜像；下载并校验后安装。", 12, muted: true), PT(() => PaintUpdateMessage, 12, muted: true), progress), check)), notesRow, downloadRow, PaintSetting("版本发布", "查看已发布版本、安装包和完整更新说明。", releasePage));
    }
#else
private FrameworkElement PaintUpdateSection()
    {
        var automatic = PaintAutomaticUpdateToggle();
        var check = PB("检查更新", CheckNativeUpdate);
        var notes = PB("查看说明", () =>
        {
            if (PresentedUpdate is { } release) QueueUpdatePrompt(release, true);
            return Task.CompletedTask;
        });
        var resume = PB("继续下载", DownloadNativeUpdate);
        var cancel = PB("取消下载", async () =>
        {
            if (residentClient == null)
            {
                if (updateCancellation != null) updateCancellation.Cancel();
                else if (legacyUpdateCache != null)
                {
                    ReleaseUpdater.CleanDownloadCache(legacyUpdateCache);
                    updateMessage = "下载已取消。";
                    SyncUpdateControls();
                }
            }
            else await RunResidentUpdateActionAsync(PanelApplicationAction.CancelUpdate);
        });
        var progress = new ProgressBar { Minimum = 0, Maximum = 100, Height = 4 };
        var releasePage = PB("打开发布页", () => OpenSettings(ReleaseUpdater.ReleasesPage));
        foreach (var button in new[] { check, notes, resume, cancel, releasePage })
        {
            button.Width = 112;
            button.MinHeight = 36;
        }
        var notesRow = PaintSetting("版本更新说明", "查看新版本的改动和安装提示。", notes);
        var downloadRow = PaintSetting("下载管理", "中断后可继续；取消后清理本次下载。", Paint.Inline(8, resume, cancel));
        paintBindings.Add(() =>
        {
            check.IsEnabled = CanCheckUpdate;
            notesRow.Visibility = PresentedUpdate?.ReleaseTag != null ? Visibility.Visible : Visibility.Collapsed;
            notes.IsEnabled = !PaintUpdateBusy && !updatePromptQueued;
            resume.Visibility = residentClient != null ? ResidentUpdate is { Phase: PanelUpdatePhase.Failed, AvailableVersion: not null, CanInstall: true }
                ? Visibility.Visible : Visibility.Collapsed : availableUpdate != null && updateMessage.StartsWith("更新失败：")
                    ? Visibility.Visible : Visibility.Collapsed;
            resume.IsEnabled = !PaintUpdateBusy && !ResidentUpdateRequestBusy && !checkingUpdate;
            bool downloading = residentClient != null ? ResidentUpdate?.Phase == PanelUpdatePhase.Downloading : updateCancellation != null;
            cancel.Visibility = downloading || resume.Visibility == Visibility.Visible ? Visibility.Visible : Visibility.Collapsed;
            downloadRow.Visibility = cancel.Visibility;
            progress.Visibility = downloading || PaintCheckingUpdate ? Visibility.Visible : Visibility.Collapsed;
            progress.IsIndeterminate = PaintCheckingUpdate || residentClient == null;
            progress.Value = ResidentUpdate?.Percent ?? 0;
        });
        return Paint.Stack(0,
            PaintSetting("自动检查更新", "打开或唤醒面板时，每 24 小时检查一次。", automatic),
            Paint.Rule(Paint.Between(Paint.Stack(4, Paint.Text("软件更新"),
                Paint.Text("优先国内镜像；下载并校验后安装。", 12, muted: true),
                PT(() => PaintUpdateMessage, 12, muted: true), progress), check)),
            notesRow, downloadRow,
            PaintSetting("版本发布", "查看已发布版本、安装包和完整更新说明。", releasePage));
    }
#endif

}
