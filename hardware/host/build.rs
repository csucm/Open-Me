use std::{env, path::PathBuf, process::Command};
fn main() {
    for path in [
        "core.rc",
        "../../installer/version.rcinc",
        "../../crates/openme-ui-core/assets/Branding/App.ico",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let resource = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("core.res");
    assert!(Command::new("rc.exe")
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg("core.rc")
        .status()
        .expect("Windows SDK rc.exe")
        .success());
    println!(
        "cargo:rustc-link-arg-bin=openme-core-hardware={}",
        resource.display()
    );
}
