namespace OpenRevo.ResidentProtocol;

// UI presentation only. The generated contract validates domains; Core owns
// execution, persistence and snapshots. No result is inferred from Outcome.
public static class PanelResultPresentation
{
    public static bool RequiresFacts(PanelOperation operation, PanelDesktopRequest? desktop = null) =>
        operation is PanelOperation.SetBatteryLimit or PanelOperation.ReadGpu or PanelOperation.SelectGpu ||
        operation == PanelOperation.Desktop && desktop is PanelSetMonochrome;

    public static bool Failed(PanelOperation operation, PanelFrame reply)
    {
        if (reply.ResultFacts is not { Valid: true } facts) return true;
        return facts.Settlement != PanelRequestSettlement.Completed || facts.Error != null ||
            facts.Device is PanelDeviceExecution.NotRun or PanelDeviceExecution.Rejected or PanelDeviceExecution.Unknown ||
            (operation is PanelOperation.ReadGpu or PanelOperation.SelectGpu &&
                facts.Persistence.State is PanelPersistenceState.Failed or PanelPersistenceState.Unknown);
    }

    public static bool BatterySaveFailed(PanelFrame reply) => reply.ResultFacts is
    {
        Settlement: PanelRequestSettlement.Completed, Error: null, Device: PanelDeviceExecution.ReadbackConfirmed,
        Persistence: { State: PanelPersistenceState.Failed, Target: PanelPersistenceTarget.BatteryTargetFile }
    };

    public static string Details(PanelFrame reply, string fallback)
    {
        if (reply.ResultFacts is not { } facts) return reply.Message ?? fallback;
        if (facts.Error is { } error)
            return facts.Warning is { } warning ? error + "\n提示：" + warning : error;
        return facts.Warning ?? fallback;
    }

    public static string WithWarning(PanelFrame reply, string text) =>
        reply.ResultFacts?.Warning is { } warning ? text + "\n提示：" + warning : text;

    public static string Status(PanelOperation operation, PanelFrame reply)
    {
        var facts = reply.ResultFacts;
        string text;
        if (facts == null) return "实际结果未知 · " + Details(reply, "后台结果缺少执行事实。");
        if (Failed(operation, reply))
            text = operation is PanelOperation.ReadGpu or PanelOperation.SelectGpu ? "显卡设置未完成" :
                facts.Settlement switch
                {
                    PanelRequestSettlement.DeniedBusy => "后台忙",
                    PanelRequestSettlement.DeniedClosing or PanelRequestSettlement.DeniedCancelled or
                        PanelRequestSettlement.DeniedStaleLease or PanelRequestSettlement.DeniedNotReady => "操作未受理",
                    _ => facts.Device == PanelDeviceExecution.Rejected ? "操作未受理" : "实际结果未知"
                };
        else if (operation == PanelOperation.SetBatteryLimit && BatterySaveFailed(reply))
            text = "硬件操作已确认，保存存在提示";
        else
            text = facts.Device switch
            {
                PanelDeviceExecution.ReadbackConfirmed => "已回读确认",
                PanelDeviceExecution.CommandSent => "命令已发送 · 尚未回读确认",
                PanelDeviceExecution.Skipped => "已完成",
                _ => "实际结果未知"
            };
        string detail = Details(reply, "");
        return detail.Length == 0 ? text : text + " · " + detail;
    }
}
