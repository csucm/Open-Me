using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif

using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;
public sealed partial class MainWindow
{
    
#if !RESIDENT_PANEL_HOST
private bool updateBusy;
#endif

    
#if !RESIDENT_PANEL_HOST
private NativeRelease? availableUpdate;
#endif

    
#if !RESIDENT_PANEL_HOST
private DownloadedUpdate? installOnExit;
#endif

    
#if !RESIDENT_PANEL_HOST
private string updateMessage = "检查社区版发布；下载校验后自动安装。";
#endif

    
#if !RESIDENT_PANEL_HOST
private Button? updateCheckButton, updateInstallButton;
#endif

    
#if !RESIDENT_PANEL_HOST
private TextBlock? updateHint;
#endif

    
#if !RESIDENT_PANEL_HOST
private CancellationTokenSource? updateCancellation;
#endif

    
#if !RESIDENT_PANEL_HOST
private Task? legacyUpdateWork;
#endif

    
#if !RESIDENT_PANEL_HOST
private string? legacyUpdateCache;
#endif


    
#if !RESIDENT_PANEL_HOST
private FrameworkElement UpdateControls()
    {
        updateHint = Ui.Text(updateMessage,12,muted:true);
        updateCheckButton = Ui.Button("检查更新",async(_,_)=>await CheckNativeUpdate());
        updateInstallButton = Ui.Button("下载并安装",async(_,_)=>await DownloadNativeUpdate());
        var cancel=Ui.Button("取消下载",(_,_)=>updateCancellation?.Cancel());
        var body=Ui.Stack(DetailRow("\uE895","软件版本与分发更新",BuildInfo.UpdateDescription,SettingsControls(updateCheckButton,updateInstallButton,cancel,Ui.Button("发布页",async(_,_)=>await OpenSettings(ReleaseUpdater.ReleasesPage))),1050),updateHint,Ui.Button("打开下载与安装日志",(_,_)=>{string cache=Path.Combine(AppData.DirectoryPath,"updates");Directory.CreateDirectory(cache);OpenLocalFolder(cache);}));
        body.Spacing=4;SyncUpdateControls();var inset=DetailInset(body);inset.Padding=new Thickness(14,8,14,8);return inset;
    }
#endif

    
#if RESIDENT_PANEL_HOST
private void SyncUpdateControls()
    {
        RefreshPaintedState();
    }
#else
private void SyncUpdateControls()
    {
        RefreshPaintedState();
        if(updateHint!=null)updateHint.Text=updateMessage;
        if(updateCheckButton!=null)updateCheckButton.IsEnabled=!updateBusy&&!exitRequested;
        if(updateInstallButton!=null)updateInstallButton.IsEnabled=availableUpdate!=null&&!updateBusy&&!exitRequested;
    }
#endif

    private Task CheckNativeUpdate() => CheckForUpdatesAsync(automatic: false);
    
#if RESIDENT_PANEL_HOST
private Task DownloadNativeUpdate()
    {
        return RunResidentUpdateActionAsync(PanelApplicationAction.DownloadUpdate);
    }
#else
private Task DownloadNativeUpdate()
    {
        if (residentClient != null) return RunResidentUpdateActionAsync(PanelApplicationAction.DownloadUpdate);
        if (legacyUpdateWork is { IsCompleted: false }) return legacyUpdateWork;
        return legacyUpdateWork = DownloadLegacyUpdateAsync();
    }
#endif

    
#if !RESIDENT_PANEL_HOST
private async Task DownloadLegacyUpdateAsync()
    {
        if (residentClient != null) { await RunResidentUpdateActionAsync(PanelApplicationAction.DownloadUpdate); return; }
        if(updateBusy||availableUpdate==null)return;
        if(!File.Exists(Path.Combine(AppContext.BaseDirectory,"unins000.exe"))){await ShowMessage("源码预览","自动安装更新仅适用于已安装的社区版。请使用发布页安装器。");return;}
        updateBusy=true;updateCancellation=new CancellationTokenSource();SyncUpdateControls();
        try
        {
            using var http=new HttpClient{Timeout=TimeSpan.FromMinutes(20)};
            var progress=new Progress<double>(value=>{updateMessage=$"正在下载 {availableUpdate.Version.ToString(3)}：{value:P0}";SyncUpdateControls();});
            var status=new Progress<string>(message=>{updateMessage=message;SyncUpdateControls();});
            legacyUpdateCache=Path.Combine(AppData.DirectoryPath,"updates");
            var download=await new ReleaseUpdater(http).DownloadAsync(availableUpdate,legacyUpdateCache,progress,updateCancellation.Token,status);
            updateCancellation.Token.ThrowIfCancellationRequested();
            DiagnosticLog.Record("update.download.verified",new System.Text.Json.Nodes.JsonObject{["version"]=availableUpdate.Version.ToString(),["sha256"]=availableUpdate.Sha256,["size"]=availableUpdate.Size});
            updateMessage="校验通过，正在退出并启动安装…";installOnExit=download;
        }
        catch(OperationCanceledException){if(legacyUpdateCache!=null)ReleaseUpdater.CleanDownloadCache(legacyUpdateCache);updateMessage="下载已取消。";}
        catch(Exception error){updateMessage="更新失败："+error.Message;DiagnosticLog.Failure("update.download.failed",error);}
        finally{updateCancellation.Dispose();updateCancellation=null;updateBusy=false;SyncUpdateControls();}
        if(installOnExit!=null)
        {
            await ExitFromTray();
            if(!closed){installOnExit=null;updateMessage="程序未完成退出，自动安装已取消；可以重试。";SyncUpdateControls();}
        }
    }
#endif

    
#if !RESIDENT_PANEL_HOST
private void StartPendingUpdate()
    {
        if(installOnExit==null)return;
        ReleaseUpdater.StartInstallerAfterExit(installOnExit,AppContext.BaseDirectory);
        DiagnosticLog.Record("update.install.queued",new System.Text.Json.Nodes.JsonObject{["version"]=installOnExit.Release.Version.ToString()});
        installOnExit=null;
    }
#endif

    
#if !RESIDENT_PANEL_HOST
private async Task StopLegacyUpdateAsync()
    {
        if (residentClient != null) return;
        if (installOnExit != null) return;
        if (updateCancellation is { } active)
        {
            active.Cancel();
            // The download task may itself be awaiting exit; wait only for its transport to settle.
            while (ReferenceEquals(updateCancellation, active)) await Task.Delay(25);
        }
        if (installOnExit == null && legacyUpdateCache != null) ReleaseUpdater.CleanDownloadCache(legacyUpdateCache);
    }
#endif

}
