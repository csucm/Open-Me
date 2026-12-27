//! Closed production role set over already pinned bytes. Not signature trust.
use openme_ipc::local as local_files;
use openme_ipc::RUNTIME_FILES;
use openme_protocol::{Checked, FRONTEND_CONTRACT};
use serde::Deserialize;
use sha2::{Digest, Sha256};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u8,
    frontend: u16,
    build: String,
    files: [Item; 3],
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    role: String,
    path: String,
    bytes: usize,
    sha256: String,
}
const ROLES: [(&str, &str, usize); 3] = [
    ("rust-ui", "openme-ui.exe", 64 << 20),
    ("resident-core", "RevoCore.exe", 64 << 20),
    ("pair", "openme-pair.sha256", 512),
];
const DEV_FILES: [&str; 4] = [ROLES[0].1, ROLES[1].1, ROLES[2].1, "single-ui.json"];
fn names(installed: bool) -> [&'static str; 4] {
    if installed {
        RUNTIME_FILES
    } else {
        DEV_FILES
    }
}
fn inventory(installed: bool) -> impl Iterator<Item = (&'static str, usize)> {
    names(installed)
        .into_iter()
        .zip([ROLES[0].2, ROLES[1].2, ROLES[2].2, 4 << 20])
}
fn hash(bytes: &[u8]) -> String {
    format!("{:X}", Sha256::digest(bytes))
}
pub fn verify(build: &str, files: &[(&str, &[u8])]) -> Checked<()> {
    if files.len() != 4
        || build.len() != 32
        || !build
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err("invalid group");
    }
    let find = |name: &str| {
        files
            .iter()
            .find(|(p, _)| *p == name)
            .map(|v| v.1)
            .ok_or("missing role")
    };
    let paths = names(files.iter().any(|(name, _)| *name == RUNTIME_FILES[3]));
    let bytes = find(paths[3])?;
    if bytes.len() > 4 << 20 {
        return Err("inventory too large");
    }
    let inv: Manifest = serde_json::from_slice(bytes).map_err(|_| "invalid manifest")?;
    if inv.schema != 1 || inv.frontend != FRONTEND_CONTRACT || inv.build != build {
        return Err("wrong contract");
    }
    for ((item, (role, _, max)), path) in inv.files.iter().zip(ROLES).zip(paths) {
        let bytes = find(path)?;
        if item.role != role
            || item.path != path
            || !(1..=max).contains(&bytes.len())
            || item.bytes != bytes.len()
            || item.sha256 != hash(bytes)
        {
            return Err("role mismatch");
        }
    }
    let expected = format!(
        "{}  {}\r\n{}  {}\r\n",
        inv.files[0].sha256, paths[0], inv.files[1].sha256, paths[1]
    );
    if find(paths[2])? != expected.as_bytes() {
        return Err("invalid pair");
    }
    Ok(())
}
#[test]
fn strict_production_roles() {
    use serde_json::json;
    let id = "a".repeat(32);
    let pair = format!(
        "{}  openme-ui.exe\r\n{}  RevoCore.exe\r\n",
        hash(b"ui"),
        hash(b"core")
    );
    let data = [b"ui".as_slice(), b"core".as_slice(), pair.as_bytes()];
    let list:Vec<_>=ROLES.into_iter().zip(data).map(|((role,path,_),b)|json!({"role":role,"path":path,"bytes":b.len(),"sha256":hash(b)})).collect();
    let inv =
        json!({"schema":1,"frontend":openme_protocol::FRONTEND_CONTRACT,"build":id,"files":list});
    let check = |name: &str, core: &[u8], json: &[u8]| {
        verify(
            &id,
            &[
                (ROLES[0].1, data[0]),
                (name, core),
                (ROLES[2].1, data[2]),
                ("single-ui.json", json),
            ],
        )
    };
    let raw = inv.to_string();
    check("RevoCore.exe", data[1], raw.as_bytes()).unwrap();
    assert!(check("openme-core-isolated.exe", data[1], raw.as_bytes()).is_err());
    assert!(check("RevoCore.exe", b"Core", raw.as_bytes()).is_err());
    for bad in [
        raw.replace("RevoCore.exe", "openme-core-isolated.exe"),
        raw.replace("resident-core", "isolated-core"),
        raw.replace(&hash(data[0]), &hash(data[0]).to_lowercase()),
        raw.replace(
            &format!("\"frontend\":{FRONTEND_CONTRACT}"),
            "\"frontend\":24",
        ),
        format!("{}{}", raw, " ".repeat(4 << 20)),
    ] {
        assert!(check("RevoCore.exe", data[1], bad.as_bytes()).is_err());
    }
}

use std::{
    fs::{self, File},
    io::Read,
    path::Path,
};
// The UI needs only these original handles for the lifetime of application().
pub struct Pins {
    _directories: Vec<File>,
    _files: [File; 4],
}
pub struct Group {
    pub installed: bool,
    pins: Pins,
    content: [(&'static str, Vec<u8>); 4],
    build: String,
}
impl Group {
    pub fn into_pins(self) -> Pins {
        self.pins
    }
    pub fn files(&self) -> Vec<(&'static str, &[u8])> {
        self.content
            .iter()
            .map(|(n, b)| (*n, b.as_slice()))
            .collect()
    }
    pub fn build(&self) -> &str {
        &self.build
    }
    pub fn load(root: &Path) -> Checked<Self> {
        // CreateProcessW may preserve the canonical local disk prefix.
        let root = root
            .to_str()
            .and_then(|p| p.strip_prefix(r"\\?\"))
            .map(Path::new)
            .unwrap_or(root);
        if !root.is_absolute() {
            return Err("invalid group root");
        }
        if root.file_name() == Some("Runtime".as_ref()) {
            let base = openme_ipc::installation().map_err(|_| "installation root")?;
            if root != base.join("Runtime") {
                return Err("unregistered runtime");
            }
            return Self::pinned(root, None);
        }
        let build = root
            .parent()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .ok_or("invalid group id")?;
        if build.len() != 32
            || !build
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || root
                != Path::new(r"D:\OpenMe\build-out")
                    .join(build)
                    .join("candidate")
        {
            return Err("invalid candidate path");
        }
        Self::pinned(root, Some(build))
    }
    fn pinned(root: &Path, dev_build: Option<&str>) -> Checked<Self> {
        let installed = dev_build.is_none();
        let mut pins = Vec::new();
        for d in root.ancestors().collect::<Vec<_>>().into_iter().rev() {
            pins.push(local_files::pin(d).map_err(|_| "untrusted group directory")?)
        }
        let exact = || -> Checked<()> {
            let mut names = fs::read_dir(root)
                .map_err(|_| "unreadable group")?
                .map(|e| e.map(|e| e.file_name()))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "unreadable entry")?;
            names.sort();
            let mut expected = self::names(installed);
            expected.sort();
            if names != expected {
                return Err("unexpected candidate contents");
            }
            Ok(())
        };
        exact()?;
        let mut files = Vec::new();
        let mut content = Vec::new();
        for (name, max) in inventory(installed) {
            let mut f =
                local_files::pin_read(&root.join(name)).map_err(|_| "untrusted candidate file")?;
            let mut bytes = Vec::new();
            (&mut f)
                .take(max as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| "candidate read failed")?;
            if bytes.len() > max {
                return Err("oversize candidate file");
            }
            files.push(f);
            content.push((name, bytes));
        }
        exact()?;
        let build = match dev_build {
            Some(id) => id.to_owned(),
            None => {
                serde_json::from_slice::<Manifest>(&content[3].1)
                    .map_err(|_| "invalid runtime inventory")?
                    .build
            }
        };
        let g = Self {
            installed,
            pins: Pins {
                _directories: pins,
                _files: files.try_into().map_err(|_| "missing pinned file")?,
            },
            content: content.try_into().map_err(|_| "missing candidate file")?,
            build,
        };
        verify(g.build(), &g.files())?;
        Ok(g)
    }
}
// This source is also compiled into the UI, which only consumes Group::into_pins.
#[allow(dead_code, reason = "Only the resident side accepts new panels")]
pub mod resident {
    use super::*;
    use std::os::windows::fs::FileExt;

    pub struct ResidentGroup {
        installed: bool,
        pins: Pins,
        build: String,
        inventory: Box<[u8]>,
        lengths: [usize; 4],
    }

    impl ResidentGroup {
        pub fn new(group: Group) -> Self {
            let lengths = group.content.each_ref().map(|(_, bytes)| bytes.len());
            let [_, _, _, (_, inventory)] = group.content;
            Self {
                pins: group.pins,
                installed: group.installed,
                build: group.build,
                inventory: inventory.into_boxed_slice(),
                lengths,
            }
        }

        pub fn build(&self) -> &str {
            &self.build
        }

        pub fn reverify(&self) -> Checked<()> {
            self.verify_with(|i, dst, offset| self.pins._files[i].seek_read(dst, offset))
        }

        fn verify_with(
            &self,
            mut read: impl FnMut(usize, &mut [u8], u64) -> std::io::Result<usize>,
        ) -> Checked<()> {
            // Require the original length plus an EOF probe (at most max + 1).
            // Never depend on the cursor left by load or an earlier attach.
            let mut content = Vec::with_capacity(4);
            for (i, (name, max)) in inventory(self.installed).enumerate() {
                let len = self.lengths[i];
                if !(1..=max).contains(&len) {
                    return Err("invalid pinned length");
                }
                let mut bytes = vec![0; len];
                if read(i, &mut bytes, 0).ok() != Some(len)
                    || read(i, &mut [0], len as u64).ok() != Some(0)
                {
                    return Err("pinned file read failed");
                }
                if i == 3 && bytes.as_slice() != self.inventory.as_ref() {
                    return Err("changed inventory");
                }
                content.push((name, bytes));
            }
            let files: Vec<_> = content
                .iter()
                .map(|(name, b)| (*name, b.as_slice()))
                .collect();
            verify(&self.build, &files)
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{io, path::PathBuf, time::SystemTime};

        fn contents(id: &str, ui: &[u8]) -> [Vec<u8>; 4] {
            let core = b"core";
            let pair = format!(
                "{}  openme-ui.exe\r\n{}  RevoCore.exe\r\n",
                hash(ui),
                hash(core)
            );
            let data = [ui, core.as_slice(), pair.as_bytes()];
            let files: Vec<_> = ROLES.into_iter().zip(data).map(|((role, path, _), bytes)| {
                serde_json::json!({"role":role,"path":path,"bytes":bytes.len(),"sha256":hash(bytes)})
            }).collect();
            let inventory = serde_json::json!({"schema":1,"frontend":FRONTEND_CONTRACT,"build":id,"files":files});
            [
                ui.to_vec(),
                core.to_vec(),
                pair.into_bytes(),
                inventory.to_string().into_bytes(),
            ]
        }

        const NAMES: [&str; 4] = [ROLES[0].1, ROLES[1].1, ROLES[2].1, "single-ui.json"];

        #[test]
        fn rejects_missing_duplicate_truncated_mixed_and_forged_roles() {
            let id = "a".repeat(32);
            let data = contents(&id, b"ui");
            let files = NAMES
                .into_iter()
                .zip(data.each_ref().map(Vec::as_slice))
                .collect::<Vec<_>>();
            verify(&id, &files).unwrap();
            assert!(verify(&"b".repeat(32), &files).is_err());
            for i in 0..4 {
                let mut bad = files.clone();
                bad.remove(i);
                assert!(verify(&id, &bad).is_err());
                bad.push(files[(i + 1) % 4]);
                assert!(verify(&id, &bad).is_err());
                let mut short = files.clone();
                short[i].1 = &data[i][1..];
                assert!(verify(&id, &short).is_err());
            }
            // Even an updated hash for a noncanonical pair must be rejected.
            let mut pair = data[2].clone();
            pair[0] ^= 1;
            let inv = std::str::from_utf8(&data[3])
                .unwrap()
                .replace(&hash(&data[2]), &hash(&pair));
            let mut bad = files;
            bad[2].1 = &pair;
            bad[3].1 = inv.as_bytes();
            assert_eq!(verify(&id, &bad), Err("invalid pair"));
        }

        struct Fixture(PathBuf);
        impl Fixture {
            fn create() -> Self {
                let stamp = SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos();
                let id = format!("{:08x}{stamp:024x}", std::process::id());
                let dir = Path::new(r"D:\OpenMe\build-out").join(&id);
                fs::create_dir(&dir).unwrap();
                let root = dir.join("candidate");
                fs::create_dir(&root).unwrap();
                let fixture = Self(root);
                for (name, bytes) in NAMES.into_iter().zip(contents(&id, b"ui")) {
                    fs::write(fixture.0.join(name), bytes).unwrap();
                }
                fixture
            }
            fn locked(&self) {
                for name in NAMES {
                    let path = self.0.join(name);
                    assert!(File::options().write(true).open(&path).is_err());
                    assert!(fs::rename(&path, self.0.join("renamed")).is_err());
                    assert!(fs::remove_file(&path).is_err());
                }
                assert!(fs::rename(&self.0, self.0.with_file_name("moved")).is_err());
            }
            fn unlocked(&self) {
                for name in NAMES {
                    let path = self.0.join(name);
                    File::options().write(true).open(&path).unwrap();
                    let tmp = self.0.join("renamed");
                    fs::rename(&path, &tmp).unwrap();
                    fs::rename(tmp, path).unwrap();
                }
            }
        }
        impl Drop for Fixture {
            fn drop(&mut self) {
                for name in NAMES {
                    let _ = fs::remove_file(self.0.join(name));
                }
                let _ = fs::remove_dir(&self.0);
                let _ = fs::remove_dir(self.0.parent().unwrap());
            }
        }

        #[test]
        fn both_conversions_hold_original_locks_without_image_buffers() {
            let f = Fixture::create();
            let pins = Group::load(&f.0).unwrap().into_pins();
            let Pins {
                _directories,
                _files,
            } = &pins;
            assert_eq!(_directories.len(), f.0.ancestors().count());
            assert_eq!(_files.len(), 4);
            f.locked();
            drop(pins);
            f.unlocked();
            let group = ResidentGroup::new(Group::load(&f.0).unwrap());
            let ResidentGroup {
                installed: _,
                pins,
                inventory,
                lengths,
                build,
            } = &group;
            assert_eq!(pins._directories.len(), f.0.ancestors().count());
            assert_eq!(inventory.len(), lengths[3]);
            assert_eq!(inventory.as_ref(), contents(build, b"ui")[3]);
            for _ in 0..3 {
                group.reverify().unwrap();
                f.locked();
            }
            drop(group);
            f.unlocked();
            for name in NAMES {
                fs::remove_file(f.0.join(name)).unwrap();
            }
        }

        #[test]
        fn reverify_rejects_io_faults_extra_bytes_and_same_build_substitution() {
            let f = Fixture::create();
            let group = ResidentGroup::new(Group::load(&f.0).unwrap());
            for slot in 0..4 {
                for fault in 0..5 {
                    let result = group.verify_with(|i, buf, off| {
                        if i == slot {
                            match (fault, off) {
                                (0, 0) => return Err(io::ErrorKind::InvalidInput.into()),
                                (1, 0) => return Ok(buf.len() - 1),
                                (2, 0) => return Ok(buf.len()), // corrupt bytes
                                (3, 1..) => return Err(io::ErrorKind::Other.into()),
                                (4, 1..) => return Ok(1),
                                _ => {}
                            }
                        }
                        group.pins._files[i].seek_read(buf, off)
                    });
                    assert!(result.is_err(), "slot {slot}, fault {fault}");
                }
            }
            let other = contents(group.build(), b"UI");
            let files: Vec<_> = NAMES
                .into_iter()
                .zip(other.each_ref().map(Vec::as_slice))
                .collect();
            verify(group.build(), &files).unwrap();
            let result = group.verify_with(|i, buf, off| (&other[i][off as usize..]).read(buf));
            assert_eq!(result, Err("changed inventory"));
            group.reverify().unwrap();
        }

        #[test]
        fn load_rejects_oversized_pair_and_unexpected_entries() {
            let f = Fixture::create();
            fs::write(f.0.join("unexpected"), b"x").unwrap();
            assert!(Group::load(&f.0).is_err());
            fs::remove_file(f.0.join("unexpected")).unwrap();
            fs::write(f.0.join(NAMES[2]), [0; 513]).unwrap();
            assert_eq!(Group::load(&f.0).err(), Some("oversize candidate file"));
        }
    }
}

#[test]
#[ignore = "requires generated candidate group"]
fn inspect_candidate() {
    let id = std::env::var("OPENME_INSPECT_BUILD").unwrap();
    assert!(id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()));
    let root = Path::new(r"D:\OpenMe\build-out")
        .join(&id)
        .join("candidate");
    let group = Group::load(&root).unwrap();
    assert_eq!(group.build(), id);
    let resident = resident::ResidentGroup::new(group);
    resident.reverify().unwrap();
    resident.reverify().unwrap();
    let runtime = root.parent().unwrap().join("Runtime");
    let packaged = Group::pinned(&runtime, None).unwrap();
    assert_eq!(packaged.build(), id);
    assert!(packaged.installed);
    for (i, (name, bytes)) in packaged.content.iter().enumerate().take(2) {
        assert_eq!(*name, RUNTIME_FILES[i]);
        assert_eq!(fs::read(root.join(DEV_FILES[i])).unwrap(), *bytes);
    }
    assert!(Group::load(&runtime).is_err());
    assert!(Group::pinned(&root, None).is_err());
    assert!(Group::pinned(&runtime, Some(&id)).is_err());
    resident::ResidentGroup::new(packaged).reverify().unwrap();
    println!("runtime_layout_verified=true build={id}");
    println!("build={id} static_verified=true runtime_verified=false roles=4 frontend={FRONTEND_CONTRACT}");
}
