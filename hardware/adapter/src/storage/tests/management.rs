use super::*;
use openme_protocol::{
    wire::{StorageOp, StorageState::*},
    DataAction::*,
    Revision, StorageInfo,
};

fn inspect(store: &mut Store) -> StorageInfo {
    let Info(info) = store.manage(StorageOp::Inspect) else {
        panic!("no status")
    };
    info
}
fn confirm(store: &mut Store, action: openme_protocol::DataAction) -> StorageOp {
    StorageOp::Confirm {
        ticket: inspect(store).ticket,
        revision: Revision(1),
        action,
    }
}
fn loaded(root: &Path) -> Store {
    let mut s = Store::open(root).unwrap();
    s.load().unwrap();
    s
}
#[test]
fn dc_power_reset_restore_and_released_maintenance() {
    use std::cell::RefCell;
    thread_local! { static EVENTS: RefCell<Vec<(bool,bool)>> = const { RefCell::new(Vec::new()) }; }
    fn begin(_: &Path, enabled: bool) -> io::Result<DcChange> {
        Ok(DcChange::new(None, move |committed| {
            EVENTS.with(|v| v.borrow_mut().push((enabled, committed)));
        }))
    }
    exercise(|root, data| {
        fs::remove_dir(data.join("profiles")).unwrap();
        let mut s = Store::open(root).unwrap();
        assert!(s.initialize_clean().unwrap());
        let op = confirm(&mut s, Backup);
        assert_eq!(s.manage(op), Saved);
        let mut settings = s.committed().unwrap();
        settings.options.battery_performance = true;
        s.save(&settings).unwrap();
        s.bind_dc_policy(begin);
        s.dc_released = true;
        let op = confirm(&mut s, Reset);
        assert_eq!(s.manage(op), Failed);
        assert!(s.committed().unwrap().options.battery_performance);
        s.dc_released = false;
        for action in [Reset, RestoreBefore, RestoreManual] {
            let op = confirm(&mut s, action);
            assert!(matches!(s.manage(op), ExitRequired { verified: true, .. }));
            drop(s);
            s = loaded(root);
            s.bind_dc_policy(begin);
        }
        EVENTS.with(|v| assert_eq!(*v.borrow(), [(false, true), (true, true), (false, true)]));
    });
}
#[test]
fn q66_two_slots_reset_restore_and_seal() {
    exercise(|root, data| {
        fs::write(
            data.join("config.json"),
            br#"{"battery_limit":60,"active_profile_id":"lab"}"#,
        )
        .unwrap();
        fs::write(data.join("profiles/local.json"),br#"{"name":"lab","id":"lab","is_builtin":false,"profile":{"cpu_pl1_watts":45,"cpu_pl2_watts":70,"cpu_pl4_watts":120}}"#).unwrap();
        fs::write(
            data.join("mini-layout.json"),
            serde_json::to_vec(&openme_protocol::MiniLayoutV1::default()).unwrap(),
        )
        .unwrap();
        for name in [
            GPU_BOOT,
            GPU_UNLOCK,
            FACTORY_MODE,
            CLOCK_RECEIPT,
            OBSERVED_CURVES,
            BATTERY_LIMIT,
        ] {
            fs::write(data.join(name), b"keep").unwrap();
        }
        let mut s = loaded(root);
        assert_eq!(inspect(&mut s).root, root.to_str().unwrap());
        let original = s.committed().unwrap();
        assert!(original.mini_saved);
        assert_eq!(original.book.current().name, "lab");
        let op = confirm(&mut s, Backup);
        assert_eq!(s.manage(op), Saved);
        assert_eq!(s.manage(op), Stale);
        let mut changed = original.clone();
        changed.battery_limit = 80;
        changed.options.panel.sample_ms = 5000;
        changed.options.panel.remember_mini_position = true;
        changed.options.panel.mini_position = Some(openme_protocol::MiniPosition {
            device: String::from(r"\\.\DISPLAY2").try_into().unwrap(),
            x: 3000,
            y: 6500,
        });
        s.save(&changed).unwrap();
        for (action, expected) in [
            (Reset, Settings::default()),
            (RestoreBefore, changed),
            (RestoreBefore, Settings::default()),
            (RestoreManual, original),
        ] {
            let op = confirm(&mut s, action);
            assert_eq!(
                s.manage(op),
                ExitRequired {
                    backed_up: true,
                    verified: true
                }
            );
            assert!(s.save(&Settings::default()).is_err() && s.load().is_err());
            drop(s);
            s = loaded(root);
            assert_eq!(s.committed().unwrap(), expected);
        }
        for name in [
            GPU_BOOT,
            GPU_UNLOCK,
            FACTORY_MODE,
            CLOCK_RECEIPT,
            OBSERVED_CURVES,
            BATTERY_LIMIT,
        ] {
            assert_eq!(fs::read(data.join(name)).unwrap(), b"keep");
        }
    });
}
#[test]
fn q66_missing_corrupt_and_future() {
    for corrupt in [false, true] {
        exercise(|root, data| {
            if corrupt {
                fs::write(data.join(CURRENT), b"bad").unwrap();
            }
            let dir = root.join("maintenance/config-backups");
            fs::create_dir(&dir).unwrap();
            let raw = encode(&Settings::default()).unwrap();
            fs::write(dir.join("before-change.json"), &raw).unwrap();
            let mut s = loaded(root);
            assert!(!inspect(&mut s).allows(Backup));
            let op = confirm(&mut s, RestoreBefore);
            assert_eq!(
                s.manage(op),
                ExitRequired {
                    backed_up: false,
                    verified: true
                }
            );
            assert_eq!(fs::read(dir.join("before-change.json")).unwrap(), raw);
            if corrupt {
                assert_eq!(fs::read(data.join(bad(0))).unwrap(), b"bad");
            }
        });
    }
    exercise(|root, data| {
        fs::write(data.join(CURRENT), br#"{"Version":11}"#).unwrap();
        let mut s = loaded(root);
        assert_eq!(inspect(&mut s).ticket, 0);
        let op = confirm(&mut s, Reset);
        assert_eq!(s.manage(op), Stale);
        assert!(!s.sealed);
    });
}
#[test]
fn q66_reject_stale_pending_and_invalid_backup() {
    exercise(|root, data| {
        let raw = encode(&Settings::default()).unwrap();
        fs::write(data.join(CURRENT), &raw).unwrap();
        let mut s = loaded(root);
        let op = confirm(&mut s, Reset);
        fs::write(data.join("openme-config.pending"), b"keep").unwrap();
        assert_eq!(s.manage(op), Failed);
        assert_eq!(
            fs::read(data.join("openme-config.pending")).unwrap(),
            b"keep"
        );
        fs::remove_file(data.join("openme-config.pending")).unwrap();
        let op = confirm(&mut s, Backup);
        assert_eq!(s.manage(op), Saved);
        let dir = root.join("maintenance/config-backups");
        let op = confirm(&mut s, RestoreManual);
        fs::write(dir.join("manual.json"), [raw.as_slice(), b" "].concat()).unwrap();
        assert_eq!(s.manage(op), Stale);
        for invalid in [
            br#"{"Version":11}"#.to_vec(),
            b"{".to_vec(),
            vec![0; MAX + 1],
        ] {
            fs::write(dir.join("manual.json"), invalid).unwrap();
            assert_eq!(inspect(&mut s).ticket, 0);
        }
        assert_eq!(fs::read(data.join(CURRENT)).unwrap(), raw);
        assert!(!s.sealed);
    });
}
#[test]
fn q66_atomic_rollback_when_before_slot_is_read_only() {
    exercise(|root, data| {
        let dir = root.join("maintenance/config-backups");
        fs::create_dir(&dir).unwrap();
        let before = dir.join("before-change.json");
        let original = encode(&Settings::default()).unwrap();
        let mut other = Settings::default();
        other.battery_limit = if other.battery_limit == 60 { 80 } else { 60 };
        let prior = encode(&other).unwrap();
        fs::write(&before, &prior).unwrap();
        fs::write(data.join(CURRENT), &original).unwrap();
        let mut s = loaded(root);
        let op = confirm(&mut s, RestoreBefore);
        let perms = fs::metadata(&before).unwrap().permissions();
        let mut ro = perms.clone();
        ro.set_readonly(true);
        fs::set_permissions(&before, ro).unwrap();
        let outcome = s.manage(op);
        fs::set_permissions(&before, perms).unwrap();
        assert_eq!(outcome, Failed);
        assert!(!s.sealed);
        assert_eq!(fs::read(data.join(CURRENT)).unwrap(), original);
        assert_eq!(fs::read(before).unwrap(), prior);
        assert!(!dir.join("before-change.pending").exists());
        assert!(!data.join("openme-config.pending").exists());
        s.save(&Settings::default()).unwrap();
    });
}

#[test]
fn q66_no_source_conflict_and_quarantined_legacy() {
    exercise(|root, data| {
        let mut s = loaded(root);
        fs::write(data.join("anchor"), b"foreign").unwrap();
        assert_eq!(inspect(&mut s).ticket, 0);
        fs::remove_file(data.join("anchor")).unwrap();
        fs::write(data.join(CURRENT), b"broken").unwrap();
        fs::write(data.join("config.json"), br#"{"battery_limit":60}"#).unwrap();
        assert_eq!(s.load().unwrap().0, State::Quarantined);
        let op = confirm(&mut s, Reset);
        assert_eq!(
            s.manage(op),
            ExitRequired {
                backed_up: false,
                verified: true
            }
        );
        assert_eq!(fs::read(data.join(bad(0))).unwrap(), b"broken");
        assert_eq!(
            fs::read(data.join("config.json")).unwrap(),
            br#"{"battery_limit":60}"#
        );
    });
}

#[test]
fn q66_ntfs_slot_links() {
    exercise(|root, data| {
        let raw = encode(&Settings::default()).unwrap();
        fs::write(data.join(CURRENT), &raw).unwrap();
        let mut s = loaded(root);
        let dir = root.join("maintenance/config-backups");
        fs::create_dir(&dir).unwrap();
        let target = root.join("maintenance/anchor");
        fs::write(&target, &raw).unwrap();
        for name in ["manual.json", "before-change.json"] {
            let slot = dir.join(name);
            fs::hard_link(&target, &slot).unwrap();
            assert_eq!(inspect(&mut s).ticket, 0);
            fs::remove_file(&slot).unwrap();
            for dest in [&target, &root.join("missing")] {
                std::os::windows::fs::symlink_file(dest, &slot).unwrap();
                assert_eq!(inspect(&mut s).ticket, 0);
                fs::remove_file(&slot).unwrap();
            }
        }
        assert_eq!(fs::read(&target).unwrap(), raw);
        fs::remove_file(target).unwrap();
    });
}

#[test]
fn r27_factory_files_are_auxiliary_not_configuration() {
    exercise(|root, data| {
        for name in [factory::EXIT, factory::WRITTEN, factory::DIAG, T140_MODE] {
            fs::write(data.join(name), b"{}").unwrap();
        }
        let mut store = Store::open(root).unwrap();
        assert!(!store.initialize_clean().unwrap());
        assert_eq!(store.load().unwrap().0, State::NoSource);
        inspect(&mut store);
    });
}
