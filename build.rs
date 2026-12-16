use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=windows/launcher.rs");
    println!("cargo:rerun-if-changed=windows/service.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/tray/native/panel.m");
        cc::Build::new().file("src/tray/native/panel.m").flag("-fobjc-arc").compile("tray_panel");
        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=framework=QuartzCore");
    }
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("vpn-launcher.exe");
    let mut rustc = Command::new(env::var_os("RUSTC").unwrap());
    rustc.args(["windows/launcher.rs", "--edition=2021", "--target"])
        .arg(env::var_os("TARGET").unwrap())
        .args(["-Copt-level=z", "-Cpanic=abort", "-Ctarget-feature=+crt-static"]);
    if let Some(linker) = env::var_os("RUSTC_LINKER") {
        let mut flag = std::ffi::OsString::from("-Clinker=");
        flag.push(linker);
        rustc.arg(flag);
    }
    let status = rustc.arg("-o").arg(output).status().expect("run rustc");
    assert!(status.success(), "Windows launcher build failed");
}
