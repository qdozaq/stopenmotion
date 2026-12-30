//! On a Mac, builds what calls the system's dictation. That takes the Swift compiler, which comes with the
//! tools that Rust needs there anyway.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(dictation)");
    println!("cargo::rerun-if-changed=apple/dictation.swift");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    if let Err(why) = dictation() {
        // Words are then found with the model for transcripts.
        println!("cargo::warning=Without macOS's own dictation: {why}");
    }
}

fn dictation() -> Result<(), String> {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").ok_or("no OUT_DIR")?);
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        _ => "x86_64",
    };
    let run = |args: &[&str]| -> Result<String, String> {
        let output = Command::new("xcrun").args(args).output().map_err(|e| e.to_string())?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
        }
        Err(String::from_utf8_lossy(&output.stderr).lines().find(|l| l.contains("error")).unwrap_or("swiftc failed").to_owned())
    };
    let library = out.join("libdictation.a");
    // As old as the app runs on. What is newer is looked for when it is called.
    let target = format!("{arch}-apple-macos14.0");
    let sdk = run(&["--sdk", "macosx", "--show-sdk-path"])?;
    run(&[
        "--sdk", "macosx", "swiftc", "-O", "-parse-as-library", "-emit-library", "-static", "-module-name", "dictation",
        "-target", &target, "apple/dictation.swift", "-o", &library.to_string_lossy(),
    ])?;
    println!("cargo::rustc-link-search=native={}", out.display());
    println!("cargo::rustc-link-search=native={sdk}/usr/lib/swift");
    println!("cargo::rustc-link-lib=static=dictation");
    for framework in ["Speech", "AVFoundation", "Foundation"] {
        println!("cargo::rustc-link-lib=framework={framework}");
    }
    println!("cargo::rustc-cfg=dictation");
    Ok(())
}
