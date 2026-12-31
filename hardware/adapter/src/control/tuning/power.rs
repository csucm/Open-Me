//! Bounded EC power plans. No frequency offsets, polling or driver writes.
use super::*;

const KEYS: [u16; 4] = [
    ADDR_DB_CTRL1,
    ADDR_TGP_OFFSET,
    ADDR_DB_FLAG1,
    ADDR_DB_WATTS1,
];
#[cfg(test)]
const OFF: [u8; 4] = [5, 0, 255, 0];

/// Decode only the fixed-base EC contract. The handshake may survive a
/// firmware reset independently of the control bits. It is not a latch.
/// This classification alone grants neither device access nor ownership.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixedGpuState {
    Unlatched,
    Managed { boost: u8 },
}

impl FixedGpuState {
    pub fn decode([ctrl, offset, handshake, watts]: [u8; 4]) -> Option<Self> {
        const DB: u8 = 0x02;
        const LATCH: u8 = 0x01 | 0x04; // cTGP and OEM control must agree.
        if offset != 0 || ctrl & !(LATCH | DB) != 0 {
            return None;
        }
        let enabled = ctrl & DB != 0;
        match (ctrl & LATCH, enabled, handshake, watts) {
            // No target is active. Only an idle controller may lack a handshake.
            (0, false, 0 | 255, 0) => Some(Self::Unlatched),
            (0, true, 255, GpuPower::MAX_BOOST) => Some(Self::Unlatched),
            (LATCH, false, 255, 0 | 5..=GpuPower::MAX_BOOST) => Some(Self::Managed { boost: 0 }),
            (LATCH, true, 255, 5..=GpuPower::MAX_BOOST) => Some(Self::Managed { boost: watts }),
            _ => None,
        }
    }

    pub fn ranged(
        [ctrl, offset, handshake, watts]: [u8; 4],
        [floor, max, boost]: [u8; 3],
    ) -> Option<Self> {
        if floor == 0
            || !(35..=175).contains(&max)
            || !(5..=35).contains(&boost)
            || offset > max.checked_sub(floor)?
            || ctrl & !7 != 0
            || !matches!(handshake, 0 | 255)
            || (watts != 0 && !(5..=boost).contains(&watts))
        {
            return None;
        }
        match (ctrl, handshake, watts) {
            (0, _, 0) | (2, 255, 5..=35) => Some(Self::Unlatched),
            (5, 255, _) => Some(Self::Managed { boost: 0 }),
            (7, 255, 5..=35) => Some(Self::Managed { boost: watts }),
            _ => None,
        }
    }
    pub fn applied_boost(self) -> Option<u8> {
        match self {
            Self::Unlatched => None,
            Self::Managed { boost } => Some(boost),
        }
    }
}

#[cfg(test)]
fn known_gpu(image: [u8; 4]) -> bool {
    FixedGpuState::decode(image).is_some()
}

#[test]
fn fixed_gpu_rejects_reserved_bits_partial_latches_and_invalid_limits() {
    for byte in 0..=u8::MAX {
        assert_eq!(known_gpu([byte, 0, 255, 0]), matches!(byte, 0 | 5));
        assert_eq!(known_gpu([byte, 0, 255, 25]), matches!(byte, 2 | 5 | 7));
        assert_eq!(known_gpu([0, 0, byte, 0]), matches!(byte, 0 | 255));
        assert_eq!(known_gpu([0, byte, 255, 0]), byte == 0);
        assert_eq!(known_gpu([0, 0, 255, byte]), byte == 0);
        assert_eq!(known_gpu([2, 0, 255, byte]), byte == 25);
        assert_eq!(known_gpu([7, 0, 255, byte]), (5..=25).contains(&byte));
    }
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnedGpu {
    id: u64,
    original: [u8; 4],
    #[serde(default)]
    envelope: Option<[u8; 3]>,
    // During an uncertain exchange the next explicit standard-mode request
    // may encounter either side of that exchange, never an arbitrary image.
    last: [u8; 4],
    pending: [u8; 4],
}

#[test]
fn q50_retire_only_stable_owned_gpu_reset() {
    let mut o = OwnedGpu {
        id: 42,
        original: [7, 0, 255, 10],
        envelope: None,
        last: [7, 0, 255, 25],
        pending: [7, 0, 255, 25],
    };
    for live in [o.original, OFF, [0; 4], [0, 0, 255, 0], [2, 0, 255, 25]] {
        assert!(o.reset_on_wake(42, live));
        assert!(!o.reset_on_wake(41, live));
    }
    assert!(!o.reset_on_wake(42, [7, 0, 255, 15]));
    assert!(!o.reset_on_wake(42, [0, 0, 255, 1]));
    assert!(!o.reset_on_wake(42, o.last));
    o.pending = OFF;
    assert!(!o.reset_on_wake(42, OFF));
    assert!(!o.reset_on_wake(42, [0, 0, 255, 0]));
}
impl OwnedGpu {
    fn decode(self, image: [u8; 4]) -> Option<FixedGpuState> {
        match self.envelope {
            Some(range) => FixedGpuState::ranged(image, range),
            None => FixedGpuState::decode(image),
        }
    }
    fn off(self) -> [u8; 4] {
        let offset = match self.envelope {
            Some([floor, max, _])
                if self.decode(self.original) == Some(FixedGpuState::Unlatched) =>
            {
                max.saturating_sub(floor)
            }
            _ => self.original[1],
        };
        [5, offset, 255, 0]
    }
    pub(crate) fn retained_for(self, tuning: &openme_model::Tuning) -> bool {
        self.observed_plan(self.id, self.last, tuning.turbo)
            .is_some_and(|p| p.matches_tuning(tuning))
    }
    pub(crate) fn range(self) -> [u8; 3] {
        self.envelope.unwrap_or([115, 115, 25])
    }
    pub(crate) fn for_plan(self, plan: GpuPower) -> bool {
        let Some((base, boost)) = plan.target() else {
            return false;
        };
        let envelope = self.range();
        plan.envelope() == Some(envelope)
            && self.settled()
            && self.decode(self.original).is_some()
            && base.checked_sub(envelope[0]) == Some(self.last[1])
            && self.last[3] == boost
            && self.last[0] == if boost == 0 { 5 } else { 7 }
    }
    /// Decode a confirmed write only. An EC image alone cannot establish a
    /// power envelope, and the same total may have different base/DB splits.
    pub(crate) fn observed_plan(
        self,
        id: u64,
        image: [u8; 4],
        super_perf: bool,
    ) -> Option<GpuPower> {
        if !self.matches(id, image) {
            return None;
        }
        let [floor, maximum, allowance] = self.envelope.or_else(|| GpuPower::Base.envelope())?;
        let plan = GpuPower::Ranged {
            floor,
            maximum,
            allowance,
            base: floor.checked_add(image[1])?,
            boost: self.decode(image)?.applied_boost()?,
            super_perf,
        };
        self.for_plan(plan).then_some(plan)
    }
    pub(crate) fn settled(self) -> bool {
        self.last == self.pending
            && self
                .decode(self.last)
                .and_then(FixedGpuState::applied_boost)
                .is_some()
    }
    pub(crate) fn reset_on_wake(self, id: u64, live: [u8; 4]) -> bool {
        self.id == id
            && self.last == self.pending
            && self.decode(self.original).is_some()
            && live != self.last
            && (live == self.original
                || live == self.off()
                || self.decode(live) == Some(FixedGpuState::Unlatched))
    }
    pub(crate) fn matches(self, id: u64, image: [u8; 4]) -> bool {
        self.id == id
            && self.decode(self.original).is_some()
            && self
                .decode(image)
                .and_then(FixedGpuState::applied_boost)
                .is_some()
            && image == self.last
            && self.pending == self.last
    }
}

#[derive(Clone, Copy)]
pub(super) struct Plan {
    owner: OwnedGpu,
    target: [u8; 4],
    super_perf: bool,
    restoring: bool,
}

pub(super) fn verify_retained(b: &impl Bank, e: Evidence, owner: OwnedGpu) -> Checked<()> {
    let live = e.gpu.ok_or("显卡功耗归属未确认")?;
    if e.mode.startup(true) != Some(3)
        || e.device != Some(owner.id)
        || !b.gpu_ac()
        || !b.gpu_device(owner.id, false)
        || read(b, KEYS)? != live
        || owner
            .observed_plan(owner.id, live, e.mode.0[1] & 16 != 0)
            .is_none()
    {
        return Err("显卡功耗归属未确认");
    }
    Ok(())
}

pub(super) fn prepare(b: &impl Bank, e: Evidence, gpu: GpuPower) -> Checked<Option<Plan>> {
    let retained = b.owned_gpu();
    if let Some(owner) = retained {
        verify_retained(b, e, owner)?;
    }
    if gpu == GpuPower::Keep {
        return Ok(None);
    }
    let (base, watts) = gpu.target().ok_or(DRIFT)?;
    let range = gpu.envelope().ok_or(DRIFT)?;
    let image = e.gpu.ok_or(DRIFT)?;
    let offset = base.checked_sub(range[0]).ok_or(DRIFT)?;
    let id = e.device.ok_or(DRIFT)?;
    if !b.gpu_ac()
        || !b.gpu_device(id, false)
        || FixedGpuState::ranged(image, range).is_none()
        || read(b, KEYS)? != image
    {
        return Err("GPU 功耗能力或设备状态已变化");
    }
    let owner = match retained {
        Some(owner) if owner.range() == range => owner,
        None if e.mode.table_index().is_some() => OwnedGpu {
            id,
            original: image,
            envelope: Some(range),
            last: image,
            pending: image,
        },
        _ => return Err("显卡功耗归属未确认"),
    };
    Ok(Some(Plan {
        owner,
        target: [if watts == 0 { 5 } else { 7 }, offset, 255, watts],
        super_perf: gpu.is_super(),
        restoring: false,
    }))
}

pub(super) fn exit(b: &impl Bank, index: usize) -> Checked<Option<Plan>> {
    let Some(mut owner) = b.owned_gpu() else {
        return Ok(None);
    };
    ensure(index < 3 && b.gpu_device(owner.id, true))?;
    let live = read(b, KEYS)?;
    ensure(live == owner.last || live == owner.pending)?;
    owner.last = live;
    // Never clear the handshake or restore custom DB onto battery. An
    // unlatched preimage has no trusted control setting to restore.
    let target = match owner.decode(owner.original).ok_or(DRIFT)? {
        FixedGpuState::Managed { .. } if index != 0 && b.gpu_ac() => owner.original,
        _ => owner.off(),
    };
    Ok(Some(Plan {
        owner,
        target,
        super_perf: false,
        restoring: true,
    }))
}

impl Plan {
    fn check(&self, b: &impl Bank, image: [u8; 4]) -> Checked<()> {
        ensure(
            b.authorized()
                && b.gpu_device(self.owner.id, self.restoring)
                && ((self.restoring && self.target == self.owner.off()) || b.gpu_ac())
                && read(b, KEYS)? == image,
        )
    }
    pub(super) fn verify(self, b: &impl Bank) -> Checked<()> {
        self.check(b, self.target)
    }
    pub(super) fn commit(mut self, tx: &mut Transaction<'_, impl Bank>) -> Checked<()> {
        let b = tx.bank;
        self.check(b, self.owner.last)?;
        ensure(b.read(ADDR_FAN_BOOST_CLAMP) == Some(tx.mode[1]))?;
        // Wide cTGP changes leave an unchanged Super bit alone. Fixed-base
        // DB transitions stage with Super off before a changed image.
        let wide = self
            .owner
            .envelope
            .is_some_and(|[floor, max, _]| floor < max);
        if !self.super_perf || (!wide && self.owner.last != self.target) {
            tx.set(ADDR_FAN_BOOST_CLAMP, 0x10, 0)?;
        }
        // Fixed bases have zero offset on both sides. Stage with DB off,
        // establish the handshake once, then enable only after verification.
        for (i, value) in [
            (0, 5),
            (2, 255),
            (1, self.target[1]),
            (3, self.target[3]),
            (0, self.target[0]),
        ] {
            if self.owner.last == self.target {
                break;
            }
            if self.owner.last[i] == value {
                continue;
            }
            self.check(b, self.owner.last)?;
            ensure(b.read(ADDR_FAN_BOOST_CLAMP) == Some(tx.mode[1]))?;
            self.owner.pending = self.owner.last;
            self.owner.pending[i] = value;
            b.track_gpu(Some(self.owner));
            tx.write(KEYS[i], self.owner.last[i], value)?;
            self.owner.last = self.owner.pending;
            b.track_gpu(Some(self.owner));
        }
        self.verify(b)?;
        if self.super_perf {
            tx.set(ADDR_FAN_BOOST_CLAMP, 0x10, 0x10)?;
        }
        b.track_gpu(Some(self.owner));
        Ok(())
    }
}

#[test]
fn r29_gpu_variable_exit_retains_full_base_and_rejects_bad_shapes() {
    let env = [55, 115, 25];
    let mut o = OwnedGpu {
        id: 1,
        original: [0; 4],
        last: [7, 45, 255, 15],
        pending: [7, 45, 255, 15],
        envelope: Some(env),
    };
    assert!(o.settled());
    assert!(o.for_plan(GpuPower::Ranged {
        floor: 55,
        maximum: 115,
        allowance: 25,
        base: 100,
        boost: 15,
        super_perf: false
    }));
    assert!(!o.for_plan(GpuPower::Ranged {
        floor: 55,
        maximum: 115,
        allowance: 25,
        base: 95,
        boost: 15,
        super_perf: false
    }));
    assert!(!o.for_plan(GpuPower::Dynamic(15)));
    assert!(!o.for_plan(GpuPower::Keep));
    let live = o.last;
    assert!(o.observed_plan(1, live, false).is_some());
    assert!(o.observed_plan(2, live, false).is_none());
    assert!(o.observed_plan(1, live, true).is_none());
    let mut unsettled = o;
    unsettled.pending[3] = 25;
    assert!(unsettled.observed_plan(1, live, false).is_none());
    let legacy = OwnedGpu {
        envelope: None,
        last: [7, 0, 255, 25],
        pending: [7, 0, 255, 25],
        ..o
    };
    assert_eq!(
        legacy.observed_plan(1, legacy.last, true),
        Some(GpuPower::Super.as_ranged())
    );
    assert!(legacy.for_plan(GpuPower::Super));
    assert!(!legacy.for_plan(GpuPower::Dynamic(15)));

    assert_eq!(o.off(), [5, 60, 255, 0]);
    o.original = [7, 27, 255, 15];
    assert_eq!(o.off(), [5, 27, 255, 0]);
    for image in [
        [1, 0, 255, 0],
        [7, 61, 255, 5],
        [7, 0, 1, 5],
        [128, 0, 255, 0],
        [7, 1, 255, 26],
        [7, 0, 255, 0],
    ] {
        assert_eq!(o.decode(image), None);
    }
    assert_eq!(
        FixedGpuState::ranged([2, 0, 255, 10], [80, 80, 15]),
        Some(FixedGpuState::Unlatched)
    );
}
