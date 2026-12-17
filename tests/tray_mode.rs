#![cfg(any(windows, target_os = "macos"))]

use std::{fs, process::Command};

#[test]
fn tray_mode_defaults_to_native_and_persists_without_touching_vpn_mode() {
    let dir = std::env::temp_dir().join(format!("vpn-tray-mode-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("mode.txt"), "rule").unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_vpn"))
            .env("MIHOMO_DIR", &dir)
            .args(["tray", "mode"])
            .args(args)
            .output()
            .unwrap()
    };
    let current = || {
        let out = run(&[]);
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    assert_eq!(current(), "native");
    assert!(!dir.join("tray-mode.txt").exists());
    fs::write(dir.join("tray-mode.txt"), "graphical").unwrap();
    fs::write(dir.join("appearance.txt"), "unknown").unwrap();
    assert_eq!(current(), "native");
    for mode in ["tweed", "native"] {
        assert!(run(&[mode]).status.success());
        assert_eq!(current(), mode);
        assert_eq!(fs::read_to_string(dir.join("appearance.txt")).unwrap(), mode);
        assert!(!run(&["direct"]).status.success());
        assert!(!run(&["lite", "graphical"]).status.success());
        assert_eq!(current(), mode);
    }
    assert_eq!(fs::read_to_string(dir.join("mode.txt")).unwrap(), "rule");
    fs::remove_dir_all(dir).unwrap();
}
