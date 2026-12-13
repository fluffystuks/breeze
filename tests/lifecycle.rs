#![cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn offline_start_and_service_failures() {
    let dir = std::env::temp_dir().join(format!("vpn-cli-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let stub = |name: &str, body: &str| {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    };
    stub("pgrep", "exit 1");
    stub("sudo", "echo \"$*\" >> \"$HOME/calls\"");
    stub("launchctl", "exit 0");
    stub("systemctl", "exit 0");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_vpn"))
            .env_clear()
            .env("HOME", &dir)
            .env("PATH", &dir)
            .env("MIHOMO_DIR", &dir)
            .args(args)
            .output()
            .unwrap()
    };
    fs::write(dir.join("subscription.url"), "https://127.0.0.1:0/").unwrap();
    assert!(!run(&["on"]).status.success());
    assert!(!dir.join("calls").exists());
    fs::write(dir.join("config.yaml"), "mode: rule").unwrap();
    let result = run(&["on"]);
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("текущий конфиг"));
    assert_eq!(fs::read_to_string(dir.join("config.yaml")).unwrap(), "mode: rule");
    assert!(run(&["off"]).status.success());
    assert_eq!(fs::read_to_string(dir.join("calls")).unwrap().lines().count(), 2);
    for mode in ["on", "off"] {
        assert!(run(&["autostart", mode]).status.success());
    }
    assert!(run(&["autoupdate", "on", "3"]).status.success());
    assert_eq!(fs::read_to_string(dir.join("autoupdate.hours")).unwrap().trim(), "3");
    assert!(run(&["autoupdate", "off"]).status.success());
    assert!(!dir.join("autoupdate.hours").exists());
    stub("sudo", "exit 1");
    assert!(!run(&["on", "--no-update"]).status.success());
    assert!(!run(&["autostart", "on"]).status.success());
    fs::remove_dir_all(dir).unwrap();
}
