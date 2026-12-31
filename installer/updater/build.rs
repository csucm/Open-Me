use std::{env, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-env-changed=OPENME_PACKAGE_BUILD");
    let id = env::var("OPENME_PACKAGE_BUILD").expect("missing package build");
    assert!(id.len()==32 && id.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    for path in [
        "update.rc",
        "update.manifest",
        "../version.rcinc",
        "../../crates/openme-ui-core/assets/Branding/App.ico",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let resource = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("update.res");
    assert!(Command::new("rc.exe")
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg("update.rc")
        .status()
        .expect("Windows SDK rc.exe")
        .success());
    println!(
        "cargo:rustc-link-arg-bin=openme-updater={}",
        resource.display()
    );
}
