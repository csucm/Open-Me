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
    pub limits: [u8; 8],
    pub power: u8,
    pub fans: [u8; 96],
    pub device: Option<u64>,
    pub gpu: [u8; 4],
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
    let target = old | 0x40;
    b.emergency_authorized()
        && (target == old || b.exchange(ADDR_FAN_BOOST_CLAMP, old, target))
        && b.read(ADDR_FAN_BOOST_CLAMP) == Some(target)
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
        ensure(
            self.bank.read(key).is_some_and(|v| observed(key, old, v)) && self.bank.authorized(),
        )?;
        // Trigger bytes are pulses even when their last value is still visible.
        if old != new || key == ADDR_TRIGGER_BYTE || (key == ADDR_TURBO_TRIGGER_1115 && new == 1) {
            self.attempted = true;
            ensure(self.bank.exchange(key, old, new))?;
        }
        ensure(
            self.bank
                .read(key)
                .is_some_and(|v| super::Change { key, old, new }.confirmed(v)),
        )
    }
    fn set(&mut self, key: u16, mask: u8, bits: u8) -> Checked<()> {
        let i = ModeEvidence::KEYS
            .iter()
            .position(|k| *k == key)
            .ok_or(DRIFT)?;
        ensure(bits & !mask == 0)?;
        let old = self.mode[i];
        let new = (old & !mask) | bits;
        self.write(ModeEvidence::KEYS[i], old, new)?;
        self.mode[i] = new;
        Ok(())
    }
    fn controls(&self, office: bool) -> Checked<()> {
        // The final two keys are advisory indicators only.
        for (i, key) in ModeEvidence::KEYS.into_iter().take(9).enumerate() {
            let value = self.bank.read(key).ok_or(DRIFT)?;
            let new = self.mode[i];
            ensure(if office {
                super::Change { key, old: new, new }.confirmed(value)
            } else {
                observed(key, new, value)
            })?;
        }
        ensure(self.bank.authorized())
    }
    fn load(&mut self, old: &[u8; 96], new: &[u8; 96], custom: bool) -> Checked<()> {
        // On a cold compatible device the latch is already open. Never pulse
        // it closed over the empty image. Only apply() admits this first write.
        ensure(
            self.mode[8] == 4
                || (custom
                    && self.bank.ram_fan_compat()
                    && self.mode[8] == 0
                    && *old == [0; 96]
                    && self.mode[0] & 0x81 == 0x81),
        )?;
        self.set(ADDR_FAN_TABLE_LATCH, 255, 0)?;
        for (i, &byte) in new.iter().enumerate() {
            ensure(self.bank.read(ADDR_FAN_TABLE_LATCH) == Some(0))?;
            self.write(3840 + i as u16, old[i], byte)?;
        }
        ensure(table(self.bank)? == *new)?;
        ensure(self.bank.read(ADDR_FAN_TABLE_LATCH) == Some(0))?;
        if self.bank.ram_fan_compat() {
            ensure(
                self.bank.read(ADDR_AP_OEM_BYTE) == Some(self.mode[0])
                    && self.bank.read(ADDR_FAN_BOOST_CLAMP) == Some(self.mode[1])
                    && self.bank.read(ADDR_CUSTOM_MODE) == Some(self.mode[6]),
            )?;
        }
        self.set(ADDR_FAN_ISOLATED, 128, if custom { 128 } else { 0 })?;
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
    run(bank, base.mode, |tx| {
        let [a, b, c, tcc, x, y, z, source] = base.limits;
        let mut current = [a, b, c];
        let turbo = [x, y, z];
        let offset = matches!(thermal, Some(Thermal::Offset(100 | 105)))
            && (1..=30).contains(&(source & 127));
        let valid = |p| matches!(LimitsSample::classify(p), LimitsSample::Observed(_));
        let target = cpu.pl.map(|v| v as u8);
        ensure(
            cpu.pl == target.map(u16::from)
                && valid(target)
                && valid(turbo)
                && (100..=12700).contains(&cpu.step_ms)
                && cpu.step_ms % 100 == 0,
        )?;
        let seed = current == [0; 3];
        if seed && !(offset && base.mode.classic_turbo()) {
            return Err("请先切换到原厂狂暴档，再重新读取");
        }
        ensure(seed || valid(current))?;
        let final_tcc = match thermal_mode {
            CpuThermal::Keep if tcc & 128 == 0 => tcc,
            CpuThermal::Factory if offset => source & 127,
            CpuThermal::Target(n) if offset => thermal.ok_or(DRIFT)?.encode(Some(n), source)?,
            _ => return Err("温控原值或恢复源未确认"),
        };
        let restore = fans.is_none() && tx.mode[7] & 128 != 0;
        ensure(matches!(tx.mode[6], 64 | 65) && matches!(tx.mode[8], 0 | 4))?;
        if restore || fans.is_some() {
            ensure(factory.is_some())?;
            if bank.ram_fan_compat() {
                ensure(
                    ram::ready(base.mode, &base.fans)
                        && factory == Some(&ram::defaults()[2])
                        && fans.is_none_or(|target| {
                            ram::custom(target)
                                && base.mode.classic_turbo()
                                && tx.mode[7] & 128 == 0
                        }),
                )?;
            } else {
                ensure(tx.mode[8] == 4)?;
            }
            if fans.is_some() && tx.mode[1] & 0x40 != 0 {
                return Err("强冷已开启，请关闭后再应用曲线");
            }
        }
        let power = power::prepare(bank, base, gpu)?;
        let stable = |p| -> Checked<()> {
            ensure(
                bank.authorized()
                    && read(bank, [1996])? == [base.power]
                    && read(bank, ModeEvidence::KEYS)?
                        .into_iter()
                        .zip(base.mode.0)
                        .zip(ModeEvidence::KEYS)
                        .all(|((v, old), k)| observed(k, old, v))
                    && read(bank, PL)? == p
                    && read(bank, TURBO)? == turbo
                    && read(bank, [ADDR_CUSTOM_TCC, ADDR_TURBO_TCC])? == [tcc, source],
            )
        };
        ensure(table(bank)? == base.fans)?;
        stable(current)?;
        if seed {
            tx.stage = TuningStage::Seed;
            for i in 0..3 {
                tx.write(PL[i], current[i], turbo[i])?;
                current[i] = turbo[i];
                stable(current)?;
            }
        }
        let mut expected = &base.fans;
        if restore {
            tx.stage = TuningStage::Fans;
            expected = factory.ok_or(DRIFT)?;
            tx.load(&base.fans, expected, false)?;
        }
        tx.stage = TuningStage::Mode;
        tx.set(ADDR_AP_OEM_BYTE, 0x81, 0x81)?;
        tx.set(ADDR_CUSTOM_MODE, 255, 65)?;
        if let Some(curve) = fans {
            tx.stage = TuningStage::Fans;
            tx.load(&base.fans, curve, true)?;
            expected = curve;
        }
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
        if let Some(plan) = power {
            tx.stage = TuningStage::Gpu;
            plan.commit(tx)?;
        }
        tx.stage = TuningStage::Trigger;
        tx.set(ADDR_MODE_INDEX, 0x1e, 0x10)?;
        tx.set(ADDR_TURBO_TRIGGER_1115, 255, 0)?;
        tx.set(ADDR_TRIGGER_BYTE, 0x28, 0x20)?;
        tx.stage = TuningStage::Verify;
        for _ in 0..2 {
            if let Some(plan) = power {
                plan.verify(bank)?;
            }
            ensure(
                read(bank, PL)? == target
                    && read(bank, TURBO)? == turbo
                    && read(bank, [ADDR_CUSTOM_TCC, ADDR_TURBO_TCC, 1996])?
                        == [final_tcc, source, base.power]
                    && table(bank)? == *expected,
            )?;
            tx.controls(false)?;
        }
        indicators(bank, true);
        Ok(())
    })
}

pub(crate) fn standard(bank: &impl Bank, index: usize, factory: Option<&[u8; 96]>) -> Checked<()> {
    switch(bank, index, factory, None)
}
/// Admit only a complete, stable image. No RAM access on the unprofiled path.
/// An isolated curve can only be exited with a vetted recovery table.
pub(crate) fn family_preset(
    bank: &impl Bank,
    index: usize,
    initial: ModeEvidence,
    restore: Option<&[u8; 96]>,
) -> Checked<()> {
    let isolated = initial.0[7] & 128 != 0;
    ensure(
        index < 3
            && bank.authorized()
            && !bank.ram_fan_compat()
            && bank.owned_gpu().is_none()
            && initial.startup(true).is_some()
            && initial.0[7] & !0x88 == 0
            && (!isolated || initial.0[6] == 65 && initial.0[8] == 4 && restore.is_some()),
    )?;
    switch(bank, index, restore, Some(initial))?;
    let after = read(bank, ModeEvidence::KEYS).ok().map(ModeEvidence);
    if after.and_then(|v| v.startup(true)) != Some(index) || !bank.authorized() {
        return Err(super::MANUAL);
    }
    Ok(())
}
pub(crate) fn factory_only(
    bank: &impl Bank,
    index: usize,
    expected: ModeEvidence,
    matches_profile: impl Fn(usize) -> bool,
) -> Checked<()> {
    let current = expected.factory_index().ok_or(DRIFT)?;
    ensure(index < 3 && !bank.ram_fan_compat() && bank.owned_gpu().is_none() && bank.authorized())?;
    if !matches_profile(current) {
        return Err("原厂功耗或风扇表不匹配，未切换档位");
    }
    switch(bank, index, None, Some(expected))?;
    // Firmware owns the fan table. A failed observation after the pulse
    // cannot be reported as a pre-write rejection or trigger another write.
    if !bank.authorized() || !matches_profile(index) || !bank.authorized() {
        return Err(super::MANUAL);
    }
    Ok(())
}
fn switch(
    bank: &impl Bank,
    index: usize,
    factory: Option<&[u8; 96]>,
    expected: Option<ModeEvidence>,
) -> Checked<()> {
    let mut controls = [0; 11];
    for (v, k) in controls.iter_mut().zip(ModeEvidence::KEYS).take(9) {
        *v = bank.read(k).ok_or(DRIFT)?;
    }
    let mode = ModeEvidence(controls);
    if let Some(before) = expected {
        ensure(before.0[..9] == controls[..9] && read(bank, ModeEvidence::KEYS)? == before.0)?;
    }
    let isolated = mode.0[7] & 128 != 0;
    let compat = bank.ram_fan_compat();
    let mut before = if isolated || (compat && mode.0[8] == 4) {
        Some(table(bank)?)
    } else {
        None
    };
    let defaults = compat.then(ram::defaults);
    let factory = if let Some(tables) = &defaults {
        let target = tables.get(index).ok_or(DRIFT)?;
        if let Some(t) = before.as_ref() {
            // After leaving a curve the isolation bit is clear, but a known
            // RAM table remains live. Keep it in sync on subsequent mode changes.
            if !isolated && !tables.contains(t) {
                before = None;
            } else {
                ensure(mode.0[8] == 4 && mode.0[0] & 0x81 == 0x81 && mode.0[7] & !0x88 == 0)?;
                if isolated {
                    ensure(mode.0[6] == 65 && ram::custom(t))?;
                }
            }
        }
        Some(target)
    } else {
        factory
    };
    let restore = before.is_some();
    // On unplug, do not let a vanished GPU or a changed DB image prevent
    // the independent fan and balanced-mode safety writes. Never claim that
    // the whole operation succeeded if the subsequent DB release fails.
    let deferred = index == 1 && bank.owned_gpu().is_some() && !bank.gpu_ac();
    let power = if deferred {
        None
    } else {
        power::exit(bank, index)?
    };
    run(bank, mode, |tx| {
        ensure(index < 3 && bank.authorized() && matches!(tx.mode[6], 64 | 65))?;
        if let Some(expected) = bank.expected_reset() {
            ensure(expected.reset_image() && mode == expected && bank.owned_gpu().is_none())?;
            for (key, value) in ModeEvidence::KEYS.into_iter().zip(expected.0) {
                ensure(bank.read(key) == Some(value))?;
            }
        }
        if let Some(before) = before {
            let target = factory.ok_or("目标档恢复表不可用")?;
            if isolated || &before != target {
                tx.load(&before, target, false)?;
            }
        }
        if let Some(plan) = power {
            plan.commit(tx)?;
        }
        tx.set(ADDR_AP_OEM_BYTE, 1, 1)?;
        tx.set(ADDR_CUSTOM_MODE, 255, 64)?;
        tx.set(ADDR_FAN_ISOLATED, 128, 0)?;
        tx.set(ADDR_FAN_RAMP_RATE, 255, 0x83)?;
        tx.set(ADDR_FAN_BOOST_CLAMP, 0xb0, [0xa0, 0, 0x10][index])?;
        tx.set(ADDR_MODE_INDEX, 0x1e, if index == 2 { 16 } else { 0 })?;
        tx.set(ADDR_TURBO_TRIGGER_1115, 255, u8::from(index == 0))?;
        tx.set(
            ADDR_TRIGGER_BYTE,
            0x6f,
            if index == 0 { 0x28 } else { 0x20 },
        )?;
        let power = if deferred {
            tx.controls(false)?;
            let plan = power::exit(bank, index)?.ok_or(DRIFT)?;
            plan.commit(tx)?;
            Some(plan)
        } else {
            power
        };
        for _ in 0..2 {
            if restore {
                ensure(Some(&table(bank)?) == factory)?;
            }
            if let Some(plan) = power {
                plan.verify(bank)?;
            }
            tx.controls(index == 0)?;
        }
        if power.is_some() {
            bank.track_gpu(None);
        }
        indicators(bank, false);
        Ok(())
    })
    .map_err(|e| match e {
        TuningFailure::Rejected(reason) | TuningFailure::ClockBlocked(reason) => reason,
        TuningFailure::Unknown { .. } => super::MANUAL,
    })
}
