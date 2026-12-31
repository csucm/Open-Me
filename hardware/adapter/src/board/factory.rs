//! The sole native preset authority. Curve and GPU permissions are independent.
use super::*;

use openme_model::baseline::{Observation, Tables};
use openme_protocol::diagnostics::{ModeCheck, ModeGateReason, RecoverySource};

// An existing turbo receipt can be reused in place. Only a clean, live
// turbo observation may establish a new original for a RAM-backed curve.
pub(super) fn project_local(
    obs: &mut Observation,
    e: Evidence,
    software: impl FnOnce(&[u8; 96]) -> bool,
    persisted: impl FnOnce([u8; 9]) -> Option<[u8; 96]>,
) -> RecoverySource {
    let clean = e.mode.0[1] & 64 == 0 && e.mode.0[7] & 128 == 0 && e.mode.0[8] == 4;
    let index = e.mode.table_index();
    let live = e
        .fans
        .as_ref()
        .filter(|t| clean && index.is_some() && factory_shape(t));
    let original = live.is_some_and(|t| !software(t));
    if index == Some(2) && original {
        obs.tables = Tables::MatchesFactory;
        obs.table_ready = true;
        return RecoverySource::LiveFactory;
    }
    let preparing = matches!(index, Some(0 | 1)) || e.mode.startup(true) == Some(3);
    if preparing || index == Some(2) && live.is_some() {
        if let Some(table) = persisted(e.factory_limits()) {
            if preparing || live == Some(&table) {
                obs.tables = Tables::ProfileOnly;
                obs.table_ready = true;
                return RecoverySource::PersistedFactory;
            }
        }
    }
    if (matches!(index, Some(0 | 1)) && original)
        || (e.mode.startup(true) == Some(3) && clean && e.fans.as_ref().is_some_and(factory_shape))
    {
        obs.tables = Tables::NeedsTurbo;
        obs.table_ready = true;
    }
    RecoverySource::None
}

impl FactoryImage {
    pub fn follows(&self, previous: &Self) -> bool {
        self.mode.follows(previous.mode)
            && self.limits == previous.limits
            && self.table == previous.table
    }
    // Unlike a verified profile, this diagnostic slot may contain an invalid
    // triplet or an isolated variant. Never feed it into the profile cache.
    pub fn report_sample(
        &self,
        trace: &mut openme_protocol::diagnostics::NativeReport,
        variant_isolated: bool,
        software_table: bool,
    ) {
        use openme_protocol::diagnostics::{FactoryReport, PresetSample, TableStatus};
        if let Some(n) = self.mode.table_index() {
            trace.preset_capture_failed[n] = false;
            trace.presets[n] = Some(PresetSample {
                mode: self.mode.0,
                limits: self.limits,
                table_status: TableStatus::capture(Some(&self.table)),
                table_hex: FactoryReport::encode_curve(&self.table),
                variant_isolated,
                software_table,
            });
        }
    }
}

pub(super) struct NativeBank<'a> {
    board: &'a Physical,
    target: usize,
    firmware: bool,
    table: bool,
    gpu: bool,
}
impl<'a> NativeBank<'a> {
    pub(super) fn custom(board: &'a Physical, table: bool, gpu: bool) -> Self {
        Self {
            board,
            target: 3,
            firmware: board.firmware_fans(),
            table,
            gpu,
        }
    }
}
fn permitted_register(key: u16, custom: bool, table: bool) -> bool {
    use ec::*;
    ModeEvidence::KEYS[..8].contains(&key)
        || custom
            && matches!(
                key,
                ADDR_CUSTOM_PL1 | ADDR_CUSTOM_PL2 | ADDR_CUSTOM_PL4 | ADDR_CUSTOM_TCC
            )
        || table && matches!(key, ADDR_FAN_TABLE_LATCH | 3840..=3935)
}
impl Bank for NativeBank<'_> {
    fn mark_factory_load(&self, table: &[u8; 96]) -> bool {
        self.board.mark_table(*table)
    }
    fn authorized(&self) -> bool {
        if !self.board.platform.native_modes || !self.board.native_switch() {
            return false;
        }
        let ac = (self.board.platform.ac_online)();
        let power = self.board.read(0x07cc);
        quick::supply_ok(self.target, self.board.battery_performance, ac, power)
    }
    fn emergency_authorized(&self) -> bool {
        self.board.platform.native_modes && self.board.native_switch()
    }
    fn read(&self, key: u16) -> Option<u8> {
        self.board.read(key)
    }
    fn exchange(&self, key: u16, old: u8, new: u8) -> bool {
        (permitted_register(key, self.target == 3, self.table)
            || self.gpu
                && self.board.gpu_power_platform()
                && matches!(
                    key,
                    ec::ADDR_DB_CTRL1
                        | ec::ADDR_TGP_OFFSET
                        | ec::ADDR_DB_FLAG1
                        | ec::ADDR_DB_WATTS1
                ))
            && self.board.exchange(key, old, new)
            && {
                if key == ec::ADDR_AP_OEM_BYTE && old & 1 == 0 && new & 1 != 0 {
                    if self.board.read(key) != Some(new) {
                        return false;
                    }
                    self.board.record_ap(true);
                }
                true
            }
    }
    fn firmware_fans(&self) -> bool {
        self.firmware
    }
    fn gpu_ac(&self) -> bool {
        self.gpu && self.board.gpu_ac()
    }
    fn gpu_device(&self, id: u64, restoring: bool) -> bool {
        self.gpu && self.board.gpu_device(id, restoring)
    }
    fn owned_gpu(&self) -> Option<control::tuning::OwnedGpu> {
        self.board.owned_gpu.get()
    }
    fn track_gpu(&self, owner: Option<control::tuning::OwnedGpu>) {
        if self.gpu {
            self.board.owned_gpu.set(owner);
        }
    }
    fn toggle_indicator(&self, field: control::tuning::Indicator, old: u8) -> bool {
        supply::toggle_indicator(self.board, field, old)
    }
}
impl Physical {
    pub(super) fn automatic_factory(&self) -> bool {
        self.platform.native_modes && !self.platform.turbo.restricted()
    }
    pub(super) fn local_fan_bank(&self) -> bool {
        let p = &self.platform;
        p.native_modes
            && p.dual_fans
            && p.independent_fans
            && p.charge_nvram.is_some_and(|n| n >= 80)
            && (p.turbo.common_bank() || p.firmware_fans && p.turbo.firmware_bank())
            && p.charge_nvram
                .is_some_and(|n| family::accepts_presets(&p.identity, p.control, n))
    }
    fn trusted_live(&self, image: &FactoryImage) -> bool {
        let p = &self.platform;
        self.local_fan_bank()
            && p.turbo.common_bank()
            && image.mode.table_index().is_some()
            && image.mode.0[1] & 64 == 0
            && image.mode.0[8] == 4
            && factory_shape(&image.table)
            && self.software_curve.get() != Some(image.table)
            && !self
                .store
                .software_table(&p.device_key, p.control, &(p.table_digest)(&image.table))
    }
    fn confirm_capture(&self, base: &mut Evidence, previous: &FactoryImage) -> Option<()> {
        let p = &self.platform;
        let latest = (p.capture)(p, Some(previous.mode))?;
        if !latest.follows(previous) || !self.native_switch() {
            return None;
        }
        base.mode = latest.mode;
        Some(())
    }
    pub(super) fn pin_firmware(&self, base: &mut Evidence) -> Option<std::fs::File> {
        let p = &self.platform;
        if !self.firmware_fans() || !self.native_switch() {
            return None;
        }
        let i = (p.capture)(p, Some(base.mode))?;
        if !i.mode.follows(base.mode)
            || i.limits != base.factory_limits()
            || Some(i.table) != base.fans
            || !fans::ready(i.mode, &i.table)
        {
            return None;
        }
        let pin = if firmware_zero(&i) {
            self.store.save_firmware(&p.device_key, p.control, &i)?
        } else {
            self.store
                .pin_firmware(&p.device_key, p.control, i.limits)?
        };
        self.confirm_capture(base, &i)?;
        Some(pin)
    }
    pub(super) fn live_recovery(&self, base: &mut Evidence) -> Option<(std::fs::File, [u8; 96])> {
        let p = &self.platform;
        if !self.local_fan_bank() || !p.turbo.common_bank() || !self.native_switch() {
            return None;
        }
        let image = (p.capture)(p, Some(base.mode))?;
        if !image.mode.follows(base.mode)
            || Some(image.table) != base.fans
            || image.limits != base.factory_limits()
            || image.mode.0[1] & 64 != 0
            || image.mode.0[8] != 4
            || !factory_shape(&image.table)
        {
            return None;
        }
        if !base.mode.classic_turbo() {
            let pinned =
                self.store
                    .pin_existing_entry(&p.device_key, p.control, image.limits, false)?;
            self.confirm_capture(base, &image)?;
            return Some(pinned);
        }
        let pin = if self.trusted_live(&image) {
            self.store
                .save_native_table(&p.device_key, p.control, &image)?
        } else {
            // A software reload cannot seed a slot. Reuse only an existing,
            // independently pinned original identical to both live reads.
            if !self.store.fan_write_allowed() {
                return None;
            }
            let (file, original) =
                self.store
                    .pin_native_table(&p.device_key, p.control, image.limits, 2)?;
            if original != image.table {
                return None;
            }
            file
        };
        drop(pin);
        let pin = self.store.pin_entry(&p.device_key, p.control, &image)?;
        self.confirm_capture(base, &image)?;
        Some((pin, image.table))
    }
    // Exiting a pinned bank does not require the fans to be spinning today.
    // The recovery file binds the same device, header and nine factory bytes.
    pub(super) fn recovery_image(&self, expected: ModeEvidence) -> Option<FactoryImage> {
        let p = &self.platform;
        if !p.native_modes
            || !p.turbo.firmware_bank()
            || !self.native_switch()
            || !p
                .charge_nvram
                .is_some_and(|n| family::accepts_presets(&p.identity, p.control, n))
            || expected.0[7] & 128 == 0
            || expected.startup(true).is_none()
        {
            return None;
        }
        let image = (p.capture)(p, Some(expected))?;
        let latest = (p.capture)(p, Some(image.mode))?;
        (image.mode.follows(expected)
            && latest.follows(&image)
            && self.native_switch()
            && (p.turbo.common_bank()
                || firmware_image(
                    &latest,
                    || {
                        self.store
                            .pin_firmware(&p.device_key, p.control, latest.limits)
                            .is_some()
                    },
                    || {
                        self.store.confirmed_software_table(
                            &p.device_key,
                            p.control,
                            &(p.table_digest)(&latest.table),
                        )
                    },
                )))
        .then_some(latest)
    }
    pub(super) fn finish_entry(&self, limits: [u8; 9]) {
        let p = &self.platform;
        if !self.store.clear_entry(&p.device_key, p.control, limits) {
            eprintln!("风扇入场记录清除未确认");
        }
    }
    pub(super) fn mark_table(&self, table: [u8; 96]) -> bool {
        let p = &self.platform;
        self.software_curve.set(Some(table));
        self.store
            .mark_table(&p.device_key, p.control, &(p.table_digest)(&table))
    }
    pub(super) fn record_factory(&self, image: FactoryImage) {
        let p = &self.platform;
        let isolated = p.turbo.isolate(&image);
        let software = self.software_curve.get() == Some(image.table)
            || self
                .store
                .software_table(&p.device_key, p.control, &(p.table_digest)(&image.table));
        image.report_sample(&mut p.trace.borrow_mut(), isolated, software);
        if !software && !p.firmware_fans && self.trusted_live(&image) {
            let _ = self
                .store
                .save_native_table(&p.device_key, p.control, &image);
        }
        if isolated {
            if let Some(r) = self.platform.diagnostic.borrow_mut().as_mut() {
                r.mark_cached();
            }
            return;
        }
        if self.software_curve.get() == Some(image.table) {
            // Do not depend on a successful provenance-file write to suppress
            // readback of a table loaded by this process.
            let p = &self.platform;
            let report = self.store.factory_report(
                &p.device_key,
                p.control,
                image.limits,
                None,
                p.diagnostic.borrow().as_ref(),
            );
            p.diagnostic.replace(report);
            return;
        }
        if image.mode.table_index().is_some() {
            self.software_curve.set(None);
        }
        (self.platform.remember_curve)(&self.platform, &self.store, image);
    }

    pub(super) fn factory_control(
        &mut self,
        index: usize,
        link: bool,
    ) -> Checked<Option<&'static str>> {
        let p = &self.platform;
        if index > 2 {
            return Err("原厂档位无效");
        }
        let check = |gate, before| {
            p.trace.borrow_mut().last_mode_check = Some(ModeCheck {
                target: index as u8,
                before,
                ec_power: None,
                gate,
            });
        };
        let denied = "风扇恢复依据不符，请重新读取并接管";
        if !p.native_modes || !self.native_switch() {
            check(ModeGateReason::Identity, None);
            return Err("控制器或切档权限已变化，请重新读取并接管");
        }
        let supply = || ((p.ac_online)(), self.read(0x07cc));
        let first = supply();
        let first_mode = (p.current_mode)();
        let Some(current) = first_mode.and_then(|m| {
            (p.current_mode)().filter(|latest| self.native_switch() && latest.follows(m))
        }) else {
            check(ModeGateReason::ReadFailed, None);
            if first_mode.is_some_and(|m| m.0[7] != 255 && m.0[7] & 128 != 0) {
                let _ = control::tuning::cooling(self);
            }
            return Err("当前档位读取不稳定，未切换");
        };
        let before = Some(current.0);
        if self.owns_clocks() {
            check(ModeGateReason::Ownership, before);
            if current.0[7] != 255 && current.0[7] & 128 != 0 {
                let _ = control::tuning::cooling(self);
            }
            return Err("档位或显卡设置待恢复，请重新读取并接管");
        }
        if current.startup(true).is_none() {
            check(ModeGateReason::Changed, before);
            if current.0[7] != 255 && current.0[7] & 128 != 0 {
                let _ = control::tuning::cooling(self);
            }
            return Err("硬件档位已变化，请重新读取并接管后再切档");
        }
        let isolated = current.0[7] & 128 != 0;
        let image = isolated.then(|| self.recovery_image(current)).flatten();
        let firmware_pin =
            image.and_then(|i| self.store.pin_firmware(&p.device_key, p.control, i.limits));
        let local = image
            .filter(|_| firmware_pin.is_none() && p.turbo.common_bank())
            .and_then(|i| {
                self.store
                    .pin_native_table(&p.device_key, p.control, i.limits, index)
            });
        if isolated {
            let mut trace = p.trace.borrow_mut();
            trace.tuning.recovery_source = if firmware_pin.is_some() {
                RecoverySource::FirmwareZero
            } else if local.is_some() {
                RecoverySource::PersistedFactory
            } else {
                RecoverySource::None
            };
            trace.tuning.recovery_pinned = local.is_some() || firmware_pin.is_some();
        }
        let bank = NativeBank {
            board: self,
            target: index,
            firmware: firmware_pin.is_some(),
            table: local.is_some(),
            gpu: self.owned_gpu.get().is_some(),
        };
        if isolated && local.is_none() && firmware_pin.is_none() {
            check(ModeGateReason::Recovery, before);
            let _ = control::tuning::cooling(&bank);
            return Err(denied);
        }
        if first != supply()
            || !supply::permits_mode(index, self.battery_performance, first.0, first.1)
        {
            check(ModeGateReason::Supply, before);
            p.trace
                .borrow_mut()
                .last_mode_check
                .as_mut()
                .unwrap()
                .ec_power = first.1;
            if isolated {
                let _ = control::tuning::cooling(&bank);
            }
            return Err("请确认供电后手动选择原厂档位");
        }
        check(ModeGateReason::Entered, before);
        p.trace
            .borrow_mut()
            .last_mode_check
            .as_mut()
            .unwrap()
            .ec_power = first.1;
        control::tuning::preset(
            &bank,
            index,
            image.map_or(current, |i| i.mode),
            local.as_ref().map(|v| &v.1),
        )?;
        if let (Some(i), Some((pin, _))) = (image, local) {
            drop(pin);
            self.finish_entry(i.limits);
        }
        let note = (link && (!self.battery_performance || (p.ac_online)() == Some(true)))
            .then(|| control::overlay(&bank, p.overlay, index));
        if note == Some(control::MANUAL) {
            return Err(control::MANUAL);
        }
        Ok(note)
    }
}

pub(super) struct White<'a>(pub(super) &'a Physical);
impl Bank for White<'_> {
    fn authorized(&self) -> bool {
        let p = &self.0.platform;
        !p.single_zone
            && p.control[3] & 4 == 0
            && (p.no_ite)()
            && p.charge_nvram
                .is_some_and(|n| family::accepts_presets(&p.identity, p.control, n))
            && self.0.native_switch()
    }
    fn read(&self, key: u16) -> Option<u8> {
        self.0.read(key)
    }
    fn exchange(&self, key: u16, old: u8, new: u8) -> bool {
        matches!(key, ec::ADDR_BACKLIGHT_WHITE | ec::ADDR_TRIGGER_BYTE)
            && self.0.exchange(key, old, new)
    }
}

#[test]
fn q74c_family_register_scope_is_separate() {
    for k in 0..=u16::MAX {
        assert_eq!(
            permitted_register(k, false, false),
            ModeEvidence::KEYS[..8].contains(&k)
        );
        if matches!(
            k,
            0x07c3
                | 0x087f
                | ec::ADDR_DB_CTRL1
                | ec::ADDR_TGP_OFFSET
                | ec::ADDR_DB_WATTS1
                | ec::ADDR_DB_FLAG1
        ) {
            assert!(!permitted_register(k, true, true));
        }
        if matches!(k, 1990 | 3840..=3935) {
            assert!(!permitted_register(k, true, false));
        }
    }
}

#[test]
fn r29_local_recovery_prepares_custom_and_presets_but_never_promotes_a_reload() {
    use openme_model::baseline::{LimitsSample, Supply, TuningBaseline};
    let mut table = [0u8; 96];
    for row in table.chunks_exact_mut(48) {
        for n in 0..16 {
            row[n] = n as u8 * 5;
            row[16 + n] = row[n];
            row[32 + n] = n as u8 * 12;
        }
    }
    assert!(factory_shape(&table));
    let custom = [129, 16, 16, 131, 0, 0, 65, 128, 4, 128, 64];
    let office = [129, 160, 0, 131, 0, 1, 64, 8, 4, 0, 0];
    let balance = [129, 0, 0, 131, 0, 0, 64, 8, 4, 0, 0];
    let turbo = [129, 16, 16, 131, 0, 0, 64, 8, 4, 0, 0];
    let check =
        |mode: [u8; 11], fans: Option<[u8; 96]>, software: bool, stored: Option<[u8; 96]>| {
            let e = Evidence {
                mode: ModeEvidence(mode),
                limits: [40, 60, 100, 0, 145, 155, 145],
                office_balance: [35, 45, 70, 55, 65, 90],
                turbo_tcc: None,
                power: 1,
                fans,
                device: None,
                gpu: None,
            };
            let mut obs = TuningBaseline::simulated(1, Some([145, 155, 175]))
                .sample
                .unwrap();
            obs.custom = LimitsSample::Observed([40, 60, 100]);
            obs.supply = Supply::AcWithAdapterBit;
            obs.keep_safe = true;
            obs.standard = true;
            obs.classic_turbo = e.mode.classic_turbo();
            obs.isolated = Some(mode[7] & 128 != 0);
            obs.custom_active = Some(mode[6] == 65);
            obs.forced = Some(mode[1] & 64 != 0);
            obs.fan_shape_valid = fans.as_ref().is_some_and(factory_shape);
            let source = project_local(
                &mut obs,
                e,
                |_| software,
                |raw| {
                    assert_eq!(raw, [35, 45, 70, 55, 65, 90, 145, 155, 145]);
                    stored
                },
            );
            (obs, source)
        };
    for mode in [custom, office, balance] {
        let (obs, source) = check(mode, Some(table), true, Some(table));
        assert!(matches!(source, RecoverySource::PersistedFactory));
        assert!(obs.table_ready && obs.tables == Tables::ProfileOnly);
        for curve in [false, true] {
            assert_eq!(obs.before_turbo_block(curve, false), None);
        }
    }
    for mode in [office, balance] {
        let (obs, source) = check(mode, Some(table), false, None);
        assert!(matches!(source, RecoverySource::None));
        assert!(obs.table_ready && obs.tables == Tables::NeedsTurbo);
        assert_eq!(obs.before_turbo_block(true, false), None);
        for image in [None, Some([0; 96]), Some([255; 96])] {
            let (obs, _) = check(mode, image, false, None);
            assert!(obs.before_turbo_block(true, false).is_some());
            assert_eq!(obs.before_turbo_block(false, false), None);
        }
        assert!(!check(mode, Some(table), true, None).0.table_ready);
    }
    assert!(check(custom, Some(table), true, None)
        .0
        .before_turbo_block(false, false)
        .is_some());
    let (o, source) = check(turbo, Some(table), true, Some(table));
    assert!(o.table_ready && matches!(source, RecoverySource::PersistedFactory));
    let mut other = table;
    other[47] = 199;
    assert!(!check(turbo, Some(other), true, Some(table)).0.table_ready);
    assert!(!check(turbo, None, false, Some(table)).0.table_ready);
    assert!(
        !check(turbo, Some([0; 96]), false, Some(table))
            .0
            .table_ready
    );
    assert!(matches!(
        check(turbo, Some(table), false, None).1,
        RecoverySource::LiveFactory
    ));
}
