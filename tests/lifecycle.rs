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
    for scheduler in ["launchctl", "systemctl"] {
        stub(scheduler, r#"echo "$*" >> "$HOME/scheduler-calls""#);
    }
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_vpn"))
            .env_clear()
            .env("MIHOMO_TEST_PGREP", "1")
            .env("HOME", &dir)
            .env("PATH", &dir)
            .env("MIHOMO_DIR", &dir)
            .args(args)
            .output()
            .unwrap()
    };
    fs::write(dir.join("update-check.off"), "").unwrap();
    fs::write(dir.join("subscription.url"), "https://127.0.0.1:0/").unwrap();
    assert!(!run(&["on"]).status.success());
    assert!(!dir.join("calls").exists());
    fs::write(dir.join("config.yaml"), "mode: rule").unwrap();
    let unsafe_start = run(&["on", "--no-update"]);
    assert!(!unsafe_start.status.success());
    assert!(String::from_utf8_lossy(&unsafe_start.stderr).contains("rules"));
    assert!(!run(&["restart"]).status.success());
    assert!(!dir.join("calls").exists());
    let valid = "mode: rule\nrules: ['MATCH,REJECT']\n";
    fs::write(dir.join("config.yaml"), valid).unwrap();
    // A preference alone must never redirect a service operation.
    fs::write(dir.join("core.txt"), "meowz\n").unwrap();
    #[cfg(target_os = "macos")]
    {
        stub("pgrep", r#"[ "$1" = -x ] && [ "$2" = meowz ]"#);
        let blocked = run(&["on"]);
        assert!(!blocked.status.success());
        assert!(String::from_utf8_lossy(&blocked.stderr).contains("Breeze Core уже запущен"));
        assert!(!dir.join("calls").exists());
        stub("pgrep", "exit 1");
    }
    let result = run(&["on"]);
    assert!(result.status.success(), "vpn on: {}", String::from_utf8_lossy(&result.stderr));
    assert!(String::from_utf8_lossy(&result.stderr).contains("текущий конфиг"));
    assert_eq!(fs::read_to_string(dir.join("config.yaml")).unwrap(), valid);
    assert!(run(&["off"]).status.success());
    let services = fs::read_to_string(dir.join("calls")).unwrap();
    assert_eq!(services.lines().count(), 2);
    assert!(services.lines().all(|line| line.contains("mihomo") && !line.contains("meowz")));
    assert_eq!(fs::read_to_string(dir.join("core.txt")).unwrap(), "meowz\n");
    for mode in ["on", "off"] {
        let result = run(&["autostart", mode]);
        // The real launchd registration is visible even with a temporary MIHOMO_DIR.
        #[cfg(target_os = "macos")]
        if mode == "on" && std::path::Path::new("/Library/LaunchDaemons/io.mihomo-lite.meowz.plist").exists() {
            assert!(!result.status.success());
            assert!(String::from_utf8_lossy(&result.stderr).contains("Сначала отключите автозапуск Breeze Core"));
            continue;
        }
        assert!(result.status.success(), "{mode}: {:?}", result.stderr);
    }
    assert!(run(&["autoupdate", "on", "3"]).status.success());
    assert_eq!(fs::read_to_string(dir.join("autoupdate.hours")).unwrap().trim(), "3");
    let calls = fs::read(dir.join("scheduler-calls")).unwrap();
    for args in [
        &["on", "abc"][..], &["on", "0"], &["on", "-1"], &["on", "169"],
        &["on", "2", "3"], &["4", "6"], &["off", "6"], &["status", "6"],
    ] {
        let result = run(&[&["autoupdate"][..], args].concat());
        assert_eq!(result.status.code(), Some(1), "{args:?}");
        assert!(!result.stderr.is_empty());
    }
    assert_eq!(fs::read(dir.join("scheduler-calls")).unwrap(), calls);
    assert_eq!(fs::read_to_string(dir.join("autoupdate.hours")).unwrap(), "3\n");
    assert!(run(&["autoupdate", "off"]).status.success());
    assert!(!dir.join("autoupdate.hours").exists());
    stub("sudo", "exit 1");
    assert!(!run(&["on", "--no-update"]).status.success());
    assert!(!run(&["autostart", "on"]).status.success());
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn linux_tray_autostart_is_isolated_from_system_services() {
    let dir = std::env::temp_dir().join(format!("vpn-xdg-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let run = |action: &str| {
        Command::new(env!("CARGO_BIN_EXE_vpn"))
            .env_clear()
            .env("HOME", &dir)
            .env("MIHOMO_DIR", &dir)
            .env("XDG_CONFIG_HOME", dir.join("Мой конфиг"))
            .args(["tray", "autostart", action])
            .output()
            .unwrap()
    };
    let entry = dir.join("Мой конфиг/autostart/mihomo-lite.desktop");
    let result = run("on");
    assert_eq!(result.status.success(), cfg!(feature = "linux-tray"));
    if cfg!(feature = "linux-tray") {
        let desktop = fs::read_to_string(&entry).unwrap();
        assert!(desktop.contains("Type=Application\n"));
        assert!(desktop.contains("\" tray on\n"));
        assert!(run("status").status.success());
        assert!(run("off").status.success());
        assert!(run("off").status.success());
    }
    assert!(!entry.exists());
    fs::remove_dir_all(dir).unwrap();
}
