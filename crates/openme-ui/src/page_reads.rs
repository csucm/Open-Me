use super::*;

pub(super) fn protect_draft(s: &State, dragging: bool) -> bool {
    dragging
        || s.editing
        || s.details.pending_tune.is_some()
        || s.details.pending_import.is_some()
        || s.details.ceiling_edit.is_some()
        || s.details.dirty(s.tuning_access())
}

pub(super) fn refresh_power_page(full: bool, candidate: bool, page: Page) -> bool {
    full && candidate && matches!(page, Page::Power | Page::Settings | Page::Sleep)
}

impl App {
    pub(super) async unsafe fn load_catalogue(&mut self) -> bool {
        if self.state.declarative {
            return true;
        }
        if link::tuning(&mut self.host).await.is_err() {
            self.disconnected();
            return false;
        }
        self.project_current();
        if self.state.candidate && !self.state.released() {
            self.tuning_read_pending = true;
        }
        true
    }
    // Only an explicit request or a settled Full/Tuning presentation may wake a GPU.
    pub(super) async unsafe fn read_presented_tuning(&mut self, manual: bool) -> Result<()> {
        if self.motion.is_some() {
            return Ok(());
        }
        if !manual && !self.tuning_read_pending {
            return Ok(());
        }
        self.tuning_read_pending = false;
        if self.state.declarative
            || self.state.released()
            || !self.state.candidate
            || self.active != 1
            || self.state.page != Page::Tuning
            || self.exit.is_some()
            || self.host.session.phase() != &Phase::Active
            || !uia::visible(self.active_hwnd())
            || self.state.editing
            || self.state.details.pending_tune.is_some()
            || self.state.details.ceiling_edit.is_some()
        {
            return Ok(());
        }
        if manual {
            self.state.details.baseline = None;
            self.state.details.tune_unknown = true;
            self.render(1)?;
        }
        self.reads.retain(|r| !matches!(r, link::Read::Tuning(_)));
        self.reads.push_back(link::Read::Tuning(manual));
        self.start_reads()
    }

    pub(super) unsafe fn start_reads(&mut self) -> Result<()> {
        use link::Read;
        while self.exit.is_none() && !link::busy(&mut self.host) {
            let Some(read) = self.reads.pop_front() else {
                break;
            };
            let draft = if read == Read::Release {
                if self.return_draft.is_none() && !self.host.session.holds_page() {
                    continue;
                }
                self.return_draft.take()
            } else {
                None
            };
            if read == Read::Icc {
                if !self.icc_ready() {
                    self.arm_icc();
                    continue;
                }
                self.stop_icc_timer();
            }
            if matches!(read, Read::Tuning(_))
                && (self.state.released()
                    || self.active != 1
                    || self.state.page != Page::Tuning
                    || !uia::visible(self.active_hwnd())
                    || self.motion.is_some()
                    || !self.host.session.snapshot().book.valid())
            {
                continue;
            }
            match link::start_read(
                &mut self.host,
                self.state.page,
                self.navigation,
                read,
                draft,
            ) {
                Ok(None) => break,
                Ok(Some(data)) => self.loaded(read, Some(data))?,
                Err(_) => {
                    self.disconnected();
                    break;
                }
            }
        }
        Ok(())
    }

    pub(super) unsafe fn loaded(
        &mut self,
        read: link::Read,
        data: Option<link::Loaded>,
    ) -> Result<()> {
        use link::{Loaded, Read};
        use openme_protocol::PagePayload;
        let Some(data) = data else { return Ok(()) };
        if self.exit.is_some() || self.active != 1 {
            return Ok(());
        }
        match (read, data) {
            (Read::Release, Loaded::Released) => self.project_current(),
            (Read::Catalogue, Loaded::Page(PagePayload::Tuning(_))) => {
                self.project_current();
                self.tuning_read_pending = self.state.candidate
                    && !self.state.released()
                    && !self.reads.contains(&Read::Tuning(true));
            }
            #[cfg(not(feature = "candidate"))]
            (Read::Plugins(part), Loaded::Page(PagePayload::Plugins { items, more })) => {
                self.plugin_rows.extend(items);
                if more {
                    self.reads.push_front(Read::Plugins(part + 1));
                    return Ok(());
                }
                self.state.details.catalogue = std::mem::take(&mut self.plugin_rows);
            }
            (Read::Update, Loaded::Page(PagePayload::Update(view))) => self.project_update(view),
            (Read::Power, Loaded::Reply(r)) => {
                self.project_current();
                self.state.details.power_unconfirmed = !r.outcome.accepted();
                if self.state.details.power_unconfirmed {
                    self.state.notice = Some("电源状态未确认，请稍后手动刷新")
                }
            }
            (Read::Icc, Loaded::Reply(r)) => {
                self.project_current();
                self.state.details.icc_catalog = r.icc_catalog;
                if r.outcome.accepted() && self.icc_visible() {
                    self.note_icc_read()
                } else {
                    self.state.details.icc_catalog = None;
                    self.cancel_icc_read()
                }
            }
            (Read::Tuning(manual), Loaded::Reply(reply)) => {
                if self.reads.contains(&Read::Tuning(true)) {
                    return Ok(());
                }
                let dirty = protect_draft(&self.state, self.dragging);
                self.state.tuning_confirmed = false;
                self.project_current();
                let read_only = self.state.tuning_read_only();
                let d = &mut self.state.details;
                d.baseline = reply.tuning.filter(|r| read_only || r.sample.is_ok());
                d.tune_unknown = d
                    .baseline
                    .and_then(|r| r.sample.ok()?.reference())
                    .is_none();
                d.tune_unknown |= read_only;
                if !dirty && !d.tune_unknown {
                    d.reload();
                }
                if manual && !dirty {
                    self.state.notice = Some(
                        if read_only && d.baseline.is_some_and(|v| v.sample.is_ok()) {
                            "已刷新只读参数，未更改档位或方案"
                        } else if d.tune_unknown {
                            "设备能力未确认"
                        } else {
                            "已刷新设备能力，未应用方案"
                        },
                    );
                    self.state.hover = None;
                    self.state.focus = Action::Tuning(
                        if read_only || d.book.turbo.is_none() || d.book.items.is_empty() {
                            TuneAction::Read
                        } else {
                            TuneAction::More
                        });
                }
            }
            _ => {
                self.disconnected();
                return Ok(());
            }
        }
        self.render(1)?;
        Ok(())
    }
}

#[test]
fn background_refresh_preserves_dirty_and_active_edits() {
    let mut s = State::default();
    s.details.reload();
    assert!(!protect_draft(&s, false));
    assert!(protect_draft(&s, true));
    s.editing = true;
    assert!(protect_draft(&s, false));
    s.editing = false;
    s.details.tuning_draft.values[0] -= 1;
    assert!(protect_draft(&s, false));
}

#[test]
fn sleep_refresh_is_a_candidate_full_page_read() {
    for page in [Page::Power, Page::Sleep, Page::Settings] {
        assert!(refresh_power_page(true, true, page));
        assert!(!refresh_power_page(false, true, page));
        assert!(!refresh_power_page(true, false, page));
    }
    assert!(!refresh_power_page(true, true, Page::Tuning));
}
