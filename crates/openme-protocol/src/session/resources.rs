//! The host owns the monotonic deadline. A timed-out ticket remains identifiable
//! until the UI reconciles it via finish or resource return, never a second write.
use super::*;

pub const PANEL: &str = "isolated-internal-0";
/// A session-local handle and display metadata. Never a Windows device path.
pub fn panel_info(value: &str) -> Option<(&str, u16, u16)> {
    if !cfg!(feature = "candidate") || value.len() > 48 {
        return None;
    }
    let mut parts = value.strip_prefix("lcd:")?.split(':');
    let id = parts.next()?;
    let code = parts.next()?;
    let width = parts.next()?;
    let height = parts.next()?;
    if parts.next().is_some()
        || id.starts_with('0')
        || id.parse::<u64>().ok()?.to_string() != id
        || (code != "-"
            && !(code.len() == 7
                && code.as_bytes()[..3].iter().all(u8::is_ascii_uppercase)
                && code.as_bytes()[3..]
                    .iter()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase())))
    {
        return None;
    }
    let dim = |s: &str| {
        s.parse::<u16>()
            .ok()
            .filter(|v| *v > 0 && v.to_string() == s)
    };
    Some((code, dim(width)?, dim(height)?))
}
pub(crate) fn valid_panel(value: &str) -> bool {
    value == PANEL || panel_info(value).is_some()
}
#[test]
fn strict_panel_descriptor() {
    assert_eq!(
        panel_info("lcd:1:BOE0A1F:2560:1600").is_some(),
        cfg!(feature = "candidate")
    );
    for v in [
        "lcd:1:BOE1234:0:10",
        "lcd:01:-:10:10",
        "lcd:1:BOE1234:10:10:",
        "lcd:1:../path:10:10",
        "lcd:1:BOE1234:010:10",
        "lcd:1:BOE12\n4:10:10",
        "lcd:1:BOE100a:10:10",
    ] {
        assert!(!valid_panel(v));
    }
}
pub const TRIAL_MS: u64 = 15000;
pub fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum TrialEnd {
    Kept,
    Restored,
    Expired,
}
impl Trial {
    pub(crate) fn valid(&self) -> bool {
        self.id != 0
            && valid_panel(&self.display)
            && self.deadline_unix_ms >= TRIAL_MS
            && self.previous_hz != self.target_hz
            && crate::valid_hz(self.previous_hz)
            && crate::valid_hz(self.target_hz)
    }
    pub fn finish(&self, keep: bool) -> Command {
        let (trial_id, display) = (self.id, self.display.clone());
        if keep {
            Command::ConfirmRefresh { trial_id, display }
        } else {
            Command::RestoreRefresh { trial_id, display }
        }
    }
}
impl Command {
    pub fn finish_trial(&self) -> bool {
        matches!(
            self,
            Self::ConfirmRefresh { .. } | Self::RestoreRefresh { .. }
        )
    }
    pub fn matches_trial(&self, trial: Option<&Trial>) -> bool {
        match self {
            Self::ConfirmRefresh { trial_id, display }
            | Self::RestoreRefresh { trial_id, display } => {
                trial.is_some_and(|t| t.id == *trial_id && t.display == *display && t.valid())
            }
            _ => trial.is_none(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Return {
    pub id: u64,
    pub sequence: WakeSequence,
    pub last: RequestId,
    pub revision: Revision,
    pub release: Release,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct ReturnAck {
    pub returned: Return,
    pub revision: Revision,
    pub restored_hz: u16,
    pub last_trial: Option<(u64, TrialEnd)>,
}
impl Session {
    pub fn reacquire(&mut self, plugin: Option<u64>) -> Checked<()> {
        if self.phase != Phase::Active
            || self.returning.is_some()
            || self.resources.plugin.is_some()
            || plugin
                != self
                    .plugin_fixture
                    .then_some(self.returns.checked_add(1).ok_or("token overflow")?)
        {
            return Err("wrong plugin token");
        }
        self.resources.plugin = plugin;
        Ok(())
    }
    pub fn trial(&self) -> Option<&Trial> {
        self.resources.trial.as_ref()
    }
    pub(super) fn check_trial(
        &self,
        cmd: &Command,
        base: &Snapshot,
        r: &Receipt,
    ) -> Checked<Option<Trial>> {
        if r.outcome == Outcome::TrialStarted {
            let ticket = r.trial.as_ref().ok_or("missing trial")?;
            let mut expected = cmd.apply(base)?;
            expected.trial = Some(ticket.clone());
            if !ticket.valid()
                || ticket.display != base.display
                || ticket.deadline_unix_ms > unix_ms().saturating_add(TRIAL_MS)
                || ticket.previous_hz != base.refresh
                || ticket.target_hz != expected.refresh
                || r.snapshot.as_ref() != Some(&expected)
            {
                return Err("wrong trial");
            }
            return Ok(Some(ticket.clone()));
        }
        if r.trial.is_some() {
            return Err("unexpected trial");
        }
        if cmd.finish_trial() {
            let t = self.trial().ok_or("no trial")?;
            let mut expected = cmd.apply(base)?;
            let failed_save = cfg!(feature = "candidate")
                && r.outcome == Outcome::Unknown
                && matches!(cmd, Command::ConfirmRefresh { .. })
                && panel_info(&t.display).is_some();
            if failed_save
                || r.outcome == Outcome::Rejected
                || matches!(cmd, Command::RestoreRefresh { .. })
            {
                expected.refresh = t.previous_hz;
            }
            expected.trial = None;
            expected.last_trial = Some((
                t.id,
                if r.outcome == Outcome::Rejected {
                    TrialEnd::Expired
                } else if failed_save || matches!(cmd, Command::RestoreRefresh { .. }) {
                    TrialEnd::Restored
                } else {
                    TrialEnd::Kept
                },
            ));
            if (!failed_save
                && !matches!(r.outcome, Outcome::Rejected | Outcome::ReadbackConfirmed))
                || r.snapshot.as_ref() != Some(&expected)
            {
                return Err("trial not resolved");
            }
        } else if matches!(cmd, Command::BeginRefresh { .. })
            && r.snapshot.as_ref().is_some_and(|s| s != base)
        {
            return Err("unacknowledged trial");
        }
        Ok(None)
    }
    pub fn begin_return(&mut self, exit: bool, draft: Option<TileOrder>) -> Checked<Return> {
        if self.phase != Phase::Active || self.resources.tail.is_some() || self.returning.is_some()
        {
            return Err("unsettled return");
        }
        if draft
            .as_ref()
            .is_some_and(|order| !self.snapshot.plugins.valid(order))
        {
            return Err("unauthorized draft");
        }
        self.returns = self.returns.checked_add(1).ok_or("return overflow")?;
        if exit {
            self.phase = Phase::Draining;
        }
        self.page = None;
        self.continuation = None;
        self.snapshot.book = self.snapshot.book.selection();
        self.resources.draft = draft;
        let r = Return {
            id: self.returns,
            sequence: self.wake,
            last: self.last,
            revision: self.snapshot.revision,
            release: Release {
                stopped_sampling: if exit { self.release_sampling() } else { None },
                ..self.release_page()
            },
        };
        self.returning = Some(r.clone());
        Ok(r)
    }
    pub fn returned(&mut self, ack: ReturnAck) -> Checked<()> {
        if self.returning.as_ref() != Some(&ack.returned)
            || (self.snapshot.revision != ack.returned.revision
                && !(cfg!(feature = "candidate")
                    && self.snapshot.revision > ack.returned.revision
                    && self.trial().is_none()))
        {
            return Err("wrong release echo");
        }
        let trial = ack.returned.release.return_trial;
        let last_matches = match &trial {
            Some(t) => {
                matches!(ack.last_trial,Some((id,TrialEnd::Restored|TrialEnd::Expired)) if t.id==id)
            }
            None => ack.last_trial == self.snapshot.last_trial,
        };
        if !last_matches || trial != self.snapshot.trial {
            return Err("wrong trial settlement");
        }
        let rev = self
            .snapshot
            .revision
            .0
            .checked_add(u64::from(trial.is_some()))
            .ok_or("revision overflow")?;
        if ack.revision.0 != rev
            || ack.restored_hz != trial.map_or(self.snapshot.refresh, |t| t.previous_hz)
        {
            return Err("wrong release readback");
        }
        self.snapshot.revision = ack.revision;
        self.snapshot.refresh = ack.restored_hz;
        self.snapshot.trial = None;
        self.snapshot.last_trial = ack.last_trial;
        self.returning = None;
        Ok(())
    }
}
