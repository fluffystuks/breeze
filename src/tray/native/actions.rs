#[cfg(target_os = "linux")]
use super::select_core;
#[cfg(any(windows, target_os = "macos"))]
use super::tools;
use super::{
    cached_update, check_client_update, fetch_state, percent_encode, subscription_result,
    tray_command, Dialog, Paths, Toast, UserEvent,
};
#[cfg(target_os = "macos")]
use super::{core_switch, login_failure, login_start, preferences, Core, Duration};
use crate::{api::api_get, presets::set_mode, system::cmd_off};
use std::thread;
use tao::event_loop::EventLoopProxy;

#[derive(Debug, PartialEq)]
pub(super) enum MenuAction {
    Quit,
    Dashboard,
    ToggleCheck,
    Check,
    #[cfg(any(windows, target_os = "macos"))]
    Servers,
    #[cfg(any(windows, target_os = "macos"))]
    Appearance(String),
    #[cfg(any(windows, target_os = "macos"))]
    Tool(String),
    #[cfg(any(windows, target_os = "macos"))]
    Preference(String),
    Run(Job),
}

#[derive(Debug, PartialEq)]
pub(super) enum Job {
    Start(bool),
    Stop,
    Subscription,
    Ping,
    Mode(String),
    Node(String),
    #[cfg(target_os = "linux")]
    Core(String),
    Check(u64),
    Upgrade,
}

impl MenuAction {
    pub fn parse(id: &str) -> Option<Self> {
        use MenuAction::*;
        Some(match id {
            "quit" => Quit,
            "ui" => Dashboard,
            "toggle_autocheck" => ToggleCheck,
            "check_update" => Check,
            "vpn_on" => Run(Job::Start(false)),
            #[cfg(target_os = "macos")]
            "login_on" => Run(Job::Start(true)),
            "vpn_off" => Run(Job::Stop),
            "update_sub" => Run(Job::Subscription),
            "ping" => Run(Job::Ping),
            "upgrade_client" => Run(Job::Upgrade),
            #[cfg(any(windows, target_os = "macos"))]
            "servers" => Servers,
            _ => match id.split_once(':')? {
                ("mode", mode @ ("rule" | "global" | "direct")) => Run(Job::Mode(mode.into())),
                ("node", name) if !name.is_empty() => Run(Job::Node(name.into())),
                #[cfg(any(windows, target_os = "macos"))]
                ("appearance", value) => Appearance(value.into()),
                #[cfg(any(windows, target_os = "macos"))]
                ("tool", value) => Tool(value.into()),
                #[cfg(any(windows, target_os = "macos"))]
                ("core", _) => Tool(id.into()),
                #[cfg(any(windows, target_os = "macos"))]
                ("pref", value) => Preference(value.into()),
                #[cfg(target_os = "linux")]
                ("core", core) => Run(Job::Core(core.into())),
                _ => return None,
            },
        })
    }
}

#[test]
fn menu_ids_keep_payload_and_reject_unknown_actions() {
    use MenuAction::*;
    assert_eq!(
        MenuAction::parse("node:NL:443"),
        Some(Run(Job::Node("NL:443".into())))
    );
    assert_eq!(
        MenuAction::parse("mode:direct"),
        Some(Run(Job::Mode("direct".into())))
    );
    assert_eq!(MenuAction::parse("mode:unknown"), None);
    assert_eq!(MenuAction::parse("hdr"), None);
    #[cfg(any(windows, target_os = "macos"))]
    assert_eq!(
        MenuAction::parse("core:meowz"),
        Some(Tool("core:meowz".into()))
    );
}

type Proxy = EventLoopProxy<UserEvent>;

pub(super) fn execute(
    job: Job,
    paths: Paths,
    reply: Proxy,
    group: String,
    previous_update: String,
) {
    match job {
        #[cfg(target_os = "linux")]
        Job::Core(id) => {
            let result = select_core(&paths, &id);
            let mut fresh = fetch_state(&paths, &previous_update);
            if let Err(e) = result {
                fresh.core_error = Some(e);
            }
            let _ = reply.send_event(UserEvent::StateUpdated(fresh));
            return;
        }
        Job::Start(login) => return connect(&paths, &reply, &previous_update, login),
        Job::Stop => {
            if cmd_off(&paths) == 0 {
                let _ = reply.send_event(UserEvent::Toast(Toast::off()));
            }
        }
        Job::Subscription => {
            let result = crate::config::try_update_and_reload(&paths, None, None);
            let fresh = result
                .is_ok()
                .then(|| fetch_state(&paths, &previous_update));
            let toast = subscription_result(result, fresh.as_ref().and_then(|st| st.server_count));
            let _ = reply.send_event(UserEvent::Toast(toast));
            if let Some(state) = fresh {
                let _ = reply.send_event(UserEvent::StateUpdated(state));
            }
            return;
        }
        Job::Ping => {
            let enc = percent_encode(&group);
            let _ = api_get(
        &paths,
        &format!("/group/{enc}/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000"),
        8,
    );
        }
        Job::Mode(mode) => {
            if let Err(e) = set_mode(&paths, &mode) {
                eprintln!("{e}");
                #[cfg(any(windows, target_os = "macos"))]
                let _ = reply.send_event(UserEvent::Toast(Toast::settings_error(&e)));
            }
        }
        Job::Node(node) => {
            if let Err(e) = crate::api::switch_node(&paths, &group, &node) {
                eprintln!("Не удалось переключить сервер: {e}");
            }
        }
        Job::Check(id) => {
            let found = check_client_update(&paths);
            let _ = reply.send_event(UserEvent::CheckDone(id, found.clone()));
            #[cfg(any(windows, target_os = "macos"))]
            if found.as_deref() == Some("") {
                tools::offer_meowz(&paths);
            }
            let fresh = fetch_state(&paths, found.as_deref().unwrap_or(&previous_update));
            let _ = reply.send_event(UserEvent::StateUpdated(fresh));
            return;
        }
        Job::Upgrade => return upgrade(&paths, &reply),
    }
    let fresh = fetch_state(&paths, &previous_update);
    let _ = reply.send_event(UserEvent::StateUpdated(fresh));
}

fn connect(paths: &Paths, reply: &Proxy, previous_update: &str, _login: bool) {
    use crate::system::{start_with_feedback, LifecycleError};
    #[cfg(target_os = "macos")]
    let outcome = if _login && matches!(core_switch::managed(paths), Ok(Core::MeowZ)) {
        let began = std::time::Instant::now();
        let mut log = String::new();
        login_start(
            |cached| {
                let attempt = core_switch::start_meowz(paths, false, cached);
                if let Err(error) = &attempt {
                    log.push_str(&format!("reason={}\n", login_failure(error)));
                }
                let result = i32::from(attempt.is_err());
                log.push_str(&format!(
                    "cached={cached} result={result} elapsed_ms={}\n",
                    began.elapsed().as_millis()
                ));
                let _ =
                    crate::paths::write_utf8_file(&paths.cfg_dir.join("tray-connect.log"), &log);
                attempt
            },
            || {
                thread::sleep(Duration::from_secs(3));
                paths.cfg_dir.join(preferences::CONNECT).exists()
                    && matches!(core_switch::managed(paths), Ok(Core::MeowZ))
                    && matches!(core_switch::observed(paths), Ok(None))
            },
        )
        .map_err(LifecycleError::Other)
    } else {
        start_with_feedback(paths, false)
    };
    #[cfg(not(target_os = "macos"))]
    let outcome = start_with_feedback(paths, false);
    let update = cached_update(paths);
    let fresh = fetch_state(paths, &update);
    let success = outcome.is_ok();
    let started = matches!(outcome, Ok(true));
    match outcome {
        Err(LifecycleError::MihomoService(_)) => {
            let _ = reply.send_event(UserEvent::Ask(Dialog::Startup));
        }
        Err(LifecycleError::Other(_)) => {
            let reason = if !paths.config_yaml().exists() {
                "Нет готового профиля VPN"
            } else {
                "Не удалось включить VPN. Проверьте профиль и службу"
            };
            let _ = reply.send_event(UserEvent::Toast(Toast::connection_error(reason)));
        }
        Ok(_) => {}
    }
    let _ = reply.send_event(UserEvent::StartFinished {
        state: fresh,
        success,
    });
    if started {
        let (version, notify) = super::startup_update(paths, check_client_update);
        if notify && version != previous_update {
            let _ = reply.send_event(UserEvent::Toast(Toast::available(&version)));
        }
        if version != update {
            let _ = reply.send_event(UserEvent::StartupUpdate(version));
        }
    } else if success && !update.is_empty() && update != previous_update {
        let _ = reply.send_event(UserEvent::Toast(Toast::available(&update)));
    }
}

fn upgrade(_paths: &Paths, reply: &Proxy) {
    let report = |message: &'static str, failed| {
        let _ = reply.send_event(UserEvent::Notice(message, failed));
    };
    report("Скачиваем клиент…", false);
    if let Ok(mut updater) = tray_command() {
        let log_path = _paths.cfg_dir.join("client-upgrade.log");
        let log = std::fs::File::create(&log_path);
        let logging = log.is_ok();
        if let Ok(log) = log {
            updater.stderr(log);
        }
        updater
            .env("MIHOMO_TRAY_UPGRADE", "1")
            .args(["upgrade", "client"]);
        #[cfg(any(windows, target_os = "macos"))]
        let result = updater
            .stdout(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut child| {
                use std::io::{BufRead, BufReader};
                if let Some(output) = child.stdout.take() {
                    let events = reply.clone();
                    // A launched service can inherit the pipe. Wait only for the updater.
                    thread::spawn(move || {
                        for line in BufReader::new(output).lines().map_while(Result::ok) {
                            let stage = match line.as_str() {
                                "Проверяем клиент…" => "Проверяем клиент…",
                                "Скачиваем Breeze Core…" => "Скачиваем Breeze Core…",
                                "Проверяем Breeze Core…" => "Проверяем Breeze Core…",
                                "Переподключаем Breeze Core…" => "Переподключаем Breeze Core…",
                                _ => continue,
                            };
                            let _ = events.send_event(UserEvent::Notice(stage, false));
                        }
                    });
                }
                child.wait()
            });
        #[cfg(target_os = "linux")]
        let result = updater.status();
        match result {
            Ok(status) if status.success() => {
                let _ = reply.send_event(UserEvent::UpgradeFinished);
                return;
            }
            Ok(_) if logging => {
                let error = std::fs::read_to_string(log_path).unwrap_or_default();
                let message = match error.lines().last().unwrap_or_default() {
                    line if line.starts_with("Не удалось проверить последнюю версию") =>
                        "Не удалось проверить версию на GitHub",
                    line if line.starts_with("Ошибка загрузки SHA256SUMS") =>
                        "Не удалось скачать контрольные суммы",
                    line if line.starts_with("Ошибка скачивания") =>
                        "Не удалось скачать клиент с GitHub",
                    _ => "Ошибка обновления. См. client-upgrade.log",
                };
                report(message, true);
                return;
            }
            _ => {}
        }
    }
    report("Не удалось обновить клиент", true);
}
