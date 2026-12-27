use std::{env, fs, path::PathBuf};
pub fn generate(assets: &str) {
    println!("cargo:rerun-if-changed={assets}");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut entries = Vec::new();
    for dir in ["Approved", "Branding", "Community"] {
        for file in fs::read_dir(format!("{assets}/{dir}")).unwrap() {
            let path = file.unwrap().path();
            let Some(ext @ ("png" | "jpg")) = path.extension().and_then(|s| s.to_str()) else {
                continue;
            };
            let key = path.file_stem().unwrap().to_str().unwrap();
            entries.push(format!("({key:?},include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"),\"/{assets}/{dir}/{key}.{ext}\")) as &[u8]),"));
        }
    }
    entries.sort();
    fs::write(out.join("icons.rs"), format!("&[{}]", entries.join("\n"))).unwrap();
}
