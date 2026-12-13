use std::{fs, process::Command};

#[test]
fn update_check_is_idempotent_and_reports_file_errors() {
    let dir = std::env::temp_dir().join(format!("vpn-update-check-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let flag = dir.join("update-check.off");
    let run = |arg: &str| {
        Command::new(env!("CARGO_BIN_EXE_vpn"))
            .env("MIHOMO_DIR", &dir)
            .args(["update-check", arg])
            .output()
            .unwrap()
    };

    for setting in ["on", "off", "off", "on", "on"] {
        let expected = if setting == "on" {
            "включена"
        } else {
            "выключена"
        };
        for arg in [setting, "status"] {
            let result = run(arg);
            assert!(result.status.success());
            assert!(String::from_utf8_lossy(&result.stdout).contains(expected));
            assert_eq!(flag.is_file(), setting == "off");
        }
    }

    // A directory at the flag path fails even when tests run with elevated permissions.
    fs::create_dir(&flag).unwrap();
    for arg in ["on", "off", "status"] {
        let result = run(arg);
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("update-check.off"));
        assert!(flag.is_dir());
    }
    fs::remove_dir(&flag).unwrap();
    fs::remove_dir(dir).unwrap();
}
