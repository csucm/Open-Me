using OpenRevo.Core;
namespace OpenRevo.Native;
public sealed partial class MainWindow
{
    
#if !RESIDENT_PANEL_HOST
private Task<TrayTelemetrySample?>? trayHoverRead;
#endif

    
#if !RESIDENT_PANEL_HOST
private string trayTip = new TrayTelemetrySample(DateTimeOffset.MinValue,null,null,null,null,false).ToTooltip();
#endif

    
#if !RESIDENT_PANEL_HOST
private async Task RefreshTrayTelemetry()
    {
        if(uiReviewMode || closed || exitRequested || gpuChanging || RuntimeBusy || !trayAvailable) return;
        var inputs=new TrayTelemetryInputs(identity,ec,ecTask,lastEc,latest,
            temperatureTask==null?temperature:null,lastTemperature);
        var sample=await (trayHoverRead=hardwareRuntime.Telemetry.ReadTrayAsync(ecEnabled,inputs));
        if(sample==null||closed||exitRequested||!trayAvailable)return;
        trayTip=sample.ToTooltip();var record=TrayRecord();record.Flags=0x84;ShellNotify(1,ref record);
    }
#endif

}


