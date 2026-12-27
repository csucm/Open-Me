#![forbid(unsafe_code)]
use std::{fs, path::Path};

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../upstream");
    // Upstream prefers a crate-local file over the audited workspace registry.
    let shadow = root.join("OpenRevo.Upstream/crates/openrevo-core/config/ec_registry.json");
    println!(
        "cargo:rerun-if-changed={}",
        shadow.parent().unwrap().parent().unwrap().display()
    );
    match fs::symlink_metadata(&shadow) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        _ => panic!("unverified registry override"),
    }
    input_guard::verify(|p| {
        let rel = p.find("OpenRevo.").map(|i| &p[i..]).unwrap_or(p);
        let full = root.join(rel);
        println!("cargo:rerun-if-changed={}", full.display());
        fs::read(&full).ok()
    })
    .expect("fixed hardware inputs");
}
