use super::*;
impl Engine {
    pub(super) fn icc(&mut self, r: &Request, s: &Snapshot) -> Checked<Receipt> {
        let cmd = &r.command;
        let write = cmd.icc_write();
        if write && (!cmd.allowed_icc(self.catalog.as_ref()) || !self.io.icc_ready(cmd)) {
            return reject(r, "ICC 目录已更改");
        }
        let mut next = cmd.apply(s)?;
        self.catalog = None;
        if write {
            // Stop also drains a retiring worker after an earlier timeout. A stale
            // persisted filter can exist even if automatic restoration was disabled.
            if self.io.color(None) != openme_model::ColorStatus::default() {
                return reject(r, "滤镜未确认");
            }
            self.filter_save_pending = self.io.save(&Command::Filter(false), &next) != Save::Saved;
            if self.filter_save_pending {
                return reject(r, "滤镜已关闭，但设置未保存");
            }
            self.filter_stopped = s.prefs.filter;
        }
        let (mut status, catalog) = match self.io.icc(cmd) {
            Ok(result) => result,
            Err(reason) if !write => {
                let stage = match reason {
                    IccReason::Unsupported
                    | IccReason::Panel
                    | IccReason::Scope
                    | IccReason::Hdr
                    | IccReason::AmbiguousColor => IccStage::Unavailable,
                    _ => IccStage::Unconfirmed,
                };
                (
                    IccStatus {
                        stage,
                        reason,
                        acm: AcmStatus {
                            mode: if reason == IccReason::Hdr {
                                ColorMode::Hdr
                            } else {
                                ColorMode::Unknown
                            },
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    None,
                )
            }
            Err(reason) => {
                let mut fail = Settlement::new(Outcome::Unknown);
                fail.message = Some(match reason {
                    IccReason::Install => "ICC 安装失败",
                    _ => "ICC 未确认",
                });
                return fail.finish(r, None);
            }
        };
        if self.filter_stopped {
            next.prefs.filter = false;
            next.color_status = Default::default();
            status.filter_forced_off = true;
            self.filter_stopped = false;
        } else if !write
            && !s.prefs.filter
            && status.ready()
            && status.panel_epoch == s.icc_status.panel_epoch
            && status.active_id == s.icc_status.active_id
        {
            status.filter_forced_off = s.icc_status.filter_forced_off;
        }
        next.icc_status = status;
        self.catalog = catalog.clone();
        let mut receipt = Settlement::new(Outcome::ReadbackConfirmed).finish(r, Some(next))?;
        receipt.icc_catalog = catalog;
        Ok(receipt)
    }
}
