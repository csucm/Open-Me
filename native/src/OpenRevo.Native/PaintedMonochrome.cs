using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif


#if !RESIDENT_PANEL_HOST
using OpenRevo.Core.Hal;
#endif

using OpenRevo.ResidentProtocol;
namespace OpenRevo.Native;
public sealed partial class MainWindow
{
    private int[] monochromeLevels=[0];
    
#if !RESIDENT_PANEL_HOST
private int? monochromeRequested;
#endif

    
#if !RESIDENT_PANEL_HOST
private int? monochromeReadback;
#endif

    
#if !RESIDENT_PANEL_HOST
private DateTimeOffset monochromeReadAt;
#endif

#if RESIDENT_PANEL_HOST
    private bool monochromeBusy = false;
#else
    private bool monochromeBusy;
#endif
    private string monochromeNotice="当前档位未知 · 未回读确认";
    
#if RESIDENT_PANEL_HOST
private int? CurrentMonochromeLevel => ResolveResidentMonochromeLevel(residentSnapshot, DateTimeOffset.UtcNow);
#else
private int? CurrentMonochromeLevel => residentClient != null
        ? ResolveResidentMonochromeLevel(residentSnapshot, DateTimeOffset.UtcNow)
        : DateTimeOffset.Now-monochromeReadAt<TimeSpan.FromSeconds(8) ? monochromeReadback : null;
#endif

    private int? EditingMonochromeLevel => residentKeyboardEdits.ShownRequest is PanelSetMonochrome edit ? edit.Level : null;
    private int? DisplayedMonochromeLevel => EditingMonochromeLevel ?? CurrentMonochromeLevel;
    
#if RESIDENT_PANEL_HOST
private string MonochromeStatus => EditingMonochromeLevel is int editing ? $"正在提交{(editing == 0 ? "关闭" : editing + "档")} · 尚未回读确认" : CurrentMonochromeLevel is int level ? level == 0 ? "当前背光已关闭" : $"当前背光 {level} 档" : !PanelHardwareActive ? "请在设置中接管硬件后调节白色背光" : (monochromeLevels.Length <= 1) ? "驱动未提供可调档位" : monochromeNotice;
#else
private string MonochromeStatus=>EditingMonochromeLevel is int editing ? $"正在提交{(editing==0?"关闭":editing+"档")} · 尚未回读确认" : CurrentMonochromeLevel is int level
        ? level==0?"当前背光已关闭":$"当前背光 {level} 档"
        : !PanelHardwareActive?"请在设置中接管硬件后调节白色背光"
        : ((residentClient==null&&!CoreMachine.Current.MonochromeControl)||monochromeLevels.Length<=1)?"驱动未提供可调档位":monochromeNotice;
#endif

    
#if !RESIDENT_PANEL_HOST
private void UpdateMonochromeReadback(OverviewSwitches switches)
    {
        if(keyboard.Kind!="White")return;
        monochromeReadback=switches.MonochromeLevel is int level&&monochromeLevels.Contains(level)?level:null;
        monochromeReadAt=DateTimeOffset.Now;
        lightingReadFresh=monochromeReadback.HasValue;
        lightingProbeError=lightingReadFresh?null:"白色背光当前档位未能读取。";
    }
#endif

    
#if RESIDENT_PANEL_HOST
private bool MonochromeEnabled => PanelHardwareActive && monochromeLevels.Length > 1 && !ResidentSessionChanging && !PanelActionBusy(PanelOperation.Takeover) && !ResidentKeyboardUndoBusy;
#else
private bool MonochromeEnabled=>residentClient!=null?PanelHardwareActive&&monochromeLevels.Length>1&&!ResidentSessionChanging&&!PanelActionBusy(PanelOperation.Takeover)&&!ResidentKeyboardUndoBusy:keyboard.Kind=="White"&&hardware.CoreDelegated&&CoreMachine.Current.MonochromeControl&&hardware.Active&&monochromeLevels.Length>1&&!hardwareBusy&&!monochromeBusy;
#endif

    
#if RESIDENT_PANEL_HOST
private async Task SendMonochrome(int level)
    {
        if (!MonochromeEnabled || !monochromeLevels.Contains(level))
            return;
        {
            await SetResidentMonochromeAsync(level);
            return;
        }
    }
#else
private async Task SendMonochrome(int level)
    {
        if(uiReviewMode||!MonochromeEnabled||!monochromeLevels.Contains(level))return;
        if(residentClient!=null){await SetResidentMonochromeAsync(level);return;}
        if(!operationQueue.IsAccepting)return;
        monochromeBusy=true;extraGeneration++;monochromeReadback=null;lightingReadFresh=false;RefreshPaintedState();
        if(!await operationQueue.EnterAsync()){monochromeBusy=false;if(!closed)RefreshPaintedState();return;}
        using var trace=DiagnosticLog.Begin("lighting.monochrome.command");
        try
        {
            if(closed)return;
            var result=await Task.Run(()=>hardwareRuntime.Desktop.SetMonochrome(level));
            monochromeRequested=level;monochromeNotice=$"已发送{(level==0?"关闭":level+"档")} · 未回读确认";
            if(result.Readback is { } readback)
            {
                extraSwitches=readback;
                UpdateMonochromeReadback(extraSwitches);
            }
            trace.Complete(new{requestedLevel=level,readback=monochromeReadback,confirmed=monochromeReadback==level,result.ReadError});
        }
        catch(Exception error){monochromeNotice="命令未确认发送 · 实际档位未知";trace.Fail(error);if(!closed)await ShowMessage("白色背光",error.Message);}
        finally{operationQueue.Release();monochromeBusy=false;if(!closed)RefreshPaintedState();}
    }
#endif

    private FrameworkElement PaintMonochrome(bool compact,bool readOnly=false)
    {
        var slider=new PaintSlider("键盘背光亮度，最左侧关闭",0,Math.Max(1,monochromeLevels.Length-1),0,1,readOnly?null:async v=>{int i=(int)v;if(i>=0&&i<monochromeLevels.Length)await SendMonochrome(monochromeLevels[i]);});
        if(!readOnly&&residentClient!=null)
        {
            int renderGeneration=0;
            long gestureLease=0;
            slider.EditStarted+=()=>
            {
                renderGeneration=renderCount;
                gestureLease=residentClient.Presentation.Lease;
            };
            slider.EditCommitted+=v=>
            {
                int index=(int)v;
                if(gestureLease>0&&gestureLease==residentClient.Presentation.Lease&&
                    renderGeneration==renderCount&&MonochromeEnabled&&EditingMonochromeLevel.HasValue&&
                    index>=0&&index<monochromeLevels.Length)
                    _=SetResidentMonochromeAsync(monochromeLevels[index],finalCommit:true);
            };
        }
        paintBindings.Add(()=>
        {
            slider.IsEnabled=MonochromeEnabled;
            if(DisplayedMonochromeLevel is int level)slider.Value=Array.IndexOf(monochromeLevels,level);
            ToolTipService.SetToolTip(slider,MonochromeStatus);
        });
        var levelText=PT(()=>monochromeBusy?"正在更新":DisplayedMonochromeLevel is int level?level==0?"关闭":$"{level} 档":"状态未知",12,muted:true);
        var header=Paint.Between(Paint.Inline(6,Paint.Icon("keyboard",24),Paint.Text("键盘背光",compact?12:16,true)),levelText);
        return Paint.Card(Paint.Stack(compact?4:12,header,slider),compact?7:22,compact?12:16);
    }
}


