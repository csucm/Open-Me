use std::{env, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=../openme-ui-core/assets");
    println!("cargo:rerun-if-changed=brand.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let resource = out.join("brand.res");
    let status = Command::new("rc.exe")
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg("brand.rc")
        .status()
        .expect("Windows SDK rc.exe");
    assert!(status.success(), "resource compilation failed");
    println!("cargo:rustc-link-arg={}", resource.display());
}
