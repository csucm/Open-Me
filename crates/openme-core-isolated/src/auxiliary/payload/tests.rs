use super::*;
use crate::auxiliary::hash;
use serde_json::{json, Value};
use std::{os::windows::fs::MetadataExt, path::PathBuf};
fn snapshot(id: &str) -> (Value, String) {
    let ui = hash(b"ui").unwrap();
    let core = hash(b"core").unwrap();
    let pair = format!("{ui}  openme-ui.exe\r\n{core}  openme-core-isolated.exe\r\n");
    (
        json!({"schema":1,"build":id,"frontend":openme_protocol::FRONTEND_CONTRACT,"files":[
            {"role":"rust-ui","path":"openme-ui.exe","bytes":2,"sha256":ui},
            {"role":"isolated-core","path":"openme-core-isolated.exe","bytes":4,"sha256":core},
            {"role":"pair","path":"openme-pair.sha256","bytes":pair.len(),"sha256":hash(pair.as_bytes()).unwrap()}
        ]}),
        pair,
    )
}
#[test]
fn closed_inventory() {
    let (mut v, _) = snapshot("id");
    let valid = |v: &Value| parse(v.to_string().as_bytes(), "id").is_ok();
    assert!(valid(&v));
    for old in 0..openme_protocol::FRONTEND_CONTRACT {
        let mut stale = v.clone();
        stale["frontend"] = json!(old);
        assert!(!valid(&stale));
    }
    for path in [
        "../a",
        "./a",
        r"a\b",
        "/a",
        "plugins",
        "data",
        "maintenance",
        "resident-data",
        "resident-storage",
        "a.location.json",
        "launch-owner.sid",
        "CON",
        "PRN",
        "AUX",
        "NUL",
        "COM9",
        "LPT²",
        "OPENME-CORE-ISOLATED.EXE",
        "openme-core-isolated.exe/a",
        "panel-native",
        "panel-mini",
        "OpenRevo.Frontend",
        "ui-readonly/a",
    ] {
        v["files"][0]["path"] = json!(path);
        assert!(!valid(&v));
    }
    v["files"][0]["path"] = json!("openme-ui.exe");
    v["runtime_verified"] = json!(true);
    assert!(!valid(&v));
    v.as_object_mut().unwrap().remove("runtime_verified");
    v["files"][0]["extra"] = json!(1);
    assert!(!valid(&v));
    let mut bytes = snapshot("id").0.to_string().into_bytes();
    bytes.resize(4 << 20, b' ');
    assert!(parse(&bytes, "id").is_ok());
    bytes.push(b' ');
    assert!(parse(&bytes, "id").is_err());
    assert!(inspect("..").is_err());
}
#[test]
fn observed_link_and_reparse_attributes() {
    assert!(ordinary(0x20, 1, false));
    assert!(ordinary(0x10, 1, true));
    for n in [0, 2, 3, u32::MAX] {
        assert!(!ordinary(0x20, n, false))
    }
    assert!(!ordinary(0x420, 1, false));
    assert!(!ordinary(0x410, 1, true));
    assert!(!ordinary(0x10, 1, false));
}
#[test]
fn isolated_files() {
    let id = format!(
        "{:016x}{:016x}",
        openme_ipc::random().unwrap(),
        openme_ipc::random().unwrap()
    );
    let root = openme_protocol::isolation::root().unwrap().join(&id);
    fs::create_dir(&root).unwrap();
    let pair = root.join("pair");
    fs::create_dir(&pair).unwrap();
    let (mut v, lines) = snapshot(&id);
    let manifest = root.join("single-ui.json");
    let ui = pair.join(ROLES[0].1);
    let core = pair.join(ROLES[1].1);
    let list = pair.join(ROLES[2].1);
    fs::write(&manifest, v.to_string()).unwrap();
    fs::write(&ui, "ui").unwrap();
    fs::write(&core, "core").unwrap();
    fs::write(&list, &lines).unwrap();
    let report = inspect(&id).unwrap();
    assert!(report.static_verified && !report.runtime_verified);
    let extra = pair.join("extra");
    fs::create_dir(&extra).unwrap();
    assert!(inspect(&id).is_err());
    fs::remove_dir(&extra).unwrap();
    fs::write(&extra, "x").unwrap();
    assert!(inspect(&id).is_err());
    fs::remove_file(&extra).unwrap();
    for data in ["UI", "ui2"] {
        fs::write(&ui, data).unwrap();
        assert!(inspect(&id).is_err())
    }
    fs::write(&ui, "ui").unwrap();
    let fake = lines.replace("openme-ui", "OPENME-UI");
    fs::write(&list, &fake).unwrap();
    v["files"][2]["sha256"] = json!(hash(fake.as_bytes()).unwrap());
    fs::write(&manifest, v.to_string()).unwrap();
    assert!(inspect(&id).is_err());
    for file in [ui, core, list, manifest] {
        fs::remove_file(file).unwrap()
    }
    fs::remove_dir(pair).unwrap();
    fs::remove_dir(root).unwrap()
}
// A fresh synthetic build, never a delivery. Only remove the four known leaves
// and temporary targets. Never walk through a directory reparse point.
struct LinkFixture(PathBuf);
impl Drop for LinkFixture {
    fn drop(&mut self) {
        let root = &self.0;
        let ordinary_dir = |p: &Path| {
            p.symlink_metadata()
                .is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
        };
        if !ordinary_dir(root) {
            return;
        }
        let pair = root.join("pair");
        if pair
            .symlink_metadata()
            .is_ok_and(|m| m.file_attributes() & 0x400 != 0)
        {
            let _ = fs::remove_dir(&pair);
        }
        let _ = fs::remove_file(root.join("alias"));
        for dir in [pair, root.join("pair-target")] {
            if ordinary_dir(&dir) {
                for (_, name, _) in ROLES {
                    let _ = fs::remove_file(dir.join(name));
                }
                let _ = fs::remove_dir(dir);
            }
        }
        let _ = fs::remove_file(root.join("single-ui.json"));
        let _ = fs::remove_file(root.join("file-target"));
        let _ = fs::remove_dir(root);
    }
}

fn links(path: &Path) -> u32 {
    let file = File::open(path).unwrap();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info).unwrap() }
    info.nNumberOfLinks
}

impl LinkFixture {
    fn junction(&self) {
        use windows::Win32::System::IO::DeviceIoControl;
        // Win32_System_Ioctl and SystemServices are not enabled in this workspace.
        const FSCTL_SET_REPARSE_POINT: u32 = 0x900a4;
        const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xa0000003;
        let pair = self.0.join("pair");
        let target = self.0.join("pair-target");
        assert_eq!(pair.canonicalize().unwrap(), pair);
        fs::rename(&pair, &target).unwrap();
        assert_eq!(target.canonicalize().unwrap(), target);
        fs::create_dir(&pair).unwrap();
        let dir = OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&pair)
            .unwrap();

        // MountPointReparseBuffer offsets and lengths are byte counts relative
        // to PathBuffer. Both UTF-16 names include a separate trailing NUL.
        let print = target.to_str().unwrap().strip_prefix(r"\\?\").unwrap();
        let substitute = format!(r"\??\{print}");
        let mut names = Vec::new();
        let mut fields = Vec::new();
        for name in [substitute.as_str(), print] {
            fields.push(u16::try_from(names.len()).unwrap());
            fields.push(u16::try_from(name.encode_utf16().count() * 2).unwrap());
            names.extend(name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        }
        let mut buffer = IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes().to_vec();
        buffer.extend(u16::try_from(8 + names.len()).unwrap().to_le_bytes());
        buffer.extend([0, 0]);
        buffer.extend(fields.into_iter().flat_map(u16::to_le_bytes));
        buffer.extend(names);
        let mut returned = 0;
        // Synchronous operation on the empty fixture directory only.
        unsafe {
            DeviceIoControl(
                HANDLE(dir.as_raw_handle()),
                FSCTL_SET_REPARSE_POINT,
                Some(buffer.as_ptr().cast()),
                buffer.len() as u32,
                None,
                0,
                Some(&mut returned),
                None,
            )
            .unwrap();
        }
    }
}

#[test]
fn real_hardlink_and_junction_rejected() {
    use crate::tests::{assert_ntfs, create_link, file_link};
    let id = format!(
        "{:016x}{:016x}",
        openme_ipc::random().unwrap(),
        openme_ipc::random().unwrap()
    );
    let root = openme_protocol::isolation::root().unwrap().join(&id);
    fs::create_dir(&root).unwrap();
    let fixture = LinkFixture(root.clone());
    let pair = root.join("pair");
    let target = root.join("pair-target");
    fs::create_dir(&pair).unwrap();
    let (inventory, lines) = snapshot(&id);
    let manifest = root.join("single-ui.json");
    fs::write(&manifest, inventory.to_string()).unwrap();
    fs::write(pair.join(ROLES[0].1), "ui").unwrap();
    fs::write(pair.join(ROLES[1].1), "core").unwrap();
    fs::write(pair.join(ROLES[2].1), &lines).unwrap();
    assert_ntfs(&manifest);
    assert!(inspect(&id).unwrap().static_verified);
    println!("NTFS fixture {id}: baseline accepted");
    let alias = root.join("alias");
    for path in std::iter::once(manifest).chain(ROLES.map(|(_, name, _)| pair.join(name))) {
        assert_eq!(links(&path), 1);
        fs::hard_link(&path, &alias).unwrap();
        assert_eq!(links(&path), 2);
        assert_eq!(inspect(&id).unwrap_err().kind(), io::ErrorKind::InvalidData);
        fs::remove_file(&alias).unwrap();
        assert_eq!(links(&path), 1);
        assert!(inspect(&id).unwrap().static_verified);
        println!(
            "{}: links=2 rejected, links=1 accepted",
            path.file_name().unwrap().to_string_lossy()
        );
        let moved = root.join("file-target");
        let original = fs::read(&path).unwrap();
        for dangling in [false, true] {
            fs::rename(&path, &moved).unwrap();
            let absent = root.join("absent");
            let dest = if dangling { &absent } else { &moved };
            file_link(
                &path,
                dest,
                (!dangling).then_some(original.as_slice()),
                || {
                    assert_eq!(inspect(&id).unwrap_err().kind(), io::ErrorKind::InvalidData);
                },
            );
            assert_eq!(fs::read(&moved).unwrap(), original);
            fs::rename(&moved, &path).unwrap();
            assert!(inspect(&id).unwrap().static_verified);
            println!(
                "payload {} InvalidData, restored static_verified=true",
                path.file_name().unwrap().to_string_lossy()
            );
        }
    }
    fixture.junction();
    let attr = pair.symlink_metadata().unwrap().file_attributes();
    assert_eq!(attr & 0x400, 0x400);
    assert_eq!(pair.canonicalize().unwrap(), target);
    assert_eq!(fs::read(pair.join(ROLES[2].1)).unwrap(), lines.as_bytes());
    assert_eq!(inspect(&id).unwrap_err().kind(), io::ErrorKind::InvalidData);
    fs::remove_dir(&pair).unwrap();
    fs::rename(&target, &pair).unwrap();
    assert!(inspect(&id).unwrap().static_verified);
    println!(
        "pair junction attributes={attr:#x} rejected, ordinary directory restored and accepted"
    );
    // Exercise the same cleanup path as an unwind with a live junction.
    fixture.junction();
    let manifest = root.join("single-ui.json");
    let moved = root.join("file-target");
    fs::rename(&manifest, &moved).unwrap();
    let attr = create_link(&manifest, &moved);
    drop(fixture);
    assert_eq!(
        root.symlink_metadata().unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    println!("NTFS fixture {id}: Drop removed live junction, file symlink attributes={attr:#x}, targets and root");
}
#[test]
#[ignore = "explicit ID of a completed offline build required"]
fn verify_delivery() {
    let id = std::env::var("OPENME_INSPECT_BUILD").unwrap();
    let report = inspect(&id).unwrap();
    println!("{id} {}", serde_json::to_string(&report).unwrap());
    assert!(report.static_verified && !report.runtime_verified);
}
