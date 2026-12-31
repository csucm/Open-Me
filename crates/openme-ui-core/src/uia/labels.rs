use super::*;
use crate::controls::SWATCHES;
use openme_model::power::PolicyKey;

fn tune(t: TuneAction) -> &'static str {
    use TuneAction::*;
    match t {
        Presets => "调校方案",
        More => "更多方案操作",
        Select(_) => "选择方案",
        New => "新建方案",
        RenamePreset => "重命名方案",
        RestoreDefaults => "恢复默认预设",
        Restore => "恢复内置",
        Delete => "删除方案",
        Import => "导入方案",
        Export => "导出方案",
        Tab(false) => "功耗与频率",
        Tab(true) => "风扇曲线与响应",
        EditLimits(_) => "调整上限",
        DefaultLimit => "恢复默认上限",
        AcceptLimits => "确认上限",
        CancelLimits => "取消调整",
        SaveLocal => "保存到本地",
        Revert => "还原草稿",
        Read => "重新读取",
        Reacquire => "重新读取并接管",
        Confirm => "确认",
        Cancel => "取消",
    }
}
fn policy(k: PolicyKey) -> &'static str {
    use PolicyKey::*;
    match k {
        Usb => "关机 USB 供电",
        Recovery => "来电自动开机",
        Link => "高性能电源模式",
        Office => "睡眠时进入办公模式",
        Master => "背包防烫模式",
        DisconnectNet => "待机断开网络连接",
        BlockAway => "阻止离开模式",
        IgnoreSysreq => "忽略阻止待机请求",
        DisableWakeTimers => "禁用 RTC 唤醒",
        DeepSleep => "ACPI 深度睡眠",
        Hibernate30m => "30 分钟转休眠",
    }
}
const TUNE: [&str; 9] = [
    "持续功耗 PL1 瓦",
    "短时功耗 PL2 瓦",
    "瞬时功耗 PL4 瓦",
    "温度墙 摄氏度",
    "基础功耗 瓦",
    "动态增强上限 瓦",
    "核心频率偏移 MHz",
    "显存频率偏移 MHz",
    "每级响应时间 毫秒",
];
const COLOR: [&str; 7] = [
    "色温 K",
    "饱和度",
    "对比度",
    "Gamma",
    "红色增益",
    "绿色增益",
    "蓝色增益",
];

pub(super) fn name(a: Action, s: &State, full: bool) -> String {
    use crate::view::Knob as K;
    use Action::*;
    match a {
        Slider if s.candidate && (0..10).contains(&s.value) => {
            return format!("屏幕亮度当前 {}%，可调范围 10% 至 100%", s.value)
        }
        Slider => "屏幕亮度 百分比",
        Light => "键盘背光等级",
        Toggle(5) if full && s.page == Page::OsdSettings => "OSD 屏幕悬浮提示",
        Toggle(3) if s.declarative => "相机，Windows 设备启停",
        Toggle(3) if s.candidate => "相机，硬件断电控制",
        Toggle(i) => KEYS[i],
        Rename => {
            return format!(
                "重命名 {}",
                s.details
                    .book
                    .selected()
                    .map_or("新建方案", |p| p.name.as_str())
            )
        }
        Gear => "自定义调校",
        Switch if full => "切换到迷你窗口",
        Switch => "切换到完整窗口",
        Close => "关闭",
        Minimize => "最小化",
        Maximize if s.maximized => "还原窗口",
        Maximize => "最大化",
        Theme => "深色主题",
        Mode(3)
            if (!full || s.page == Page::Overview) && s.custom_selected() && !s.mode_pending =>
        {
            return format!("自定义，已选方案 {}", s.performance_name())
        }
        ResolveCustom(go) => s.prompt_label(go),
        Mode(i) => MODES[i],
        TurboMenu => {
            if s.menu.as_ref().is_some_and(|m| m.owner == TurboMenu) {
                "狂暴子模式，已展开"
            } else if s.mode != 2 {
                "狂暴子模式，已折叠，选择后将切入狂暴"
            } else {
                "狂暴子模式，已折叠"
            }
        }
        Gpu(i) => GPU[i],
        LowRefresh => "电池供电时降低刷新率",
        FinishRate(keep) => {
            let (old, new, _) = s.trial.unwrap_or_default();
            return if keep {
                format!("保留 {new} Hz 刷新率")
            } else {
                format!("恢复 {old} Hz 刷新率")
            };
        }
        Limit(i) => return format!("充电上限 {}%", [60, 80, 100][i]),
        Preset(v) => return format!("亮度 {v}%"),
        Pane => "展开或收起导航",
        Nav(i) => Page::MAIN[i].header().1,
        Rgb(i) => ["灯光效果", "灯光颜色", "灯光与设备"][i],
        Mini(crate::view::MiniAction::Begin) => "编辑布局",
        Mini(a) => {
            return s
                .details
                .mini_edit
                .as_ref()
                .map_or_else(String::new, |d| a.label(d))
        }
        Tiles if s.draft.is_some() => "保存磁贴布局",
        Tiles => "编辑磁贴",
        Cancel => "取消编辑",
        Move(id) => return format!("移动{}，方向键排序", tile_title(id, s.integrated)),
        RemoveTile(id) => return format!("移除{}", tile_title(id, s.integrated)),
        AddTile => "添加磁贴",
        UndoTiles => "撤销排序",
        ResetTiles => "重置磁贴",
        Plan => "电源与电池",
        ChangeRate => return format!("刷新率 {}", s.rate_text()),
        ChangeLimit => return s.charge_status.text(&s.readings),
        Go(p) => p.header().1,
        IgpuOpen => "解锁纯核显，查看风险",
        IgpuCancel => "取消解锁",
        IgpuConfirm => "确认承担开机黑屏风险并解锁纯核显",
        IgpuRelock => "恢复锁定，不切换显卡模式",
        Panel(op) => {
            return match op {
                openme_model::service::PanelAction::Cooling(on) => {
                    format!("{}强冷", if on { "开启" } else { "关闭" })
                }
                openme_model::service::PanelAction::FnLock(on) => {
                    format!("{} Fn 锁", if on { "开启" } else { "关闭" })
                }
                openme_model::service::PanelAction::Level(n) => format!("背光亮度 {n} 档"),
                openme_model::service::PanelAction::LightOff => "关闭背光".into(),
                openme_model::service::PanelAction::Cycle => "循环灯效".into(),
                openme_model::service::PanelAction::Fixed(rgb) => format!("固定颜色 #{rgb:06X}"),
                openme_model::service::PanelAction::ReadMux => "重新读取双模显卡".into(),
                openme_model::service::PanelAction::SetMux(on) => if on {
                    "设置独显直连"
                } else {
                    "设置混合输出"
                }
                .into(),
            }
        }
        ReadGpu => "读取显卡状态",
        Filter if s.candidate => {
            use openme_model::ColorStage::*;
            let state = |c| match c {
                _ if s.details.color_unconfirmed => "未确认",
                Off => "已关闭",
                Confirmed => "已确认",
                Unavailable => "仅单屏 SDR 可用",
                Unconfirmed | Simulated => "未确认",
            };
            return format!(
                "全局滤镜，矩阵{}，Gamma{}",
                state(s.details.color_status.matrix),
                state(s.details.color_status.gamma)
            );
        }
        Filter => "全局滤镜",
        Icc => "导入 ICC",
        IccPreset => "选择物理内屏 ICC，切换时关闭全局滤镜",
        ReadIcc => "重试读取内屏 ICC",
        RestoreIcc => "还原内屏原默认 ICC",
        Acm => "自动管理应用的颜色",
        ResetColor => "恢复当前预设",
        ColorPreset => return format!("调色预设 {}", s.details.prefs.color.selected.name()),
        ColorStep(i, d) => return format!("{}{}", if d > 0 { "增加" } else { "减少" }, COLOR[i]),
        ColorImport => "导入调色",
        ColorExport => "导出调色",
        Power(PolicyKey::Master) if s.candidate => {
            "智能睡眠守护总开关，仅作用于支持项，关闭写默认关闭值，不恢复自定义值"
        }
        Power(k)
            if s.details
                .power
                .policy(k)
                .is_some_and(|p| p.supported && p.enabled.is_none()) =>
        {
            return format!("{}，接电与电池设置不一致，统一开启", policy(k))
        }
        Power(k) => policy(k),
        PowerPlans => return format!("电源方案 {}", s.details.power.active_name()),
        Plugin(op) => return op.label(&s.details),
        Service(op) => return op.label(s),
        RefreshPlans => "刷新电源方案",
        RepairPlans => "修复或重置 Windows 电源计划",
        LightingExample if s.candidate => "暂不支持灯效写入",
        LightingExample => return format!("切换隔离灯光样例，当前{}", s.lighting.name()),
        ZoneTab(None) => return format!("键盘背光，{}", s.lighting.name()),
        ZoneTab(Some(id)) => {
            use openme_model::ZoneSupport::*;
            let status = match s.lighting.zone(id) {
                Unknown => "能力未知".to_owned(),
                Absent => "未提供".to_owned(),
                Supported(z) if z.level == 0 => "已关闭".to_owned(),
                Supported(z) => format!("{} / {} 档", z.level, z.maximum),
            };
            return format!("{}，{status}", id.name());
        }
        ZoneLevel(id) => return format!("{}亮度等级", id.name()),
        ZonePower(id) => return format!("{}开关", id.name()),
        Zone(id, op) => {
            return format!(
                "{}，{}",
                id.name(),
                match op {
                    openme_model::ZoneEdit::Effect(true) => "彩虹循环",
                    openme_model::ZoneEdit::Effect(false) => "单色常亮",
                    openme_model::ZoneEdit::Preset(i) => SWATCHES[i as usize].0,
                    _ => "灯光设置",
                }
            )
        }
        CustomColor if s.details.zone.is_some() => {
            return format!("{}自定义颜色", s.details.zone.unwrap().name())
        }
        Lamp => "键盘背光",
        Effect(0) => "静态灯光",
        Effect(_) => "彩虹灯光",
        Swatch(i) => SWATCHES[i].0,
        CustomColor => "自定义颜色",
        Pick(p) => match p {
            PickerPart::Field => "饱和度和明度，使用方向键调整",
            PickerPart::Hue => "色相",
            PickerPart::Red => "红色",
            PickerPart::Green => "绿色",
            PickerPart::Blue => "蓝色",
        },
        Knob(K::Color(i)) => COLOR[i],
        Knob(K::Tune(i)) => TUNE[i],
        Knob(K::Ceiling(i)) | Tuning(TuneAction::EditLimits(i)) => {
            return format!("{}上限", TUNE[i])
        }
        Fan(f, i) => {
            return format!(
                "{} {} 摄氏度 转速百分比",
                s.fan_label(f),
                openme_model::TEMPS[i]
            )
        }
        Field(f) => return format!("输入{}", name(f.control(), s, full)),
        TuneOption(k) => match k {
            OptionKey::Temp => "自定义温度墙",
            OptionKey::Turbo => "超级性能",
            OptionKey::Boost => "动态增强",
            OptionKey::Fans => "自定义风扇曲线",
            OptionKey::Smooth => "平滑调速",
        },
        Tuning(t) => tune(t),
        Apply => "应用",
    }
    .into()
}

#[test]
fn camera_names_identify_the_control_in_both_layouts() {
    let mut s = State::default();
    s.candidate = true;
    for full in [true, false] {
        s.declarative = false;
        assert!(name(Action::Toggle(3), &s, full).contains("硬件断电"));
        s.declarative = true;
        assert!(name(Action::Toggle(3), &s, full).contains("Windows"));
    }
}
