use super::*;
use openme_core_domain::resident::{ModeKey, Press, SettingsNavigation};
use osd::Message;
use tray::{Event, Tray};
pub(super) struct DesktopState {
    pub tray: Tray,
    settings: SettingsNavigation,
    pub(super) busy: bool,
    failed: bool,
    shutdown_sent: bool,
    caps: bool,
    key: ModeKey,
    start: Instant,
}
impl DesktopState {
    pub fn start(ns: &Namespace, s: &Snapshot, caps_hook: bool) -> Result<Self> {
        Ok(Self {
            tray: Tray::start(ns.tag(), s, caps_hook)?,
            settings: SettingsNavigation::default(),
            busy: false,
            failed: false,
            shutdown_sent: false,
            caps: false,
            key: ModeKey::default(),
            start: Instant::now(),
        })
    }
    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
    fn update(&self, s: &Snapshot, notice: Option<Message>) {
        self.tray.update(s, notice, self.busy, self.failed);
    }
    pub fn changed(&self, old: &Snapshot, s: &Snapshot, test: bool) {
        if old != s || test {
            self.update(s, notice(old, s, test))
        }
    }
    pub fn finish(&mut self, s: &Snapshot, ok: bool) {
        self.busy = false;
        self.failed = !ok;
        self.update(s, None);
    }
    pub fn detached(&mut self, s: &Snapshot) {
        self.settings.cancel();
        if self.busy {
            self.finish(s, false)
        } else {
            self.update(s, None)
        }
    }
}
fn notice(old: &Snapshot, s: &Snapshot, test: bool) -> Option<Message> {
    if !s.toggles[5] {
        return None;
    }
    if test {
        return Some(Message::feature("caps_lock", true));
    }
    if old.last_trial != s.last_trial {
        if let Some((_, end)) = s.last_trial {
            let label = if end == TrialEnd::Kept {
                "屏幕刷新率"
            } else {
                "已恢复刷新率"
            };
            return Some(Message::display(format!("{label} · {} Hz", s.refresh)));
        }
    }
    if s.mode != old.mode
        || (s.mode == 3
            && (old.prefs.tuning != s.prefs.tuning
                || old.custom.applied.as_ref().map(|p| &p.id)
                    != s.custom.applied.as_ref().map(|p| &p.id)))
    {
        return Some(Message::mode(s.mode as u8 + 1));
    }
    if old.brightness != s.brightness {
        return Some(Message::display(format!("屏幕亮度 · {}%", s.brightness)));
    }
    for (i, key) in [
        (0, "touchpad"),
        (1, "win_key"),
        (2, "fn_lock"),
        (3, "camera"),
        (4, "mic"),
        (6, "fan_boost"),
        (7, "keep_awake"),
    ] {
        if old.toggles[i] != s.toggles[i] {
            return Some(Message::feature(key, s.toggles[i]));
        }
    }
    None
}
impl Resident {
    pub(super) fn activate_local(&mut self, action: Activation, s: &Snapshot) -> Result<()> {
        if self.stop {
            return Err("stopping".into());
        }
        match action {
            Activation::Stop => {
                self.stop = true;
                self.queued = None;
                self.desktop.settings.cancel();
            }
            Activation::Caps => {
                self.desktop.caps ^= true;
                self.desktop
                    .update(s, Some(Message::feature("caps_lock", self.desktop.caps)));
            }
            Activation::ModeKey => {
                let d = &mut self.desktop;
                let press = d.key.press(d.key.generation(), d.now());
                self.audit
                    .log(json!({"event":"simulated_key","state":format!("{press:?}")}));
                if press == Press::Obsolete {
                    return Err("obsolete input".into());
                }
            }
            _ => {
                self.seq.0 = self.seq.0.checked_add(1).ok_or("wake overflow")?;
                self.queued = action.target(s.options);
            }
        }
        Ok(())
    }
    pub(super) fn route(
        &mut self,
        host: &mut SimHost,
        mut pipe: Option<(&mut Pipe, OperationLease)>,
        tray: bool,
    ) -> Result<()> {
        let mut quick = None;
        if tray {
            for event in self.desktop.tray.drain()? {
                if self.stop {
                    break;
                }
                match event {
                    Event::Settings => {
                        if let Some(wake) = self.desktop.settings.request(false) {
                            self.activate_local(wake, host.current())?;
                        }
                    }
                    Event::Open(action) => self.activate_local(action, host.current())?,
                    Event::Run(action) if !self.desktop.busy && quick.is_none() => {
                        quick = Some(action)
                    }
                    Event::Run(_) => (),
                }
            }
        }
        if let Some((p, lease)) = &mut pipe {
            if self.stop && !self.desktop.shutdown_sent {
                p.write(&Wire::Desktop(Desktop::Shutdown).bytes(*lease)?)?;
                self.desktop.shutdown_sent = true;
            }
            if let Some(target) = self.queued.take() {
                host.visible();
                p.write(
                    &Wire::Wake {
                        target,
                        sequence: self.seq,
                    }
                    .bytes(*lease)?,
                )?;
            }
            if let Some(event) = self.desktop.settings.take(!self.stop, self.desktop.busy) {
                p.write(&Wire::Desktop(event).bytes(*lease)?)?;
            }
        }
        let d = &mut self.desktop;
        if self.stop || d.busy {
            return Ok(());
        }
        if quick.is_none() {
            quick = d
                .key
                .take(d.key.generation(), d.now(), host.current().mode, [true; 3]);
        }
        if let Some(q) = quick {
            let s = host.current();
            if q.command(s).is_err() {
                d.finish(s, false);
                return Ok(());
            }
            if let Some((p, lease)) = pipe {
                d.busy = true;
                d.failed = false;
                d.update(s, None);
                p.write(&Wire::Desktop(Desktop::Run(q)).bytes(lease)?)?;
            } else {
                let old = s.clone();
                let result = host.idle_action(q);
                let ok = result.as_ref().is_ok_and(|r| {
                    r.outcome.accepted()
                        && !r
                            .result_facts
                            .as_ref()
                            .is_some_and(|f| f.persistence.state == 4 || f.warning.is_some())
                });
                d.failed = !ok;
                d.update(host.current(), notice(&old, host.current(), false));
                self.audit.log(json!({"event":"idle_action","action":format!("{q:?}"),"confirmed":ok,"mode":host.current().mode,"revision":host.current().revision}));
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notification_requires_confirmed_change_or_explicit_test() {
        let s = SimHost::isolated(
            0,
            OperationLease {
                generation: SessionGeneration(1),
                serial: 1,
            },
        )
        .unwrap()
        .current()
        .clone();
        assert!(notice(&s, &s, false).is_none());
        let test = notice(&s, &s, true).unwrap();
        assert_eq!(test.icon, Message::feature("caps_lock", true).icon);
        assert_eq!(test.text, "Caps已锁定");
        let mut bright = s.clone();
        bright.brightness = if s.brightness == 60 { 61 } else { 60 };
        let msg = notice(&s, &bright, false).unwrap();
        assert!(msg.text.contains("屏幕亮度"));
        assert_eq!(msg.icon, Message::display(String::new()).icon);
        for i in [0, 1, 2, 3, 4, 6, 7] {
            assert!(notice(&s, &Command::Toggle(i).apply(&s).unwrap(), false).is_some());
        }
        assert!(notice(&s, &Command::Toggle(5).apply(&s).unwrap(), true).is_none());
        let mut v = s.clone();
        v.last_trial = Some((2, TrialEnd::Expired));
        assert!(notice(&s, &v, false).unwrap().text.contains("恢复"));
        v.last_trial = Some((2, TrialEnd::Kept));
        assert!(notice(&s, &v, false).unwrap().text.contains("屏幕刷新率"));
    }
}
