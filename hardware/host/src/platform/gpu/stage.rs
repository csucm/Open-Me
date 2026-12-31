//! Serialized firmware staging and verified integrated/hybrid runtime transitions.
use super::*;
use std::sync::atomic::{AtomicU8, Ordering};
const SETTLE: Duration = Duration::from_millis(800);
const RESERVE: Duration = Duration::from_millis(1100);
const FRESH: Duration = Duration::from_secs(60);

const SUPPORT: u64 = 0x30000000003;
const STATE: u64 = 0x30000000002;
const HOT_RESERVE: Duration = Duration::from_millis(1900);

#[derive(Debug, Clone, Copy)]
pub(super) struct Grant {
    kind: Cpu,
    unlocked: bool,
    name: &'static str,
    pub(super) size: usize,
    ap: u8,
    support: u8,
    state: u8,
    // Exact observations for the two-mode UniWill firmware. These aren't
    // valid runtime selectors and must never enable a hot path.
    cold_pair: Option<(Option<u64>, Option<u64>)>,
}
impl Grant {
    pub(super) fn for_device(
        id: &SystemInfoSnapshot,
        control: [u8; 4],
        name: &'static str,
        h: Header,
        support: Option<u64>,
        state: Option<u64>,
        panel: &Topology,
    ) -> Option<Self> {
        let kind = cpu(&id.cpu_name)?;
        // Called only after live native-EC and dual topology observations.
        // AP=0 gives no generation evidence. Restrict it to two independently
        // decoded cold targets; an absent ACPI result stays absent at recheck.
        if !hardware_adapter::board::family::accepts_presets(id, control, h.size) {
            return None;
        }
        let selected = decode(kind, h)?;
        let running = observed_route(panel, kind, support, state, true, Some(selected))?;
        if h.ap != Some(0) {
            return Self::new(kind, name, h, support, state);
        }
        if name != "UniWillVariable"
            || acpi_pair(support, state).is_some()
            || selected == Route::Integrated
            || running == Route::Integrated
        {
            return None;
        }
        Some(Self {
            kind,
            name,
            size: h.size,
            ap: 0,
            unlocked: false,
            support: 0,
            state: 0,
            cold_pair: Some((support, state)),
        })
    }

    pub(super) fn new(
        kind: Cpu,
        name: &'static str,
        h: Header,
        support: Option<u64>,
        state: Option<u64>,
    ) -> Option<Self> {
        let (support, state) = acpi_pair(support, state).unwrap_or_default();
        if !matches!(name, "OemMagicVariable" | "UniWillVariable") || !h.known_ap() {
            return None;
        }
        decode(kind, h)?;
        Some(Self {
            kind,
            unlocked: false,
            name,
            size: h.size,
            ap: h.ap?,
            support,
            state,
            cold_pair: None,
        })
    }
    pub(super) fn capabilities(self) -> GpuSwitch {
        if self.kind == Cpu::Dual && self.cold_pair.is_none() {
            return GpuSwitch::soft(self.unlocked, self.support == 0x55);
        }
        let writable = if self.kind.integrated() && self.cold_pair.is_none() {
            7
        } else {
            GpuSwitch::COLD_HD
        };
        let paths = if writable == 7 && self.support == 0x55 {
            GpuSwitch::HYBRID
        } else {
            0
        };
        GpuSwitch {
            writable,
            igpu_lock: if writable == 7 {
                IgpuLock::None
            } else {
                IgpuLock::Hard
            },
            paths,
            ..Default::default()
        }
    }
    fn door(self) -> bool {
        self.name == "OemMagicVariable" || self.ap >= 25
    }
}

pub(super) struct Permission {
    pub(super) grant: Grant,
    observed: Instant,
    pub(super) stale: bool,
    topology: Topology,
    running: Route,
}
impl Permission {
    pub(super) fn restore(&mut self, read: impl FnOnce() -> bool) -> bool {
        self.grant.unlocked =
            self.grant.kind == Cpu::Dual && self.grant.cold_pair.is_none() && read();
        self.grant.unlocked
    }
    pub(super) fn persist(&mut self, enable: bool, save: impl FnOnce() -> bool) -> Save {
        if self.grant.kind != Cpu::Dual
            || self.grant.cold_pair.is_some()
            || self.grant.unlocked == enable
        {
            return Save::Blocked;
        }
        if !save() {
            return Save::Failed;
        }
        self.grant.unlocked = enable;
        self.stale = true;
        Save::Saved
    }
    pub(super) fn capabilities(&self) -> GpuSwitch {
        self.grant.capabilities()
    }
    pub(super) fn new(topology: Topology, running: Route, grant: Grant) -> Self {
        Self {
            grant,
            observed: Instant::now(),
            stale: false,
            topology,
            running,
        }
    }
    // A tuning check cannot promote a panel-only observation to a route.
    pub(super) fn confirms_shared_panel(
        &self,
        panel: &Topology,
        support: Option<u64>,
        state: Option<u64>,
    ) -> bool {
        !self.stale
            && self.running == Route::Discrete
            && self.topology.stable_route(panel)
            && self
                .grant
                .cold_pair
                .is_none_or(|pair| pair == (support, state))
            && acpi_pair(support, state).unwrap_or_default()
                == (self.grant.support, self.grant.state)
    }
    // Age controls the cost of admission, never the lifetime of the UI grant.
    fn verify(
        &mut self,
        actual: &Topology,
        run: Route,
        ready: impl Fn() -> bool,
        mut query: impl FnMut(u64) -> Option<u64>,
        recheck: impl FnOnce() -> Checked<Topology>,
    ) -> Checked<bool> {
        if let Source::Indeterminate(reason) = actual.source {
            return Err(reason);
        }
        if run != self.running {
            return Err("running_mismatch");
        }
        if !ready() {
            return Err("cancelled_or_budget");
        }
        if actual.nvidia_with_peer() && !actual.stable_route(&self.topology) {
            return Err("topology_changed");
        }
        if actual.consistent(&self.topology) {
            // Both cold state bytes can resolve to Integrated on the same PCI topology.
            // Verify the exact pair before leaving that route, even with a fresh sample.
            let cold_exit = run == Route::Integrated && self.grant.support == 0xaa;
            if self.grant.support != 0
                && !actual.nvidia_with_peer()
                && !cold_exit
                && !self.stale
                && self.observed.elapsed() < FRESH
            {
                return Ok(false);
            }
        } else if actual.nv != self.topology.nv
            || actual.other != self.topology.other
            || !matches!(
                (&self.topology.source, &actual.source),
                (Source::Physical(_), Source::NoActivePanel)
                    | (Source::NoActivePanel, Source::Physical(_))
            )
        {
            return Err("topology_changed");
        }
        if self.grant.support == 0 {
            if !ready() || !matches!(actual.source, Source::Physical(_)) {
                return Err("topology_changed");
            }
            let support = query(SUPPORT);
            if !ready() {
                return Err("cancelled_or_budget");
            }
            let state = query(STATE);
            if !ready()
                || self
                    .grant
                    .cold_pair
                    .is_some_and(|(a, b)| support != a || state != b)
                || !actual.stable_route(&recheck()?)
                || resolve(actual, self.grant.kind, support, state, true) != Some(run)
            {
                return Err("running_mismatch");
            }
            *self = Self::new(actual.clone(), run, self.grant);
            return Ok(true);
        }
        // Bound each query separately. A single slow query can exhaust the reserve.
        let mut check = |code, expected| {
            if !ready() {
                return Err("cancelled_or_budget");
            }
            query(code)
                .filter(|v| *v as u8 == expected)
                .ok_or("acpi_unconfirmed")
        };
        let support = check(SUPPORT, self.grant.support)?;
        let state = check(STATE, self.grant.state)?;
        if !ready() {
            return Err("cancelled_or_budget");
        }
        let after = recheck()?;
        if !actual.stable_route(&after) {
            return Err("topology_changed");
        }
        if !ready() {
            return Err("cancelled_or_budget");
        }
        if resolve(actual, self.grant.kind, Some(support), Some(state), true) != Some(run) {
            return Err("running_mismatch");
        }
        *self = Self::new(actual.clone(), run, self.grant);
        Ok(true)
    }
}
// Each write claims its own phase. Cancellation blocks the next call without
// detaching the worker or skipping readback of an already-issued write.
// 0 fresh, 1 cancelled, 2 inspecting, 3 admitted, 4 door opened, 5 runtime.
#[derive(Default)]
pub(super) struct Gate(AtomicU8);
impl Gate {
    pub(super) fn cancel(&self) {
        // No subsequent write may start. Already issued calls must drain.
        self.0.store(1, Ordering::Release);
    }
    fn advance(&self, from: u8, to: u8, end: Instant, reserve: Duration) -> bool {
        self.0
            .compare_exchange(from, to, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            && end.saturating_duration_since(Instant::now()) >= reserve
    }
    fn ready(&self, end: Instant) -> bool {
        self.0.load(Ordering::Acquire) == 0
            && end.saturating_duration_since(Instant::now()) >= RESERVE
    }
    fn claim(&self, end: Instant) -> bool {
        self.advance(0, 2, end, RESERVE)
    }
}

trait Firmware {
    fn read(&mut self, name: &str) -> Result<Vec<u8>, Error>;
    fn set(&mut self, name: &str, bytes: &[u8]) -> bool;
    fn settle(&mut self) {
        std::thread::sleep(SETTLE)
    }
}
impl Firmware for ScopedToken {
    fn read(&mut self, name: &str) -> Result<Vec<u8>, Error> {
        read_variable(self, name)
    }
    fn set(&mut self, name: &str, bytes: &[u8]) -> bool {
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        unsafe {
            SetFirmwareEnvironmentVariableW(
                name.as_ptr(),
                w!("{9F33F85C-13CA-4FD1-9C4A-96217722C593}").0,
                bytes.as_ptr(),
                bytes.len() as u32,
            )
            .as_bool()
        }
    }
}
#[derive(Default)]
struct Trace {
    door: bool,
    hot: bool,
}

fn buffer(io: &mut impl Firmware, g: Grant) -> Option<Vec<u8>> {
    let (name, b) = active(|n| io.read(n));
    let bytes = b.ok()?;
    (name == g.name && bytes.len() == g.size && bytes.get(67) == Some(&g.ap)).then_some(bytes)
}
fn commit(
    io: &mut impl Firmware,
    g: Grant,
    expected: usize,
    target: usize,
    gate: &Gate,
    end: Instant,
    trace: &mut Trace,
) -> Option<Route> {
    if !g.capabilities().candidate_target(target)
        || (g.cold_pair.is_some() && !matches!(expected, 1 | 2))
    {
        return None;
    }
    let (_, old) = g.kind.observed_raw(expected)?;
    let (route, new) = if g.kind == Cpu::Dual && g.unlocked {
        g.kind.observed_raw(target)?
    } else {
        g.kind.raw(target)?
    };
    if !gate.claim(end) {
        return None;
    }
    let mut bytes = buffer(io, g)?;
    if bytes[98] != old || (g.cold_pair.is_some() && buffer(io, g)? != bytes) {
        return None;
    }
    let reserve = if old != new && g.capabilities().paths != 0 && target != 2 {
        HOT_RESERVE
    } else {
        RESERVE
    };
    if !gate.advance(2, 3, end, reserve) {
        return None;
    }
    if old != new {
        if g.door() {
            trace.door = true;
            if !io.set("OemMagicDoor", &[1]) || !gate.advance(3, 4, end, reserve) {
                return None;
            }
        }
        bytes[98] = new;
        let accepted = io.set(g.name, &bytes);
        io.settle();
        let after = buffer(io, g)?;
        if !accepted || after != bytes || Instant::now() >= end {
            return None;
        }
    }
    Some(route)
}

trait RuntimeIo {
    fn query(&mut self, code: u64) -> Option<u64>;
    fn exec(&mut self, code: u64) -> bool;
    fn devices(&mut self) -> Checked<Topology>;
}
struct Native;
impl RuntimeIo for Native {
    fn query(&mut self, code: u64) -> Option<u64> {
        mulong_query_raw(code)
    }
    fn exec(&mut self, code: u64) -> bool {
        openrevo_core::driver::wmi_mulong::mulong_exec_raw(code)
    }
    fn devices(&mut self) -> Checked<Topology> {
        topology()
    }
}
fn hot_state(r: Route) -> Option<u8> {
    match r {
        Route::Integrated => Some(0x55),
        Route::Hybrid => Some(0xaa),
        _ => None,
    }
}
fn check_runtime(io: &mut impl RuntimeIo, route: Route, end: Instant) -> Option<()> {
    let state = hot_state(route)?;
    for (code, expected) in [(SUPPORT, 0x55), (STATE, state)] {
        if Instant::now() >= end || io.query(code)? as u8 != expected {
            return None;
        }
    }
    Some(())
}
fn finish(
    io: &mut impl RuntimeIo,
    proof: &mut Permission,
    selected: Route,
    gate: &Gate,
    end: Instant,
    trace: &mut Trace,
) -> Option<()> {
    let g = proof.grant;
    if !g
        .capabilities()
        .hot(proof.running as usize, selected as usize)
    {
        return (io.devices().ok()?.stable_route(&proof.topology) && Instant::now() < end)
            .then_some(());
    }
    if gate.0.load(Ordering::Acquire) == 1 {
        return None;
    }
    check_runtime(io, proof.running, end)?;
    let code = match selected {
        Route::Integrated => 0x30000000001,
        Route::Hybrid => 0x30000000000,
        _ => return None,
    };
    // Firmware may already have changed. Never retry or roll it back.
    let phase = if trace.door { 4 } else { 3 };
    if !gate.advance(phase, 5, end, Duration::from_millis(500)) {
        return None;
    }
    trace.hot = true;
    if !io.exec(code) {
        return None;
    }
    check_runtime(io, selected, end)?;
    let after = io.devices().ok()?;
    let state = hot_state(selected)?;
    if matches!((&proof.topology.nv,&after.nv),(Some(a),Some(b)) if a!=b)
        || after.other != proof.topology.other
        || after.source != proof.topology.source
        || resolve(&after, g.kind, Some(0x55), Some(state.into()), true) != Some(selected)
        || Instant::now() >= end
    {
        return None;
    }
    *proof = Permission::new(after, selected, Grant { state, ..g });
    Some(())
}

pub(super) fn run(
    identity: Identity,
    mut proof: Permission,
    expected: usize,
    target: usize,
    running: usize,
    gate: &Gate,
    end: Instant,
) -> Option<Reading> {
    let mut trace = Trace::default();
    let mut reverified = false;
    let mut reason = "identity_or_permission";
    let value = (|| {
        let id = probe::identity();
        if !modern(&id, identity.control, proof.grant.size)
            || cpu(&id.cpu_name) != Some(proof.grant.kind)
            || identity.key != Identity::new(&id, identity.control, identity.fans).key
            || !probe::still_native(identity.control)
        {
            return None;
        }
        let actual = match topology() {
            Ok(t) => t,
            Err(e) => {
                reason = e;
                return None;
            }
        };
        reason = actual.reason();
        let run = proof.grant.kind.observed_raw(running)?.0;
        reverified =
            match proof.verify(&actual, run, || gate.ready(end), mulong_query_raw, topology) {
                Ok(renewed) => renewed,
                Err(e) => {
                    reason = e;
                    return None;
                }
            };
        let mut token = privilege().ok()?;
        let selected = commit(
            &mut token,
            proof.grant,
            expected,
            target,
            gate,
            end,
            &mut trace,
        )?;
        drop(token);
        if finish(&mut Native, &mut proof, selected, gate, end, &mut trace).is_none() {
            reason = "runtime_or_topology_unconfirmed";
            return None;
        }
        let boot = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs()
            .checked_sub(unsafe { GetTickCount64() } / 1000)?;
        Some(Reading {
            selected: Some(selected),
            running: proof.running,
            size: proof.grant.size,
            boot,
            permission: Some(proof),
        })
    })();
    eprintln!(
        "gpu.stage {}",
        serde_json::json!({"topology_reason":reason,"expected":expected,"target":target,"reverified":reverified,"door":trace.door,"hot":trace.hot,"confirmed":value.is_some()})
    );
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cold() -> Grant {
        Grant::new(
            Cpu::Intel,
            "UniWillVariable",
            Header {
                size: 180,
                ap: Some(23),
                raw: Some(2),
            },
            Some(170),
            Some(170),
        )
        .unwrap()
    }
    struct Fake {
        doors: u8,
        name: &'static str,
        bytes: Vec<u8>,
        writes: u8,
        reads: u8,
        fault: &'static str,
        gate: Arc<Gate>,
    }
    impl Fake {
        fn new(raw: u8, fault: &'static str) -> Self {
            let mut bytes: Vec<u8> = (0..180).collect();
            bytes[67] = 23;
            bytes[98] = raw;
            Self {
                bytes,
                writes: 0,
                doors: 0,
                name: "UniWillVariable",
                reads: 0,
                fault,
                gate: Arc::default(),
            }
        }
        fn request(&mut self, expected: usize, target: usize) -> Option<Route> {
            let g = self.gate.clone();
            commit(
                self,
                cold(),
                expected,
                target,
                &g,
                Instant::now() + Duration::from_secs(3),
                &mut Trace::default(),
            )
        }
    }
    impl Firmware for Fake {
        fn read(&mut self, name: &str) -> Result<Vec<u8>, Error> {
            self.reads += 1;
            if name == "OemMagicVariable" && self.name != name {
                return match self.fault {
                    "denied" => Err(Error::Denied),
                    "exists" => Ok(self.bytes.clone()),
                    "replaced" if self.writes > 0 => Ok(self.bytes.clone()),
                    _ => Err(Error::Missing),
                };
            }
            assert_eq!(name, self.name);
            if self.fault == "second-image" && self.reads == 4 {
                self.bytes[150] ^= 1;
            }
            if self.fault == "cancel" {
                self.gate.cancel()
            }
            Ok(self.bytes.clone())
        }
        fn set(&mut self, name: &str, b: &[u8]) -> bool {
            if name == "OemMagicDoor" {
                assert_eq!(b, &[1]);
                assert_eq!((self.writes, self.doors), (0, 0));
                self.doors += 1;
                if self.fault == "door-cancel" {
                    self.gate.cancel();
                }
                return self.fault != "door";
            }
            assert_eq!(name, self.name);
            assert_eq!(
                self.doors,
                u8::from(self.name == "OemMagicVariable" || self.bytes[67] >= 25)
            );
            self.writes += 1;
            assert_eq!(self.writes, 1);
            self.bytes[98] = b[98];
            assert_eq!(self.bytes, b);
            self.fault != "failed"
        }
        fn settle(&mut self) {
            match self.fault {
                "drift" => self.bytes[179] ^= 1,
                "short" => {
                    self.bytes.pop();
                }
                "disconnect" => self.gate.cancel(),
                _ => (),
            }
        }
    }
    fn discrete(panel: bool) -> Topology {
        let nv = String::from(r"PCI\VEN_10DE&DEV_2820");
        Topology {
            source: if panel {
                Source::Physical(nv.clone())
            } else {
                Source::NoActivePanel
            },
            nv: Some(nv),
            ..Default::default()
        }
    }

    fn gm6_sample() -> (SystemInfoSnapshot, Topology, Header) {
        let id = SystemInfoSnapshot {
            board_model: "GM6XG0X".into(),
            system_product: "Jiaolong16S Series GM6XG0X".into(),
            bios_version: "N.1.25A09".into(),
            cpu_name: "AMD Ryzen 7 7840HS w/ Radeon 780M Graphics".into(),
            ..Default::default()
        };
        let mut t = discrete(false);
        t.other = Some(r"PCI\VEN_1002&DEV_15BF".into());
        t.source = Source::Physical(t.other.clone().unwrap());
        t.virtual_count = 2;
        t.d = Some(0);
        (
            id,
            t,
            Header {
                size: 180,
                ap: Some(0),
                raw: Some(0),
            },
        )
    }

    #[test]
    fn r31_gm6_hybrid_and_discrete_are_cold_only() {
        let (id, hybrid, h) = gm6_sample();
        // The report records only the high-byte flag and low byte. Use
        // synthetic upper bits, never interpret the pair as hot support.
        let invalid = Some(0x14c);
        let shared = Topology {
            source: Source::Physical(hybrid.nv.clone().unwrap()),
            ..hybrid.clone()
        };
        for (id, control) in [
            (id.clone(), [16, 12, 161, 148]),
            (
                SystemInfoSnapshot {
                    cpu_name: "AMD Ryzen 9 7940HS".into(),
                    bios_version: "N.1.21MRO08".into(),
                    ..id
                },
                [16, 7, 161, 151],
            ),
        ] {
            for (panel, run, raw, expected, target, result) in [
                (shared.clone(), Route::Discrete, 1, 2, 1, Route::Hybrid),
                (hybrid.clone(), Route::Hybrid, 0, 1, 2, Route::Discrete),
                (discrete(true), Route::Discrete, 1, 2, 1, Route::Hybrid),
                (hybrid.clone(), Route::Hybrid, 1, 2, 1, Route::Hybrid),
            ] {
                assert_eq!(resolve(&panel, Cpu::Amd, invalid, invalid, true), Some(run));
                let g = Grant::for_device(
                    &id,
                    control,
                    "UniWillVariable",
                    Header {
                        raw: Some(raw),
                        ..h
                    },
                    invalid,
                    invalid,
                    &panel,
                )
                .expect("a verified two-mode panel must offer cold switching");
                let caps = g.capabilities();
                assert_eq!(
                    (caps.writable, caps.igpu_lock, caps.paths),
                    (6, IgpuLock::Hard, 0)
                );
                assert!(caps.candidate_valid(expected, run as usize));
                let mut proof = Permission::new(panel.clone(), run, g);
                assert!(!proof.restore(|| true));
                let mut fw = Fake::new(raw, "ok");
                fw.bytes[67] = 0;
                let end = Instant::now() + Duration::from_secs(4);
                let gate = Gate::default();
                let mut trace = Trace::default();
                assert_eq!(
                    commit(&mut fw, g, expected, 0, &gate, end, &mut trace),
                    None
                );
                assert_eq!((fw.reads, fw.writes, fw.doors), (0, 0, 0));
                assert_eq!(
                    commit(&mut fw, g, expected, target, &gate, end, &mut trace),
                    Some(result)
                );
                assert_eq!(
                    (fw.bytes[98], fw.writes, fw.doors),
                    ((target - 1) as u8, 1, 0)
                );
                let mut io = Acpi {
                    state: 0,
                    calls: vec![],
                    writes: vec![],
                    after: panel,
                    fault: "ok",
                };
                assert!(finish(&mut io, &mut proof, result, &gate, end, &mut trace).is_some());
                assert_eq!(proof.running, run);
                assert!(io.calls.is_empty() && io.writes.is_empty() && !trace.hot && !trace.door);
            }
        }
    }

    #[test]
    fn r31_shared_nv_keeps_hybrid_hot_but_stages_every_discrete_exit() {
        for (model, board, product, control, bios) in [
            (
                "13th Gen Intel(R) Core(TM) i7-13700HX",
                "KUANGSHI-JIGUANG Series-X6xx55xW-B2",
                "JIGUANG Series",
                [26, 7, 161, 148],
                "N.1.35MRO58",
            ),
            (
                "Intel(R) Core(TM) i7-14650HX",
                "KUANGSHI-JIGUANG Series-X6xx55x1-B2",
                "JIGUANG Series",
                [26, 7, 161, 148],
                "N.1.21MRO16",
            ),
            (
                "Intel(R) Core(TM) Ultra 7 255HX",
                "YAOSHI Series-X6AR55xY",
                "YAOSHI Series",
                [26, 7, 161, 151],
                "N.1.33MRO69",
            ),
        ] {
            let id = SystemInfoSnapshot {
                board_model: board.into(),
                system_product: product.into(),
                bios_version: bios.into(),
                cpu_name: model.into(),
                ..Default::default()
            };
            let hybrid = panel(Route::Hybrid, true);
            let t = Topology {
                d: Some(0),
                source: Source::Physical(hybrid.nv.clone().unwrap()),
                ..hybrid.clone()
            };
            let grant = |raw, t: &Topology| {
                Grant::for_device(
                    &id,
                    control,
                    "OemMagicVariable",
                    Header {
                        size: 180,
                        ap: Some(24),
                        raw: Some(raw),
                    },
                    Some(0x55),
                    Some(0xaa),
                    t,
                )
            };
            assert!(grant(1, &t).is_none());
            for raw in [2, 4] {
                let g = grant(raw, &t).unwrap();
                let caps = g.capabilities();
                assert_eq!(
                    (caps.writable, caps.paths, caps.igpu_lock),
                    (7, GpuSwitch::HYBRID, IgpuLock::None)
                );
                assert!(grant(4, &hybrid).unwrap().capabilities().hot(1, 0));
                for target in [0, 1] {
                    assert!(!caps.hot(2, target));
                    let mut proof = Permission::new(t.clone(), Route::Discrete, g);
                    assert!(proof.confirms_shared_panel(&t, Some(0x55), Some(0xaa)));
                    assert!(!proof.confirms_shared_panel(&t, None, None));
                    let query = |code| Some(if code == SUPPORT { 0x55 } else { 0xaa });
                    assert_eq!(
                        proof.verify(&t, Route::Discrete, || true, query, || Ok(t.clone())),
                        Ok(true)
                    );
                    let sleeping = Topology {
                        d: Some(3),
                        ..t.clone()
                    };
                    assert!(proof
                        .verify(&t, Route::Discrete, || true, query, || Ok(sleeping))
                        .is_err());
                    let mut fw = Fake::new(raw, "ok");
                    fw.name = "OemMagicVariable";
                    fw.bytes[67] = 24;
                    let gate = Gate::default();
                    let end = Instant::now() + Duration::from_secs(4);
                    let mut trace = Trace::default();
                    let selected = commit(
                        &mut fw,
                        g,
                        if raw == 2 { 2 } else { 1 },
                        target,
                        &gate,
                        end,
                        &mut trace,
                    )
                    .unwrap();
                    let mut io = Acpi {
                        state: 0xaa,
                        calls: vec![],
                        writes: vec![],
                        after: t.clone(),
                        fault: "ok",
                    };
                    assert!(
                        finish(&mut io, &mut proof, selected, &gate, end, &mut trace).is_some()
                    );
                    assert!(io.writes.is_empty() && !trace.hot);
                    assert_eq!(proof.running, Route::Discrete);
                }
            }
        }
    }

    #[test]
    fn r31_zero_ap_requires_independent_native_two_mode_evidence() {
        let (id, t, h) = gm6_sample();
        let pair = Some(0x14c);
        let control = [16, 12, 161, 148];
        let admit = |id: &SystemInfoSnapshot, control, name, h, support, state, t: &Topology| {
            Grant::for_device(id, control, name, h, support, state, t)
        };
        let uni = "UniWillVariable";
        for control in [
            [0, 12, 161, 148],
            [8, 12, 161, 148],
            [10, 12, 161, 148],
            [16, 4, 161, 148],
            [16, 12, 255, 148],
        ] {
            assert!(admit(&id, control, uni, h, pair, pair, &t).is_none());
        }
        let legacy = SystemInfoSnapshot {
            board_model: "GM7MPHS".into(),
            system_product: "X10Ti-S".into(),
            ..id.clone()
        };
        assert!(admit(&legacy, control, uni, h, pair, pair, &t).is_none());
        assert!(admit(&id, control, "OemMagicVariable", h, pair, pair, &t).is_none());
        for changed in [
            Header { ap: Some(255), ..h },
            Header { ap: None, ..h },
            Header { size: 79, ..h },
            Header { size: 98, ..h },
            Header { size: 513, ..h },
            Header { raw: Some(2), ..h },
            Header {
                raw: Some(255),
                ..h
            },
            Header { raw: None, ..h },
        ] {
            assert!(admit(&id, control, uni, changed, pair, pair, &t).is_none());
        }
        for valid in [0x55, 0xaa] {
            assert!(admit(&id, control, uni, h, Some(valid), Some(0xaa), &t).is_none());
        }
        for changed in [
            discrete(false),
            Topology {
                nv: None,
                ..t.clone()
            },
            Topology {
                source: Source::Physical(t.nv.clone().unwrap()),
                d: Some(3),
                ..t.clone()
            },
        ] {
            assert!(admit(&id, control, uni, h, pair, pair, &changed).is_none());
        }
        for size in [99, 180, 512] {
            let h = Header { size, ..h };
            let g = admit(&id, control, uni, h, None, None, &t).unwrap();
            let mut proof = Permission::new(t.clone(), Route::Hybrid, g);
            assert_eq!(
                proof.verify(&t, Route::Hybrid, || true, |_| None, || Ok(t.clone())),
                Ok(true)
            );
            assert!(proof
                .verify(&t, Route::Hybrid, || true, |_| pair, || Ok(t.clone()))
                .is_err());
        }
        let soft_cpu = SystemInfoSnapshot {
            cpu_name: "AMD Ryzen 9 7945HX".into(),
            ..id.clone()
        };
        let g = admit(&soft_cpu, control, uni, h, None, None, &t).unwrap();
        let mut proof = Permission::new(t.clone(), Route::Hybrid, g);
        assert!(!proof.restore(|| panic!("hard lock has no preference")));
        assert_eq!(proof.capabilities().igpu_lock, IgpuLock::Hard);
        assert!(matches!(
            proof.persist(true, || panic!("unexpected unlock")),
            Save::Blocked
        ));
        let g = admit(&id, control, uni, h, pair, pair, &t).unwrap();
        for (support, state, ok) in [
            (pair, pair, true),
            (None, pair, false),
            (pair, Some(0x24c), false),
            (Some(0x155), Some(0x1aa), false),
        ] {
            let mut proof = Permission::new(t.clone(), Route::Hybrid, g);
            let result = proof.verify(
                &t,
                Route::Hybrid,
                || true,
                |code| if code == SUPPORT { support } else { state },
                || Ok(t.clone()),
            );
            assert_eq!(result == Ok(true), ok);
            assert_eq!(result.is_err(), !ok);
        }
        for fault in [
            "second-image",
            "wrong-ap",
            "wrong-mode",
            "exists",
            "drift",
            "failed",
        ] {
            let mut fw = Fake::new(u8::from(fault == "wrong-mode"), fault);
            fw.bytes[67] = u8::from(fault == "wrong-ap");
            assert!(commit(
                &mut fw,
                g,
                1,
                2,
                &Gate::default(),
                Instant::now() + Duration::from_secs(4),
                &mut Trace::default()
            )
            .is_none());
            assert_eq!(fw.writes, u8::from(matches!(fault, "drift" | "failed")));
            assert_eq!(fw.doors, 0);
        }
    }

    impl Slot {
        pub(crate) fn seed_test_grant(&mut self) {
            let mut t = discrete(false);
            t.other = Some(String::from(r"PCI\VEN_8086&DEV_1234"));
            self.permission = Some(Permission::new(t, Route::Hybrid, cold()));
        }
        pub(crate) fn test_stale(&self) -> Option<bool> {
            self.permission.as_ref().map(|p| p.stale)
        }
    }

    #[test]
    fn renewal_only_on_expiry_stale_or_panel_transition() {
        for (expired, stale, from, to) in [
            (false, false, true, true),
            (true, false, true, true),
            (false, true, true, true),
            (false, false, true, false),
            (false, false, false, true),
        ] {
            let run = Route::Discrete;
            let mut proof = Permission::new(discrete(from), run, cold());
            proof.observed -= if expired {
                FRESH
            } else {
                Duration::from_secs(1)
            };
            proof.stale = stale;
            let before = proof.observed;
            let actual = discrete(to);
            let mut queries = Vec::new();
            let renew = expired || stale || from != to;
            assert_eq!(
                proof.verify(
                    &actual,
                    run,
                    || true,
                    |code| {
                        queries.push(code);
                        Some(0x1aa)
                    },
                    || {
                        assert!(renew);
                        Ok(actual.clone())
                    }
                ),
                Ok(renew)
            );
            assert_eq!(
                queries,
                if renew {
                    vec![0x30000000003, 0x30000000002]
                } else {
                    vec![]
                }
            );
            assert_eq!(proof.observed > before, renew);
            assert!(!proof.stale && proof.topology.consistent(&actual));
            assert_eq!(
                proof.verify(&actual, run, || true, |_| panic!(), || panic!()),
                Ok(false)
            );
            let mut io = Fake::new(2, "");
            assert_eq!(io.request(2, 1), Some(Route::Hybrid));
            assert_eq!(io.writes, 1);
        }
    }

    #[test]
    fn failed_recheck_never_submits_even_if_external_mode_matches_target() {
        use std::cell::Cell;
        for fault in [
            "support",
            "state",
            "timeout",
            "before",
            "between",
            "after",
            "cancel",
            "indeterminate",
            "unstable",
            "pnp",
            "source",
            "other_device",
            "running",
            "external",
            "exists",
        ] {
            let mut t = discrete(true);
            let run = Route::Discrete;
            let mut proof = Permission::new(t.clone(), run, cold());
            proof.stale = true;
            let mut io = Fake::new(if fault == "external" { 4 } else { 2 }, fault);
            match fault {
                "indeterminate" => t.source = Source::Indeterminate("name"),
                "other_device" => {
                    t = discrete(false);
                    t.nv = Some("different".into());
                }
                "source" => {
                    proof.topology = discrete(false);
                    t.source = Source::Physical("unknown".into());
                }
                "running" => {
                    proof.running = Route::Hybrid;
                }
                _ => (),
            }
            let n = Cell::new(0);
            let end = Instant::now() + Duration::from_secs(5);
            let deadline = Cell::new(if fault == "before" {
                Instant::now() + SETTLE
            } else {
                end
            });
            let verified = proof.verify(
                &t,
                run,
                || io.gate.ready(deadline.get()),
                |_| {
                    n.set(n.get() + 1);
                    match (fault, n.get()) {
                        ("support", 1) | ("state", 2) => return Some(0x55),
                        ("timeout", _) => return None,
                        ("between", 1) | ("after", 2) => deadline.set(Instant::now() + SETTLE),
                        ("cancel", 1) => io.gate.cancel(),
                        _ => (),
                    }
                    Some(0xaa)
                },
                || match fault {
                    "unstable" => Ok(Topology::default()),
                    "pnp" => Err("pnp_incomplete"),
                    _ => Ok(t.clone()),
                },
            );
            assert_eq!(
                verified.is_ok(),
                matches!(fault, "external" | "exists"),
                "{fault}"
            );
            assert_eq!(
                n.get(),
                match fault {
                    "before" | "indeterminate" | "other_device" | "running" => 0,
                    "support" | "between" | "cancel" | "timeout" => 1,
                    _ => 2,
                },
                "{fault}"
            );
            assert_eq!(
                verified.ok().and_then(|_| io.request(2, 1)),
                None,
                "{fault}"
            );
            assert_eq!(io.writes, 0);
        }
    }

    #[test]
    fn firmware_guard_and_readback_faults() {
        for fault in [
            "cancel",
            "denied",
            "exists",
            "mismatch",
            "short-input",
            "wrong-ap",
            "unknown",
        ] {
            let mut io = Fake::new(2, fault);
            match fault {
                "mismatch" => io.bytes[98] = 4,
                "short-input" => io.bytes.truncate(179),
                "wrong-ap" => io.bytes[67] = 24,
                "unknown" => io.bytes[98] = 255,
                _ => (),
            }
            assert_eq!(io.request(2, 1), None);
            assert_eq!(io.writes, 0);
        }
        for fault in ["failed", "drift", "short", "replaced", "disconnect", "ok"] {
            let mut io = Fake::new(2, fault);
            assert_eq!(
                io.request(2, 1),
                matches!(fault, "ok" | "disconnect").then_some(Route::Hybrid)
            );
            assert_eq!(
                (io.writes, io.reads),
                (1, if fault == "replaced" { 3 } else { 4 })
            );
        }
        let mut io = Fake::new(2, "");
        assert_eq!(Fake::new(2, "").request(2, 0), Some(Route::Integrated));
        assert!(io.request(2, usize::MAX).is_none());
        assert_eq!(io.request(2, 2), Some(Route::Discrete));
        assert_eq!((io.writes, io.reads), (0, 2));
        assert_eq!(Fake::new(4, "").request(1, 2), Some(Route::Discrete));
        let mut io = Fake::new(2, "");
        assert!(commit(
            &mut io,
            cold(),
            2,
            1,
            &Gate::default(),
            Instant::now() + SETTLE,
            &mut Trace::default()
        )
        .is_none());
        assert_eq!(io.writes, 0);
    }
    #[test]
    fn cold_boot_roundtrip_requires_independent_physical_or_absent_panel_evidence() {
        let nv = String::from(r"PCI\VEN_10DE&DEV_2820");
        let intel = String::from(r"PCI\VEN_8086&DEV_1234");
        for absent in [false, true] {
            let mut fw = 2;
            for (mode, expected, target) in [
                (Route::Discrete, 2, 1),
                (Route::Hybrid, 1, 2),
                (Route::Discrete, 2, 2),
            ] {
                let mut t = Topology {
                    virtual_count: 0,
                    nv: Some(nv.clone()),
                    other: (expected == 1).then(|| intel.clone()),
                    source: if absent {
                        Source::NoActivePanel
                    } else {
                        Source::Physical(if expected == 1 {
                            intel.clone()
                        } else {
                            nv.clone()
                        })
                    },
                    d: None,
                };
                let observed = |t: &Topology, gm| resolve(t, Cpu::Intel, Some(170), Some(170), gm);
                assert_eq!(observed(&t, true), Some(mode));
                if absent || expected == 1 {
                    assert_eq!(observed(&t, false), None);
                    assert_eq!(
                        resolve(&t, Cpu::Intel, None, None, true),
                        (!absent).then_some(mode)
                    );
                }
                let mut io = Fake::new(fw, "");
                assert_eq!(
                    io.request(expected, target),
                    Some(Cpu::Intel.raw(target).unwrap().0)
                );
                fw = io.bytes[98];
                assert_eq!(observed(&t, true), Some(mode));
                t.source = Source::Indeterminate("name");
                assert_eq!(observed(&t, true), None);
                t.source = Source::NoActivePanel;
                t.nv = None;
                assert_eq!(
                    observed(&t, true),
                    t.other.is_some().then_some(Route::Integrated)
                );
                assert_eq!(observed(&t, false), None);
            }
        }
    }
    #[test]
    fn door_and_activity_are_bound_to_the_verified_layout() {
        for (name, ap, door) in [
            ("OemMagicVariable", 23, true),
            ("UniWillVariable", 25, true),
            ("UniWillVariable", 24, false),
        ] {
            for fault in [
                "ok",
                "door",
                "door-cancel",
                "drift",
                "external",
                "same",
                "bad-length",
            ] {
                let g = Grant {
                    kind: Cpu::Amd,
                    name,
                    ap,
                    ..cold()
                };
                let mut fw = Fake::new(if fault == "external" { 0 } else { 1 }, fault);
                fw.name = name;
                fw.bytes[67] = ap;
                if fault == "bad-length" {
                    fw.bytes.push(0);
                }
                let gate = fw.gate.clone();
                let mut trace = Trace::default();
                let target = if fault == "same" { 2 } else { 1 };
                let result = commit(
                    &mut fw,
                    g,
                    2,
                    target,
                    &gate,
                    Instant::now() + Duration::from_secs(3),
                    &mut trace,
                );
                let attempted = !matches!(fault, "same" | "external" | "bad-length");
                let wrote = attempted && !(door && matches!(fault, "door" | "door-cancel"));
                assert_eq!(
                    (fw.doors, fw.writes),
                    (u8::from(door && attempted), u8::from(wrote))
                );
                assert_eq!(trace.door, door && attempted);
                assert_eq!(
                    result.is_some(),
                    fault == "same" || wrote && fault != "drift"
                );
                if wrote {
                    assert_eq!(fw.bytes[98], 0);
                }
            }
        }
    }

    fn panel(run: Route, physical: bool) -> Topology {
        if run == Route::Discrete {
            return discrete(physical);
        }
        let mut t = discrete(false);
        let intel = String::from(r"PCI\VEN_8086&DEV_1234");
        if physical {
            t.source = Source::Physical(intel.clone());
        }
        t.other = Some(intel);
        if run == Route::Integrated {
            t.nv = None;
        }
        t
    }
    struct Acpi {
        state: u8,
        calls: Vec<u64>,
        writes: Vec<u64>,
        after: Topology,
        fault: &'static str,
    }
    impl RuntimeIo for Acpi {
        fn query(&mut self, code: u64) -> Option<u64> {
            self.calls.push(code);
            match (self.fault, self.calls.len()) {
                ("pre-support", 1) | ("post-support", 3) => Some(0xaa),
                ("pre-state", 2) | ("post-state", 4) => Some(0),
                ("timeout", 4) => None,
                _ if code == SUPPORT => Some(0x155),
                _ => Some(self.state.into()),
            }
        }
        fn exec(&mut self, code: u64) -> bool {
            self.writes.push(code);
            self.state = match code {
                0x30000000001 => 0x55,
                0x30000000000 => 0xaa,
                _ => panic!(),
            };
            self.fault != "exec"
        }
        fn devices(&mut self) -> Checked<Topology> {
            Ok(self.after.clone())
        }
    }
    #[test]
    fn firmware_precedes_runtime_and_discrete_is_always_cold() {
        use Route::*;
        for physical in [false, true] {
            for from in [Integrated, Hybrid, Discrete] {
                for target in [Integrated, Hybrid, Discrete] {
                    for already in [false, true] {
                        let hot =
                            matches!((from, target), (Integrated, Hybrid) | (Hybrid, Integrated));
                        let expected = if already { target } else { from };
                        let state = hot_state(from).unwrap_or(0xaa);
                        let grant = Grant {
                            support: 0x55,
                            state,
                            name: "OemMagicVariable",
                            ..cold()
                        };
                        let mut proof = Permission::new(panel(from, physical), from, grant);
                        let mut fw = Fake::new(grant.kind.raw(expected as usize).unwrap().1, "ok");
                        fw.name = grant.name;
                        let after = if hot { target } else { from };
                        let mut acpi = Acpi {
                            state,
                            calls: vec![],
                            writes: vec![],
                            after: panel(after, physical),
                            fault: "ok",
                        };
                        let end = Instant::now() + Duration::from_secs(3);
                        let mut trace = Trace::default();
                        let gate = fw.gate.clone();
                        let selected = commit(
                            &mut fw,
                            grant,
                            expected as usize,
                            target as usize,
                            &gate,
                            end,
                            &mut trace,
                        )
                        .unwrap();
                        assert_eq!(selected, target);
                        assert_eq!(
                            (fw.writes, fw.doors),
                            (u8::from(expected != target), u8::from(expected != target))
                        );
                        finish(&mut acpi, &mut proof, selected, &gate, end, &mut trace).unwrap();
                        assert_eq!(trace.hot, hot);
                        assert_eq!(proof.running, after);
                        assert_eq!(proof.topology, acpi.after);
                        if hot {
                            assert_eq!(acpi.calls, [SUPPORT, STATE, SUPPORT, STATE]);
                            assert_eq!(
                                acpi.writes,
                                [if target == Integrated {
                                    0x30000000001
                                } else {
                                    0x30000000000
                                }]
                            );
                            assert_eq!(proof.grant.state, hot_state(target).unwrap());
                        } else {
                            assert!(acpi.writes.is_empty() && acpi.calls.is_empty());
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn failed_second_step_never_rolls_back_or_publishes_a_new_route() {
        for fault in [
            "failed",
            "drift",
            "disconnect",
            "pre-support",
            "pre-state",
            "exec",
            "post-state",
            "post-support",
            "timeout",
            "topology",
            "budget",
        ] {
            let grant = Grant {
                support: 0x55,
                ..cold()
            };
            let mut proof = Permission::new(panel(Route::Hybrid, true), Route::Hybrid, grant);
            let mut fw = Fake::new(4, fault);
            let gate = fw.gate.clone();
            let end =
                Instant::now() + Duration::from_millis(if fault == "budget" { 1500 } else { 3000 });
            let mut trace = Trace::default();
            let mut acpi = Acpi {
                state: 0xaa,
                calls: vec![],
                writes: vec![],
                after: if fault == "topology" {
                    Topology::default()
                } else {
                    panel(Route::Integrated, true)
                },
                fault,
            };
            let result =
                commit(&mut fw, grant, 1, 0, &gate, end, &mut trace).and_then(|selected| {
                    finish(&mut acpi, &mut proof, selected, &gate, end, &mut trace)
                });
            assert!(result.is_none(), "{fault}");
            assert_eq!(fw.writes, u8::from(fault != "budget"));
            assert_eq!(fw.bytes[98], if fault == "budget" { 4 } else { 1 });
            assert_eq!(
                acpi.writes.len(),
                usize::from(matches!(
                    fault,
                    "exec" | "post-state" | "post-support" | "timeout" | "topology"
                ))
            );
            assert_eq!(proof.running, Route::Hybrid);
        }
    }
    #[test]
    fn independent_acpi_bytes_require_matching_display_evidence() {
        use Route::*;
        let bytes = [None, Some(0), Some(0xff), Some(0xaa), Some(0x55)];
        let header = Header {
            size: 180,
            ap: Some(23),
            raw: Some(1),
        };
        for cap in bytes {
            for state in bytes {
                let grant = Grant::new(Cpu::Intel, "UniWillVariable", header, cap, state);
                let valid = matches!(cap, Some(170 | 85)) && matches!(state, Some(170 | 85));
                assert!(grant.is_some());
                if let Some(g) = grant {
                    let c = g.capabilities();
                    assert_eq!(c.writable, 7);
                    assert_eq!(
                        c.paths,
                        if valid && cap == Some(85) {
                            GpuSwitch::HYBRID
                        } else {
                            0
                        }
                    );
                }
                for physical in [false, true] {
                    for route in [Integrated, Hybrid, Discrete] {
                        let t = panel(route, physical);
                        let expected = match (cap, state, route) {
                            (Some(170 | 85), Some(170), Discrete | Hybrid) => Some(route),
                            (Some(170), Some(85 | 170), Integrated) => Some(Integrated),
                            (Some(85), Some(85), Integrated | Hybrid) => Some(Integrated),
                            (_, _, Integrated) if physical && !valid && state != Some(170) => {
                                Some(Integrated)
                            }
                            (_, _, Hybrid | Discrete)
                                if physical && !valid && state != Some(85) =>
                            {
                                Some(route)
                            }
                            _ => None,
                        };
                        assert_eq!(resolve(&t, Cpu::Intel, cap, state, true), expected);
                    }
                }
            }
        }
        let mut conflict = panel(Discrete, true);
        conflict.other = panel(Integrated, true).other;
        assert_eq!(
            resolve(&conflict, Cpu::Intel, Some(170), Some(170), true),
            None
        );
    }

    #[test]
    fn cold_integrated_exit_rechecks_state_and_support_without_hot_writes() {
        for kind in [Cpu::Intel, Cpu::Amd, Cpu::Dual] {
            for physical in [false, true] {
                let mut t = panel(Route::Integrated, physical);
                if kind != Cpu::Intel {
                    t.other = Some(r"PCI\VEN_1002&DEV_1234".into());
                    if physical {
                        t.source = Source::Physical(t.other.clone().unwrap());
                    }
                }
                let run = Route::Integrated;
                assert_eq!(resolve(&t, kind, Some(0x1aa), Some(0x155), true), Some(run));
                assert_eq!(resolve(&t, kind, Some(170), Some(85), false), None);
                let raw = kind.observed_raw(0).unwrap().1;
                for name in ["UniWillVariable", "OemMagicVariable"] {
                    let header = Header {
                        size: 180,
                        ap: Some(23),
                        raw: Some(raw),
                    };
                    let grant = Grant::new(kind, name, header, Some(170), Some(85)).unwrap();
                    let mut proof = Permission::new(t.clone(), run, grant);
                    if kind == Cpu::Dual {
                        assert_eq!(proof.capabilities(), GpuSwitch::soft(false, false));
                        for enable in [true, false] {
                            assert!(matches!(proof.persist(enable, || true), Save::Saved));
                            assert_eq!(proof.capabilities(), GpuSwitch::soft(enable, false));
                            assert!(proof.capabilities().candidate_valid(0, 0));
                        }
                    } else {
                        assert_eq!(proof.capabilities().writable, 7);
                    }
                    assert_eq!(proof.capabilities().paths, 0);
                    for (cap, state) in [(85, 85), (170, 170), (170, 85)] {
                        let valid = proof.verify(
                            &t,
                            run,
                            || true,
                            |q| Some(if q == SUPPORT { cap } else { state }),
                            || Ok(t.clone()),
                        );
                        assert_eq!(
                            valid,
                            if (cap, state) == (170, 85) {
                                Ok(true)
                            } else {
                                Err("acpi_unconfirmed")
                            }
                        );
                    }
                    for target in [1, 2] {
                        let mut fw = Fake::new(raw, "ok");
                        fw.name = name;
                        let gate = fw.gate.clone();
                        let end = Instant::now() + Duration::from_secs(3);
                        let mut trace = Trace::default();
                        let selected =
                            commit(&mut fw, proof.grant, 0, target, &gate, end, &mut trace)
                                .unwrap();
                        assert_eq!(kind.raw(target), Some((selected, fw.bytes[98])));
                        assert_eq!(fw.writes, 1);
                        assert_eq!(fw.reads, if name == "UniWillVariable" { 4 } else { 2 });
                        let mut acpi = Acpi {
                            state: 85,
                            calls: vec![],
                            writes: vec![],
                            after: t.clone(),
                            fault: "",
                        };
                        finish(&mut acpi, &mut proof, selected, &gate, end, &mut trace).unwrap();
                        assert!(acpi.calls.is_empty() && acpi.writes.is_empty() && !trace.hot);
                        assert_eq!(proof.running, run);
                    }
                }
            }
        }
    }

    #[test]
    fn integrated_cold_boot_and_live_renewal_require_independent_evidence() {
        for physical in [true, false] {
            for run in [Route::Integrated, Route::Hybrid, Route::Discrete] {
                let t = panel(run, physical);
                assert_eq!(
                    resolve(&t, Cpu::Intel, Some(170), Some(170), true),
                    Some(run)
                );
                if !physical {
                    assert_eq!(resolve(&t, Cpu::Intel, Some(170), Some(170), false), None);
                }
                let state = hot_state(run).unwrap_or(0xaa);
                let mut p = Permission::new(
                    panel(run, !physical),
                    run,
                    Grant {
                        support: 0x55,
                        state,
                        ..cold()
                    },
                );
                let mut calls = Vec::new();
                assert_eq!(
                    p.verify(
                        &t,
                        run,
                        || true,
                        |q| {
                            calls.push(q);
                            Some(if q == SUPPORT { 0x55 } else { state.into() })
                        },
                        || Ok(t.clone())
                    ),
                    Ok(true)
                );
                assert_eq!(calls, [SUPPORT, STATE]);
                p.stale = true;
                assert!(p
                    .verify(&t, run, || true, |_| Some(0xaa), || Ok(t.clone()))
                    .is_err());
            }
        }
        let mut amd = panel(Route::Integrated, false);
        amd.other = Some(String::from(r"PCI\VEN_1002&DEV_1234"));
        for cpu in [
            Cpu::Dual,
            Cpu::NoIntegrated { intel: false },
            Cpu::Intel,
            Cpu::Amd,
        ] {
            assert_eq!(
                resolve(&amd, cpu, Some(170), Some(170), true),
                matches!(cpu, Cpu::Amd | Cpu::Dual).then_some(Route::Integrated)
            );
        }
    }
    #[test]
    fn unlock_is_dual_only_and_relock_preserves_exit_codes() {
        for name in [
            "AMD 7435H",
            "AMD 7235H",
            "Intel i7-14700KF",
            "Intel i7-14650HX",
            "AMD 7745HX",
            "AMD 7945HX",
        ] {
            let kind = cpu(name).unwrap();
            let mut proof = Permission::new(
                panel(Route::Hybrid, true),
                Route::Hybrid,
                Grant { kind, ..cold() },
            );
            if kind != Cpu::Dual {
                assert!(!proof.restore(|| panic!("unexpected preference read")));
                assert!(matches!(
                    proof.persist(true, || panic!("unexpected write")),
                    Save::Blocked
                ));
                continue;
            }
            assert!(!proof.restore(|| false));
            assert!(matches!(proof.persist(true, || false), Save::Failed));
            assert_eq!(proof.capabilities(), GpuSwitch::soft(false, false));
            let write = |io: &mut Fake, g, from, to| {
                commit(
                    io,
                    g,
                    from,
                    to,
                    &Gate::default(),
                    Instant::now() + Duration::from_secs(3),
                    &mut Trace::default(),
                )
            };
            let mut io = Fake::new(0, "ok");
            assert!(write(&mut io, proof.grant, 1, 0).is_none());
            assert_eq!(io.writes, 0);
            assert!(matches!(proof.persist(true, || true), Save::Saved));
            assert_eq!(write(&mut io, proof.grant, 1, 0), Some(Route::Integrated));
            assert_eq!(io.bytes[98], 2);
            assert!(matches!(proof.persist(false, || true), Save::Saved));
            assert!(write(&mut io, proof.grant, 0, 0).is_none());
            for to in [1, 2] {
                let mut io = Fake::new(2, "ok");
                assert!(write(&mut io, proof.grant, 0, to).is_some());
                assert_eq!(io.writes, 1);
            }
            proof.grant.support = 0x55;
            assert!(proof.restore(|| true));
            assert_eq!(proof.capabilities(), GpuSwitch::soft(true, true));
        }
    }
    #[test]
    fn graded_permissions_and_firmware_codes() {
        for (name, mask, codes) in [
            ("Intel Core i7-14650HX", 7, [1, 4, 2]),
            ("AMD Ryzen 8845HS", 7, [2, 0, 1]),
            ("AMD 7435H", 6, [2, 0, 1]),
            ("AMD 7235HS", 6, [2, 0, 1]),
            ("Intel Core i7-14700KF", 6, [1, 4, 2]),
            ("Intel Core i5-13400F", 6, [1, 4, 2]),
            ("AMD 7945HX3D", 6, [2, 0, 1]),
            ("AMD 7745HX", 6, [2, 0, 1]),
            ("AMD 7945HX", 6, [2, 0, 1]),
        ] {
            let kind = cpu(name).unwrap();
            for (i, code) in codes.into_iter().enumerate() {
                let h = Header {
                    size: 180,
                    ap: Some(23),
                    raw: Some(code),
                };
                let grant = Grant::new(kind, "UniWillVariable", h, Some(0x55), Some(0xaa));
                if i == 0 && mask == 6 && kind != Cpu::Dual {
                    assert!(grant.is_none() && kind.raw(0).is_none());
                    continue;
                }
                let caps = grant.unwrap().capabilities();
                assert_eq!(caps.writable, mask);
                assert_eq!(caps.paths, if mask == 7 { GpuSwitch::HYBRID } else { 0 });
                assert_eq!(kind.observed_raw(i).unwrap().1, code);
                assert_eq!(
                    Grant::new(kind, "UniWillVariable", h, Some(0xaa), None)
                        .unwrap()
                        .capabilities()
                        .paths,
                    0
                );
                for ap in [0, 255] {
                    assert!(Grant::new(
                        kind,
                        "UniWillVariable",
                        Header { ap: Some(ap), ..h },
                        Some(170),
                        Some(170)
                    )
                    .is_none());
                }
            }
        }
    }
    #[test]
    fn cancellation_and_expiry_hold_the_slot_through_post_commit_drain() {
        use std::sync::mpsc::channel;
        for committed in [false, true] {
            let mut slot = Slot::default();
            let gate = Arc::<Gate>::default();
            slot.gate = Some(gate.clone());
            let (ready, wait) = channel();
            let (release, rx) = channel();
            let end = Instant::now() + Duration::from_secs(5);
            assert!(slot.launch(end, move || {
                if committed {
                    assert!(gate.claim(end));
                }
                ready.send(()).unwrap();
                rx.recv_timeout(Duration::from_secs(4)).unwrap();
                assert!(!gate.claim(end));
                None
            }));
            wait.recv_timeout(Duration::from_secs(3)).unwrap();
            if committed {
                assert!(slot.poll(end).unwrap());
                assert!(!slot.poll(end).unwrap());
            } else {
                slot.cancel();
            }
            assert!(slot.busy() && !slot.launch(end, || None));
            release.send(()).unwrap();
            slot.drain().unwrap();
            assert!(!slot.busy() && slot.result.is_none());
        }
    }
}
