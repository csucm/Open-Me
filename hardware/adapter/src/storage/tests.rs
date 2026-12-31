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
            T140_MODE,
            TURBO_PREF,
            "turbo-submode.pending",
            "t140-mode.pending",
            CLOCK_RECEIPT,
            OBSERVED_CURVES,
            "observed-factory-diag.json",
            "factory-fan-tables.json",
            "factory-fan-tables.pending",
            "fan-exit-receipt.json",
            "fan-exit-receipt.pending",
            "fan-table-origin.json",
            "observed-curves.pending",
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
fn r28_turbo_record_is_closed_and_device_bound() {
    use openme_model::TurboSubmode::*;
    exercise(|root, data| {
        fs::remove_dir(data.join("profiles")).unwrap();
        let mut store = Store::open(root).unwrap();
        let key = "a".repeat(64);
        let control = [16, 0, 161, 148];
        assert!(!store.save_turbo_preference(&key, control, Silent));
        assert!(store.initialize_clean().unwrap());
        let original = fs::read(data.join(CURRENT)).unwrap();
        assert!(store.save_turbo_preference(&key, control, Silent));
        assert_eq!(store.turbo_preference(&key, control), Some(Silent));
        assert_eq!(store.turbo_preference(&"b".repeat(64), control), None);
        assert_eq!(store.turbo_preference(&key, [16, 0, 161, 180]), None);
        assert!(store.save_turbo_preference(&key, control, High));
        assert_eq!(store.turbo_preference(&key, control), Some(High));
        let file = data.join(TURBO_PREF);
        let mut bad: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        bad["extra"] = true.into();
        fs::write(&file, serde_json::to_vec(&bad).unwrap()).unwrap();
        assert_eq!(store.turbo_preference(&key, control), None);
        let array = serde_json::json!([key, control, "silent"]);
        fs::write(&file, serde_json::to_vec(&array).unwrap()).unwrap();
        assert_eq!(store.turbo_preference(&key, control), None);
        fs::write(&file, b"{").unwrap();
        assert_eq!(store.turbo_preference(&key, control), None);
        assert_eq!(fs::read(data.join(CURRENT)).unwrap(), original);
    });
}
#[test]
fn r27_t140_restore_needs_a_matching_opt_in_and_closed_receipt() {
    use crate::driver::Save;
    exercise(|root, data| {
        fs::remove_dir(data.join("profiles")).unwrap();
        let mut s = Store::open(root).unwrap();
        let key = "c".repeat(64);
        assert_eq!(s.save_t140(&key, 0), Save::Blocked);
        assert!(s.initialize_clean().unwrap());
        let mut legacy = s.committed().unwrap();
        legacy.options.restore_mode = true;
        legacy.mode = 2;
        s.save(&legacy).unwrap();
        assert!(s.t140_target(&key).is_none());
        assert_eq!(s.save_t140("invalid", 1), Save::Blocked);
        assert_eq!(s.save_t140(&key, 3), Save::Blocked);
        let pending = data.join("openme-config.pending");
        fs::write(&pending, b"busy").unwrap();
        assert_eq!(s.save_t140(&key, 2), Save::Failed);
        assert!(s.t140_target(&key).is_none());
        fs::remove_file(&pending).unwrap();
        assert_eq!(s.save_t140(&key, 2), Save::Saved);
        assert_eq!(s.t140_target(&key).unwrap().2, 2);
        assert!(s.t140_target(&"b".repeat(64)).is_none());
        fs::write(&pending, b"busy").unwrap();
        assert_eq!(s.save_t140(&key, 1), Save::Failed);
        assert!(s.t140_target(&key).is_none());
        fs::remove_file(&pending).unwrap();
        assert_eq!(s.save_t140(&key, 1), Save::Saved);
        assert_eq!(s.t140_target(&key).unwrap().2, 1);
        for raw in [
            format!(r#"["{key}",1]"#),
            format!(r#"{{"key":"{key}","mode":1,"extra":1}}"#),
            format!(r#"{{"key":"{key}","mode":3}}"#),
            format!(r#"{{"key":"{key}","mode":1,"mode":1}}"#),
            "x".repeat(1025),
        ] {
            fs::write(data.join(T140_MODE), raw).unwrap();
            assert!(s.t140_target(&key).is_none());
        }
        fs::remove_file(data.join(T140_MODE)).unwrap();
        assert_eq!(s.save_t140(&key, 0), Save::Saved);
        legacy.options.restore_mode = false;
        legacy.mode = 0;
        s.save(&legacy).unwrap();
        assert!(s.t140_target(&key).is_none());
        s.sealed = true;
        assert_eq!(s.save_t140(&key, 0), Save::Blocked);
    });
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
fn r31_fan_restore_requires_the_same_encoded_curve() {
    use crate::driver::Save;
    exercise(|root, data| {
        let s = Store::open(root).unwrap();
        let key = "b".repeat(64);
        let ctrl = [16, 7, 161, 148];
        let mut row = CustomRestore {
            id: "curve".into(),
            tuning: openme_protocol::Tuning::preset(2),
            running: 1,
            gpu: openme_protocol::GpuPower::Keep,
            thermal: openme_protocol::CpuThermal::Keep,
            curve: true,
            owner: None,
        };
        row.tuning.fans = [[10, 20, 30, 40, 50, 60, 80, 100]; 2];
        assert_ne!(mode_key(&key, Some(&row)), key);
        assert_eq!(s.save_mode(&key, ctrl, 3, Some(row.clone())), Save::Saved);
        assert!(s.mode_record(&key, ctrl).unwrap().3);
        assert!(s.mode_record(&"c".repeat(64), ctrl).is_none());
        let dest = data.join(FACTORY_MODE);
        let mut old: FactoryMode = serde_json::from_slice(&fs::read(&dest).unwrap()).unwrap();
        old.device_key = key.clone();
        fs::write(&dest, serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(!s.mode_record(&key, ctrl).unwrap().3);
        row.tuning.fans[1][6] = 100;
        assert_eq!(mode_key(&key, Some(&row)), key);
        row.curve = false;
        row.tuning.fans[1][6] = 80;
        assert_eq!(mode_key(&key, Some(&row)), key);
    });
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
                    storage_owned: false,
                    controller: None,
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
        let old = store.battery_limit(&key, support).unwrap().1.stamp();
        let control = [26, 7, 161, 148];
        let owned = LimitStamp::new(control, 60, true, true);
        let reverted = LimitStamp {
            gate: false,
            ..owned
        };
        assert_eq!(
            store.commit_limit(&key, support, owned, Some(old)),
            Save::Saved
        );
        assert_eq!(get(), Some((60, true)));
        assert_eq!(
            store.commit_limit(&key, support, reverted, Some(owned)),
            Save::Saved
        );
        assert_eq!(get(), Some((60, false)));
        let saved = store.battery_limit(&key, support).unwrap().1.stamp();
        assert!(saved.storage && saved.bound(control) && !saved.bound([26, 3, 161, 148]));
        let other = LimitStamp::new(control, 80, true, false);
        assert_eq!(
            store.commit_limit(
                &key,
                support,
                other,
                Some(LimitStamp {
                    storage: false,
                    ..saved
                })
            ),
            Save::Blocked
        );
        assert_eq!(
            store.commit_limit(&key, support, other, Some(saved)),
            Save::Saved
        );
        assert_eq!(
            store.commit_limit(&key, support, reverted, Some(owned)),
            Save::Blocked
        );
        assert_eq!(get(), Some((80, true)));
        let full = LimitStamp::new(control, 100, true, true);
        assert!(!full.storage && !full.gate);
        assert_eq!(
            store.commit_limit(
                &key,
                support,
                full,
                Some(LimitStamp {
                    gate: false,
                    ..other
                })
            ),
            Save::Blocked
        );
        assert_eq!(
            store.commit_limit(&key, support, full, Some(other)),
            Save::Saved
        );
        assert!(!store.has_battery_limit(&key, support));
        assert_eq!(
            store.commit_limit(&key, support, reverted, Some(other)),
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

#[test]
fn v71_firmware_recovery_binds_identity_and_limits() {
    exercise(|root, _| {
        let mut store = Store::open(root).unwrap();
        store.load().unwrap();
        let key = "a".repeat(64);
        let c = [26, 7, 161, 151];
        let mut image = crate::board::FactoryImage {
            mode: crate::board::ModeEvidence([0, 0, 0, 0, 0, 0, 64, 0, 0, 0, 0]),
            limits: [35, 35, 65, 54, 54, 65, 80, 80, 80],
            table: [0; 96],
        };
        drop(store.save_firmware(&key, c, &image).unwrap());
        assert!(store.pin_firmware(&key, c, image.limits).is_some());
        assert!(store.pin_firmware(&key, c, [35; 9]).is_none());
        assert!(store.pin_native_table(&key, c, image.limits, 2).is_none());
        image.table[3] = 1;
        assert!(store.save_firmware(&key, c, &image).is_none());
    })
}
#[test]
fn r27_independent_exit_receipt_and_diagnostic_cache() {
    use openme_protocol::diagnostics::CurveSource::*;
    exercise(|root, _| {
        let mut store = Store::open(root).unwrap();
        store.load().unwrap();
        let key = "a".repeat(64);
        let control = [26, 7, 161, 151];
        let limits = [35; 9];
        for n in 0..3 {
            let r = store
                .factory_report(&key, control, limits, Some((n, &[n as u8 + 1; 96])), None)
                .unwrap();
            assert!(r.valid());
            assert_eq!(r.observed_mask, (2 << n) - 1);
            assert_eq!(r.sources[n], Live);
        }
        let cached = store
            .factory_report(&key, control, limits, None, None)
            .unwrap();
        assert!(cached.complete && cached.sources == [ObservedCache; 3]);
        assert_eq!(
            store
                .factory_report(&key, control, [36; 9], None, None)
                .unwrap()
                .sources,
            [Missing; 3]
        );
        assert_eq!(
            store
                .factory_report(&"b".repeat(64), control, limits, None, None)
                .unwrap()
                .observed_mask,
            0
        );
        let partial = store
            .factory_report(&key, control, [255; 9], Some((1, &[42; 96])), None)
            .unwrap();
        assert!(
            partial.valid()
                && partial.limits == Some([255; 9])
                && partial.limits_valid_mask == 0
                && partial.observed_mask == 2
        );
    });
}

#[test]
fn r27_diagnostic_merges_slots_and_keeps_partial_power_out_of_exit_proofs() {
    use openme_protocol::diagnostics::CurveSource::*;
    exercise(|root, _| {
        let mut store = Store::open(root).unwrap();
        store.load().unwrap();
        let key = "a".repeat(64);
        let control = [26, 7, 161, 151];
        let limits = [0, 0, 0, 255, 255, 255, 60, 70, 80];
        let capture = |n: u8, prev| {
            store
                .factory_report(
                    &key,
                    control,
                    limits,
                    Some((n as usize, &[n + 1; 96])),
                    prev,
                )
                .unwrap()
        };
        let mut older = capture(0, None);
        assert_eq!(older.limits_valid_mask, 4);
        let disk = capture(1, None);
        assert_eq!(disk.observed_mask, 3);
        older.mark_cached();
        assert_eq!(older.sources, [ObservedCache, Missing, Missing]);
        assert_eq!(older.limits_source, ObservedCache);
        assert!(older.valid());
        let mut merged = capture(2, Some(&older));
        assert_eq!(merged.sources, [ObservedCache, ObservedCache, Live]);
        assert_eq!(merged.curves[1], disk.curves[1]);
        assert!(merged.complete && merged.valid());
        merged.mark_cached();
        assert_eq!(merged.sources, [ObservedCache; 3]);
        assert!(merged.valid() && merged.complete);
        let reopened = store
            .factory_report(&key, control, limits, None, None)
            .unwrap();
        assert_eq!(reopened.curves, merged.curves);
        let mut other = limits;
        other[0] = 1;
        assert_eq!(
            store
                .factory_report(&key, control, other, None, Some(&merged))
                .unwrap()
                .observed_mask,
            0
        );
        assert!(!store.data.join("fan-exit-receipt.json").exists());
    });
}

#[test]
fn v71_entry_only_bridges_the_current_custom_session() {
    exercise(|root, _| {
        let mut store = Store::open(root).unwrap();
        store.load().unwrap();
        let key = "a".repeat(64);
        let c = [26, 7, 161, 180];
        let mut i = crate::board::FactoryImage {
            mode: crate::board::ModeEvidence([129, 16, 16, 131, 0, 0, 64, 8, 4, 0, 0]),
            limits: [35, 45, 70, 55, 65, 90, 145, 155, 145],
            table: [0; 96],
        };
        assert!(store.save_native_table(&key, c, &i).is_none());
        for row in i.table.chunks_exact_mut(48) {
            for j in 0..16 {
                row[j] = j as u8 * 5;
                row[j + 16] = row[j];
                row[j + 32] = j as u8 * 12;
            }
        }
        let turbo = i.table;
        drop(store.save_native_table(&key, c, &i).unwrap());
        assert!(store.pin_native_table(&key, c, i.limits, 0).is_none());
        drop(store.pin_entry(&key, c, &i).unwrap());
        assert_eq!(
            store.pin_native_table(&key, c, i.limits, 0).unwrap().1,
            turbo
        );
        assert!(store.clear_entry(&key, c, i.limits));
        assert!(store.pin_native_table(&key, c, i.limits, 0).is_none());
        drop(store.pin_entry(&key, c, &i).unwrap());
        i.mode.0[1] = 0;
        i.mode.0[2] = 0;
        i.table[47] = 199;
        drop(store.save_native_table(&key, c, &i).unwrap());
        assert_eq!(
            store.pin_native_table(&key, c, i.limits, 1).unwrap().1,
            i.table
        );
        assert_eq!(
            store.pin_native_table(&key, c, i.limits, 2).unwrap().1,
            turbo
        );
        assert!(store.pin_native_table(&key, c, [35; 9], 2).is_none());
        assert!(store
            .pin_native_table(&key, [26, 7, 161, 181], i.limits, 2)
            .is_none());
        assert!(store
            .pin_native_table(&"b".repeat(64), c, i.limits, 2)
            .is_none());
        i.mode.0[1] = 64;
        assert!(store.save_native_table(&key, c, &i).is_none());
        fs::write(store.data.join(factory::LOCAL_TABLES), b"{}").unwrap();
        assert!(store.pin_native_table(&key, c, i.limits, 2).is_none());
    })
}

#[test]
fn v71_reported_factory_bytes_remain_raw_and_zero_proofs_require_a_real_capture() {
    use crate::board::{FactoryImage, ModeEvidence};
    // 0x07cc was sampled by the startup charge gate. Both Windows line
    // states below are synthetic. None of these reports logged line state.
    for (limits, power) in [
        ([45, 45, 145, 75, 85, 145, 145, 155, 145], 1), // S006
        ([45, 45, 100, 75, 85, 100, 145, 150, 145], 1), // S007
        ([45, 45, 145, 75, 85, 145, 145, 150, 145], 129), // S008
        ([45, 45, 120, 55, 55, 120, 90, 90, 120], 1),   // S009
        ([35, 35, 65, 54, 54, 65, 80, 80, 80], 0),      // S010
        ([35, 35, 65, 54, 54, 65, 80, 80, 80], 0),      // S011
        ([45, 45, 145, 75, 85, 145, 145, 155, 145], 1), // S012
        ([45, 45, 200, 75, 75, 200, 130, 130, 200], 0), // S013
        ([35, 35, 65, 54, 54, 65, 80, 80, 80], 0),      // S014
        ([45, 45, 200, 75, 75, 200, 130, 130, 200], 0), // S015
        ([35, 35, 65, 54, 54, 65, 80, 80, 80], 0),      // S016
    ] {
        assert_eq!(
            openme_protocol::diagnostics::FactoryReport::limits_mask(&limits),
            7
        );
        assert!(crate::board::supply::consistent(true, power));
        assert_eq!(crate::board::supply::consistent(false, power), power == 0);
    }
    for (raw, limits) in [
        (
            [5, 16, 16, 131, 32, 0, 64, 0, 0, 8, 128],
            [45, 45, 145, 75, 85, 145, 145, 155, 145],
        ), // S006 all_zero
        (
            [1, 160, 0, 131, 40, 1, 64, 0, 0, 8, 128],
            [45, 45, 145, 75, 85, 145, 145, 155, 145],
        ), // S012 all_zero
        (
            [1, 0, 0, 131, 32, 0, 64, 0, 0, 8, 128],
            [45, 45, 145, 75, 85, 145, 145, 155, 145],
        ), // S012 all_zero
        (
            [129, 16, 16, 131, 32, 0, 64, 0, 0, 8, 128],
            [45, 45, 145, 75, 85, 145, 145, 155, 145],
        ), // S012 all_zero
        (
            [1, 16, 16, 131, 32, 0, 64, 0, 0, 0, 40],
            [45, 45, 200, 75, 75, 200, 130, 130, 200],
        ), // S013 all_zero
        (
            [129, 16, 16, 131, 0, 0, 64, 0, 0, 0, 40],
            [45, 45, 200, 75, 75, 200, 130, 130, 200],
        ), // S015 all_zero
    ] {
        exercise(|root, _| {
            let mut store = Store::open(root).unwrap();
            store.load().unwrap();
            let key = "d".repeat(64);
            let header = [26, 7, 161, 151]; // synthetic binding
            let image = FactoryImage {
                mode: ModeEvidence(raw),
                limits,
                table: [0; 96],
            };
            drop(store.save_firmware(&key, header, &image).unwrap());
            assert!(store.pin_firmware(&key, header, limits).is_some());
            let mut drift = limits;
            drift[8] += 1;
            assert!(store.pin_firmware(&key, header, drift).is_none());
        });
    }
}

#[test]
fn r33_chain_zero_migration_preserves_unfinished_entry_and_revalidates_binding() {
    exercise(|root, _| {
        let mut store = Store::open(root).unwrap();
        store.load().unwrap();
        let key = "a".repeat(64);
        let c = [26, 7, 161, 180];
        let digest = "c".repeat(64);
        assert!(store.mark_table(&key, c, &digest));
        assert!(store.confirmed_software_table(&key, c, &digest));
        assert!(!store.confirmed_software_table(&key, c, &"b".repeat(64)));
        std::fs::write(root.join("data/fan-table-origin.json"), b"invalid").unwrap();
        assert!(store.software_table(&key, c, &digest));
        assert!(!store.confirmed_software_table(&key, c, &digest));
        assert!(store.mark_table(&key, c, &digest));
        let mut i = crate::board::FactoryImage {
            mode: crate::board::ModeEvidence([129, 16, 16, 131, 0, 0, 64, 8, 4, 0, 0]),
            limits: [35, 45, 70, 55, 65, 90, 145, 155, 145],
            table: [0; 96],
        };
        assert!(store.save_native_table(&key, c, &i).is_none());
        for row in i.table.chunks_exact_mut(48) {
            for j in 0..16 {
                row[j] = j as u8 * 5;
                row[j + 16] = row[j];
                row[j + 32] = j as u8 * 12;
            }
        }
        let native = i;
        drop(store.save_native_table(&key, c, &i).unwrap());
        drop(store.pin_entry(&key, c, &i).unwrap());
        i.mode.0[8] = 0;
        i.table = [0; 96];
        assert!(store.save_firmware(&key, c, &i).is_none());
        assert!(store.clear_entry(&key, c, i.limits));
        assert!(store.save_firmware(&"b".repeat(64), c, &i).is_none());
        drop(store.save_firmware(&key, c, &i).unwrap());
        assert!(store.pin_native_table(&key, c, i.limits, 2).is_none());
        drop(store.save_native_table(&key, c, &native).unwrap());
        assert!(store.pin_firmware(&key, c, i.limits).is_none());
        assert_eq!(
            store.pin_native_table(&key, c, i.limits, 2).unwrap().1,
            native.table
        );
    })
}

#[test]
fn r33_chain_power_only_entry_preserves_the_zero_bank_for_a_later_curve() {
    use crate::board::{firmware_image, Evidence, FactoryImage, ModeEvidence};
    exercise(|root, _| {
        let mut store = Store::open(root).unwrap();
        store.load().unwrap();
        let key = "a".repeat(64);
        let control = [26, 7, 161, 148];
        let mut e = Evidence {
            mode: ModeEvidence([1, 16, 16, 0, 16, 0, 64, 0, 0, 8, 128]),
            limits: [45, 65, 75, 0, 145, 155, 145],
            office_balance: [35, 45, 70, 55, 65, 90],
            turbo_tcc: None,
            power: 1,
            fans: Some([0; 96]),
            device: None,
            gpu: None,
        };
        let pin = crate::board::fans::pin_on_entry;
        assert!(!pin(false, false, &e));
        assert!(pin(true, false, &e));
        let mut image = FactoryImage {
            mode: e.mode,
            limits: e.factory_limits(),
            table: e.fans.unwrap(),
        };
        drop(store.save_firmware(&key, control, &image).unwrap());
        e.mode.0[0] = 129;
        e.mode.0[3] = 131;
        e.mode.0[6] = 65;
        image.mode = e.mode;
        assert!(!pin(true, false, &e));
        assert!(pin(true, true, &e));
        assert!(store.save_firmware(&key, control, &image).is_none());
        for (device, expected) in [(&key, true), (&"b".repeat(64), false)] {
            assert_eq!(
                firmware_image(
                    &image,
                    || store.pin_firmware(device, control, image.limits).is_some(),
                    || false
                ),
                expected
            );
        }
    })
}
