use super::*;
mod storage;
use openme_protocol::wire::{CustomRecovery, OemRecovery, RepairOp, RepairResult, RepairState};
use openme_protocol::{CommunityOp, StartupAccess};
use openme_protocol::{PageKind, PagePayload, PowerCommand, Scenario, Stage, UpdateOp};
use view::ServiceAction::{self, *};
pub(super) const UPDATE_TIMER: usize = 8;

#[cfg(feature = "candidate")]
const FEEDBACK_URL: &str = openme_protocol::ISSUE_FORM;

#[cfg(feature = "candidate")]
#[test]
fn q67_feedback_is_fixed_and_has_no_query() {
    assert_eq!(FEEDBACK_URL, "https://github.com/csucm/Open-Me/issues/new");
}

fn repair_summary(result: RepairResult, backup: &str) -> String {
    let windows = if result.windows_confirmed {
        "已确认 Windows 平衡计划、处理器设置和电源模式。"
    } else {
        "Windows 电源计划或处理器设置未完全确认。"
    };
    let custom = match result.custom {
        CustomRecovery::Confirmed => "已核对原有自建计划。",
        CustomRecovery::Missing => "部分自建计划缺失或名称不符，请保留备份。",
        CustomRecovery::Unconfirmed => "自建计划恢复情况未确认，请保留备份。",
    };
    let oem = match result.oem {
        OemRecovery::PackageApplied => "厂商调度包已执行安装，实际效果仍需核实。",
        OemRecovery::NoPackage => "未找到可安全应用的厂商调度包。",
        OemRecovery::Failed => "厂商调度恢复未完成。",
        OemRecovery::NotAttempted => "未执行厂商调度恢复。",
        OemRecovery::Unconfirmed => "厂商调度恢复结果未确认。",
    };
    format!("{windows}\n{custom}\n{oem}\n\n备份目录\n{backup}")
}

#[test]
fn q57_repair_summary_preserves_each_failure_and_backup() {
    let result = RepairResult {
        windows_confirmed: false,
        custom: CustomRecovery::Missing,
        oem: OemRecovery::NoPackage,
    };
    let text = repair_summary(result, "test-backup");
    for token in ["未完全确认", "自建计划缺失", "未找到", "test-backup"] {
        assert!(text.contains(token));
    }
    assert!(!result.complete());
    assert!(repair_summary(
        RepairResult {
            oem: OemRecovery::Failed,
            ..result
        },
        "backup"
    )
    .contains("厂商调度恢复未完成"));
}

impl App {
    pub(super) unsafe fn present_update(&mut self) {
        let s = &self.state;
        if !self.update_pending
            || self.active != 1
            || self.motion.is_some()
            || self.exit.is_some()
            || s.update_dialog.is_some()
            || s.details.data_dialog.is_some()
            || s.plugin_modal()
            || s.trial.is_some()
            || s.prompt.is_some()
            || s.details.tray_draft.is_some()
            || s.details.picker.is_some()
            || s.details.ceiling_edit.is_some()
            || s.menu.is_some()
            || s.editing
            || self.dragging
            || s.board.drag.is_some()
            || s.draft.is_some()
            || s.details.mini_edit.is_some()
            || self.input.is_some()
            || GetForegroundWindow() != self.windows.0[1]
            || !IsWindowVisible(self.windows.0[1]).as_bool()
            || IsIconic(self.windows.0[1]).as_bool()
        {
            return;
        }
        self.show_update();
    }
    fn show_update(&mut self) {
        self.update_pending = false;
        let s = &mut self.state;
        s.update_dialog = Some(view::UpdateDialog::new(s.focus));
        s.focus = Action::Service(UpdateClose);
        s.hover = None;
        s.notice = None;
    }
    fn hide_update(&mut self) {
        if let Some(d) = self.state.update_dialog.take() {
            self.state.focus = d.return_to;
            self.state.hover = None;
        }
        self.update_pending = false;
    }
    pub(super) unsafe fn scroll_update(&mut self, delta: f32) -> Result<()> {
        if let Some(d) = &mut self.state.update_dialog {
            d.move_by(delta, self.layouts[1].update_scroll);
            self.state.hover = None;
            return self.render(1);
        }
        Ok(())
    }
    pub(super) async unsafe fn update_action(&mut self, op: ServiceAction) -> Result<()> {
        let v = &self.state.community;
        let cmd = match op {
            UpdateClose => {
                self.hide_update();
                return self.render(1);
            }
            UpdateUp => return self.scroll_update(-self.layouts[1].update_scroll.page),
            UpdateDown => return self.scroll_update(self.layouts[1].update_scroll.page),
            UpdateSkip => CommunityOp::Skip(v.key.clone()),
            Check => CommunityOp::Check,
            Releases => CommunityOp::Releases,
            Stop => CommunityOp::Cancel,
            Download if !v.busy() && !v.key.is_empty() => CommunityOp::Download(v.key.clone()),
            _ => return Ok(()),
        };
        if self.community(cmd).await {
            self.render(1)?
        }
        Ok(())
    }

    pub(super) unsafe fn update_visible(&self) -> bool {
        let hwnd = self.windows.0[1];
        self.active == 1
            && self.motion.is_none()
            && (if self.state.candidate {
                (self.state.repairing_plans && self.state.page == Page::Settings)
                    || self.update_pending
                    || self.state.community.phase == openme_protocol::CommunityPhase::Checking
                    || (self.state.update_dialog.is_some() && self.state.community.busy())
                    || (self.state.community.busy()
                        && self.state.page.tracks_update()
                        && self.layouts[1].update_visible())
            } else {
                self.state.page.tracks_update()
                    && self.state.details.update.stage == Stage::Downloading
                    && self.layouts[1].update_visible()
            })
            && IsWindowVisible(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
    }
    pub(super) unsafe fn stop_update_timer(&mut self) {
        if self.update_armed {
            let _ = KillTimer(self.windows.0[1], UPDATE_TIMER);
            self.update_armed = false;
        }
    }
    pub(super) unsafe fn sync_update_timer(&mut self) {
        if !self.update_visible() {
            self.stop_update_timer();
        } else if !self.update_armed {
            self.update_armed = SetTimer(self.windows.0[1], UPDATE_TIMER, 500, None) != 0;
            if !self.update_armed {
                self.state.notice = Some("请手动刷新下载进度")
            }
        }
    }
    async unsafe fn community(&mut self, op: CommunityOp) -> bool {
        if self.state.startup_access == StartupAccess::NotInstalled {
            return true;
        }
        match link::community(&mut self.host, op).await {
            Ok(v) => {
                use openme_protocol::CommunityPhase as P;
                let previous = self.state.community.phase;
                if previous == P::Saving && v.phase == P::Available && v.skipped {
                    self.hide_update();
                    self.state.notice = Some("已跳过此版本，可随时手动检查更新");
                } else if v.phase == P::Available && !v.silent && (!v.skipped || v.manual) {
                    let id = (v.sequence, v.key.clone());
                    if self.update_seen.as_ref() != Some(&id) {
                        self.update_seen = Some(id);
                        self.update_pending = self.state.update_dialog.is_none();
                    }
                } else if v.phase == P::Failed
                    && (v.manual || v.error == Some(openme_protocol::UpdateError::Launch))
                {
                    if previous != P::Failed || self.state.community.sequence != v.sequence {
                        self.update_pending = self.state.update_dialog.is_none()
                    }
                } else if v.phase != P::Available {
                    self.update_pending = false;
                }
                if previous == P::Checking && v.phase == P::Latest && v.manual {
                    self.state.notice = Some("已是最新版本");
                }
                self.state.community = v;
                true
            }
            Err(_) => {
                self.disconnected();
                false
            }
        }
    }
    pub(super) async unsafe fn confirm_plan_repair(&mut self) {
        let s = self.host.session.snapshot();
        let op = RepairOp::Confirm {
            revision: s.revision,
            active: s.power.active_plan.clone(),
        };
        let prompt = HSTRING::from("将先备份全部电源计划，再重建 Windows 内置计划并切到平衡。自建计划会检查并尝试恢复。内置参数和睡眠策略可能重置。\n\n还将清理内置计划的处理器频率限制，尝试重新应用本机厂商调度包，AMD 平台可能重启调度服务。不会自动重启电脑。\n\n请保持程序运行。是否继续？");
        if MessageBoxW(
            self.windows.0[1],
            &prompt,
            w!("Open-Me · 修复 Windows 电源计划"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) == IDYES
        {
            self.repair_status(op).await;
        }
    }
    async unsafe fn repair_status(&mut self, op: RepairOp) -> bool {
        if !self.state.candidate || self.state.page != Page::Settings {
            return true;
        }
        let Ok(status) = link::repair(&mut self.host, op).await else {
            self.disconnected();
            return false;
        };
        self.state.repairing_plans = status == RepairState::Running;
        let busy = status == RepairState::Busy;
        let (mut text, success) = match status {
            RepairState::Idle | RepairState::Running => return true,
            RepairState::Busy => ("正在执行其他操作，请稍后再试。".to_owned(), false),
            RepairState::Stale => (
                "电源方案或面板状态已变化，未开始重置。请刷新后重新确认。".to_owned(),
                false,
            ),
            RepairState::BackupFailed => {
                ("未能完整备份全部电源计划，未开始重置。".to_owned(), false)
            }
            RepairState::Finished { result, backup } => {
                (repair_summary(result, &backup), result.complete())
            }
        };
        if !busy
            && !submit(
                &mut self.host,
                &mut self.state,
                Command::Power(PowerCommand::ReadPower),
            )
            .await
        {
            self.state.details.power_unconfirmed = true;
            text.push_str("\n\n电源计划列表未能刷新，请手动刷新。");
        }
        let icon = if success && !self.state.details.power_unconfirmed {
            MB_ICONINFORMATION
        } else {
            MB_ICONWARNING
        };
        MessageBoxW(
            self.windows.0[1],
            &HSTRING::from(text),
            w!("Open-Me · 电源计划修复结果"),
            MB_OK | icon,
        );
        true
    }
    pub(super) async unsafe fn refresh_startup_if_unknown(&mut self) -> bool {
        #[cfg(feature = "candidate")]
        if self.state.page == Page::Settings
            && self.host.session.snapshot().startup_access == StartupAccess::Unconfirmed
        {
            if link::query_startup(&mut self.host).await.is_err() {
                self.disconnected();
                return false;
            }
            self.project_current();
        }
        true
    }
    pub(super) async unsafe fn wake_updates(&mut self) -> bool {
        if !self.refresh_startup_if_unknown().await || !self.repair_status(RepairOp::Poll).await {
            return false;
        }
        if self.state.candidate {
            let op = if self.state.details.options.automatic {
                CommunityOp::Wake
            } else if self.state.page.tracks_update() {
                CommunityOp::Poll
            } else {
                return true;
            };
            self.community(op).await
        } else {
            !self.state.page.tracks_update() || self.load_update().await
        }
    }
    pub(super) async unsafe fn load_update(&mut self) -> bool {
        if !self.repair_status(RepairOp::Poll).await {
            return false;
        }
        if self.state.candidate {
            return self.community(CommunityOp::Poll).await;
        }
        let Ok(PagePayload::Update(view)) = link::page(&mut self.host, PageKind::Update, 0).await
        else {
            self.disconnected();
            return false;
        };
        self.project_update(view);
        true
    }
    pub(super) fn project_update(&mut self, view: openme_protocol::UpdateView) {
        let d = &mut self.state.details;
        // A fresh panel can attach to a download started in a previous panel.
        if d.scenario == d.update.scenario
            || matches!(view.stage, Stage::Downloading | Stage::WaitingExit)
        {
            d.scenario = view.scenario;
        }
        d.update = view;
    }
    pub(super) async unsafe fn service_action(&mut self, op: ServiceAction) -> Result<()> {
        if self.active != 1 {
            return Ok(());
        }
        #[cfg(feature = "candidate")]
        if op == HardwareOwner && self.state.page == Page::Settings {
            let s = self.host.session.snapshot();
            let cmd = Command::Hardware {
                active: s.released(),
                expected: s.revision,
            };
            self.change_control(cmd).await;
            return self.render(1);
        }
        if matches!(op, Sponsor | ChatGroup | WeChat | Alipay) {
            if !self.state.candidate || self.state.page != Page::Settings {
                return Ok(());
            }
            if let Some(dialog) = self.state.details.data_dialog.as_mut() {
                if dialog.select_sponsor(op) {
                    self.state.focus = Action::Service(op);
                    return self.render(1);
                }
            } else if let Some(dialog) = view::DataDialog::community(op) {
                return self.data_dialog(dialog);
            }
            return Ok(());
        }
        if op.dialog_control() || matches!(op, StoragePath | ReloadStorage | Manage(_)) {
            return self.storage_action(op).await;
        }
        #[cfg(feature = "candidate")]
        if op == Feedback && self.state.candidate && self.state.page == Page::Diagnostics {
            let status =
                match link::open_target(&mut self.host, openme_protocol::OpenTarget::GitHubIssues)
                    .await
                {
                    Ok(openme_protocol::OpenResult::Accepted) => return Ok(()),
                    Ok(openme_protocol::OpenResult::Unconfirmed) => "未确认浏览器是否打开",
                    Ok(_) => "未能打开 GitHub",
                    Err(_) => {
                        self.disconnected();
                        return Ok(());
                    }
                };
            return self.data_dialog(view::DataDialog {
                title: status,
                rows: vec![
                    ("请在浏览器中打开", FEEDBACK_URL.into()),
                    (
                        "提交前请检查",
                        "写明复现步骤、预期和实际结果。诊断报告由你决定是否附上，不会自动上传。"
                            .into(),
                    ),
                ],
                picture: None,
                return_to: Feedback,
                confirm: None,
                exit: false,
            });
        }
        let s = &mut self.state;
        if s.candidate
            && op == Pref(openme_protocol::Preference::Startup)
            && s.startup_access != openme_protocol::StartupAccess::Ready
        {
            return Ok(());
        }
        if s.candidate && matches!(op, Request(_) | Confirm(_) | Single | Example) {
            return Ok(());
        }
        if s.candidate && op.update_action() {
            if s.page != Page::Settings || s.startup_access == StartupAccess::NotInstalled {
                return Ok(());
            }
            let view = &s.community;
            let action = match op {
                Pref(openme_protocol::Preference::Automatic) => {
                    if !submit(
                        &mut self.host,
                        s,
                        Command::Preference(openme_protocol::Preference::Automatic),
                    )
                    .await
                        || !s.details.options.automatic
                    {
                        return self.render(1);
                    }
                    CommunityOp::Check
                }
                Releases => CommunityOp::Releases,
                Check => CommunityOp::Check,
                Stop => CommunityOp::Cancel,
                Notes | Download if !view.key.is_empty() => {
                    self.show_update();
                    return self.render(1);
                }
                _ => return Ok(()),
            };
            if self.community(action).await {
                return self.render(1);
            }
            return Ok(());
        }
        if let Some((labels, selected)) = op.choices(s) {
            s.hover = None;
            s.menu = Some(openme_ui_core::controls::Flyout::new(
                Action::Service(op),
                labels,
                selected,
            ));
            return self.render(1);
        }
        let d = &mut s.details;
        let settings = s.page == Page::Settings;
        let maintain = s.page == Page::Storage;
        let diagnostics = s.page == Page::Diagnostics;
        let cmd = match op {
            TestOsd if s.page == Page::OsdSettings && s.toggles[5] => Some(Command::TestOsd),
            TrayLive if settings => {
                let mut p = d.options.resident;
                p.live ^= true;
                Some(Command::Preference(openme_protocol::Preference::Resident(
                    p,
                )))
            }
            TrayOpen | TrayGroup(_) | TrayMove(_, _) | TrayDefaults | TraySave | TrayCancel
                if settings =>
            {
                let result = d.tray_action(op);
                s.hover = None;
                s.menu = None;
                s.focus = Action::Service(if d.tray_draft.is_none() {
                    TrayOpen
                } else if op == TrayOpen {
                    TrayCancel
                } else {
                    op
                });
                if let TrayMove(g, down) = op {
                    if d.tray_draft
                        .is_some_and(|p| p.order[if down { 5 } else { 0 }] == g)
                    {
                        s.focus = Action::Service(TrayGroup(g));
                    }
                }
                result.map(Command::Preference)
            }
            AutoHide | RememberMiniPosition if settings => op.press(d).map(Command::Preference),
            StopLog if diagnostics => op.press(d).map(Command::Preference),
            Pref(key)
                if s.page == Page::Settings
                    || (s.page == Page::Color
                        && key == openme_protocol::Preference::RestoreFilter) =>
            {
                Some(Command::Preference(key))
            }
            Single if diagnostics => Some(Command::Power(PowerCommand::MockSingle(
                d.power.plans.len() != 1,
            ))),
            Example
                if diagnostics
                    && !matches!(d.update.stage, Stage::Downloading | Stage::WaitingExit) =>
            {
                let i = Scenario::ALL
                    .iter()
                    .position(|&v| v == d.scenario)
                    .unwrap_or(0);
                d.scenario = Scenario::ALL[(i + 1) % Scenario::ALL.len()];
                None
            }
            Check if settings => Some(Command::Update(UpdateOp::Check(d.scenario))),
            Download if settings && d.scenario == d.update.scenario => {
                Some(Command::Update(UpdateOp::Download))
            }
            Stop if settings => Some(Command::Update(UpdateOp::Cancel)),
            Refresh if settings => None,
            Request(task) if maintain => {
                d.request_maintenance(task);
                s.focus = Action::Service(Cancel);
                None
            }
            Confirm(task) if maintain && d.confirm_maintenance(task) => {
                s.focus = Action::Service(Request(task));
                Some(Command::Maintain(task))
            }
            Cancel if maintain => {
                if let Some(task) = d.confirm.take() {
                    s.focus = Action::Service(Request(task))
                }
                None
            }
            Report if diagnostics => {
                d.confirm = None;
                let mut failed = false;
                let result = openme_ui::files::export_report(
                    &mut dialog::Native(self.windows.0[1]),
                    s.candidate.then_some(d.options.panel.scope == 1),
                    async |part| {
                        let v = link::page(&mut self.host, PageKind::Diagnostics, part).await;
                        failed = v.is_err();
                        v
                    },
                    dialog::prepare,
                )
                .await;
                if failed {
                    self.disconnected();
                    return Ok(());
                }
                match result {
                    Ok(None) => (),
                    Ok(Some(())) => {
                        d.export_status = Some("已导出脱敏报告");
                        s.notice = d.export_status
                    }
                    Err(reason) => {
                        d.export_status = Some("诊断导出失败");
                        s.notice = Some(reason)
                    }
                }
                None
            }
            _ => return Ok(()),
        };
        let refresh = settings && (matches!(cmd, Some(Command::Update(_))) || op == Refresh);
        if let Some(cmd) = cmd {
            if submit(&mut self.host, s, cmd).await {
                if maintain && !s.candidate {
                    s.notice = Some("模拟维护已完成，未改动文件")
                }
                if op == RememberMiniPosition {
                    self.restore_mini()?;
                }
            }
        }
        if refresh {
            if !self.load_update().await {
                return Ok(());
            }
            self.state.focus = Action::Service(match self.state.details.update.stage {
                Stage::WaitingExit | Stage::Downloading => Refresh,
                _ => Check,
            });
        }
        self.render(1)
    }
}
