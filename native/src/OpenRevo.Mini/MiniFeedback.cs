using OpenRevo.ResidentProtocol;

namespace OpenRevo.Mini;

internal sealed record MiniNotice(string Title,string Message);
internal static class MiniFeedback
{
    internal static bool IsBackground(PanelRequest request)=>request.Operation is PanelOperation.ReadGpu or PanelOperation.ReadDisplay or PanelOperation.ReadSwitches||request.Desktop is PanelReadDesktop;
    internal static MiniNotice? FromResult(PanelRequest request,PanelFrame reply)
    {
        if(IsBackground(request))return null;
        if(PanelResultPresentation.RequiresFacts(request.Operation,request.Desktop))
        {
            bool gpu=request.Operation is PanelOperation.ReadGpu or PanelOperation.SelectGpu;
            if(PanelResultPresentation.Failed(request.Operation,reply))
                return new(gpu?"显卡设置未完成":request.Desktop is PanelSetMonochrome?"背光设置未完成":"后台操作未完成",
                    PanelResultPresentation.Details(reply,"请刷新设备状态后重试。"));
            var facts=reply.ResultFacts!;
            if(request.Operation==PanelOperation.SelectGpu)
            {
                string mode=request.Value switch{1=>"核显模式",2=>"混合输出",3=>"独显直连",_=>"待读取"};
                return facts.Device switch
                {
                    PanelDeviceExecution.ReadbackConfirmed when reply.Snapshot?.Gpu.RestartPending==true=>new("显卡模式已保存",
                        PanelResultPresentation.WithWarning(reply,$"已选择{mode}，重启后生效。")),
                    PanelDeviceExecution.ReadbackConfirmed=>new("显卡设置已确认",PanelResultPresentation.WithWarning(reply,$"已回读{mode}。")),
                    PanelDeviceExecution.CommandSent=>new("显卡命令已发送",PanelResultPresentation.WithWarning(reply,"设备尚未回读确认。")),
                    _=>facts.Warning is{} gpuWarning?new("显卡操作存在提示",gpuWarning):null
                };
            }
            if(request.Operation==PanelOperation.SetBatteryLimit&&PanelResultPresentation.BatterySaveFailed(reply))
                return new("硬件操作已确认，保存存在提示",PanelResultPresentation.Details(reply,"硬件已回读确认，但目标值未保存。"));
            return facts.Warning is{} warning?new("后台操作存在提示",warning):null;
        }
        if(request.Operation==PanelOperation.SetBrightness&&reply.Outcome!=PanelOutcome.ReadbackConfirmed)
            return new("亮度未确认",reply.Message??"后台未确认此操作。");
        if(request.Operation==PanelOperation.BeginRefresh&&reply.Trial==null)
            return new("刷新率试切未完成",reply.Message??"后台未确认试切。");
        if(request.Operation==PanelOperation.SelectMode&&request.Value==4&&reply is{Outcome:PanelOutcome.Rejected,Tuning.Declared.Saved:null})return null;
        if(reply.Outcome is PanelOutcome.Rejected or PanelOutcome.Busy or PanelOutcome.Unknown or PanelOutcome.ConfigurationSaveFailed)
            return new(request.Operation==PanelOperation.SelectMode&&request.Value==4?"自定义模式未应用":"后台操作未完成",reply.Message??"请刷新设备状态后重试。");
        PanelOutcome? expected=request.Operation switch
        {
            PanelOperation.Preferences=>PanelOutcome.ConfigurationSaved,
            PanelOperation.SetBrightness or PanelOperation.KeepRefresh or PanelOperation.RestoreRefresh=>PanelOutcome.ReadbackConfirmed,
            PanelOperation.BeginRefresh=>PanelOutcome.TrialStarted,
            PanelOperation.Desktop when request.Desktop is PanelSetLowRefresh=>PanelOutcome.ConfigurationSaved,
            _=>null
        };
        return expected is{} required&&reply.Outcome!=required?new("后台操作未完成",reply.Message??"后台尚未确认此操作。"):null;
    }
}
