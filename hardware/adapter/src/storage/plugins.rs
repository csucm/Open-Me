use super::*;
use local_files::pin_list;
use openme_model::{
    plugin_package::{self, Approval, PluginManifest},
    ActiveStaticTheme, NativePluginInfo, PluginPackageClass,
};
use openme_protocol::wire::{NativePluginOp, NativePluginState};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, Write};

const PLUGIN_DIR: &str = "plugins";
const MAX_PACKAGES: usize = 128;
const MAX_FILES: usize = 64;
const MAX_BYTES: usize = 16 << 20;
const MAX_MANIFEST: usize = 16 << 10;

struct Sha256State {
    state: [u32; 8],
    block: [u8; 64],
    used: usize,
    length: u64,
}
impl Sha256State {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            block: [0; 64],
            used: 0,
            length: 0,
        }
    }
    fn update(&mut self, mut input: &[u8]) {
        self.length = self.length.wrapping_add(input.len() as u64);
        while !input.is_empty() {
            let take = (64 - self.used).min(input.len());
            self.block[self.used..self.used + take].copy_from_slice(&input[..take]);
            self.used += take;
            input = &input[take..];
            if self.used == 64 {
                self.compress();
                self.used = 0;
            }
        }
    }
    fn compress(&mut self) {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
            0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
            0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
            0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
            0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
            0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
            0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut w = [0u32; 64];
        for i in 0..16 {
            let j = i * 4;
            w[i] = u32::from_be_bytes([
                self.block[j],
                self.block[j + 1],
                self.block[j + 2],
                self.block[j + 3],
            ]);
        }
        for i in 16..64 {
            let a = w[i - 15];
            let b = w[i - 2];
            let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
            let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut a = self.state[0];
        let mut b = self.state[1];
        let mut c = self.state[2];
        let mut d = self.state[3];
        let mut e = self.state[4];
        let mut f = self.state[5];
        let mut g = self.state[6];
        let mut h = self.state[7];
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
    fn finish(mut self) -> [u8; 32] {
        let bits = self.length.wrapping_mul(8);
        self.update(&[0x80]);
        while self.used != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        let mut out = [0u8; 32];
        for (i, word) in self.state.into_iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}
fn hex_hash(state: Sha256State) -> String {
    state.finish().iter().map(|b| format!("{b:02X}")).collect()
}

pub(super) fn hash(bytes: &[u8]) -> String {
    let mut h = Sha256State::new();
    h.update(bytes);
    hex_hash(h)
}

struct Package {
    info: NativePluginInfo,
    theme: Option<ActiveStaticTheme>,
    _pins: Vec<File>,
}

fn inspect_package(path: &Path) -> io::Result<Package> {
    let mut pins = vec![pin_list(path)?];
    let mut files = BTreeMap::new();
    let mut names = HashSet::new();
    let mut manifest = None;
    let mut remaining = MAX_BYTES;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if files.len() == MAX_FILES || !entry.file_type()?.is_file() {
            return Err(invalid());
        }
        let name = entry.file_name().into_string().map_err(|_| invalid())?;
        let lower = name.to_ascii_lowercase();
        if !plugin_package::filename(&name)
            || !names.insert(lower.clone())
            || (name != "plugin.json" && !lower.ends_with(".dll"))
        {
            return Err(invalid());
        }
        let file = local_files::pin_read(&entry.path())?;
        let limit = if name == "plugin.json" {
            remaining.min(MAX_MANIFEST)
        } else {
            remaining
        };
        let mut raw = Vec::new();
        (&file).take((limit + 1) as u64).read_to_end(&mut raw)?;
        if raw.len() > limit {
            return Err(invalid());
        }
        remaining -= raw.len();
        if name == "plugin.json" {
            manifest = Some(
                strict::parse::<PluginManifest>(&raw, MAX_MANIFEST, 16).map_err(|_| invalid())?,
            );
        }
        files.insert(name, hash(&raw));
        pins.push(file);
    }
    let m = manifest.ok_or_else(invalid)?;
    m.validate(names.contains(&m.entry_assembly.to_ascii_lowercase()))
        .map_err(|_| invalid())?;
    let digest = hash(plugin_package::digest_lines(&files).as_bytes());
    let theme = m
        .native_theme(&digest, files.len() > 1)
        .map_err(|_| invalid())?;
    let class = if theme.is_some() {
        PluginPackageClass::StaticTheme
    } else {
        PluginPackageClass::CodePackage
    };
    let info = NativePluginInfo {
        plugin_id: m.id,
        name: m.name,
        version: m.version,
        digest,
        class,
        enabled: false,
        granted: false,
        active: false,
        description: m.description,
        author: m.author,
    };
    if !info.valid() {
        return Err(invalid());
    }
    Ok(Package {
        info,
        theme,
        _pins: pins,
    })
}

#[derive(Default)]
struct Scan {
    packages: Vec<Package>,
    rejected: u16,
    duplicates: u16,
    _pins: Vec<File>,
}

fn optional_pin(path: &Path) -> io::Result<Option<File>> {
    match pin_list(path) {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn scan(root: &Path) -> io::Result<Scan> {
    // Store holds the complete ancestor chain for its lifetime.
    let dir = root.join(PLUGIN_DIR);
    let mut scan = Scan::default();
    let mut ancestors = root.ancestors().collect::<Vec<_>>();
    ancestors.reverse();
    for ancestor in ancestors {
        scan._pins.push(pin_list(ancestor)?);
    }
    let Some(dir_pin) = optional_pin(&dir)? else {
        return Ok(scan);
    };
    scan._pins.push(dir_pin);
    let mut counts = HashMap::new();
    for (index, entry) in fs::read_dir(dir)?.enumerate() {
        if index >= MAX_PACKAGES {
            return Err(invalid());
        }
        let entry = entry?;
        let result = entry.file_type().and_then(|kind| {
            if !kind.is_dir() {
                return Err(invalid());
            }
            inspect_package(&entry.path())
        });
        match result {
            Ok(package) => {
                *counts
                    .entry(package.info.plugin_id.clone())
                    .or_insert(0usize) += 1;
                scan.packages.push(package);
            }
            Err(_) => scan.rejected += 1,
        }
    }
    scan.packages.retain(|p| counts[&p.info.plugin_id] == 1);
    scan.duplicates = counts.values().filter(|&&n| n > 1).sum::<usize>() as u16;
    scan.packages
        .sort_by(|a, b| (&a.info.name, &a.info.plugin_id).cmp(&(&b.info.name, &b.info.plugin_id)));
    Ok(scan)
}

#[derive(serde::Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Selection {
    plugin_id: String,
    digest: String,
    enabled: bool,
}

#[derive(serde::Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct PlatformState {
    version: u32,
    items: Vec<Selection>,
    active_theme_id: Option<String>,
}

fn read_state(path: &Path) -> io::Result<Option<PlatformState>> {
    let Some(f) = optional(path, READ)? else {
        return Ok(None);
    };
    let state: PlatformState = strict::parse(&bytes(&f)?, MAX, 16).map_err(|_| invalid())?;
    let mut ids = HashSet::new();
    if state.version != 1
        || state.items.len() > MAX_PACKAGES
        || state.items.iter().any(|s| {
            !plugin_package::identifier(&s.plugin_id)
                || !plugin_package::hex_digest(&s.digest)
                || !ids.insert(&s.plugin_id)
        })
        || state
            .active_theme_id
            .as_ref()
            .is_some_and(|id| !ids.contains(id))
    {
        return Err(invalid());
    }
    Ok(Some(state))
}

fn read_approval(f: &File, id: &str) -> io::Result<Approval> {
    let a: Approval = strict::parse(&bytes(f)?, MAX, 16).map_err(|_| invalid())?;
    if !a.validate() || a.plugin_id != id || a.permissions != ["ui.theme"] {
        return Err(invalid());
    }
    Ok(a)
}

fn write_atomic(path: &Path, value: &impl serde::Serialize, replace: bool) -> io::Result<File> {
    let raw = serde_json::to_vec(value).map_err(|_| invalid())?;
    let mut f = open(&path.with_extension("pending"), READ | WRITE | DELETE, true)?;
    let result = (|| {
        f.write_all(&raw)?;
        f.sync_all()?;
        f.rewind()?;
        if bytes(&f)? != raw {
            return Err(invalid());
        }
        rename(&f, path, replace)
    })();
    if result.is_err() {
        let _ = dispose(&f);
    }
    result.map(|()| f)
}

fn ensure_dir(path: &Path) -> io::Result<File> {
    match fs::create_dir(path) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e),
    }
    pin_list(path)
}

impl Scan {
    fn state(&self) -> PlatformState {
        PlatformState {
            version: 1,
            items: self
                .packages
                .iter()
                .filter(|p| p.theme.is_some() && p.info.enabled)
                .map(|p| Selection {
                    plugin_id: p.info.plugin_id.clone(),
                    digest: p.info.digest.clone(),
                    enabled: true,
                })
                .collect(),
            active_theme_id: self
                .packages
                .iter()
                .find(|p| p.info.active)
                .map(|p| p.info.plugin_id.clone()),
        }
    }
    fn theme(&self) -> Option<ActiveStaticTheme> {
        self.packages
            .iter()
            .find(|p| p.info.active)
            .and_then(|p| p.theme.clone())
    }
    fn load(&mut self, dir: &Path) -> io::Result<()> {
        let Some(pin) = optional_pin(dir)? else {
            return Ok(());
        };
        self._pins.push(pin);
        let state = read_state(&dir.join("platform-state.json"))?;
        let approvals = dir.join("approvals");
        if let Some(pin) = optional_pin(&approvals)? {
            self._pins.push(pin);
            // Validate all existing records before discarding stale approvals.
            // Removing orphan records prevents restored bytes reviving old consent.
            let mut stale = Vec::new();
            for (i, entry) in fs::read_dir(&approvals)?.enumerate() {
                if i >= MAX_PACKAGES {
                    return Err(invalid());
                }
                let entry = entry?;
                let name = entry.file_name().into_string().map_err(|_| invalid())?;
                let id = name
                    .strip_suffix(".json")
                    .filter(|id| plugin_package::identifier(id))
                    .ok_or_else(invalid)?;
                let file = open(&entry.path(), READ, false)?;
                let approval = read_approval(&file, id)?;
                if let Some(p) = self.packages.iter_mut().find(|p| {
                    p.theme.is_some()
                        && p.info.plugin_id == id
                        && p.info.digest == approval.package_digest
                }) {
                    p.info.granted = true;
                } else {
                    drop(file);
                    let file = open(&entry.path(), READ | DELETE, false)?;
                    if read_approval(&file, id)?.package_digest != approval.package_digest {
                        return Err(invalid());
                    }
                    stale.push(file);
                }
            }
            for f in stale {
                dispose(&f)?;
            }
        }
        if let Some(state) = state {
            for p in &mut self.packages {
                let item = &mut p.info;
                item.enabled = item.granted
                    && state.active_theme_id.as_ref() == Some(&item.plugin_id)
                    && state.items.iter().any(|s| {
                        s.enabled && s.plugin_id == item.plugin_id && s.digest == item.digest
                    });
                item.active = item.enabled;
            }
            if self.state() != state {
                self.save(dir)?;
            }
        }
        Ok(())
    }
    fn save(&self, dir: &Path) -> io::Result<()> {
        let _pin = ensure_dir(dir)?;
        let path = dir.join("platform-state.json");
        let replace = read_state(&path)?.is_some();
        write_atomic(&path, &self.state(), replace).map(drop)
    }
    fn apply(&mut self, dir: &Path, op: NativePluginOp) -> io::Result<bool> {
        use NativePluginOp::*;
        let (id, digest) = match &op {
            Inspect { .. } | Refresh { .. } => return Ok(true),
            GrantAndApply {
                plugin_id, digest, ..
            }
            | Revoke {
                plugin_id, digest, ..
            }
            | SetEnabled {
                plugin_id, digest, ..
            } => (plugin_id, digest),
        };
        let Some(index) = self
            .packages
            .iter()
            .position(|p| p.theme.is_some() && &p.info.plugin_id == id && &p.info.digest == digest)
        else {
            return Ok(false);
        };
        let item = &mut self.packages[index].info;
        let _pin = ensure_dir(dir)?;
        let approvals = dir.join("approvals");
        let path = approvals.join(format!("{id}.json"));
        let mut new_approval = None;
        let mut prior_approval = None;
        match op {
            GrantAndApply { .. } if !item.granted => {
                self._pins.push(ensure_dir(&approvals)?);
                let record = Approval {
                    version: 1,
                    plugin_id: id.clone(),
                    package_digest: digest.clone(),
                    permissions: vec!["ui.theme".into()],
                };
                // Hold the exact newly created file until selection commits, so a failed
                // write can roll back consent without reopening a mutable pathname.
                new_approval = Some(write_atomic(&path, &record, false)?);
                item.granted = true;
            }
            SetEnabled { enabled: true, .. } if item.granted && !item.active => {
                let f = open(&path, READ, false)?;
                if &read_approval(&f, id)?.package_digest != digest {
                    return Ok(false);
                }
                prior_approval = Some(f);
            }
            SetEnabled { enabled: false, .. } if item.active => {
                item.enabled = false;
                item.active = false;
                self.save(dir)?;
                return Ok(true);
            }
            Revoke { .. } if item.granted => {
                let f = open(&path, READ | DELETE, false)?;
                if &read_approval(&f, id)?.package_digest != digest {
                    return Ok(false);
                }
                dispose(&f)?;
                item.granted = false;
                item.enabled = false;
                item.active = false;
                self.save(dir)?;
                return Ok(true);
            }
            _ => return Ok(false),
        }
        for (i, p) in self.packages.iter_mut().enumerate() {
            p.info.enabled = i == index;
            p.info.active = i == index;
        }
        if let Err(error) = self.save(dir) {
            if let Some(file) = new_approval {
                dispose(&file)?;
            }
            return Err(error);
        }
        drop(prior_approval);
        Ok(true)
    }
}

impl Store {
    pub fn persisted_active_theme(&self) -> Option<ActiveStaticTheme> {
        if self.sealed {
            return None;
        }
        let root = self.data.parent()?;
        let mut result = scan(root).ok()?;
        result.load(&root.join("native-plugins")).ok()?;
        result.theme()
    }
    pub(crate) fn native_plugins(&mut self, op: NativePluginOp) -> NativePluginState {
        if self.sealed {
            return NativePluginState::Busy;
        }
        let revision = op.revision();
        let Some(root) = self.data.parent() else {
            return NativePluginState::Failed;
        };
        let dir = root.join("native-plugins");
        let Ok(mut result) = scan(root) else {
            return NativePluginState::Failed;
        };
        if result.load(&dir).is_err() {
            return NativePluginState::Failed;
        }
        match result.apply(&dir, op) {
            Ok(true) => NativePluginState::Info {
                revision,
                active_theme: result.theme(),
                items: result.packages.into_iter().map(|p| p.info).collect(),
                rejected: result.rejected,
                duplicates: result.duplicates,
            },
            Ok(false) => NativePluginState::Stale,
            Err(_) => NativePluginState::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::exercise;
    use super::*;
    use openme_protocol::Revision;
    use NativePluginOp::*;

    #[test]
    fn q70_sha256_vectors_and_padding() {
        for (bytes, expected) in [
            (
                vec![],
                "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855",
            ),
            (
                b"abc".to_vec(),
                "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD",
            ),
            (
                vec![b'a'; 55],
                "9F4390F8D30C2DD92EC9F095B65E2B9AE9B0A925A5258E241C9F1E910F734318",
            ),
            (
                vec![b'a'; 56],
                "B35439A4AC6F0948B6D6F9E3C6AF0F5F590CE20F1BDE7090EF7970686EC6738A",
            ),
            (
                vec![b'a'; 64],
                "FFE054FE7AE0CB6DC65C3AF9B61D5209F439851DB43D0BA5997337DF154668EB",
            ),
            (
                vec![b'a'; 1000],
                "41EDECE42D63E8D9BF515A9BA6932E1C20CBC9F5A5D134645ADB5DB1B9737EA3",
            ),
            (
                vec![b'a'; 1000000],
                "CDC76E5C9914FB9281A1C7E284D73E67F1809A48A497200E046D39CCC7112CD0",
            ),
        ] {
            let mut state = Sha256State::new();
            for block in bytes.chunks(13) {
                state.update(block);
            }
            assert_eq!(hex_hash(state), expected);
        }
    }
    fn package(root: &Path, dir: &str, id: &str) -> PathBuf {
        let path = root.join("plugins").join(dir);
        fs::create_dir(&path).unwrap();
        let manifest = json!({"apiMajor":1,"id":id,"version":"1.0","name":id,
            "permissions":["ui.theme"],"background":false,"entryAssembly":"","entryType":"",
            "platform":{"schemaVersion":1,"runtime":"static","requiredCapabilities":["ui.theme"],"optionalCapabilities":[],
            "contributions":{"theme":[{"surface":"main","mode":"light","token":"border","value":"123456"}]}}});
        fs::write(path.join("plugin.json"), manifest.to_string()).unwrap();
        path
    }
    fn info(store: &mut Store, op: NativePluginOp) -> Vec<NativePluginInfo> {
        let state = store.native_plugins(op);
        let NativePluginState::Info {
            items,
            active_theme,
            ..
        } = state
        else {
            panic!("{state:?}")
        };
        assert_eq!(
            items.iter().filter(|p| p.active).count(),
            usize::from(active_theme.is_some())
        );
        items
    }
    #[test]
    fn q70_persistence_switch_disable_revoke_and_mutation() {
        exercise(|root, _| {
            let a = package(root, "a", "a");
            let b = package(root, "b", "b");
            let mut store = Store::open(root).unwrap();
            let revision = Revision(1);
            let initial = info(&mut store, Inspect { revision });
            assert_eq!(initial.len(), 2);
            let toggle = |i: usize, enabled| SetEnabled {
                revision,
                plugin_id: initial[i].plugin_id.clone(),
                digest: initial[i].digest.clone(),
                enabled,
            };
            let approve = |i: usize| GrantAndApply {
                revision,
                plugin_id: initial[i].plugin_id.clone(),
                digest: initial[i].digest.clone(),
            };
            assert_eq!(
                store.native_plugins(toggle(0, true)),
                NativePluginState::Stale
            );
            let dir = root.join("native-plugins");
            fs::create_dir_all(&dir).unwrap();
            let pending = dir.join("platform-state.pending");
            fs::write(&pending, b"busy").unwrap();
            assert_eq!(store.native_plugins(approve(0)), NativePluginState::Failed);
            assert!(!dir.join("approvals/a.json").exists());
            fs::remove_file(pending).unwrap();
            for i in 0..2 {
                let rows = info(&mut store, approve(i));
                assert!(rows[i].active && rows[i].enabled && rows[i].granted);
                assert!(!rows[1 - i].active && !rows[1 - i].enabled);
                drop(store);
                store = Store::open(root).unwrap();
                assert_eq!(
                    store.persisted_active_theme().unwrap().plugin_id,
                    initial[i].plugin_id
                );
            }
            assert_eq!(
                store.native_plugins(toggle(0, false)),
                NativePluginState::Stale
            );
            let rows = info(&mut store, toggle(1, false));
            assert!(rows[1].granted && !rows[1].enabled && !rows[1].active);
            assert!(store.persisted_active_theme().is_none());
            assert!(info(&mut store, toggle(1, true))[1].active);
            let path = b.join("plugin.json");
            let raw = fs::read(&path).unwrap();
            fs::write(&path, [raw.as_slice(), b" "].concat()).unwrap();
            assert!(!info(&mut store, Refresh { revision })[1].granted);
            fs::write(&path, raw).unwrap();
            assert!(!info(&mut store, Refresh { revision })[1].granted);
            assert!(store.persisted_active_theme().is_none());
            assert_eq!(
                store.native_plugins(toggle(1, true)),
                NativePluginState::Stale
            );
            assert!(info(&mut store, toggle(0, true))[0].active);
            let rows = info(
                &mut store,
                Revoke {
                    revision,
                    plugin_id: "a".into(),
                    digest: initial[0].digest.clone(),
                },
            );
            assert!(!rows[0].granted && !rows[0].enabled);
            assert!(store.persisted_active_theme().is_none());
            assert_eq!(
                store.native_plugins(toggle(0, true)),
                NativePluginState::Stale
            );
            store.sealed = true;
            assert_eq!(
                store.native_plugins(Inspect { revision }),
                NativePluginState::Busy
            );
            drop(store);
            for dir in [a, b, root.join("native-plugins")] {
                fs::remove_dir_all(dir).unwrap();
            }
        });
    }
    #[test]
    fn q70_unknown_records_are_read_only_before_grant() {
        exercise(|root, _| {
            let a = package(root, "a", "a");
            let dir = root.join("native-plugins");
            fs::create_dir(&dir).unwrap();
            let approvals = dir.join("approvals");
            fs::create_dir(&approvals).unwrap();
            let mut store = Store::open(root).unwrap();
            let revision = Revision(1);
            let item = info(&mut store, Inspect { revision }).remove(0);
            let state = dir.join("platform-state.json");
            let approval = approvals.join("a.json");
            for path in [&state, &approval] {
                for data in [
                    r#"{"version":2,"items":[],"active_theme_id":null}"#,
                    r#"{"version":1,"version":2}"#,
                ] {
                    fs::write(path, data).unwrap();
                    assert_eq!(
                        store.native_plugins(GrantAndApply {
                            revision,
                            plugin_id: "a".into(),
                            digest: item.digest.clone()
                        }),
                        NativePluginState::Failed
                    );
                    assert_eq!(fs::read_to_string(path).unwrap(), data);
                    fs::remove_file(path).unwrap();
                    assert!(!state.exists() && !approval.exists());
                }
            }
            fs::remove_dir_all(dir).unwrap();
            fs::remove_dir_all(a).unwrap();
        });
    }
    #[test]
    fn q70_ntfs_classification_duplicates_errors_and_quota() {
        exercise(|root, _| {
            let plugins = root.join("plugins");
            let a = package(root, "a", "theme");
            let b = package(root, "b", "theme");
            let c = package(root, "c", "code");
            fs::write(c.join("test.dll"), b"never loaded").unwrap();
            let d = package(root, "d", "d");
            fs::write(d.join("unknown.txt"), b"private").unwrap();
            let e = package(root, "e", "e");
            fs::hard_link(a.join("plugin.json"), e.join("link.dll")).unwrap();
            assert!(inspect_package(&e).is_err());
            fs::remove_file(e.join("link.dll")).unwrap();
            std::os::windows::fs::symlink_file(a.join("plugin.json"), e.join("link.dll")).unwrap();
            let link = plugins.join("link");
            std::os::windows::fs::symlink_dir(&a, &link).unwrap();
            let mut store = Store::open(root).unwrap();
            let revision = Revision(1);
            let NativePluginState::Info {
                items,
                rejected,
                duplicates,
                ..
            } = store.native_plugins(Inspect { revision })
            else {
                panic!()
            };
            assert_eq!((items.len(), rejected, duplicates), (1, 3, 2));
            assert_eq!(items[0].class, PluginPackageClass::CodePackage);
            assert_eq!(
                store.native_plugins(GrantAndApply {
                    revision,
                    plugin_id: "code".into(),
                    digest: items[0].digest.clone()
                }),
                NativePluginState::Stale
            );
            fs::remove_dir(&link).unwrap();
            fs::remove_file(e.join("link.dll")).unwrap();
            fs::write(e.join("plugin.json"), vec![b' '; MAX_MANIFEST + 1]).unwrap();
            assert!(inspect_package(&e).is_err());
            for dir in [a, b, c, d, e] {
                fs::remove_dir_all(dir).unwrap();
            }
            for i in 0..=MAX_PACKAGES {
                fs::create_dir(plugins.join(i.to_string())).unwrap();
            }
            assert!(scan(root).is_err());
            for i in 0..=MAX_PACKAGES {
                fs::remove_dir(plugins.join(i.to_string())).unwrap();
            }
        });
    }

    mod bench {
        use super::*;
        use std::time::Instant;

        // Require a missing, fixed leaf under an ordinary build run. Never clean
        // the supplied parent, an existing leaf, or a directory reached by alias.
        struct Fresh {
            path: PathBuf,
            pin: Option<File>,
        }
        impl Fresh {
            fn create(path: PathBuf) -> Self {
                fs::create_dir(&path).unwrap();
                let pin = pin_list(&path).unwrap();
                assert!(fs::read_dir(&path).unwrap().next().is_none());
                Self {
                    path,
                    pin: Some(pin),
                }
            }
        }
        impl Drop for Fresh {
            fn drop(&mut self) {
                // Keep the fresh directory pinned until its contents are gone.
                let removed = (|| -> io::Result<()> {
                    for entry in fs::read_dir(&self.path)? {
                        let entry = entry?;
                        if entry.file_type()?.is_dir() {
                            fs::remove_dir_all(entry.path())?;
                        } else {
                            fs::remove_file(entry.path())?;
                        }
                    }
                    drop(self.pin.take());
                    fs::remove_dir(&self.path)
                })();
                if !std::thread::panicking() {
                    removed.unwrap();
                    assert_eq!(
                        self.path.symlink_metadata().unwrap_err().kind(),
                        io::ErrorKind::NotFound
                    );
                }
            }
        }

        // The first sample is process-local, not proof of a cold filesystem cache.
        #[derive(Default)]
        struct Timings(BTreeMap<String, Vec<u64>>);
        impl Timings {
            fn time<T>(&mut self, key: &str, f: impl FnOnce() -> T) -> T {
                let start = Instant::now();
                let result = f();
                let ns = start.elapsed().as_nanos() as u64;
                self.0.entry(key.into()).or_default().push(ns);
                result
            }
            fn report(self, case: &str, input: Value) {
                let mut series = BTreeMap::new();
                for (name, raw) in self.0 {
                    let mut warm = raw[1..].to_vec();
                    warm.sort_unstable();
                    let n = warm.len();
                    let summary = if n >= 20 {
                        json!({"median":(warm[(n-1)/2]+warm[n/2])/2,"p95":warm[(95*n).div_ceil(100)-1],"max":warm[n-1]})
                    } else {
                        Value::Null
                    };
                    series.insert(
                        name,
                        json!({"first_ns":raw[0],"warm_n":n,"warm_ns":summary,"raw_ns":raw}),
                    );
                }
                println!(
                    "\n{}",
                    json!({"suite":"h4","case":case,"input":input,"series":series,
                    "proxy":"store.* wall time on the calling thread, no runtime or IPC",
                    "cache":"first invocation per series, OS cache not flushed"})
                );
            }
        }

        // Run independent complete cycles for production calls and phase timings.
        // The latter retain a single Scan and its original pins per operation.
        struct Trial<'a> {
            root: &'a Path,
            store: Store,
            times: Timings,
            count: usize,
            code: bool,
        }
        impl Trial<'_> {
            fn invoke(
                &mut self,
                phase: bool,
                name: &str,
                op: NativePluginOp,
            ) -> Option<NativePluginInfo> {
                let items = if phase {
                    let dir = self.root.join("native-plugins");
                    let mut scan = self
                        .times
                        .time(&format!("scan.{name}"), || scan(self.root))
                        .unwrap();
                    assert_eq!((scan.rejected, scan.duplicates), (0, 0));
                    self.times
                        .time(&format!("load.{name}"), || scan.load(&dir))
                        .unwrap();
                    assert!(self
                        .times
                        .time(&format!("apply.{name}"), || scan.apply(&dir, op))
                        .unwrap());
                    scan.packages.into_iter().map(|p| p.info).collect()
                } else {
                    let result = self
                        .times
                        .time(&format!("store.{name}"), || self.store.native_plugins(op));
                    let NativePluginState::Info {
                        items,
                        rejected: 0,
                        duplicates: 0,
                        active_theme,
                        ..
                    } = result
                    else {
                        panic!("{name}: {result:?}")
                    };
                    assert_eq!(
                        active_theme.as_ref().map(|t| (&t.plugin_id, &t.digest)),
                        items
                            .iter()
                            .find(|i| i.active)
                            .map(|i| (&i.plugin_id, &i.digest))
                    );
                    items
                };
                assert_eq!(items.len(), self.count);
                let class = if self.code {
                    PluginPackageClass::CodePackage
                } else {
                    PluginPackageClass::StaticTheme
                };
                assert!(items.iter().all(|i| i.class == class));
                items.into_iter().next()
            }
            fn cycle(&mut self, phase: bool) {
                let revision = Revision(1);
                if !phase && !self.code {
                    assert!(self
                        .times
                        .time("store.startup", || self.store.persisted_active_theme())
                        .is_none());
                }
                let item = self.invoke(phase, "inspect", Inspect { revision });
                if let Some(p) = item.filter(|_| !self.code) {
                    assert!(!p.granted && !p.active);
                    let grant = GrantAndApply {
                        revision,
                        plugin_id: p.plugin_id.clone(),
                        digest: p.digest.clone(),
                    };
                    assert!(self.invoke(phase, "grant", grant).unwrap().active);
                    if !phase {
                        let theme = self
                            .times
                            .time("store.restore", || self.store.persisted_active_theme())
                            .unwrap();
                        assert_eq!((&theme.plugin_id, &theme.digest), (&p.plugin_id, &p.digest));
                    }
                    for enabled in [false, true] {
                        let toggle = SetEnabled {
                            revision,
                            plugin_id: p.plugin_id.clone(),
                            digest: p.digest.clone(),
                            enabled,
                        };
                        let row = self
                            .invoke(phase, if enabled { "enable" } else { "disable" }, toggle)
                            .unwrap();
                        assert!(row.granted && row.enabled == enabled && row.active == enabled);
                    }
                    let revoke = Revoke {
                        revision,
                        plugin_id: p.plugin_id,
                        digest: p.digest,
                    };
                    assert!(!self.invoke(phase, "revoke", revoke).unwrap().granted);
                }
                if !self.code {
                    assert!(self
                        .invoke(phase, "refresh", Refresh { revision })
                        .is_none_or(|p| !p.granted && !p.active));
                }
            }
        }

        // Payloads are ordinary inert files. Even a single such file disqualifies
        // this package from the static-theme grant and startup restoration paths.
        fn fill(dir: &Path, files: usize, total: usize) {
            let mut left = total - fs::metadata(dir.join("plugin.json")).unwrap().len() as usize;
            let zero = [0u8; 65536];
            for i in 1..files {
                let mut f = File::create_new(dir.join(format!("part{i}.dll"))).unwrap();
                let mut size = left / (files - i);
                left -= size;
                while size > 0 {
                    let n = size.min(zero.len());
                    f.write_all(&zero[..n]).unwrap();
                    size -= n;
                }
            }
            assert_eq!(left, 0);
        }

        fn setup(parent: &Path, case: &str) -> Fresh {
            println!("\n{}", json!({"suite":"h4","event":"prepare","case":case}));
            let dir = Fresh::create(parent.join(case));
            for sub in ["data", "maintenance", "plugins"] {
                fs::create_dir(dir.path.join(sub)).unwrap();
            }
            dir
        }

        fn sampling(case: &str, rounds: usize) {
            println!(
                "{}",
                json!({"suite":"h4","event":"measure","case":case,"rounds":rounds})
            );
        }

        fn measure(parent: &Path, count: usize, files: usize, size: usize, rounds: usize) {
            let case = format!("packages-{count}-files-{files}-bytes-{size}");
            let dir = setup(parent, &case);
            let root = &dir.path;
            let mut bytes = 0;
            for i in 0..count {
                let id = format!("theme{i}");
                let path = package(root, &id, &id);
                if files > 1 {
                    fill(&path, files, size);
                    bytes += size;
                } else {
                    bytes += fs::metadata(path.join("plugin.json")).unwrap().len() as usize;
                }
            }
            let mut trial = Trial {
                root,
                store: Store::open(root).unwrap(),
                times: Timings::default(),
                count,
                code: files > 1,
            };
            sampling(&case, rounds);
            for _ in 0..rounds {
                trial.cycle(false);
                trial.cycle(true);
            }
            drop(trial.store);
            trial.times.report(
                &case,
                json!({"class":if files>1 {"CodePackage"} else {"StaticTheme"},
                "packages":count,"files":files*count,"bytes":bytes,"rejected":0,"duplicates":0}),
            );
        }

        fn boundaries(parent: &Path, rounds: usize) {
            let revision = Revision(1);
            for case in [
                "entries129",
                "files65",
                "bytes_over",
                "manifest_over",
                "duplicate",
                "invalid_json",
            ] {
                let dir = setup(parent, case);
                let root = &dir.path;
                let mut store = Store::open(root).unwrap();
                let path = package(root, "a", "theme");
                let manifest = path.join("plugin.json");
                let len = fs::metadata(&manifest).unwrap().len() as usize;
                let (entries, files, bytes) = match case {
                    "entries129" => {
                        for i in 0..128 {
                            fs::create_dir(root.join("plugins").join(i.to_string())).unwrap();
                        }
                        (129, 1, len)
                    }
                    "files65" => {
                        fill(&path, 65, 65536);
                        (1, 65, 65536)
                    }
                    "bytes_over" => {
                        fill(&path, 2, MAX_BYTES + 1);
                        (1, 2, MAX_BYTES + 1)
                    }
                    "manifest_over" => {
                        let mut raw = fs::read(&manifest).unwrap();
                        raw.resize(MAX_MANIFEST + 1, b' ');
                        fs::write(manifest, raw).unwrap();
                        (1, 1, MAX_MANIFEST + 1)
                    }
                    "duplicate" => {
                        package(root, "b", "theme");
                        (2, 2, 2 * len)
                    }
                    "invalid_json" => {
                        fs::write(manifest, b"{").unwrap();
                        (1, 1, 1)
                    }
                    _ => unreachable!(),
                };
                let mut times = Timings::default();
                let failed = case == "entries129";
                let (bad, dupes) = if case == "duplicate" { (0, 2) } else { (1, 0) };
                sampling(case, rounds);
                for _ in 0..rounds {
                    let result = times.time("store.inspect", || {
                        store.native_plugins(Inspect { revision })
                    });
                    let scan = times.time("scan.inspect", || scan(root));
                    if failed {
                        assert_eq!(result, NativePluginState::Failed);
                        assert!(scan.is_err());
                    } else {
                        let NativePluginState::Info {
                            items,
                            rejected,
                            duplicates,
                            active_theme,
                            ..
                        } = result
                        else {
                            panic!("{case}")
                        };
                        assert!(items.is_empty() && active_theme.is_none());
                        assert_eq!((rejected, duplicates), (bad, dupes));
                        let mut scan = scan.unwrap();
                        let state = root.join("native-plugins");
                        times.time("load.inspect", || scan.load(&state)).unwrap();
                        assert!(times
                            .time("apply.inspect", || scan.apply(&state, Inspect { revision }))
                            .unwrap());
                        assert_eq!(
                            (scan.packages.len(), scan.rejected, scan.duplicates),
                            (0, bad, dupes)
                        );
                    }
                }
                times.report(case, json!({
                    "entries":entries, "files":files, "bytes":bytes, "packages":0,
                    "rejected":(!failed).then_some(bad), "duplicates":(!failed).then_some(dupes),
                    "failed":failed
                }));
            }
            let dir = setup(parent, "changed");
            let path = package(&dir.path, "a", "theme").join("plugin.json");
            let raw = fs::read(&path).unwrap();
            let mut store = Store::open(&dir.path).unwrap();
            let mut times = Timings::default();
            sampling("changed", rounds);
            for _ in 0..rounds {
                fs::write(&path, &raw).unwrap();
                let row = info(&mut store, Inspect { revision }).pop().unwrap();
                assert!(!row.granted);
                let grant = GrantAndApply {
                    revision,
                    plugin_id: row.plugin_id,
                    digest: row.digest,
                };
                assert!(info(&mut store, grant.clone())[0].active);
                fs::write(&path, [raw.as_slice(), b" "].concat()).unwrap();
                assert_eq!(
                    times.time("store.stale", || store.native_plugins(grant)),
                    NativePluginState::Stale
                );
                assert!(!dir
                    .path
                    .join("native-plugins/approvals/theme.json")
                    .exists());
                assert!(!info(&mut store, Refresh { revision })[0].granted);
            }
            times.report(
                "changed",
                json!({
                    "packages":1, "files":1, "bytes":raw.len()+1,
                    "rejected":0, "duplicates":0, "stale":true
                }),
            );
        }

        #[test]
        #[ignore = "requires OPENME_H4_BENCH_DIR pointing to a missing h4-bench leaf"]
        fn h4_plugin_scan() {
            let path =
                PathBuf::from(std::env::var_os("OPENME_H4_BENCH_DIR").expect("missing bench path"));
            let base = openme_protocol::isolation::root().unwrap();
            let run = path.parent().unwrap();
            let id = run.file_name().unwrap().to_str().unwrap();
            assert!(
                id.len() == 32
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            );
            let expected = base.join(id).join("h4-bench");
            assert_eq!(
                path.as_os_str(),
                expected.to_str().unwrap().strip_prefix(r"\\?\").unwrap()
            );
            let _pins: Vec<_> = run.ancestors().map(|p| pin(p).unwrap()).collect();
            assert_eq!(run.canonicalize().unwrap(), base.join(id));
            let dir = Fresh::create(path);
            let root = &dir.path;
            let heavy = std::env::var("OPENME_H4_HEAVY").as_deref() == Ok("1");
            let smoke = std::env::var("OPENME_H4_SMOKE").as_deref() == Ok("1");
            assert!(!(heavy && smoke));
            println!(
                "\n{}",
                json!({"suite":"h4","pid":std::process::id(),"heavy":heavy,"smoke":smoke,"event":"start"})
            );
            if smoke {
                measure(root, 0, 1, 0, 21);
                measure(root, 1, 1, 0, 1);
                measure(root, 1, 64, 65536, 1);
                boundaries(root, 1);
            } else {
                // Leave the external sampler a baseline window outside timed calls.
                std::thread::sleep(std::time::Duration::from_millis(250));
                for count in [0, 1, 16, 64, 128] {
                    measure(root, count, 1, 0, 21);
                }
                for files in [2, 64] {
                    for size in [64 << 10, 1 << 20, MAX_BYTES] {
                        measure(root, 1, files, size, 21);
                    }
                }
                boundaries(root, 21);
                measure(root, 8, 2, MAX_BYTES, 3);
                if heavy {
                    for count in [32, 64] {
                        measure(root, count, 2, MAX_BYTES, 3);
                    }
                }
            }
            drop(dir);
            println!("{}", json!({"suite":"h4","event":"clean"}));
            if !smoke {
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        }
    }
}

#[cfg(test)]
pub(super) fn corpus_hash(bytes: &[u8]) -> String {
    hash(bytes)
}
