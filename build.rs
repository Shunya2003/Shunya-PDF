use std::{env, process::Command};
fn main() {
    if env::var_os("CARGO_FEATURE_COMPAT").is_none() {
        return;
    }
    let d = env::var("MUPDF_DIR").expect("Set MUPDF_DIR to the PyMuPDF Linux package directory");
    let lib = std::fs::read_dir(&d)
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with("libmupdf.so"))
        .expect("missing shared library")
        .path();
    let obj = format!("{}/bridge.o", env::var("OUT_DIR").unwrap());
    assert!(Command::new("cc")
        .args([
            "-O3",
            "-fPIC",
            "-c",
            "bridge.c",
            "-o",
            &obj,
            "-I",
            &format!("{d}/mupdf-devel/include")
        ])
        .status()
        .unwrap()
        .success());
    println!("cargo:rerun-if-env-changed=MUPDF_DIR");
    println!("cargo:rerun-if-changed=bridge.c");
    let out = env::var("OUT_DIR").unwrap();
    assert!(Command::new("ar")
        .args(["rcs", &format!("{out}/libbridge.a"), &obj])
        .status()
        .unwrap()
        .success());
    let link = format!("{out}/libmupdf.so");
    let _ = std::fs::remove_file(&link);
    std::fs::copy(lib.canonicalize().unwrap(), link).unwrap();
    println!("cargo:rustc-link-search=native={out}");
    println!("cargo:rustc-link-lib=static=bridge");
    println!("cargo:rustc-link-lib=dylib=mupdf");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{d}");
}
