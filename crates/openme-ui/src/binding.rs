mod actions;
mod projection;
#[cfg(test)]
mod tests;

pub use actions::{choice, command, menu, slider, unlock};
use openme_protocol::{Client, Command, Outcome, PowerCommand};
use openme_ui_core::view::State;
pub use projection::project;

fn quiet_save(candidate: bool, cmd: &Command) -> bool {
    matches!(
        cmd,
        Command::Preference(
            openme_protocol::Preference::PresentedMini(_)
                | openme_protocol::Preference::SaveMiniPosition(_)
        )
    ) || (candidate && matches!(cmd, Command::Preference(_)))
}
fn save_notice(candidate: bool, quiet: bool, outcome: Outcome) -> Option<&'static str> {
    match outcome {
        Outcome::ConfigurationSaveFailed => Some("配置保存失败"),
        Outcome::ConfigurationSaved if quiet => None,
        Outcome::ConfigurationSaved if candidate => Some("已保存配置"),
        Outcome::ConfigurationSaved => Some("已保存模拟配置"),
        _ => None,
    }
}

fn reread_policy(candidate: bool, policy: bool, outcome: Outcome) -> bool {
    candidate && policy && matches!(outcome, Outcome::Unknown | Outcome::Rejected)
}

fn policy_failure(s: &mut State, outcome: Outcome, refreshed: bool) {
    s.details.power_unconfirmed = !refreshed;
    s.notice = Some(match (outcome, refreshed) {
        (Outcome::Rejected, true) => "策略未执行，已刷新当前状态",
        (_, true) => "策略可能部分生效，已刷新当前状态",
        (Outcome::Rejected, false) => "策略未执行，状态未确认，请稍后手动刷新",
        (_, false) => "可能部分生效，状态未确认，请稍后手动刷新",
    });
}

pub(super) const LEVEL_UNKNOWN: &str = "亮度写入未确认，请检查屏幕状态";

fn apply_notice(
    notice: &mut Option<&'static str>,
    message: Option<&'static str>,
    confirmed_level: bool,
) {
    if message.is_some() || (confirmed_level && *notice == Some(LEVEL_UNKNOWN)) {
        *notice = message;
    }
}

pub async fn submit(host: &mut Client<crate::link::Link>, s: &mut State, cmd: Command) -> bool {
    #[cfg(feature = "candidate")]
    if cmd.balance_before_igpu(host.session.snapshot()) {
        let mut outcome = None;
        if !submit_with_outcome(host, s, Command::Mode(1), &mut outcome).await
            || outcome != Some(Outcome::ReadbackConfirmed)
            || host.session.snapshot().mode != 1
            || !cmd.candidate_for(host.session.snapshot())
        {
            s.notice = Some("均衡档或显卡状态未确认，未切换核显");
            return false;
        }
    }
    submit_with_outcome(host, s, cmd, &mut None).await
}

// These preflight refusals consumed the one-use write grant, but the
// editor still has its last observation. Apply always requests a new read.
fn clock_refusal(s: &mut State, outcome: Outcome, reason: Option<&str>) -> bool {
    if outcome != Outcome::Rejected {
        return false;
    }
    let notice = match reason {
        Some("频偏恢复未确认") => "未能确认显卡频率已恢复，本次未应用。请检查显卡设置后重试",
        Some("频偏能力或双路读数未确认") => {
            "无法确认显卡频率，本次未应用。请重新读取后重试"
        }
        _ => return false,
    };
    s.notice = Some(notice);
    s.tuning_confirmed = false;
    s.custom_targets = Default::default();
    true
}

fn tuning_refusal(reason: Option<&str>) -> &'static str {
    use openme_protocol::diagnostics::TuningRejection as R;
    match R::classify(reason.unwrap_or_default()) {
        R::VariantChanged => "狂暴子模式已变化，本方案未应用，请重新读取",
        R::GpuOwnership => "显卡功耗与上次应用记录不一致，本方案未应用，请重新接管",
        R::Clocks => "显卡频偏条件未确认，本方案未应用",
        R::Profile => "方案已变化，本方案未应用，请保存后重新读取",
        R::Limits => "CPU 功耗原值无效，本方案未应用",
        R::Mode => "自定义槽或原厂狂暴档未确认，本方案未应用",
        R::Drift => "写入前设备读数已变化，本方案未应用，请重新读取",
        R::GpuRoute => "显卡运行模式未确认，本方案未应用。请在显卡模式下刷新状态",
        R::GpuPower => "显卡功耗范围或设备已变化，本方案未应用，请重新读取",
        R::DeviceOrSupply => "设备或供电已变化，本方案未应用，请重新读取",
        R::FanRecovery => "风扇恢复依据未确认，本方案未应用，请重新读取并接管",
        R::FanControl => "独立风扇控制未确认，本方案未应用",
        R::Baseline => "调校基线已失效，本方案未应用，请重新读取",
        R::Thermal => "温控原值或恢复依据未确认，本方案未应用",
        R::Other => "调校条件已变化，本方案未应用，请重新读取",
    }
}

fn protection_notice(facts: &openme_protocol::CpuFansFacts) -> Option<&'static str> {
    match (facts.recovery, facts.prior_clocks_restored) {
        (1, Some(true)) => Some("本方案未应用，频偏已恢复，强冷保护已确认"),
        (2, Some(true)) => Some("本方案未应用，频偏已恢复，强冷未确认，请立即检查散热"),
        (1, _) => Some("风扇恢复条件未满足，本方案未应用，强冷保护已确认"),
        (2, _) => Some("本方案未应用，强冷未确认，请立即检查散热"),
        (_, Some(true)) => Some("本方案未应用，原有频偏已恢复，请重新读取"),
        (_, Some(false)) => Some("本方案未应用，频偏恢复未确认，请检查显卡设置"),
        _ => None,
    }
}

fn project_tuning_result(
    s: &mut State,
    confirmed: bool,
    facts: Option<&openme_protocol::CpuFansFacts>,
) {
    s.tuning_confirmed = confirmed && !facts.is_some_and(|t| t.clocks.incomplete());
    s.details.tune_unknown = !confirmed;
    s.fan_curve_skipped =
        confirmed && facts.is_some_and(|t| t.fans == 0) && s.details.tuning_draft.custom_fans;
    if s.candidate && !confirmed {
        s.custom_targets = Default::default();
    }
}

pub(super) async fn submit_with_outcome(
    host: &mut Client<crate::link::Link>,
    s: &mut State,
    cmd: Command,
    outcome: &mut Option<Outcome>,
) -> bool {
    *outcome = None;
    #[cfg(feature = "candidate")]
    if !cmd.candidate_for(host.session.snapshot()) {
        s.notice = Some("当前设备暂不支持此操作");
        return false;
    }
    #[cfg(feature = "candidate")]
    let control = matches!(cmd, Command::Hardware { .. });
    let tuning = matches!(cmd, Command::ApplyCpuFans { .. });
    let reading = matches!(cmd, Command::ReadTuning | Command::ReadTuningAuto);
    if tuning || reading {
        s.tuning_confirmed = false;
        s.fan_curve_skipped = false;
    }
    if reading {
        s.details.baseline = None;
        s.details.tune_unknown = true;
    }
    #[cfg(feature = "candidate")]
    let panel = if let Command::Panel { action, .. } = &cmd {
        Some(*action)
    } else {
        None
    };
    let declared_mode = s.declarative && matches!(cmd, Command::Mode(_));
    let ptp = s.declarative && matches!(cmd, Command::Toggle(0));
    let level = matches!(cmd, Command::Brightness(_));
    let icc = cmd.icc();
    let writing = cmd.icc_write();
    let restoring = matches!(cmd, Command::RestoreIcc);
    let acm = matches!(cmd, Command::SetAcm(_));
    let quiet = quiet_save(s.candidate, &cmd);
    let withdrawal = matches!(cmd,Command::Plugin(edit) if edit.withdraws());
    let color = cmd.display_edit();
    let power = matches!(cmd, Command::Power(_));
    let policy = matches!(cmd, Command::Power(PowerCommand::SetPowerPolicy { .. }));
    if policy && s.details.power_unconfirmed {
        s.notice = Some("状态未确认，请先刷新电源方案");
        return false;
    }
    let refresh = matches!(cmd, Command::Power(PowerCommand::ReadPower));
    let accepted = match crate::link::send(host, cmd).await {
        Ok(receipt) => {
            *outcome = Some(receipt.outcome);
            project(s, host.session.snapshot());
            #[cfg(feature = "candidate")]
            if let Some(action) = panel {
                s.notice = Some(match receipt.outcome {
                    Outcome::CommandSent => "命令已发送，设备不提供状态回读",
                    Outcome::Unknown if action == openme_protocol::PanelAction::ReadMux => {
                        "未读到显卡设置，请稍后重新读取"
                    }
                    Outcome::ReadbackConfirmed if s.panel_mux.running_discrete.is_none() => {
                        "已读取显卡设置，当前内屏输出未确认"
                    }
                    Outcome::ReadbackConfirmed
                        if s.panel_mux.running_discrete != s.panel_mux.selected_discrete =>
                    {
                        "显卡设置已确认，重启后生效"
                    }
                    Outcome::ReadbackConfirmed => "显卡设置已确认",
                    Outcome::Busy => "设备正忙，请稍后再试",
                    Outcome::Unknown => "设备操作未确认，本次会话已停用该项写入",
                    _ => "设备状态已变化或不可用，请重新读取",
                });
                return receipt.outcome.accepted();
            }
            #[cfg(feature = "candidate")]
            if control {
                s.notice = Some(match receipt.message.as_deref() {
                    Some("滤镜已关闭，但设置未保存，仍保留接管") => {
                        "滤镜已关闭，但设置未保存，仍保留接管"
                    }
                    Some(
                        "屏幕色彩还原未确认，仍保留接管"
                        | "屏幕色彩还原未确认，请先检查滤镜"
                        | "无法核实滤镜还原状态，仍保留接管",
                    ) => "色彩还原未确认，请检查滤镜，仍保留接管",
                    Some("滤镜正在使用，请先释放接管再重新读取" | "请先释放接管再重新读取") => {
                        "请先释放接管再重新读取"
                    }
                    Some("显卡或频偏恢复尚未确认，暂时无法释放") => {
                        "显卡或频偏恢复尚未确认，暂时无法释放"
                    }
                    _ if receipt.outcome == Outcome::Busy => {
                        "仍有设备操作或保护待确认，请完成后重试"
                    }
                    _ if !receipt.outcome.accepted() && s.released() => {
                        "设备核验失败，当前仅可监控"
                    }
                    _ if !receipt.outcome.accepted() => "无法切换接管，当前状态未变",
                    _ if s.released() => "已释放接管，当前仅监控",
                    _ => "已重新读取并接管",
                });
                return receipt.outcome.accepted();
            }
            if ptp {
                s.notice = Some(if receipt.outcome.accepted() {
                    "已确认 Windows 触控板状态，硬件命令已送达"
                } else {
                    "触控板未确认，已停止本次会话的控制"
                });
                return receipt.outcome.accepted();
            }
            if declared_mode && !receipt.outcome.accepted() {
                s.notice = Some(match receipt.message.as_deref() {
                    Some("请确认设备和交流供电后再切换") => {
                        "请确认设备和交流供电后再切换"
                    }
                    _ if receipt.outcome == Outcome::Unknown => {
                        "档位切换未确认，已停止写入，请退出后重新打开"
                    }
                    _ => "档位未确认，请从托盘重新读取并接管",
                });
                return false;
            }
            if reading {
                s.details.baseline = receipt.tuning.filter(|r| r.sample.is_ok());
                s.details.tune_unknown = s
                    .details
                    .baseline
                    .and_then(|b| b.sample.ok()?.reference())
                    .is_none();
                return receipt.outcome.accepted() && !s.details.tune_unknown;
            }
            if tuning {
                let protection = receipt
                    .result_facts
                    .as_ref()
                    .and_then(|f| f.tuning.as_ref())
                    .and_then(protection_notice);
                if clock_refusal(s, receipt.outcome, receipt.message.as_deref()) {
                    s.notice = protection.or(s.notice);
                    return false;
                }
                let confirmed = receipt.outcome == Outcome::ReadbackConfirmed;
                let facts = receipt
                    .result_facts
                    .as_ref()
                    .and_then(|f| f.tuning.as_ref());
                project_tuning_result(s, confirmed, facts);
                if confirmed && receipt.message.as_deref() == Some("已应用，但开机恢复记录未保存")
                {
                    s.notice = Some("已应用，但开机恢复记录未保存");
                    s.details.baseline = None;
                    return s.tuning_confirmed;
                }
                if let Some(t) = facts.filter(|t| t.clocks != openme_protocol::ClockResult::Idle) {
                    use openme_protocol::ClockResult::*;
                    if t.clocks == Confirmed && confirmed {
                        if let Some(b) = &mut s.details.baseline {
                            // Confirmed means the driver read back both absolute targets.
                            let pair = s.details.prefs.tuning.offsets().unwrap_or_default();
                            b.clock_khz = Some(pair.map(|v| v * 1000));
                            b.clock_managed = pair != [0, 0];
                        }
                    }
                    s.notice = Some(match t.clocks {
                        Confirmed => "显卡功耗和频率设置已生效",
                        Restored => "功耗设置已生效，显卡频率调整失败，已恢复原值",
                        _ => "功耗设置已生效，显卡频率可能未恢复，请检查显卡设置",
                    });
                    if t.clocks.incomplete() {
                        s.details.baseline = None;
                    }
                    return s.tuning_confirmed;
                }
                s.notice = Some(match receipt.outcome {
                    Outcome::ReadbackConfirmed
                        if facts
                            .is_some_and(|t| t.gpu_power != openme_protocol::GpuPower::Keep) =>
                    {
                        if facts.is_some_and(|t| t.thermal == 0) {
                            "CPU、风扇和 GPU 功耗已确认，温控不变"
                        } else {
                            "CPU、温控、风扇和 GPU 功耗已确认"
                        }
                    }
                    Outcome::ReadbackConfirmed if facts.is_some_and(|t| t.thermal == 0) => {
                        if s.fan_curve_skipped {
                            "CPU 已确认，风扇曲线保持原厂，温控保持原值，GPU 未写入"
                        } else {
                            "CPU 与风扇已确认，温控保持原值，GPU 未写入"
                        }
                    }
                    Outcome::ReadbackConfirmed if s.fan_curve_skipped => {
                        "CPU 与温控已确认，风扇曲线保持原厂，GPU 未写入"
                    }
                    Outcome::ReadbackConfirmed => "CPU、温控与风扇已确认，GPU 未写入",
                    Outcome::Unknown if facts.is_some_and(|t| t.recovery == 1) => {
                        "可能已部分写入，结果未知，强冷已确认，请重新读取"
                    }
                    Outcome::Unknown => "可能已部分写入，结果未知，强冷未确认，请立即检查散热",
                    Outcome::Busy => "设备忙，未应用，请重新读取",
                    Outcome::Rejected => {
                        protection.unwrap_or_else(|| tuning_refusal(receipt.message.as_deref()))
                    }
                    _ => "调校结果未确认，请重新读取",
                });
                if !confirmed {
                    s.details.baseline = None;
                }
                return confirmed;
            }
            if icc {
                s.details.icc_catalog = receipt.icc_catalog;
                if writing {
                    if let Ok(read) = crate::link::send(host, Command::ReadIcc).await {
                        s.details.icc_catalog = read.icc_catalog;
                        project(s, host.session.snapshot());
                    }
                }
                s.notice = if !receipt.outcome.accepted() {
                    Some(match receipt.message.as_deref() {
                        Some("滤镜未确认") => "滤镜关闭或保存未确认，已停止切换",
                        _ if acm => "自动颜色管理未确认，请刷新",
                        Some("ICC 安装失败") => "ICC 安装失败，请检查权限或文件冲突",
                        _ => "ICC 未确认，请检查当前关联并刷新",
                    })
                } else if acm && (!s.details.icc_status.ready() || s.details.icc_catalog.is_none())
                {
                    Some("自动颜色管理未确认，请刷新")
                } else if acm && s.details.icc_status.acm.pending() {
                    Some("已更新系统开关，当前模式尚未切换")
                } else if restoring && s.candidate {
                    Some("已还原原默认，保留无法确认无引用的文件")
                } else if writing && s.details.icc_status.filter_forced_off {
                    Some("已自动关闭全局滤镜")
                } else {
                    None
                };
                return receipt.outcome.accepted();
            }
            if reread_policy(s.candidate, policy, receipt.outcome) {
                // One independent read. Never resubmit the failed command.
                let refreshed = crate::link::send(host, Command::Power(PowerCommand::ReadPower))
                    .await
                    .is_ok_and(|r| r.outcome.accepted());
                if refreshed {
                    project(s, host.session.snapshot());
                }
                policy_failure(s, receipt.outcome, refreshed);
                return false;
            }
            let warning = receipt
                .result_facts
                .as_ref()
                .is_some_and(|f| f.warning.is_some());
            let failed_save = receipt
                .result_facts
                .as_ref()
                .is_some_and(|f| f.persistence.state == 4);
            let message = match receipt.outcome {
                Outcome::ConfigurationSaveFailed if color => Some("调色已应用，配置保存失败"),
                Outcome::Unknown if color => Some("滤镜未确认，请先关闭滤镜"),
                Outcome::ConfigurationSaveFailed if s.candidate && quiet => Some("配置保存失败"),
                _ if s.switching.status == openme_protocol::GpuStatus::BalanceFailed => {
                    Some("独显已关闭，均衡未确认，请手动选均衡")
                }
                _ if !s.declarative
                    && s.switching.status == openme_protocol::GpuStatus::Unconfirmed =>
                {
                    Some("显卡模式未确认，请刷新显卡状态")
                }
                Outcome::Unknown if failed_save => Some("结果未知，配置保存失败"),
                Outcome::Unknown => Some("结果未知，未自动重试"),
                Outcome::CommandSent => Some("仅已发送，尚未确认"),
                Outcome::Busy => Some("操作繁忙或已取消"),
                Outcome::Rejected if power && s.candidate => Some("电源操作未执行，当前状态未确认"),
                Outcome::Rejected if power => Some("电源操作未全部完成，已回读当前状态"),
                Outcome::Rejected => Some("请求未被接受"),
                Outcome::ConfigurationSaveFailed if withdrawal => {
                    Some("已撤销运行权限，但保存失败，重启后须重新检查")
                }
                Outcome::ConfigurationSaveFailed | Outcome::ConfigurationSaved => {
                    save_notice(s.candidate, quiet, receipt.outcome)
                }
                _ if failed_save => Some("操作已回读，配置保存失败"),
                _ if receipt.result_facts.as_ref().is_some_and(|f| f.device == 2) => {
                    Some("已跳过，未执行设备操作")
                }
                _ if warning => Some("操作已完成，存在提醒"),
                _ if refresh => Some(s.wording("已刷新模拟电源方案", "已刷新系统电源方案")),
                _ => None,
            };
            #[cfg(feature = "candidate")]
            let message = match receipt.message.as_deref() {
                Some("已优化可用的电池子项，电池电源模式未接管") => {
                    Some("已优化可用的电池子项，电池电源模式未接管")
                }
                Some("原电源计划已删除，已跳过该计划的电池子项") => {
                    Some("原电源计划已删除，已跳过该计划的电池子项")
                }
                Some("电池策略未确认，开关未保存，请检查系统电源设置") => {
                    Some("电池策略未确认，开关未保存，请检查系统电源设置")
                }
                Some("狂暴子模式未确认，请重新读取并接管") => {
                    Some("狂暴子模式未确认，请重新读取并接管")
                }
                Some("子模式已生效，但偏好未保存") => {
                    Some("子模式已生效，但偏好未保存")
                }
                Some("狂暴子模式已确认，原厂表不同，调校已暂停") => {
                    Some("狂暴子模式已确认，原厂表不同，调校已暂停")
                }
                Some("已确认切档，但主档偏好保存失败") => {
                    Some("已确认切档，但主档偏好保存失败")
                }
                Some("频偏恢复未确认") => {
                    Some("模式已切换，显卡频率可能未恢复，请检查显卡设置")
                }
                Some("频偏已恢复") => Some("模式已切换，核心和显存偏移已归零"),
                Some("矩阵通道不可用") if color => Some("矩阵通道不可用，滤镜未启用"),
                Some("已确认切档，但偏好保存失败") => {
                    Some("已确认切档，但偏好保存失败")
                }
                Some("开关状态变化或回读未确认，请检查设备") => {
                    Some("开关状态未确认，请检查设备")
                }
                Some(
                    "电源方案已变化，请刷新列表"
                    | "未能确认方案切换，请刷新列表"
                    | "电源方案回读不符，请刷新列表",
                ) => Some("未确认电源方案，请刷新列表"),
                Some(openme_protocol::BRIGHTNESS_STEP) => Some(openme_protocol::BRIGHTNESS_STEP),
                Some("面板亮度档位未确认，未写入") => {
                    Some("面板亮度档位未确认，未写入")
                }
                Some("无法读取当前供电档亮度，未写入") => {
                    Some("无法读取当前供电档亮度，未写入")
                }
                Some(LEVEL_UNKNOWN) => Some(LEVEL_UNKNOWN),
                Some("背光已变化，已取消取色") => Some("背光已变化，已取消取色"),
                Some("键盘身份未确认") => Some("键盘身份未确认，未写入"),
                Some("charge capability not confirmed") => Some("限充写入权限未确认，仅可查看"),
                Some("charge pre-read unavailable") => Some("无法读取当前上限，未写入"),
                Some("charge write unconfirmed") => Some("限充写入未确认，请检查当前上限"),
                Some("状态已变化或无法确认，已停止写入，请人工检查") => {
                    Some("状态已变化，已停写，请人工检查")
                }
                Some("写入或回读失败，已核对并恢复原值") => {
                    Some("操作失败，已核对并恢复原值")
                }
                Some("控制器或切档权限已变化，请重新读取并接管") => {
                    Some("控制器已变化，请重新读取并接管")
                }
                Some("当前档位读取不稳定，未切换") => {
                    Some("当前档位读取不稳定，未切换")
                }
                Some("档位或显卡设置待恢复，请重新读取并接管") => {
                    Some("设置待恢复，请重新读取并接管")
                }
                Some(
                    "硬件档位已变化，请重新读取并接管后再切档"
                    | "原厂档位条件已变化，请重新读取并接管",
                ) => Some("档位已变化，请重新读取并接管后再切档"),
                Some("请确认供电后手动选择原厂档位") => {
                    Some("请确认供电后手动选择原厂档位")
                }
                Some("风扇恢复依据不符，请重新读取并接管") => {
                    Some("风扇恢复依据不符，请重新读取并接管")
                }
                Some("未确证的机型，已禁止写入") => {
                    Some("未确认此机型的控制方式，已禁止写入")
                }
                Some("设备身份或交流供电未确认") => {
                    Some("请确认设备供电或开启离电高性能")
                }
                Some("温控编码或 TjMax 未确认") => Some("温控编码或温度上限未确认，未写入"),
                Some("EC 已确认，Windows 联动失败，已恢复原方案") => {
                    Some("切模已确认，Windows 已回退")
                }
                Some(
                    "EC 已确认，Windows 原方案不可读，未联动" | "EC 已确认，Windows 电源模式未变",
                ) => Some("切模已确认，Windows 未联动"),
                Some("EC 和 Windows 电源模式已确认") => Some("切模及 Windows 联动已确认"),
                Some(v) if v.starts_with("EC 已确认，偏移") || v.starts_with("EC 已确认，独显") => {
                    Some("功耗已确认，频率偏移未生效")
                }
                Some(
                    "显卡功耗能力未确认"
                    | "机型与显卡功耗不匹配"
                    | "显卡功耗范围未经确认"
                    | "running GPU changed",
                ) => Some("显卡状态或功耗能力未确认，未写入"),
                _ if refresh && receipt.outcome.accepted() => Some("已刷新系统电源方案"),
                _ => message,
            };
            apply_notice(&mut s.notice, message, level && receipt.outcome.accepted());
            receipt.outcome.accepted()
        }
        Err(_) => {
            if tuning {
                s.custom_targets = Default::default();
                s.details.tune_unknown = true;
                s.details.baseline = None;
            }
            s.notice = Some(if acm {
                "自动颜色管理未确认，请刷新"
            } else {
                "操作未确认，未自动重试"
            });
            false
        }
    };
    if s.candidate && refresh {
        s.details.power_unconfirmed = !accepted;
        if !accepted {
            s.notice = Some("电源状态未确认，请稍后手动刷新");
        }
    }
    if color {
        s.details.color_unconfirmed = !accepted;
    }
    accepted
}
