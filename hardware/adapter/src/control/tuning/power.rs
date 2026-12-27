//! Fixed-base EC power only. No frequency offsets, polling or driver writes.
use super::*;

const KEYS: [u16; 4] = [
    ADDR_DB_CTRL1,
    ADDR_TGP_OFFSET,
    ADDR_DB_FLAG1,
    ADDR_DB_WATTS1,
];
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

    pub fn applied_boost(self) -> Option<u8> {
        match self {
            Self::Unlatched => None,
            Self::Managed { boost } => Some(boost),
        }
    }
}

fn unlatched(image: [u8; 4]) -> bool {
    FixedGpuState::decode(image) == Some(FixedGpuState::Unlatched)
}
fn managed_image(image: [u8; 4]) -> bool {
    matches!(
        FixedGpuState::decode(image),
        Some(FixedGpuState::Managed { .. })
    )
}

// The handshake aliases a fan register on other controllers. A byte pattern
// alone is never sufficient: callers also require the exact board and GPU.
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
    pub(crate) fn settled(self) -> bool {
        self.last == self.pending && managed_image(self.last)
    }
    pub(crate) fn reset_on_wake(self, id: u64, live: [u8; 4]) -> bool {
        self.id == id
            && self.last == self.pending
            && known_gpu(self.original)
            && live != self.last
            && (live == self.original || live == OFF || unlatched(live))
    }
    pub(crate) fn matches(self, id: u64, image: [u8; 4]) -> bool {
        self.id == id
            && known_gpu(self.original)
            && managed_image(image)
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

pub(super) fn prepare(b: &impl Bank, e: Evidence, gpu: GpuPower) -> Checked<Option<Plan>> {
    ensure(b.owned_gpu().is_none())?;
    let watts = match gpu {
        GpuPower::Keep => return Ok(None),
        GpuPower::Base => 0,
        GpuPower::Dynamic(w @ 5..=25) => w,
        GpuPower::Super => 25,
        _ => return Err("动态增强额度超出范围"),
    };
    let id = e.device.ok_or(DRIFT)?;
    ensure(
        b.gpu_ac()
            && b.ram_fan_compat()
            && b.gpu_device(id, false)
            && e.mode.classic_turbo()
            && e.mode.0[7] & 128 == 0
            && known_gpu(e.gpu)
            && read(b, KEYS)? == e.gpu,
    )?;
    Ok(Some(Plan {
        owner: OwnedGpu {
            id,
            original: e.gpu,
            last: e.gpu,
            pending: e.gpu,
        },
        target: if watts == 0 { OFF } else { [7, 0, 255, watts] },
        super_perf: gpu == GpuPower::Super,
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
    let target = match FixedGpuState::decode(owner.original).ok_or(DRIFT)? {
        FixedGpuState::Managed { .. } if index != 0 && b.gpu_ac() => owner.original,
        _ => OFF,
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
                && (self.target == OFF || b.gpu_ac())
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
        // Stage with Super off whenever the DB image must change.
        if !self.super_perf || self.owner.last != self.target {
            tx.set(ADDR_FAN_BOOST_CLAMP, 0x10, 0)?;
        }
        // Fixed TGP offset is checked but never written. Stage with DB off,
        // establish the handshake once, then enable only after verification.
        for (i, value) in [(0, 5), (2, 255), (3, self.target[3]), (0, self.target[0])] {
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
