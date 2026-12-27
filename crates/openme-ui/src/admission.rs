//! Reject direct launches before initializing COM, graphics or a window.
use crate::pairing::{Group, Pins};
use openme_ipc::{Handle, Image, Result, CORE, UI};
use windows::Win32::System::Diagnostics::ToolHelp::*;
fn parse(args: &[String]) -> Result<(u32, u64)> {
    let mut m = std::collections::BTreeMap::new();
    for arg in args {
        let (k, v) = arg.split_once('=').ok_or("invalid option")?;
        if v.is_empty() || m.insert(k, v).is_some() {
            return Err("invalid argument".into());
        }
    }
    let get = |k: &str| m.get(k).copied().ok_or("missing argument");
    let tag = get("--tag")?;
    if m.len() != 8
        || tag.len() != 32
        || !tag
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || get("--pipe")? != format!(r"\\.\pipe\OpenMe.Candidate.{tag}")
        || !matches!(get("--profile")?, "rgb" | "white" | "integrated")
        || !matches!(get("--start")?, "mini" | "full")
    {
        return Err("invalid private launch".into());
    }
    for k in ["--gen", "--lease", "--birth", "--parent"] {
        let n = get(k)?.parse::<u64>()?;
        if n == 0 || n.to_string() != get(k)? {
            return Err("invalid identity".into());
        }
    }
    Ok((get("--parent")?.parse()?, get("--birth")?.parse()?))
}
fn parent() -> Result<u32> {
    unsafe {
        let list = Handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut p = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        Process32FirstW(list.0, &mut p)?;
        while p.th32ProcessID != std::process::id() {
            Process32NextW(list.0, &mut p)?
        }
        Ok(p.th32ParentProcessID)
    }
}
pub(super) fn admit() -> Result<Pins> {
    let expected = parse(&std::env::args().skip(1).collect::<Vec<_>>())?;
    let group = Group::load(
        std::env::current_exe()?
            .parent()
            .ok_or("missing directory")?,
    )?;
    if group.installed {
        let root = openme_ipc::installation()?;
        openme_ipc::local::pin_read(&root.join("launch-owner.txt"))?;
    }
    let ui = Image::sibling(UI)?;
    ui.authenticate(std::process::id(), None)?;
    let core = Image::sibling(CORE)?;
    core.verify_manifest(&ui)?;
    core.authenticate(parent()?, Some(expected))?;
    Ok(group.into_pins())
}
#[test]
fn reject_direct_launch_and_unbound_pipe() {
    assert!(parse(&[]).is_err());
    let tag = "a".repeat(32);
    let mut a=format!(r"--tag={tag} --pipe=\\.\pipe\OpenMe.Candidate.{tag} --parent=4 --birth=9 --start=full --profile=rgb --gen=1 --lease=2").split_whitespace().map(String::from).collect::<Vec<_>>();
    assert_eq!(parse(&a).unwrap(), (4, 9));
    for bad in ["--lease=0", "--birth=7", "--auto-cycle=2"] {
        a[7] = bad.into();
        assert!(parse(&a).is_err());
    }
    a[7] = "--lease=2".into();
    a[1].push_str(".Stop");
    assert!(parse(&a).is_err());
}
