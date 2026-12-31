//! Candidate only. No probe construction until the authenticated plan is received.
use openme_protocol::{
    BoardFrame, Demand, OperationLease, PlanAck, SamplingPlan, Snapshot, Target,
};
use openme_ui_core::view::{FactoryTargets, GpuDisplay, GpuMemory, Readings};
use restricted_readonly::{
    consumer::Supplement,
    live::{Grant, LiveSource, EXPIRY, REFRESH},
};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use std::time::Instant;

// This module is compiled only for the candidate. Cache a failed lookup too.
fn cpu_model() -> Option<Arc<str>> {
    use windows::{core::w, Win32::System::Registry::*};
    static MODEL: OnceLock<Option<Arc<str>>> = OnceLock::new();
    MODEL
        .get_or_init(|| {
            let mut buf = [0u16; 256];
            let mut bytes = std::mem::size_of_val(&buf) as u32;
            // The buffer is owned by this call and its byte count bounds the REG_SZ.
            unsafe {
                RegGetValueW(
                    HKEY_LOCAL_MACHINE,
                    w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"),
                    w!("ProcessorNameString"),
                    RRF_RT_REG_SZ,
                    None,
                    Some(buf.as_mut_ptr().cast()),
                    Some(&mut bytes),
                )
                .ok()
                .ok()?;
            }
            let text = String::from_utf16(&buf[..buf.iter().position(|c| *c == 0)?]).ok()?;
            restricted_readonly::consumer::clean_model(&text).map(Into::into)
        })
        .clone()
}

// One bounded OS topology query, independent of SKU, frequency and thermal
// sensors. Do not assume SMT or that logical processor numbers are contiguous.
fn cpu_topology() -> Option<(u16, u16)> {
    use windows::Win32::System::SystemInformation::*;
    static VALUE: OnceLock<Option<(u16, u16)>> = OnceLock::new();
    *VALUE.get_or_init(|| {
        let mut buf = vec![0u64; 8192];
        let mut bytes = std::mem::size_of_val(buf.as_slice()) as u32;
        // The aligned, initialized buffer lives for the call. We parse only
        // complete records within the returned length, never union padding.
        unsafe {
            GetLogicalProcessorInformationEx(
                RelationProcessorCore,
                Some(buf.as_mut_ptr().cast()),
                &mut bytes,
            )
            .ok()?;
        }
        processor_counts(buf.get(..bytes as usize / 8)?, bytes as usize)
    })
}

fn processor_counts(words: &[u64], bytes: usize) -> Option<(u16, u16)> {
    use windows::Win32::System::SystemInformation::RelationProcessorCore;
    // Windows x64: 8-byte header, 24-byte PROCESSOR_RELATIONSHIP prefix,
    // then one 16-byte GROUP_AFFINITY per group. One group per core.
    if bytes == 0 || bytes != std::mem::size_of_val(words) || words.len() % 6 != 0 {
        return None;
    }
    let mut groups = std::collections::BTreeMap::<u16, u64>::new();
    let mut logical = 0u16;
    for row in words.chunks_exact(6) {
        let group = row[5] as u16;
        let mask = row[4];
        let used = groups.entry(group).or_default();
        if row[0] as u32 != RelationProcessorCore.0 as u32
            || row[0] >> 32 != 48
            || row[3] >> 48 != 1
            || mask == 0
            || *used & mask != 0
        {
            return None;
        }
        *used |= mask;
        logical = logical.checked_add(mask.count_ones() as u16)?;
    }
    Some(((words.len() / 6).try_into().ok()?, logical))
}

#[test]
fn r30_cpu_topology_handles_groups_smt_and_malformed_records() {
    let row = |mask, group| [48u64 << 32, 0, 0, 1u64 << 48, mask, group];
    let mut rows = [row(3, 0), row(8, 0), row(1, 1)].concat();
    assert_eq!(processor_counts(&rows, 144), Some((3, 4)));
    assert_eq!(processor_counts(&rows, 143), None);
    assert_eq!(processor_counts(&rows[..17], 136), None);
    assert_eq!(processor_counts(&[], 0), None);
    for (n, v) in [
        (0, 0),
        (0, 48u64 << 32 | 1),
        (3, 0),
        (3, 2u64 << 48),
        (4, 0),
        (10, 2),
    ] {
        let saved = rows[n];
        rows[n] = v;
        assert_eq!(processor_counts(&rows, 144), None);
        rows[n] = saved;
    }
}

pub(super) fn machine_model() -> Option<String> {
    use windows::{core::w, Win32::System::Registry::*};
    static MODEL: OnceLock<Option<String>> = OnceLock::new();
    MODEL
        .get_or_init(|| {
            let read = |name| {
                let mut buf = [0u16; 256];
                let mut bytes = std::mem::size_of_val(&buf) as u32;
                unsafe {
                    RegGetValueW(
                        HKEY_LOCAL_MACHINE,
                        w!(r"HARDWARE\DESCRIPTION\System\BIOS"),
                        name,
                        RRF_RT_REG_SZ,
                        None,
                        Some(buf.as_mut_ptr().cast()),
                        Some(&mut bytes),
                    )
                    .ok()
                    .ok()?;
                }
                let bound = (bytes as usize / 2).min(buf.len());
                let end = buf[..bound].iter().position(|c| *c == 0).unwrap_or(bound);
                let text = String::from_utf16(&buf[..end]).ok()?;
                restricted_readonly::consumer::clean_model(&text)
            };
            read(w!("BaseBoardProduct")).or_else(|| read(w!("SystemProductName")))
        })
        .clone()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LimitKey {
    lease: OperationLease,
    epoch: u64,
    mode: usize,
    running: usize,
    device: u64,
    plugged: Option<bool>,
}
impl LimitKey {
    fn new(lease: OperationLease, b: &BoardFrame, device: u64) -> Self {
        Self {
            lease,
            epoch: b.epoch,
            mode: b.mode,
            running: b.running,
            device,
            plugged: b.values.plugged,
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct Limits {
    key: LimitKey,
    pair: (u16, u16),
}
impl Limits {
    fn valid(&self, l: OperationLease, b: &BoardFrame, device: Option<u64>) -> bool {
        self.same_scope(l, b, device)
            && self.key.mode == b.mode
            && self.key.plugged == b.values.plugged
    }
    fn same_scope(&self, l: OperationLease, b: &BoardFrame, device: Option<u64>) -> bool {
        b.ack.allow_gpu
            && b.ack.sample_gpu
            && b.ack.fields.has(Demand::GPU_FIELDS | Demand::FACTORY)
            && self.key.lease == l
            && self.key.epoch == b.epoch
            && self.key.running == b.running
            && Some(self.key.device) == device
    }
}
#[derive(Default)]
struct LimitCache(Vec<Limits>);
impl LimitCache {
    fn get(&self, l: OperationLease, b: &BoardFrame, device: Option<u64>) -> Option<(u16, u16)> {
        self.0
            .iter()
            .find(|v| v.valid(l, b, device))
            .map(|v| v.pair)
    }
    fn restrict(&mut self, l: OperationLease, b: &BoardFrame, device: Option<u64>) {
        self.0.retain(|v| v.same_scope(l, b, device));
    }
    fn remember(&mut self, v: Limits) {
        if v.key.mode >= 3 {
            return;
        }
        // Only the three standard modes and the three authorized supply states.
        self.0
            .retain(|old| old.key.mode != v.key.mode || old.key.plugged != v.key.plugged);
        self.0.push(v);
    }
}
#[derive(Default)]
struct SleepHistory {
    device: Option<u64>,
    name: Option<Arc<str>>,
    capacity: Option<u64>,
    last: Option<Instant>,
    since: Option<Instant>,
    held: Option<GpuDisplay>,
}
impl SleepHistory {
    fn clear_values(&mut self) {
        *self = Self {
            device: self.device,
            ..Default::default()
        };
    }
    fn update(
        &mut self,
        now: Instant,
        device: Option<(u64, bool)>,
        v: &mut Readings,
        period_ms: u32,
    ) {
        let Some((id, awake)) = device else {
            *self = Self::default();
            return;
        };
        if self.device != Some(id) {
            *self = Self {
                device: Some(id),
                ..Default::default()
            };
        }
        if self.last.replace(now).is_some_and(|t| {
            now.checked_duration_since(t).is_none_or(|d| {
                d > Duration::from_secs(2).max(Duration::from_millis(2 * u64::from(period_ms)))
            })
        }) {
            self.held = None;
            self.since = None;
        }
        if awake {
            self.since = None;
            self.held = v.hold_values();
            if let Some(name) = &v.models[1] {
                self.name = Some(name.clone());
            }
            if let GpuMemory::Measured { limit, .. } | GpuMemory::Capacity { limit } = v.memory {
                self.capacity = Some(limit);
            }
        } else {
            if now.duration_since(*self.since.get_or_insert(now)) > Duration::from_secs(3) {
                self.held = None;
            }
            v.gpu_display = self.held.clone().unwrap_or(GpuDisplay::Sleeping);
            v.models[1] = self.name.clone();
            if let Some(limit) = self.capacity {
                v.memory = GpuMemory::Capacity { limit };
            }
        }
    }
}
#[test]
fn sleep_grace_uses_first_d3_and_rejects_discontinuities() {
    let mut h = SleepHistory::default();
    let start = Instant::now();
    let mut sample = |ms, device, valid| {
        let mut r = Readings::default();
        if valid {
            r.watts[1] = Some(15);
            r.memory = GpuMemory::Measured { used: 3, limit: 10 };
            r.models[1] = Some("NV".into());
        }
        h.update(start + Duration::from_millis(ms), device, &mut r, 1000);
        if !valid {
            assert!(r.hold_values().is_none());
        }
        r
    };
    let d0 = Some((1, true));
    let d3 = Some((1, false));
    assert!(sample(0, d3, false).gpu_display == GpuDisplay::Sleeping);
    let held = sample(1000, d0, true).hold_values().unwrap();
    for t in [2000, 3000, 4000, 5000] {
        assert!(sample(t, d3, false).gpu_display == held);
    }
    let v = sample(5001, d3, false);
    assert!(
        v.gpu_display == GpuDisplay::Sleeping
            && v.memory == GpuMemory::Capacity { limit: 10 }
            && v.models[1].as_deref() == Some("NV")
    );
    for t in [7000, 10001] {
        sample(8000, d0, true);
        assert!(sample(t, d3, false).gpu_display == GpuDisplay::Sleeping);
    }
    sample(11000, d0, true);
    assert!(sample(11500, d0, false).gpu_display == GpuDisplay::Live);
    assert!(sample(12000, d3, false).gpu_display == GpuDisplay::Sleeping);
    sample(13000, d0, true);
    assert!(sample(14000, None, false) == Readings::default());
    assert!(sample(15000, d3, false).gpu_display == GpuDisplay::Sleeping);
    sample(16000, d0, true);
    assert!(sample(17000, Some((2, false)), false).gpu_display == GpuDisplay::Sleeping);
}
#[derive(Default)]
pub(super) struct Adapter {
    sleep: SleepHistory,
    pub(super) poll: restricted_readonly::live::GpuPoll,
    state: Option<(Instant, Grant, BoardFrame, LiveSource)>,
    origin: Option<Instant>,
    confirmed: Option<Arc<Snapshot>>,
    retained: Demand,
    last_usage: Option<(Instant, u16)>,
    last_watts: Option<(Instant, u16)>,
    factory: FactoryTargets,
    limits: LimitCache,
    // A factory-only frame must not start a device query or redisplay
    // another mode's cached result before a fresh identity check.
    recheck_device: bool,
    #[cfg(test)]
    empty_read: bool,
}
impl Adapter {
    // Display continuity is separate from permission to sample. The old
    // frame is validated against its original snapshot only. A new read
    // always requires the current revision and a newly validated BoardFrame.
    pub(super) fn continuity(
        &self,
        s: &Snapshot,
        l: OperationLease,
        t: Target,
        a: PlanAck,
        now: Instant,
    ) -> bool {
        let (Some((at, g, b, _)), Some(old)) = (&self.state, self.confirmed.as_deref()) else {
            return false;
        };
        if g.lease != l
            || g.plan.target != t
            || g.ack != a
            || b.validate(old, g.plan).is_err()
            || now
                .checked_duration_since(*at)
                .is_none_or(|age| age >= EXPIRY)
            || !super::same_metrics(a, s.permission(t, a.fields, a.id))
        {
            return false;
        }
        Self::compatible(old, s)
    }
    pub(super) fn snapshot_for(&self, s: &Snapshot) -> Arc<Snapshot> {
        match &self.confirmed {
            Some(old) if old.as_ref() == s => old.clone(),
            _ => Arc::new(s.clone()),
        }
    }
    pub(super) fn compatible(old: &Snapshot, s: &Snapshot) -> bool {
        if old.revision == s.revision {
            if old == s {
                return true;
            }
            // PageData validates the complete catalogue against this selection.
            // ReleasePage projects it back without advancing the revision.
            let (full, selection) = if old.book.valid() { (old, s) } else { (s, old) };
            if !full.book.valid() || full.book.selection() != selection.book {
                return false;
            }
            // Only on the transition, never for an unchanged renewal.
            let mut projected = full.clone();
            projected.book = full.book.selection();
            return &projected == selection;
        }
        if old.revision > s.revision {
            return false;
        }
        // Exhaustive so adding a snapshot field requires a continuity decision.
        // Do not clone the tuning book, tiles or plugins to compare the topology.
        let Snapshot {
            profile,
            fans,
            switching,
            gpu: _,
            mode,
            prefs,
            lighting: _,
            maintenance: _,
            mini: _,
            custom: _,
            hardware: _, // authority does not grant sensor access
            declarative,
            panel_route,
            panel_read,
            windows_camera: _,
            panel_mux: _,
            native_modes: _,
            linked_fans_only: _,
            custom_slot: _,
            mode_pending: _,
            turbo_submode: _, // Factory submodes never grant access to sensors.
            custom_targets: _,
            book: _,
            power: _,
            options: _,
            icc_status: _,
            color_status: _,
            revision: _,
            brightness: _,
            light: _,
            rainbow: _,
            color: _,
            percent: _,
            charge: _,
            refresh: _,
            rates: _,
            display: _,
            trial: _,
            last_trial: _,
            low: _,
            toggle_caps: _,
            toggles: _,
            name: _,
            named_mode: _,
            tiles: _,
            plugins: _,
            active_theme: _,
            startup_access: _,
            startup_clock_warning: _,
        } = s;
        old.declarative == *declarative
            && old.panel_route == *panel_route
            && old.panel_read == *panel_read
            && old.profile == *profile
            && old.fans == *fans
            // A write grant or staged boot choice does not identify the live
            // adapter. A new epoch, status or running adapter still retires it.
            && old.switching.epoch == switching.epoch
            && old.switching.status == switching.status
            && old.prefs.running_gpu == prefs.running_gpu
            && ((old.mode <= 3 && *mode <= 3) || (old.mode_unknown() && old.mode == *mode))
    }
    // An asynchronous plan acknowledgement may include a display revision.
    pub(super) fn retain_panel_samples(
        continuous: bool,
        r: &mut Readings,
        trends: &mut openme_ui_core::view::Trends,
    ) {
        if !continuous {
            trends.retain(Demand(0));
            *r = Default::default();
        }
    }
    pub(super) fn install(
        &mut self,
        s: &Snapshot,
        l: OperationLease,
        p: SamplingPlan,
        b: BoardFrame,
        now: Instant,
    ) -> openme_protocol::Checked<()> {
        b.validate(s, p)?;
        let same = self.state.as_ref().is_some_and(|(_, g, _, _)| {
            p.previous == Some(g.plan.id)
                && p.id > g.plan.id
                && self.continuity(s, l, p.target, g.ack, now)
        });
        if !same || !b.ack.allow_gpu || !b.ack.sample_gpu {
            self.sleep = SleepHistory::default();
        } else if (self.retained.0 ^ p.fields.0) & Demand::GPU_FIELDS != 0 {
            self.sleep.clear_values();
        }
        let live = if same {
            let (_, _, prior, mut live) = self.state.take().unwrap();
            if prior.mode != b.mode || prior.values.plugged != b.values.plugged {
                self.recheck_device = true;
                self.factory = Default::default();
            }
            let keep = self.retained.has(Demand::CPU_METRICS) && p.fields.has(Demand::CPU_METRICS);
            let common = Demand(self.retained.0 & p.fields.0);
            live.renew(
                keep,
                common.has(Demand::CPU_TEMP),
                prior.mode == b.mode
                    && prior.values.plugged == b.values.plugged
                    && common.has(Demand::GPU_FIELDS)
                    && common.has(Demand::FACTORY),
            );
            if !keep {
                self.last_usage = None;
                self.last_watts = None;
            }
            self.limits.restrict(l, &b, self.sleep.device);
            if self.limits.get(l, &b, self.sleep.device).is_none() {
                self.factory.tgp = None;
            }
            live
        } else {
            self.limits.0.clear();
            self.last_usage = None;
            self.last_watts = None;
            self.origin = Some(now);
            LiveSource::gated(openme_ipc::discrete_state)
        };
        let g = Grant {
            lease: l,
            plan: p,
            ack: b.ack,
            confirmed_at: now.duration_since(self.origin.unwrap_or(now)),
        };
        self.state = Some((now, g, b, live));
        if self.confirmed.as_deref() != Some(s) {
            self.confirmed = Some(Arc::new(s.clone()));
        }
        self.retained = p.fields;
        if !same {
            self.factory = Default::default();
        }
        Ok(())
    }
    // Restrict cached values only to the session grant, never to the viewport.
    pub(super) fn retain(&mut self, r: &mut Readings, fields: Demand, _now: Instant) {
        if self.retained.has(Demand::CPU_METRICS) && !fields.has(Demand::CPU_METRICS) {
            if let Some((_, _, _, live)) = &mut self.state {
                live.reset_plan(false);
            }
        }
        if self.retained.0 & !fields.0 & Demand::GPU_FIELDS != 0 {
            self.sleep.clear_values();
            r.gpu_display = GpuDisplay::Live;
        }
        self.retained.0 &= fields.0;
        let f = self.retained;
        if !f.has(Demand::CPU_METRICS) {
            self.last_usage = None;
            self.last_watts = None;
        }
        if !f.has(Demand::FACTORY) {
            self.factory.tgp = None;
            if !f.has(Demand::CPU_PL1) {
                self.factory.pl1 = None;
            }
        }
        if !f.has(Demand::GPU_FIELDS | Demand::FACTORY) {
            self.sleep = SleepHistory::default();
            self.factory.tgp = None;
            self.limits.0.clear();
        }
        r.factory = self.factory;
        Self::retain_display(r, f);
    }
    // A flight owns the reader. Clip the published copy without touching its caches.
    pub(super) fn retain_display(r: &mut Readings, f: Demand) {
        if !f.has(Demand::CPU_TEMP) {
            r.temp[0] = None;
            r.cpu_temp_thermal_zone = false;
        }
        if !f.has(Demand::CPU_METRICS) {
            r.models[0] = None;
            r.cpu_topology = None;
            r.mhz[0] = None;
            r.watts[0] = None;
            r.usage[0] = None;
        }
        if !f.has(Demand::GPU_TEMP) {
            r.temp[1] = None;
        }
        if !f.has(Demand::GPU_METRICS) {
            r.models[1] = None;
            r.mhz[1..].fill(None);
            r.watts[1] = None;
            r.usage[1] = None;
        }
        if !f.has(Demand::VRAM) {
            r.memory = Default::default();
        }
        if !f.has(Demand::CPU_FAN) {
            r.rpm[0] = None;
        }
        if !f.has(Demand::SECOND_FAN) {
            r.rpm[1] = None;
        }
        if !f.has(Demand::BATTERY) {
            r.battery = None;
            r.charge_trend = Default::default();
            r.plugged = None;
        }
        if !f.has(Demand::FACTORY) {
            r.factory.tgp = None;
            if !f.has(Demand::CPU_PL1) {
                r.factory.pl1 = None;
            }
        }
    }
    // Two immediate theme changes can land in the same GetSystemTimes
    // tick. Never advance the timestamp of a repeated or missing sample.
    fn cpu_metric(
        last: &mut Option<(Instant, u16)>,
        sample: Option<u16>,
        at: Instant,
        now: Instant,
    ) -> Option<u16> {
        if let Some(v) = sample {
            *last = Some((at, v));
        }
        last.filter(|(time, _)| {
            now.checked_duration_since(*time)
                .is_some_and(|age| age < REFRESH)
        })
        .map(|(_, v)| v)
    }
    pub(super) fn clear_old_mode(&mut self, mode: usize, r: &mut Readings) {
        if self
            .state
            .as_ref()
            .is_some_and(|(_, _, b, _)| b.mode != mode)
        {
            self.factory = Default::default();
            r.factory = Default::default();
        }
    }
    #[cfg(test)]
    pub(super) fn mock_gate(&mut self, gate: fn() -> Option<(u64, bool)>) {
        self.state.as_mut().unwrap().3 = LiveSource::gated(gate);
    }
    pub(super) fn expires_at(&self) -> Option<Instant> {
        self.state.as_ref()?.0.checked_add(EXPIRY)
    }
    pub(super) fn expired(&self, now: Instant) -> bool {
        self.state.as_ref().is_none_or(|(at, _, _, _)| {
            now.checked_duration_since(*at)
                .is_none_or(|age| age >= EXPIRY)
        })
    }
    pub(super) fn valid_frame(&self, s: &Snapshot) -> bool {
        self.state
            .as_ref()
            .is_some_and(|(_, g, b, _)| b.validate(s, g.plan).is_ok())
    }
    pub(super) fn renew(&self, s: &Snapshot, now: Instant) -> bool {
        self.state.as_ref().is_none_or(|(at, g, b, _)| {
            b.validate(s, g.plan).is_err()
                || now
                    .checked_duration_since(*at)
                    .is_none_or(|age| age >= REFRESH)
        })
    }
    #[allow(dead_code)]
    pub(super) fn read(
        &mut self,
        s: &Snapshot,
        l: OperationLease,
        t: Target,
        a: PlanAck,
        _tick: u64,
        now: Instant,
        _tag: Option<&str>,
    ) -> Option<Readings> {
        self.read_with_board(s, l, t, a, _tick, now, _tag, true)
    }

    pub(super) fn read_with_board(
        &mut self,
        s: &Snapshot,
        l: OperationLease,
        t: Target,
        a: PlanAck,
        _tick: u64,
        now: Instant,
        _tag: Option<&str>,
        fresh_board: bool,
    ) -> Option<Readings> {
        let (at, g, b, live) = self.state.as_mut()?;
        if g.lease != l || g.ack != a || g.plan.target != t || b.validate(s, g.plan).is_err() {
            self.last_watts = None;
            self.limits.0.clear();
            return None;
        }
        let age = now.checked_duration_since(*at)?;
        if age >= EXPIRY {
            self.last_watts = None;
            self.limits.0.clear();
            self.sleep = SleepHistory::default();
            return None;
        }
        #[cfg(test)]
        if self.empty_read {
            return None;
        }
        let v = b.values;
        let e = Supplement {
            integrated_ready: fresh_board && v.integrated_ready,
            grant: *g,
            at: g.confirmed_at,
            epoch: b.epoch,
            mode: b.mode,
            running: b.running,
            // Keep the authorized EC source selected even between board frames.
            // Otherwise the missing supplement triggers a spurious PDH fallback.
            cpu_temp: v.cpu_temp,
            rpm: if fresh_board { v.rpm } else { [None, None] },
            battery: v.battery,
            plugged: v.plugged,
            pl1: v.pl1,
            cached_limits: self.limits.get(l, b, self.sleep.device),
            integrated: None,
            reserved: None,
        };
        let r = live
            .readings(s, Some(*g), *g, g.confirmed_at + age, Some(&e))
            .ok()?;
        self.poll = live.gpu_poll;
        // Factory-only frames have no permission to query the adapter.
        // Check a fresh device observation before publishing any cached TGP.
        let sampling = a.fields.has(Demand::GPU_FIELDS) && a.allow_gpu && a.sample_gpu;
        let device = if sampling {
            self.recheck_device = false;
            self.poll.device.map(|x| x.0)
        } else {
            self.sleep.device
        };
        self.limits.restrict(l, b, device);
        if sampling {
            if let (Some(id), Some(pair)) = (device, live.observed_limits()) {
                self.limits.remember(Limits {
                    key: LimitKey::new(l, b, id),
                    pair,
                });
            }
        }
        self.factory = FactoryTargets {
            pl1: r.pl1,
            tgp: self
                .limits
                .get(l, b, device)
                .filter(|_| !self.recheck_device)
                .and(r.tgp),
        };
        let m = r.memory;
        let memory = if m.shared {
            GpuMemory::Shared {
                used: m.used,
                limit: m.limit,
                reserved: m.reserved,
            }
        } else if let (Some(used), Some(limit)) = (m.used, m.limit) {
            GpuMemory::Measured { used, limit }
        } else if let Some(limit) = m.limit {
            GpuMemory::Capacity { limit }
        } else {
            GpuMemory::Unavailable
        };
        let mut watts = r.watts;
        let mut usage = r.usage;
        if a.fields.has(Demand::CPU_METRICS) {
            usage[0] = Self::cpu_metric(&mut self.last_usage, usage[0], now, now);
            watts[0] = Self::cpu_metric(&mut self.last_watts, watts[0], now, now);
        }
        let mut v = Readings {
            gpu_display: GpuDisplay::Live,
            models: [
                a.fields.has(Demand::CPU_METRICS).then(cpu_model).flatten(),
                r.adapter_name.map(Into::into),
            ],
            temp: r.temp,
            cpu_temp_thermal_zone: r.cpu_temp_thermal_zone,
            cpu_topology: a
                .fields
                .has(Demand::CPU_METRICS)
                .then(cpu_topology)
                .flatten(),
            rpm: r.rpm,
            usage,
            watts,
            mhz: r.mhz,
            battery: r.battery,
            charge_trend: Default::default(),
            plugged: r.plugged,
            memory,
            factory: self.factory,
        };
        if !fresh_board && v.temp[0].is_some() && !v.cpu_temp_thermal_zone {
            v.temp[0] = None;
        }
        if sampling {
            self.sleep
                .update(now, self.poll.device, &mut v, s.options.panel.sample_ms);
            let mask = [
                v.temp[1].is_some(),
                v.usage[1].is_some(),
                v.watts[1].is_some(),
                v.mhz[1].is_some(),
                v.mhz[2].is_some(),
                m.used.is_some(),
                m.limit.is_some(),
            ]
            .into_iter()
            .enumerate()
            .fold(0u8, |bits, (i, yes)| bits | ((yes as u8) << i));
            eprintln!(
                "gpu.sample {}",
                serde_json::json!({"t_ms":g.confirmed_at.as_millis()+age.as_millis(),"state":self.poll.state(),"metrics":self.poll.metrics,"limits":self.poll.limits,"valid":mask})
            );
        }
        Some(v)
    }
}

#[test]
fn rapid_renewals_never_extend_a_missing_cpu_delta() {
    let mut last = None;
    let start = Instant::now();
    assert_eq!(Adapter::cpu_metric(&mut last, None, start, start), None);
    assert_eq!(
        Adapter::cpu_metric(&mut last, Some(40), start, start),
        Some(40)
    );
    for i in 1..6 {
        let now = start + Duration::from_secs(i);
        assert_eq!(Adapter::cpu_metric(&mut last, None, now, now), Some(40));
    }
    assert_eq!(
        Adapter::cpu_metric(&mut last, None, start + REFRESH, start + REFRESH),
        None
    );
    assert_eq!(
        Adapter::cpu_metric(&mut last, Some(0), start + REFRESH, start + REFRESH),
        Some(0)
    );
}
#[test]
fn renewal_retains_only_continuously_visible_fields() {
    use openme_protocol::*;
    let l = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    let core = openme_core_domain::SimHost::isolated(0, l).unwrap();
    let s = core.current();
    let a = s.permission(Target::Full, Demand(Demand::ALL), 1);
    let p = SamplingPlan {
        id: 1,
        previous: None,
        target: Target::Full,
        profile: s.profile,
        revision: s.revision,
        fields: a.fields,
    };
    let b = BoardFrame::project(
        s,
        a,
        BoardValues {
            pl1: Some(45),
            ..Default::default()
        },
    );
    let start = Instant::now();
    let mut ad = Adapter::default();
    ad.install(s, l, p, b, start).unwrap();
    let next = Command::Preference(Preference::Theme(ThemeChoice::Dark))
        .apply(s)
        .unwrap();
    assert!(b.validate(&next, p).is_err());
    assert!(ad.renew(&next, start));
    assert!(ad.continuity(&next, l, Target::Full, a, start));
    assert!(ad.renew(s, start + REFRESH));
    assert!(ad.continuity(s, l, Target::Full, a, start + REFRESH));
    ad.last_usage = Some((start, 44));
    ad.last_watts = Some((start, 24));
    ad.factory = FactoryTargets {
        pl1: Some(45),
        tgp: Some(95),
    };
    ad.sleep.device = Some(42);
    ad.limits.remember(Limits {
        key: LimitKey::new(l, &b, 42),
        pair: (80, 15),
    });
    let mut r = Readings {
        models: [Some("CPU".into()), Some("GPU".into())],
        temp: [Some(55), Some(46)],
        cpu_temp_thermal_zone: true,
        cpu_topology: Some((16, 24)),
        rpm: [Some(1200), Some(1201)],
        usage: [Some(44), Some(60)],
        watts: [Some(24), Some(54)],
        mhz: [Some(3000); 3],
        memory: GpuMemory::Measured { used: 1, limit: 2 },
        battery: Some(71),
        charge_trend: Default::default(),
        plugged: Some(true),
        gpu_display: GpuDisplay::Live,
        factory: ad.factory,
    };
    let full = r.clone();
    ad.retain(&mut r, a.fields, start);
    assert!(r == full);
    let renewed = SamplingPlan {
        id: 2,
        previous: Some(1),
        revision: next.revision,
        ..p
    };
    assert!(ad.install(&next, l, renewed, b, start).is_err());
    let board = BoardFrame::project(&next, next.permission(Target::Full, a.fields, 2), b.values);
    ad.install(&next, l, renewed, board, start + REFRESH)
        .unwrap();
    assert_eq!(ad.last_usage, Some((start, 44)));
    assert_eq!(ad.last_watts, Some((start, 24)));
    assert!(!ad.renew(&next, start + REFRESH));
    ad.sleep.held = r.hold_values();
    r.gpu_display = ad.sleep.held.clone().unwrap();
    ad.retain(&mut r, Demand(Demand::CPU_FAN), start + REFRESH);
    assert!(ad.sleep.held.is_none());
    assert!(
        r == Readings {
            rpm: [Some(1200), None],
            ..Default::default()
        }
    );
    assert!(ad.last_usage.is_none() && ad.last_watts.is_none() && ad.limits.0.is_empty());
    ad.retain(&mut r, a.fields, start + REFRESH);
    assert!(
        r == Readings {
            rpm: [Some(1200), None],
            ..Default::default()
        }
    );
    ad.retain(&mut r, Demand::default(), start + REFRESH);
    assert!(r == Readings::default());
}
#[test]
fn renewal_rejects_expired_or_different_context() {
    use openme_protocol::*;
    let l = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    let core = openme_core_domain::SimHost::isolated(0, l).unwrap();
    let s = core.current();
    let a = s.permission(Target::Full, Demand(Demand::CPU_METRICS), 1);
    let p = SamplingPlan {
        id: 1,
        previous: None,
        target: Target::Full,
        profile: s.profile,
        revision: s.revision,
        fields: a.fields,
    };
    let start = Instant::now();
    let mut ad = Adapter::default();
    ad.install(
        s,
        l,
        p,
        BoardFrame::project(s, a, Default::default()),
        start,
    )
    .unwrap();
    assert!(!ad.continuity(s, l, Target::Full, a, start + EXPIRY));
    assert!(!ad.continuity(s, l, Target::Mini, a, start));
    assert!(!ad.continuity(s, OperationLease { serial: 2, ..l }, Target::Full, a, start));
    assert!(!ad.continuity(s, l, Target::Full, PlanAck { id: 2, ..a }, start));
    assert!(ad.valid_frame(s));
    let mut selected = s.clone();
    selected.book = s.book.selection();
    assert!(s.book.valid());
    assert!(ad.continuity(&selected, l, Target::Full, a, start));
    let mut other = selected.clone();
    other.brightness = if s.brightness == 0 { 1 } else { 0 };
    assert!(!ad.continuity(&other, l, Target::Full, a, start));
    let mut projected = Adapter::default();
    projected
        .install(
            &selected,
            l,
            p,
            BoardFrame::project(&selected, a, Default::default()),
            start,
        )
        .unwrap();
    assert!(projected.continuity(s, l, Target::Full, a, start));
    other = s.clone();
    other.revision = Revision(0);
    assert!(!ad.continuity(&other, l, Target::Full, a, start));
    assert!(!ad.expired(start + Duration::from_millis(13999)));
    assert!(ad.expired(start + EXPIRY));
    for change in 0..13 {
        let mut next = Command::Preference(Preference::Theme(ThemeChoice::Dark))
            .apply(s)
            .unwrap();
        match change {
            0 => next.mode = (s.mode + 1) % 3,
            5 => next.brightness = 13,
            6 => {
                next.light = 1;
                next.color = 3;
            }
            7 => next.mode = 3,
            8 => next.low = !s.low,
            9 => next.refresh = 60,
            10 => next.display = "lcd:2:BOE0A1F:2560:1600".into(),
            11 => next.gpu = (s.gpu + 1) % 3,
            12 => next.switching.writable ^= 2,
            1 => next.switching.epoch += 1,
            2 => next.prefs.running_gpu += 1,
            3 => next.profile += 1,
            _ => next.fans = FanTopology::Single,
        }
        assert_eq!(
            ad.continuity(&next, l, Target::Full, a, start),
            matches!(change, 0 | 5..=12),
            "change {change}"
        );
        assert!(!ad.valid_frame(&next));
        if change == 0 {
            let mut readings = Readings::default();
            ad.factory.pl1 = Some(45);
            ad.factory.tgp = Some(95);
            readings.factory = ad.factory;
            ad.clear_old_mode(next.mode, &mut readings);
            assert!(readings.factory == FactoryTargets::default());
        }
    }
}
#[test]
fn board_frame_requires_matching_grant_before_probe() {
    use openme_protocol::*;
    let lease = OperationLease {
        serial: 1,
        generation: SessionGeneration(1),
    };
    let core = openme_core_domain::SimHost::isolated(0, lease).unwrap();
    let s = core.current();
    let fields = Demand(Demand::CPU_FAN);
    let plan = SamplingPlan {
        id: 1,
        previous: None,
        target: Target::Full,
        profile: s.profile,
        revision: s.revision,
        fields,
    };
    let ack = s.permission(plan.target, fields, 1);
    let b = BoardFrame::project(
        s,
        ack,
        BoardValues {
            rpm: [Some(2000), Some(3000)],
            ..Default::default()
        },
    );
    assert_eq!(b.values.rpm, [Some(2000), None]);
    b.validate(s, plan).unwrap();
    let mut invalid = b;
    invalid.epoch += 1;
    assert!(invalid.validate(s, plan).is_err());
}

#[test]
fn deferred_fans_hold_until_a_real_missing_board_value() {
    use openme_protocol::*;
    let lease = OperationLease {
        serial: 1,
        generation: SessionGeneration(1),
    };
    let core = openme_core_domain::SimHost::isolated(0, lease).unwrap();
    let s = core.current();
    let fields = Demand(Demand::CPU_TEMP | Demand::CPU_FAN | Demand::SECOND_FAN);
    let now = Instant::now();
    let mut adapter = Adapter::default();
    let ack = s.permission(Target::Full, fields, 1);
    let plan = SamplingPlan {
        id: 1,
        previous: None,
        target: Target::Full,
        profile: s.profile,
        revision: s.revision,
        fields: ack.fields,
    };
    let board = BoardFrame::project(
        s,
        ack,
        BoardValues {
            cpu_temp: Some(71),
            rpm: [Some(2100), Some(3200)],
            ..Default::default()
        },
    );
    adapter.install(s, lease, plan, board, now).unwrap();

    let fresh = adapter
        .read_with_board(s, lease, Target::Full, ack, 0, now, None, true)
        .unwrap();
    assert_eq!(fresh.rpm, [Some(2100), Some(3200)]);
    assert_eq!(fresh.temp[0], Some(71));

    let stale = adapter
        .read_with_board(s, lease, Target::Full, ack, 1, now, None, false)
        .unwrap();
    assert_eq!(stale.rpm, [None, None]);
    assert_eq!(stale.temp[0], None);

    let next_ack = s.permission(Target::Full, fields, 2);
    let next_plan = SamplingPlan {
        id: 2,
        previous: Some(1),
        ..plan
    };
    let next_board = BoardFrame::project(
        s,
        next_ack,
        BoardValues {
            cpu_temp: Some(72),
            rpm: [Some(2200), Some(3300)],
            ..Default::default()
        },
    );
    adapter
        .install(s, lease, next_plan, next_board, now)
        .unwrap();
    let renewed = adapter
        .read_with_board(s, lease, Target::Full, next_ack, 2, now, None, true)
        .unwrap();
    assert_eq!(renewed.rpm, [Some(2200), Some(3300)]);
    assert_eq!(renewed.temp[0], Some(72));

    let mut trends = openme_ui_core::view::Trends::default();
    trends.push(1, &fresh);
    trends.push(2, &stale);
    let mut repeated = openme_ui_core::view::Trends::default();
    repeated.push(1, &fresh);
    repeated.push(2, &fresh);
    assert!(trends != repeated);
    let mut state = super::State::default();
    super::publish_reading(&mut state, fields, 1, fresh.clone(), true);
    super::publish_reading(&mut state, fields, 2, stale, false);
    assert_eq!(state.readings.rpm, fresh.rpm);
    assert_eq!(state.readings.temp[0], Some(71));
    repeated.retain(fields);
    assert!(state.trends == repeated);
    repeated.push(3, &renewed);
    super::publish_reading(&mut state, fields, 3, renewed.clone(), true);
    assert_eq!(state.readings.rpm, renewed.rpm);
    assert_eq!(state.readings.temp[0], Some(72));
    let missing = Readings::default();
    repeated.push(4, &missing);
    super::publish_reading(&mut state, fields, 4, missing.clone(), true);
    repeated.push(5, &missing);
    super::publish_reading(&mut state, fields, 5, missing, false);
    repeated.retain(fields);
    assert_eq!(state.readings.rpm, [None, None]);
    assert!(state.trends == repeated);
}
#[test]
fn returning_to_cached_mode_in_d3_requires_fresh_device_match() {
    use openme_protocol::*;
    let l = OperationLease {
        serial: 2,
        generation: SessionGeneration(3),
    };
    let mut s = openme_core_domain::SimHost::isolated(0, l)
        .unwrap()
        .current()
        .clone();
    let mut ad = Adapter::default();
    let begin = Instant::now();
    let mut r = Readings::default();
    for (id, mode, expected) in [
        (1, 1, Some(95)),
        (2, 0, None),
        (3, 1, Some(95)),
        (4, 1, None),
    ] {
        s = Command::Mode(mode).apply(&s).unwrap();
        let now = begin + Duration::from_secs(id);
        let ack = s.permission(
            Target::Full,
            Demand(Demand::GPU_METRICS | Demand::FACTORY),
            id,
        );
        let p = SamplingPlan {
            id,
            previous: (id > 1).then_some(id - 1),
            target: Target::Full,
            profile: s.profile,
            revision: s.revision,
            fields: ack.fields,
        };
        let b = BoardFrame::project(&s, ack, Default::default());
        ad.clear_old_mode(mode, &mut r);
        if id == 2 {
            assert!(r.factory.tgp.is_none());
        }
        ad.install(&s, l, p, b, now).unwrap();
        if id == 1 {
            ad.sleep.device = Some(42);
            ad.limits.remember(Limits {
                key: LimitKey::new(l, &b, 42),
                pair: (80, 15),
            });
        }
        ad.mock_gate(if id == 4 {
            || Some((43, false))
        } else {
            || Some((42, false))
        });
        r = ad.read(&s, l, Target::Full, ack, id, now, None).unwrap();
        assert_eq!(r.factory.tgp, expected, "step {id}");
        assert!(!ad.poll.metrics && !ad.poll.limits);
    }
    assert!(ad.limits.0.is_empty());
}
#[test]
fn factory_cache_cannot_cross_authority_or_reprobe() {
    use openme_protocol::*;
    let l = OperationLease {
        serial: 1,
        generation: SessionGeneration(2),
    };
    let core = openme_core_domain::SimHost::isolated(0, l).unwrap();
    let s = core.current();
    let now = Instant::now();
    let mut b = BoardFrame::project(
        s,
        s.permission(Target::Full, Demand(Demand::FACTORY), 2),
        Default::default(),
    );
    let v = Limits {
        key: LimitKey::new(l, &b, 42),
        pair: (80, 15),
    };
    assert!(v.valid(l, &b, Some(42)));
    let plan = SamplingPlan {
        id: 2,
        previous: Some(1),
        target: Target::Full,
        profile: s.profile,
        revision: s.revision,
        fields: b.ack.fields,
    };
    let mut adapter = Adapter::default();
    adapter.install(s, l, plan, b, now).unwrap();
    let Some((at, _, _, source)) = adapter.state.as_mut() else {
        panic!()
    };
    *at = now;
    *source = LiveSource::gated(|| panic!("factory-only plan must not touch GPU"));
    adapter.sleep.device = Some(42);
    adapter.limits.remember(v);
    let result = adapter
        .read(s, l, Target::Full, b.ack, 0, now, None)
        .unwrap();
    assert_eq!(result.factory.tgp, Some(95));
    assert_eq!(result.factory.pl1, None);
    let mut display = result;
    adapter.retain(&mut display, b.ack.fields, now + REFRESH);
    assert_eq!(display.factory.tgp, Some(95));
    for i in 1..=5 {
        let at = now + REFRESH * i;
        let p = SamplingPlan {
            id: 2 + i as u64,
            previous: Some(1 + i as u64),
            ..plan
        };
        let next = BoardFrame::project(s, s.permission(Target::Full, p.fields, p.id), b.values);
        adapter.install(s, l, p, next, at).unwrap();
        adapter.retain(&mut display, b.ack.fields, at);
        assert_eq!(display.factory.tgp, Some(95));
        assert!(!adapter.limits.0.is_empty());
    }
    for mode in 0..3 {
        for plugged in [None, Some(true), Some(false)] {
            let mut frame = b;
            frame.mode = mode;
            frame.values.plugged = plugged;
            let pair = (
                80 + mode as u16,
                match plugged {
                    None => 15,
                    Some(true) => 16,
                    Some(false) => 17,
                },
            );
            adapter.limits.remember(Limits {
                key: LimitKey::new(l, &frame, 42),
                pair,
            });
        }
    }
    assert_eq!(adapter.limits.0.len(), 9);
    adapter.clear_old_mode((b.mode + 1) % 3, &mut display);
    assert!(display.factory.tgp.is_none());
    for scope in 0..7 {
        let mut cache = LimitCache(adapter.limits.0.clone());
        let mut f = b;
        let mut lease = l;
        match scope {
            0 => lease.serial += 1,
            1 => f.epoch += 1,
            2 => f.running += 1,
            3 => f.ack.allow_gpu = false,
            4 => f.ack.sample_gpu = false,
            5 => f.ack.fields = Demand(0),
            _ => (),
        }
        cache.restrict(lease, &f, Some(if scope == 6 { 43 } else { 42 }));
        assert!(cache.0.is_empty());
    }
    for (plugged, boost) in [(None, 15), (Some(true), 16), (Some(false), 17)] {
        let mut f = b;
        f.mode = 2;
        f.values.plugged = plugged;
        assert_eq!(adapter.limits.get(l, &f, Some(42)), Some((82, boost)));
    }
    assert!(adapter
        .read(
            s,
            l,
            Target::Full,
            adapter.state.as_ref().unwrap().1.ack,
            0,
            now + REFRESH * 5 + EXPIRY,
            None
        )
        .is_none());
    assert!(adapter.limits.0.is_empty());
    assert!(!v.valid(l, &b, None) && !v.valid(l, &b, Some(43)));
    b.values.plugged = Some(true);
    assert!(!v.valid(l, &b, Some(42)));
    let ac = Limits {
        key: LimitKey::new(l, &b, 42),
        ..v
    };
    b.values.plugged = Some(false);
    assert!(!ac.valid(l, &b, Some(42)));
    b.values.plugged = None;
    b.ack.sample_gpu = false;
    assert!(!v.valid(l, &b, Some(42)));
    b.ack.sample_gpu = true;
    assert!(!v.valid(OperationLease { serial: 2, ..l }, &b, Some(42)));
    b.mode += 1;
    assert!(!v.valid(l, &b, Some(42)));
    b.mode -= 1;
    b.epoch += 1;
    assert!(!v.valid(l, &b, Some(42)));
    b.epoch -= 1;
    b.running += 1;
    assert!(!v.valid(l, &b, Some(42)));
    b.running -= 1;
    b.ack.allow_gpu = false;
    assert!(!v.valid(l, &b, Some(42)));
}

#[test]
fn charge_and_ui_revisions_preserve_live_samples_but_renew_grants() {
    use openme_protocol::*;
    let l = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    let mut s = openme_core_domain::SimHost::isolated(0, l)
        .unwrap()
        .current()
        .clone();
    s.percent = None;
    let now = Instant::now();
    let mut ad = Adapter::default();
    let mut r = Readings {
        temp: [Some(59), Some(57)],
        usage: [Some(42), Some(23)],
        watts: [Some(26), Some(45)],
        ..Default::default()
    };
    let before = r.clone();
    let mut trends = openme_ui_core::view::Trends::default();
    trends.push(1, &r);
    let original = trends.clone();
    let mut ack = s.permission(Target::Full, Demand(Demand::ALL), 1);
    for (idx, percent) in [None, Some(60), Some(80), Some(100)]
        .into_iter()
        .enumerate()
    {
        if idx > 0 {
            s = Command::Battery(percent.unwrap()).apply(&s).unwrap();
            assert!(ad.continuity(&s, l, Target::Full, ack, now));
            assert!(ad.renew(&s, now));
            assert!(!ad.valid_frame(&s));
            let mut ui = s.clone();
            ui.toggles[0] = !s.toggles[0];
            ui.prefs.icc = IccProfile::Factory;
            ui.mini.effective.top.reverse();
            ui.mini.source = MiniSource::Saved;
            ui.tiles = vec![TileId::Gpu, TileId::Cpu].try_into().unwrap();
            ui.plugins
                .edit(PluginEdit::Enable(PluginId::Mint, true), &mut ui.tiles)
                .unwrap();
            assert!(ui.book.create("sample", ui.book.saved));
            assert!(ui.valid());
            ui.display = "lcd:2:BOE0A1F:2560:1600".into();
            let same = ad.continuity(&ui, l, Target::Full, ack, now);
            Adapter::retain_panel_samples(same, &mut r, &mut trends);
            trends.retain(ack.fields);
            assert!(trends == original);
            let mut changed = ui.clone();
            changed.switching.epoch += 1;
            let mut discarded = trends.clone();
            Adapter::retain_panel_samples(
                ad.continuity(&changed, l, Target::Full, ack, now),
                &mut r.clone(),
                &mut discarded,
            );
            assert!(discarded == Default::default() && discarded != original);
            ad.retain(&mut r, ack.fields, now);
            assert!(r == before);
        }
        let id = idx as u64 + 1;
        ack = s.permission(Target::Full, ack.fields, id);
        let p = SamplingPlan {
            id,
            previous: (id > 1).then_some(id - 1),
            target: Target::Full,
            profile: s.profile,
            revision: s.revision,
            fields: ack.fields,
        };
        ad.install(
            &s,
            l,
            p,
            BoardFrame::project(&s, ack, Default::default()),
            now,
        )
        .unwrap();
        if idx > 0 {
            assert_eq!(ad.last_usage, Some((now, 42)));
        }
        ad.last_usage = Some((now, 42));
    }
}

#[test]
fn flight_returns_reader_and_bounded_cpu_power_without_accepting_stale_data() {
    use super::{Cadence, Clock, MockSampler, Slot};
    use openme_protocol::*;
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    let core = openme_core_domain::SimHost::isolated(0, lease).unwrap();
    let s = core.current();
    let next = Command::Preference(Preference::PresentedMini(!s.options.last_mini))
        .apply(s)
        .unwrap();
    let target = Target::Full;
    let grant = s.permission(target, Demand(Demand::ALL), 1);
    let plan = SamplingPlan {
        id: 1,
        previous: None,
        target,
        fields: grant.fields,
        profile: s.profile,
        revision: s.revision,
    };
    let frame = BoardFrame::project(s, grant, BoardValues::default());
    let at = Instant::now();
    let c = Clock {
        lease,
        target,
        grant,
        profile: s.profile,
        running_gpu: s.prefs.running_gpu,
        gpu_epoch: s.switching.epoch,
        fans: s.fans,
        factory_mode: Some(s.mode),
    };
    let mut sampler = MockSampler::default();
    sampler.adapter.install(s, lease, plan, frame, at).unwrap();
    // Return before invoking any OS reader, including CPU counters.
    let ad = &mut sampler.adapter;
    ad.empty_read = true;
    ad.last_usage = Some((at, 42));
    ad.sleep.device = Some(42);
    ad.limits.remember(Limits {
        key: LimitKey::new(lease, &frame, 42),
        pair: (80, 15),
    });
    assert_eq!(Adapter::cpu_metric(&mut ad.last_watts, None, at, at), None);
    assert_eq!(
        Adapter::cpu_metric(&mut ad.last_watts, Some(27), at, at),
        Some(27)
    );
    let slot = Slot {
        cadence: Cadence::next(None, at, true).unwrap().0,
        advance: 1,
        tick: 2,
        first: false,
        fresh_board: true,
    };
    sampler.launch(c, s, slot).unwrap();
    let mut f = sampler.flight.take().unwrap();
    while !f.done() {
        assert!(at.elapsed() < Duration::from_secs(3));
        std::thread::yield_now();
    }
    assert!(!f.accepts(Some(c), s, at));
    f.cancel();
    let ad = &mut sampler.adapter;
    let mut changed = next.clone();
    changed.switching.epoch += 1;
    assert!(!f.recover(ad, &changed, at));
    assert!(!f.recover(ad, &next, at + EXPIRY));
    assert!(f.recover(ad, &next, at + Duration::from_secs(1)));
    assert!(!f.recover(ad, &next, at));
    let p = SamplingPlan {
        previous: Some(1),
        id: 2,
        revision: next.revision,
        ..plan
    };
    let board = BoardFrame::project(
        &next,
        next.permission(target, grant.fields, 2),
        frame.values,
    );
    let now = at + Duration::from_secs(1);
    ad.install(&next, lease, p, board, now).unwrap();
    assert_eq!(ad.origin, Some(at));
    assert_eq!(
        ad.state.as_ref().unwrap().1.confirmed_at,
        Duration::from_secs(1)
    );
    assert_eq!(ad.last_usage, Some((at, 42)));
    assert_eq!(ad.sleep.device, Some(42));
    assert_eq!(ad.limits.get(lease, &board, Some(42)), Some((80, 15)));
    let mut data = Readings::default();
    data.watts[0] = Some(27);
    let mut state = super::State::default();
    let mut expected = openme_ui_core::view::Trends::default();
    for tick in 1..=2 {
        expected.push(tick, &data);
        data.watts[0] = Adapter::cpu_metric(&mut ad.last_watts, None, now, now);
        super::publish_reading(&mut state, grant.fields, tick, data.clone(), true);
    }
    expected.retain(grant.fields);
    assert!(state.trends == expected);
    assert_eq!(
        Adapter::cpu_metric(&mut ad.last_watts, None, now, at + REFRESH),
        None
    );
}

#[test]
fn q72_long_period_continuity_and_grant_renewal_without_fans() {
    use openme_protocol::*;
    let start = Instant::now();
    for period in [2000, 5000] {
        let mut history = SleepHistory::default();
        let mut awake = Readings::default();
        awake.watts[1] = Some(15);
        awake.memory = GpuMemory::Measured { used: 3, limit: 10 };
        history.update(start, Some((2, true)), &mut awake, period);
        let t = start + Duration::from_millis(u64::from(period) + 5);
        let mut shown = Readings::default();
        history.update(t, Some((2, false)), &mut shown, period);
        assert!(shown.gpu_display == awake.hold_values().unwrap());
        history.update(
            t + Duration::from_millis(3001),
            Some((2, false)),
            &mut shown,
            period,
        );
        assert!(shown.gpu_display == GpuDisplay::Sleeping);
    }
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    let mut s = openme_core_domain::SimHost::isolated(0, lease)
        .unwrap()
        .current()
        .clone();
    let released = Command::Hardware {
        active: false,
        expected: s.revision,
    }
    .apply(&s)
    .unwrap();
    assert!(Adapter::compatible(&s, &released));
    let mut stale = released.clone();
    stale.switching.epoch += 1;
    assert!(!Adapter::compatible(&s, &stale));
    s.options.panel.sample_ms = 5000;
    let mut ad = Adapter::default();
    let mut id = 0;
    for tick in 0..=14 {
        let now = start + Duration::from_secs(5 * tick);
        if ad.renew(&s, now) {
            let previous = (id > 0).then_some(id);
            id += 1;
            let ack = s.permission(Target::Full, Demand(Demand::CPU_METRICS), id);
            assert!(!super::fan_tick(ack.fields));
            let plan = SamplingPlan {
                id,
                previous,
                target: Target::Full,
                profile: s.profile,
                revision: s.revision,
                fields: ack.fields,
            };
            let b = BoardFrame::project(&s, ack, BoardValues::default());
            ad.install(&s, lease, plan, b, now).unwrap();
        }
        assert!(!ad.expired(now));
    }
    assert_eq!(id, 8);
}
