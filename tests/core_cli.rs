use std::{fs, process::Command};

#[test]
fn core_selection_only_changes_preference() {
    let dir = std::env::temp_dir().join(format!("vpn-core-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_vpn"))
            .env("MIHOMO_DIR", &dir)
            .args(args)
            .output()
            .unwrap()
    };
    let choice = dir.join("core.txt");
    let status = run(&["core"]);
    assert!(status.status.success());
    assert!(String::from_utf8_lossy(&status.stdout).contains("Предпочтение: mihomo"));
    assert!(!choice.exists());
    fs::write(&choice, "invalid").unwrap();
    for args in [
        &["core"][..],
        &["core", "unknown"],
        &["core", "mihomo", "meowz"],
    ] {
        let result = run(args);
        assert!(!result.status.success());
        assert!(!result.stderr.is_empty());
        assert_eq!(fs::read_to_string(&choice).unwrap(), "invalid");
    }
    let result = run(&["core", "meowz"]);
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("сейчас запускает mihomo"));
    let status = run(&["core"]);
    let text = String::from_utf8_lossy(&status.stdout);
    assert!(text.contains("Ядро клиента: mihomo"));
    assert!(text.contains("Предпочтение: Breeze Core"));
    assert!(run(&["core", "mihomo"]).status.success());
    assert_eq!(fs::read_to_string(&choice).unwrap(), "mihomo\n");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    files.sort();
    assert_eq!(files, ["core.txt", "update.lock"]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn incompatible_selection_preserves_files() {
    let dir = std::env::temp_dir().join(format!("vpn-adapter-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let config = dir.join("config.yaml");
    let choice = dir.join("core.txt");
    let profile = "proxies: [{name: node, type: http, server: 127.0.0.1, port: 1}]
proxy-groups: [{name: group, type: select, include-all: true, filter: sample}]
rules: [INVALID-RULE]";
    fs::write(&config, profile).unwrap();
    fs::write(&choice, "mihomo").unwrap();
    fs::write(dir.join("preset.txt"), "unsupported-test-preset\n").unwrap();
    let select = |core: &str| {
        Command::new(env!("CARGO_BIN_EXE_vpn"))
            .env("MIHOMO_DIR", &dir)
            .args(["core", core])
            .output()
            .unwrap()
    };
    let rejected = select("meowz");
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("include-all"));
    assert_eq!(fs::read_to_string(&config).unwrap(), profile);
    assert_eq!(fs::read_to_string(&choice).unwrap(), "mihomo");
    let valid = profile
        .replace(", filter: sample", "")
        .replace("INVALID-RULE", "'MATCH,group'");
    fs::write(&config, &valid).unwrap();
    assert!(select("breeze").status.success());
    assert_eq!(fs::read_to_string(&choice).unwrap(), "meowz\n");
    assert!(select("mihomo").status.success());
    assert_eq!(fs::read_to_string(&choice).unwrap(), "mihomo\n");
    assert_eq!(fs::read_to_string(&config).unwrap(), valid);
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn managed_meowz_cannot_trigger_mihomo_operations() {
    let dir = std::env::temp_dir().join(format!("vpn-managed-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("managed-core.txt"), "meowz\n").unwrap();
    fs::write(dir.join("preset.txt"), "unsupported-test-preset\n").unwrap();
    fs::write(dir.join("config.yaml"), "mode: rule\n").unwrap();
    fs::write(dir.join("subscription.url"), "https://127.0.0.1:0/\n").unwrap();
    for (args, diagnostic) in [
        (&["on", "--no-update"][..], "TUN пока недоступен"),
        (&["restart"][..], "TUN пока недоступен"),
        (&["off"][..], "Каталог профиля"),
        (&["update"][..], "недоступен для Breeze Core"),
        (&["autostart", "on"][..], "Каталог профиля"),
        (&["upgrade", "core"][..], "Каталог профиля"),
        (&["rule", "apply"][..], "недоступен для Breeze Core"),
        (&["uninstall"][..], "Каталог профиля"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_vpn"))
            .env("MIHOMO_DIR", &dir)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(diagnostic), "{args:?}: {stderr}");
    }
    assert_eq!(
        fs::read_to_string(dir.join("config.yaml")).unwrap(),
        "mode: rule\n"
    );
    assert!(!dir.join("api.secret").exists());
    fs::write(dir.join("preset.txt"), "smart-ru-lite\n").unwrap();
    for (args, diagnostic) in [
        (&["on", "--no-update"][..], "Каталог профиля"),
        (&["restart"][..], "Каталог профиля"),
        (&["update"][..], "Каталог профиля"),
        #[cfg(target_os = "macos")]
        (&["preset", "smart-ru"][..], "Каталог профиля"),
        #[cfg(not(target_os = "macos"))]
        (&["preset", "smart-ru"][..], "vpn core mihomo, затем vpn preset smart-ru"),
        #[cfg(target_os = "macos")]
        (&["preset", "custom"][..], "Каталог профиля"),
        #[cfg(not(target_os = "macos"))]
        (&["preset", "custom"][..], "недоступен для Breeze Core"),
        #[cfg(target_os = "macos")]
        (&["preset", "provider"][..], "Каталог профиля"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_vpn"))
            .env("MIHOMO_DIR", &dir)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(diagnostic), "{args:?}: {stderr}");
        assert_eq!(fs::read_to_string(dir.join("preset.txt")).unwrap(), "smart-ru-lite\n");
    }
    assert_eq!(fs::read_to_string(dir.join("preset.txt")).unwrap(), "smart-ru-lite\n");
    assert!(!dir.join("api.secret").exists());
    fs::remove_dir_all(dir).unwrap();
}
