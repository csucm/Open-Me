//! Local Contract 1 identity checks, outside the transport codec and hardware owner.
//! Installation/composition verifies the entire immutable inventory. Runtime checks
//! manifests and execution inputs; resources and mutable data have different owners.
use super::{crypto, platform};
use crate::transport_contract;
use serde::{de::DeserializeOwned, Deserialize};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[cfg(not(feature = "visual-boundary1"))]
const LOCK: &str = include_str!("../../../../contracts/transport/input-lock.json");
#[cfg(feature = "visual-boundary1")]
const LOCK: &str = include_str!("../../../../contracts/transport/input-lock.visual-boundary1.motion-rates.json");
const VISUAL_PROFILE: &str = "V15VisualBoundary1";
// Frozen external Readonly384b native input, only admitted by the new profile.
const READONLY_LEAVES: &[(&str, u64, &str, &str)] = &[
    ("ui-readonly/openrevo_native_bridge.dll", 365056, "11b0ea06c435bbc1fe4b04d00f89554a30bb1c3e7b14e4062b047d18e88f6808", "native-library"),
    ("ui-readonly/projection-contract-manifest.json", 385, "59602461c17783dc8e051e7392c1b6135676108a54b9d994fa9b22b39c0b5fd9", "resource"),
    ("ui-readonly/sensor-contract-manifest.json", 946, "459096f165e352d2521b972b90c8e4d221092516b2b4ae6939cd41e8439b05d9", "resource"),
];
// Metadata only: never used as a payload, resource, log or wire frame limit.
const MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
const CORE_ROLES: &[&str] = &[
    "resident-executable", "bridge-library", "contracts-assembly", "tools-executable",
    "tools-assembly", "managed-library", "worker-executable", "worker-assembly",
    "launcher-executable", "launcher-assembly", "task-entry", "runtime-config",
    "dependency-config", "branding", "license",
];
const UI_ROLES: &[&str] = &[
    "full-executable", "full-assembly", "mini-executable", "frontend-assembly",
    "contracts-assembly", "managed-library", "native-library", "runtime-config",
    "dependency-config", "resource", "branding", "license",
];
const JIT_ROLES: &[&str] = &[
    "full-assembly", "frontend-assembly", "contracts-assembly", "runtime-config", "dependency-config",
];
const MUTABLE_DIRS: &[&str] = &["plugins", "data", "maintenance", "resident-data", "resident-storage"];
const MUTABLE_LEAVES: &[&str] = &[
    "resident-data.location.json", "data.location.json", "data.location.json.committed", "launch-owner.sid",
];

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Contract {
    assembly_name: String,
    namespace: String,
    profile: String,
    device_protocol: i32,
    frontend_contract: i32,
    schema_sha256: String,
    generator_sha256: String,
    artifact_sha256: String,
    input_manifest_sha256: String,
    target_framework: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Build {
    source_manifest_sha256: String,
    compilation_manifest_sha256: String,
    dependency_manifest_sha256: String,
    verification_manifest_sha256: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    bytes: u64,
    sha256: String,
    role: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Core {
    format_version: u32,
    component: String,
    input_id: String,
    public_version: String,
    internal_version: String,
    contract: Contract,
    build: Build,
    files: Vec<Entry>,
}

#[derive(Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Kind { Jit, Aot }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Role {
    runtime_kind: Kind,
    executable: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Roles { full: Role, mini: Role }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ui {
    format_version: u32,
    component: String,
    input_id: String,
    public_version: String,
    internal_version: String,
    variant: String,
    required_contract: Contract,
    frontend_assembly_name: String,
    roles: Roles,
    build: Build,
    files: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Component {
    component: String,
    path: String,
    bytes: u64,
    sha256: String,
    input_id: String,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Mapped {
    path: String,
    bytes: u64,
    sha256: String,
    role: String,
    source_component: String,
    source_path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Composition {
    format_version: u32,
    component: String,
    input_id: String,
    public_version: String,
    variant: String,
    contract: Contract,
    components: Vec<Component>,
    files: Vec<Mapped>,
}

// The Windows ordinal comparator avoids Unicode case-fold expansions and locale
// rules. Keys only contain validated, nonempty UTF-16 paths, far below i32::MAX.
#[derive(Eq)]
struct Key(Vec<u16>);
#[link(name = "kernel32")]
extern "system" {
    fn CompareStringOrdinal(a: *const u16, a_len: i32, b: *const u16, b_len: i32, ignore_case: i32) -> i32;
}
impl Key {
    fn new(value: &str) -> Self { Self(value.encode_utf16().collect()) }
}
impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        match unsafe { CompareStringOrdinal(self.0.as_ptr(), self.0.len() as i32, other.0.as_ptr(), other.0.len() as i32, 1) } {
            1 => Ordering::Less,
            2 => Ordering::Equal,
            3 => Ordering::Greater,
            _ => unreachable!("validated UTF-16 ordinal comparison"),
        }
    }
}
impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
}
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool { self.cmp(other) == Ordering::Equal }
}

pub(super) struct Payload {
    base: PathBuf,
    full: Role,
    mini: Role,
    full_inputs: Vec<Entry>,
    mini_inputs: Vec<Entry>,
}

impl Payload {
    pub(super) fn load(base: &Path) -> Result<Self, String> {
        platform::validate_directory(base)?;
        let (core_bytes, core): (_, Core) = read_manifest(base, "core-manifest.json")?;
        let (ui_bytes, ui): (_, Ui) = read_manifest(base, "ui-payload-manifest.json")?;
        let (_, composition): (_, Composition) = read_manifest(base, "composition-manifest.json")?;
        let expected: Contract = serde_json::from_str(LOCK).map_err(|e| e.to_string())?;
        require(expected.device_protocol == transport_contract::REVISION
            && expected.frontend_contract == transport_contract::FRONTEND_CONTRACT
            && expected.profile == transport_contract::TRANSPORT_PROFILE
            && expected.schema_sha256 == transport_contract::TRANSPORT_SCHEMA_DIGEST
            && expected.generator_sha256 == transport_contract::TRANSPORT_GENERATOR_DIGEST,
            "编译契约锁与同源声明不一致")?;
        require(core.format_version == 1 && ui.format_version == 1 && composition.format_version == 1
            && core.component == "core" && ui.component == "ui" && composition.component == "composition",
            "组合清单格式或角色无效")?;
        require(core.contract == expected && ui.required_contract == expected && composition.contract == expected,
            "组合的契约输入不一致")?;
        require(!core.input_id.is_empty() && !ui.input_id.is_empty() && !composition.input_id.is_empty(), "缺少输入身份")?;
        require(core.public_version == env!("OPENREVO_PUBLIC_VERSION")
            && core.internal_version == env!("OPENREVO_INTERNAL_VERSION")
            && ui.public_version == core.public_version && composition.public_version == core.public_version,
            "Core与UI版本未按组件配对")?;
        require(version(&ui.internal_version) && version(&core.internal_version) && version(&core.public_version), "版本格式无效")?;
        require(ui.frontend_assembly_name == "OpenRevo.Frontend" && composition.variant == ui.variant,
            "前端声明或变体不一致")?;
        validate_build(&core.build)?;
        validate_build(&ui.build)?;
        let visual = expected.profile == VISUAL_PROFILE;
        validate_files(&core.files, CORE_ROLES, false, visual)?;
        validate_files(&ui.files, UI_ROLES, true, visual)?;
        if visual {
            for &(path, bytes, hash, role) in READONLY_LEAVES {
                let file = required(&ui.files, path, role)?;
                require(file.bytes == bytes && file.sha256 == hash, "只读共享输入身份不一致")?;
                verify(base, file, None)?;
            }
        }
        validate_roles(&ui, &expected)?;
        validate_composition(&composition, &core, &ui, &core_bytes, &ui_bytes)?;
        for (path, role) in [
            ("RevoCore.exe", "resident-executable"),
            ("openrevo_native_bridge.dll", "bridge-library"),
            ("OpenRevo.ResidentContracts.dll", "contracts-assembly"),
            ("OpenRevo.Tools.exe", "tools-executable"), ("OpenRevo.Tools.dll", "tools-assembly"),
            ("OpenRevo.Core.dll", "managed-library"),
            ("PluginWorker/OpenRevo.PluginWorker.exe", "worker-executable"),
            ("PluginWorker/OpenRevo.PluginWorker.dll", "worker-assembly"),
            ("PluginWorker/OpenRevo.PluginSdk.dll", "managed-library"),
            ("OpenRevo.Start.exe", "launcher-executable"), ("OpenRevo.Start.dll", "launcher-assembly"),
            ("OpenRevo.TaskEntry.exe", "task-entry"),
            ("OpenRevo.Tools.deps.json", "dependency-config"), ("OpenRevo.Tools.runtimeconfig.json", "runtime-config"),
            ("PluginWorker/OpenRevo.PluginWorker.deps.json", "dependency-config"),
            ("PluginWorker/OpenRevo.PluginWorker.runtimeconfig.json", "runtime-config"),
            ("OpenRevo.Start.deps.json", "dependency-config"), ("OpenRevo.Start.runtimeconfig.json", "runtime-config"),
        ] { required(&core.files, path, role)?; }
        require(core.files.iter().filter(|f| f.role == "contracts-assembly").count() == 1
            && required(&core.files, "OpenRevo.ResidentContracts.dll", "contracts-assembly")?.sha256 == expected.artifact_sha256,
            "Core契约程序集身份不一致")?;
        // No hardware owner or Tools process exists yet. Resources are verified by
        // composition/installation; cold start verifies all declared Core code.
        for file in core.files.iter().filter(|f| execution_input(f)) { verify(base, file, None)?; }
        // Both launch/reuse closures include the shared descriptors even though
        // ordinary resources remain composition-owned under the old profile.
        let full_inputs = ui.files.iter().filter(|f| panel_input(f, "panel-native/", visual)).cloned().collect();
        let mini_inputs = ui.files.iter().filter(|f| panel_input(f, "panel-mini/", visual)).cloned().collect();
        Ok(Self { base: base.to_path_buf(), full: ui.roles.full, mini: ui.roles.mini, full_inputs, mini_inputs })
    }

    pub(super) fn panel(&self, mini: bool) -> Result<PathBuf, String> {
        let (role, inputs) = if mini { (&self.mini, &self.mini_inputs) } else { (&self.full, &self.full_inputs) };
        for file in inputs { verify(&self.base, file, Some(role.runtime_kind))?; }
        Ok(join_relative(&self.base, &role.executable))
    }
}

fn require(value: bool, message: &str) -> Result<(), String> {
    if value { Ok(()) } else { Err(message.into()) }
}
fn digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn version(value: &str) -> bool {
    let parts: Vec<_> = value.split('.').collect();
    parts.len() == 3 && parts.iter().all(|v| v.parse::<u16>().is_ok_and(|n| n.to_string() == *v))
}
fn validate_build(build: &Build) -> Result<(), String> {
    require([&build.source_manifest_sha256, &build.compilation_manifest_sha256,
        &build.dependency_manifest_sha256, &build.verification_manifest_sha256].iter().all(|s| digest(s)),
        "缺少四份构建证明的完整摘要")
}
fn relative(path: &str) -> Result<(), String> {
    require(!path.is_empty() && !path.starts_with('/') && !path.contains('\\'), "清单路径须为正斜线相对路径")?;
    for part in path.split('/') {
        require(!part.is_empty() && part != "." && part != ".." && !part.ends_with(['.', ' '])
            && !part.chars().any(|c| c <= '\u{1f}' || "<>:\"|?*".contains(c)), "清单路径含非法分量")?;
        let stem = part.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_uppercase();
        require(!matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            && !["COM", "LPT"].iter().any(|p| stem.strip_prefix(p).is_some_and(|v| matches!(v, "1"|"2"|"3"|"4"|"5"|"6"|"7"|"8"|"9"|"¹"|"²"|"³"))),
            "清单路径使用了Windows设备名")?;
    }
    let root = path.split('/').next().unwrap_or("");
    require(!MUTABLE_DIRS.iter().any(|s| Key::new(root) == Key::new(s))
        && !MUTABLE_LEAVES.iter().any(|s| Key::new(root) == Key::new(s)), "固定文件与用户状态区域冲突")
}
fn validate_files(files: &[Entry], roles: &[&str], ui: bool, visual: bool) -> Result<(), String> {
    let mut names = BTreeSet::new();
    let mut directories = BTreeSet::new();
    for file in files {
        relative(&file.path)?;
        let root = file.path.split('/').next().unwrap_or("");
        require(!["core-manifest.json", "ui-payload-manifest.json", "composition-manifest.json"]
            .iter().any(|s| Key::new(root) == Key::new(s)), "普通文件不得占用根清单或其目录")?;
        require(digest(&file.sha256) && roles.contains(&file.role.as_str())
            && !directories.contains(&Key::new(&file.path)) && names.insert(Key::new(&file.path)),
            "清单含非法摘要、角色或大小写路径冲突")?;
        for (index, _) in file.path.match_indices('/') {
            let key = Key::new(&file.path[..index]);
            require(!names.contains(&key), "文件与必要祖先目录冲突")?;
            directories.insert(key);
        }
        let panel = Key::new(root) == Key::new("panel-native") || Key::new(root) == Key::new("panel-mini");
        let shared = Key::new(root) == Key::new("ui-readonly");
        let exact_panel = file.path.starts_with("panel-native/") || file.path.starts_with("panel-mini/");
        require(if ui { exact_panel || (visual && shared) } else { !panel && !shared },
            "Core与UI文件路径归属冲突")?;
        if ui && visual && READONLY_LEAVES.iter().any(|&(path, _, _, _)|
            Key::new(path.rsplit('/').next().unwrap()) == Key::new(file.path.rsplit('/').next().unwrap())) {
            require(shared, "只读native叶不能复制到panel或其他根")?;
        }
        if shared {
            require(READONLY_LEAVES.iter().any(|&(path, bytes, hash, role)|
                file.path == path && file.bytes == bytes && file.sha256 == hash && file.role == role),
                "只读共享根只允许精确原三叶")?;
        }
    }
    if ui && visual {
        for &(path, bytes, hash, role) in READONLY_LEAVES {
            let file = required(files, path, role)?;
            require(file.bytes == bytes && file.sha256 == hash, "只读共享三叶不完整或混版")?;
        }
    }
    Ok(())
}
fn required<'a>(files: &'a [Entry], path: &str, role: &str) -> Result<&'a Entry, String> {
    files.iter().find(|f| f.path == path && f.role == role).ok_or_else(|| format!("清单缺少{role}：{path}"))
}
fn validate_roles(ui: &Ui, expected: &Contract) -> Result<(), String> {
    let full = &ui.roles.full;
    require(full.executable == "panel-native/Open Revo.exe" && ui.roles.mini.executable == "panel-mini/OpenRevo.Mini.Candidate.exe"
        && ui.roles.mini.runtime_kind == Kind::Aot
        && ui.variant == if full.runtime_kind == Kind::Jit { "full-jit+mini-aot" } else { "full-aot+mini-aot" },
        "Full/Mini变体或固定入口不一致")?;
    required(&ui.files, &full.executable, "full-executable")?;
    required(&ui.files, &ui.roles.mini.executable, "mini-executable")?;
    for prefix in ["panel-native/", "panel-mini/"] {
        let mini = prefix == "panel-mini/";
        let files: Vec<_> = ui.files.iter().filter(|f| f.path.starts_with(prefix)).collect();
        require(!files.iter().any(|f| f.role == if mini { "full-executable" } else { "mini-executable" }), "面板入口放错角色目录")?;
        require(files.iter().filter(|f| f.role == if mini { "mini-executable" } else { "full-executable" }).count() == 1,
            "面板入口角色不唯一")?;
        for role in JIT_ROLES {
            let count = files.iter().filter(|f| f.role == *role).count();
            require(count == usize::from(!mini && full.runtime_kind == Kind::Jit), "JIT/AOT声明混合")?;
        }
        if mini || full.runtime_kind == Kind::Aot {
            require(!files.iter().any(|f| f.role == "managed-library"), "AOT目录不得声明托管库")?;
        } else {
            require(required(&ui.files, "panel-native/OpenRevo.ResidentContracts.dll", "contracts-assembly")?.sha256 == expected.artifact_sha256,
                "JIT契约程序集身份不一致")?;
            required(&ui.files, "panel-native/OpenRevo.Frontend.dll", "frontend-assembly")?;
            required(&ui.files, "panel-native/Open Revo.dll", "full-assembly")?;
            required(&ui.files, "panel-native/Open Revo.deps.json", "dependency-config")?;
            required(&ui.files, "panel-native/Open Revo.runtimeconfig.json", "runtime-config")?;
        }
    }
    Ok(())
}
fn validate_composition(c: &Composition, core: &Core, ui: &Ui, cb: &[u8], ub: &[u8]) -> Result<(), String> {
    require(c.components.len() == 2, "组合须有且仅有两个来源")?;
    let mut expected = BTreeMap::new();
    for (component, entries) in [("core", core.files.as_slice()), ("ui", ui.files.as_slice())] {
        for f in entries {
            let mapped = Mapped { path: f.path.clone(), bytes: f.bytes, sha256: f.sha256.clone(), role: f.role.clone(),
                source_component: component.into(), source_path: f.path.clone() };
            require(expected.insert(Key::new(&f.path), mapped).is_none(), "两个来源占用了同一目标路径")?;
        }
    }
    for (name, path, id, bytes) in [("core", "core-manifest.json", &core.input_id, cb), ("ui", "ui-payload-manifest.json", &ui.input_id, ub)] {
        let hash = crypto::bytes(bytes)?.to_ascii_lowercase();
        require(c.components.iter().filter(|v| v.component == name && v.path == path && v.input_id == *id
            && v.bytes == bytes.len() as u64 && v.sha256 == hash).count() == 1, "原组件清单身份不一致")?;
        require(expected.insert(Key::new(path), Mapped { path: path.into(), bytes: bytes.len() as u64, sha256: hash,
            role: "component-manifest".into(), source_component: name.into(), source_path: path.into() }).is_none(), "组件清单与普通文件冲突")?;
    }
    require(c.files.len() == expected.len(), "组合文件集合不完整")?;
    for f in &c.files {
        relative(&f.path)?;
        require(expected.remove(&Key::new(&f.path)).is_some_and(|v| v == *f), "组合不是原清单的精确同路径映射")?;
    }
    require(expected.is_empty(), "组合缺少来源文件")
}
fn join_relative(base: &Path, relative_path: &str) -> PathBuf {
    relative_path.split('/').fold(base.to_path_buf(), |path, part| path.join(part))
}
fn ordinary(base: &Path, relative_path: &str) -> Result<PathBuf, String> {
    relative(relative_path)?;
    let path = join_relative(base, relative_path);
    platform::validate_directory(path.parent().ok_or("文件目录无效")?)?;
    let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    require(meta.is_file() && meta.file_attributes() & 0x400 == 0, "清单文件不是普通文件")?;
    Ok(path)
}
fn read_manifest<T: DeserializeOwned>(base: &Path, name: &str) -> Result<(Vec<u8>, T), String> {
    let path = ordinary(base, name)?;
    let mut bytes = Vec::new();
    File::open(path).map_err(|e| e.to_string())?.take(MANIFEST_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    require(!bytes.is_empty() && bytes.len() as u64 <= MANIFEST_BYTES && !bytes.starts_with(&[0xef, 0xbb, 0xbf])
        && !bytes.contains(&b'\r'), "清单须为限额内无BOM的UTF-8/LF文件")?;
    let value = serde_json::from_slice(&bytes).map_err(|e| format!("清单{name}无效：{e}"))?;
    Ok((bytes, value))
}
fn execution_input(f: &Entry) -> bool {
    !matches!(f.role.as_str(), "resource" | "branding" | "license")
        || f.path.to_ascii_lowercase().ends_with(".exe") || f.path.to_ascii_lowercase().ends_with(".dll")
}
fn panel_input(f: &Entry, prefix: &str, visual: bool) -> bool {
    (f.path.starts_with(prefix) && execution_input(f)) || (visual && f.path.starts_with("ui-readonly/"))
}
fn verify(base: &Path, entry: &Entry, kind: Option<Kind>) -> Result<(), String> {
    let path = ordinary(base, &entry.path)?;
    let mut file = File::open(&path).map_err(|e| e.to_string())?;
    require(file.metadata().map_err(|e| e.to_string())?.len() == entry.bytes, "执行文件长度与清单不一致")?;
    let (hash, bytes) = crypto::reader(&mut file, entry.bytes)?;
    require(bytes == entry.bytes && hash.eq_ignore_ascii_case(&entry.sha256), "执行文件摘要与清单不一致")?;
    if entry.path.starts_with("ui-readonly/") && entry.role == "resource" {
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let mut prefix = [0u8; 2];
        file.read_exact(&mut prefix).map_err(|e| e.to_string())?;
        require(&prefix != b"MZ", "只读descriptor不能伪装为PE资源")?;
    }
    let lower = entry.path.to_ascii_lowercase();
    let executable_role = matches!(entry.role.as_str(), "resident-executable" | "tools-executable" | "worker-executable"
        | "launcher-executable" | "task-entry" | "full-executable" | "mini-executable");
    let entry_assembly = matches!(entry.role.as_str(), "tools-assembly" | "worker-assembly" | "launcher-assembly" | "full-assembly");
    let library_role = matches!(entry.role.as_str(), "bridge-library" | "native-library" | "managed-library"
        | "contracts-assembly" | "frontend-assembly");
    let executable = lower.ends_with(".exe");
    let library = lower.ends_with(".dll");
    if executable_role || entry_assembly || library_role || executable || library {
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let (native, amd64, gui, dll) = pe(&mut file)?;
        let native_role = matches!(entry.role.as_str(), "bridge-library" | "native-library");
        require((executable_role && executable && !dll) || (entry_assembly && library && !dll) || (library_role && library && dll),
            "PE程序与库的角色或扩展名不一致")?;
        require(!entry_assembly || !native, "托管入口程序集不能由原生文件冒充")?;
        require(if executable || native_role || kind == Some(Kind::Aot) { native && amd64 } else { !native }, "执行文件PE形状与角色不一致")?;
        if matches!(entry.role.as_str(), "resident-executable" | "launcher-executable" | "task-entry" | "full-executable" | "mini-executable") {
            require(gui, "面板或启动入口不是Windows GUI程序")?;
        }
    }
    Ok(())
}
fn pe(file: &mut File) -> Result<(bool, bool, bool, bool), String> {
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos).map_err(|e| e.to_string())?;
    require(&dos[..2] == b"MZ", "缺少PE头")?;
    let offset = u32::from_le_bytes(dos[60..64].try_into().unwrap()) as u64;
    file.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut head = [0u8; 24];
    file.read_exact(&mut head).map_err(|e| e.to_string())?;
    require(&head[..4] == b"PE\0\0", "无效PE签名")?;
    let amd64 = u16::from_le_bytes(head[4..6].try_into().unwrap()) == 0x8664;
    let dll = u16::from_le_bytes(head[22..24].try_into().unwrap()) & 0x2000 != 0;
    let size = u16::from_le_bytes(head[20..22].try_into().unwrap()) as usize;
    let mut optional = vec![0u8; size];
    file.read_exact(&mut optional).map_err(|e| e.to_string())?;
    require(size >= 96, "PE可选头截断")?;
    let magic = u16::from_le_bytes(optional[0..2].try_into().unwrap());
    let directory = match magic { 0x10b => 96, 0x20b => 112, _ => return Err("PE格式无效".into()) };
    require(size >= directory, "PE数据目录起点截断")?;
    let directories = u32::from_le_bytes(optional[directory - 4..directory].try_into().unwrap()) as usize;
    require(size >= directory + directories.min(16) * 8, "PE数据目录截断")?;
    let native = if directories < 15 { true } else {
        let clr = directory + 14 * 8;
        optional[clr..clr + 8].iter().all(|b| *b == 0)
    };
    let gui = u16::from_le_bytes(optional[68..70].try_into().unwrap()) == 2;
    Ok((native, amd64 && magic == 0x20b, gui, dll))
}
