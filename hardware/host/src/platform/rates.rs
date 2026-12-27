//! One resident owns display identity, dynamic changes and the optional battery override.
use hardware_adapter::driver::{Commit, Panel, RateControl};
use openme_core_domain::DisplayUpdate;
use openme_protocol::{panel_info, Checked, PANEL};
use openrevo_readonly::display_read::{monitor_instance, read_mode, wide, PanelRead};
use std::time::{Duration, Instant};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HWND, LUID},
        Graphics::Gdi::*,
    },
};

#[derive(Clone, PartialEq, Debug)]
struct Identity {
    device: String,
    path: String,
    instance: String,
    source: LUID,
    target: LUID,
    width: u32,
    height: u32,
    depth: u32,
    orientation: u32,
    flags: u32,
    code: String,
}
#[derive(Clone, PartialEq, Debug)]
struct Reading {
    id: Identity,
    hz: u32,
    rates: Vec<u32>,
}
impl Identity {
    fn matches(&self, m: &DEVMODEW, hz: u32) -> bool {
        m.dmDisplayFrequency == hz
            && m.dmPelsWidth == self.width
            && m.dmPelsHeight == self.height
            && m.dmBitsPerPel == self.depth
            && unsafe { m.Anonymous2.dmDisplayFlags } == self.flags
            && unsafe { m.Anonymous1.Anonymous2.dmDisplayOrientation.0 } == self.orientation
    }
    fn label(&self, generation: u64) -> String {
        let text = format!(
            "lcd:{generation}:{}:{}:{}",
            self.code, self.width, self.height
        );
        if panel_info(&text).is_some() {
            text
        } else {
            format!("lcd:{generation}:-:{}:{}", self.width, self.height)
        }
    }
}
// PanelRead has already checked the active output technology and clone topology.
// Check the PnP identity too, including the fast brightness lookup.
pub(super) fn physical_panel(path: &str, instance: &str, panel: &str) -> bool {
    const VIRTUAL: &[&str] = &[
        "VIRTUAL",
        "PARSEC",
        "IDD",
        "MTT",
        "SUNSHINE",
        "MOONLIGHT",
        "SPACEDESK",
        "DESKREEN",
        "TODESK",
        "SUNLOGIN",
        "ORAY",
        "AMYUNI",
        "CITRIX",
        "VMWARE",
        "VBOX",
        "QXL",
        "DUMMY",
        "HEADLESS",
        "GAMEVIEWER",
        "REMOTE",
        "INDIRECT",
        "MIRACAST",
    ];
    let instance = instance.to_ascii_uppercase();
    let path = path.to_ascii_uppercase();
    let panel = panel.to_ascii_uppercase();
    let Some((model, serial)) = instance
        .strip_prefix("DISPLAY\\")
        .and_then(|s| s.split_once('\\'))
    else {
        return false;
    };
    let interface = path.strip_prefix(r"\\?\").unwrap_or(&path);
    !model.is_empty()
        && !serial.is_empty()
        && (interface.starts_with("DISPLAY#") || interface.starts_with("DISPLAY\\"))
        && [path, instance, panel]
            .iter()
            .all(|s| !s.contains('\0') && !VIRTUAL.iter().any(|word| s.contains(word)))
}

fn prepare_mode(
    id: &Identity,
    mut mode: DEVMODEW,
    current: u32,
    hz: u32,
    flags: CDS_TYPE,
) -> Option<DEVMODEW> {
    if !id.matches(&mode, current) {
        return None;
    }
    mode.dmFields = if flags == CDS_UPDATEREGISTRY && current == hz {
        DM_PELSWIDTH
            | DM_PELSHEIGHT
            | DM_BITSPERPEL
            | DM_DISPLAYORIENTATION
            | DM_DISPLAYFLAGS
            | DM_DISPLAYFREQUENCY
    } else if flags == CDS_TEST || flags == CDS_TYPE(0) {
        DM_DISPLAYFREQUENCY
    } else {
        return None;
    };
    mode.dmDisplayFrequency = hz;
    Some(mode)
}
trait Display {
    fn read(&mut self) -> Option<Reading>;
    fn set(
        &mut self,
        id: &Identity,
        current: u32,
        hz: u32,
        flags: CDS_TYPE,
        deadline: Option<Instant>,
    ) -> bool;
    fn saved(&mut self, id: &Identity, hz: u32) -> bool;
    fn ac(&self) -> Option<bool>;
    fn now(&self) -> Instant {
        Instant::now()
    }
}
struct Windows;
impl Display for Windows {
    fn read(&mut self) -> Option<Reading> {
        // Enumerate once with exact geometry. The upstream convenience list also
        // includes rotated modes and falls back to the current Hz when empty.
        let p = PanelRead::read_with_rates(false).ok()?;
        let instance = monitor_instance(&p.monitor_path)
            .filter(|s| physical_panel(&p.monitor_path, s, &p.panel))?;
        if p.device.is_empty()
            || p.device.contains('\0')
            || p.monitor_path.is_empty()
            || p.monitor_path.contains('\0')
            || p.width > 65535
            || p.height > 65535
        {
            return None;
        }
        let mode = unsafe { read_mode(&p.device, ENUM_CURRENT_SETTINGS) }.ok()?;
        let id = Identity {
            device: p.device,
            path: p.monitor_path.to_ascii_uppercase(),
            instance: instance.to_ascii_uppercase(),
            source: p.source_adapter,
            target: p.target_adapter,
            width: p.width,
            height: p.height,
            depth: mode.dmBitsPerPel,
            orientation: unsafe { mode.Anonymous1.Anonymous2.dmDisplayOrientation.0 },
            flags: unsafe { mode.Anonymous2.dmDisplayFlags },
            code: p.panel.to_ascii_uppercase(),
        };
        if !id.matches(&mode, p.hertz) {
            return None;
        }
        let mut rates = Vec::new();
        for index in 0..=1024 {
            let Ok(m) = (unsafe { read_mode(&id.device, ENUM_DISPLAY_SETTINGS_MODE(index)) })
            else {
                break;
            };
            if index == 1024 {
                rates.clear();
                break;
            }
            if id.matches(&m, m.dmDisplayFrequency) {
                rates.push(m.dmDisplayFrequency);
            }
        }
        Some(Reading {
            id,
            hz: p.hertz,
            rates,
        })
    }
    fn set(
        &mut self,
        id: &Identity,
        current: u32,
        hz: u32,
        flags: CDS_TYPE,
        deadline: Option<Instant>,
    ) -> bool {
        let device = wide(&id.device);
        let Some(mode) = unsafe { read_mode(&id.device, ENUM_CURRENT_SETTINGS) }
            .ok()
            .and_then(|m| prepare_mode(id, m, current, hz, flags))
        else {
            return false;
        };
        if deadline.is_some_and(|end| Instant::now() >= end) {
            return false;
        }
        unsafe {
            ChangeDisplaySettingsExW(
                PCWSTR(device.as_ptr()),
                Some(&mode),
                HWND::default(),
                flags,
                None,
            ) == DISP_CHANGE_SUCCESSFUL
        }
    }
    fn saved(&mut self, id: &Identity, hz: u32) -> bool {
        unsafe { read_mode(&id.device, ENUM_REGISTRY_SETTINGS) }.is_ok_and(|m| id.matches(&m, hz))
    }
    fn ac(&self) -> Option<bool> {
        super::online()
    }
}
#[derive(Default)]
struct Policy {
    restore: Option<(Panel, u32)>,
    manual: Option<(String, Option<bool>)>,
    evaluated: Option<(bool, bool)>,
    last: Option<(bool, Instant)>,
}
struct Rates<D> {
    os: D,
    identity: Option<Identity>,
    generation: u64,
    policy: Policy,
}
impl<D: Display> Rates<D> {
    fn new(os: D) -> Self {
        Self {
            os,
            identity: None,
            generation: 0,
            policy: Policy::default(),
        }
    }
    fn observe(&mut self) -> Option<Panel> {
        let Some(mut read) = self.os.read() else {
            self.policy.restore = None;
            self.identity = None;
            return None;
        };
        if self.identity.as_ref() != Some(&read.id) {
            self.generation = self.generation.checked_add(1)?;
            self.identity = Some(read.id.clone());
        }
        read.rates
            .retain(|&n| u16::try_from(n).is_ok_and(openme_protocol::valid_hz));
        read.rates.sort_unstable();
        read.rates.dedup();
        if read.rates.len() > openme_protocol::MAX_PANEL_RATES {
            read.rates.clear();
        }
        let panel = Panel {
            name: read.id.label(self.generation),
            hz: read.hz,
            rates: read.rates,
        };
        if self
            .policy
            .restore
            .as_ref()
            .is_some_and(|(old, _)| old.name != panel.name || old.rates != panel.rates)
        {
            self.policy.restore = None;
        }
        Some(panel)
    }
    fn test(&mut self, p: &Panel, hz: u32) -> Option<Identity> {
        if !openme_protocol::switchable(p.observed_hz(), &p.choices())
            || !p.rates.contains(&hz)
            || self.observe().as_ref() != Some(p)
        {
            return None;
        }
        let key = self.identity.clone()?;
        if !self.os.set(&key, p.hz, hz, CDS_TEST, None) || self.observe().as_ref() != Some(p) {
            return None;
        }
        Some(key)
    }
    fn dynamic(&mut self, p: &Panel, hz: u32, ac: Option<bool>) -> Checked<bool> {
        let Some(key) = self.test(p, hz) else {
            return Ok(false);
        };
        if p.hz == hz || (ac.is_some() && self.os.ac() != ac) {
            return Ok(false);
        }
        let ok = self.os.set(&key, p.hz, hz, CDS_TYPE(0), None);
        let after = self.observe().ok_or("physical display result unknown")?;
        if after == *p && !ok {
            return Ok(false);
        }
        if !ok || after.name != p.name || after.hz != hz || after.rates != p.rates {
            return Err("physical display result unknown");
        }
        Ok(true)
    }
    fn project(&mut self, low: bool) -> Checked<DisplayUpdate> {
        let mut result = DisplayUpdate {
            display: PANEL.into(),
            hz: 0,
            rates: vec![],
            retry: None,
        };
        let Some(mut panel) = self.observe() else {
            // Losing the panel cannot arm a fresh DC override on a replacement.
            return Ok(result);
        };
        result.display = panel.name.clone();
        result.hz = panel.observed_hz();
        result.rates = panel.choices();
        if self
            .policy
            .restore
            .as_ref()
            .is_some_and(|(old, previous)| *old != panel || !panel.rates.contains(previous))
        {
            self.policy.restore = None;
        }
        let Some(ac) = self.os.ac() else {
            return Ok(result);
        };
        let state = (low, ac);
        if self.policy.manual.take().is_some_and(|(name, supply)| {
            name == panel.name && supply.is_none_or(|value| value == ac)
        }) {
            self.policy.evaluated = Some(state);
            return Ok(result);
        }
        // A new panel, changed mode list or external switch is observation only.
        // Only a supply or preference transition can arm another write.
        if self.policy.evaluated == Some(state) {
            return Ok(result);
        }
        let down = low && !ac;
        let target = if down {
            openme_protocol::low_target(result.hz, &result.rates).map(u32::from)
        } else {
            self.policy.restore.as_ref().map(|(_, hz)| *hz)
        };
        if let Some(hz) = target.filter(|_| result.hz != 0) {
            let now = self.os.now();
            if let Some((last, at)) = self.policy.last {
                let due = at + Duration::from_secs(10);
                if last == ac && now < due {
                    result.retry = Some(due);
                    return Ok(result);
                }
            }
            self.policy.last = Some((ac, now));
            if self.dynamic(&panel, hz, Some(ac))? {
                let original = panel.hz;
                panel.hz = hz;
                self.policy.restore = down.then(|| (panel.clone(), original));
                result.hz = hz as u16;
            } else {
                eprintln!("自动刷新率切换未通过，未重试");
                if self.observe().as_ref() != Some(&panel) {
                    result.display = PANEL.into();
                    result.hz = 0;
                    result.rates.clear();
                }
            }
        }
        self.policy.evaluated = Some(state);
        Ok(result)
    }
}
impl<D: Display> RateControl for Rates<D> {
    fn clear_policy(&mut self) {
        self.policy = Policy::default();
    }
    fn panel(&mut self) -> Option<Panel> {
        self.observe()
    }
    fn change(&mut self, p: &Panel, hz: u32) -> Checked<bool> {
        self.dynamic(p, hz, None)
    }
    fn keep(&mut self, p: &Panel, due: Instant) -> Commit {
        if self.os.now() >= due {
            return Commit::Late;
        }
        let key = self.test(p, p.hz);
        if self.os.now() >= due {
            return Commit::Late;
        }
        let Some(key) = key else {
            return Commit::Unconfirmed;
        };
        let ok = self.os.set(&key, p.hz, p.hz, CDS_UPDATEREGISTRY, Some(due));
        let saved = self.os.saved(&key, p.hz);
        let active = self.observe();
        if ok && saved && active.as_ref() == Some(p) {
            self.policy.restore = None;
            self.policy.manual = Some((p.name.clone(), self.os.ac()));
            Commit::Saved
        } else {
            Commit::Unconfirmed
        }
    }
    fn evaluate(&mut self, low: bool) -> Checked<DisplayUpdate> {
        self.project(low)
    }
}
pub(super) fn initial() -> (Box<dyn RateControl>, DisplayUpdate) {
    let mut rates = Rates::new(Windows);
    let mut update = DisplayUpdate {
        display: PANEL.into(),
        hz: 0,
        rates: vec![],
        retry: None,
    };
    if let Some(p) = rates.observe() {
        update.hz = p.observed_hz();
        update.rates = p.choices();
        update.display = p.name;
    }
    (Box::new(rates), update)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake {
        state: Reading,
        at: Instant,
        ac: Option<bool>,
        log: Vec<CDS_TYPE>,
        fault: &'static str,
    }
    fn make(fault: &'static str) -> Rates<Fake> {
        let id = Identity {
            device: "display".into(),
            path: "path".into(),
            instance: "instance".into(),
            source: LUID::default(),
            target: LUID::default(),
            width: 2560,
            height: 1600,
            depth: 32,
            orientation: 0,
            flags: 0,
            code: "BOE0A1F".into(),
        };
        Rates::new(Fake {
            state: Reading {
                id,
                hz: 165,
                rates: vec![60, 165],
            },
            at: Instant::now(),
            ac: Some(false),
            log: vec![],
            fault,
        })
    }
    impl Display for Fake {
        fn now(&self) -> Instant {
            self.at
        }
        fn ac(&self) -> Option<bool> {
            self.ac
        }
        fn read(&mut self) -> Option<Reading> {
            (self.fault != "missing").then(|| self.state.clone())
        }
        fn set(
            &mut self,
            id: &Identity,
            current: u32,
            hz: u32,
            flags: CDS_TYPE,
            _: Option<Instant>,
        ) -> bool {
            assert_eq!(current, self.state.hz);
            assert_eq!(id, &self.state.id);
            self.log.push(flags);
            if flags == CDS_TEST {
                if self.fault == "list" {
                    self.state.rates.push(240);
                }
                if self.fault == "swap" {
                    self.state.id.instance.push('2')
                }
                if self.fault == "power" {
                    self.ac = Some(true)
                }
                if self.fault == "late" {
                    self.at += Duration::from_secs(1)
                }
                return self.fault != "test";
            }
            if flags == CDS_TYPE(0) {
                if self.fault != "mismatch" {
                    self.state.hz = hz;
                }
            } else {
                assert_eq!(flags, CDS_UPDATEREGISTRY);
                assert_eq!(hz, current);
                if self.fault == "save" {
                    return false;
                }
                if self.fault == "active" {
                    self.state.hz = 60;
                }
            }
            true
        }
        fn saved(&mut self, _: &Identity, _: u32) -> bool {
            self.fault != "registry"
        }
    }
    #[test]
    fn physical_identity_requires_display_bus_and_rejects_virtual_markers() {
        for model in [
            "BOE0A1F", "CSO1604", "AUO9999", "LGD1234", "SDC1234", "CMN1234", "SHP1234",
        ] {
            let path = format!(r"\\?\DISPLAY#{model}#4&abc&0&UID123#{{guid}}");
            let instance = format!(r"display\{model}\4&abc&0&UID123");
            assert!(physical_panel(&path, &instance, model));
            for prefix in ["ROOT", "SWD", "USB"] {
                assert!(!physical_panel(
                    &path,
                    &instance.replace("display", prefix),
                    model
                ));
                assert!(!physical_panel(
                    &path.replace("DISPLAY", prefix),
                    &instance,
                    model
                ));
            }
            for word in [
                "virtual",
                "Parsec",
                "Idd",
                "MTT",
                "sunshine",
                "Moonlight",
                "SpaceDesk",
                "deskreen",
                "ToDesk",
                "sunlogin",
                "Oray",
                "amyuni",
                "Citrix",
                "VMware",
                "VBOX",
                "qxl",
                "Dummy",
                "headless",
                "GameViewer",
                "remote",
                "indirect",
                "miracast",
            ] {
                assert!(!physical_panel(&format!("{path}#{word}"), &instance, model));
                assert!(!physical_panel(&path, &format!("{instance}{word}"), model));
                assert!(!physical_panel(&path, &instance, word));
            }
        }
    }
    #[test]
    fn full_current_mode_is_preserved_and_rechecked_for_each_operation() {
        let mut id = make("").os.state.id;
        id.flags = 2;
        id.orientation = 1;
        let mut live = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            dmPelsWidth: 2560,
            dmPelsHeight: 1600,
            dmBitsPerPel: 32,
            dmDisplayFrequency: 165,
            dmSpecVersion: 0x401,
            ..Default::default()
        };
        live.Anonymous2.dmDisplayFlags = 2;
        live.Anonymous1.Anonymous2.dmDisplayOrientation = DMDO_90;
        for flag in [CDS_TEST, CDS_TYPE(0)] {
            let m = prepare_mode(&id, live, 165, 60, flag).unwrap();
            assert_eq!(m.dmFields, DM_DISPLAYFREQUENCY);
            assert_eq!(m.dmSpecVersion, 0x401);
            assert!(id.matches(&m, 60));
        }
        let m = prepare_mode(&id, live, 165, 165, CDS_UPDATEREGISTRY).unwrap();
        assert!(id.matches(&m, 165));
        assert_eq!(
            m.dmFields,
            DM_PELSWIDTH
                | DM_PELSHEIGHT
                | DM_BITSPERPEL
                | DM_DISPLAYORIENTATION
                | DM_DISPLAYFLAGS
                | DM_DISPLAYFREQUENCY
        );
        assert!(prepare_mode(&id, live, 165, 60, CDS_UPDATEREGISTRY).is_none());
        assert!(prepare_mode(&id, live, 60, 165, CDS_TEST).is_none());
        for i in 0..5 {
            let mut changed = id.clone();
            match i {
                0 => changed.width += 1,
                1 => changed.height += 1,
                2 => changed.depth = 24,
                3 => changed.orientation = 0,
                _ => changed.flags = 0,
            }
            assert!(prepare_mode(&changed, live, 165, 165, CDS_UPDATEREGISTRY).is_none());
        }
    }
    #[test]
    fn distinct_dynamic_and_registry_operations() {
        let mut r = make("");
        let p = r.observe().unwrap();
        assert_eq!(p.name, "lcd:1:BOE0A1F:2560:1600");
        assert!(r.change(&p, 60).unwrap());
        let next = r.observe().unwrap();
        assert_eq!(
            r.keep(&next, r.os.at + Duration::from_secs(15)),
            Commit::Saved
        );
        assert_eq!(
            r.os.log,
            [CDS_TEST, CDS_TYPE(0), CDS_TEST, CDS_UPDATEREGISTRY]
        );
    }
    #[test]
    fn same_model_swap_and_test_failure_prevent_writes() {
        for fault in ["swap", "test", "list"] {
            let mut r = make(fault);
            let p = r.observe().unwrap();
            assert!(!r.change(&p, 60).unwrap());
            assert_eq!(r.os.log, [CDS_TEST]);
        }
        let mut r = make("mismatch");
        let p = r.observe().unwrap();
        assert!(r.change(&p, 60).is_err());
        assert_eq!(r.os.log.len(), 2);
    }
    #[test]
    fn keep_rechecks_clock_and_both_modes() {
        for fault in ["late", "test", "save", "registry", "active"] {
            let mut r = make(fault);
            let p = r.observe().unwrap();
            assert_eq!(r.keep(&p, r.os.at), Commit::Late);
            assert!(r.os.log.is_empty());
            let v = r.keep(&p, r.os.at + Duration::from_secs(1));
            assert_eq!(
                v,
                if fault == "late" {
                    Commit::Late
                } else {
                    Commit::Unconfirmed
                }
            );
            assert_eq!(
                r.os.log.len(),
                if matches!(fault, "test" | "late") {
                    1
                } else {
                    2
                }
            );
        }
    }
    #[test]
    fn manual_confirmation_wins_even_if_supply_changed_during_trial() {
        let mut r = make("");
        let p = r.observe().unwrap();
        assert_eq!(r.keep(&p, r.os.at + Duration::from_secs(2)), Commit::Saved);
        assert_eq!(r.project(true).unwrap().hz, 165);
        assert_eq!(r.project(true).unwrap().hz, 165);
        assert_eq!(r.os.log.len(), 2);
        r.os.ac = Some(true);
        r.project(true).unwrap();
        r.os.ac = Some(false);
        assert_eq!(r.project(true).unwrap().hz, 60);
    }
    #[test]
    fn automatic_override_tracks_only_its_own_changes() {
        let mut r = make("");
        assert_eq!(r.project(true).unwrap().hz, 60);
        assert!(r.policy.restore.is_some());
        let due = r.project(false).unwrap().retry.unwrap();
        assert_eq!(due, r.os.at + Duration::from_secs(10));
        r.os.at = due;
        assert_eq!(r.project(false).unwrap().hz, 165);
        assert!(r.policy.restore.is_none());
        r.os.at += Duration::from_secs(10);
        assert_eq!(r.project(true).unwrap().hz, 60);
        r.os.ac = Some(true);
        assert_eq!(r.project(true).unwrap().hz, 165);
        assert!(r.os.log.iter().all(|f| *f == CDS_TEST || *f == CDS_TYPE(0)));
        r.os.ac = Some(false);
        assert_eq!(r.project(true).unwrap().hz, 60);
        r.os.state.hz = 165;
        assert_eq!(r.project(true).unwrap().hz, 165);
        assert!(r.policy.restore.is_none());
    }
    #[test]
    fn q74d_observed_rates_and_automatic_restore() {
        for hz in [120, 144, 165, 240, 1000] {
            let mut r = make("");
            r.os.state.hz = hz;
            r.os.state.rates = vec![hz, 60, 60, 1, 24, 48, 1001];
            let low = r.project(true).unwrap();
            assert_eq!(low.rates, [24, 48, 60, hz as u16]);
            assert_eq!(low.hz, 48);
            r.os.ac = Some(true);
            assert_eq!(r.project(true).unwrap().hz, hz as u16);
            assert_eq!(r.os.log, [CDS_TEST, CDS_TYPE(0), CDS_TEST, CDS_TYPE(0)]);
        }
        for rates in [vec![], vec![24, 165], vec![60, 144], (150..=166).collect()] {
            let mut r = make("");
            r.os.state.rates = rates;
            let v = r.project(true).unwrap();
            assert_eq!(v.hz, 165);
            assert!(v.rates.len() <= 16 && r.os.log.is_empty());
        }
    }
    #[test]
    fn q74d_new_panel_on_battery_waits_for_a_policy_transition() {
        let mut r = make("");
        assert_eq!(r.project(true).unwrap().hz, 60);
        r.os.state.id.target.LowPart += 1;
        r.os.state.hz = 165;
        r.os.at += Duration::from_secs(11);
        assert_eq!(r.project(true).unwrap().hz, 165);
        assert!(r.policy.restore.is_none());
        r.os.fault = "missing";
        assert_eq!(r.project(true).unwrap().hz, 0);
        r.os.fault = "";
        assert_eq!(r.project(true).unwrap().hz, 165);
        r.os.ac = Some(true);
        assert_eq!(r.project(true).unwrap().hz, 165);
        assert_eq!(r.os.log.len(), 2);
        r.os.ac = Some(false);
        assert_eq!(r.project(true).unwrap().hz, 60);
    }
    #[test]
    fn q74d_never_restore_on_capability_or_manual_change() {
        for kind in 0..4 {
            let mut r = make("");
            r.os.state.rates.push(240);
            assert_eq!(r.project(true).unwrap().hz, 60);
            match kind {
                0 => r.os.state.rates.push(144),
                1 => r.os.state.hz = 240,
                2 => r.clear_policy(),
                _ => {
                    r.os.state.rates.remove(1);
                }
            }
            r.os.ac = Some(true);
            let hz = r.os.state.hz;
            assert_eq!(r.project(true).unwrap().hz, hz as u16);
            assert!(r.policy.restore.is_none());
            assert_eq!(r.os.log.len(), 2);
        }
    }
    #[test]
    fn unavailable_or_external_changes_never_trigger_a_guessed_restore() {
        for state in ["missing", "power", "unknown", "single", "low"] {
            let mut r = make(state);
            match state {
                "unknown" => r.os.ac = None,
                "single" => r.os.state.rates = vec![165],
                "low" => r.os.state.hz = 60,
                _ => (),
            }
            let v = r.project(true).unwrap();
            if state == "single" {
                assert_eq!(v.hz, 165);
                assert_eq!(v.rates, [165]);
            }
            if state == "missing" {
                assert_eq!(v.hz, 0);
            }
            r.os.ac = Some(true);
            r.project(true).unwrap();
            assert!(r.policy.restore.is_none() && r.os.log.iter().all(|f| *f == CDS_TEST));
        }
        let mut r = make("");
        r.project(true).unwrap();
        r.os.state.id.target.LowPart += 1;
        r.os.ac = Some(true);
        assert_eq!(r.project(true).unwrap().hz, 60);
        assert!(r.policy.restore.is_none());
    }
}
