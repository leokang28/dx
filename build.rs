use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
fn collect(path: &Path, files: &mut Vec<PathBuf>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).expect("build inputs") {
            collect(&entry.expect("entry").path(), files);
        }
    } else {
        files.push(path.into());
    }
}
fn main() {
    let mut files = Vec::new();
    for path in [
        "src",
        "migrations",
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        "build.rs",
    ] {
        // Directory watches also invalidate on newly added/removed source or migration files.
        println!("cargo:rerun-if-changed={path}");
        collect(Path::new(path), &mut files);
    }
    files.sort();
    let mut digest = Sha256::new();
    let mut environment = Vec::new();
    for name in [
        "TARGET",
        "PROFILE",
        "OPT_LEVEL",
        "DEBUG",
        "CARGO_CFG_TARGET_FEATURE",
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
        environment.push((name, std::env::var(name).unwrap_or_default()));
    }
    let rustc = std::process::Command::new(std::env::var("RUSTC").expect("rustc"))
        .arg("-vV")
        .output()
        .expect("rustc version");
    assert!(rustc.status.success(), "rustc version query failed");
    let mut numeric = Sha256::new();
    numeric.update(&rustc.stdout);
    for (key, value) in environment {
        numeric.update(key.as_bytes());
        numeric.update([0]);
        numeric.update(value.as_bytes());
        numeric.update([0]);
    }
    let numeric = hex::encode(numeric.finalize());
    println!("cargo:rustc-env=DX_NUMERIC_ENV={numeric}");
    digest.update(numeric.as_bytes());
    for file in files {
        println!("cargo:rerun-if-changed={}", file.display());
        digest.update(file.to_string_lossy().as_bytes());
        digest.update([0]);
        digest.update(fs::read(&file).expect("build input"));
        digest.update([0]);
    }
    println!(
        "cargo:rustc-env=DX_BUILD_FINGERPRINT={}",
        hex::encode(digest.finalize())
    );
}
