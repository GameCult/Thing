use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=THING_HARFBUZZ_DIR");
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-changed=native/CMakeLists.txt");
    println!("cargo:rerun-if-changed=native/thing_hbgpu.h");
    println!("cargo:rerun-if-changed=native/thing_hbgpu.c");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let native_dir = manifest_dir.join("native");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let build_dir = out_dir.join("build");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target_features = env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();

    let mut cfg = Command::new("cmake");
    cfg.arg("-S")
        .arg(&native_dir)
        .arg("-B")
        .arg(&build_dir)
        .arg("-DCMAKE_BUILD_TYPE=Release");

    if target_env == "msvc" {
        let crt = if target_features.split(',').any(|f| f == "crt-static") {
            "MultiThreaded"
        } else {
            "MultiThreadedDLL"
        };
        cfg.arg(format!("-DCMAKE_MSVC_RUNTIME_LIBRARY={crt}"));
    }

    if let Ok(hb_dir) = env::var("THING_HARFBUZZ_DIR") {
        let trimmed = hb_dir.trim();
        if !trimmed.is_empty() {
            let hb_path = Path::new(trimmed);
            if !hb_path.join("CMakeLists.txt").is_file() {
                panic!(
                    "THING_HARFBUZZ_DIR='{}' does not contain CMakeLists.txt",
                    trimmed
                );
            }
            cfg.arg(format!("-DTHING_HARFBUZZ_DIR={}", hb_path.display()));
        }
    }

    let cfg_out = cfg
        .output()
        .expect("failed to invoke cmake configure (is cmake installed on PATH?)");
    if !cfg_out.status.success() {
        panic!(
            "cmake configure failed (status {:?}):\n--- stdout ---\n{}\n--- stderr ---\n{}",
            cfg_out.status.code(),
            String::from_utf8_lossy(&cfg_out.stdout),
            String::from_utf8_lossy(&cfg_out.stderr)
        );
    }

    let build_out = Command::new("cmake")
        .arg("--build")
        .arg(&build_dir)
        .arg("--config")
        .arg("Release")
        .arg("--target")
        .arg("thing_hbgpu")
        .arg("--parallel")
        .output()
        .expect("failed to invoke cmake --build");
    if !build_out.status.success() {
        panic!(
            "cmake --build failed (status {:?}):\n--- stdout ---\n{}\n--- stderr ---\n{}",
            build_out.status.code(),
            String::from_utf8_lossy(&build_out.stdout),
            String::from_utf8_lossy(&build_out.stderr)
        );
    }

    let lib_dir = build_dir.join("lib");
    let expected = if target_env == "msvc" {
        ["thing_hbgpu.lib", "harfbuzz-gpu.lib", "harfbuzz.lib"]
    } else {
        ["libthing_hbgpu.a", "libharfbuzz-gpu.a", "libharfbuzz.a"]
    };
    for name in expected {
        let p = lib_dir.join(name);
        if !p.is_file() {
            panic!(
                "expected static archive '{}' not found in '{}'",
                name,
                lib_dir.display()
            );
        }
    }

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=static=thing_hbgpu");
    println!("cargo:rustc-link-lib=static=harfbuzz-gpu");
    println!("cargo:rustc-link-lib=static=harfbuzz");

    if target_os == "macos" || target_os == "ios" {
        println!("cargo:rustc-link-lib=c++");
    } else if target_os == "linux"
        || target_os == "android"
        || (target_os == "windows" && target_env == "gnu")
    {
        println!("cargo:rustc-link-lib=stdc++");
    }
}
