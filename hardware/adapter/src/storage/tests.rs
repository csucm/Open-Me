use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

mod management;
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let data = self.0.join("data");
        for i in 0..SLOTS {
            let _ = fs::remove_file(data.join(bad(i)));
        }
        for name in [
            CURRENT,
            GPU_BOOT,
            GPU_UNLOCK,
            BATTERY_LIMIT,
            FACTORY_MODE,
            CLOCK_RECEIPT,
            "clock-session.pending",
            "factory-mode.pending",
            "battery-limit.pending",
            "gpu-unlock.pending",
            "gpu-boot-state.pending",
            "anchor",
            "openme-config.pending",
            "openme-config.lock",
            "config.json",
            "mini-layout.json",
            "overview-layout.json",
            "display_tuning.json",
            "profiles/local.json",
        ] {
            let _ = fs::remove_file(data.join(name));
        }
        let backups = self.0.join("maintenance/config-backups");
        for name in ["manual.json", "before-change.json"] {
            let _ = fs::remove_file(backups.join(name));
        }
        let _ = fs::remove_dir(backups);
        for name in ["data/profiles", "data", "maintenance", "plugins"] {
            let _ = fs::remove_dir(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}
pub(crate) fn exercise(run: impl FnOnce(&Path, &Path)) {
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    let base = Path::new(r"D:\OpenMe\build-out");
    let _base = pin(base).unwrap();
    let root = base.join(format!(
        "e49-test-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).unwrap();
    let fixture = Fixture(root.clone());
    for d in ["data", "maintenance", "plugins", "data/profiles"] {
        fs::create_dir(root.join(d)).unwrap();
    }
    run(&root, &root.join("data"));
    drop(fixture);
    assert_eq!(
        root.symlink_metadata().unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}
#[test]
fn candidate_only_initializes_pristine_data() {
    exercise(|root, data| {
        fs::remove_dir(data.join("profiles")).unwrap();
        let mut s = Store::open(root).unwrap();
        assert!(s.initialize_clean().unwrap());
        assert!(!s.initialize_clean().unwrap());
        drop(s);
        let mut s = Store::open(root).unwrap();
        assert!(!s.initialize_clean().unwrap());
        assert_eq!(
            s.load().unwrap(),
            (State::Loaded, Some(Settings::default()))
        );
    });
    for name in [
        CURRENT,
        "openme-config.corrupt-7",
        "config.json",
        "openme-config.pending",
    ] {
        exercise(|root, data| {
            fs::remove_dir(data.join("profiles")).unwrap();
            let raw = br#"{"Version":11}"#;
            fs::write(data.join(name), raw).unwrap();
            let mut s = Store::open(root).unwrap();
            assert!(!s.initialize_clean().unwrap());
            assert_eq!(fs::read(data.join(name)).unwrap(), raw);
            if name == CURRENT {
                assert_eq!(s.load().unwrap().0, State::ReadOnly(11))
            } else {
                assert!(!data.join(CURRENT).exists())
            }
        })
    }
}
#[test]
fn migration_preserves_sources_reopens_and_replaces() {
    exercise(|root, data| {
        let original = [
            (
                "config.json",
                json!({"battery_limit":60,"power_mode":2,"active_profile_id":"lab","cooler_led_on":true}),
            ),
            (
                "profiles/local.json",
                json!({"name":"profile","id":"lab","is_builtin":false,"profile":{"cpu_pl1_watts":45,"cpu_pl2_watts":70,"cpu_pl4_watts":120}}),
            ),
            (
                "mini-layout.json",
                json!(openme_protocol::MiniLayoutV1::default()),
            ),
            (
                "overview-layout.json",
                json!(openme_protocol::TileOrder::default()),
            ),
            (
                "display_tuning.json",
                json!({"enabled":true,"active_preset_id":"preset_custom","custom_preset":{"id":"preset_custom","color_temp_k":5500,"gain_r":1.0,"gain_g":1.0,"gain_b":0.75,"saturation":1.0,"contrast":1.0,"gamma":1.0}}),
            ),
        ];
        for (name, value) in &original {
            fs::write(data.join(name), value.to_string()).unwrap();
        }
        let mut store = Store::open(root).unwrap();
        assert!(Store::open(root).is_err());
        let (state, s) = store.load().unwrap();
        assert_eq!(state, State::Migrated);
        assert_eq!(store.unmapped_config_fields(), ["cooler_led_on"]);
        let mut s = s.unwrap();
        assert_eq!(s.battery_limit, 60);
        assert_eq!(s.book.current().name, "profile");
        assert!(s.mini_saved && s.filter);
        let first = fs::read(data.join(CURRENT)).unwrap();
        assert_eq!(decode(&first).unwrap(), s);
        drop(store);
        let mut store = Store::open(root).unwrap();
        assert_eq!(store.load().unwrap(), (State::Loaded, Some(s.clone())));
        assert_eq!(fs::read(data.join(CURRENT)).unwrap(), first);
        s.battery_limit = 80;
        fs::write(data.join("openme-config.pending"), b"stale").unwrap();
        assert!(store.save(&s).is_err());
        assert_eq!(fs::read(data.join(CURRENT)).unwrap(), first);
        fs::remove_file(data.join("openme-config.pending")).unwrap();
        store.save(&s).unwrap();
        assert_eq!(store.load().unwrap().1, Some(s));
        for (name, value) in original {
            assert_eq!(
                fs::read(data.join(name)).unwrap(),
                value.to_string().as_bytes()
            );
        }
    })
}
#[test]
fn unreadable_charge_and_future_source_do_not_create_defaults() {
    exercise(|root, data| {
        let mut store = Store::open(root).unwrap();
        for raw in [
            r#"{}"#,
            r#"{"battery_limit":null}"#,
            r#"{"battery_limit":90}"#,
            r#"{"Version":10,"battery_limit":60}"#,
            r#"{"battery_limit":60,"battery_limit":80}"#,
            r#"{"battery_limit":80,"power_mode":4}"#,
        ] {
            fs::write(data.join("config.json"), raw).unwrap();
            assert!(store.load().is_err());
            assert!(store.save(&Settings::default()).is_err());
            assert_eq!(fs::read(data.join("config.json")).unwrap(), raw.as_bytes());
            assert!(!data.join(CURRENT).exists());
        }
        fs::write(data.join(CURRENT), vec![0; MAX + 1]).unwrap();
        assert!(store.load().is_err());
        assert_eq!(
            fs::metadata(data.join(CURRENT)).unwrap().len(),
            MAX as u64 + 1
        );
    })
}
#[test]
fn protect_future_quarantine_invalid_no_replay() {
    exercise(|root, data| {
        assert!(Store::open(&root.join("../other")).is_err());
        assert!(Store::open(Path::new("relative")).is_err());
        let mut store = Store::open(root).unwrap();
        assert_eq!(store.load().unwrap().0, State::NoSource);
        let path = data.join(CURRENT);
        let raw = br#"{"Version":11,"unknown":true}"#;
        fs::write(&path, raw).unwrap();
        assert_eq!(store.load().unwrap().0, State::ReadOnly(11));
        assert!(store.save(&Settings::default()).is_err());
        assert_eq!(fs::read(&path).unwrap(), raw);
        fs::write(&path, b"broken").unwrap();
        assert_eq!(store.load().unwrap().0, State::Quarantined);
        assert_eq!(fs::read(data.join(bad(0))).unwrap(), b"broken");
        assert_eq!(store.load().unwrap().0, State::Quarantined);
        assert!(!path.exists());
    })
}

#[test]
fn previous_versions_upgrade_only_after_explicit_save() {
    exercise(|root, data| {
        let path = data.join(CURRENT);
        for version in 1..=8 {
            let mut s = Settings::default();
            s.options.startup = true;
            if version == 6 {
                s.custom.choice = openme_protocol::Choice::Missing;
            }
            if version == 8 {
                s.options.panel.motion = 2;
            }
            if version == 7 {
                s.options.resident.live = true;
            }
            let mut raw = json!({"Version":version,"Settings":s});
            if version < 5 {
                raw["Settings"]["Options"] = json!({"startup":true,"full":false,"automatic":false});
            }
            if version < 6 {
                raw["Settings"]["Mode"] = json!(3);
            }
            let b = serde_json::to_vec(&raw).unwrap();
            fs::write(&path, &b).unwrap();
            let mut store = Store::open(root).unwrap();
            let (state, settings) = store.load().unwrap();
            assert_eq!(state, State::Loaded);
            assert_eq!(settings.as_ref(), Some(&s));
            assert_eq!(fs::read(&path).unwrap(), b);
            store.save(settings.as_ref().unwrap()).unwrap();
            let upgraded = fs::read(&path).unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&upgraded).unwrap()["Version"],
                9
            );
            assert_eq!(decode(&upgraded).unwrap(), s);
            raw["Settings"]["Options"]["panel"] = json!(s.options.panel);
            if version == 8 {
                raw["Settings"]["Options"]["panel"]["sample_ms"] = json!(1000);
            }
            assert!(decode(&serde_json::to_vec(&raw).unwrap()).is_err());
        }
    })
}
#[test]
fn quarantine_slots_never_overwrite_or_replay() {
    exercise(|root, data| {
        let mut store = Store::open(root).unwrap();
        let dest = data.join(CURRENT);
        for i in 0..SLOTS {
            fs::write(&dest, [i as u8]).unwrap();
            assert_eq!(store.load().unwrap().0, State::Quarantined);
            assert!(!dest.exists());
        }
        fs::write(&dest, b"last").unwrap();
        assert_eq!(
            store.load().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&dest).unwrap(), b"last");
        for i in 0..SLOTS {
            assert_eq!(fs::read(data.join(bad(i))).unwrap(), [i as u8]);
        }
    })
}

#[test]
fn unlock_bound_to_identity_and_atomic_save() {
    exercise(|root, data| {
        let store = Store::open(root).unwrap();
        let key = "a".repeat(64);
        let file = data.join(GPU_UNLOCK);
        assert!(!store.gpu_unlocked(&key));
        store.save_gpu_unlock(&key, true).unwrap();
        assert!(store.gpu_unlocked(&key));
        assert!(!store.gpu_unlocked(&"b".repeat(64)));
        let pin = store.unlock_reader().hold(&key).unwrap();
        assert!(store.save_gpu_unlock(&key, false).is_err());
        drop(pin);
        let mut bytes = fs::read(&file).unwrap();
        store.save_gpu_unlock(&key, false).unwrap();
        assert!(!store.gpu_unlocked(&key));
        fs::write(data.join("gpu-unlock.pending"), b"busy").unwrap();
        assert!(store.save_gpu_unlock(&key, true).is_err());
        assert!(!store.gpu_unlocked(&key));
        bytes.resize(1025, b' ');
        for bad in [
            bytes,
            b"{".to_vec(),
            serde_json::to_vec(&json!([key, true])).unwrap(),
            serde_json::to_vec(&json!({"device_key":key,"unlocked":true,"extra":1})).unwrap(),
        ] {
            fs::write(&file, bad).unwrap();
            assert!(!store.gpu_unlocked(&key));
        }
    })
}

#[test]
fn q46_clock_receipt_requires_the_same_board_adapter_and_pair() {
    use crate::driver::Save;
    exercise(|root, _| {
        let store = Store::open(root).unwrap();
        let key = "a".repeat(64);
        assert!(!store.clock_matches(&key, 7, [10, 200]));
        assert_eq!(store.record_clock(&key, 7, [10, 200]), Save::Saved);
        assert!(store.clock_matches(&key, 7, [10, 200]));
        assert!(!store.clock_matches(&key, 8, [10, 200]));
        assert!(!store.clock_matches(&"b".repeat(64), 7, [10, 200]));
        assert!(!store.clock_matches(&key, 7, [10, 0]));
        assert_eq!(store.record_clock(&key, 7, [0, 0]), Save::Saved);
        assert!(!store.clock_matches(&key, 7, [10, 200]));
        assert!(!store.clock_matches(&key, 7, [0, 0]));
    })
}
#[test]
fn factory_record_is_bound_and_bounded() {
    use crate::driver::Save;
    exercise(|root, data| {
        let s = Store::open(root).unwrap();
        let k = "b".repeat(64);
        let ctrl = [11, 0, 1, 2];
        assert!(s.factory_mode(&k, ctrl).is_none());
        for n in 0..=2 {
            assert_eq!(s.save_factory(&k, ctrl, n), Save::Saved);
            let (pin, mode, _) = s.factory_mode(&k, ctrl).unwrap();
            assert_eq!(mode, n);
            assert_eq!(s.save_factory(&k, ctrl, 0), Save::Blocked);
            drop(pin);
        }
        assert_eq!(s.save_factory(&k, ctrl, 3), Save::Blocked);
        assert!(s.factory_mode(&"a".repeat(64), ctrl).is_none());
        for bad in [[12, 0, 1, 2], [11, 1, 1, 2]] {
            assert!(s.factory_mode(&k, bad).is_none())
        }
        let dest = data.join(FACTORY_MODE);
        let mut bytes = fs::read(&dest).unwrap();
        bytes.resize(1025, b' ');
        for invalid in [bytes, b"{}".to_vec()] {
            fs::write(&dest, invalid).unwrap();
            assert!(s.factory_mode(&k, ctrl).is_none())
        }
    })
}
#[test]
fn limit_only_accepts_bound_single_object_and_atomic_replace() {
    use crate::driver::Save;
    exercise(|root, data| {
        let store = Store::open(root).unwrap();
        let key = "a".repeat(64);
        let ctrl = [161, 148];
        let get = || store.battery_limit(&key, ctrl).map(|(_, p)| p.percent);
        assert_eq!(get(), None);
        for n in [60, 100, 80] {
            assert_eq!(store.save_limit(&key, ctrl, n, false), Save::Saved);
            assert_eq!(get(), Some(n));
        }
        assert!(store.battery_limit(&"b".repeat(64), ctrl).is_none());
        for bad in [[160, 148], [161, 151]] {
            assert!(store.battery_limit(&key, bad).is_none());
        }
        let (pin, _) = store.battery_limit(&key, ctrl).unwrap();
        assert_eq!(store.save_limit(&key, ctrl, 60, false), Save::Blocked);
        drop(pin);
        fs::write(data.join("battery-limit.pending"), b"busy").unwrap();
        assert_eq!(store.save_limit(&key, ctrl, 60, false), Save::Failed);
        assert_eq!(get(), Some(80));
        let dest = data.join(BATTERY_LIMIT);
        let mut large = fs::read(&dest).unwrap();
        large.resize(1025, b' ');
        for bytes in [
            large,
            b"{".to_vec(),
            serde_json::to_vec(&json!([key, 161, 148, 80])).unwrap(),
            serde_json::to_vec(
                &json!({"device_key":key,"support1":161,"support2":148,"percent":81}),
            )
            .unwrap(),
        ] {
            fs::write(&dest, bytes).unwrap();
            assert_eq!(get(), None);
        }
    });
}

// No unsafe Win32 bindings in this crate. Use the system's junction cmdlet
// only for this preselected, local fixture. Paths are data, not script text.
#[test]
fn ntfs_boundary() {
    use std::os::windows::{
        fs::{symlink_file, MetadataExt},
        process::CommandExt,
    };
    exercise(|root, data| {
        let target = data.join("anchor");
        let path = data.join(CURRENT);
        let raw = encode(&Settings::default()).unwrap();
        fs::write(&target, &raw).unwrap();
        for name in [GPU_BOOT, GPU_UNLOCK, BATTERY_LIMIT, FACTORY_MODE, CURRENT] {
            let path = data.join(name);
            let key = "a".repeat(64);
            let raw = if name == FACTORY_MODE {
                serde_json::to_vec(&FactoryMode {
                    device_key: key.clone(),
                    project: 11,
                    platform: 0,
                    mode: 2,
                    custom: None,
                })
                .unwrap()
            } else if name == BATTERY_LIMIT {
                serde_json::to_vec(&Limit {
                    override_owned: true,
                    device_key: key.clone(),
                    support1: 161,
                    support2: 148,
                    percent: 60,
                })
                .unwrap()
            } else if name == GPU_UNLOCK {
                serde_json::to_vec(&Unlock {
                    device_key: key.clone(),
                    unlocked: true,
                })
                .unwrap()
            } else if name == GPU_BOOT {
                serde_json::to_vec(&Boot {
                    device_key: key.clone(),
                    boot_unix: 100,
                    initial_mode: 2,
                    firmware_mode: 1,
                })
                .unwrap()
            } else {
                raw.clone()
            };
            fs::write(&target, &raw).unwrap();
            let check = || {
                let mut store = Store::open(root).unwrap();
                if name == FACTORY_MODE {
                    assert!(store.factory_mode(&key, [11, 0, 1, 1]).is_none());
                    assert_eq!(
                        store.save_factory(&key, [11, 0, 1, 1], 1),
                        crate::driver::Save::Blocked
                    );
                } else if name == BATTERY_LIMIT {
                    assert!(store.battery_limit(&key, [161, 148]).is_none());
                    assert_eq!(
                        store.save_limit(&key, [161, 148], 80, false),
                        crate::driver::Save::Blocked
                    );
                } else if name == GPU_UNLOCK {
                    assert!(!store.gpu_unlocked(&key));
                    assert!(store.save_gpu_unlock(&key, true).is_err());
                } else if name == GPU_BOOT {
                    assert!(store.record_gpu(&key, 100, 1, 2).is_err())
                } else {
                    assert!(store.load().is_err())
                }
                drop(store);
                fs::remove_file(&path).unwrap();
                assert_eq!(
                    path.symlink_metadata().unwrap_err().kind(),
                    io::ErrorKind::NotFound
                );
                assert_eq!(fs::read(&target).unwrap(), raw);
            };
            fs::hard_link(&target, &path).expect("hard link required");
            check();
            println!("hardlink rejected, anchor unchanged");
            for dest in [&target, &data.join("missing")] {
                if let Err(e) = symlink_file(dest, &path) {
                    if e.raw_os_error() == Some(1314) {
                        println!("file symlink skipped privilege 1314");
                        break;
                    }
                    panic!("{e}");
                }
                let attr = path.symlink_metadata().unwrap().file_attributes();
                assert_eq!(attr & 0x410, 0x400);
                check();
                println!(
                    "file symlink dangling={} attributes={attr:#x} rejected, anchor unchanged",
                    dest != &target
                );
            }
        }
        let link = root.join("maintenance");
        fs::remove_dir(&link).unwrap();
        let output=std::process::Command::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
       .creation_flags(0x08000000)
       .args(["-NoProfile","-NonInteractive","-Command",r#"$ErrorActionPreference='Stop'; if([IO.DriveInfo]::new('D').DriveFormat -ne 'NTFS'){throw 'NTFS required'};New-Item -ItemType Junction -Path $env:OPENME_TEST_LINK -Target $env:OPENME_TEST_TARGET | Out-Null"#])
       .env("OPENME_TEST_LINK",&link).env("OPENME_TEST_TARGET",root.join("plugins")).output().unwrap();
        assert!(output.status.success(), "{:?}", output.stderr);
        let attr = link.symlink_metadata().unwrap().file_attributes();
        assert_eq!(attr & 0x410, 0x410);
        assert!(Store::open(root).is_err());
        fs::remove_dir(&link).unwrap();
        assert_eq!(
            link.symlink_metadata().unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(root.join("plugins").is_dir());
        fs::create_dir(&link).unwrap();
        fs::rename(&target, &path).unwrap();
        assert_eq!(Store::open(root).unwrap().load().unwrap().0, State::Loaded);
        println!(
            "NTFS junction attributes={attr:#x} rejected, target retained, ordinary load restored"
        );
    });
    println!("NTFS fixture Drop verified NotFound");
}

#[test]
fn gpu_boot_reopen_preserves_actual_initial_only_within_same_boot() {
    exercise(|root, data| {
        let key = "b".repeat(64);
        let other = "a".repeat(64);
        let record = |k: &str, t, n, r| Store::open(root).unwrap().record_gpu(k, t, n, r);
        assert_eq!(record(&key, 100, 0, 2).unwrap(), 2);
        assert_eq!(record(&key, 105, 2, 1).unwrap(), 2);
        assert_eq!(record(&key, 106, 2, 1).unwrap(), 1);
        assert_eq!(record(&other, 106, 1, 0).unwrap(), 0);
        for raw in [
            vec![0; 4097],
            b"{}".to_vec(),
            br#"{"device_key":"junk"}"#.to_vec(),
        ] {
            fs::write(data.join(GPU_BOOT), &raw).unwrap();
            assert!(record(&key, 106, 2, 2).is_err());
            assert_eq!(fs::read(data.join(GPU_BOOT)).unwrap(), raw);
        }
    });
}

#[test]
fn legacy_limit_is_unowned_and_rollback_cannot_replace_a_new_target() {
    use crate::driver::Save;
    exercise(|root, data| {
        let store = Store::open(root).unwrap();
        let key = "a".repeat(64);
        let support = [161, 148];
        let get = || {
            store
                .battery_limit(&key, support)
                .map(|(_, v)| (v.percent, v.override_owned))
        };
        fs::write(
            data.join(BATTERY_LIMIT),
            serde_json::to_vec(
                &json!({"device_key":key,"support1":161,"support2":148,"percent":60}),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(get(), Some((60, false)));
        assert_eq!(store.update_ownership(&key, support, 60, true), Save::Saved);
        assert_eq!(get(), Some((60, true)));
        assert_eq!(
            store.update_ownership(&key, support, 60, false),
            Save::Saved
        );
        assert_eq!(get(), Some((60, false)));
        assert_eq!(store.save_limit(&key, support, 80, true), Save::Saved);
        assert_eq!(
            store.update_ownership(&key, support, 60, false),
            Save::Blocked
        );
        assert_eq!(get(), Some((80, true)));
        assert_eq!(
            store.commit_limit(&key, support, 100, false, Some((80, false))),
            Save::Blocked
        );
        assert_eq!(
            store.commit_limit(&key, support, 100, false, Some((80, true))),
            Save::Saved
        );
        assert!(!store.has_battery_limit(&key, support));
        assert_eq!(
            store.update_ownership(&key, support, 80, false),
            Save::Blocked
        );
        assert_eq!(get(), Some((100, false)));
    })
}

#[test]
fn old_v8_options_default_off_and_osd_is_persistent() {
    exercise(|root, data| {
        fs::remove_dir(data.join("profiles")).unwrap();
        let mut store = Store::open(root).unwrap();
        assert!(store.initialize_clean().unwrap());
        let mut settings = store.load().unwrap().1.unwrap();
        settings.options.panel.motion = 2;
        settings.toggles[5] = false;
        store.save(&settings).unwrap();
        let raw = fs::read(data.join(CURRENT)).unwrap();
        let value: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(value["Version"], 9);
        assert!(value.pointer("/Settings/Options/restore_mode").is_none());
        let mut recovered = decode(&raw).unwrap();
        assert!(!recovered.options.restore_mode && !recovered.toggles[5]);
        assert!(!recovered.options.battery_performance);
        assert!(!recovered.sleep_office && value.pointer("/Settings/SleepOffice").is_none());
        recovered.sleep_office = true;
        recovered.options.battery_performance = true;
        assert!(value.pointer("/Settings/Options/restore_filter").is_none());
        assert!(!recovered.options.restore_filter);
        recovered.options.restore_filter = true;
        recovered.filter = true;
        recovered.options.restore_mode = true;
        store.save(&recovered).unwrap();
        let raw = fs::read(data.join(CURRENT)).unwrap();
        assert!(decode(&raw).unwrap().options.restore_mode);
        assert!(decode(&raw).unwrap().options.battery_performance);
        assert!(decode(&raw).unwrap().sleep_office);
        assert!(decode(&raw).unwrap().options.restore_filter && decode(&raw).unwrap().filter);
    });
}

mod h4_corpus {
    include!("../../../../crates/openme-core-isolated/src/tests/h4_corpus.rs");
}

#[test]
fn h4_store_corpus() {
    use h4_corpus::Expected::*;
    h4_corpus::check(true, plugins::corpus_hash, |label, raw, expected| {
        exercise(|root, data| {
            let current = data.join(CURRENT);
            fs::write(&current, raw).unwrap();
            let mut store = Store::open(root).unwrap();
            let result = store.load();
            match expected {
                Loaded { mode, minimum } => {
                    let (state, value) = result.unwrap();
                    assert_eq!(state, State::Loaded, "{label}");
                    let c = value.unwrap();
                    assert_eq!(c.mode, mode, "{label}");
                    assert_eq!(fs::read(&current).unwrap(), raw, "{label}");
                    store.save(&c).unwrap();
                    let after: Value =
                        serde_json::from_slice(&fs::read(&current).unwrap()).unwrap();
                    assert_eq!(after["Version"], minimum.max(9), "{label}");
                    assert!(after.pointer("/Settings/Options/panel").is_some());
                    drop(store);
                    assert_eq!(
                        Store::open(root).unwrap().load().unwrap(),
                        (State::Loaded, Some(c)),
                        "{label}"
                    );
                    return;
                }
                Future(n) => assert_eq!(result.unwrap(), (State::ReadOnly(n), None), "{label}"),
                Quarantine => assert_eq!(result.unwrap(), (State::Quarantined, None), "{label}"),
                Oversize => assert_eq!(
                    result.unwrap_err().kind(),
                    io::ErrorKind::InvalidData,
                    "{label}"
                ),
            }
            assert!(store.save(&Settings::default()).is_err());
            let bad = data.join(bad(0));
            if matches!(expected, Quarantine) {
                assert!(!current.exists());
                assert_eq!(fs::read(bad).unwrap(), raw);
            } else {
                assert!(!bad.exists());
                assert_eq!(fs::read(current).unwrap(), raw);
            }
        });
    });
}
