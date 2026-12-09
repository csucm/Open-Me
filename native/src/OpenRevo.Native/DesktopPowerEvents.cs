
#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif

namespace OpenRevo.Native;
public sealed partial class MainWindow
{
    
#if !RESIDENT_PANEL_HOST
private DesktopPowerNotification? desktopPowerNotification;
#endif

    
#if !RESIDENT_PANEL_HOST
private bool sleepOfficeBusy=>hardwareRuntime.PerformanceInput.SleepOfficeBusy;
#endif

    
#if !RESIDENT_PANEL_HOST
private void AttachDesktopPowerEvents()
    {
        desktopPowerNotification=new(captionWindow);
        if(!desktopPowerNotification.LidRegistered)actions.Add("合盖通知未注册；睡眠通知仍可用。");
    }
#endif

    
#if RESIDENT_PANEL_HOST
private void DetachDesktopPowerEvents()
    {
        zoneDebounce?.Cancel();
        colorDebounce?.Cancel();
    }
#else
private void DetachDesktopPowerEvents(){desktopPowerNotification?.Dispose();desktopPowerNotification=null;zoneDebounce?.Cancel();colorDebounce?.Cancel();}
#endif

    
#if !RESIDENT_PANEL_HOST
private void HandleDesktopPowerMessage(uint message,nuint wParam,nint lParam)
    {
        if(closed||exitRequested||uiReviewMode||settingsDataBusy||settingsPowerBusy)return;
        if(DesktopPowerNotification.ReadSuspension(message,wParam,lParam) is bool sleeping)
            _=ApplyAutomaticOffice(sleeping);
    }
#endif

    
#if !RESIDENT_PANEL_HOST
private async Task ApplyAutomaticOffice(bool sleeping)
    {
        try
        {
            var result=await hardwareRuntime.PerformanceInput.ObserveSuspensionAsync(sleeping);
            if(!closed&&(result.Error??result.FollowUpError) is { } error)actions.Add("睡眠自动办公："+error.Message);
            if(!closed&&result.Outcome!=PerformanceOutcome.Skipped)UpdateControlValues();
        }
        catch(Exception error){DiagnosticLog.Failure("power.sleep-office.failed",error);}
    }
#endif

}
