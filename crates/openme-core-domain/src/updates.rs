//! A resident simulated download uses elapsed monotonic time. No polling task,
// network client, installer, or dependency on the lifetime of a panel.
use super::*;
#[derive(Default)]
pub(super) struct Updates {
    view: UpdateView,
    started: Option<Instant>,
    checked: Option<Instant>,
}
fn check(scenario: Scenario) -> UpdateView {
    use Origin::*;
    let sources = scenario.sources();
    let stage = if sources.contains(&New) {
        Stage::Available
    } else if sources.contains(&Current) {
        Stage::Latest
    } else {
        Stage::Unavailable
    };
    UpdateView {
        scenario,
        stage,
        sources,
        percent: 0,
    }
}
impl Updates {
    pub fn view(&mut self, now: Instant) -> UpdateView {
        if let Some(start) = self.started {
            self.view.percent =
                (now.saturating_duration_since(start).as_millis() / 120).min(100) as u8;
            if self.view.percent == 100 {
                self.started = None;
                self.view.stage = if self.view.scenario == Scenario::BadPackage {
                    Stage::VerificationFailed
                } else {
                    Stage::WaitingExit
                };
            }
        }
        self.view
    }
    pub fn apply(&mut self, op: UpdateOp, now: Instant) -> bool {
        let current = self.view(now);
        match op {
            UpdateOp::Check(case)
                if !matches!(current.stage, Stage::Downloading | Stage::WaitingExit) =>
            {
                self.view = check(case);
                self.checked = Some(now);
            }
            UpdateOp::Download
                if matches!(
                    current.stage,
                    Stage::Available | Stage::Cancelled | Stage::VerificationFailed
                ) =>
            {
                self.started = Some(now);
                self.view.stage = Stage::Downloading;
                self.view.percent = 0;
            }
            UpdateOp::Cancel if current.stage == Stage::Downloading => {
                self.view.stage = Stage::Cancelled;
                self.started = None;
            }
            _ => return false,
        }
        true
    }
    pub fn visible(&mut self, now: Instant) {
        if self
            .checked
            .is_none_or(|last| now.saturating_duration_since(last) >= Duration::from_secs(86400))
        {
            self.apply(UpdateOp::Check(Scenario::Gitee), now);
        }
    }
}
#[test]
fn dual_sources_auto_cadence_and_integrity_gate() {
    use Origin::*;
    let now = Instant::now();
    let mut u = Updates::default();
    for (case, sources, stage) in [
        (Scenario::Gitee, [New, Skipped], Stage::Available),
        (Scenario::FailOver, [Unreadable, New], Stage::Available),
        (Scenario::NewOnGithub, [Current, New], Stage::Available),
        (Scenario::Current, [Unreadable, Current], Stage::Latest),
        (
            Scenario::Offline,
            [Unreadable, Unreadable],
            Stage::Unavailable,
        ),
    ] {
        assert!(u.apply(UpdateOp::Check(case), now));
        let v = u.view(now);
        assert!(v.valid());
        assert_eq!((v.sources, v.stage), (sources, stage));
    }
    u.visible(now + Duration::from_secs(86399));
    assert_eq!(u.view.stage, Stage::Unavailable);
    u.visible(now + Duration::from_secs(86400));
    assert_eq!(u.view.stage, Stage::Available);
    assert!(u.apply(UpdateOp::Check(Scenario::BadPackage), now));
    assert!(u.apply(UpdateOp::Download, now));
    assert_eq!(u.view(now + Duration::from_secs(6)).percent, 50);
    assert!(u.apply(UpdateOp::Cancel, now + Duration::from_secs(6)));
    assert_eq!(
        u.view(now + Duration::from_secs(25)).stage,
        Stage::Cancelled
    );
    assert!(u.apply(UpdateOp::Download, now));
    assert_eq!(
        u.view(now + Duration::from_secs(12)).stage,
        Stage::VerificationFailed
    );
}

#[test]
fn verified_download_waits_for_exit_and_rejects_replay() {
    let mut u = Updates::default();
    let now = Instant::now();
    assert!(!u.apply(UpdateOp::Download, now));
    assert!(u.apply(UpdateOp::Check(Scenario::Gitee), now));
    assert!(u.apply(UpdateOp::Download, now));
    let end = now + Duration::from_secs(12);
    assert_eq!(u.view(end).stage, Stage::WaitingExit);
    assert!(!u.apply(UpdateOp::Cancel, end));
    assert!(!u.apply(UpdateOp::Download, end));
    assert!(u.view(end).valid())
}
