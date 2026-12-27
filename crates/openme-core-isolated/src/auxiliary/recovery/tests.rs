use super::*;
use crate::{
    auxiliary::{hash, payload},
    compatible, version_for, Document, Settings,
};
use openme_protocol::ThemeChoice;
use serde_json::json;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const OLD: &str = "11111111111111111111111111111111";
const NEW: &str = "22222222222222222222222222222222";
const READY: Conditions = Conditions {
    same_volume: true,
    free_bytes: 1 << 20,
    exclusive_access: true,
};
const SLOTS: [&str; 3] = ["live", "backup", "next"];

fn leaf(name: &str, bytes: &[u8]) -> Leaf {
    Leaf {
        relative: name.into(),
        bytes: bytes.len() as u64,
        sha256: hash(bytes).unwrap(),
    }
}

// Text markers only. The synthetic executable names are required by inspect_at.
fn sample(new: bool) -> [Vec<u8>; 5] {
    let id = if new { NEW } else { OLD };
    let ui = format!("ui-{id}").into_bytes();
    let core = format!("core-{id}").into_bytes();
    let pair = format!(
        "{}  openme-ui.exe\r\n{}  openme-core-isolated.exe\r\n",
        hash(&ui).unwrap(),
        hash(&core).unwrap()
    )
    .into_bytes();
    let mut settings = Settings::default();
    settings.options.resident.live = true;
    if new {
        settings.options.panel.theme = ThemeChoice::Dark;
    }
    let config = serde_json::to_vec(&Document {
        version: version_for(&settings),
        settings,
    })
    .unwrap();
    let items: Vec<_> = ["rust-ui", "isolated-core", "pair"]
        .into_iter()
        .zip([&ui, &core, &pair])
        .enumerate()
        .map(|(i, (role, b))| {
            json!({"role":role,"path":FILES[i].strip_prefix("pair/").unwrap(),
                "sha256":hash(b).unwrap(),"bytes":b.len()})
        })
        .collect();
    let manifest =
        json!({"schema":1,"build":id,"frontend":openme_protocol::FRONTEND_CONTRACT,"files":items});
    [
        ui,
        core,
        pair,
        serde_json::to_vec(&manifest).unwrap(),
        config,
    ]
}

fn known(new: bool) -> Group {
    Group {
        schema: if new { 8 } else { 7 },
        files: FILES
            .into_iter()
            .zip(sample(new))
            .map(|(name, b)| leaf(name, &b))
            .collect(),
    }
}

fn observe(dir: &Path, id: &str, reader: u64) -> io::Result<Group> {
    let _root = payload::pin(dir, true)?;
    let _pair = payload::pin(&dir.join("pair"), true)?;
    let handles = FILES
        .map(|name| payload::pin(&dir.join(name), false))
        .into_iter()
        .collect::<io::Result<Vec<_>>>()?;
    payload::inspect_at(dir, id)?;
    let mut files = vec![];
    let mut schema = 0;
    for (name, mut f) in FILES.into_iter().zip(handles) {
        let mut data = vec![];
        f.read_to_end(&mut data)?;
        if name == "settings.json" {
            let doc: Document = serde_json::from_slice(&data)?;
            if doc.version > reader || !compatible(&doc, &data) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            schema = doc.version;
        }
        files.push(leaf(name, &data));
    }
    Ok(Group { files, schema })
}

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        for slot in SLOTS {
            let dir = self.0.join(slot);
            if let Ok(_dir) = payload::pin(&dir, true) {
                if let Ok(_pair) = payload::pin(&dir.join("pair"), true) {
                    for name in &FILES[..3] {
                        let _ = fs::remove_file(dir.join(name));
                    }
                }
                let _ = fs::remove_dir(dir.join("pair"));
                for name in ["single-ui.json", "settings.json", "added.txt"] {
                    let _ = fs::remove_file(dir.join(name));
                }
            }
            let _ = fs::remove_dir(dir);
        }
        for name in ["v8.saved", "added.saved", "alias", "file-target"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn exercise(case: &str, run: impl FnOnce(&Fixture)) {
    let root = openme_protocol::isolation::root()
        .unwrap()
        .join(format!("e44-test-{:016x}", openme_ipc::random().unwrap()));
    fs::create_dir(&root).unwrap();
    let f = Fixture(root.clone());
    println!(
        "OM024 {}",
        json!({"start":case,"fixture":root.file_name().unwrap().to_str().unwrap()})
    );
    assert_eq!(root.canonicalize().unwrap(), root);
    for slot in SLOTS {
        let dir = root.join(slot);
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("pair")).unwrap();
    }
    for (name, b) in FILES.into_iter().zip(sample(false)) {
        fs::write(root.join("live").join(name), b).unwrap();
        f.copy("live", "backup", name).unwrap();
    }
    for (name, b) in FILES.into_iter().zip(sample(true)) {
        fs::write(root.join("next").join(name), b).unwrap();
    }
    run(&f);
    drop(f);
    assert_eq!(
        root.symlink_metadata().unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    println!(
        "OM024 {}",
        json!({"case":case,"removed":root.file_name().unwrap().to_str().unwrap()})
    );
}

impl Fixture {
    fn live(&self) -> PathBuf {
        self.0.join("live")
    }
    fn backup(&self) -> Option<Group> {
        observe(&self.0.join("backup"), OLD, 7).ok()
    }
    fn old(&self) -> Group {
        observe(&self.live(), OLD, 7).unwrap()
    }

    fn copy(&self, from: &str, to: &str, name: &str) -> io::Result<()> {
        let a = self.0.join(from).join(name);
        let b = self.0.join(to).join(name);
        let expected = leaf(name, &fs::read(&a)?);
        let result = fs::copy(&a, &b).and_then(|_| {
            if leaf(name, &fs::read(&b)?) == expected {
                Ok(())
            } else {
                Err(io::ErrorKind::InvalidData.into())
            }
        });
        println!(
            "OM024 {}",
            json!({"from":from,"to":to,"file":expected,
            "result":if result.is_ok() {"verified"} else {"failed"},"os_error":result.as_ref().err().and_then(io::Error::raw_os_error)})
        );
        result
    }

    fn preflight(&self) -> Result<Plan, Stop> {
        for slot in SLOTS {
            let dir = self.0.join(slot);
            let _dir = payload::pin(&dir, true).map_err(|_| Stop::Inventory)?;
            for entry in fs::read_dir(dir).map_err(|_| Stop::Inventory)? {
                let name = entry.map_err(|_| Stop::Inventory)?.file_name();
                if !["pair", FILES[3], FILES[4]].iter().any(|n| name == *n) {
                    return Err(Stop::Inventory);
                }
            }
        }
        let current = observe(&self.live(), OLD, 7).map_err(|_| Stop::UnknownCurrent)?;
        let backup = self.backup().ok_or(Stop::MissingBackup)?;
        let candidate =
            observe(&self.0.join("next"), NEW, 8).map_err(|_| Stop::UnknownCandidate)?;
        let guards = FILES.map(|name| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(self.live().join(name))
        });
        Plan::preflight(
            known(false),
            known(true),
            &current,
            &backup,
            &candidate,
            Conditions {
                exclusive_access: guards.iter().all(Result::is_ok),
                ..READY
            },
        )
    }

    fn replace(&self, n: usize) -> Switch {
        let plan = self.preflight().unwrap();
        println!("OM024 {}", json!({"plan":plan}));
        let mut switch = plan.begin();
        for name in &FILES[..n] {
            self.copy("next", "live", name).unwrap();
        }
        switch.check_trial(observe(&self.live(), NEW, 8).ok().as_ref());
        println!(
            "OM024 {}",
            json!({"after_replace":switch.state(),"replaced":n})
        );
        switch
    }

    fn restore(&self, s: &mut Switch, preserved: bool) {
        s.disable();
        assert_eq!(s.state(), State::Disabled);
        println!(
            "OM024 {}",
            json!({"before_restore":s.state(),"preserved":preserved})
        );
        s.rollback(true, self.backup().as_ref(), preserved);
        if s.state() == State::Restoring {
            let mut ok = true;
            for name in FILES {
                ok &= self.copy("backup", "live", name).is_ok();
            }
            let readback = observe(&self.live(), OLD, 7).ok();
            s.finish(readback.as_ref(), ok);
        }
        assert_eq!(self.backup().unwrap(), known(false));
        println!(
            "OM024 {}",
            json!({"state":s.state(),"retained_backup":self.backup()})
        );
    }
}

fn lock(path: &Path) -> File {
    OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
        .unwrap()
}

#[test]
fn read_only_inventory_and_restore_point() {
    exercise("preflight", |f| {
        let old = known(false);
        let new = known(true);
        let pre = |group, conditions| {
            Plan::preflight(group, new.clone(), &old, &old, &new, conditions).unwrap_err()
        };
        for path in [
            "../outside",
            "D:/outside",
            "pair/../settings.json",
            "pair/CON",
            "pair/openme-pair.sha256",
        ] {
            let mut invalid = old.clone();
            invalid.files[0].relative = path.into();
            assert_eq!(pre(invalid, READY), Stop::Inventory);
        }
        let mut unknown = old.clone();
        unknown.files[0].sha256 = hash(b"unknown").unwrap();
        assert_eq!(pre(unknown, READY), Stop::UnknownCurrent);
        for c in [
            Conditions {
                free_bytes: 1,
                ..READY
            },
            Conditions {
                same_volume: false,
                ..READY
            },
        ] {
            assert_eq!(pre(old.clone(), c), Stop::Storage);
        }
        let missing = f.0.join("backup/settings.json");
        let unexpected = f.0.join("next/added.txt");
        fs::write(&unexpected, b"unlisted").unwrap();
        assert_eq!(f.preflight().unwrap_err(), Stop::Inventory);
        assert_eq!(fs::read(&unexpected).unwrap(), b"unlisted");
        fs::remove_file(unexpected).unwrap();
        fs::remove_file(&missing).unwrap();
        assert_eq!(f.preflight().unwrap_err(), Stop::MissingBackup);
        assert!(!missing.exists());
        assert_eq!(f.old(), old);
        assert_eq!(observe(&f.0.join("next"), NEW, 8).unwrap(), new);
    })
}

#[test]
fn blocked_file_aborts_before_first_write() {
    exercise("blocked", |f| {
        let _lock = lock(&f.live().join(FILES[4]));
        assert_eq!(f.preflight().unwrap_err(), Stop::Busy);
        assert_eq!(f.old(), known(false));
        assert_eq!(f.backup(), Some(f.old()));
    })
}

#[test]
fn candidate_manifest_or_leaf_rejected() {
    exercise("candidate", |f| {
        for i in [3, 0, 4] {
            let path = f.0.join("next").join(FILES[i]);
            fs::write(&path, b"invalid").unwrap();
            assert_eq!(f.preflight().unwrap_err(), Stop::UnknownCandidate);
            assert_eq!(f.old(), known(false));
            assert_eq!(f.backup(), Some(f.old()));
            fs::write(path, &sample(true)[i]).unwrap();
        }
    })
}

#[test]
fn interrupted_group_is_reverified() {
    exercise("interruption", |f| {
        let mut switch = f.replace(2);
        assert_eq!(switch.state(), State::Disabled);
        assert!(observe(&f.live(), OLD, 7).is_err());
        f.restore(&mut switch, true);
        assert_eq!(switch.state(), State::OldVerified);
        assert_eq!(f.old(), known(false));
    })
}

#[test]
fn failed_trial_keeps_user_additions_and_future_original() {
    exercise("trial_and_schema", |f| {
        let mut switch = f.replace(5);
        assert_eq!(switch.state(), State::Trial);
        let added = f.live().join("added.txt");
        fs::write(&added, b"post-migration note").unwrap();
        let mut edited: Document = serde_json::from_slice(&sample(true)[4]).unwrap();
        edited.settings.options.panel.theme = ThemeChoice::Light;
        let bytes = serde_json::to_vec(&edited).unwrap();
        fs::write(f.live().join(FILES[4]), &bytes).unwrap();
        switch.disable();
        assert_eq!(
            observe(&f.live(), NEW, 7).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(fs::read(f.live().join(FILES[4])).unwrap(), bytes);
        assert_eq!(observe(&f.live(), NEW, 8).unwrap().schema, 8);
        for (name, save) in [(FILES[4], "v8.saved"), ("added.txt", "added.saved")] {
            let original = f.live().join(name);
            let preserved = f.0.join(save);
            let expected = leaf(name, &fs::read(&original).unwrap());
            assert!(!preserved.exists());
            fs::rename(original, &preserved).unwrap();
            assert_eq!(leaf(name, &fs::read(preserved).unwrap()), expected);
            println!(
                "OM024 {}",
                json!({"from":"live","file":expected,"to":save,"result":"preserved"})
            );
        }
        f.restore(&mut switch, true);
        assert_eq!(switch.state(), State::OldVerified);
        assert_eq!(f.old(), known(false));
        assert_eq!(fs::read(f.0.join("v8.saved")).unwrap(), bytes);
        assert_eq!(
            fs::read(f.0.join("added.saved")).unwrap(),
            b"post-migration note"
        );
    })
}

#[test]
fn failed_recovery_blocks_both_entries() {
    exercise("restore_failed", |f| {
        let mut switch = f.replace(2);
        let _blocked = lock(&f.live().join(FILES[0]));
        f.restore(&mut switch, true);
        assert_eq!(switch.state(), State::AwaitUser);
        assert!(observe(&f.live(), OLD, 7).is_err());
        assert_eq!(fs::read(f.live().join(FILES[4])).unwrap(), sample(false)[4]);
        switch.finish(Some(&known(false)), true);
        assert_eq!(switch.state(), State::AwaitUser);
    })
}

#[test]
fn release_preservation_and_exclusive_entry_are_required() {
    let old = known(false);
    let new = known(true);
    for (released, saved, valid) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
        (true, true, true),
    ] {
        let mut s = Plan::preflight(old.clone(), new.clone(), &old, &old, &new, READY)
            .unwrap()
            .begin();
        s.disable();
        s.rollback(released, valid.then_some(&old), saved);
        if released && saved && valid {
            assert_eq!(s.state(), State::Restoring);
            s.finish(Some(&old), false);
        }
        assert_eq!(s.state(), State::AwaitUser);
    }
}

#[test]
fn real_backup_hardlink_rejected() {
    use crate::tests::{assert_ntfs, create_link, file_link};
    exercise("non_single_link", |f| {
        assert_ntfs(&f.0.join("backup/settings.json"));
        let alias = f.0.join("alias");
        fs::hard_link(f.0.join("backup/settings.json"), &alias).unwrap();
        assert_eq!(f.preflight().unwrap_err(), Stop::MissingBackup);
        assert_eq!(f.old(), known(false));
        fs::remove_file(alias).unwrap();
        f.preflight().unwrap();
        println!("backup/settings.json hardlink rejected, ordinary preflight restored");
        let moved = f.0.join("file-target");
        let absent = f.0.join("absent");
        for (slot, stop) in [
            ("backup", Stop::MissingBackup),
            ("live", Stop::UnknownCurrent),
        ] {
            let path = f.0.join(slot).join("settings.json");
            let original = fs::read(&path).unwrap();
            for dangling in [false, true] {
                fs::rename(&path, &moved).unwrap();
                let target = if dangling { &absent } else { &moved };
                file_link(
                    &path,
                    target,
                    (!dangling).then_some(original.as_slice()),
                    || {
                        // Include the moved original in the read-only check even
                        // when its replacement link deliberately has no target.
                        let snapshot = || {
                            let mut files = vec![moved.clone()];
                            for dir in ["live", "backup"] {
                                let base = f.0.join(dir);
                                assert_eq!(fs::read_dir(&base).unwrap().count(), 3);
                                assert_eq!(fs::read_dir(base.join("pair")).unwrap().count(), 3);
                                files.extend(FILES.map(|name| base.join(name)));
                            }
                            files
                                .iter()
                                .map(|p| {
                                    let meta = p.symlink_metadata().unwrap();
                                    let data = if meta.is_symlink() {
                                        assert_eq!(p, &path);
                                        None
                                    } else {
                                        Some(fs::read(p).unwrap())
                                    };
                                    (meta.modified().unwrap(), data)
                                })
                                .collect::<Vec<_>>()
                        };
                        let before = snapshot();
                        assert_eq!(f.preflight().unwrap_err(), stop);
                        assert_eq!(snapshot(), before);
                    },
                );
                assert_eq!(fs::read(&moved).unwrap(), original);
                fs::rename(&moved, &path).unwrap();
                f.preflight().unwrap();
                println!("{slot}/settings.json {stop:?}, no writes, preflight restored");
            }
        }
        let path = f.0.join("backup/settings.json");
        fs::rename(&path, &moved).unwrap();
        let attr = create_link(&path, &moved);
        println!("recovery residual link attributes={attr:#x} for Drop");
    })
}
