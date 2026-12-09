
#if !RESIDENT_PANEL_HOST
using OpenRevo.Core.Hal;
#endif

using Microsoft.UI.Xaml.Controls;
namespace OpenRevo.Native;
public sealed partial class MainWindow
{
    private OverviewPowerTargets? overviewPowerTargets;
    
#if !RESIDENT_PANEL_HOST
private Task<OverviewPowerTargets>? overviewPowerRead;
#endif

    
#if !RESIDENT_PANEL_HOST
private DateTimeOffset lastOverviewPowerRead;
#endif

    
#if !RESIDENT_PANEL_HOST
private int overviewPowerGeneration,overviewPowerReadGeneration;
#endif

    private string overviewPowerError="正在读取本机EC与GPU功耗边界。";
    private string? overviewPowerTooltip;
    
#if !RESIDENT_PANEL_HOST
private void InvalidateOverviewPowerTargets()
    {overviewPowerGeneration++;overviewPowerTargets=null;lastOverviewPowerRead=DateTimeOffset.MinValue;}
#endif

    
#if !RESIDENT_PANEL_HOST
private async Task ReadOverviewPowerTargets()
    {
        if(overviewPowerRead!=null)return;
        lastOverviewPowerRead=DateTimeOffset.Now;overviewPowerReadGeneration=overviewPowerGeneration;
        overviewPowerRead=Task.Run(hardware.ProbeOverviewPowerTargets);
        try
        {
            var result=await overviewPowerRead;
            if(overviewPowerReadGeneration==overviewPowerGeneration){overviewPowerTargets=result;overviewPowerError=result.Detail;}
        }
        catch(Exception error){overviewPowerTargets=null;overviewPowerError="原厂目标读取未完成："+error.Message;}
        finally{overviewPowerRead=null;if(!closed)UpdateOverviewPowerTarget();}
    }
#endif

    
#if !RESIDENT_PANEL_HOST
private void SampleOverviewPowerTargets()
    {
        if(!mini&&currentPage=="overview"&&IsVisibleNow()&&!hardwareBusy&&!gpuChanging&&!tuningApplying&&overviewPowerRead==null&&
            DateTimeOffset.Now-lastOverviewPowerRead>TimeSpan.FromSeconds(6))_ = ReadOverviewPowerTargets();
    }
#endif

    private void UpdateOverviewPowerTarget()
    {
        var state=overviewPowerTargets;
        bool fresh=state!=null&&projection.PowerAge(new(state.At.UtcTicks,DateTimeOffset.Now.UtcTicks)).Fresh;
        Put("overviewPowerTarget",fresh?state!.Text:"原厂目标 PL1: — W | TGP: — W");
        if(overviewPowerTooltip==overviewPowerError||!live.TryGetValue("overviewPowerTarget",out var text))return;
        ToolTipService.SetToolTip(text,overviewPowerError);
        overviewPowerTooltip=overviewPowerError;
    }
}
