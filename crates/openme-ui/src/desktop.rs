use super::*;
use openme_protocol::wire::Desktop;
impl App {
    #[cfg(feature = "candidate")]
    pub(super) async unsafe fn change_control(&mut self, cmd: Command) -> bool {
        let before = self.host.session.snapshot().revision;
        let ok = submit(&mut self.host, &mut self.state, cmd).await;
        if before != self.host.session.snapshot().revision && (ok || self.state.released()) {
            self.cancel_input();
            self.cancel_pick();
            self.discard_color();
            self.reads.retain(|r| matches!(r, link::Read::Release));
            self.navigation = self.navigation.wrapping_add(1);
            self.tuning_read_pending = false;
            self.state.prompt = None;
            self.state.menu = None;
            self.state.igpu_confirm = None;
            self.state.tuning_confirmed = false;
            self.state.fan_curve_skipped = false;
            let d = &mut self.state.details;
            d.tuning_draft = d.book.saved;
            d.baseline = None;
            d.tune_unknown = !self.host.session.snapshot().released() || d.book.turbo.is_none();
            d.pending_import = None;
            d.pending_tune = None;
            d.ceiling_edit = None;
            d.icc_catalog = None;
            if self.state.page == Page::Tuning || d.numeric.is_some() {
                self.editor.take();
                d.numeric = None;
                self.state.editing = false;
            }
            self.project_current();
        }
        ok
    }
    pub(super) async unsafe fn desktop(&mut self, event: Desktop) -> Result<()> {
        match event {
            Desktop::Settings => {
                if let Some(motion) = self.motion.take() {
                    motion.finish(&self.windows, 1);
                    self.update_settings();
                    self.present_window(1, true)?;
                }
                let hwnd = self.active_hwnd();
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
                self.state.prompt = None;
                return self.navigate(Page::Settings).await;
            }
            Desktop::Shutdown => self.exit = Some("tray"),
            Desktop::Run(_)
                if self.state.details.data_dialog.is_some() || self.state.plugin_modal() =>
            {
                if link::tray_done(&mut self.host, false).await.is_err() {
                    self.disconnected();
                }
            }
            Desktop::Run(action) => {
                let ok = if let Ok(cmd) = action.command(self.host.session.snapshot()) {
                    if matches!(cmd, Command::Gpu { .. } | Command::ReadGpu) {
                        self.silence();
                        self.cancel_input();
                    }
                    #[cfg(feature = "candidate")]
                    let ok = if matches!(cmd, Command::Hardware { .. }) {
                        self.change_control(cmd).await
                    } else {
                        submit(&mut self.host, &mut self.state, cmd).await
                    };
                    #[cfg(not(feature = "candidate"))]
                    let ok = submit(&mut self.host, &mut self.state, cmd).await;
                    self.cancel_inaccessible_tuning();
                    ok
                } else {
                    false
                };
                if link::tray_done(&mut self.host, ok).await.is_err() {
                    self.disconnected();
                    return Ok(());
                }
                self.render(self.active)?;
            }
        }
        Ok(())
    }
}
