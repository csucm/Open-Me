//! Single-owner EC transactions. There is no reverse replay after an uncertain CAS.
use super::{observed, Bank, Cpu, Thermal};
use crate::board::fans as ram;
use crate::{board::ModeEvidence, driver::TuningFailure};
use openme_model::baseline::LimitsSample;
use openme_protocol::{Checked, CpuThermal, GpuPower, TuningStage};
mod power;
use openrevo_core::driver::wmi_ec::*;
pub use power::FixedGpuState;
pub(crate) use power::OwnedGpu;

const PL: [u16; 3] = [ADDR_CUSTOM_PL1, ADDR_CUSTOM_PL2, ADDR_CUSTOM_PL4];
const TURBO: [u16; 3] = [ADDR_TURBO_PL1, ADDR_TURBO_PL2, ADDR_TURBO_PL4];
const DRIFT: &str = "设备状态已变化，请重新读取";

// The mode key shares bytes with AC recovery and camera power. Its writer
// receives neither an arbitrary address nor a replacement byte.
#[derive(Clone, Copy)]
pub(crate) enum Indicator {
    Recovery,
    Camera,
}
impl Indicator {
    pub(crate) fn address(self) -> u16 {
        match self {
            Self::Recovery => ADDR_AC_RECOVERY,
            Self::Camera => ADDR_CAMERA_CUTOFF,
        }
    }
    pub(crate) fn mask(self) -> u8 {
        match self {
            Self::Recovery => MASK_QKEY_WHITE_1830,
            Self::Camera => MASK_QKEY_WHITE_1831,
        }
    }
}
const _: () = assert!(
    ADDR_AC_RECOVERY == 1830
        && ADDR_CAMERA_CUTOFF == 1831
        && MASK_QKEY_WHITE_1830 == 0x80
        && MASK_QKEY_WHITE_1831 == 0x40
        && CAMERA_CUTOFF_BITMASK & MASK_QKEY_WHITE_1831 == 0
);

// Advisory only. A failed indicator must not roll back confirmed power or
// trigger emergency cooling. Never keep writing after drift or a lost receipt.
pub(crate) fn indicators(bank: &impl Bank, custom: bool) {
    let confirmed = crate::boundary(std::panic::AssertUnwindSafe(|| {
        let fields = [Indicator::Recovery, Indicator::Camera];
        let keys = fields.map(Indicator::address);
        let mut expected = read(bank, keys)?;
        let mode = if custom { 65 } else { 64 };
        for (i, field) in fields.into_iter().enumerate() {
            let old = expected[i];
            if (old & field.mask() != 0) == custom {
                continue;
            }
            ensure(bank.authorized() && bank.read(ADDR_CUSTOM_MODE) == Some(mode))?;
            ensure(bank.toggle_indicator(field, old))?;
            expected[i] ^= field.mask();
            ensure(bank.read(keys[i]) == Some(expected[i]))?;
        }
        ensure(read(bank, keys)? == expected)
    }));
    if confirmed.is_err() {
        eprintln!("mode indicator unconfirmed");
    }
}

fn read<const N: usize>(b: &impl Bank, keys: [u16; N]) -> Checked<[u8; N]> {
    let mut bytes = [0; N];
    for (v, k) in bytes.iter_mut().zip(keys) {
        *v = b.read(k).ok_or(DRIFT)?;
    }
    Ok(bytes)
}
fn table(b: &impl Bank) -> Checked<[u8; 96]> {
    read(b, std::array::from_fn(|i| 3840 + i as u16))
}
fn ensure(ok: bool) -> Checked<()> {
    ok.then_some(()).ok_or(DRIFT)
}

/// Held only by the resident board, never serialized or printed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Evidence {
    pub mode: ModeEvidence,
    pub limits: [u8; 7],
    /// Raw office/balance bytes from the very same stable pair as turbo.
    pub office_balance: [u8; 6],
    pub turbo_tcc: Option<u8>,
    pub power: u8,
    pub fans: Option<[u8; 96]>,
    pub device: Option<u64>,
    pub gpu: Option<[u8; 4]>,
}

impl Evidence {
    pub(crate) fn factory_limits(self) -> [u8; 9] {
        let [a, b, c, d, e, f] = self.office_balance;
        let [_, _, _, _, x, y, z] = self.limits;
        [a, b, c, d, e, f, x, y, z]
    }
}
struct Transaction<'a, B> {
    bank: &'a B,
    attempted: bool,
    stage: TuningStage,
    mode: [u8; 11],
}
pub(crate) fn cooling(b: &impl Bank) -> bool {
    if !b.emergency_authorized() {
        return false;
    }
    let Some(old) = b.read(ADDR_FAN_BOOST_CLAMP) else {
        return false;
    };
    if old == 255 {
        return false;
    }
    let target = old | 0x40;
    target != 255
        && b.emergency_authorized()
        && (target == old || b.exchange(ADDR_FAN_BOOST_CLAMP, old, target))
        && b.read(ADDR_FAN_BOOST_CLAMP) == Some(target)
}
pub(crate) fn recovery_refusal(
    bank: &impl Bank,
    isolated: bool,
    reason: &'static str,
) -> TuningFailure {
    if isolated {
        TuningFailure::Protected {
            reason,
            cooling_confirmed: cooling(bank),
        }
    } else {
        TuningFailure::Rejected(reason)
    }
}
fn run<B: Bank>(
    bank: &B,
    mode: ModeEvidence,
    op: impl FnOnce(&mut Transaction<B>) -> Checked<()>,
) -> Result<(), TuningFailure> {
    let mut tx = Transaction {
        bank,
        mode: mode.0,
        attempted: false,
        stage: TuningStage::Mode,
    };
    crate::boundary(std::panic::AssertUnwindSafe(|| op(&mut tx))).map_err(|reason| {
        if tx.attempted {
            TuningFailure::Unknown {
                stage: tx.stage,
                cooling_confirmed: crate::boundary(std::panic::AssertUnwindSafe(|| {
                    Ok(cooling(bank))
                }))
                .unwrap_or(false),
            }
        } else {
            TuningFailure::Rejected(reason)
        }
    })
}
impl<B: Bank> Transaction<'_, B> {
    fn write(&mut self, key: u16, old: u8, new: u8) -> Checked<()> {
        // The EC may consume a pulse between the snapshot and the CAS.
        // Never accept changes to persistent bits or a newly asserted pulse.
        let latest = self.bank.read(key).ok_or(DRIFT)?;
        ensure(observed(key, old, latest) && self.bank.authorized())?;
        // Trigger bytes are pulses even when their last value is still visible.
        if old != new || key == ADDR_TRIGGER_BYTE || (key == ADDR_TURBO_TRIGGER_1115 && new == 1) {
            self.attempted = true;
            ensure(self.bank.exchange(key, latest, new))?;
        }
        let live = self.bank.read(key).ok_or(DRIFT)?;
        ensure(super::Change { key, old, new }.confirmed(live))?;
        if key == ADDR_TRIGGER_BYTE {
            self.mode[4] = live;
        }
        Ok(())
    }
    fn set(&mut self, key: u16, mask: u8, bits: u8) -> Checked<()> {
        let i = ModeEvidence::KEYS
            .iter()
            .position(|k| *k == key)
            .ok_or(DRIFT)?;
        ensure(bits & !mask == 0)?;
        let old = self.mode[i];
        let new = (old & !mask) | bits;
        if matches!(i, 0 | 1 | 2 | 4 | 7 | 8) {
            ensure(old != 255 && new != 255)?;
        }
        self.write(ModeEvidence::KEYS[i], old, new)?;
        if key != ADDR_TRIGGER_BYTE {
            self.mode[i] = new;
        }
        Ok(())
    }
    fn controls(&mut self, office: bool) -> Checked<()> {
        // The final two keys are advisory indicators only.
        for (i, key) in ModeEvidence::KEYS.into_iter().take(9).enumerate() {
            let value = self.bank.read(key).ok_or(DRIFT)?;
            let new = self.mode[i];
            ensure(if office {
                super::Change { key, old: new, new }.confirmed(value)
            } else {
                observed(key, new, value)
            })?;
            if key == ADDR_TRIGGER_BYTE {
                self.mode[i] = value;
            }
        }
        ensure(self.bank.authorized())
    }
    fn load(&mut self, old: &[u8; 96], new: &[u8; 96], custom: bool) -> Checked<()> {
        ensure(
            new[95] != 0
                && if custom {
                    ram::custom(new)
                } else {
                    crate::board::factory_shape(new)
                },
        )?;
        ensure(
            self.mode[8] == 4
                || (self.mode[8] == 0 && custom && self.bank.firmware_fans() && *old == [0; 96]),
        )?;
        self.set(ADDR_FAN_TABLE_LATCH, 255, 0)?;
        for (i, &byte) in new.iter().enumerate() {
            ensure(self.bank.read(ADDR_FAN_TABLE_LATCH) == Some(0))?;
            self.write(3840 + i as u16, old[i], byte)?;
        }
        ensure(table(self.bank)? == *new)?;
        ensure(self.bank.read(ADDR_FAN_TABLE_LATCH) == Some(0))?;
        if self.bank.firmware_fans() {
            ensure(
                self.bank.read(ADDR_AP_OEM_BYTE) == Some(self.mode[0])
                    && self.bank.read(ADDR_FAN_BOOST_CLAMP) == Some(self.mode[1])
                    && self.bank.read(ADDR_CUSTOM_MODE) == Some(self.mode[6]),
            )?;
        }
        if custom {
            self.set(ADDR_FAN_ISOLATED, 128, 128)?;
        }
        self.set(ADDR_FAN_TABLE_LATCH, 255, 4)?;
        ensure(table(self.bank)? == *new)
    }
}

pub(crate) fn apply(
    bank: &impl Bank,
    base: Evidence,
    cpu: Cpu,
    fans: Option<&[u8; 96]>,
    factory: Option<&[u8; 96]>,
    thermal_mode: CpuThermal,
    thermal: Option<Thermal>,
    gpu: GpuPower,
) -> Result<(), TuningFailure> {
    let result = run(bank, base.mode, |tx| {
        let [a, b, c, tcc, x, y, z] = base.limits;
        let source = base.turbo_tcc;
        let mut current = [a, b, c];
        let turbo = [x, y, z];
        let verified = source.is_some_and(|source| match thermal {
            Some(Thermal::Offset(100 | 105)) => (1..=30).contains(&(source & 127)),
            Some(Thermal::Literal) => (60..=105).contains(&(source & 127)),
            _ => false,
        });
        let LimitsSample::Observed(seed_limits) = LimitsSample::factory(turbo) else {
            return Err("原厂功耗读数无效");
        };
        let valid = |p| matches!(LimitsSample::classify(p), LimitsSample::Observed(_));
        let target = cpu.pl.map(|v| v as u8);
        ensure(
            cpu.pl == target.map(u16::from)
                && valid(target)
                && (100..=12700).contains(&cpu.step_ms)
                && cpu.step_ms % 100 == 0,
        )?;
        let seed = current == [0; 3];
        if seed && !base.mode.classic_turbo() {
            return Err("请先切换到原厂狂暴档，再重新读取");
        }
        ensure(seed || valid(current))?;
        let final_tcc = match thermal_mode {
            CpuThermal::Keep if tcc & 128 == 0 => tcc,
            CpuThermal::Factory if verified => source.ok_or(DRIFT)? & 127,
            CpuThermal::Target(n) if verified => thermal
                .ok_or(DRIFT)?
                .encode(Some(n), source.ok_or(DRIFT)?)?,
            _ => return Err("温控原值或恢复源未确认"),
        };
        let restore = fans.is_none() && tx.mode[7] & 128 != 0;
        ensure(base.mode.startup(true).is_some() && base.mode.custom_slot())?;
        if restore || fans.is_some() {
            ensure(fans.is_none_or(|t| ram::custom(t) && t[95] != 0))?;
            if bank.firmware_fans() {
                ensure(ram::ready(base.mode, base.fans.as_ref().ok_or(DRIFT)?))?;
            } else {
                ensure(tx.mode[8] == 4 && factory.is_some_and(crate::board::factory_shape))?;
            }
            if fans.is_some() && tx.mode[1] & 0x40 != 0 {
                return Err("强冷已开启，请关闭后再应用曲线");
            }
        }
        let power = power::prepare(bank, base, gpu)?;
        let stable = |p, tx: &mut Transaction<'_, _>| -> Checked<()> {
            let latest = ModeEvidence(read(bank, ModeEvidence::KEYS)?);
            ensure(latest.follows(ModeEvidence(tx.mode)))?;
            tx.mode = latest.0;
            ensure(
                bank.authorized()
                    && read(bank, [1996])? == [base.power]
                    && read(bank, PL)? == p
                    && read(bank, TURBO)? == turbo
                    && bank.read(ADDR_CUSTOM_TCC) == Some(tcc)
                    && (thermal_mode == CpuThermal::Keep || bank.read(ADDR_TURBO_TCC) == source),
            )
        };
        let using_table = restore || fans.is_some();
        if using_table {
            ensure(Some(table(bank)?) == base.fans)?;
        }
        stable(current, tx)?;
        if seed {
            tx.stage = TuningStage::Seed;
            for i in [2, 1, 0] {
                tx.write(PL[i], current[i], seed_limits[i])?;
                current[i] = seed_limits[i];
                stable(current, tx)?;
            }
        }
        let mut expected = None;
        if restore {
            tx.stage = TuningStage::Fans;
            if !bank.firmware_fans() {
                let target = factory.ok_or(DRIFT)?;
                tx.load(base.fans.as_ref().ok_or(DRIFT)?, target, false)?;
                expected = Some(target);
            }
            tx.set(ADDR_FAN_ISOLATED, 128, 0)?;
        }
        // Establish software ownership before configuring the inactive bank.
        tx.stage = TuningStage::Mode;
        tx.set(ADDR_AP_OEM_BYTE, 0x81, 0x81)?;
        tx.stage = TuningStage::Cpu;
        let order = if target[1] > current[1] {
            [2, 1, 0]
        } else {
            [0, 1, 2]
        };
        for i in order {
            ensure(read(bank, PL)? == current)?;
            tx.write(PL[i], current[i], target[i])?;
            current[i] = target[i];
        }
        tx.stage = TuningStage::Thermal;
        if thermal_mode != CpuThermal::Keep {
            tx.write(ADDR_CUSTOM_TCC, tcc, final_tcc)?;
        }
        // Leave office-only bits behind on a full entry. Preserve boost,
        // Super and all adjacent controls during an in-place power edit.
        if base.mode.table_index() == Some(0) {
            tx.stage = TuningStage::Mode;
            tx.set(ADDR_FAN_BOOST_CLAMP, 0xa0, 0)?;
        }
        if let Some(plan) = power {
            tx.stage = TuningStage::Gpu;
            plan.commit(tx)?;
        }
        tx.stage = TuningStage::Trigger;
        tx.set(ADDR_MODE_INDEX, 0x1e, 0x10)?;
        tx.set(ADDR_TURBO_TRIGGER_1115, 255, 0)?;
        tx.set(ADDR_TRIGGER_BYTE, 0x28, 0x20)?;
        // Commit the power image before selecting the slot. A lost pulse
        // receipt must never activate a half-configured custom slot.
        tx.stage = TuningStage::Mode;
        tx.set(ADDR_CUSTOM_MODE, 255, 65)?;
        tx.stage = TuningStage::Ramp;
        tx.set(
            ADDR_FAN_RAMP_RATE,
            255,
            128 | if cpu.smooth {
                (cpu.step_ms / 100) as u8
            } else {
                1
            },
        )?;
        if let Some(curve) = fans {
            tx.stage = TuningStage::Fans;
            tx.load(base.fans.as_ref().ok_or(DRIFT)?, curve, true)?;
            expected = Some(curve);
        }
        tx.stage = TuningStage::Verify;
        for _ in 0..2 {
            if let Some(plan) = power {
                plan.verify(bank)?;
            } else if let Some(owner) = bank.owned_gpu() {
                power::verify_retained(bank, base, owner)?;
            }
            ensure(
                read(bank, PL)? == target
                    && read(bank, TURBO)? == turbo
                    && read(bank, [ADDR_CUSTOM_TCC, 1996])? == [final_tcc, base.power]
                    && (thermal_mode == CpuThermal::Keep || bank.read(ADDR_TURBO_TCC) == source)
                    && expected.is_none_or(|v| table(bank).as_ref() == Ok(v)),
            )?;
            tx.controls(false)?;
        }
        indicators(bank, true);
        Ok(())
    });
    if fans.is_none() && base.mode.0[7] != 255 && base.mode.0[7] & 128 != 0 {
        if let Err(TuningFailure::Rejected(reason)) = result {
            return Err(TuningFailure::Protected {
                reason,
                cooling_confirmed: cooling(bank),
            });
        }
    }
    result
}

/// One native transition for manual requests, key presses and resident actions.
pub(crate) fn preset(
    bank: &impl Bank,
    index: usize,
    mode: ModeEvidence,
    factory: Option<&[u8; 96]>,
) -> Checked<()> {
    let isolated = mode.0[7] != 255 && mode.0[7] & 128 != 0;
    let result = run(bank, mode, |tx| {
        ensure(index < 3 && mode.startup(true).is_some() && bank.authorized())?;
        ensure((mode.0[4] & !0x28 | if index == 0 { 0x28 } else { 0x20 }) != 255)?;
        for _ in 0..2 {
            let latest = ModeEvidence(read(bank, ModeEvidence::KEYS)?);
            ensure(latest.follows(ModeEvidence(tx.mode)) && bank.authorized())?;
            tx.mode = latest.0;
        }
        let deferred = index == 1 && bank.owned_gpu().is_some() && !bank.gpu_ac();
        let release = if deferred {
            None
        } else {
            power::exit(bank, index)?
        };
        if isolated && !bank.firmware_fans() {
            let target = factory.ok_or("无有效的本机风扇恢复表")?;
            let old = table(bank)?;
            ensure(crate::board::factory_shape(target) && table(bank)? == old)?;
            if !bank.mark_factory_load(target) {
                return Err(super::MANUAL);
            }
            tx.load(&old, target, false)?;
        }
        if let Some(plan) = release {
            plan.commit(tx)?;
        }
        tx.set(
            ADDR_AP_OEM_BYTE,
            if mode.custom_slot() { 0x81 } else { 1 },
            1,
        )?;
        tx.set(ADDR_FAN_BOOST_CLAMP, 0xb0, [0xa0, 0, 0x10][index])?;
        tx.set(ADDR_MODE_INDEX, 0x1e, if index == 2 { 16 } else { 0 })?;
        tx.set(ADDR_FAN_RAMP_RATE, 255, if index == 2 { 0 } else { 0x83 })?;
        tx.set(ADDR_TURBO_TRIGGER_1115, 255, u8::from(index == 0))?;
        tx.set(
            ADDR_TRIGGER_BYTE,
            0x28,
            if index == 0 { 0x28 } else { 0x20 },
        )?;
        if mode.custom_slot() {
            for _ in 0..3 {
                let current = bank
                    .read(ADDR_CUSTOM_MODE)
                    .filter(|&v| v != 255)
                    .ok_or(DRIFT)?;
                tx.mode[6] = current;
                if current & 0x3f == 0 {
                    break;
                }
                ensure(bank.authorized() && bank.read(ADDR_CUSTOM_MODE) == Some(current))?;
                tx.attempted = true;
                ensure(bank.exchange(ADDR_CUSTOM_MODE, current, 0x40))?;
                tx.mode[6] = 0x40;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            ensure(tx.mode[6] == 0x40 && bank.read(ADDR_CUSTOM_MODE) == Some(0x40))?;
        }
        if isolated {
            tx.set(ADDR_FAN_ISOLATED, 128, 0)?;
        }
        let release = if deferred {
            tx.controls(false)?;
            let plan = power::exit(bank, index)?.ok_or(DRIFT)?;
            plan.commit(tx)?;
            Some(plan)
        } else {
            release
        };
        for _ in 0..2 {
            if isolated && !bank.firmware_fans() {
                ensure(Some(&table(bank)?) == factory)?;
            }
            if let Some(plan) = release {
                plan.verify(bank)?;
            }
            tx.controls(index == 0)?;
        }
        if release.is_some() {
            bank.track_gpu(None);
        }
        indicators(bank, false);
        Ok(())
    });
    if isolated && matches!(result, Err(TuningFailure::Rejected(_))) {
        let _ = cooling(bank);
    }
    result.map_err(|e| match e {
        TuningFailure::Rejected(reason) | TuningFailure::ClockBlocked(reason) => reason,
        TuningFailure::Protected { .. } | TuningFailure::Unknown { .. } => super::MANUAL,
    })
}

#[test]
fn r33_chain_cas_rejects_reassertion_after_consumed_pulse() {
    struct Reasserted;
    impl Bank for Reasserted {
        fn authorized(&self) -> bool {
            true
        }
        fn read(&self, key: u16) -> Option<u8> {
            assert_eq!(key, ADDR_TRIGGER_BYTE);
            Some(0) // consumed between stable sample and final pre-read
        }
        fn exchange(&self, key: u16, expected: u8, _: u8) -> bool {
            // A different writer reasserted the pulse during authorization.
            observed(key, expected, 0x20)
        }
    }
    let mut tx = Transaction {
        bank: &Reasserted,
        attempted: false,
        stage: TuningStage::Trigger,
        mode: [0; 11],
    };
    assert!(tx.write(ADDR_TRIGGER_BYTE, 0x20, 0x20).is_err());
    assert!(tx.attempted);
}
