//! Windows resources: the icon, version details and the manifest that gives modern controls and sharp text at any scale.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let assets = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        embed_resource::compile(assets.join("installer.rc"), embed_resource::NONE).manifest_required().unwrap();
        return;
    }
    // MinGW links its own default-manifest.o; ours goes first on the search path under that name so it replaces it.
    let dir = out_dir.join("res");
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("default-manifest.o");
    let tool = std::env::var("WINDRES").unwrap_or_else(|_| "windres".to_string());
    let status = Command::new(&tool)
        .current_dir(&assets)
        .args(["--input", "installer.rc", "--input-format=rc", "--output-format=coff", "--output"])
        .arg(&out)
        .status()
        .unwrap_or_else(|e| panic!("could not run {tool}: {e}"));
    assert!(status.success(), "{tool} failed on assets/installer.rc");
    println!("cargo:rustc-link-arg-bins=-B{}", dir.display());
}
