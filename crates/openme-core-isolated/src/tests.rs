use super::*;
use disk::{Fault, CURRENT, LEGACY, LIMIT, PENDING};
use openme_protocol::*;
use std::{fs, path::PathBuf};
const KEY: OperationLease = OperationLease {
    generation: SessionGeneration(1),
    serial: 7,
};

struct Fixture {
    ns: Namespace,
}
impl Fixture {
    fn new() -> Self {
        // Create only a new, unique child of the verified project runs root.
        let tag = format!("p3-test-{:016x}", openme_ipc::random().unwrap());
        let base = isolation::root().unwrap().join("runs");
        if let Err(e) = fs::create_dir(&base) {
            assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        }
        let info = fs::symlink_metadata(&base).unwrap();
        use std::os::windows::fs::MetadataExt;
        assert!(info.is_dir() && info.file_attributes() & 0x400 == 0);
        assert_eq!(base.canonicalize().unwrap(), base);
        fs::create_dir(base.join(&tag)).unwrap();
        Self {
            ns: Namespace::new(&tag).unwrap(),
        }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.ns.names().2.join(name)
    }
    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::write(self.path(name), bytes).unwrap()
    }
    fn get(&self, name: &str) -> Vec<u8> {
        fs::read(self.path(name)).unwrap()
    }
    fn open(&self) -> (Store, Load, Option<Settings>) {
        Store::open(&self.ns).unwrap()
    }
    fn client(&self) -> Client<SimHost> {
        let mut h = SimHost::isolated(0, KEY).unwrap();
        assert_ne!(attach(&self.ns, &mut h).unwrap(), Load::Unavailable);
        let bytes = h.attached(Target::Full, WakeSequence(1)).unwrap();
        Client::new(
            Session::attach(&bytes, KEY, SessionGeneration(0)).unwrap(),
            h,
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let dir = self.ns.names().2;
        assert_eq!(
            dir,
            isolation::root().unwrap().join("runs").join(self.ns.tag())
        );
        assert!(self.ns.tag().starts_with("p3-test-"));
        // Pin the ordinary directory, then unlink leaves without resolving
        // their targets. A dangling file symlink is still a directory entry.
        if let Ok(_pin) = openme_ipc::local::pin(dir) {
            if let Ok(entries) = fs::read_dir(dir) {
                for e in entries.flatten() {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        let result = fs::remove_dir(dir);
        if !std::thread::panicking() {
            result.unwrap();
            assert_missing(dir);
        }
    }
}
#[test]
fn create_replace_reopen_and_recover_after_interrupted_write() {
    let f = Fixture::new();
    let (mut store, status, _) = f.open();
    assert_eq!(status, Load::Defaults);
    let mut c = Settings::default();
    store.save(&c).unwrap();
    c.mode = 2;
    store.save(&c).unwrap();
    let before = f.get(CURRENT);
    for fault in [Fault::PartialWrite, Fault::BeforeRename] {
        store.disk.fault = Some(fault);
        assert_eq!(store.save(&Settings::default()), Err(SaveError::Write));
        assert_eq!(f.get(CURRENT), before);
        assert!(!f.path(PENDING).exists());
    }
    drop(store);
    f.put(PENDING, b"unflushed");
    let (_store, status, loaded) = f.open();
    assert_eq!(status, Load::Loaded);
    assert_eq!(loaded.unwrap(), c);
    assert_eq!(f.get(CURRENT), before);
    assert!(!f.path(PENDING).exists());
}
#[test]
fn future_schema_preserved_and_write_blocked() {
    let f = Fixture::new();
    for original in [
        r#"{"Version":11,"Future":{"unknown":true}}"#,
        r#"{"Version":99,"Future":{"unknown":true}}"#,
        r#"{"Version":1,"Settings":{"Mini":{"Version":8}}}"#,
    ] {
        f.put(CURRENT, original);
        let (mut store, status, loaded) = f.open();
        assert!(matches!(status, Load::FutureReadOnly(_)));
        assert!(loaded.is_none());
        assert_eq!(store.save(&Settings::default()), Err(SaveError::Blocked));
        assert_eq!(f.get(CURRENT), original.as_bytes());
    }
}
#[test]
fn corrupt_originals_are_quarantined_verbatim() {
    let f = Fixture::new();
    let mut settings = Settings::default();
    settings.mode = 12;
    let invalid = serde_json::to_vec(&Document {
        version: 1,
        settings,
    })
    .unwrap();
    for (i, bytes) in [b"{".to_vec(), vec![0xff; 32], invalid, vec![0; LIMIT + 1]]
        .into_iter()
        .enumerate()
    {
        f.put(CURRENT, &bytes);
        let (_store, status, loaded) = f.open();
        assert_eq!(status, Load::Quarantined);
        assert!(loaded.is_none());
        assert_eq!(f.get(&format!("openme-config.corrupt-{i}")), bytes);
        assert!(!f.path(CURRENT).exists());
    }
}
pub(crate) fn assert_missing(path: &std::path::Path) {
    assert_eq!(
        path.symlink_metadata().unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

pub(crate) fn assert_ntfs(path: &std::path::Path) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::GetVolumeInformationByHandleW};
    let file = fs::File::open(path).unwrap();
    let mut name = [0u16; 32];
    // The fixture owns the file for the entire volume query.
    unsafe {
        GetVolumeInformationByHandleW(
            HANDLE(file.as_raw_handle()),
            None,
            None,
            None,
            None,
            Some(&mut name),
        )
        .unwrap();
    }
    assert_eq!(
        String::from_utf16_lossy(&name).trim_end_matches('\0'),
        "NTFS"
    );
    println!("NTFS verified by handle: {}", path.display());
}

pub(crate) fn create_link(link: &std::path::Path, target: &std::path::Path) -> u32 {
    use std::os::windows::fs::{symlink_file, MetadataExt};
    symlink_file(target, link).expect("real NTFS file symlink required");
    let meta = link.symlink_metadata().unwrap();
    let attr = meta.file_attributes();
    assert!(meta.is_symlink());
    assert_eq!(attr & 0x410, 0x400);
    attr
}

// No permission fallback. Require a real file link, check the target on both
// sides of the rejection, and verify that deleting the link only unlinks it.
pub(crate) fn file_link(
    link: &std::path::Path,
    target: &std::path::Path,
    expected: Option<&[u8]>,
    reject: impl FnOnce(),
) {
    assert_missing(link);
    let check_target = || match expected {
        Some(b) => assert_eq!(fs::read(target).unwrap(), b),
        None => assert_missing(target),
    };
    check_target();
    let attr = create_link(link, target);
    match expected {
        Some(bytes) => assert_eq!(fs::read(link).unwrap(), bytes),
        None => assert_eq!(fs::read(link).unwrap_err().kind(), io::ErrorKind::NotFound),
    }
    reject();
    check_target();
    assert!(link.symlink_metadata().unwrap().is_symlink());
    fs::remove_file(link).unwrap();
    assert_missing(link);
    check_target();
    println!("NTFS file symlink {} dangling={} attributes={attr:#x} rejected; unlinked, target unchanged",link.display(),expected.is_none());
}

#[test]
fn namespace_and_single_link_boundary() {
    for bad in [
        "../jump",
        r"..\jump",
        "p2-uia",
        "p3-core-r1",
        "p3-core-r1-compact",
        "D:",
        "abc:stream",
    ] {
        assert!(Namespace::new(bad).is_err());
    }
    let f = Fixture::new();
    f.put("anchor", b"do not overwrite");
    assert_ntfs(&f.path("anchor"));
    for name in [CURRENT, LEGACY, PENDING, "openme-config.lock"] {
        fs::hard_link(f.path("anchor"), f.path(name)).unwrap();
        assert!(Store::open(&f.ns).is_err());
        assert_eq!(f.get("anchor"), b"do not overwrite");
        fs::remove_file(f.path(name)).unwrap();
        println!("NTFS config {name} hardlink rejected");
        for dangling in [false, true] {
            let target = if dangling { "absent" } else { "anchor" };
            file_link(
                &f.path(name),
                &f.path(target),
                (!dangling).then_some(b"do not overwrite"),
                || {
                    assert_eq!(
                        Store::open(&f.ns).err().unwrap().kind(),
                        io::ErrorKind::InvalidData
                    );
                },
            );
            assert_eq!(f.get("anchor"), b"do not overwrite");
            assert_eq!(f.open().1, Load::Defaults);
            println!("config {name} restored Defaults");
        }
    }
    // Exercise unwind cleanup with the link still present.
    let attr = create_link(&f.path(CURRENT), &f.path("anchor"));
    let root = f.ns.names().2.to_owned();
    drop(f);
    assert_missing(&root);
    println!("config Drop removed residual link attributes={attr:#x} and fixture");
}

fn bundle() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "source":"0.7.4",
        "config.json":{"power_mode":4,"battery_limit":60,"active_profile_id":"lab",
            "auto_min_refresh_on_battery":true,"fan_boost":true,
            "custom_profile":{"cpu_pl1_watts":9999},"hardware_snapshot":{"ignored":true}},
        "mini-layout.json":{"Version":1,"Top":["battery","performance"],"Quick":[null,"win","boost",null,null,"screen"]},
        "overview-layout.json":["battery","cpu","gpu"],
        "profiles":[{"id":"lab","name":"合成参数","file_name":"not-opened.json","is_builtin":false,
            "profile":{"cpu_pl1_watts":55,"cpu_pl2_watts":75,"cpu_pl4_watts":130}},
            {"id":"preset_balance","name":"测试均衡","is_builtin":true,
            "profile":{"cpu_pl1_watts":40,"cpu_pl2_watts":65,"cpu_pl4_watts":110}}],
        "display_tuning.json":{"enabled":true,"active_preset_id":"preset_custom",
            "custom_preset":{"id":"preset_custom","color_temp_k":5300,"gain_r":1.0,"gain_g":1.0,"gain_b":0.75,"saturation":1.25,"contrast":1.0,"gamma":1.0},
            "preset_overrides":{"preset_photo":{"id":"preset_photo","color_temp_k":6400,"gain_r":1.0,"gain_g":1.0,"gain_b":1.0,"saturation":1.0,"contrast":1.0,"gamma":1.0}}},
        "icc":"factory"
    })).unwrap()
}
#[test]
fn migration_is_deterministic_one_time_and_preserves_source() {
    let f = Fixture::new();
    let original = bundle();
    f.put(LEGACY, &original);
    let (store, status, c) = f.open();
    assert_eq!(status, Load::Migrated074);
    let c = c.unwrap();
    assert_eq!(c.book.current().name, "合成参数");
    assert_eq!(c.book.saved.values[0], 55);
    assert_eq!(c.applied.values[0], 45);
    assert_eq!(
        c.color.active(),
        &[5300, 4000, 3200, 3200, 3200, 3200, 2400]
    );
    assert!(c.low_refresh && c.filter && c.toggles[6]);
    assert_eq!(c.mode, 3);
    assert_eq!(c.battery_limit, 60);
    assert_eq!(c.icc, IccProfile::Factory);
    assert_eq!(c.mini.top.len(), 2);
    assert_eq!(c.tiles.len(), 3);
    let current = f.get(CURRENT);
    drop(store);
    let (again, status, saved) = f.open();
    assert_eq!(status, Load::Loaded);
    assert_eq!(saved.as_ref(), Some(&c));
    assert_eq!(f.get(CURRENT), current);
    assert_eq!(f.get(LEGACY), original);
    let second = Fixture::new();
    second.put(LEGACY, &original);
    assert_eq!(second.open().2, Some(c));
    assert_eq!(second.get(CURRENT), current);
    drop(again);
    let mut client = f.client();
    assert_eq!(client.session.snapshot().book.current().name, "合成参数");
    client.send(Command::Mode(0)).unwrap();
    drop(client);
    assert_eq!(f.client().session.snapshot().mode, 0);
    assert_eq!(f.get(LEGACY), original);
}
#[test]
fn invalid_legacy_is_read_only_and_never_fabricates_preferences() {
    let f = Fixture::new();
    for src in [
        r#"{"source":"0.7.4","config.json":{"battery_limit":120}}"#,
        r#"{"source":"0.7.5","config.json":{}}"#,
        r#"{"source":"0.7.4","config.json":{},"overview-layout.json":["cpu","cpu"]}"#,
        r#"{"source":"0.7.4","config.json":{},"mini-layout.json":{"Version":99}}"#,
        r#"{"source":"0.7.4","config.json":{"extra":false}}"#,
    ] {
        f.put(LEGACY, src);
        let (mut s, status, c) = f.open();
        assert_eq!(status, Load::InvalidLegacyReadOnly);
        assert!(c.is_none());
        assert_eq!(s.save(&Settings::default()), Err(SaveError::Blocked));
        assert_eq!(f.get(LEGACY), src.as_bytes());
        assert!(!f.path(CURRENT).exists());
    }
}
fn load_book(client: &mut Client<SimHost>) {
    use openme_protocol::wire::Wire;
    let req = client.session.request_page(PageKind::Tuning, 0).unwrap();
    let Wire::PageData(data) = client
        .transport_mut()
        .dispatch(KEY, WakeSequence(1), Wire::PageRequest(req))
        .unwrap()
    else {
        panic!()
    };
    client.session.receive_page(KEY, data).unwrap();
}
#[test]
fn catalogue_and_preferences_survive_reopen_without_restoring_a_lease_or_trial() {
    let f = Fixture::new();
    let mut c = f.client();
    load_book(&mut c);
    let original = c.session.snapshot().book.active.clone();
    let t = Tuning::preset(0);
    let r = c
        .send(Command::Manage {
            active: original.clone(),
            edit: TuneEdit::Create("新建".into(), t),
        })
        .unwrap();
    assert_eq!(r.outcome, Outcome::ConfigurationSaved);
    let id = c.session.snapshot().book.active.clone();
    c.send(Command::Manage {
        active: id.clone(),
        edit: TuneEdit::Select(original.clone()),
    })
    .unwrap();
    c.send(Command::Layout(TileOrder::try_from(vec![]).unwrap()))
        .unwrap();
    c.send(Command::ReadIcc).unwrap();
    c.send(Command::SelectIcc(IccId(1))).unwrap();
    c.send(Command::Calibrate {
        preset: ColorId::PresetVibrant,
        index: 0,
        value: 6000,
    })
    .unwrap();
    c.send(Command::BeginRefresh {
        display: PANEL.into(),
        expected_hz: 165,
        target_hz: 60,
    })
    .unwrap();
    drop(c);
    let mut reopened = f.client();
    let s = reopened.session.snapshot();
    assert_eq!(s.revision, Revision(1));
    assert!(s.trial.is_none() && s.refresh == 165 && s.tiles.is_empty());
    assert_eq!(s.prefs.icc, IccProfile::Factory);
    assert_eq!(s.prefs.color.active()[0], 6000);
    assert_eq!(s.book.active, original);
    load_book(&mut reopened);
    reopened
        .send(Command::Manage {
            active: original,
            edit: TuneEdit::Select(id),
        })
        .unwrap();
    assert_eq!(reopened.session.snapshot().book.saved, t);
}
#[test]
fn failed_commit_is_not_saved_and_confirmed_battery_is_not_rolled_back() {
    let f = Fixture::new();
    let (mut s, _, _) = f.open();
    s.save(&Settings::default()).unwrap();
    let before = f.get(CURRENT);
    s.disk.fault = Some(Fault::BeforeRename);
    let mut h = SimHost::isolated(0, KEY).unwrap();
    h.install_store(Box::new(s), None).unwrap();
    let a = h.attached(Target::Mini, WakeSequence(1)).unwrap();
    let mut c = Client::new(Session::attach(&a, KEY, SessionGeneration(0)).unwrap(), h);
    load_book(&mut c);
    c.send(Command::ReadIcc).unwrap();
    let base = c.session.snapshot().clone();
    for cmd in [
        Command::Preference(Preference::Theme(ThemeChoice::Dark)),
        Command::Preference(Preference::AutoHide(false)),
        Command::Preference(Preference::Motion(3)),
        Command::Preference(Preference::Scope(1)),
        Command::Preference(Preference::LogLevel(3)),
        Command::Preference(Preference::Module(2)),
        Command::SaveMini {
            layout: MiniLayoutV1 {
                top: vec![],
                quick: [None; 6],
                version: 1,
            },
            replace: None,
        },
        Command::Layout(TileOrder::try_from(vec![]).unwrap()),
        Command::Manage {
            active: base.book.active.clone(),
            edit: TuneEdit::Rename("不落盘".into()),
        },
        Command::SelectIcc(IccId(1)),
        Command::Filter(true),
        Command::Mode(0),
    ] {
        let r = c.send(cmd).unwrap();
        assert_eq!(r.outcome, Outcome::ConfigurationSaveFailed);
        assert_eq!(c.session.snapshot(), &base);
        assert_eq!(c.transport_mut().current(), &base);
    }
    let r = c.send(Command::Battery(60)).unwrap();
    assert_eq!(r.outcome, Outcome::ReadbackConfirmed);
    let p = r.result_facts.unwrap().persistence;
    assert_eq!(
        (p.state, p.target, p.write_attempted),
        (4, Some(1), Some(true))
    );
    assert_eq!(c.session.snapshot().percent, Some(60));
    assert_eq!(f.get(CURRENT), before);
    drop(c);
    assert_eq!(f.client().session.snapshot().percent, Some(80));
}
#[test]
fn loaded_image_changed_before_commit_is_never_clobbered() {
    let f = Fixture::new();
    let mut c = f.client();
    c.send(Command::Mode(2)).unwrap();
    let future = br#"{"Version":99}"#;
    f.put(CURRENT, future);
    assert_eq!(
        c.send(Command::Mode(0)).unwrap().outcome,
        Outcome::ConfigurationSaveFailed
    );
    assert_eq!(f.get(CURRENT), future);
    drop(c);
    let mut c = f.client();
    let r = c.send(Command::Battery(100)).unwrap();
    assert_eq!(
        r.result_facts.unwrap().persistence.write_attempted,
        Some(false)
    );
    assert_eq!(f.get(CURRENT), future);
}

#[test]
fn strict_document_and_no_legacy_replay_after_quarantine() {
    let f = Fixture::new();
    let valid = serde_json::to_string(&Document {
        version: 1,
        settings: Settings::default(),
    })
    .unwrap();
    f.put(LEGACY, bundle());
    for (i, bad) in [
        valid.replacen("\"Version\":1", "\"Version\":1,\"Extra\":true", 1),
        valid.replacen("\"Mode\":1", "\"Mode\":1,\"Mode\":1", 1),
        valid.replacen("\"Mode\":1", "\"Mode\":1,\"Extra\":0", 1),
        valid.replacen("\"BatteryLimit\":80", "\"BatteryLimit\":200", 1),
    ]
    .into_iter()
    .enumerate()
    {
        assert_ne!(valid, bad);
        f.put(CURRENT, &bad);
        assert_eq!(f.open().1, Load::Quarantined);
        assert_eq!(f.get(&format!("openme-config.corrupt-{i}")), bad.as_bytes());
        assert_eq!(f.open().1, Load::Quarantined);
        assert!(!f.path(CURRENT).exists());
    }
    let mut c = f.client();
    assert_eq!(c.session.snapshot().mode, 1);
    assert_eq!(
        c.send(Command::Layout(TileOrder::try_from(vec![]).unwrap()))
            .unwrap()
            .outcome,
        Outcome::ConfigurationSaved
    );
    drop(c);
    assert!(f.client().session.snapshot().tiles.is_empty());
}
#[test]
fn no_memory_store_and_no_fixture_or_transient_state_leaks() {
    let f = Fixture::new();
    let mut host = SimHost::isolated(0, KEY).unwrap();
    let r = host
        .dispatch(
            KEY,
            WakeSequence(1),
            wire::Wire::Request(Request {
                request_id: RequestId(1),
                revision: Revision(1),
                command: Command::Mode(2),
            }),
        )
        .unwrap();
    assert!(matches!(r, wire::Wire::Receipt(_)));
    assert!(!f.path(CURRENT).exists());
    let mut c = f.client();
    assert!(Store::open(&f.ns).is_err());
    c.send(Command::MockProfile(2)).unwrap();
    c.send(Command::Brightness(85)).unwrap();
    assert!(!f.path(CURRENT).exists());
    c.send(Command::Battery(60)).unwrap();
    drop(c);
    let reopened = f.client();
    assert_eq!(reopened.session.snapshot().percent, Some(60));
    assert_eq!(reopened.session.snapshot().profile, 0);
    assert_eq!(reopened.session.snapshot().brightness, 60);
}

#[test]
fn persisted_mini_beats_fixture_only_after_explicit_replacement() {
    use openme_model::mini::{MiniCard, QuickAction};
    let f = Fixture::new();
    let open = || {
        let mut h = SimHost::with_layout(0, KEY, LayoutExample::Invalid).unwrap();
        attach(&f.ns, &mut h).unwrap();
        let bytes = h.attached(Target::Full, WakeSequence(1)).unwrap();
        Client::new(
            Session::attach(&bytes, KEY, SessionGeneration(0)).unwrap(),
            h,
        )
    };
    let mut c = open();
    c.send(Command::Mode(0)).unwrap();
    drop(c);
    let mut c = open();
    assert_eq!(c.session.snapshot().mini.replacement_version(), Some(2));
    let mut layout = MiniLayoutV1 {
        version: 1,
        top: vec![MiniCard::Keyboard, MiniCard::Battery],
        quick: [None; 6],
    };
    layout.quick[5] = Some(QuickAction::Screen);
    let cmd = Command::SaveMini {
        layout: layout.clone(),
        replace: Some(2),
    };
    assert_eq!(c.send(cmd).unwrap().outcome, Outcome::ConfigurationSaved);
    assert_eq!(c.session.snapshot().mini.source, MiniSource::Saved);
    drop(c);
    let mut c = open();
    assert_eq!(c.session.snapshot().mini.effective, layout);
    layout.top.clear();
    layout.quick = [None; 6];
    c.send(Command::SaveMini {
        layout: layout.clone(),
        replace: None,
    })
    .unwrap();
    drop(c);
    assert_eq!(f.client().session.snapshot().mini.effective, layout);
}

#[test]
fn e32_settings_remain_v1_until_editor_save_then_upgrade_without_downgrade() {
    let f = Fixture::new();
    let mut c = f.client();
    c.send(Command::Mode(0)).unwrap();
    let before = f.get(CURRENT);
    assert_eq!(
        serde_json::from_slice::<Header>(&before).unwrap().version,
        1
    );
    assert!(!String::from_utf8(before.clone())
        .unwrap()
        .contains("MiniSaved"));
    drop(c);
    let mut c = f.client();
    assert_eq!(c.session.snapshot().mode, 0);
    assert_eq!(f.get(CURRENT), before);
    c.send(Command::SaveMini {
        layout: MiniLayoutV1::default(),
        replace: None,
    })
    .unwrap();
    drop(c);
    let upgraded = f.get(CURRENT);
    assert_eq!(
        serde_json::from_slice::<Header>(&upgraded).unwrap().version,
        2
    );
    let mut c = f.client();
    c.send(Command::Mode(1)).unwrap();
    drop(c);
    let doc: Document = serde_json::from_slice(&f.get(CURRENT)).unwrap();
    assert_eq!(doc.version, 2);
    assert!(doc.settings.mini_saved);
    assert_eq!(doc.settings.mini, MiniLayoutV1::default());
}

#[test]
fn options_upgrade_reopen_and_failure_keep_confirmed_values() {
    let f = Fixture::new();
    let mut c = f.client();
    assert_eq!(c.session.snapshot().options, Options::default());
    c.send(Command::Mode(0)).unwrap();
    drop(c);
    let mut c = f.client();
    for key in [
        Preference::Startup,
        Preference::RestoreMode,
        Preference::Wake(WakeMode::Full),
        Preference::Automatic,
    ] {
        assert_eq!(
            c.send(Command::Preference(key)).unwrap().outcome,
            Outcome::ConfigurationSaved
        )
    }
    drop(c);
    assert_eq!(
        serde_json::from_slice::<Header>(&f.get(CURRENT))
            .unwrap()
            .version,
        5
    );
    let mut c = f.client();
    let all = Options {
        restore_filter: false,
        restore_mode: true,
        battery_performance: false,
        panel: Default::default(),
        resident: Default::default(),
        startup: true,
        wake: WakeMode::Full,
        last_mini: true,
        automatic: true,
    };
    assert_eq!(c.session.snapshot().options, all);
    f.put(CURRENT, br#"{"Version":99}"#);
    let r = c.send(Command::Preference(Preference::Automatic)).unwrap();
    assert_eq!(r.outcome, Outcome::ConfigurationSaveFailed);
    assert_eq!(c.session.snapshot().options, all);
    assert_eq!(f.get(CURRENT), br#"{"Version":99}"#);
}

#[test]
fn panel_preferences_round_trip_and_return_to_minimum_schema() {
    use Preference::*;
    let f = Fixture::new();
    let mut expected = Options::default();
    for key in [
        SampleInterval(500),
        SampleInterval(2000),
        SampleInterval(5000),
        SampleInterval(1000),
        Theme(ThemeChoice::Light),
        SampleInterval(500),
        SampleInterval(1000),
        Theme(ThemeChoice::Dark),
        AutoHide(false),
        Motion(0),
        Motion(2),
        Motion(3),
        Scope(1),
        LogLevel(1),
        LogLevel(2),
        LogLevel(3),
        Module(1),
        Module(2),
        Module(3),
        LogLevel(0),
        Module(0),
        Scope(0),
        Motion(1),
        AutoHide(true),
        Theme(ThemeChoice::FollowSystem),
    ] {
        let mut c = f.client();
        assert_eq!(c.session.snapshot().options, expected);
        assert_eq!(
            c.send(Command::Preference(key)).unwrap().outcome,
            Outcome::ConfigurationSaved
        );
        expected.apply(key);
        assert_eq!(c.session.snapshot().options, expected);
        drop(c);
        let bytes = f.get(CURRENT);
        let doc: Document = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(doc.settings.options, expected);
        let extended = expected.panel.sample_ms != 1000;
        assert_eq!(
            doc.version,
            if extended {
                9
            } else if expected.panel.empty() {
                1
            } else {
                8
            }
        );
        assert_eq!(
            std::str::from_utf8(&bytes).unwrap().contains("sample_ms"),
            extended
        );
        assert_eq!(f.client().session.snapshot().options, expected);
    }
    assert!(expected.empty());
    assert!(!String::from_utf8(f.get(CURRENT)).unwrap().contains("panel"));
}

#[test]
fn mini_position_survives_new_sessions_and_rejects_late_saves() {
    use Preference::*;
    let f = Fixture::new();
    let pos = MiniPosition {
        device: String::from(r"\\.\DISPLAY2").try_into().unwrap(),
        x: 5130,
        y: 270,
    };
    let save = |key| {
        let mut c = f.client();
        assert_eq!(
            c.send(Command::Preference(key)).unwrap().outcome,
            Outcome::ConfigurationSaved
        );
    };
    save(RememberMiniPosition(true));
    save(SaveMiniPosition(pos));
    save(RememberMiniPosition(false));
    let bytes = f.get(CURRENT);
    assert_eq!(
        serde_json::from_slice::<Document>(&bytes).unwrap().version,
        10
    );
    let mut c = f.client();
    assert!(!c.session.snapshot().options.panel.remember_mini_position);
    assert!(c
        .session
        .request(Command::Preference(SaveMiniPosition(MiniPosition {
            x: 123,
            ..pos
        })))
        .is_err());
    assert_eq!(bytes, f.get(CURRENT));
    drop(c);
    save(RememberMiniPosition(true));
    let p = f.client().session.snapshot().options.panel;
    assert!(p.remember_mini_position);
    assert_eq!(p.mini_position, Some(pos));
}

#[test]
fn older_schemas_default_panel_and_reject_explicit_v8_fields() {
    for version in 1..=7 {
        let f = Fixture::new();
        let mut settings = Settings::default();
        if version >= 5 {
            settings.options.startup = true;
        }
        if version == 6 {
            settings.custom.choice = Choice::Missing;
        }
        if version == 7 {
            settings.options.resident.live = true;
        }
        let mut raw = serde_json::to_value(Document { version, settings }).unwrap();
        if version < 5 {
            raw["Settings"]["Options"] =
                serde_json::json!({"startup":true,"full":false,"automatic":false});
        }
        let good = serde_json::to_vec(&raw).unwrap();
        f.put(CURRENT, &good);
        let (_, status, loaded) = f.open();
        assert_eq!(status, Load::Loaded);
        let settings = loaded.unwrap();
        assert!(settings.options.startup && settings.options.panel.empty());
        assert_eq!(f.get(CURRENT), good);
        for theme in [ThemeChoice::FollowSystem, ThemeChoice::Dark] {
            let bad = Fixture::new();
            raw["Settings"]["Options"]["panel"] = serde_json::to_value(PanelPrefs {
                theme,
                ..PanelPrefs::default()
            })
            .unwrap();
            let bytes = serde_json::to_vec(&raw).unwrap();
            bad.put(CURRENT, &bytes);
            assert_eq!(bad.open().1, Load::Quarantined);
            assert_eq!(bad.get("openme-config.corrupt-0"), bytes);
        }
        let mut upgraded = settings.clone();
        upgraded.options.panel.theme = ThemeChoice::Dark;
        assert_eq!(version_for(&upgraded), 8);
        upgraded.options.panel = Default::default();
        assert_eq!(version_for(&upgraded), version.max(5));
    }
}

#[test]
fn invalid_panel_values_rejected_before_commit_and_quarantined_on_disk() {
    let f = Fixture::new();
    let mut c = f.client();
    for key in [
        Preference::Motion(4),
        Preference::Scope(2),
        Preference::LogLevel(4),
        Preference::Module(usize::MAX),
    ] {
        let mut settings = Settings::default();
        settings.options.apply(key);
        assert!(!settings.valid());
        assert!(c.send(Command::Preference(key)).is_err());
        let bad = Fixture::new();
        bad.put(
            CURRENT,
            serde_json::to_vec(&Document {
                version: 8,
                settings,
            })
            .unwrap(),
        );
        assert_eq!(bad.open().1, Load::Quarantined);
    }
    assert!(!f.path(CURRENT).exists());
    assert_eq!(c.session.snapshot().options, Options::default());
}

#[test]
fn plugin_layout_round_trip_removal_and_old_schema_recovery() {
    use PluginEdit::*;
    use PluginId::*;
    let f = Fixture::new();
    let mut c = f.client();
    let mut order = TileOrder::default();
    for id in [Mint, Iris, Notes] {
        for op in [Enable(id, true), Grant(id, true)] {
            assert_eq!(
                c.send(Command::Plugin(op)).unwrap().outcome,
                Outcome::ConfigurationSaved
            )
        }
        order = order.add(id.tile()).unwrap();
        c.send(Command::Layout(order.clone())).unwrap();
    }
    let token = c
        .session
        .snapshot()
        .plugins
        .lease(Mint, KEY.generation.0, 1)
        .unwrap();
    c.send(Command::Plugin(ApplyTheme(token))).unwrap();
    let mut reordered = order.to_vec();
    reordered.swap(0, 5);
    order = TileOrder::try_from(reordered).unwrap();
    c.send(Command::Layout(order.clone())).unwrap();
    drop(c);
    assert_eq!(
        serde_json::from_slice::<Header>(&f.get(CURRENT))
            .unwrap()
            .version,
        4
    );
    let mut c = f.client();
    assert_eq!(c.session.snapshot().tiles, order);
    assert_eq!(c.session.snapshot().plugins.prefs.theme, Some(Mint));
    for id in [Mint, Iris, Notes] {
        for op in [Grant(id, false), Enable(id, false)] {
            c.send(Command::Plugin(op)).unwrap();
        }
        order = order.remove(id.tile()).unwrap();
        assert_eq!(c.session.snapshot().tiles, order);
        assert_eq!(c.session.snapshot().plugins.prefs.theme, None);
    }
    drop(c);
    assert_eq!(
        serde_json::from_slice::<Header>(&f.get(CURRENT))
            .unwrap()
            .version,
        1
    );
    assert_eq!(f.client().session.snapshot().tiles, order);
}
#[test]
fn failed_withdrawal_preserves_disk_but_revokes_runtime() {
    use PluginEdit::*;
    let id = PluginId::Mint;
    let f = Fixture::new();
    let mut c = f.client();
    for op in [Enable(id, true), Grant(id, true)] {
        c.send(Command::Plugin(op)).unwrap();
    }
    let token = c
        .session
        .snapshot()
        .plugins
        .lease(id, KEY.generation.0, 1)
        .unwrap();
    c.send(Command::Plugin(ApplyTheme(token))).unwrap();
    c.send(Command::Layout(
        TileOrder::default().add(id.tile()).unwrap(),
    ))
    .unwrap();
    let future = br#"{"Version":100}"#;
    f.put(CURRENT, future);
    let reply = c.send(Command::Plugin(Grant(id, false))).unwrap();
    assert_eq!(reply.outcome, Outcome::ConfigurationSaveFailed);
    assert_eq!(f.get(CURRENT), future);
    let s = c.session.snapshot();
    assert_eq!(s.tiles, TileOrder::default());
    assert!(!s.plugins.prefs.access(id).granted);
    assert_eq!(s.plugins.prefs.theme, None);
    assert!(c
        .session
        .request(Command::Plugin(ApplyTheme(token)))
        .is_err());
}

#[test]
fn wake_persistence_activation_priority_and_legacy_options() {
    use wire::Activation::*;
    for version in 1..=4 {
        for full in [true, false] {
            let f = Fixture::new();
            let mut old = serde_json::to_value(Document {
                version,
                settings: Settings::default(),
            })
            .unwrap();
            old["Settings"]["Options"] =
                serde_json::json!({"startup":true,"full":full,"automatic":false});
            let original = serde_json::to_vec(&old).unwrap();
            f.put(CURRENT, &original);
            let (_, status, s) = f.open();
            assert_eq!(status, Load::Loaded);
            let opts = s.unwrap().options;
            assert_eq!(
                opts.wake,
                if full { WakeMode::Full } else { WakeMode::Mini }
            );
            assert!(opts.startup);
            assert_eq!(original, f.get(CURRENT));
        }
    }
    let f = Fixture::new();
    for mode in WakeMode::ALL {
        for mini in [false, true] {
            let mut c = f.client();
            for key in [Preference::Wake(mode), Preference::PresentedMini(mini)] {
                assert_eq!(
                    c.send(Command::Preference(key)).unwrap().outcome,
                    Outcome::ConfigurationSaved
                );
            }
            drop(c);
            let options = f.client().session.snapshot().options;
            assert_eq!((options.wake, options.last_mini), (mode, mini));
            assert_eq!(Full.target(options), Some(Target::Full));
            assert_eq!(Mini.target(options), Some(Target::Mini));
            assert_eq!(Stop.target(options), None);
            let expected = match mode {
                WakeMode::RememberLast if mini => Target::Mini,
                WakeMode::Mini => Target::Mini,
                _ => Target::Full,
            };
            assert_eq!(Preferred.target(options), Some(expected));
        }
    }
}

#[test]
fn wake_fields_must_match_the_disk_version() {
    let legacy = serde_json::json!({"startup":false,"full":false,"automatic":false});
    let current = serde_json::to_value(Options::default()).unwrap();
    let mut mixed = current.clone();
    mixed["full"] = false.into();
    for (version, options) in [(4, current), (5, legacy), (5, mixed)] {
        let f = Fixture::new();
        let mut doc = serde_json::to_value(Document {
            version,
            settings: Settings::default(),
        })
        .unwrap();
        doc["Settings"]["Options"] = options;
        f.put(CURRENT, &serde_json::to_vec(&doc).unwrap());
        assert_eq!(f.open().1, Load::Quarantined);
    }
}

#[test]
fn sleeping_tuning_restricts_selection_and_preserves_saved_and_applied_gpu_on_disk() {
    let f = Fixture::new();
    let sleeping = || {
        let mut host = SimHost::sleeping_discrete(KEY).unwrap();
        assert_ne!(attach(&f.ns, &mut host).unwrap(), Load::Unavailable);
        let bytes = host.attached(Target::Full, WakeSequence(1)).unwrap();
        let mut c = Client::new(
            Session::attach(&bytes, KEY, SessionGeneration(0)).unwrap(),
            host,
        );
        load_book(&mut c);
        c
    };
    let mut c = sleeping();
    let manage = |c: &mut Client<SimHost>, edit| {
        let active = c.session.snapshot().book.active.clone();
        c.send(Command::Manage { active, edit })
    };
    let original = c.session.snapshot().clone();
    assert!(original.valid());
    let mut draft = Tuning::preset(2);
    draft.values[6] = 150;
    draft.values[7] = 500;
    draft.boost = false;
    draft.set_duty(1, 0, 21);
    for id in ["preset_balance", "preset_silent_beast", "preset_extreme"] {
        assert!(manage(&mut c, TuneEdit::Select(id.into())).is_err());
        let mut seed = original.clone();
        seed.book.active = id.into();
        assert!(seed.valid());
        assert!(Command::ApplyTuning(draft).apply(&seed).is_err());
        assert!(Command::Manage {
            active: id.into(),
            edit: TuneEdit::Save(draft)
        }
        .apply(&seed)
        .is_err());
    }
    assert!(c.send(Command::ApplyTuning(draft)).is_err());
    assert!(manage(&mut c, TuneEdit::Save(draft)).is_err());
    assert_eq!(&original, c.session.snapshot());
    manage(&mut c, TuneEdit::Select("preset_quiet".into())).unwrap();
    let quiet = c.session.snapshot().book.saved;
    let applied = original.prefs.tuning;
    assert_ne!(quiet.values[4], applied.values[4]);
    c.send(Command::ApplyTuning(draft)).unwrap();
    let check = |t: Tuning, base: Tuning| {
        assert_eq!(t.values[..4], draft.values[..4]);
        assert_eq!(t.values[4..8], base.values[4..8]);
        assert_eq!((t.turbo, t.boost), (base.turbo, base.boost));
        assert_eq!((t.fans, t.values[8]), (draft.fans, draft.values[8]));
    };
    check(c.session.snapshot().book.saved, quiet);
    check(c.session.snapshot().prefs.tuning, applied);
    drop(c);
    let mut c = sleeping();
    check(c.session.snapshot().book.saved, quiet);
    check(c.session.snapshot().prefs.tuning, applied);
    assert_eq!(c.session.snapshot().prefs.running_gpu, 0);
    manage(&mut c, TuneEdit::Create("仅处理器".into(), draft)).unwrap();
    let mut seed = Tuning::preset(2);
    seed.turbo = true;
    seed.boost = false;
    assert_eq!(seed.values[4..8], [115, 25, 0, 0]);
    assert_eq!(applied.values[4..8], [90, 15, 0, 0]);
    check(c.session.snapshot().book.saved, seed);
    check(c.session.snapshot().prefs.tuning, applied);
    let mut update = Tuning::preset(0);
    update.values[0] = 22;
    c.send(Command::ApplyTuning(update)).unwrap();
    drop(c);
    let mut c = sleeping();
    let s = c.session.snapshot();
    assert!(!s.book.current().builtin);
    for (actual, base) in [(s.book.saved, seed), (s.prefs.tuning, applied)] {
        let mut expected = update;
        expected.values[4..8].copy_from_slice(&base.values[4..8]);
        (expected.turbo, expected.boost) = (base.turbo, base.boost);
        assert_eq!(actual, expected);
    }
    manage(&mut c, TuneEdit::Delete).unwrap();
    assert_eq!(c.session.snapshot().book.active, "preset_silent_beast");
}

#[test]
fn custom_memory_tracks_ids_across_rename_delete_and_reopen() {
    let f = Fixture::new();
    let mut c = f.client();
    load_book(&mut c);
    assert!(c.send(Command::Mode(3)).is_err());
    assert!(!f.path(CURRENT).exists());
    let saved = Tuning::preset(0);
    let manage = |c: &mut Client<SimHost>, edit| {
        let active = c.session.snapshot().book.active.clone();
        assert_eq!(
            c.send(Command::Manage { active, edit }).unwrap().outcome,
            Outcome::ConfigurationSaved
        );
    };
    manage(&mut c, TuneEdit::Create("本机方案".into(), saved));
    let id = c.session.snapshot().book.active.clone();
    manage(&mut c, TuneEdit::Rename("重命名".into()));
    let doc: Document = serde_json::from_slice(&f.get(CURRENT)).unwrap();
    assert_eq!(doc.version, 6);
    assert_eq!(doc.settings.custom.choice, Choice::Selected(id.clone()));
    drop(c);
    let mut c = f.client();
    assert_eq!(c.session.snapshot().book.items.len(), 1);
    c.send(Command::Mode(3)).unwrap();
    assert_eq!(c.session.snapshot().prefs.tuning, saved);
    assert_eq!(
        c.session.snapshot().custom.applied.as_ref().unwrap().name,
        "重命名"
    );
    load_book(&mut c);
    c.send(Command::Mode(1)).unwrap();
    manage(&mut c, TuneEdit::Delete);
    drop(c);
    let mut reopened = f.client();
    assert_eq!(reopened.session.snapshot().custom.choice, Choice::Missing);
    assert!(reopened.send(Command::Mode(3)).is_err());
    assert_eq!(reopened.session.snapshot().mode, 1);
}

#[test]
fn old_mode_three_is_safe_in_memory_only_and_versions_cannot_smuggle_custom() {
    for version in [1, 5] {
        let f = Fixture::new();
        let mut settings = Settings {
            mode: 3,
            ..Default::default()
        };
        if version == 5 {
            settings.options.startup = true;
        }
        let raw = serde_json::to_vec(&Document { version, settings }).unwrap();
        f.put(CURRENT, &raw);
        let c = f.client();
        assert_eq!(c.session.snapshot().custom.choice, Choice::Never);
        assert_eq!(c.session.snapshot().mode, 1);
        assert_eq!(f.get(CURRENT), raw);
        drop(c);
        let mut malformed = serde_json::from_slice::<serde_json::Value>(&raw).unwrap();
        malformed["Settings"]["Custom"] = serde_json::to_value(Custom::default()).unwrap();
        f.put(CURRENT, serde_json::to_vec(&malformed).unwrap());
        assert_eq!(f.open().1, Load::Quarantined);
    }
    for malformed in [false, true] {
        let f = Fixture::new();
        let mut raw = serde_json::to_value(Document {
            version: 6,
            settings: Default::default(),
        })
        .unwrap();
        if malformed {
            raw["Settings"]["Custom"] =
                serde_json::json!({"choice":{"Selected":"user_999"},"applied":null});
        }
        f.put(CURRENT, serde_json::to_vec(&raw).unwrap());
        assert_eq!(f.open().1, Load::Quarantined);
    }
}

#[test]
fn confirmed_gpu_shutdown_survives_failed_balance_save() {
    let f = Fixture::new();
    let mut c = f.client();
    let t = c.session.snapshot().book.saved;
    c.send(Command::ApplyTuning(t)).unwrap();
    assert_eq!(
        c.session.snapshot().custom.choice,
        Choice::Selected("preset_balance".into())
    );
    drop(c);
    let before = f.get(CURRENT);
    let (mut store, status, settings) = f.open();
    assert_eq!(status, Load::Loaded);
    store.disk.fault = Some(Fault::BeforeRename);
    let mut h = SimHost::hot_switch(KEY, false).unwrap();
    h.install_store(Box::new(store), settings).unwrap();
    let bytes = h.attached(Target::Mini, WakeSequence(1)).unwrap();
    let mut c = Client::new(
        Session::attach(&bytes, KEY, SessionGeneration(0)).unwrap(),
        h,
    );
    assert_eq!(c.session.snapshot().mode, 3);
    let cmd = c.session.snapshot().select_gpu(0);
    let r = c.send(cmd).unwrap();
    let facts = r.result_facts.unwrap();
    assert_eq!(
        (r.outcome, facts.gpu_readback, facts.persistence.state),
        (Outcome::ReadbackConfirmed, Some(2), 4)
    );
    assert!(facts.warning.is_some());
    let s = c.session.snapshot();
    assert_eq!(
        (s.prefs.running_gpu, s.mode, s.switching.status),
        (0, 1, GpuStatus::Balanced)
    );
    assert_eq!(f.get(CURRENT), before);
}

fn change(c: &mut Client<SimHost>, edit: TuneEdit) {
    let active = c.session.snapshot().book.active.clone();
    assert_eq!(
        c.send(Command::Manage { active, edit }).unwrap().outcome,
        Outcome::ConfigurationSaved
    );
}
#[test]
fn empty_library_keeps_running_values_but_revokes_reentry() {
    let f = Fixture::new();
    let mut c = f.client();
    load_book(&mut c);
    let id = c.session.snapshot().book.active.clone();
    change(&mut c, TuneEdit::Select(id));
    c.send(Command::Mode(3)).unwrap();
    let applied = c.session.snapshot().prefs.tuning;
    for _ in 0..4 {
        change(&mut c, TuneEdit::Delete);
    }
    let s = c.session.snapshot();
    assert!(s.valid() && s.book.items.is_empty() && s.book.active.is_empty());
    assert_eq!(s.mode, 3);
    assert_eq!(s.custom.choice, Choice::Missing);
    let doc: Document = serde_json::from_slice(&f.get(CURRENT)).unwrap();
    assert_eq!(doc.version, 7);
    assert!(doc.settings.presets.is_empty());
    drop(c);
    let mut c = f.client();
    load_book(&mut c);
    assert_eq!(c.session.snapshot().prefs.tuning, applied);
    assert!(c.session.snapshot().book.items.is_empty());
    c.send(Command::Mode(1)).unwrap();
    assert!(c.send(Command::Mode(3)).is_err());
    change(&mut c, TuneEdit::RestoreDefaults);
    assert!(c.session.snapshot().book.has_defaults());
    assert_eq!(c.session.snapshot().custom.choice, Choice::Missing);
}
#[test]
fn restore_missing_preserves_modified_rows_and_handles_name_collisions() {
    let f = Fixture::new();
    let mut c = f.client();
    load_book(&mut c);
    let name = c.session.snapshot().book.current().name.clone();
    change(&mut c, TuneEdit::Delete);
    let second = c.session.snapshot().book.active.clone();
    change(&mut c, TuneEdit::Rename("我的内置".into()));
    change(&mut c, TuneEdit::Save(Tuning::preset(0)));
    change(&mut c, TuneEdit::Create(name.clone(), Tuning::preset(1)));
    let id = c.session.snapshot().book.active.clone();
    change(&mut c, TuneEdit::RestoreDefaults);
    let s = c.session.snapshot();
    assert_eq!(s.book.items.len(), 5);
    assert_eq!(s.book.active, id);
    assert_eq!(s.book.current().name, name);
    assert!(s.book.items.iter().any(|p| p.name == format!("{name} 2")));
    drop(c);
    let mut c = f.client();
    load_book(&mut c);
    change(&mut c, TuneEdit::Select(second));
    assert_eq!(c.session.snapshot().book.current().name, "我的内置");
    assert_eq!(c.session.snapshot().book.saved, Tuning::preset(0));
}
#[test]
fn tray_settings_v7_round_trip_and_test_osd_is_read_only() {
    let f = Fixture::new();
    let mut c = f.client();
    let mut p = c.session.snapshot().options.resident;
    assert!(!p.live);
    p.live = true;
    p.style = 2;
    p.size = 3;
    p.position = 0;
    p.enabled[1] = false;
    p.order.swap(0, 4);
    c.send(Command::Preference(Preference::Resident(p)))
        .unwrap();
    let bytes = f.get(CURRENT);
    let mut doc: Document = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(doc.version, 7);
    doc.version = 6;
    assert!(!compatible(&doc, &bytes));
    drop(c);
    let mut c = f.client();
    let s = c.session.snapshot().clone();
    assert_eq!(s.options.resident, p);
    assert!(c.send(Command::TestOsd).unwrap().outcome.accepted());
    assert_eq!(c.session.snapshot(), &s);
    assert_eq!(f.get(CURRENT), bytes);
    c.send(Command::Toggle(5)).unwrap();
    assert!(c.send(Command::TestOsd).is_err());
    p.order[1] = p.order[0];
    assert!(!p.valid());
}

#[test]
fn empty_to_new_then_restore_keeps_user_selection_and_disk() {
    let f = Fixture::new();
    let mut c = f.client();
    load_book(&mut c);
    for _ in 0..4 {
        change(&mut c, TuneEdit::Delete)
    }
    assert_eq!(c.session.snapshot().custom.choice, Choice::Never);
    let active = String::new();
    assert!(c
        .send(Command::Manage {
            active,
            edit: TuneEdit::Delete
        })
        .is_err());
    assert!(c.send(Command::ApplyTuning(Tuning::default())).is_err());
    change(&mut c, TuneEdit::Create("新方案".into(), Tuning::default()));
    let user = c.session.snapshot().book.active.clone();
    assert_eq!(c.session.snapshot().book.items.len(), 1);
    change(&mut c, TuneEdit::RestoreDefaults);
    assert_eq!(c.session.snapshot().book.active, user);
    let bytes = f.get(CURRENT);
    assert!(c
        .send(Command::Manage {
            active: user.clone(),
            edit: TuneEdit::RestoreDefaults
        })
        .is_err());
    assert_eq!(bytes, f.get(CURRENT));
    drop(c);
    let mut c = f.client();
    load_book(&mut c);
    assert_eq!(c.session.snapshot().book.active, user);
}
#[test]
fn v7_rejects_invalid_tray_order_or_unknown_size() {
    for broken_order in [true, false] {
        let f = Fixture::new();
        let mut settings = Settings::default();
        let p = &mut settings.options.resident;
        if broken_order {
            p.order[1] = p.order[0];
        } else {
            p.size = 4;
        }
        let bytes = serde_json::to_vec(&Document {
            version: 7,
            settings,
        })
        .unwrap();
        f.put(CURRENT, &bytes);
        assert_eq!(f.open().1, Load::Quarantined);
        assert_eq!(f.get("openme-config.corrupt-0"), bytes);
    }
}

#[test]
fn apply_persists_catalogue_and_mode_once_and_keeps_unsubmitted_edits_out() {
    let f = Fixture::new();
    let mut c = f.client();
    load_book(&mut c);
    let id = c.session.snapshot().book.active.clone();
    let mut draft = c.session.snapshot().book.saved;
    draft.set_power(0, 31);
    assert!(c
        .send(Command::ApplyTuning(draft))
        .unwrap()
        .outcome
        .accepted());
    let s = c.session.snapshot();
    assert_eq!(s.mode, 3);
    assert_eq!(s.book.saved, draft);
    assert_eq!(s.prefs.tuning, draft);
    let doc: Document = serde_json::from_slice(&f.get(CURRENT)).unwrap();
    let i = doc
        .settings
        .book
        .items
        .iter()
        .position(|p| p.id == id)
        .unwrap();
    assert_eq!(doc.settings.presets[i], draft);
    assert_eq!(doc.settings.applied, draft);
    change(&mut c, TuneEdit::Select("preset_quiet".into()));
    change(&mut c, TuneEdit::Select(id));
    assert_eq!(c.session.snapshot().book.saved, draft);
    let mut unsent = draft;
    unsent.set_power(0, 27);
    c.send(Command::Mode(0)).unwrap();
    c.send(Command::Mode(3)).unwrap();
    assert_ne!(c.session.snapshot().prefs.tuning, unsent);
    drop(c);
    let mut c = f.client();
    load_book(&mut c);
    assert_eq!(c.session.snapshot().book.saved, draft);
    assert_eq!(c.session.snapshot().prefs.tuning, draft);
}
#[test]
fn failed_apply_cannot_change_memory_or_saved_catalogue() {
    let f = Fixture::new();
    let mut c = f.client();
    load_book(&mut c);
    let old = c.session.snapshot().clone();
    let replacement = br#"{"Version":11}"#;
    f.put(CURRENT, replacement);
    assert_eq!(
        c.send(Command::ApplyTuning(Tuning::preset(0)))
            .unwrap()
            .outcome,
        Outcome::ConfigurationSaveFailed
    );
    assert_eq!(c.session.snapshot(), &old);
    assert_eq!(c.transport_mut().current(), &old);
    assert_eq!(f.get(CURRENT), replacement);
}

mod h4_corpus;

#[test]
fn h4_store_corpus() {
    use h4_corpus::Expected::*;
    h4_corpus::check(
        false,
        |bytes| {
            openme_ipc::profile_digest(bytes)
                .unwrap()
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect()
        },
        |label, raw, expected| {
            let f = Fixture::new();
            f.put(CURRENT, raw);
            let (mut store, status, value) = f.open();
            match expected {
                Loaded { mode, minimum } => {
                    assert_eq!(status, Load::Loaded, "{label}");
                    let mut c = value.unwrap();
                    assert_eq!(c.mode, mode, "{label}");
                    assert_eq!(f.get(CURRENT), raw, "{label}");
                    if mode == 3 && c.custom.applied.is_none() {
                        drop(store);
                        assert_eq!(f.client().session.snapshot().mode, 1, "{label}");
                        assert_eq!(f.get(CURRENT), raw);
                        store = f.open().0;
                        c.mode = 1;
                    }
                    store.save(&c).unwrap();
                    let after: Document = serde_json::from_slice(&f.get(CURRENT)).unwrap();
                    assert_eq!(after.version, minimum, "{label}");
                    drop(store);
                    assert_eq!(f.open().2, Some(c), "{label}");
                }
                Future(n) => {
                    assert_eq!(status, Load::FutureReadOnly(n), "{label}");
                    assert!(value.is_none() && store.save(&Settings::default()).is_err());
                    assert_eq!(f.get(CURRENT), raw);
                }
                Quarantine | Oversize => {
                    assert_eq!(status, Load::Quarantined, "{label}");
                    assert!(value.is_none() && !f.path(CURRENT).exists());
                    assert_eq!(f.get("openme-config.corrupt-0"), raw);
                    store.save(&Settings::default()).unwrap();
                    assert_eq!(f.get("openme-config.corrupt-0"), raw);
                }
            }
        },
    );
}
