// Display-only members retained from the frozen PanelDesktopMessages.cs.
// DTO fields and validation belong exclusively to the transport schema.
#nullable enable
namespace OpenRevo.ResidentProtocol;

public sealed partial record PanelZoneSnapshot
{
    public override string ToString() => SavedCommand.Zone switch { "front" => "前灯带", "hinge" => "转轴灯", _ => "标志灯" };
}

public sealed partial record PanelDesktopChoice
{ public override string ToString() => Name; }

public sealed partial record PanelColorPreset
{
    public override string ToString() => Name;
}

public sealed partial record PanelPowerPolicy
{
    public override string ToString() => Key switch
    {
        "office" => "睡眠前切办公", "link" => "性能档位联动", "master" => "统一睡眠策略",
        "usb" => "关机 USB 供电", "recovery" => "交流电恢复",
        "disconnect_net" => "待机断网", "block_away" => "禁用离开模式",
        "ignore_sysreq" => "忽略系统电源请求", "disable_wake_timers" => "禁用唤醒计时器",
        "deep_sleep" => "深度睡眠", "hibernate_30m" => "拔电 30 分钟后休眠", _ => Key
    };
}

public sealed partial record PanelPowerPlan
{ public override string ToString() => Name; }
