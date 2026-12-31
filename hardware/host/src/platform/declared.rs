//! Fixed transports and closed commands. Never execute a command supplied by a manifest.
use super::{probe, SystemInfoSnapshot};
use hardware_adapter::board::{KeyboardChannel, KeyboardField};
use openrevo_core::{
    driver::wmi_ip3 as ip3,
    hal::declarative::{wmi_mailbox::invoke_wmi_mailbox, ModelManifest},
};
use KeyboardField::{FnLock, White};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Bld,
    Ip3,
}

mod readonly;
// The pinned manifest has already matched both fields. Check the method
// layout once here, without a second ad-hoc product-name parser.
fn route(id: &str, steps: &[u8]) -> Option<Route> {
    match (id, steps) {
        ("mechrevo_wujie_14_bld", [1, 2, 3]) => Some(Route::Bld),
        ("mechrevo_wujie_14_ip3", [1, 2]) => Some(Route::Ip3),
        _ => None,
    }
}
struct Keyboard {
    proof: Option<std::rc::Rc<super::gpu::PanelProof>>,
    identity: SystemInfoSnapshot,
    route: Route,
    lock: bool,
}

use hardware_adapter::board::{PanelChannel, Switches};
use openme_protocol::{BoardValues, Demand, PanelRoute as Family};
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

// Pinned, build-verified model data. The upstream loader also searches external
// JSON before built-ins; only these embedded identities can grant a transport.
fn builtin(id: &SystemInfoSnapshot) -> Option<&'static ModelManifest> {
    static LIST: OnceLock<Vec<ModelManifest>> = OnceLock::new();
    macro_rules! model {
        ($file:literal) => {
            include_str!(concat!(
                "../../../../upstream/OpenRevo.Upstream/resources/drivers/",
                $file,
                ".json"
            ))
        };
    }
    let list = LIST.get_or_init(|| {
        [
            model!("wujie_14_bld"),
            model!("wujie_14_ip3"),
            model!("xingyao_14_p916f"),
            model!("jiaolong_16_bld"),
            model!("wujie_x_series"),
        ]
        .into_iter()
        .map(|text| serde_json::from_str(text).expect("pinned driver schema"))
        .collect()
    });
    let mut hits = list.iter().filter(|m| matches_board(m, id));
    let first = hits.next()?;
    if hits.next().is_some() {
        return None;
    }
    Some(first)
}
fn matches_board(m: &ModelManifest, id: &SystemInfoSnapshot) -> bool {
    let board = id.board_model.trim();
    let product = id.system_product.trim();
    let bld = hardware_adapter::board::family::bld_identity(board, &id.bios_version);
    match m.id.as_str() {
        "mechrevo_wujie_14_bld" => {
            bld == Some(Family::T140)
                && (m.matches_dmi(board, product)
                    || (board.to_ascii_uppercase().starts_with("T141")
                        && m.matches_dmi("T140", product)))
        }
        "mechrevo_jiaolong_16_bld" => bld == Some(Family::Mrid6) && m.matches_dmi(board, product),
        _ => m.matches_dmi(board, product),
    }
}
pub(super) fn independent_fans(id: &SystemInfoSnapshot) -> bool {
    !builtin(id).is_some_and(acpi_manifest)
}
fn family(id: &SystemInfoSnapshot) -> Option<Family> {
    Some(match builtin(id)?.id.as_str() {
        "mechrevo_wujie_14_bld" => Family::T140,
        "mechrevo_wujie_14_ip3" if !id.system_product.to_ascii_uppercase().contains("PRO") => {
            Family::Ip3
        }
        "mechrevo_xingyao_14_p916f" => Family::P916,
        "mechrevo_jiaolong_16_bld" => Family::Mrid6,
        _ => return None,
    })
}
fn t140_key(id: &SystemInfoSnapshot) -> Option<String> {
    use sha2::{Digest, Sha256};
    if classify(id, false) != Family::T140 {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(b"openme:t140:mode:v1");
    for field in [
        &id.board_model,
        &id.system_product,
        &id.bios_version,
        &id.cpu_name,
    ] {
        if field.trim().is_empty() {
            return None;
        }
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field.as_bytes());
    }
    Some(format!("{:x}", hash.finalize()))
}
fn acpi_manifest(m: &ModelManifest) -> bool {
    use openrevo_core::hal::declarative::model_manifest::ChannelDef;
    m.id == "mechrevo_wujie_x_series"
        && !m.channels.is_empty()
        && m.channels
            .values()
            .all(|c| matches!(c, ChannelDef::AcpiIoctl { .. }))
}
pub(super) fn native(id: &SystemInfoSnapshot) -> bool {
    let upstream = openrevo_core::hal::declarative::matched_manifest();
    match builtin(id) {
        Some(m) => acpi_manifest(m) && upstream.is_some_and(acpi_manifest),
        None => upstream.is_none(),
    }
}
pub(super) fn classify(id: &SystemInfoSnapshot, external: bool) -> Family {
    family(id)
        .filter(|_| !id.bios_version.trim().is_empty() && !id.cpu_name.trim().is_empty())
        .unwrap_or(if external {
            Family::External
        } else {
            Family::Windows
        })
}
pub(super) fn keyboard(
    id: &SystemInfoSnapshot,
    machine: &mut openme_protocol::diagnostics::Machine,
    proof: Option<std::rc::Rc<super::gpu::PanelProof>>,
) -> Option<Box<dyn KeyboardChannel>> {
    *machine = super::machine(id, None);
    from_manifest(builtin(id)?, id.clone(), machine, proof)
}

fn from_manifest(
    m: &ModelManifest,
    identity: SystemInfoSnapshot,
    machine: &mut openme_protocol::diagnostics::Machine,
    proof: Option<std::rc::Rc<super::gpu::PanelProof>>,
) -> Option<Box<dyn KeyboardChannel>> {
    // Retain startup metadata even when this panel has no keyboard controls.
    *machine = super::machine(&identity, Some(&m.id));
    let caps = m.capabilities.rgb_keyboard.as_ref()?;
    if !caps.supported
        || caps.keyboard_type != "monochrome_stepped"
        || caps.hardware_autonomous
        || caps.hotkey_osd_only
        || identity.bios_version.is_empty()
        || identity.cpu_name.is_empty()
        || !matches_board(m, &identity)
    {
        return None;
    }
    let route = route(&m.id, &caps.steps)?;
    if route == Route::Bld && proof.is_none() {
        return None;
    }
    if route == Route::Ip3 && identity.system_product.to_ascii_uppercase().contains("PRO") {
        return None;
    }
    Some(Box::new(Keyboard {
        proof,
        identity,
        route,
        lock: route == Route::Bld && m.capabilities.fn_lock,
    }))
}

const IP3_LEVELS: [u8; 3] = [0, 0x5c, 0xb8];
fn ip3_level(raw: u8) -> Option<u8> {
    IP3_LEVELS.iter().position(|&v| v == raw).map(|i| i as u8)
}
fn bld(field: KeyboardField, value: Option<u8>) -> Option<Vec<u8>> {
    let key = match field {
        White => 18,
        FnLock => 11,
    };
    let op = if value.is_some() { 251 } else { 250 };
    mailbox(Family::T140, &[0, op, 0, key, value.unwrap_or(0)])
}
fn mailbox(r: Family, input: &[u8]) -> Option<Vec<u8>> {
    let (class, method, send, recv) = match r {
        Family::T140 | Family::Mrid6 => ("MICommonInterface", "MiInterface", 32, 32),
        Family::P916 => ("OemWMIMethod", "OemWMIfun", 64, 256),
        _ => return None,
    };
    invoke_wmi_mailbox(r"root\WMI", class, method, input, send, recv).ok()
}
impl Keyboard {
    fn limit(&self, field: KeyboardField) -> Option<u8> {
        let limit = match field {
            White => self.maximum(),
            FnLock if self.lock => 1,
            _ => return None,
        };
        let now = probe::identity();
        let id = &self.identity;
        (now.board_model == id.board_model
            && now.system_product == id.system_product
            && now.bios_version == id.bios_version
            && now.cpu_name == id.cpu_name
            && (self.route != Route::Bld || self.proof.as_ref().is_some_and(|p| p.current()))
            && (field == FnLock || probe::no_ite()))
        .then_some(limit)
    }
}
impl KeyboardChannel for Keyboard {
    fn maximum(&self) -> u8 {
        match self.route {
            Route::Bld => 3,
            Route::Ip3 => 2,
        }
    }
    fn read(&self, field: KeyboardField) -> Option<u8> {
        let max = self.limit(field)?;
        match self.route {
            Route::Bld => bld(field, None)?.get(4).copied().filter(|v| *v <= max),
            Route::Ip3 => ip3_level(ip3::ip3_read_ec_reg(ip3::IP3_BL_GROUP, ip3::IP3_BL_OFFSET)?),
        }
    }
    fn set(&self, field: KeyboardField, value: u8) -> bool {
        if !self.limit(field).is_some_and(|max| value <= max) {
            return false;
        }
        match self.route {
            Route::Bld => bld(field, Some(value)).is_some(),
            Route::Ip3 => ip3::ip3_write_ec_reg(
                ip3::IP3_BL_GROUP,
                ip3::IP3_BL_OFFSET,
                IP3_LEVELS[value as usize],
            ),
        }
    }
}
fn codes(r: Family) -> Option<[u8; 3]> {
    match r {
        Family::T140 => Some([2, 1, 0]),
        Family::Mrid6 | Family::Ip3 => Some([2, 0, 1]),
        Family::P916 => Some([1, 2, 3]),
        _ => None,
    }
}
fn decode_mode(r: Family, raw: u8) -> Option<usize> {
    codes(r)?.iter().position(|v| *v == raw)
}
fn speeds(r: Family, bytes: &[u8]) -> [Option<u16>; 2] {
    let offsets = match r {
        Family::T140 => [4, 6],
        Family::Mrid6 => [6, 4],
        Family::P916 => [1, 3],
        _ => return [None; 2],
    };
    if bytes.len() < offsets[0].max(offsets[1]) + 2 {
        return [None; 2];
    }
    offsets.map(|i| Some(u16::from_le_bytes([bytes[i], bytes[i + 1]])).filter(|v| *v != u16::MAX))
}
// A mailbox timeout only stops the caller waiting. Do not queue another
// automatic read for that sensor behind a potentially stuck WMI task.
#[derive(Default)]
struct Sensors {
    blocked: u16,
}
impl Sensors {
    fn sample(&mut self, r: Family, f: Demand) -> BoardValues {
        let mut values = BoardValues::default();
        let f = Demand(f.0 & !self.blocked);
        let fans = Demand::CPU_FAN | Demand::SECOND_FAN;
        if r.rpm() && f.has(fans) {
            let input: &[u8] = if r == Family::P916 {
                &[2, 1]
            } else {
                &[0, 250, 0, 13, 0]
            };
            let start = Instant::now();
            if let Some(bytes) = mailbox(r, input) {
                values.rpm = speeds(r, &bytes);
            } else if start.elapsed() >= Duration::from_secs(3) {
                self.blocked |= fans;
            }
        }
        if r.bld() && f.has(Demand::CPU_TEMP) {
            let start = Instant::now();
            let bytes = mailbox(r, &[0, 250, 0, 22, 0]);
            if bytes.is_none() && start.elapsed() >= Duration::from_secs(3) {
                self.blocked |= Demand::CPU_TEMP;
            }
            values.cpu_temp = bytes
                .and_then(|v| v.get(4).copied())
                .filter(|v| (1..125).contains(v))
                .map(u16::from);
        }
        values
    }
}

// The lease owns one lazy worker and at most one outstanding read, including
// any completed frame awaiting collection. No timer or independent polling.
struct Poll {
    request: Option<std::sync::mpsc::SyncSender<Demand>>,
    reply: std::sync::mpsc::Receiver<(Instant, BoardValues)>,
    thread: Option<std::thread::JoinHandle<()>>,
    busy: bool,
}
impl Poll {
    fn start(read: impl FnMut(Demand) -> BoardValues + Send + 'static) -> Option<Self> {
        Self::start_local(move || read)
    }
    // COM objects must be created and dropped in the worker apartment.
    fn start_local<F: FnMut(Demand) -> BoardValues + 'static>(
        make: impl FnOnce() -> F + Send + 'static,
    ) -> Option<Self> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (done, reply) = std::sync::mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("panel-read".into())
            .spawn(move || {
                let mut read = make();
                while let Ok(fields) = rx.recv() {
                    let at = Instant::now();
                    if done.send((at, read(fields))).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            request: Some(tx),
            reply,
            thread: Some(thread),
            busy: false,
        })
    }
    fn next(&mut self, fields: Demand) -> BoardValues {
        let mut result = BoardValues::default();
        if let Ok((at, v)) = self.reply.try_recv() {
            self.busy = false;
            if at.elapsed() < Duration::from_secs(7) {
                result = v;
            }
        }
        if !self.busy {
            self.busy = self
                .request
                .as_ref()
                .is_some_and(|tx| tx.try_send(fields).is_ok());
        }
        result
    }
    fn drain(&mut self) {
        if self.busy {
            let _ = self.reply.recv();
            self.busy = false;
        }
    }
}
impl Drop for Poll {
    fn drop(&mut self) {
        self.request.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
pub(super) struct Channel {
    stock_proof: Option<std::rc::Rc<super::gpu::PanelProof>>,
    id: SystemInfoSnapshot,
    family: Family,
    controls: super::switches::DesktopControls,
    poll: Option<Poll>,
    proof: Option<super::gpu::PanelProof>,
    reads: openme_protocol::PanelRead,
}
impl Channel {
    pub(super) fn new(
        id: SystemInfoSnapshot,
        family: Family,
        controls: super::switches::DesktopControls,
        stock_proof: Option<std::rc::Rc<super::gpu::PanelProof>>,
    ) -> Self {
        Self {
            stock_proof,
            id,
            family,
            controls,
            poll: None,
            proof: None,
            reads: Default::default(),
        }
    }
}

// MRID6 has no getters for these keys except MUX. Emit exactly the
// selected operation; a fixed colour requires both colour and mode.
fn send_mrid(action: openme_protocol::PanelAction, mut send: impl FnMut(&[u8]) -> bool) -> bool {
    use openme_protocol::PanelAction::*;
    if !action.valid() {
        return false;
    }
    let (key, value) = match action {
        Cooling(on) => (20, on as u8),
        FnLock(on) => (11, on as u8),
        LightOff => (16, 0),
        Cycle => (16, 1),
        Level(v) => (18, v),
        SetMux(on) => (9, on as u8),
        Fixed(rgb) => {
            let [_, r, g, b] = rgb.to_be_bytes();
            if !send(&[0, 251, 0, 17, r, g, b]) {
                return false;
            }
            (16, 2)
        }
        ReadMux => return false,
    };
    send(&[0, 251, 0, key, value])
}
fn decode_mux(bytes: &[u8]) -> Option<bool> {
    match bytes.get(4)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
impl PanelChannel for Channel {
    fn inspect_camera(&mut self) -> Result<bool, openme_protocol::CameraProbe> {
        self.controls.inspect_camera()
    }
    fn set_camera(&self, old: bool) -> Result<(), &'static str> {
        self.controls.set_camera(old)
    }
    fn prepare(&mut self) -> openme_protocol::PanelRead {
        self.poll = None;
        self.proof = None;
        self.reads = Default::default();
        if !self.family.wmi() && self.valid() {
            (self.reads.display, self.proof) = super::gpu::panel_proof();
            if self.family == Family::External {
                readonly::discover(&self.id, &mut self.reads, self.proof.as_ref());
            }
            if !self.valid() {
                self.reads = Default::default();
                self.proof = None
            }
        }
        self.reads
    }

    fn mux(&self) -> openme_protocol::PanelMux {
        if self.family != Family::Mrid6 || !self.valid() {
            return Default::default();
        }
        let selected_discrete = mailbox(self.family, &[0, 250, 0, 9, 0])
            .as_deref()
            .and_then(decode_mux);
        openme_protocol::PanelMux {
            selected_discrete,
            running_discrete: super::gpu::panel_discrete(),
        }
    }
    fn send(&self, a: openme_protocol::PanelAction) -> bool {
        self.family == Family::Mrid6
            && send_mrid(a, |v| self.valid() && mailbox(self.family, v).is_some())
    }
    fn family(&self) -> Family {
        self.family
    }
    fn valid(&self) -> bool {
        let now = probe::identity();
        let id = &self.id;
        now.board_model == id.board_model
            && (!self.family.bld()
                || (self.stock_proof.as_ref().is_some_and(|p| p.current())
                    && family(id) == Some(self.family)))
            && now.system_product == id.system_product
            && now.bios_version == id.bios_version
            && now.cpu_name == id.cpu_name
            && (!self.family.wmi()
                || (!id.bios_version.trim().is_empty()
                    && !id.cpu_name.trim().is_empty()
                    && !id.board_model.is_empty()
                    && !id.system_product.is_empty()))
    }
    fn t140_restore_key(&self) -> Option<String> {
        if self.family != Family::T140 || !self.valid() {
            return None;
        }
        t140_key(&self.id)
    }
    fn live_mode(&self) -> Option<usize> {
        let r = self.family;
        let raw = match r {
            Family::Ip3 => ip3::ip3_get_power_mode()?,
            Family::P916 => *mailbox(r, &[3, 9])?.get(1)?,
            Family::T140 | Family::Mrid6 => *mailbox(r, &[0, 250, 0, 8, 0])?.get(4)?,
            _ => return None,
        };
        decode_mode(r, raw)
    }
    fn select_mode(&self, target: usize) -> bool {
        let r = self.family;
        let Some(v) = codes(r).and_then(|c| c.get(target).copied()) else {
            return false;
        };
        match r {
            Family::Ip3 => ip3::ip3_set_power_mode(v),
            Family::P916 => mailbox(r, &[3, 10, v]).is_some(),
            Family::T140 | Family::Mrid6 => mailbox(r, &[0, 251, 0, 8, v]).is_some(),
            _ => false,
        }
    }
    fn online(&self) -> Option<bool> {
        super::online()
    }
    fn state(&self, i: usize) -> Option<bool> {
        self.controls.state(i)
    }
    fn set(&self, i: usize, on: bool) -> bool {
        match i {
            0 if self.family.bld() => {
                mailbox(self.family, &[0, 251, 0, 12, (!on) as u8]).is_some()
                    && self.valid()
                    && self.controls.set(i, on)
            }
            1 | 4 | 7 | 8 => self.controls.set(i, on),
            _ => false,
        }
    }
    fn drain(&mut self) {
        if let Some(worker) = &mut self.poll {
            worker.drain();
        }
    }
    fn observe(&mut self, f: Demand) -> BoardValues {
        let mut result = BoardValues::default();
        let r = self.family;
        if (r.rpm() && f.has(Demand::CPU_FAN | Demand::SECOND_FAN)
            || r.bld() && f.has(Demand::CPU_TEMP))
            && self.valid()
        {
            if self.poll.is_none() {
                let mut sensors = Sensors::default();
                self.poll = Poll::start(move |fields| sensors.sample(r, fields));
            }
            if let Some(worker) = &mut self.poll {
                result = worker.next(f);
            }
        }
        if self.reads.sensors()
            && f.has(Demand::CPU_TEMP | Demand::CPU_FAN | Demand::SECOND_FAN)
            && self.valid()
        {
            if self.poll.is_none() {
                if let Some(proof) = self.proof.clone() {
                    let id = self.id.clone();
                    let vendor = self.reads.vendor;
                    self.poll = Poll::start_local(move || {
                        let mut sensors = readonly::Sensors::default();
                        move |fields| sensors.read(&id, &proof, vendor, fields)
                    });
                }
            }
            if let Some(worker) = &mut self.poll {
                result = worker.next(f);
            }
        }
        if self.reads.integrated() && f.has(Demand::GPU_FIELDS) && self.valid() {
            result.integrated_ready = self.proof.as_ref().is_some_and(|p| p.current());
        }
        if f.has(Demand::BATTERY) {
            result.battery = super::battery();
            result.plugged = super::online();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn q74b_mrid_frames_follow_declared_setters_only() {
        use openme_protocol::PanelAction::*;
        for (a, bytes) in [
            (Cooling(true), [20, 1]),
            (FnLock(false), [11, 0]),
            (Cycle, [16, 1]),
            (LightOff, [16, 0]),
            (Level(3), [18, 3]),
            (SetMux(true), [9, 1]),
        ] {
            let mut writes = Vec::new();
            assert!(send_mrid(a, |v| {
                writes.push(v.to_vec());
                true
            }));
            assert_eq!(writes, [vec![0, 251, 0, bytes[0], bytes[1]]]);
        }
        let mut writes = Vec::new();
        assert!(send_mrid(Fixed(0x0b18fe), |v| {
            writes.push(v.to_vec());
            true
        }));
        assert_eq!(
            writes,
            [vec![0, 251, 0, 17, 11, 24, 254], vec![0, 251, 0, 16, 2]]
        );
        let mut calls = 0;
        assert!(!send_mrid(Fixed(0x123456), |_| {
            calls += 1;
            false
        }));
        assert_eq!(calls, 1);
        for a in [ReadMux, Level(4), Fixed(0x1000000)] {
            assert!(!send_mrid(a, |_| panic!("bad frame")));
        }
        assert_eq!(decode_mux(&[0; 4]), None);
        for n in 0..=255 {
            assert_eq!(decode_mux(&[0, 0, 0, 0, n]), (n < 2).then_some(n == 1));
        }
    }
    #[test]
    fn q74_slow_poll_has_no_queued_ticks_or_late_frame_after_drain() {
        let (started, rx) = std::sync::mpsc::channel();
        let (resume, wait) = std::sync::mpsc::channel();
        let mut poll = Poll::start(move |d| {
            started.send(d).unwrap();
            wait.recv().unwrap();
            BoardValues {
                rpm: [Some(456), None],
                ..Default::default()
            }
        })
        .unwrap();
        let fields = Demand(Demand::CPU_FAN);
        poll.next(fields);
        assert_eq!(rx.recv().unwrap(), fields);
        for _ in 0..120 {
            assert_eq!(poll.next(fields).rpm, [None; 2]);
        }
        resume.send(()).unwrap();
        poll.drain();
        assert!(rx.try_recv().is_err());
        assert_eq!(poll.next(fields).rpm, [None; 2]);
        resume.send(()).unwrap();
        poll.drain();
        assert_eq!(rx.recv().unwrap(), fields);
    }
    #[test]
    fn q74_family_routes_and_fixed_encodings() {
        for (board, product, family, c) in [
            (
                "WUJIE14 Series-PHX",
                "WUJIE 14 PRO",
                Family::T140,
                [2, 1, 0],
            ),
            ("T140_PHX", "WUJIE14 PRO", Family::T140, [2, 1, 0]),
            ("T141_PHX", "WUJIE14 PRO", Family::T140, [2, 1, 0]),
            ("IP3_ARN39", "WUJIE14", Family::Ip3, [2, 0, 1]),
            ("P916F", "XINGYAO Series", Family::P916, [1, 2, 3]),
            ("MRID6", "JIAOLONG 16 PRO", Family::Mrid6, [2, 0, 1]),
            ("MRID6-23", "JIAOLONG 16 PRO", Family::Mrid6, [2, 0, 1]),
        ] {
            let id = SystemInfoSnapshot {
                board_model: board.into(),
                system_product: product.into(),
                bios_version: match family {
                    Family::T140 => "T140_PHX_V25",
                    Family::Mrid6 => "MRID6_01",
                    _ => "1.2",
                }
                .into(),
                ..sample_identity()
            };
            assert_eq!(classify(&id, false), family);
            assert_eq!(codes(family), Some(c));
            assert_eq!(t140_key(&id).is_some(), family == Family::T140);
            if family == Family::T140 {
                let mut changed = id.clone();
                changed.bios_version.push('x');
                assert_ne!(t140_key(&id), t140_key(&changed));
            }
            for raw in 0..=255 {
                assert_eq!(decode_mode(family, raw), c.iter().position(|x| *x == raw));
            }
        }
        let x = SystemInfoSnapshot {
            board_model: "WUJIE14-GX4HRXL".into(),
            system_product: "WUJIE14XA".into(),
            ..sample_identity()
        };
        assert_eq!(builtin(&x).unwrap().id, "mechrevo_wujie_x_series");
        assert!(acpi_manifest(builtin(&x).unwrap()));
        assert!(!independent_fans(&x));
        let x15 = SystemInfoSnapshot {
            board_model: "WUJIE Series-X5SP4NAG".into(),
            system_product: "WUJIE15X".into(),
            ..sample_identity()
        };
        assert!(!independent_fans(&x15));
        for (board, product, bios) in [
            ("T141_PHX", "WUJIE14", "T141_01"),
            ("T141_PHX", "OTHER", "T141_01"),
            ("WUJIE14", "WUJIE14 PRO", "T141_01"),
            ("T141_PHX", "WUJIE14 PRO", "MRID6_01"),
            ("MRID6", "JIAOLONG 16 PRO", "MRID60"),
        ] {
            let id = SystemInfoSnapshot {
                board_model: board.into(),
                system_product: product.into(),
                bios_version: bios.into(),
                ..sample_identity()
            };
            assert_eq!(classify(&id, true), Family::External);
            assert!(t140_key(&id).is_none() && independent_fans(&id));
        }
        for board in ["MRID6A", "MRID60", "MRID6-", "JIAOLONG 16 PRO"] {
            let id = SystemInfoSnapshot {
                board_model: board.into(),
                system_product: "JIAOLONG 16 PRO".into(),
                bios_version: "MRID6_01".into(),
                ..sample_identity()
            };
            assert_eq!(classify(&id, true), Family::External);
        }
        assert_eq!(family(&x), None);
        let bad = SystemInfoSnapshot {
            board_model: "IP3_ARN39".into(),
            system_product: "WUJIE14 PRO".into(),
            ..sample_identity()
        };
        assert_eq!(classify(&bad, true), Family::External);
    }
    #[test]
    fn q74_rpm_layout_does_not_guess_missing_data() {
        let bytes = [0, 0, 0, 0, 0, 0, 0x34, 0x12];
        assert_eq!(speeds(Family::T140, &bytes), [Some(0), Some(0x1234)]);
        assert_eq!(speeds(Family::Mrid6, &bytes), [Some(0x1234), Some(0)]);
        assert_eq!(
            speeds(Family::P916, &[0, 1, 2, 255, 255]),
            [Some(513), None]
        );
        for r in [Family::T140, Family::Mrid6, Family::P916, Family::Ip3] {
            assert_eq!(speeds(r, &bytes[..4]), [None; 2]);
        }
    }
    fn sample_identity() -> SystemInfoSnapshot {
        SystemInfoSnapshot {
            board_model: "BLD".into(),
            system_product: "Jiaolong 16".into(),
            bios_version: "1.2".into(),
            cpu_name: "AMD Ryzen 7 8845HS".into(),
            os_caption: "Windows 11".into(),
        }
    }

    #[test]
    fn q65_panel_without_keyboard_keeps_machine_summary() {
        let manifest = serde_json::from_value(serde_json::json!({
            "id": "mechrevo_jiaolong_16_bld", "name": "Jiaolong 16",
            "identity": {"form_factor": "gaming", "dmi_match": {}},
            "capabilities": {"power_modes": []}, "channels": {}, "actions": {}
        }))
        .unwrap();
        let mut info = Default::default();
        assert!(from_manifest(&manifest, sample_identity(), &mut info, None).is_none());
        assert_eq!(info.model.as_deref(), Some("mechrevo_jiaolong_16_bld"));
        assert_eq!(info.product.as_deref(), Some("Jiaolong 16"));
        assert_eq!(info.board.as_deref(), Some("BLD"));
        assert_eq!(info.bios.as_deref(), Some("1.2"));
        assert_eq!(info.cpu.as_deref(), Some("AMD Ryzen 7 8845HS"));
        assert_eq!(info.os.as_deref(), Some("Windows 11"));
    }

    #[test]
    fn q65_cpu_suffix_does_not_relax_path_filter() {
        let mut id = sample_identity();
        id.cpu_name.push_str(" w/ Radeon 780M Graphics");
        let info = super::super::machine(&id, None);
        assert_eq!(info.cpu.as_deref(), Some("AMD Ryzen 7 8845HS"));
        id.cpu_name = "Users/private w/ Radeon Graphics".into();
        assert!(super::super::machine(&id, None).cpu.is_none());
    }

    #[test]
    fn q64_declared_routes_require_manifest_and_exact_steps() {
        let b = "mechrevo_wujie_14_bld";
        let i = "mechrevo_wujie_14_ip3";
        assert_eq!(route(b, &[1, 2, 3]), Some(Route::Bld));
        assert_eq!(route(i, &[1, 2]), Some(Route::Ip3));
        assert_eq!(route(b, &[1, 2]), None);
        assert_eq!(route("other", &[1, 2, 3]), None);
        let id = SystemInfoSnapshot {
            board_model: "T140 Series-PHX".into(),
            system_product: "Titan 14 Ultra".into(),
            ..sample_identity()
        };
        assert!(builtin(&id).is_none());
        assert!(keyboard(&id, &mut Default::default(), None).is_none());
        for raw in 0..=255 {
            assert_eq!(
                ip3_level(raw),
                match raw {
                    0 => Some(0),
                    92 => Some(1),
                    184 => Some(2),
                    _ => None,
                }
            );
        }
    }
}
