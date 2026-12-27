use std::{env, path::PathBuf, process::Command};
fn main() {
    env::set_current_dir("../../../crates/openme-ui").unwrap();
    println!("cargo:rerun-if-changed=../../../crates/openme-ui/../openme-ui-core/assets");
    println!("cargo:rerun-if-changed=../../../crates/openme-ui/brand.rc");
    println!("cargo:rerun-if-changed=../../../installer/version.rcinc");
    println!("cargo:rerun-if-changed=../../../crates/openme-ui/app.manifest");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let resource = out.join("brand.res");
    let status = Command::new("rc.exe")
        .args(["/nologo", "/d", "OPENME_PRODUCT", "/fo"])
        .arg(&resource)
        .arg("brand.rc")
        .status()
        .expect("Windows SDK rc.exe");
    assert!(status.success(), "resource compilation failed");
    println!("cargo:rustc-link-arg={}", resource.display());
}
