using System.Diagnostics;

#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif

using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
    private PanelMaintenanceSnapshot? residentMaintenance;
    private bool residentMaintenanceReading;
    private DiagnosticExportScope diagnosticExportScope=DiagnosticExportScope.Standard;
    
#if RESIDENT_PANEL_HOST
private int PaintLogLevel => residentMaintenance?.LogLevel ?? 0;
#else
private int PaintLogLevel => residentClient == null ? systemPreferences.LogLevel : residentMaintenance?.LogLevel ?? 0;
#endif

    
#if RESIDENT_PANEL_HOST
private string PaintLogFilter => residentMaintenance?.LogFilter ?? "";
#else
private string PaintLogFilter => residentClient == null ? systemPreferences.LogFilter : residentMaintenance?.LogFilter ?? "";
#endif


    private async Task<PanelFrame> SendMaintenanceAsync(PanelMaintenanceRequest request, bool backgroundRead = false)
    {
        var reply = await SendResidentAsync(PanelOperation.Maintenance, backgroundRead: backgroundRead, maintenance: request);
        if (reply.Maintenance?.Settings is { } settings)
        {
            residentMaintenance=settings;
            NativeAppLog.Level=settings.LogLevel;NativeAppLog.Filter=settings.LogFilter;
        }
        return reply;
    }

    private async Task ReadResidentMaintenanceSettingsAsync()
    {
        if (!residentFirstFrameReady || residentMaintenance != null || residentMaintenanceReading || closed || residentDetaching ||
            residentSnapshot?.Ready != true) return;
        residentMaintenanceReading = true;
        try
        {
            RequireResidentResult(await SendMaintenanceAsync(new(PanelMaintenanceAction.Read), backgroundRead: true), PanelOutcome.Applied);
            if (PaintRoute == "diagnostics") QueueResidentRender();
            else RefreshPaintedState();
        }
        catch (Exception error) { if (!closed) actions.Add("后台存储状态：" + error.Message); }
        finally { residentMaintenanceReading = false; }
    }

    private async Task OpenResidentMaintenanceFolderAsync(bool diagnostics)
    {
        var reply = await SendMaintenanceAsync(new(diagnostics ? PanelMaintenanceAction.OpenDiagnostics : PanelMaintenanceAction.OpenData));
        RequireResidentResult(reply, PanelOutcome.Applied);
        if (reply.Maintenance?.Directory is { } directory && !closed && !residentDetaching)
            Process.Start(new ProcessStartInfo(directory) { UseShellExecute = true });
    }

    private async Task ResetResidentStorageAsync()
    {
        if (settingsDataBusy || closed || residentDetaching || residentSnapshot?.Ready != true) return;
        settingsDataBusy = true;
        RefreshPaintedState();
        try
        {
            if (!await Confirm("清除本版用户数据？", "将本版配置、方案和诊断移至安装目录内的备份目录，恢复空目录后退出程序。")) return;
            var request = new PanelMaintenanceRequest(PanelMaintenanceAction.Reset, Confirmed: true);
            if (closed || residentDetaching) return;
            var reply = await SendMaintenanceAsync(request);
            dataStorageExitPending = reply.Maintenance?.ExitRequired == true;
            if (reply.Outcome != PanelOutcome.ConfigurationSaved)
            {
                await ShowMessage("数据未清除", reply.Message ?? "后台未确认保存。");
                return;
            }
            string path = reply.Maintenance?.Directory ?? "未知";
            await ShowMessage("数据已备份并清空", "原数据保留在：" + path + "。关闭提示后退出程序。");
        }
        finally
        {
            settingsDataBusy = false;
            if (dataStorageExitPending && !closed)
            {
                try { RequireResidentResult(await SendResidentAsync(PanelOperation.ExitResident), PanelOutcome.Applied); }
                catch (IOException error) { actions.Add("维护后退出连接：" + error.Message); }
                finally { CloseResidentPanel(); }
            }
            if (!closed) RefreshPaintedState();
        }
    }

    private async Task ExportResidentDiagnosticAsync()
    {
        if (diagnosticExportBusy || closed || residentDetaching) return;
        diagnosticExportBusy = true;
        string? temporary = null;
        try
        {
            var directory = await SendMaintenanceAsync(new(PanelMaintenanceAction.OpenDiagnostics));
            RequireResidentResult(directory, PanelOutcome.Applied);
            var picker = new Microsoft.Windows.Storage.Pickers.FileSavePicker(AppWindow.Id)
            {
                SuggestedFileName = $"report-{DateTime.Now:yyyyMMdd-HHmmss}-{Guid.NewGuid():N}",
                SuggestedStartFolder = directory.Maintenance?.Directory ?? ""
            };
            picker.FileTypeChoices.Add("诊断报告 JSON", [".json"]);
            var selected = await picker.PickSaveFileAsync();
            if (selected == null || closed || residentDetaching) return;
            var reply = await SendMaintenanceAsync(new(PanelMaintenanceAction.ReadReport));
            RequireResidentResult(reply, PanelOutcome.Applied);
            if (closed || residentDetaching) return;
            var document = System.Text.Json.Nodes.JsonNode.Parse(reply.Maintenance?.Report ?? throw new IOException("后台未返回报告内容。"))!.AsObject();
            document["panelLogs"] = DiagnosticLog.CollectPanel();
            DiagnosticReportScope.Apply(document,diagnosticExportScope);
            string report = document.ToJsonString(new(){WriteIndented=true});
            if(System.Text.Encoding.UTF8.GetByteCount(report)>6*1024*1024)throw new IOException("诊断报告超过边界。");
            temporary = selected.Path + "-" + Guid.NewGuid().ToString("N") + ".tmp";
            await File.WriteAllTextAsync(temporary, report);
            File.Move(temporary, selected.Path, overwrite: true);
            temporary = null;
            diagnosticExportLastPath = selected.Path;
            if (await PaintDialog("诊断报告已保存", Paint.Text(selected.Path), "打开所在文件夹", "完成") &&
                Path.GetDirectoryName(selected.Path) is { } containingFolder)
                Process.Start(new ProcessStartInfo(containingFolder) { UseShellExecute = true });
        }
        finally
        {
            diagnosticExportBusy = false;
            if (temporary != null)
            {
                try { File.Delete(temporary); }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException)
                { actions.Add("报告临时文件：" + error.Message); }
            }
        }
    }

    
#if RESIDENT_PANEL_HOST
private async Task SavePaintLoggingAsync(int level, string filter)
    {
        var reply = await SendMaintenanceAsync(new(PanelMaintenanceAction.SetLogging, LogLevel: level, LogFilter: filter));
        RequireResidentResult(reply, PanelOutcome.ConfigurationSaved);
        if (reply.Message != null)
            await ShowMessage("调试日志", reply.Message);
    }
#else
private async Task SavePaintLoggingAsync(int level, string filter)
    {
        if (residentClient == null)
        {
            await SaveSystemSettings(systemPreferences with { LogLevel = level, LogFilter = filter });
            await ConfigureDebugLog();
            return;
        }
        var reply = await SendMaintenanceAsync(new(PanelMaintenanceAction.SetLogging, LogLevel: level, LogFilter: filter));
        RequireResidentResult(reply, PanelOutcome.ConfigurationSaved);
        if (reply.Message != null) await ShowMessage("调试日志", reply.Message);
    }
#endif

}
