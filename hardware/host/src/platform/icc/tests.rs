use super::*;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
};
struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let parent = Path::new(r"D:\OpenMe\build-out")
            .join(format!("icc-test-{:016x}", openme_ipc::random().unwrap()));
        fs::create_dir(&parent).unwrap();
        let root = parent.join("candidate-data");
        fs::create_dir(&root).unwrap();
        Self { root }
    }
    fn side(&self) -> PathBuf {
        self.root.with_file_name("icc-assets")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let dir = self.root.parent().unwrap();
        assert_eq!(dir.parent(), Some(Path::new(r"D:\OpenMe\build-out")));
        assert!(dir
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("icc-test-"));
        fs::remove_dir_all(dir).unwrap()
    }
}
struct Fake {
    live: RefCell<Live>,
    files: RefCell<BTreeMap<String, [u8; 32]>>,
    log: RefCell<Vec<&'static str>>,
    fault: Cell<Option<IccReason>>,
    shared: Cell<bool>,
    delay_mode: Cell<bool>,
}
impl Fake {
    fn new() -> Self {
        Self {
            live: RefCell::new(Live {
                panel: Panel {
                    adapter_luid_hi: 0,
                    adapter_luid_lo: 12,
                    source_id: 1,
                    target_id: 3,
                    monitor_hash: [7; 32],
                },
                topology: [8; 32],
                scope: ProfileScope::CurrentUser,
                acm: AcmStatus {
                    supported: true,
                    setter: true,
                    mode: ColorMode::Sdr,
                    ..Default::default()
                },
                default: Some("oem.icm".into()),
                list: vec!["oem.icm".into()],
            }),
            files: RefCell::new([("other.icc".into(), [42; 32])].into()),
            log: RefCell::new(vec![]),
            fault: Cell::new(None),
            shared: Cell::new(false),
            delay_mode: Cell::new(false),
        }
    }
}
impl System for Fake {
    fn live(&self, _: ReadStage) -> Res<Live> {
        if let Some(reason @ (IccReason::Panel | IccReason::Scope | IccReason::Unsupported)) =
            self.fault.get()
        {
            return Err(reason);
        }
        Ok(self.live.borrow().clone())
    }
    fn installed(&self, n: &str) -> Res<Option<[u8; 32]>> {
        Ok(self.files.borrow().get(n).copied())
    }
    fn install(&self, path: &Path) -> Res<()> {
        self.log.borrow_mut().push("install");
        if self.fault.get() == Some(IccReason::Install) {
            return Err(IccReason::Install);
        }
        let name = path.file_name().unwrap().to_str().unwrap();
        let data = fs::read(path).unwrap();
        assert!(owned(name, &data));
        self.files.borrow_mut().insert(name.into(), digest(&data));
        Ok(())
    }
    fn associate(&self, n: &str, op: Association) -> Res<()> {
        let mut l = self.live.borrow_mut();
        if op != Association::Remove {
            if op == Association::AddDefault {
                assert!(l.list.is_empty());
                l.default = Some(n.into());
            }
            self.log.borrow_mut().push("add");
            l.list.push(n.into());
            l.list.sort()
        } else {
            self.log.borrow_mut().push("remove");
            if n == "oem.icm" {
                assert_ne!(l.default.as_deref(), Some(n));
            }
            l.list.retain(|x| x != n);
            if l.default.as_deref() == Some(n) {
                assert!(l.list.is_empty());
                l.default = None;
            }
        }
        Ok(())
    }
    fn select(&self, n: &str) -> Res<()> {
        self.log.borrow_mut().push("set");
        if self.fault.get() == Some(IccReason::Readback) {
            return Err(IccReason::Readback);
        }
        self.live.borrow_mut().default = Some(n.into());
        Ok(())
    }
    fn set_acm(&self, enabled: bool) -> Res<Live> {
        self.log.borrow_mut().push("acm");
        let mut live = self.live.borrow_mut();
        if self.fault.get() != Some(IccReason::Readback) {
            live.acm.enabled = enabled;
        }
        if !self.delay_mode.get() {
            live.acm.mode = if enabled {
                ColorMode::Wcg
            } else {
                ColorMode::Sdr
            };
        }
        Ok(live.clone())
    }
    fn unreferenced(&self, n: &str) -> bool {
        !self.shared.get() && !self.live.borrow().list.contains(&n.to_string())
    }
    fn uninstall(&self, n: &str) -> Res<()> {
        assert!(n.starts_with("OpenMe_"));
        self.log.borrow_mut().push("uninstall");
        self.files.borrow_mut().remove(n);
        Ok(())
    }
}
fn import() -> Command {
    let mut bytes = vec![0; 152];
    bytes[3] = 152;
    bytes[8] = 4;
    bytes[12..24].copy_from_slice(b"mntrRGB XYZ ");
    bytes[36..40].copy_from_slice(b"acsp");
    bytes[131] = 1;
    bytes[139] = 144;
    bytes[143] = 8;
    Command::ImportIcc {
        display_name: "Imported".into(),
        sha256: digest(&bytes),
        bytes,
    }
}
fn read(c: &mut Controller, s: &Fake) -> IccCatalog {
    c.run(&Command::ReadIcc, s).unwrap().1.unwrap()
}
#[test]
fn only_associated_profiles_are_numbered_and_both_defaults_fit() {
    let f = Fixture::new();
    let sys = Fake::new();
    let mut c = Controller::new(f.root.clone());
    assert_eq!(read(&mut c, &sys).entries.len(), 1); // other.icc is installed but unrelated
    let mut profiles: Vec<_> = (0..40).map(|i| format!("OpenMe_{i:02}.icc")).collect();
    profiles.push("oem.icm".into());
    sys.live.borrow_mut().list = profiles;
    let before = read(&mut c, &sys);
    assert_eq!(before.entries.len(), 32);
    assert_eq!(before.entries[1].label, IccLabel::System(1));
    assert_eq!(before.entries[31].label, IccLabel::System(31));
    let applied = c.run(&import(), &sys).unwrap().0;
    let after = read(&mut c, &sys);
    assert_eq!(after.entries.len(), 32);
    assert_eq!(after.default_id, before.default_id);
    assert_eq!(after.active_id, applied.active_id);
    assert_eq!(after.entries[1].label, IccLabel::Imported(1));
    assert_eq!(after.entries[2].label, IccLabel::System(1));
    sys.shared.set(true);
    c.run(&Command::RestoreIcc, &sys).unwrap();
    assert_eq!(read(&mut c, &sys).entries, before.entries);
}
#[test]
fn first_default_survives_multiple_switches_and_reopen() {
    let f = Fixture::new();
    let sys = Fake::new();
    let mut c = Controller::new(f.root.clone());
    sys.live.borrow_mut().list.push("other.icc".into());
    let original = read(&mut c, &sys);
    assert_eq!(original.entries.len(), 2);
    c.run(&import(), &sys).unwrap();
    let first = files::Disk::load(&f.root).unwrap().1.unwrap();
    let other = read(&mut c, &sys)
        .entries
        .into_iter()
        .find(|e| e.kind == IccKind::System)
        .unwrap();
    c.run(&Command::SelectIcc(other.id), &sys).unwrap();
    let next = files::Disk::load(&f.root).unwrap().1.unwrap();
    assert_eq!(first.original_default, next.original_default);
    assert_eq!(first.original_list, next.original_list);
    assert_eq!(first.captured_at_epoch, next.captured_at_epoch);
    let mut c = Controller::new(f.root.clone());
    read(&mut c, &sys);
    let result = c.run(&Command::RestoreIcc, &sys).unwrap();
    assert_eq!(result.0.active_id, original.default_id);
    assert_eq!(
        sys.live(ReadStage::Read).unwrap().list,
        ["oem.icm", "other.icc"]
    );
    assert_eq!(
        *sys.log.borrow(),
        ["install", "add", "set", "set", "set", "remove", "uninstall"]
    );
    assert_eq!(sys.files.borrow().len(), 1);
    for name in ["data", "maintenance", "plugins"] {
        fs::create_dir(f.root.join(name)).unwrap()
    }
    hardware_adapter::storage::Store::open(&f.root)
        .unwrap()
        .initialize_clean()
        .unwrap();
}
#[test]
fn empty_association_can_be_captured_selected_and_restored() {
    let f = Fixture::new();
    let sys = Fake::new();
    sys.live.borrow_mut().default = None;
    sys.live.borrow_mut().list.clear();
    let mut c = Controller::new(f.root.clone());
    let catalog = read(&mut c, &sys);
    assert_eq!(catalog.active_id, None);
    assert_eq!(catalog.default_id, None);
    c.run(&import(), &sys).unwrap();
    assert_eq!(*sys.log.borrow(), ["install", "add"]);
    assert!(catalog.entries.is_empty());
    read(&mut c, &sys);
    let mut second = import();
    if let Command::ImportIcc { bytes, sha256, .. } = &mut second {
        bytes[151] = 1;
        *sha256 = digest(bytes);
    }
    let other = c.run(&second, &sys).unwrap().0.active_id.unwrap();
    let mut c = Controller::new(f.root.clone());
    let after = read(&mut c, &sys);
    assert_eq!(after.active_id, Some(other));
    assert_eq!(after.default_id, None);
    let snap = files::Disk::load(&f.root).unwrap().1.unwrap();
    assert_eq!(snap.original_default, None);
    assert!(snap.original_list.is_empty());
    sys.live.borrow_mut().list.push("external.icm".into());
    assert!(c.run(&Command::RestoreIcc, &sys).is_err());
    sys.live.borrow_mut().list.pop();
    sys.log.borrow_mut().clear();
    read(&mut c, &sys);
    let restored = c.run(&Command::RestoreIcc, &sys).unwrap().0;
    assert_eq!(restored.active_id, None);
    assert_eq!(restored.default_id, None);
    assert_eq!(sys.live(ReadStage::Read).unwrap().default, None);
    assert!(sys.live(ReadStage::Read).unwrap().list.is_empty());
    assert_eq!(
        *sys.log.borrow(),
        ["remove", "remove", "uninstall", "uninstall"]
    );
    sys.live.borrow_mut().list.push("oem.icm".into());
    assert_eq!(
        c.run(&Command::ReadIcc, &sys).unwrap_err(),
        IccReason::Readback
    );
}

#[test]
fn acm_toggle_keeps_scope_and_panel_snapshot_bound() {
    let f = Fixture::new();
    let sys = Fake::new();
    let mut c = Controller::new(f.root.clone());
    let before = c.run(&Command::ReadIcc, &sys).unwrap().0;
    assert_eq!(before.scope, IccScope::User);
    assert_eq!(before.acm.mode, ColorMode::Sdr);
    let after = c.run(&Command::SetAcm(true), &sys).unwrap().0;
    assert_eq!(after.scope, IccScope::User);
    assert!(after.acm.enabled);
    assert_eq!(after.acm.mode, ColorMode::Wcg);
    assert!(files::Disk::load(&f.root).unwrap().1.is_none());
    let system_scope = Fake::new();
    system_scope.live.borrow_mut().scope = ProfileScope::SystemWide;
    let mut c = Controller::new(f.root.clone());
    let status = c.run(&Command::ReadIcc, &system_scope).unwrap().0;
    assert_eq!(status.scope, IccScope::System);
}
#[test]
fn legacy_user_json_upgrades_only_on_icc_write() {
    let f = Fixture::new();
    let sys = Fake::new();
    let mut c = Controller::new(f.root.clone());
    let mut legacy = State::capture(&sys.live(ReadStage::Read).unwrap());
    legacy.schema = 1;
    legacy.topology_epoch = key(&serde_json::to_vec(&legacy.panel).unwrap());
    let write = |state: &State| files::Disk::load(&f.root).unwrap().0.save(state).unwrap();
    write(&legacy);
    let path = f.root.join("icc/icc-state.json");
    let bytes = fs::read(&path).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["scope"], "current_user");
    assert_eq!(json["schema"], 1);
    read(&mut c, &sys);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    c.run(&import(), &sys).unwrap();
    let upgraded = files::Disk::load(&f.root).unwrap().1.unwrap();
    assert_eq!(upgraded.schema, 2);
    assert_eq!(upgraded.original_default, legacy.original_default);
    assert_eq!(upgraded.captured_at_epoch, legacy.captured_at_epoch);
    read(&mut c, &sys);
    c.run(&Command::RestoreIcc, &sys).unwrap();
    sys.live.borrow_mut().scope = ProfileScope::SystemWide;
    legacy.scope = ProfileScope::SystemWide;
    for schema in [1, 3] {
        legacy.schema = schema;
        write(&legacy);
        assert_eq!(
            c.run(&Command::ReadIcc, &sys).unwrap_err(),
            IccReason::Conflict
        );
    }
}
#[test]
fn scope_and_topology_drift_block_every_write_without_overwriting_snapshot() {
    for scope in [ProfileScope::CurrentUser, ProfileScope::SystemWide] {
        let f = Fixture::new();
        let sys = Fake::new();
        let mut c = Controller::new(f.root.clone());
        sys.live.borrow_mut().scope = scope;
        let initial = read(&mut c, &sys);
        let other = initial.default_id.unwrap();
        c.run(&import(), &sys).unwrap();
        let path = f.root.join("icc/icc-state.json");
        let saved = fs::read(&path).unwrap();
        assert_eq!(files::Disk::load(&f.root).unwrap().1.unwrap().scope, scope);
        sys.log.borrow_mut().clear();
        for cmd in [
            Command::SelectIcc(other),
            import(),
            Command::RestoreIcc,
            Command::SetAcm(true),
        ] {
            read(&mut c, &sys);
            sys.live.borrow_mut().scope = if scope == ProfileScope::CurrentUser {
                ProfileScope::SystemWide
            } else {
                ProfileScope::CurrentUser
            };
            assert_eq!(c.run(&cmd, &sys).unwrap_err(), IccReason::Conflict);
            assert_eq!(
                c.run(&Command::ReadIcc, &sys).unwrap_err(),
                IccReason::Conflict
            );
            sys.live.borrow_mut().scope = scope;
            read(&mut c, &sys);
            sys.live.borrow_mut().topology[0] += 1;
            assert_eq!(c.run(&cmd, &sys).unwrap_err(), IccReason::Conflict);
            assert!(sys.log.borrow().is_empty());
            assert_eq!(fs::read(&path).unwrap(), saved);
        }
        read(&mut c, &sys);
        c.run(&Command::RestoreIcc, &sys).unwrap();
        assert_eq!(sys.live(ReadStage::Read).unwrap().list, ["oem.icm"]);
    }
}
#[test]
fn acm_intent_must_match_even_when_mode_is_pending() {
    for mismatch in [false, true] {
        let f = Fixture::new();
        let sys = Fake::new();
        let mut c = Controller::new(f.root.clone());
        sys.delay_mode.set(true);
        if mismatch {
            sys.fault.set(Some(IccReason::Readback));
        }
        read(&mut c, &sys);
        let result = c.run(&Command::SetAcm(true), &sys);
        if mismatch {
            assert_eq!(result.unwrap_err(), IccReason::Conflict);
        } else {
            assert!(result.unwrap().0.acm.pending());
        }
        assert_eq!(*sys.log.borrow(), ["acm"]);
        assert!(files::Disk::load(&f.root).unwrap().1.is_none());
    }
}
#[test]
fn no_uninstall_without_exclusive_ownership() {
    let f = Fixture::new();
    let sys = Fake::new();
    let mut c = Controller::new(f.root.clone());
    read(&mut c, &sys);
    c.run(&import(), &sys).unwrap();
    sys.shared.set(true);
    read(&mut c, &sys);
    c.run(&Command::RestoreIcc, &sys).unwrap();
    assert!(!sys.log.borrow().contains(&"uninstall"));
}
#[test]
fn stale_directory_external_changes_and_unsafe_topology_block_writes() {
    let f = Fixture::new();
    let sys = Fake::new();
    let mut c = Controller::new(f.root.clone());
    for reason in [IccReason::Panel, IccReason::Unsupported, IccReason::Scope] {
        sys.fault.set(Some(reason));
        assert_eq!(c.run(&Command::ReadIcc, &sys).unwrap_err(), reason);
    }
    sys.fault.set(None);
    read(&mut c, &sys);
    c.invalidate();
    assert!(c.run(&import(), &sys).is_err());
    read(&mut c, &sys);
    sys.live.borrow_mut().panel.target_id += 1;
    assert!(c.run(&import(), &sys).is_err());
    assert!(sys.log.borrow().is_empty());
    read(&mut c, &sys);
    c.run(&import(), &sys).unwrap();
    read(&mut c, &sys);
    sys.live.borrow_mut().default = Some("oem.icm".into());
    assert!(c.run(&Command::RestoreIcc, &sys).is_err());
    assert!(c.run(&Command::ReadIcc, &sys).is_err());
    assert_eq!(sys.log.borrow().len(), 3);
}
#[test]
fn damaged_hash_bad_tag_and_conflicting_file_never_associate() {
    let f = Fixture::new();
    let sys = Fake::new();
    let mut c = Controller::new(f.root.clone());
    for i in 0..4 {
        let mut op = import();
        if let Command::ImportIcc {
            sha256,
            bytes,
            display_name,
        } = &mut op
        {
            match i {
                0 => sha256[0] ^= 1,
                1 => {
                    bytes[139] = 251;
                    *sha256 = digest(bytes)
                }
                2 => *display_name = "C:/bad".into(),
                _ => {
                    sys.files.borrow_mut().insert(filename(*sha256), [99; 32]);
                }
            }
        }
        read(&mut c, &sys);
        assert!(c.run(&op, &sys).is_err());
    }
    assert!(sys.log.borrow().is_empty());
}
#[test]
fn installation_denial_and_set_failure_leave_no_half_association() {
    for reason in [IccReason::Install, IccReason::Readback] {
        let f = Fixture::new();
        let sys = Fake::new();
        let mut c = Controller::new(f.root.clone());
        read(&mut c, &sys);
        sys.fault.set(Some(reason));
        assert_eq!(c.run(&import(), &sys).unwrap_err(), reason);
        if reason == IccReason::Install {
            assert_eq!(*sys.log.borrow(), ["install"])
        } else {
            assert_eq!(*sys.log.borrow(), ["install", "add", "set", "remove"])
        }
        assert_eq!(sys.live(ReadStage::Read).unwrap().list, ["oem.icm"]);
        assert_eq!(
            sys.live(ReadStage::Read).unwrap().default,
            Some("oem.icm".into())
        );
    }
}
#[test]
#[ignore = "explicit personal asset directory"]
fn local_assets() {
    let id = std::env::var("OPENME_INSPECT_BUILD").unwrap();
    assert!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    let root = Path::new(r"D:\OpenMe\build-out")
        .join(id)
        .join("candidate-data");
    for i in 0..3 {
        let b = files::preset(&root, i).unwrap();
        assert_eq!(b.len(), files::PRESETS[i].1);
    }
    assert!(!root.exists());
}
#[test]
#[ignore = "requires real NTFS symlinks"]
fn icc_ntfs() {
    use std::os::windows::fs::{symlink_dir, symlink_file, MetadataExt};
    let f = Fixture::new();
    let _ = files::Disk::load(&f.root).unwrap();
    let anchor = f.root.join("anchor");
    fs::write(&anchor, b"unchanged").unwrap();
    let side = f.side();
    fs::create_dir(&side).unwrap();
    for slot in [
        "icc-state.json",
        "icc-state.pending",
        "icc-assets.json",
        "sRGB.icm",
        "AdobeRGB.icm",
        "DCIP3.icm",
    ] {
        let state = slot.starts_with("icc-state");
        let path = if state {
            f.root.join("icc").join(slot)
        } else {
            side.join(slot)
        };
        let blocked = || {
            if state {
                files::Disk::load(&f.root).is_err()
            } else {
                local_files::pin_read(&path).is_err()
            }
        };
        for target in [&anchor, &f.root.join("absent")] {
            symlink_file(target, &path).unwrap();
            assert_eq!(
                fs::symlink_metadata(&path).unwrap().file_attributes() & 0x420,
                0x420
            );
            assert!(blocked());
            eprintln!(
                "ICC {slot} dangling={} flags=0x420 rejected",
                !target.exists()
            );
            fs::remove_file(&path).unwrap();
        }
        fs::hard_link(&anchor, &path).unwrap();
        assert!(blocked());
        fs::remove_file(&path).unwrap();
    }
    fs::remove_dir(&side).unwrap();
    for target in [&f.root, &f.root.join("missing")] {
        symlink_dir(target, &side).unwrap();
        assert!(files::inventory(&f.root).is_err());
        assert!(local_files::pin(&side).is_err());
        fs::remove_dir(&side).unwrap();
    }
    assert_eq!(fs::read(anchor).unwrap(), b"unchanged");
}
