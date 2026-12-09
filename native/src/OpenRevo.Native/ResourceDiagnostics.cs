
#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif

namespace OpenRevo.Native;
public sealed partial class MainWindow
{
    
#if !RESIDENT_PANEL_HOST
private long lastResourceSample;
#endif

    private int renderCount;
    
#if !RESIDENT_PANEL_HOST
private void SampleResources()
    {
        long now=System.Diagnostics.Stopwatch.GetTimestamp();
        if(lastResourceSample!=0&&System.Diagnostics.Stopwatch.GetElapsedTime(lastResourceSample,now)<TimeSpan.FromSeconds(30))return;
        lastResourceSample=now;
        try{DiagnosticLog.Record("process.resources",new System.Text.Json.Nodes.JsonObject
        {
            ["resources"]=System.Text.Json.JsonSerializer.SerializeToNode(ProcessResources.Read(),PanelDiagnosticJsonContext.Default.ProcessResources),
            ["mini"]=mini,["currentPage"]=currentPage,["renderCount"]=renderCount,["visible"]=IsVisibleNow(),
            ["lowRefreshOnBattery"]=lowRefreshOnBattery,["state"]=ExitDiagnosticState()
        });}
        catch(Exception error){DiagnosticLog.Failure("process.resources.failed",error,throttle:true);}
    }
#endif

}
