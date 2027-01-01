use super::reload::{refresh_subscription, reload_profile, replace_subscription, Update};
use super::*;
use Core::{MeowZ, Mihomo};
const LIMIT: Duration = Duration::from_secs(10);

fn fixture() -> (PrivateDir, Paths) {
    let dir = PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: dir.0.clone(),
        mihomo_bin: dir.0.join("mihomo"),
    };
    fs::write(paths.config_yaml(), "original").unwrap();
    fs::write(paths.core_txt(), "mihomo\n").unwrap();
    (dir, paths)
}

#[derive(Default)]
struct Fake {
    startup: Option<Core>,
    active: Option<Core>,
    selected: String,
    fault: &'static str,
    events: Vec<(Core, bool)>,
}

impl Service for Fake {
    fn startup_mode(&self, source: Core, _: Core) -> Result<Startup> {
        Ok(if self.startup == Some(source) {
            Startup::Enabled
        } else {
            Startup::Off
        })
    }

    fn move_startup(&mut self, _: Core, to: Core, _: Startup) -> Result<()> {
        self.startup = None;
        if self.fault == "startup" && to == MeowZ {
            return Err("startup failed".into());
        }
        self.startup = Some(to);
        Ok(())
    }

    fn running(&self) -> Result<Option<Core>> {
        Ok(self.active)
    }

    fn stop(&mut self, core: Core) -> Result<()> {
        self.events.push((core, false));
        if self.fault == "stop" && core == Mihomo || self.fault == "stuck" && core == MeowZ {
            return Err("stop failed".into());
        }
        if self.active == Some(core) {
            self.active = None;
        }
        Ok(())
    }

    fn start(&mut self, core: Core) -> Result<()> {
        assert_eq!(self.active, None, "two processes");
        self.events.push((core, true));
        if self.fault == "once" {
            self.fault = "";
            return Err("first start failed".into());
        }
        if self.fault == "start" && core == MeowZ {
            return Err("start failed".into());
        }
        self.active = Some(core);
        self.selected = "first".into();
        Ok(())
    }

    fn groups(&self) -> Result<Groups> {
        if self.active == Some(MeowZ) {
            match self.fault {
                "api" | "stuck" => return Err("no API".into()),
                "missing" => return Ok(Groups::new()),
                _ => {}
            }
        }
        Ok(Groups::from([(
            "group".into(),
            Some(self.selected.clone()),
        )]))
    }

    fn choose(&mut self, _: &str, node: &str) -> Result<()> {
        if self.active != Some(MeowZ) || self.fault != "ignored" {
            self.selected = node.into();
        }
        Ok(())
    }
}

fn stage(paths: &Paths) -> PrivateDir {
    let work = PrivateDir::new(&paths.cfg_dir).unwrap();
    fs::write(work.0.join("config.yaml"), "candidate").unwrap();
    work
}

#[test]
fn round_trip_running_and_stopped() {
    for (running, enabled) in [(true, true), (false, true), (true, false), (false, false)] {
        let (_dir, p) = fixture();
        let mut svc = Fake {
            startup: enabled.then_some(Mihomo),
            active: running.then_some(Mihomo),
            selected: "second".into(),
            ..Fake::default()
        };
        handover(&p, &mut svc, Mihomo, MeowZ, Some(stage(&p))).unwrap();
        assert_eq!(svc.active, running.then_some(MeowZ));
        assert_eq!(svc.startup, enabled.then_some(MeowZ));
        assert_eq!(managed(&p).unwrap(), MeowZ);
        assert_eq!(svc.selected, "second");
        assert_eq!(
            fs::read_to_string(p.cfg_dir.join("meowz/config.yaml")).unwrap(),
            "candidate"
        );
        handover(&p, &mut svc, MeowZ, Mihomo, None).unwrap();
        assert_eq!(svc.active, running.then_some(Mihomo));
        assert_eq!(svc.startup, enabled.then_some(Mihomo));
        assert_eq!(managed(&p).unwrap(), Mihomo);
        assert_eq!(svc.selected, "second");
        assert_eq!(fs::read_to_string(p.config_yaml()).unwrap(), "original");
        if !running {
            assert!(svc.events.is_empty());
        }
    }
}

#[cfg(unix)]
#[test]
fn repeat_handover_with_nonwritable_runtime_files() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, p) = fixture();
    let mut svc = Fake {
        active: Some(Mihomo),
        selected: "second".into(),
        ..Fake::default()
    };
    handover(&p, &mut svc, Mihomo, MeowZ, Some(stage(&p))).unwrap();
    let profile = p.cfg_dir.join("meowz");
    fs::write(profile.join(".managed-by-vpn"), "meowz").unwrap();
    let state = profile.join("runtime-state");
    fs::create_dir(&state).unwrap();
    fs::write(state.join("data"), "runtime").unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o500)).unwrap();

    for _ in 0..2 {
        handover(&p, &mut svc, MeowZ, Mihomo, None).unwrap();
        handover(&p, &mut svc, Mihomo, MeowZ, Some(stage(&p))).unwrap();
        assert_eq!(svc.active, Some(MeowZ));
        assert_eq!(svc.selected, "second");
        assert!(!p.cfg_dir.join("meowz.previous").exists());
        fs::write(profile.join(".managed-by-vpn"), "meowz").unwrap();
    }

    for entry in fs::read_dir(&p.cfg_dir).unwrap().flatten() {
        let retired = entry.path().join("meowz.previous/runtime-state");
        assert!(!retired.exists(), "retired runtime directory was left behind");
    }
}

// Some validation fixtures deliberately omit groups or contain malformed YAML.
fn parsed(yaml: &str) -> Result<meowz::AdaptedProfile> {
    Ok(meowz::AdaptedProfile {
        yaml: yaml.to_owned(),
        document: serde_yaml_ng::from_str(yaml).map_err(|_| "Ошибка YAML")?,
    })
}

fn prepare(
    paths: &Paths,
    yaml: &str,
    binary: &Path,
    sub: Option<&str>,
    timeout: Duration,
) -> Result<PrivateDir> {
    validation::prepare(paths, parsed(yaml)?, binary, sub, timeout).map(|(dir, _)| dir)
}

fn profile_update(active: &str, candidate: &str, sub: Option<(&Path, &str)>) -> Result<Update> {
    let profile = parsed(candidate)?;
    let action = reload::profile_update(active, &profile, sub)?;
    assert_eq!(profile.document, serde_yaml_ng::from_str::<serde_yaml_ng::Value>(candidate).unwrap());
    Ok(action)
}

#[test]
fn identical_profile_still_requires_valid_rules() {
    for yaml in ["rules: [", "mode: rule", "rules: invalid", "rules: []", "rules: []\nrules: []"] {
        assert!(profile_update(yaml, yaml, None).is_err());
    }
}

#[test]
fn adapted_profile_checks_provider_paths_for_every_action() {
    let (_dir, paths) = fixture();
    let yaml = r#"
external-ui: ui
proxies: [{name: 'true', type: http, server: 127.0.0.1, port: 1}]
proxy-providers: {sub: {type: file, path: ../sub.txt}}
proxy-groups: [{name: choice, type: select, include-all: true}]
rules: ['MATCH,choice']
"#;
    let active = meowz::adapt(yaml).unwrap();
    for (before, expected) in [
        (active.clone(), Update::Unchanged),
        (active.replace("MATCH,choice", "MATCH,DIRECT"), Update::Reload),
        (active.replace("../sub.txt", "./sub.txt"), Update::Restart),
    ] {
        let candidate = meowz::adapt_profile(&paths, yaml).unwrap();
        assert_eq!(reload::profile_update(&before, &candidate, None).unwrap(), expected);
        assert_eq!(candidate.document["external-ui"], "../ui");
        assert_eq!(candidate.document["proxy-groups"][0]["proxies"][0], "true");
        let result = validation::prepare(&paths, candidate, &paths.mihomo_bin, None, LIMIT);
        assert!(result.err().unwrap().contains("за пределами"));
    }
}

#[test]
fn profile_comparison_ignores_formatting_but_detects_fields_on_either_side() {
    let yaml = "mode: rule\nrules: [MATCH]\nproxies: []";
    let reordered = "proxies: []\nrules:\n  - MATCH\nmode: rule\n";
    assert_eq!(profile_update(yaml, reordered, None), Ok(Update::Unchanged));
    for other in ["mode: rule\nrules: [MATCH]", "mode: rule\nrules: [MATCH]\ndns: {}"] {
        assert_eq!(profile_update(yaml, other, None), Ok(Update::Restart));
        assert_eq!(profile_update(other, yaml, None), Ok(Update::Restart));
    }
}

#[test]
fn inline_subscription_reloads_without_restarting_tun() {
    let old = "proxies: [{name: a, server: old}]\nproxy-groups: [{name: g, proxies: [a]}]\nrules: ['MATCH,g']";
    let next = old.replace("old", "new");
    assert_eq!(profile_update(old, &next, None), Ok(Update::Reload));
    let groups = next.replace("[a]", "[a, DIRECT]").replace("MATCH,g", "MATCH,DIRECT");
    assert_eq!(profile_update(old, &groups, None), Ok(Update::Reload));
    for field in ["tun: {enable: true}", "dns: {}", "mixed-port: 7890"] {
        assert_eq!(profile_update(old, &format!("{groups}\n{field}"), None), Ok(Update::Restart));
    }
}

#[test]
fn choose_profile_update_for_running_meowz() {
    let config = "mode: rule\nrules: ['MATCH,choice']".to_owned();
    let blocked = config.replace("MATCH,choice", "MATCH,REJECT");
    let (_dir, paths) = fixture();
    let source = paths.sub_txt();
    fs::write(&source, "old").unwrap();
    let new = Some((source.as_path(), "new"));
    assert_eq!(profile_update(&config, &blocked, None), Ok(Update::Reload));
    assert_eq!(profile_update(&config, &blocked, Some((&source, "old"))), Ok(Update::Reload));
    assert_eq!(profile_update(&config, &blocked, new), Ok(Update::Restart));
    assert_eq!(profile_update(&config, &config, None), Ok(Update::Unchanged));
    let changed = config.replace("mode: rule", "mode: direct");
    assert_eq!(profile_update(&config, &changed, None), Ok(Update::Restart));
    assert!(profile_update(&config, "rules: invalid", new).is_err());
}

#[test]
fn install_changed_binary_rules_and_roll_back_failed_restart() {
    for (restart, fail) in [(None, false), (Some("smart-ru"), false), (Some("smart-ru"), true)] {
        let (_dir, p) = fixture();
        let home = p.cfg_dir.join("meowz");
        let rules = home.join("rule-sets");
        fs::create_dir_all(&rules).unwrap();
        fs::write(home.join("config.yaml"), "old").unwrap();
        fs::write(home.join("sub.txt"), "old").unwrap();
        fs::write(rules.join("list.mrs"), [255, 0]).unwrap();
        let staged = stage(&p);
        fs::write(staged.0.join("sub.txt"), "new").unwrap();
        fs::create_dir(staged.0.join("rule-sets")).unwrap();
        fs::write(staged.0.join("rule-sets/list.mrs"), [255, 1]).unwrap();
        fs::write(staged.0.join("rule-sets/new.yaml"), "payload: []").unwrap();
        let mut svc = Fake {
            active: restart.map(|_| MeowZ),
            selected: "second".into(),
            fault: if fail { "once" } else { "" },
            ..Fake::default()
        };
        let files = vec![(p.config_yaml(), "updated".into())];
        let result = reload::install_profile(&p, &mut svc, staged, files, restart);
        assert_eq!(result.is_err(), fail);
        assert_eq!(svc.active, restart.map(|_| MeowZ));
        assert_eq!(svc.selected, "second");
        assert_eq!(fs::read(rules.join("list.mrs")).unwrap(), [255, u8::from(!fail)]);
        assert_eq!(rules.join("new.yaml").exists(), !fail);
        assert_eq!(fs::read_to_string(home.join("config.yaml")).unwrap(),
            if fail { "old" } else { "candidate" });
        assert_eq!(fs::read_to_string(home.join("sub.txt")).unwrap(),
            if fail { "old" } else { "new" });
        assert_eq!(fs::read_to_string(p.config_yaml()).unwrap(),
            if fail { "original" } else { "updated" });
    }
}

#[test]
fn failures_restore_profile_and_selections() {
    for fault in [
        "startup", "start", "api", "missing", "ignored", "stop", "commit", "stuck",
    ] {
        let (_dir, p) = fixture();
        let old = p.cfg_dir.join("meowz");
        fs::create_dir(&old).unwrap();
        fs::write(old.join(".managed-by-vpn"), "meowz").unwrap();
        fs::write(old.join("config.yaml"), "previous").unwrap();
        let mut svc = Fake {
            active: Some(Mihomo),
            selected: "second".into(),
            startup: Some(Mihomo),
            fault,
            ..Fake::default()
        };
        if fault == "commit" {
            fs::create_dir(p.cfg_dir.join("managed-core.txt")).unwrap();
        }
        let error = handover(&p, &mut svc, Mihomo, MeowZ, Some(stage(&p))).unwrap_err();
        assert_eq!(svc.startup, Some(Mihomo));
        assert_eq!(Core::preference(&p).unwrap(), Mihomo);
        assert_eq!(fs::read_to_string(p.config_yaml()).unwrap(), "original");
        if fault == "stuck" {
            assert!(error.contains("Откат не завершён"));
            assert_eq!(svc.active, Some(MeowZ));
            assert!(!svc.events.contains(&(Mihomo, true)));
            assert!(p.cfg_dir.join("meowz.previous/config.yaml").exists());
        } else {
            assert_eq!(svc.active, Some(Mihomo), "{fault}");
            assert_eq!(svc.selected, "second");
            assert_eq!(
                fs::read_to_string(old.join("config.yaml")).unwrap(),
                "previous"
            );
        }
    }
}

#[test]
fn lock_and_invalid_candidate_leave_state_untouched() {
    let (_dir, p) = fixture();
    let _holder = update_lock(&p).unwrap();
    assert!(select(&p, Mihomo).is_err());
    let yaml = "proxy-providers: {sub: {path: ../sub.txt}}";
    assert!(prepare(&p, yaml, Path::new("/usr/bin/true"), None, LIMIT).is_err());
    assert!(prepare(&p, "rules: []", Path::new("/usr/bin/false"), None, LIMIT).is_err());
    assert!(!p.cfg_dir.join("meowz").exists());
    assert_eq!(fs::read_to_string(p.config_yaml()).unwrap(), "original");
    assert_eq!(tun_enabled(&p, "provider"), FULL_SMART_RU);
    assert!(tun_enabled(&p, "smart-ru-lite"));
    assert_eq!(tun_enabled(&p, "smart-ru"), cfg!(any(target_os = "macos", windows)));
    assert_eq!(tun_enabled(&p, "custom"), FULL_SMART_RU);
}

#[cfg(unix)]
#[test]
fn validation_uses_private_profile_and_only_its_dependencies() {
    let (_dir, p) = fixture();
    fs::write(p.sub_txt(), "test").unwrap();
    fs::create_dir(p.cfg_dir.join("rule-sets")).unwrap();
    fs::write(p.cfg_dir.join("rule-sets/list.yaml"), "payload: []").unwrap();
    let yaml = "proxy-providers: {sub: {type: file, path: ./sub.txt}}\nrule-providers: {a: {path: ./rule-sets/list.yaml}}\nrules: ['MATCH,DIRECT']";
    let tmp = prepare(&p, yaml, Path::new("/usr/bin/true"), None, LIMIT).unwrap();
    assert_eq!(fs::read_to_string(tmp.0.join("sub.txt")).unwrap(), "test");
    assert!(tmp.0.join("rule-sets/list.yaml").exists());
    assert!(!tmp.0.join("core.txt").exists());
    drop(tmp);
    let candidate = parsed(yaml).unwrap();
    let action = reload::profile_update(yaml, &candidate, Some((&p.sub_txt(), "updated"))).unwrap();
    assert_eq!(action, Update::Unchanged);
    let (next, written) = validation::prepare(
        &p, candidate, Path::new("/usr/bin/true"), Some("updated"), LIMIT,
    ).unwrap();
    assert_eq!(written, yaml);
    assert_eq!(fs::read_to_string(next.0.join("config.yaml")).unwrap(), yaml);
    assert!(next.0.join("rule-sets/list.yaml").is_file());
    assert_eq!(
        fs::read_to_string(next.0.join("sub.txt")).unwrap(),
        "updated"
    );
    assert_eq!(fs::read_to_string(p.sub_txt()).unwrap(), "test");
    drop(next);
    assert_eq!(fs::read_dir(&p.cfg_dir).unwrap().count(), 4);
}

// Keep the real smoke test independent of launchd, sudo and the production API.
struct Local<'a> {
    paths: &'a Paths,
    binary: std::path::PathBuf,
    url: String,
    child: Option<(Core, std::process::Child)>,
    fail_api: bool,
}

impl Drop for Local<'_> {
    fn drop(&mut self) {
        if let Some((_, mut child)) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Service for Local<'_> {
    fn startup_mode(&self, _: Core, _: Core) -> Result<Startup> {
        Ok(Startup::Off)
    }

    fn move_startup(&mut self, _: Core, _: Core, _: Startup) -> Result<()> {
        panic!("local tests must not modify system startup")
    }

    fn running(&self) -> Result<Option<Core>> {
        Ok(self.child.as_ref().map(|(c, _)| *c))
    }

    fn stop(&mut self, core: Core) -> Result<()> {
        if let Some((active, mut child)) = self.child.take() {
            assert_eq!(core, active);
            let _ = child.kill();
            child.wait().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn start(&mut self, core: Core) -> Result<()> {
        assert!(self.child.is_none());
        let (bin, home) = match core {
            Mihomo => (&self.paths.mihomo_bin, self.paths.cfg_dir.clone()),
            MeowZ => (&self.binary, self.paths.cfg_dir.join("meowz")),
        };
        let cfg = home.join("config.yaml");
        let yaml: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(yaml["tun"]["enable"], false);
        let child = Command::new(bin)
            .arg("-d")
            .arg(&home)
            .arg("-f")
            .arg(cfg)
            .current_dir(&home)
            .env("HOME", &home)
            .env("MIHOMO_DIR", &home)
            .stdout(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        self.child = Some((core, child));
        for _ in 0..80 {
            if self.child.as_mut().unwrap().1.try_wait().unwrap().is_some() {
                return Err("core exited".into());
            }
            if self.groups().is_ok() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err("local API timeout".into())
    }

    fn groups(&self) -> Result<Groups> {
        if self.fail_api && self.running()? == Some(MeowZ) {
            return Err("simulated failure".into());
        }
        let data = ureq::get(&format!("{}/proxies", self.url))
            .timeout(Duration::from_secs(1))
            .call()
            .map_err(|e| e.to_string())?
            .into_json()
            .map_err(|e| e.to_string())?;
        snapshot(&data)
    }

    fn choose(&mut self, group: &str, node: &str) -> Result<()> {
        ureq::put(&format!("{}/proxies/{}", self.url, percent_encode(group)))
            .timeout(Duration::from_secs(1))
            .send_json(json!({"name":node}))
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[test]
#[ignore = "requires two local binaries and loopback; never enables TUN"]
fn local_handover() {
    let (_dir, mut p) = fixture();
    p.mihomo_bin = fs::canonicalize(std::env::var_os("TEST_MIHOMO").unwrap()).unwrap();
    let binary = fs::canonicalize(std::env::var_os("TEST_MEOWZ").unwrap()).unwrap();
    let addr = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let profile = format!(
        r#"external-controller: {addr}
external-ui: ui
mode: rule
tun:
  enable: false
dns:
  enable: false
proxies:
  - {{name: first, type: http, server: 127.0.0.1, port: 1}}
  - {{name: second, type: http, server: 127.0.0.1, port: 2}}
proxy-groups:
  - {{name: test-group, type: select, include-all: true}}
rules:
  - MATCH,test-group
"#
    );
    fs::create_dir(p.cfg_dir.join("ui")).unwrap();
    fs::write(p.cfg_dir.join("ui/index.html"), "shared dashboard").unwrap();
    let dashboard = || {
        let html = ureq::get(&format!("http://{addr}/ui/"))
            .timeout(Duration::from_secs(2)).call().unwrap().into_string().unwrap();
        assert_eq!(html, "shared dashboard");
    };
    fs::write(p.config_yaml(), &profile).unwrap();
    validate(&p.mihomo_bin, &p.cfg_dir, LIMIT).unwrap();
    let adapted = meowz::adapt(&profile).unwrap();
    let mut svc = Local {
        paths: &p,
        binary: binary.clone(),
        url: format!("http://{addr}"),
        child: None,
        fail_api: false,
    };
    svc.start(Mihomo).unwrap();
    dashboard();
    svc.choose("test-group", "second").unwrap();
    for fail in [false, true] {
        let work = prepare(&p, &adapted, &binary, None, LIMIT).unwrap();
        svc.fail_api = fail;
        let result = handover(&p, &mut svc, Mihomo, MeowZ, Some(work));
        if fail {
            assert!(result
                .unwrap_err()
                .contains("Прежнее состояние восстановлено"));
        } else {
            result.unwrap();
            dashboard();
            assert_eq!(
                svc.groups().unwrap()["test-group"].as_deref(),
                Some("second")
            );
            handover(&p, &mut svc, MeowZ, Mihomo, None).unwrap();
        }
        dashboard();
        assert_eq!(svc.running().unwrap(), Some(Mihomo));
        assert_eq!(
            svc.groups().unwrap()["test-group"].as_deref(),
            Some("second")
        );
        assert_eq!(fs::read_to_string(p.config_yaml()).unwrap(), profile);
    }
    svc.stop(Mihomo).unwrap();
}

#[test]
fn refused_or_failed_switch_while_off_never_starts_vpn() {
    let (_dir, p) = fixture();
    let mut svc = Fake::default();
    let foreign = p.cfg_dir.join("meowz");
    fs::create_dir(&foreign).unwrap();
    assert!(handover(&p, &mut svc, Mihomo, MeowZ, Some(stage(&p))).is_err());
    assert!(foreign.is_dir());
    fs::remove_dir(&foreign).unwrap();
    fs::create_dir(p.cfg_dir.join("managed-core.txt")).unwrap();
    assert!(handover(&p, &mut svc, Mihomo, MeowZ, Some(stage(&p))).is_err());
    assert!(!foreign.exists());
    assert!(svc.events.is_empty());
    assert_eq!(Core::preference(&p).unwrap(), Mihomo);
}

#[cfg(unix)]
#[test]
fn validator_rejects_lost_group_even_on_zero_exit() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, p) = fixture();
    fs::write(
        &p.mihomo_bin,
        "#!/bin/sh\necho 'Failed to parse proxy group' >&2\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&p.mihomo_bin, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(validate(&p.mihomo_bin, &p.cfg_dir, LIMIT)
        .unwrap_err()
        .contains("группу"));
}

#[test]
fn provider_update_keeps_configuration_and_rolls_back_on_failure() {
    let (_dir, paths) = fixture();
    let yaml = "proxy-providers: {sub: {type: file, path: ./sub.txt}}\nrules: [MATCH]";
    let sub = paths.sub_txt();
    let desired = Some((sub.as_path(), "new"));
    assert_eq!(profile_update(yaml, yaml, desired), Ok(Update::Unchanged));
    assert_eq!(profile_update(yaml, &yaml.replace("MATCH", "REJECT"), desired), Ok(Update::Restart));
    for invalid in [yaml.replace("file", "http"), yaml.replace("./sub.txt", "../sub.txt"), "rules: []".into()] {
        assert!(profile_update(&invalid, &invalid, desired).is_err());
    }

    for fail_refresh in [true, false] {
        fs::write(&sub, "old").unwrap();
        let mut received = Vec::new();
        let result = replace_subscription(
            &sub,
            "new",
            &mut || {
                let content = fs::read_to_string(&sub).unwrap();
                received.push(content.clone());
                if fail_refresh && content == "new" {
                    return Err("selected node disappeared".into());
                }
                Ok(())
            },
            || Err("commit failed".into()),
        );
        assert!(result
            .unwrap_err()
            .contains("Прежняя подписка восстановлена"));
        assert_eq!(received, ["new", "old"]);
        assert_eq!(fs::read_to_string(&sub).unwrap(), "old");
    }
    replace_subscription(
        &sub,
        "new",
        &mut || {
            assert_eq!(fs::read_to_string(&sub).unwrap(), "new");
            Ok(())
        },
        || Ok(()),
    )
    .unwrap();
    assert_eq!(fs::read_to_string(&sub).unwrap(), "new");
}

#[test]
#[ignore = "requires a local Breeze Core binary and loopback; never enables TUN"]
fn local_provider_rollback() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};

    let (_dir, paths) = fixture();
    let binary = fs::canonicalize(std::env::var_os("TEST_MEOWZ").unwrap()).unwrap();
    let api_port = TcpListener::bind("127.0.0.1:0").unwrap();
    let mixed_port = TcpListener::bind("127.0.0.1:0").unwrap();
    let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let controller = api_port.local_addr().unwrap();
    let mixed = mixed_port.local_addr().unwrap();
    let port = upstream.local_addr().unwrap().port();
    let upstream_control = upstream.try_clone().unwrap();
    let home = paths.cfg_dir.join("meowz");
    fs::create_dir(&home).unwrap();
    let config = format!(
        "external-controller: {controller}\nmixed-port: {}\nbind-address: 127.0.0.1\nallow-lan: false\nmode: rule\ntun: {{enable: false}}\ndns: {{enable: false}}\nproxy-providers:\n  sub: {{type: file, path: ./sub.txt}}\nproxy-groups:\n  - {{name: choice, type: select, use: [sub]}}\nrules: ['MATCH,choice']\n",
        mixed.port()
    );
    let node =
        |name| format!("  - {{name: {name}, type: http, server: 127.0.0.1, port: {port}}}\n");
    let previous = format!("proxies:\n{}{}", node("second"), node("sample"));
    let incoming = format!("proxies:\n{}", node("second"));
    let sub = home.join("sub.txt");
    fs::write(home.join("config.yaml"), &config).unwrap();
    fs::write(&sub, &previous).unwrap();
    validate(&binary, &home, LIMIT).unwrap();
    let server = std::thread::spawn(move || {
        let (socket, _) = upstream.accept().unwrap();
        socket.set_read_timeout(Some(LIMIT)).unwrap();
        let mut stream = BufReader::new(socket);
        loop {
            let mut line = String::new();
            assert_ne!(stream.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
        }
        stream
            .get_mut()
            .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .unwrap();
        for _ in 0..3 {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            stream.get_mut().write_all(&byte).unwrap();
        }
    });
    let mut service = Local {
        paths: &paths,
        binary,
        url: format!("http://{controller}"),
        child: None,
        fail_api: false,
    };
    drop((api_port, mixed_port));
    service.start(MeowZ).unwrap();
    service.choose("choice", "sample").unwrap();
    let selection = service.groups().unwrap();
    assert_eq!(selection["choice"].as_deref(), Some("sample"));
    let socket = TcpStream::connect_timeout(&mixed, LIMIT).unwrap();
    socket.set_read_timeout(Some(LIMIT)).unwrap();
    let mut stream = BufReader::new(socket);
    stream
        .get_mut()
        .write_all(b"CONNECT 192.0.2.1:443 HTTP/1.1\r\nHost: 192.0.2.1:443\r\n\r\n")
        .unwrap();
    let mut status = String::new();
    stream.read_line(&mut status).unwrap();
    assert!(status.contains(" 200 "), "{status}");
    loop {
        let mut line = String::new();
        assert_ne!(stream.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
    }
    let echo = |stream: &mut BufReader<TcpStream>, byte| {
        stream.get_mut().write_all(&[byte]).unwrap();
        let mut received = [0];
        stream.read_exact(&mut received).unwrap();
        assert_eq!(received, [byte]);
    };
    echo(&mut stream, b'a');

    let url = service.url.clone();
    let mut successful_refreshes = 0;
    let result = refresh_subscription(
        &mut service,
        &sub,
        &incoming,
        || {
            ureq::put(&format!("{url}/providers/proxies/sub"))
                .timeout(Duration::from_secs(3))
                .call()
                .map_err(|e| e.to_string())?;
            successful_refreshes += 1;
            Ok(())
        },
        || panic!("removing the selected node must not commit"),
    );
    assert!(result
        .unwrap_err()
        .contains("Прежняя подписка восстановлена"));
    assert_eq!(successful_refreshes, 2);
    assert_eq!(fs::read_to_string(&sub).unwrap(), previous);
    assert_eq!(service.groups().unwrap(), selection);
    assert_eq!(
        fs::read_to_string(home.join("config.yaml")).unwrap(),
        config
    );
    echo(&mut stream, b'b');

    let config_path = home.join("config.yaml");
    let blocked = config.replace("MATCH,choice", "MATCH,REJECT");
    let reload = || {
        ureq::put(&format!("{url}/configs?force=true"))
            .timeout(Duration::from_secs(3))
            .send_json(json!({"path":config_path}))
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    let failed = reload_profile(&mut service, &config_path, &blocked, reload, || {
        Err("synthetic commit failure".into())
    });
    assert!(failed
        .unwrap_err()
        .contains("Прежняя конфигурация восстановлена"));
    assert_eq!(fs::read_to_string(&config_path).unwrap(), config);
    assert_eq!(service.groups().unwrap(), selection);
    reload_profile(&mut service, &config_path, &blocked, reload, || Ok(())).unwrap();
    assert_eq!(fs::read_to_string(&config_path).unwrap(), blocked);
    assert_eq!(service.groups().unwrap(), selection);
    echo(&mut stream, b'c');

    let mut next = TcpStream::connect_timeout(&mixed, LIMIT).unwrap();
    next.set_read_timeout(Some(LIMIT)).unwrap();
    next.write_all(b"CONNECT 192.0.2.1:443 HTTP/1.1\r\nHost: 192.0.2.1:443\r\n\r\n")
        .unwrap();
    // MeowZ acknowledges CONNECT before it dials the upstream.
    let mut next = BufReader::new(next);
    loop {
        let mut line = String::new();
        match next.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) if line == "\r\n" => {
                match next.read(&mut [0]) {
                    Ok(0) => {}
                    Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {}
                    result => panic!("REJECT did not close the new stream: {result:?}"),
                }
                break;
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => break,
            Err(e) => panic!("missing REJECT result: {e}"),
        }
    }
    server.join().unwrap();
    upstream_control.set_nonblocking(true).unwrap();
    assert_eq!(
        upstream_control.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[cfg(unix)]
#[test]
fn managed_rules_survive_missing_mihomo_cache_and_untrusted_urls_are_rejected() {
    let (_dir, p) = fixture();
    let yaml = crate::presets::PRESET_SMART_RU_LITE_YAML;
    let altered = yaml.replace("cdn.jsdelivr.net", "invalid.example");
    let binary = Path::new("/usr/bin/true");
    let error = prepare(&p, &altered, binary, None, LIMIT).err().unwrap();
    assert!(error.contains("geosite-private.mrs"), "{error}");
    let cfg: serde_yaml_ng::Value = serde_yaml_ng::from_str(yaml).unwrap();
    let home = p.cfg_dir.join("meowz");
    fs::create_dir_all(home.join("rule-sets")).unwrap();
    fs::write(p.cfg_dir.join("managed-core.txt"), "meowz").unwrap();
    for (_, spec) in cfg["rule-providers"].as_mapping().unwrap() {
        let path = spec["path"].as_str().unwrap();
        fs::write(home.join(path), path).unwrap();
    }
    let staged = prepare(&p, yaml, binary, None, LIMIT).unwrap();
    for (_, spec) in cfg["rule-providers"].as_mapping().unwrap() {
        let path = spec["path"].as_str().unwrap();
        assert_eq!(fs::read_to_string(staged.0.join(path)).unwrap(), path);
    }
    assert!(!p.cfg_dir.join("rule-sets").exists());
    let sub = "proxy-providers: {sub: {path: ./sub.txt}}\nrules: ['MATCH,DIRECT']";
    assert!(prepare(&p, sub, binary, None, LIMIT).err().unwrap().contains("sub.txt"));
}

#[test]
#[ignore = "downloads public smart-ru-lite lists and requires TEST_MEOWZ, no TUN"]
fn cold_lite_profile() {
    let (_dir, p) = fixture();
    let binary = fs::canonicalize(std::env::var_os("TEST_MEOWZ").unwrap()).unwrap();
    let profile = format!(
        "tun: {{enable: false}}\nproxies: [{{name: sample, type: http, server: 127.0.0.1, port: 1}}]\n{}",
        crate::presets::PRESET_SMART_RU_LITE_YAML
    );
    let yaml = meowz::adapt(&profile).unwrap();
    let staged = prepare(&p, &yaml, &binary, None, Duration::from_secs(15)).unwrap();
    let cfg: serde_yaml_ng::Value = serde_yaml_ng::from_str(&yaml).unwrap();
    for (_, spec) in cfg["rule-providers"].as_mapping().unwrap() {
        assert!(staged.0.join(spec["path"].as_str().unwrap()).is_file());
    }
    assert!(!p.cfg_dir.join("rule-sets").exists());
    assert_eq!(fs::read_to_string(p.config_yaml()).unwrap(), "original");
}

#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "requires TEST_MEOWZ and public rule lists, loopback only, no TUN"]
fn local_smart_preset_round_trip() {
    let (_dir, p) = fixture();
    let binary = fs::canonicalize(std::env::var_os("TEST_MEOWZ").unwrap()).unwrap();
    let addr = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let mut service = Local {
        paths: &p,
        binary: binary.clone(),
        url: format!("http://{addr}"),
        child: None,
        fail_api: false,
    };
    fs::create_dir(p.cfg_dir.join("meowz")).unwrap();
    fs::write(p.cfg_dir.join("managed-core.txt"), "meowz\n").unwrap();
    for (index, (preset, template)) in [
        ("smart-ru-lite", crate::presets::PRESET_SMART_RU_LITE_YAML),
        ("smart-ru", crate::presets::PRESET_SMART_RU_YAML),
        ("smart-ru-lite", crate::presets::PRESET_SMART_RU_LITE_YAML),
    ].into_iter().enumerate() {
        assert!(tun_enabled(&p, preset));
        let profile = format!(
            "external-controller: {addr}\ntun: {{enable: false}}\ndns: {{enable: false}}\nproxies: [{{name: sample, type: http, server: 127.0.0.1, port: 1}}]\n{template}"
        );
        let yaml = meowz::adapt(&profile).unwrap();
        let staged = prepare(&p, &yaml, &binary, None, Duration::from_secs(30)).unwrap();
        let files = vec![(p.preset_txt(), preset.into()), (p.config_yaml(), profile)];
        reload::install_profile(&p, &mut service, staged, files, (index > 0).then_some(preset)).unwrap();
        if index == 0 {
            service.start(MeowZ).unwrap();
            service.choose("Зарубежные сайты", "sample").unwrap();
        }
        let groups = service.groups().unwrap();
        assert_eq!(groups["Зарубежные сайты"].as_deref(), Some("sample"));
        assert_eq!(groups.contains_key("🎮 Игры"), preset == "smart-ru");
        assert_eq!(get_preset(&p), preset);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn mac_meowz_recovers_registered_job_in_one_start() {
    for registered in [false, true] {
        let mut calls = Vec::new();
        bootstrap_meowz(PLIST, JOB, registered, || Ok(None), |action, args| {
            calls.push(format!("{action} {}", args.join(" ")));
            Ok(())
        }).unwrap();
        let mut expected = Vec::new();
        if registered {
            expected.push(format!("bootout {JOB}"));
        }
        expected.push(format!("bootstrap system {PLIST}"));
        assert_eq!(calls, expected);
    }
    for active in [MeowZ, Mihomo] {
        let result = bootstrap_meowz(PLIST, JOB, true, || Ok(Some(active)), |_, _| {
            panic!("must not unload a running service")
        });
        assert_eq!(result.is_ok(), active == MeowZ);
    }
    let result = bootstrap_meowz(PLIST, JOB, true, || Ok(None), |action, _| {
        assert_eq!(action, "bootout");
        Err("bootout failed".into())
    });
    assert!(result.is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn process_snapshot_preserves_conflicts_and_errors() {
    let read = |mask| snapshot_core(mask, || panic!("unexpected fallback"));
    assert_eq!(read(0), Ok(None));
    assert_eq!(read(1), Ok(Some(Mihomo)));
    assert_eq!(read(2), Ok(Some(MeowZ)));
    assert!(read(3).is_err());
    assert_eq!(snapshot_core(-1, || Ok(2)), Ok(Some(MeowZ)));
    assert!(snapshot_core(-1, || Err("pgrep".into())).is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn macos_core_check_reads_flags_only_from_argv() {
    extern "C" {
        fn ml_core_check(pid: libc::pid_t) -> libc::c_int;
    }
    // cat accepts these flags and waits on stdin without starting a VPN.
    for (flag, expected) in [("-t", 1), ("-v", 1), ("-u", 0)] {
        let mut child = Command::new("/bin/cat")
            .arg(flag)
            .env("TEST_FLAG", "-t")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        // SAFETY: the helper accepts a PID by value.
        let check = unsafe { ml_core_check(child.id() as libc::pid_t) };
        assert!(child.wait().unwrap().success());
        assert_eq!(check, expected, "{flag}");
    }
}

#[test]
fn kernel_update_restores_files_and_selections_after_failed_start() {
    for fault in ["", "once"] {
        let (_dir, paths) = fixture();
        let mut service = Fake {
            active: Some(MeowZ),
            selected: "second".into(),
            startup: Some(MeowZ),
            fault,
            ..Default::default()
        };
        let work = PrivateDir::new(&paths.cfg_dir).unwrap();
        let mut files = Vec::new();
        for name in ["meowz.exe", "wintun.dll"] {
            let dest = paths.cfg_dir.join(name);
            let new = work.0.join(name);
            fs::write(&dest, "old").unwrap();
            fs::write(&new, "new").unwrap();
            files.push((dest, new));
        }
        let result = replace_running_files(&mut service, work, files);
        assert_eq!(result.is_err(), fault == "once");
        for name in ["meowz.exe", "wintun.dll"] {
            assert_eq!(fs::read_to_string(paths.cfg_dir.join(name)).unwrap(),
                if fault == "once" { "old" } else { "new" });
        }
        assert_eq!(service.selected, "second");
        assert_eq!(service.active, Some(MeowZ));
        assert_eq!(service.startup, Some(MeowZ));
    }
}
