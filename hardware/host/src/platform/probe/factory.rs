//! Factory capture and report-only observations have
//! separate consumers. No EC payload ever comes from a diagnostic record.
use super::*;

pub(super) fn table_digest(table: &[u8; 96]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(table))
}
pub(super) fn capture(p: &Platform, previous: Option<ModeEvidence>) -> Option<FactoryImage> {
    stable_factory(
        capture_factory,
        || native_identity(&p.identity) && still_native(p.control),
        previous,
    )
}

pub(super) fn conflict_observation(
    raw: ModeEvidence,
    mut mode: impl FnMut() -> Option<[u8; 11]>,
    mut table: impl FnMut() -> Option<[u8; 96]>,
    mut native: impl FnMut() -> bool,
) -> openme_protocol::diagnostics::UnrecognizedMode {
    use openme_protocol::diagnostics::{ModeOrigin, UnrecognizedMode};
    let mut repeat = None;
    let mut pair = None;
    let mut changed = false;
    if native() {
        repeat = mode().filter(|_| native());
        if repeat == Some(raw.0) {
            let first = table();
            repeat = mode().filter(|_| native());
            if repeat == Some(raw.0) {
                let second = table();
                repeat = mode().filter(|_| native());
                changed = first.is_some() && second.is_some() && first != second;
                pair = first.filter(|v| Some(*v) == second);
            }
        }
    }
    let mut report = UnrecognizedMode::capture(ModeOrigin::Startup, raw.0, repeat, pair.as_ref());
    if changed && repeat == Some(raw.0) {
        report.table_status = openme_protocol::diagnostics::TableStatus::Changed;
    }
    report
}

pub(super) fn record_report(
    store: &Store,
    key: &str,
    control: [u8; 4],
    image: FactoryImage,
    slot: &std::cell::RefCell<Option<openme_protocol::diagnostics::FactoryReport>>,
) {
    let live = image
        .mode
        .table_index()
        .filter(|_| !store.software_table(key, control, &table_digest(&image.table)))
        .map(|n| (n, &image.table));
    if live.is_some() {
        store.clear_changed_origin(key, control, &table_digest(&image.table));
    }
    let report = store.factory_report(key, control, image.limits, live, slot.borrow().as_ref());
    slot.replace(report);
}
pub(super) fn remember_curve(p: &Platform, store: &Store, image: FactoryImage) {
    if p.turbo.isolate(&image) {
        return;
    }
    record_report(store, &p.device_key, p.control, image, &p.diagnostic);
}
pub(super) fn refresh_factory(p: &Platform, store: &Store) -> Checked<FactoryRefresh> {
    use hal::MechrevoHardwareHAL;
    let current_size = gpu::modern_size();
    if current_size.is_some_and(|n| n < 80)
        || p.charge_nvram.is_some_and(|n| current_size != Some(n))
    {
        return Err("设备固件容量已变化");
    }
    let second = p.hal.read_fan_rpm().ok().map(|v| v.1);
    let image = capture(p, None);
    let mode = image
        .map(|v| v.mode)
        .or_else(|| (p.current_mode)())
        .ok_or("原厂档位读取不稳定")?;
    let power = image
        .map(|v| v.limits)
        .or_else(|| capture_limits().filter(|v| capture_limits() == Some(*v)));
    let fans = if second == Some(0) {
        stopped_topology(image.as_ref())
    } else {
        fan_topology(second, false)
    };
    let eligible = p.charge_nvram.is_some_and(|n| {
        hardware_adapter::board::family::accepts_presets(&p.identity, p.control, n)
    });
    if !eligible {
        return Err("设备条件已变化");
    }
    let candidate = image.as_ref().filter(|_| {
        p.turbo.firmware_bank()
            && fans == FanTopology::Dual
            && p.charge_nvram.is_some_and(|n| n >= 80)
    });
    let firmware_fans = candidate.is_some_and(|i| {
        hardware_adapter::board::firmware_image(
            i,
            || {
                store
                    .pin_firmware(&p.device_key, p.control, i.limits)
                    .is_some()
            },
            || store.confirmed_software_table(&p.device_key, p.control, &table_digest(&i.table)),
        )
    });
    let limits = limits(
        power
            .filter(|_| mode.custom_slot())
            .map(|v| [v[6], v[7], v[8]]),
    );
    Ok(FactoryRefresh {
        firmware_fans,
        image,
        mode,
        power,
        fans,
        modes: eligible,
        limits,
        reader: tuning::reader(
            p.control,
            p.charge_nvram,
            power,
            p.identity.cpu_name.clone(),
            p.trace.clone(),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn r27_conflict_does_not_seed_curves_or_recovery() {
        use openme_protocol::diagnostics::{ModeStability::*, UnrecognizedMode};
        assert_eq!(ModeEvidence::KEYS, UnrecognizedMode::KEYS);
        let raw = ModeEvidence([129, 48, 16, 131, 0, 1, 64, 0, 4, 0, 0]);
        assert!(matches!(
            startup_mode(raw, true),
            InitialMode::Restricted(ModeGap::ConflictingFlags { .. })
        ));
        let i = FactoryImage {
            mode: raw,
            limits: [40; 9],
            table: [22; 96],
        };

        let table = || Some(i.table);
        let ok = conflict_observation(raw, || Some(raw.0), table, || true);
        assert_eq!(ok.stability, StablePair);
        assert_eq!(ok.table_hex.unwrap().len(), 192);
        let mut reads = [i.table, [3; 96]].into_iter();
        let drift = conflict_observation(raw, || Some(raw.0), || reads.next(), || true);
        assert_eq!(drift.table_hex, None);
        use openme_protocol::diagnostics::TableStatus;
        assert_eq!(drift.table_status, TableStatus::Changed);
        for (table, status) in [
            (None, TableStatus::ReadFailed),
            (Some([0; 96]), TableStatus::AllZero),
            (Some([255; 96]), TableStatus::AllFf),
        ] {
            let sample = conflict_observation(raw, || Some(raw.0), || table, || true);
            assert_eq!(sample.table_status, status);
            assert!(sample.table_hex.is_none());
        }
        for at in 0..3 {
            let mut changed = raw.0;
            changed[10] ^= 1;
            let mut values = [raw.0; 3];
            values[at] = changed;
            let mut samples = values.into_iter();
            let result = conflict_observation(raw, || samples.next(), table, || true);
            assert_eq!(result.stability, Unstable);
            assert_eq!(result.table_hex, None);
        }
        let single = conflict_observation(raw, || None, || panic!(), || true);
        assert_eq!(single.stability, Single);
        assert_eq!(single.table_hex, None);
        let denied = conflict_observation(raw, || panic!(), || panic!(), || false);
        assert_eq!(denied, single);
        for lost in 0..4 {
            let mut checks = 0;
            let mut modes = 0;
            let mut tables = 0;
            let denied = conflict_observation(
                raw,
                || {
                    modes += 1;
                    Some(raw.0)
                },
                || {
                    tables += 1;
                    table()
                },
                || {
                    checks += 1;
                    checks <= lost
                },
            );
            assert_eq!(denied, single);
            assert_eq!((checks, modes, tables), (lost + 1, lost, (lost - 1).max(0)));
        }
    }
}
