use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) fn fixture(run: impl FnOnce(&Path, &Path)) {
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    let base = Path::new(r"D:\OpenMe\build-out");
    let _base = pin(base).unwrap();
    let root = base.join(format!(
        "e62a2-test-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).unwrap();
    let dir = root.join("audit");
    run(&root, &dir.join(NAMES[0]));
    if let Ok(_pin) = pin(&dir) {
        for name in NAMES {
            let _ = fs::remove_file(dir.join(name));
        }
    }
    fs::remove_dir(&dir).unwrap();
    fs::remove_dir(&root).unwrap();
}

pub(crate) fn quiet(audit: &Audit) -> u64 {
    audit.writer.finish(Duration::from_secs(5));
    let q = audit.writer.lock();
    assert!(!q.running && q.pending.is_empty() && q.idle.is_some());
    q.dropped
}

fn records(path: &Path) -> Vec<Record> {
    let raw = fs::read(path).unwrap();
    assert!(raw.ends_with(b"\n"));
    raw.split_inclusive(|&b| b == b'\n')
        .map(|line| {
            assert!(line.len() <= LINE_LIMIT && !line.contains(&b'\r') && !line.contains(&0));
            let r = serde_json::from_slice::<Record>(line).unwrap();
            assert_eq!(r.encode().unwrap(), line);
            r
        })
        .collect()
}

#[test]
fn q54_failed_probe_is_visible_even_without_boot() {
    fixture(|root, path| {
        let mut audit = Audit::new(root);
        audit.record(
            Op::BootFailure(crate::platform::Stage::Hal as u8),
            Status::Fatal,
        );
        drop(audit);
        let log = records(path);
        assert_eq!(log.len(), 1);
        assert!(matches!(log[0].op, Op::BootFailure(48)));
        assert!(log[0].outcome == Status::Fatal);
    });
}
#[test]
fn independent_of_first_clean_store() {
    fixture(|root, path| {
        for d in ["data", "maintenance", "plugins"] {
            fs::create_dir(root.join(d)).unwrap();
        }
        let mut a = Audit::new(root);
        a.record(Op::Boot, Status::Ok);
        assert_eq!(quiet(&a), 0);
        assert_eq!(records(path).len(), 1);
        let mut store = hardware_adapter::storage::Store::open(root).unwrap();
        assert!(store.initialize_clean().unwrap());
        drop(store);
        fs::remove_file(root.join("data/openme-config.json")).unwrap();
        for d in ["data", "maintenance", "plugins"] {
            fs::remove_dir(root.join(d)).unwrap();
        }
    });
}

#[test]
fn schema_excludes_payloads() {
    fixture(|root, path| {
        let secret = "user-text\r\nC:\\private\\user\0SID-unique raw-byte-block";
        let mut a = Audit::new(root);
        for c in [
            Command::Rename(secret.into()),
            Command::BeginRefresh {
                display: secret.into(),
                expected_hz: 55,
                target_hz: 88,
            },
            Command::Gpu {
                target: 2,
                expected: 3,
                running: 1,
                epoch: 8888888,
            },
        ] {
            a.record(Op::command(&c), Status::Rejected);
        }
        assert_eq!(quiet(&a), 0);
        assert_eq!(records(path).len(), 3);
        let raw = fs::read_to_string(path).unwrap();
        for s in [
            "user-text",
            "private",
            "SID-unique",
            "raw-byte-block",
            "8888888",
            "epoch",
            "display",
            "target_hz",
        ] {
            assert!(!raw.contains(s));
        }
        let max = Record {
            clocks: None,
            seq: u64::MAX,
            rel_ms: u64::MAX,
            op: Op::ConfirmRefresh,
            outcome: Status::PeerDisconnect,
            suppressed: u64::MAX,
            dropped: u64::MAX,
        };
        assert!(max.encode().unwrap().len() <= 2048);
    });
}

#[test]
fn rotate_at_exact_budget_and_evict_oldest() {
    assert_eq!((FILE_LIMIT, LINE_LIMIT), (1_048_576, 2048));
    fixture(|root, path| {
        let dir = Directory::create(root).unwrap();
        let mut r = Record {
            clocks: None,
            seq: 1,
            rel_ms: 0,
            op: Op::Mode,
            outcome: Status::Confirmed,
            suppressed: 0,
            dropped: 0,
        };
        let limit = 2 * r.encode().unwrap().len() as u64;
        for seq in 1..=9 {
            r.seq = seq;
            dir.append(&r.encode().unwrap(), limit).unwrap();
            assert!(fs::read_dir(&dir.path).unwrap().count() <= 4);
        }
        assert_eq!(records(path).len(), 1);
        for (name, seq) in NAMES.iter().zip([9, 7, 5, 3]) {
            let slot = dir.path.join(name);
            assert!(slot.metadata().unwrap().len() <= limit);
            assert_eq!(records(&slot)[0].seq, seq);
        }
    });
}

#[test]
fn bounded_window_flushes_on_deadline_change_and_drop() {
    fixture(|root, path| {
        let mut a = Audit::new(root);
        let now = a.start;
        let key = (Op::Gpu, Status::Rejected);
        a.at(now, key);
        assert_eq!(quiet(&a), 0);
        assert_eq!(records(path).len(), 1);
        for _ in 0..500 {
            a.at(now, key);
        }
        a.expire(now + WINDOW - Duration::from_millis(1));
        assert_eq!(a.deadline(), Some(now + WINDOW));
        assert_eq!(records(path).len(), 1);
        a.expire(now + WINDOW);
        assert!(a.deadline().is_none());
        for _ in 0..3 {
            a.at(now + WINDOW, key);
        }
        for _ in 0..2 {
            a.at(now + WINDOW, (Op::Gpu, Status::Busy));
        }
        let writer = a.writer.clone();
        drop(a);
        writer.finish(Duration::from_secs(5));
        let rows = records(path);
        assert_eq!(
            rows.iter().map(|r| r.suppressed).collect::<Vec<_>>(),
            [0, 500, 0, 2, 0, 1]
        );
        assert!(rows.windows(2).all(|r| r[0].seq < r[1].seq));
    });
}

#[test]
fn disk_full_denied_and_queue_overflow_account_for_every_event() {
    fixture(|root, path| {
        let mut a = Audit::new(root);
        let now = a.start;
        a.writer.lock().idle.as_mut().unwrap().fault = Some(112);
        a.at(now, (Op::Battery, Status::Sent));
        assert_eq!(quiet(&a), 1);
        let retry = a.writer.lock().retry.unwrap();
        for _ in 0..4 {
            a.at(now, (Op::Battery, Status::Busy));
        }
        a.flush(now);
        assert_eq!(quiet(&a), 5);
        a.writer.lock().idle.as_mut().unwrap().fault = Some(5);
        a.at(retry, (Op::Mode, Status::Applied));
        assert_eq!(quiet(&a), 6);
        let retry = a.writer.lock().retry.unwrap();
        a.writer.lock().idle.as_mut().unwrap().fault = None;
        a.at(retry, (Op::Brightness, Status::Applied));
        assert_eq!(quiet(&a), 0);
        assert_eq!(records(path)[0].dropped, 6);
        // Model a writer blocked in I/O. Producer remains bounded.
        a.writer.lock().running = true;
        for _ in 0..CAPACITY + 7 {
            a.send(retry, (Op::Mode, Status::Busy), 0);
        }
        assert_eq!(a.writer.lock().pending.len(), CAPACITY);
        assert_eq!(a.writer.lock().dropped, 7);
        a.writer.drain();
        assert_eq!(quiet(&a), 0);
        assert_eq!(records(path)[1].dropped, 7);
    });
}

#[test]
fn locked_readonly_and_corrupt_tail_fail_closed_then_recover() {
    fixture(|root, path| {
        let mut a = Audit::new(root);
        let mut now = a.start;
        fs::write(path, []).unwrap();
        let lock = open(path, 0x8000_0000, false).unwrap();
        a.at(now, (Op::Boot, Status::Ok));
        assert_eq!(quiet(&a), 1);
        drop(lock);
        let original = path.metadata().unwrap().permissions();
        let mut ro = original.clone();
        ro.set_readonly(true);
        fs::set_permissions(path, ro).unwrap();
        now = a.writer.lock().retry.unwrap();
        a.at(now, (Op::Attach, Status::Ok));
        let lost = quiet(&a);
        fs::set_permissions(path, original).unwrap();
        assert_eq!(lost, 2);
        for (i, fragment) in ["{\"op\":", "garbage\n"].iter().enumerate() {
            fs::write(path, fragment).unwrap();
            now = a.writer.lock().retry.unwrap();
            a.at(now, (Op::Mode, Status::Confirmed));
            a.flush(now);
            assert_eq!(quiet(&a), 3 + i as u64);
            assert_eq!(fs::read_to_string(path).unwrap(), *fragment);
        }
        fs::remove_file(path).unwrap();
        now = a.writer.lock().retry.unwrap();
        a.at(now, (Op::Shutdown, Status::Ok));
        assert_eq!(quiet(&a), 0);
        assert_eq!(records(path)[0].dropped, 4);
    });
}

#[test]
fn short_write_rolls_back_only_the_new_fragment() {
    fixture(|root, path| {
        let dir = Directory::create(root).unwrap();
        let line = Record {
            clocks: None,
            seq: 1,
            rel_ms: 0,
            op: Op::Mode,
            outcome: Status::Ok,
            suppressed: 0,
            dropped: 0,
        }
        .encode()
        .unwrap();
        dir.append(&line, FILE_LIMIT).unwrap();
        let err = dir
            .append_with(&line, FILE_LIMIT, |f, bytes, offset| {
                f.seek_write(&bytes[..8], offset)
            })
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WriteZero);
        assert_eq!(fs::read(path).unwrap(), line);
        dir.append(&line, FILE_LIMIT).unwrap();
        assert_eq!(records(path).len(), 2);
    });
}

#[test]
#[ignore = "Run separately on NTFS with symlink permission"]
fn ntfs_audit_boundary() {
    use std::os::windows::{
        fs::{symlink_file, MetadataExt},
        process::CommandExt,
    };
    fixture(|root, _| {
        let dir = root.join("audit");
        fs::create_dir(&dir).unwrap();
        let target = root.join("anchor");
        let missing = root.join("absent");
        let original = Record {
            clocks: None,
            seq: 1,
            rel_ms: 0,
            op: Op::Mode,
            outcome: Status::Ok,
            suppressed: 0,
            dropped: 0,
        }
        .encode()
        .unwrap();
        fs::write(&target, &original).unwrap();
        let rejected = || {
            let mut a = Audit::new(root);
            a.record(Op::Boot, Status::Ok);
            assert_eq!(quiet(&a), 1);
            assert_eq!(fs::read(&target).unwrap(), original);
            assert!(!missing.exists());
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        };
        for name in NAMES {
            let slot = dir.join(name);
            fs::hard_link(&target, &slot).unwrap();
            rejected();
            fs::remove_file(&slot).unwrap();
            println!("audit {name} hardlink rejected, anchor unchanged");
            for dest in [&target, &missing] {
                symlink_file(dest, &slot).unwrap();
                let attr = slot.symlink_metadata().unwrap().file_attributes();
                assert_eq!(attr, 0x420);
                rejected();
                fs::remove_file(&slot).unwrap();
                println!("audit {name} file symlink dangling={} attributes={attr:#x} rejected, anchor unchanged", dest == &missing);
            }
        }
        fs::remove_file(target).unwrap();
        fs::remove_dir(&dir).unwrap();
        let other = root.join("other");
        fs::create_dir(&other).unwrap();
        let output = std::process::Command::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
            .creation_flags(0x08000000)
            .args(["-NoProfile","-NonInteractive","-Command",r#"$ErrorActionPreference='Stop';New-Item -ItemType Junction -Path $env:OPENME_TEST_LINK -Target $env:OPENME_TEST_TARGET | Out-Null"#])
            .env("OPENME_TEST_LINK",&dir).env("OPENME_TEST_TARGET",&other).output().unwrap();
        assert!(output.status.success());
        assert_eq!(
            dir.symlink_metadata().unwrap().file_attributes() & 0x410,
            0x410
        );
        let mut a = Audit::new(root);
        a.record(Op::Boot, Status::Ok);
        assert_eq!(quiet(&a), 1);
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
        fs::remove_dir(&dir).unwrap();
        fs::remove_dir(&other).unwrap();
        let retry = a.writer.lock().retry.unwrap();
        a.at(retry, (Op::Mode, Status::Applied));
        assert_eq!(quiet(&a), 0);
        assert_eq!(records(&dir.join(NAMES[0]))[0].dropped, 1);
        println!("audit NTFS junction rejected, target untouched, recovered");
    });
}

#[test]
fn clock_values_share_audit_order_and_do_not_merge_or_fabricate_readings() {
    fixture(|root, path| {
        let mut audit = Audit::new(root);
        let report = audit.clock_recorder();
        audit.record(Op::Boot, Status::Ok);
        let mut trace = Trace {
            restoring: false,
            wake_attempted: false,
            original_mhz: Some([-8, 13]),
            before_mhz: Some([-8, 13]),
            target_mhz: [20, 200],
            attempted: [true, true],
            reason: Reason::Confirmed,
            observed: hardware_adapter::board::clocks::Reading {
                nvml_mhz: Some([20, 200]),
                nvapi_khz: Some([20000, 100000]),
            },
        };
        report(trace);
        trace.attempted = [false, false];
        report(trace);
        trace.restoring = true;
        trace.wake_attempted = true;
        trace.target_mhz = [-8, 13];
        trace.before_mhz = None;
        trace.observed = Default::default();
        trace.reason = Reason::Asleep;
        report(trace);
        audit.record(Op::Shutdown, Status::Unknown);
        assert_eq!(quiet(&audit), 0);
        let rows = records(path);
        assert_eq!(rows.len(), 5);
        assert!(rows.windows(2).all(|r| r[0].seq + 1 == r[1].seq));
        assert!(rows[0].clocks.is_none());
        assert!(matches!(rows[1].op, Op::ClockApply));
        assert_eq!(
            rows[1].clocks.unwrap().observed.nvapi_khz,
            Some([20000, 100000])
        );
        assert_eq!(rows[2].clocks.unwrap().attempted, [false, false]);
        assert!(rows[3].clocks.unwrap().wake_attempted);
        assert!(matches!(rows[3].op, Op::ClockRestore));
        assert!(matches!(rows[3].outcome, Status::Unknown));
        assert_eq!(rows[3].clocks.unwrap().observed.nvml_mhz, None);
    });
}

#[test]
fn q68_unknown_supply_audit_excludes_payload() {
    use openme_protocol::{PolicyKey, PowerCommand};
    for key in [PolicyKey::Usb, PolicyKey::Recovery] {
        fixture(|root, path| {
            let mut audit = Audit::new(root);
            let cmd = Command::Power(PowerCommand::SetPowerPolicy {
                key,
                enabled: true,
                expected: "private-plan".into(),
            });
            audit.record(Op::command(&cmd), Outcome::Unknown.into());
            assert_eq!(quiet(&audit), 0);
            let log = records(path);
            assert_eq!(log.len(), 1);
            assert!(matches!(log[0].op, Op::Power));
            assert!(log[0].outcome == Status::Unknown);
            assert!(!fs::read_to_string(path).unwrap().contains("private-plan"));
        });
    }
}

#[test]
fn r34_previous_exit_requires_adjacent_bounded_untorn_tail() {
    fixture(|root, path| {
        let trace = ExitTrace {
            kind: openme_protocol::diagnostics::ExitKind::EndSession,
            sleep_office_enabled: Some(true),
            last_sleep_office_attempted: Some(false),
            last_sleep_office_confirmed: None,
            ap_owned_before: Some(false),
            return_key_called: true,
            shutdown_recorded: false,
        };
        let mut a = Audit::new(root);
        assert!(a.previous_exit.is_none());
        a.record(Op::Exit(trace), Status::Ok);
        quiet(&a);
        assert_eq!(Audit::new(root).previous_exit, Some(trace));
        a.record(Op::Shutdown, Status::Ok);
        quiet(&a);
        assert_eq!(
            Audit::new(root).previous_exit,
            Some(ExitTrace {
                shutdown_recorded: true,
                ..trace
            })
        );
        a.record(Op::Boot, Status::Ok);
        quiet(&a);
        assert!(Audit::new(root).previous_exit.is_none());
        drop(a);
        for raw in [b"{bad}\n".as_slice(), b"torn", &vec![b'x'; LINE_LIMIT + 1]] {
            fs::write(path, raw).unwrap();
            assert!(Audit::new(root).previous_exit.is_none());
        }
    });
}
