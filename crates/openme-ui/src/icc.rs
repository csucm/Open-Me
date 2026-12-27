use super::*;
use openme_ui::files::{profile, ICC_LIMIT};

pub(super) const ICC_TIMER: usize = 10;
const ICC_DELAY: u32 = 150;
const _: () = assert!(ICC_TIMER < sampling::FIRST_TIMER);

#[derive(Default)]
pub(super) struct IccRefresh {
    pub(super) dirty: Option<openme_protocol::OperationLease>,
    pub(super) due: Option<std::time::Instant>,
    checked: Option<std::time::Instant>,
    retry: bool,
}
impl IccRefresh {
    pub(super) fn mark(&mut self, lease: openme_protocol::OperationLease) {
        self.dirty = Some(lease);
        self.retry = false;
    }
    pub(super) fn stale(&self) -> bool {
        self.dirty.is_some()
            || self
                .checked
                .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(2))
    }
    fn complete(&mut self, lease: openme_protocol::OperationLease, unconfirmed: bool) {
        self.checked = Some(std::time::Instant::now());
        self.retry = unconfirmed && !self.retry;
        self.dirty = self.retry.then_some(lease);
    }
    fn ready(&self, lease: openme_protocol::OperationLease, visible: bool, busy: bool) -> bool {
        self.dirty == Some(lease) && visible && !busy
    }
}

pub(super) async fn import_command(path: std::path::PathBuf) -> openme_protocol::Checked<Command> {
    let bytes = dialog::read(&path, ICC_LIMIT)?;
    profile(&bytes)?;
    let sha256 = openme_ipc::profile_digest(&bytes).map_err(|_| "ICC 校验失败")?;
    Ok(Command::ImportIcc {
        display_name: "Imported".into(),
        sha256,
        bytes,
    })
}

impl App {
    pub(super) unsafe fn stop_icc_timer(&mut self) {
        if self.icc_refresh.due.take().is_some() {
            let _ = KillTimer(self.windows.0[1], ICC_TIMER);
        }
    }
    pub(super) unsafe fn cancel_icc_read(&mut self) {
        self.stop_icc_timer();
        self.icc_refresh = IccRefresh::default();
    }
    pub(super) unsafe fn mark_icc(&mut self) {
        if self.active == 1 && self.state.page == Page::Display {
            self.stop_icc_timer();
            self.icc_refresh.mark(self.host.session.lease());
            self.arm_icc();
        }
    }
    pub(super) unsafe fn icc_visible(&self) -> bool {
        let hwnd = self.windows.0[1];
        self.active == 1
            && (!self.state.declarative || self.state.windows_panel())
            && self.state.page == Page::Display
            && self.exit.is_none()
            && self.host.session.phase() == &Phase::Active
            && IsWindowVisible(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
            && GetForegroundWindow() == hwnd
    }
    pub(super) unsafe fn icc_ready(&self) -> bool {
        let busy = self.motion.is_some()
            || self.moving()
            || self.dragging
            || self.editor.is_some()
            || self.state.editing
            || self.state.menu.is_some()
            || self.state.trial.is_some()
            || self.state.prompt.is_some()
            || self.state.igpu_confirm.is_some()
            || self.state.details.tray_draft.is_some()
            || self.state.details.color_dragging;
        self.icc_refresh
            .ready(self.host.session.lease(), self.icc_visible(), busy)
    }
    // A busy presentation keeps the intent, never a repeating timer. Resume
    // on the next ordinary event drain, outside rendering and animation.
    pub(super) unsafe fn arm_icc(&mut self) {
        if self.icc_refresh.dirty.is_some()
            && self.icc_refresh.due.is_none()
            && self.icc_ready()
            && SetTimer(self.windows.0[1], ICC_TIMER, ICC_DELAY, None) != 0
        {
            self.icc_refresh.due = Some(
                std::time::Instant::now() + std::time::Duration::from_millis(ICC_DELAY.into()),
            );
        }
    }
    pub(super) unsafe fn note_icc_read(&mut self) {
        self.stop_icc_timer();
        self.icc_refresh.complete(
            self.host.session.lease(),
            self.state.details.icc_status.stage == openme_protocol::IccStage::Unconfirmed,
        );
    }
    pub(super) async unsafe fn refresh_icc(&mut self) -> bool {
        if !self.icc_ready() {
            return false;
        }
        self.stop_icc_timer();
        let lease = self.host.session.lease();
        let notice = self.state.notice;
        let ok = submit(&mut self.host, &mut self.state, Command::ReadIcc).await;
        self.state.notice = notice;
        if !ok || lease != self.host.session.lease() || !self.icc_visible() {
            self.state.details.icc_catalog = None;
            self.cancel_icc_read();
            return false;
        }
        self.note_icc_read();
        self.state.details.icc_catalog.is_some()
    }
}

#[test]
fn icc_refresh_coalesces_and_retries_once_only_in_current_visible_view() {
    let lease = openme_protocol::OperationLease {
        serial: 7,
        generation: openme_protocol::SessionGeneration(2),
    };
    let mut state = IccRefresh::default();
    assert!(state.stale());
    state.mark(lease);
    state.mark(lease);
    assert!(!state.ready(lease, false, false));
    assert!(!state.ready(lease, true, true));
    assert!(!state.ready(
        openme_protocol::OperationLease { serial: 8, ..lease },
        true,
        false
    ));
    assert!(state.ready(lease, true, false));
    state.complete(lease, true);
    assert!(state.ready(lease, true, false));
    state.complete(lease, true);
    assert!(!state.ready(lease, true, false));
    assert!(!state.stale());
    state.mark(lease);
    state.complete(lease, false);
    assert!(!state.stale());
}
