use crate::paths::Paths;

#[cfg(any(windows, target_os = "macos"))]
mod events;

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn signal(paths: &Paths) {
    events::signal(paths);
}
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use native::kernel_dialog;

#[cfg(all(debug_assertions, any(target_os = "macos", windows)))]
pub(crate) use native::toast::preview;

#[cfg(not(any(target_os = "macos", windows, feature = "linux-tray")))]
pub fn run_tray(_paths: &Paths) -> i32 {
    eprintln!("Для системного трея на Linux нужна сборка с --features linux-tray.");
    1
}

#[cfg(any(target_os = "macos", windows, feature = "linux-tray"))]
pub fn run_tray(paths: &Paths) -> i32 {
    // Older Run entries launch "vpn.exe tray run" directly in a console.
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn FreeConsole() -> i32;
        }
        // SAFETY: no arguments, affects only this process. A background
        // launch may already have no console attached.
        unsafe {
            FreeConsole();
        }
        let replacing = std::env::var_os("MIHOMO_TRAY_PREVIOUS_VERSION").is_some();
        match claim_tray("Local\\mihomo-lite-tray", replacing) {
            Ok(Some(guard)) => {
                let _guard = guard;
                return native::run(paths.clone());
            }
            Ok(None) => return 0,
            Err(_) => return 1,
        }
    }
    #[cfg(not(windows))]
    native::run(paths.clone())
}

#[cfg(windows)]
fn claim_tray(name: &str, replacing: bool) -> std::io::Result<Option<std::os::windows::io::OwnedHandle>> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
        System::Threading::CreateMutexW,
    };

    let name: Vec<_> = name.encode_utf16().chain([0]).collect();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        // SAFETY: NUL-terminated name, default security. Each successful call
        // returns a handle owned by this process, even for an existing mutex.
        let (handle, existed) = unsafe {
            let raw = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if raw.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let existed = GetLastError() == ERROR_ALREADY_EXISTS;
            (OwnedHandle::from_raw_handle(raw), existed)
        };
        if !existed {
            return Ok(Some(handle));
        }
        // The previous tray spawns its successor before exiting. Our duplicate
        // handle would itself keep the named object alive during the wait.
        drop(handle);
        if !replacing || std::time::Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[cfg(windows)]
#[test]
fn tray_replacement_waits_for_previous_instance() {
    let name = format!("Local\\mihomo-lite-test-{}", std::process::id());
    let first = claim_tray(&name, false).unwrap().unwrap();
    assert!(claim_tray(&name, false).unwrap().is_none());
    let retiring = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        drop(first);
    });
    let _next = claim_tray(&name, true).unwrap().unwrap();
    retiring.join().unwrap();
    assert!(claim_tray(&name, false).unwrap().is_none());
}

#[cfg(any(target_os = "macos", windows, feature = "linux-tray"))]
mod native {
    mod appearance;
    mod catalogue;
    mod selection;
    mod client;
    mod icon;
    mod menu;
    mod actions;
    use actions::{Job, MenuAction};
    #[cfg(any(windows, target_os = "macos"))]
    mod preferences;
    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn kernel_dialog(prompt: &str, confirm: bool) -> Result<bool, String> {
        if confirm {
            return Ok(preferences::dialog("confirm", prompt, "")?.is_some());
        }
        report::window("Обновление Breeze Core", prompt, false).map_err(str::to_string)?;
        Ok(false)
    }
    #[cfg(any(windows, target_os = "macos"))]
    mod setup;
    #[cfg(any(windows, target_os = "macos"))]
    mod servers;
    #[cfg(any(windows, target_os = "macos"))]
    mod report;
    #[cfg(any(windows, target_os = "macos"))]
    mod tools;
    mod notify;
    pub(super) mod toast;
    #[cfg(windows)]
    mod tweed_win;
    use toast::{Center, Dialog, Toast};
    #[cfg(target_os = "macos")]
    mod panel;

    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    #[cfg(test)]
    use serde_json::json;
    use tao::event::Event;
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tray_icon::menu::{MenuEvent, MenuId};
    use tray_icon::TrayIconBuilder;

    use crate::api::{
        percent_encode, tray_get,
    };
    use crate::paths::{Paths, VERSION};
    use crate::system::{
        check_client_update, is_update_check_enabled, is_version_greater, open_web_ui,
        read_update_state, set_update_check_enabled,
    };
    use crate::{
        core::Core,
        system::core_switch::{self, CoreInfo},
    };

    #[derive(Debug, Clone, PartialEq)]
    struct TrayState {
        checking: bool,
        connecting: bool,
        subscriptions_modified: Option<std::time::SystemTime>,
        cores: Option<CoreInfo>,
        core_error: Option<String>,
        process_error: Option<String>,
        tun_enabled: Option<bool>,
        running: bool,
        api_ok: bool,
        catalogue_incomplete: bool,
        mode: String,
        group: String,
        server: String,
        endpoint: Option<String>,
        server_count: Option<usize>,
        current: String,
        chain: Vec<String>,
        nodes: Vec<String>,
        servers: Vec<String>,
        protocols: HashMap<String, String>,
        // No entry means untested. The controller returns zero for a failed probe.
        delays: HashMap<String, u64>,
        available_update: String,
    }

    impl Default for TrayState {
        fn default() -> Self {
            Self {
                checking: false,
                connecting: false,
                subscriptions_modified: None,
                cores: None,
                core_error: None,
                process_error: None,
                tun_enabled: None,
                running: false,
                api_ok: false,
                catalogue_incomplete: false,
                mode: "off".to_string(),
                group: String::new(),
                server: String::new(),
                endpoint: None,
                server_count: None,
                current: String::new(),
                chain: Vec::new(),
                nodes: Vec::new(),
                servers: Vec::new(),
                protocols: HashMap::new(),
                delays: HashMap::new(),
                available_update: String::new(),
            }
        }
    }

    #[derive(Debug, PartialEq)]
    enum Indicator {
        Off,
        Checking,
        Connecting,
        Error,
        ApiUnavailable,
        TunDisabled,
        TunUnknown,
        Direct,
        Active,
    }

    impl TrayState {
        fn connection_ready(&self) -> bool {
            self.api_ok && self.tun_enabled == Some(true)
        }

        fn status(&self) -> Indicator {
            if self.connecting {
                Indicator::Connecting
            } else if self.checking {
                Indicator::Checking
            } else if self.process_error.is_some() || self.core_error.is_some() {
                Indicator::Error
            } else if !self.running {
                Indicator::Off
            } else if !self.api_ok {
                Indicator::ApiUnavailable
            } else if self.tun_enabled == Some(false) {
                Indicator::TunDisabled
            } else if self.tun_enabled.is_none() {
                Indicator::TunUnknown
            } else if self.mode == "direct" {
                Indicator::Direct
            } else {
                Indicator::Active
            }
        }

        fn light(&self) -> &'static str {
            match self.status() {
                Indicator::Connecting | Indicator::Checking => "WAIT",
                Indicator::Error | Indicator::ApiUnavailable | Indicator::TunDisabled | Indicator::TunUnknown => "ERR",
                Indicator::Off | Indicator::Direct => "OFF",
                Indicator::Active => "ON",
            }
        }

        fn status_text(&self, status: &Indicator) -> &str {
            match status {
                Indicator::Connecting => "Подключение…",
                Indicator::Checking => "Проверка подключения…",
                Indicator::Error => self.process_error.as_deref().or(self.core_error.as_deref()).unwrap_or("Ошибка ядра"),
                Indicator::Off => "Выключен",
                Indicator::ApiUnavailable => "API недоступен",
                Indicator::TunDisabled => "TUN выключен",
                Indicator::TunUnknown => "Состояние TUN неизвестно",
                Indicator::Direct => "Пауза (Direct)",
                Indicator::Active => &self.server,
            }
        }

        fn indicator(&self) -> (Indicator, String) {
            let status = self.status();
            let text = format!("Breeze: {}", self.status_text(&status));
            (status, text)
        }
    }

    #[test]
    fn tray_indicator_tracks_startup_and_mode() {
        let mut state = TrayState::default();
        assert_eq!(state.indicator().0, Indicator::Off);
        state.running = true;
        assert_eq!(state.indicator().0, Indicator::ApiUnavailable);
        state.api_ok = true;
        state.tun_enabled = Some(true);
        state.mode = "rule".into();
        state.server = "Test".into();
        assert_eq!(
            state.indicator(),
            (Indicator::Active, "Breeze: Test".into())
        );
        state.mode = "direct".into();
        assert_eq!(state.indicator().0, Indicator::Direct);
        state.tun_enabled = Some(false);
        assert_eq!(state.indicator().0, Indicator::TunDisabled);
        assert_eq!(state.light(), "ERR");
        assert_eq!(menu::status_label(&state), "TUN выключен");
    }

    enum UserEvent {
        #[cfg(any(windows, target_os = "macos"))]
        Setup(setup::Event),
        #[cfg(any(windows, target_os = "macos"))]
        Servers(servers::ResultEvent),
        StateUpdated(TrayState),
        Polled(Arc<TrayState>, TrayState),
        MenuClicked(MenuId),
        RefreshClient,
        StartupUpdate(String),
        Notice(&'static str, bool),
        StartFinished { state: TrayState, success: bool },
        Toast(Toast),
        ToastInput(toast::Input),
        #[cfg(windows)]
        StartupReady,
        #[cfg(any(windows, target_os = "macos"))]
        PreferencesReady(Option<&'static str>),
        CheckDone(u64, Option<String>),
        Ask(Dialog),
        Answer(Option<&'static str>),
        UpgradeFinished,
        #[cfg(windows)]
        TweedClick(tray_icon::Rect, i32, i32),
        #[cfg(any(windows, target_os = "macos"))]
        ThemeChanged,
    }

    #[derive(serde::Deserialize)]
    struct Selection {
        now: String,
    }

    // Bound the number of per-group requests and refresh unusual chains in one call.
    fn can_reuse_nodes(st: &TrayState, mode: &str) -> bool {
        st.api_ok
            && !st.connecting
            && !st.catalogue_incomplete
            && !st.chain.is_empty()
            && st.chain.len() <= 4
            && (st.chain.len() == 1 || st.endpoint.as_deref() == Some(st.server.as_str()))
            && st.mode.eq_ignore_ascii_case(mode)
    }

    fn selection_unchanged(
        st: &TrayState,
        reader: impl std::io::Read,
        read: impl Fn(&str) -> Option<String>,
    ) -> bool {
        selection::matches(reader, &st.current, &st.nodes)
            && st
                .chain
                .windows(2)
                .all(|pair| read(&pair[0]).as_deref() == Some(pair[1].as_str()))
    }

    #[test]
    fn verifies_nested_groups_and_catalogue_membership() {
        let st = TrayState {
            running: true,
            api_ok: true,
            mode: "rule".into(),
            group: "PROXY".into(),
            server: "A".into(),
            current: "Auto".into(),
            endpoint: Some("A".into()),
            chain: vec!["Auto".into(), "Backup".into(), "A".into()],
            nodes: vec!["Auto".into()],
            ..TrayState::default()
        };
        assert!(can_reuse_nodes(&st, "Rule"));
        assert!(!can_reuse_nodes(&st, "direct"));
        let group = br#"{"now":"Auto","all":["Auto"]}"#.as_slice();
        for next in [Some("A"), Some("B"), Some("Nested"), None] {
            assert_eq!(
                selection_unchanged(&st, group, |name| match name {
                    "Auto" => Some("Backup".into()),
                    "Backup" => next.map(String::from),
                    _ => panic!("unexpected lookup"),
                }),
                next == Some("A")
            );
        }
        let changed = br#"{"now":"Auto","all":["Auto","New"]}"#.as_slice();
        assert!(!selection_unchanged(&st, changed, |_| unreachable!()));
        let mut deep = st.clone();
        deep.chain.extend(["B".into(), "C".into()]);
        assert!(!can_reuse_nodes(&deep, "Rule"));
    }

    #[test]
    fn thin_poll_ignores_unneeded_proxy_data() {
        let selection: Selection = serde_json::from_value(json!({
            "now": "A", "all": ["A", "B"], "history": [{"delay": 100}]
        }))
        .unwrap();
        assert_eq!(selection.now, "A");
        assert!(serde_json::from_value::<Selection>(json!({"all": []})).is_err());
    }

    fn fetch_state(paths: &Paths, update: &str) -> TrayState {
        poll(paths, update, None, None).expect("a full poll always returns state")
    }

    struct StartupTiming {
        start: std::time::Instant,
        process: Option<(Core, Duration)>,
        api: Option<Duration>,
    }

    fn poll(
        paths: &Paths,
        update: &str,
        previous: Option<&TrayState>,
        mut timing: Option<&mut StartupTiming>,
    ) -> Option<TrayState> {
        let info = CoreInfo::read(paths);
        #[cfg(any(windows, target_os = "macos"))]
        let observed = core_switch::observed_process().and_then(|(process, pid)| {
            super::events::watch_exit(pid);
            info.running(process)
        });
        #[cfg(target_os = "linux")]
        let observed = core_switch::observed(paths).and_then(|process| info.running(process));
        let mut st = TrayState {
            subscriptions_modified: paths.cfg_dir.join("subscriptions.json").metadata().and_then(|m| m.modified()).ok(),
            cores: Some(info),
            available_update: update.to_string(),
            ..TrayState::default()
        };
        match observed {
            Ok(Some(core)) => {
                st.running = true;
                if let Some(t) = timing.as_deref_mut() {
                    t.process.get_or_insert((core, t.start.elapsed()));
                }
            }
            Ok(None) => return Some(st),
            Err(e) => {
                st.process_error = Some(e);
                return Some(st);
            }
        }
        let Some(config) = tray_get::<crate::api::RuntimeConfig>(paths, "/configs") else {
            return Some(st);
        };
        let Some(mode) = config.mode.as_deref() else { return Some(st) };
        if let Some(t) = timing {
            t.api.get_or_insert(t.start.elapsed());
        }
        let previous = {
            st.tun_enabled = config.tun_state();
            previous.filter(|old| {
                old.subscriptions_modified == st.subscriptions_modified
                    && old.cores == st.cores
                    && old.core_error.is_none()
                    && old.tun_enabled == st.tun_enabled
            })
        };
        if let Some(old) = previous.filter(|old| can_reuse_nodes(old, mode)) {
            let path = format!("/proxies/{}", percent_encode(&old.group));
            if let Some(group) = crate::api::tray_reader(paths, &path) {
                if selection_unchanged(old, group, |name| {
                    let path = format!("/proxies/{}", percent_encode(name));
                    tray_get::<Selection>(paths, &path).map(|s| s.now)
                }) {
                    return (old.available_update != update).then(|| TrayState {
                        available_update: update.to_owned(),
                        ..old.clone()
                    });
                }
            }
        }
        st.api_ok = true;
        st.mode = mode.to_lowercase();

        if let Some(catalogue) = tray_get::<catalogue::Catalogue>(paths, "/proxies") {
            catalogue.apply(&mut st, || tray_get(paths, "/providers/proxies"));
        }

        Some(st)
    }

    fn startup_update(paths: &Paths, check: impl FnOnce(&Paths) -> Option<String>) -> (String, bool) {
        if matches!(is_update_check_enabled(paths), Ok(true)) {
            if let Some(version) = check(paths) {
                let notify = !version.is_empty() && matches!(is_update_check_enabled(paths), Ok(true));
                return (version, notify);
            }
        }
        (cached_update(paths), false)
    }

    #[test]
    fn startup_update_prefers_fresh_results_and_never_announces_cached_versions() {
        let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
        let paths = Paths {
            cfg_dir: dir.0.clone(),
            mihomo_bin: dir.0.join("mihomo"),
        };
        std::fs::write(paths.client_update_state(), "latest_version=99.0.0").unwrap();
        assert_eq!(startup_update(&paths, |_| Some("99.0.1".into())), ("99.0.1".into(), true));
        assert_eq!(startup_update(&paths, |_| Some(String::new())), (String::new(), false));
        assert_eq!(startup_update(&paths, |_| None), ("99.0.0".into(), false));
        set_update_check_enabled(&paths, false).unwrap();
        assert_eq!(startup_update(&paths, |_| panic!("disabled")), ("99.0.0".into(), false));
    }

    fn cached_update(paths: &Paths) -> String {
        let version = read_update_state(paths).latest_version;
        if version.len() <= 32
            && version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && is_version_greater(&version, VERSION)
        {
            version
        } else {
            String::new()
        }
    }

    fn tray_command() -> std::io::Result<std::process::Command> {
        let exe = crate::paths::client_executable()?;
        #[cfg(unix)]
        let mut cmd = std::process::Command::new(exe);
        #[cfg(windows)]
        let mut cmd = crate::windows::hidden(exe);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        Ok(cmd)
    }

    fn subscription_error_reason(text: &str) -> Option<&'static str> {
        Some(if text.starts_with("Не найден файл со ссылкой") {
            "Подписка не добавлена"
        } else if text.starts_with("Не удалось определить HWID") {
            "Не удалось определить HWID устройства"
        } else if text == "Истекло время загрузки подписки" {
            "Истекло время загрузки подписки"
        } else if text.starts_with("Не удалось подключиться к серверу подписки") {
            match text.split_once(": ").map(|(_, reason)| reason) {
                Some("Соединение оборвалось при согласовании TLS") => "Обрыв TLS при загрузке подписки",
                Some("Ошибка согласования TLS") => "Ошибка TLS при загрузке подписки",
                Some("Ошибка DNS") => "Ошибка DNS сервера подписки",
                Some("Истекло время подключения") => "Истекло время подключения к серверу подписки",
                _ => "Ошибка соединения с сервером подписки",
            }
        } else if text.starts_with("Ошибка: сервер не вернул ни Clash YAML") {
            "Формат ответа сервера не распознан"
        } else if text.starts_with("Не удалось заблокировать обновление")
        {
            "Обновление уже выполняется"
        } else if text.starts_with("Проверка не прошла") {
            "Профиль не прошёл проверку"
        } else if text.starts_with("Не удалось применить") {
            "Ядро не приняло новый профиль"
        } else {
            return None;
        })
    }

    fn subscription_result(result: Result<(), String>, count: Option<usize>) -> Toast {
        match result {
            Ok(()) => Toast::subscription(count),
            Err(error) => Toast::subscription_error(
                subscription_error_reason(&error).unwrap_or("Проверьте подключение и профиль подписки"),
            ),
        }
    }

    fn select_core(paths: &Paths, id: &str) -> Result<(), String> {
        if id == "install" {
            return crate::system::install_release_meowz(paths);
        }
        let core = Core::parse(id).ok_or("Неизвестное ядро")?;
        core_switch::select(paths, core)
    }

    #[cfg(unix)]
    #[test]
    fn tray_install_rejects_non_service_directory_without_switching() {
        let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
        let paths = Paths {
            cfg_dir: dir.0.clone(),
            mihomo_bin: dir.0.join("mihomo"),
        };
        let initial = CoreInfo::read(&paths);
        let error = select_core(&paths, "install").unwrap_err();
        assert!(error.contains("системной службе"), "{error}");
        assert_eq!(CoreInfo::read(&paths), initial);
    }

    #[test]
    fn tray_and_cli_share_preference_without_changing_the_managed_core() {
        let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
        let paths = Paths {
            cfg_dir: dir.0.clone(),
            mihomo_bin: dir.0.join("mihomo"),
        };
        let initial = CoreInfo::read(&paths);
        assert!(select_core(&paths, "invalid").is_err());
        assert_eq!(CoreInfo::read(&paths), initial);
        select_core(&paths, "meowz").unwrap();
        let selected = CoreInfo::read(&paths);
        assert_ne!(selected, initial);
        assert_eq!(selected.preferred, Ok(Core::MeowZ));
        assert_eq!(selected.managed, Ok(Core::Mihomo));
        assert_eq!(
            selected.summary(),
            "Ядро клиента: mihomo | Предпочтение: Breeze Core"
        );
        assert_eq!(selected.running(None), Ok(None));
        assert_eq!(selected.running(Some(Core::Mihomo)), Ok(Some(Core::Mihomo)));
        assert!(selected.running(Some(Core::MeowZ)).is_err());
        let lock = crate::config::update_lock(&paths).unwrap();
        assert!(select_core(&paths, "mihomo").is_err());
        assert_eq!(CoreInfo::read(&paths), selected);
        drop(lock);
        Core::Mihomo.save_preference(&paths).unwrap();
        assert_eq!(CoreInfo::read(&paths), initial);
    }

    fn tray_loop() -> tao::event_loop::EventLoop<UserEvent> {
        #[allow(unused_mut)]
        let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
        #[cfg(target_os = "macos")]
        {
            use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
            event_loop.set_activation_policy(ActivationPolicy::Accessory);
        }
        event_loop
    }

    #[cfg(target_os = "macos")]
    fn login_start<T, E>(
        mut start: impl FnMut(bool) -> Result<T, E>,
        retry: impl FnOnce() -> bool,
    ) -> Result<T, E> {
        let result = start(false);
        if result.is_err() && retry() {
            // The first attempt already refreshed the subscription.
            return start(true);
        }
        result
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn login_retries_once_with_saved_profile() {
        for (first, allowed, second) in [
            (Ok(()), true, Err(2)),
            (Err(1), false, Ok(())),
            (Err(1), true, Ok(())),
            (Err(1), true, Err(2)),
        ] {
            let mut attempts = Vec::new();
            let code = login_start(|cached| {
                attempts.push(cached);
                if cached { second } else { first }
            }, || allowed);
            if first.is_err() && allowed {
                assert_eq!(attempts, [false, true]);
                assert_eq!(code, second);
            } else {
                assert_eq!(attempts, [false]);
                assert_eq!(code, first);
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn login_failure(error: &str) -> &'static str {
        // Never persist arbitrary provider responses, URLs or API credentials.
        for reason in [
            "Не удалось заблокировать обновление", "Ошибка launchctl bootstrap",
            "Ошибка launchctl bootout", "не подтвердил готовность API",
            "Не подтверждён запуск ядра", "Не найден файл службы Breeze Core",
            "Ядро изменилось", "Обнаружены два ядра", "mihomo ещё запущен",
            "Не удалось подключиться к серверу подписки", "Проверка не прошла",
            "Истекло время", "config.yaml:", "Каталог профиля не соответствует системной службе",
        ] {
            if error.contains(reason) {
                return reason;
            }
        }
        "Неизвестная ошибка запуска"
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn login_diagnostics_do_not_copy_private_details() {
        assert_eq!(login_failure("Ошибка launchctl bootstrap: private"), "Ошибка launchctl bootstrap");
        assert_eq!(login_failure("https://example.invalid/private"), "Неизвестная ошибка запуска");
    }

    const STARTUP_WINDOW: Duration = Duration::from_secs(30);
    const RECONNECT_WINDOW: Duration = Duration::from_secs(10);

    // A restarted core can appear before its controller and TUN are ready.
    // Only a new transition can start the timer, never a repeated failed poll.
    fn reconnecting(
        previous: &TrayState,
        next: &TrayState,
        since: &mut Option<Instant>,
        now: Instant,
    ) -> bool {
        if !matches!(next.status(), Indicator::ApiUnavailable | Indicator::TunDisabled) {
            *since = None;
            return false;
        }
        if matches!(previous.status(), Indicator::Active | Indicator::Direct | Indicator::Off) {
            *since = Some(now);
        }
        since.is_some_and(|start| now.duration_since(start) < RECONNECT_WINDOW)
    }

    #[test]
    fn restart_retries_until_ready_or_timeout() {
        let now = Instant::now();
        let mut since = None;
        let active = TrayState { running: true, api_ok: true, tun_enabled: Some(true), ..Default::default() };
        let offline = TrayState { running: true, ..Default::default() };
        let mut waiting = offline.clone();
        waiting.connecting = reconnecting(&active, &offline, &mut since, now);
        assert_eq!(waiting.light(), "WAIT");
        assert_eq!(menu::status_label(&waiting), "Подключение…");
        let tun = TrayState { tun_enabled: Some(false), ..active.clone() };
        assert!(reconnecting(&waiting, &tun, &mut since, now + Duration::from_secs(1)));
        assert!(reconnecting(&waiting, &offline, &mut since, now + Duration::from_secs(8)));
        assert!(!reconnecting(&waiting, &active, &mut since, now + Duration::from_secs(9)));
        assert!(since.is_none());
        assert_eq!(active.light(), "ON");

        assert!(reconnecting(&active, &offline, &mut since, now));
        let deadline = now + RECONNECT_WINDOW;
        assert!(!reconnecting(&waiting, &offline, &mut since, deadline));
        assert!(!reconnecting(&offline, &offline, &mut since, deadline + Duration::from_secs(1)));
        assert_eq!(offline.light(), "ERR");
        assert!(!reconnecting(&active, &TrayState::default(), &mut since, now));
        let failed = TrayState { core_error: Some("failed".into()), ..offline };
        assert!(!reconnecting(&active, &failed, &mut since, now));
    }

    const FULL_INTERVAL: Duration = Duration::from_secs(if cfg!(target_os = "linux") { 120 } else { 300 });

    fn next_check(delay: Duration, elapsed: Duration) -> Duration {
        delay.min(FULL_INTERVAL.saturating_sub(elapsed))
    }

    #[test]
    fn missed_notifications_still_force_catalogue_refresh() {
        let minute = Duration::from_secs(60);
        let remaining = Duration::from_secs(9);
        assert_eq!(next_check(minute, Duration::ZERO), minute);
        assert_eq!(next_check(minute, FULL_INTERVAL - remaining), remaining);
        assert_eq!(next_check(minute, FULL_INTERVAL + minute), Duration::ZERO);
    }

    fn poll_delay(stable: &mut u8, state: &TrayState, changed: bool) -> Duration {
        let idle = state.connection_ready() || (!state.running && !state.checking);
        if changed || state.connecting || !idle
            || state.catalogue_incomplete || state.process_error.is_some() || state.core_error.is_some()
        {
            *stable = 0;
        } else {
            *stable = stable.saturating_add(1);
        }
        if state.connecting {
            Duration::from_secs(1)
        } else if *stable >= 3 {
            Duration::from_secs(if cfg!(target_os = "linux") { 24 } else { 60 })
        } else {
            Duration::from_secs(12)
        }
    }

    #[test]
    fn slow_poll_only_after_three_stable_checks() {
        let mut stable = 0;
        let mut st = TrayState { running: true, api_ok: true, tun_enabled: Some(true), ..Default::default() };
        let slow = if cfg!(target_os = "linux") { 24 } else { 60 };
        for secs in [12, 12, slow, slow] {
            assert_eq!(poll_delay(&mut stable, &st, false).as_secs(), secs);
        }
        assert_eq!(poll_delay(&mut stable, &st, true).as_secs(), 12);
        st.tun_enabled = Some(false);
        for _ in 0..5 {
            assert_eq!(poll_delay(&mut stable, &st, false).as_secs(), 12);
        }
        st.connecting = true;
        assert_eq!(poll_delay(&mut stable, &st, false).as_secs(), 1);
    }

    fn startup_retry(elapsed: Duration, api_ok: bool) -> bool {
        !api_ok && elapsed < STARTUP_WINDOW
    }

    #[test]
    fn api_can_respond_before_tun_is_ready() {
        let mut st = TrayState { running: true, api_ok: true, tun_enabled: Some(false), ..Default::default() };
        assert!(!st.connection_ready());
        st.connecting = true;
        assert_eq!(st.light(), "WAIT");
        st.connecting = false;
        assert_eq!(st.light(), "ERR");
        st.tun_enabled = Some(true);
        assert!(st.connection_ready());
        assert_eq!(st.light(), "ON");
        st.tun_enabled = None;
        assert!(!st.connection_ready());
        assert_eq!(st.status(), Indicator::TunUnknown);
    }

    #[test]
    fn startup_polling_is_bounded() {
        let initial = TrayState { checking: true, ..TrayState::default() };
        assert_eq!(initial.light(), "WAIT");
        assert!(initial.indicator().1.contains("Проверка"));
        assert!(startup_retry(Duration::ZERO, false));
        assert!(!startup_retry(Duration::ZERO, true));
        assert!(startup_retry(Duration::from_secs(27), false));
        assert!(!startup_retry(STARTUP_WINDOW, false));
        let waiting = TrayState { running: true, connecting: true, ..TrayState::default() };
        assert_eq!(waiting.light(), "WAIT");
        assert_eq!(menu::status_label(&waiting), "Подключение…");
        assert!(waiting.indicator().1.contains("Подключение"));
    }

    fn notifications(paths: &Paths, toast: &Toast) -> bool {
        #[cfg(any(windows, target_os = "macos"))]
        return toast.visible_in(preferences::Notifications::load(paths));
        #[cfg(target_os = "linux")]
        { let _ = (paths, toast); true }
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn run_tool(
        paths: Paths,
        reply: tao::event_loop::EventLoopProxy<UserEvent>,
        change: impl FnOnce(&Paths) -> Result<Option<&'static str>, &'static str> + Send + 'static,
    ) {
        thread::spawn(move || {
            let result = change(&paths);
            if let Ok(Some(message)) = result {
                let _ = reply.send_event(UserEvent::Toast(Toast::completed(message)));
            }
            let fresh = fetch_state(&paths, &cached_update(&paths));
            let _ = reply.send_event(UserEvent::StateUpdated(fresh));
            let _ = reply.send_event(UserEvent::PreferencesReady(result.err()));
        });
    }

    pub fn run(paths: Paths) -> i32 {
        let started_at = std::time::Instant::now();
        let running_client = client::RunningClient::detect();
        let event_loop = tray_loop();
        let proxy = event_loop.create_proxy();

        #[cfg(any(windows, target_os = "macos"))]
        appearance::load(&paths);
        let initial_state = Arc::new(TrayState { checking: true, ..TrayState::default() });
        let mut light = initial_state.light();
        let (_, mut tooltip) = initial_state.indicator();
        let mut notice = String::new();
        let just_updated = std::env::var("MIHOMO_TRAY_PREVIOUS_VERSION")
            .is_ok_and(|old| is_version_greater(VERSION, &old));
        if just_updated {
            notice = format!("Клиент обновлён до v{VERSION}");
            let _ = proxy.send_event(UserEvent::Toast(Toast::updated()));
        }

        let mut builder = TrayIconBuilder::new().with_menu_on_left_click(true);
        if let Some(menu) = appearance::present(&paths, &initial_state, false, &notice, light) {
            builder = builder.with_menu(menu);
        }
        let tray_icon = builder
            .with_tooltip(&tooltip)
            .with_icon(icon::pilot(light))
            .build()
            .expect("failed to build tray icon");

        #[cfg(target_os = "macos")]
        {
            icon::watch_theme(&tray_icon, proxy.clone());
            panel::install(proxy.clone());
        }
        #[cfg(windows)]
        {
            icon::watch_theme(proxy.clone());
            tweed_win::listen(proxy.clone());
        }

        let shared_state = Arc::new(Mutex::new(initial_state.clone()));

        // Forward menu click events into event loop
        let menu_proxy = proxy.clone();
        MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
            let _ = menu_proxy.send_event(UserEvent::MenuClicked(ev.id));
        }));

        let icon_ms = started_at.elapsed().as_millis();
        #[cfg(windows)]
        {
            let paths = paths.clone();
            thread::spawn(move || {
                if let Err(e) = crate::windows::sync_launcher(&paths, false) {
                    eprintln!("Не удалось настроить лаунчер: {e}");
                }
            });
        }
        #[cfg(any(windows, target_os = "macos"))]
        let mut welcome = setup::Window::new(&paths, &proxy);
        #[cfg(any(windows, target_os = "macos"))]
        if !welcome.pending() && !just_updated {
            let paths = paths.clone();
            let start = proxy.clone();
            thread::spawn(move || {
                let connect = paths.cfg_dir.join(preferences::CONNECT).exists()
                    && std::env::var_os("MIHOMO_TRAY_PREVIOUS_VERSION").is_none();
                let needs_start = connect && match core_switch::observed(&paths) {
                    Ok(None) => true,
                    #[cfg(target_os = "macos")]
                    Ok(Some(Core::MeowZ)) if core_switch::meowz_autostart() => {
                        // The daemon can exit while the network is coming up.
                        thread::sleep(Duration::from_secs(15));
                        paths.cfg_dir.join(preferences::CONNECT).exists()
                            && core_switch::meowz_exited_at_login(&paths)
                    }
                    _ => false,
                };
                #[cfg(target_os = "macos")]
                let needs_start = needs_start && {
                    let still_needed = || paths.cfg_dir.join(preferences::CONNECT).exists()
                        && matches!(core_switch::observed(&paths), Ok(None));
                    let mut online = false;
                    let mut delay = Duration::from_secs(3);
                    while still_needed() {
                        if core_switch::internet_ready(&paths) {
                            online = true;
                            break;
                        }
                        thread::sleep(delay);
                        delay = (delay * 2).min(Duration::from_secs(60));
                    }
                    if online && (core_switch::meowz_autostart() || core_switch::mihomo_autostart()) {
                        // Give the system service time to complete its own network check.
                        thread::sleep(Duration::from_secs(8));
                    }
                    online && still_needed()
                };
                // Starting the VPN already refreshes the active subscription.
                if needs_start {
                    let action = if cfg!(target_os = "macos") { "login_on" } else { "vpn_on" };
                    let _ = start.send_event(UserEvent::MenuClicked(MenuId::new(action)));
                }
                if let Err(error) = crate::config::accounts::refresh_marked(&paths, needs_start) {
                    eprintln!("Не удалось обновить подписки при запуске трея: {error}");
                }
            });
        }
        let update_paths = paths.clone();
        let update_proxy = proxy.clone();
        let startup_check = thread::spawn(move || {
            #[cfg(windows)]
            {
                preferences::refresh_startup();
                let _ = update_proxy.send_event(UserEvent::StartupReady);
            }
            let (version, notify) = startup_update(&update_paths, check_client_update);
            if notify {
                let _ = update_proxy.send_event(UserEvent::Toast(Toast::available(&version)));
            }
            let _ = update_proxy.send_event(UserEvent::StartupUpdate(version));
        });

        let poll_paths = paths.clone();
        let poll_proxy = proxy.clone();
        let poll_state = shared_state.clone();
        let (wake, requests) = std::sync::mpsc::sync_channel(1);
        #[cfg(any(windows, target_os = "macos"))]
        let _watcher = super::events::install(&paths, wake.clone());
        thread::spawn(move || {
            let mut force = true;
            let mut last_full = Instant::now();
            let mut warming_up = true;
            let mut stable = 0;
            let mut seen = StartupTiming { start: started_at, process: None, api: None };
            let log = poll_paths.cfg_dir.join("tray-startup.log");
            let mut timing = format!("os={} client={VERSION} icon_ms={icon_ms}\n", std::env::consts::OS);
            let _ = std::fs::write(&log, &timing);
            loop {
                if poll_proxy.send_event(UserEvent::RefreshClient).is_err() {
                    break;
                }
                let previous = poll_state.lock().unwrap().clone();
                // Keep stale suggestions out of the menu until the startup request finishes.
                let update = if startup_check.is_finished() {
                    cached_update(&poll_paths)
                } else {
                    previous.available_update.clone()
                };
                let full = force || last_full.elapsed() >= FULL_INTERVAL;
                if full {
                    last_full = Instant::now();
                }
                force = false;
                let before = (seen.process, seen.api);
                let mut next = poll(
                    &poll_paths,
                    &update,
                    (!full).then_some(previous.as_ref()),
                    Some(&mut seen),
                );
                let state = next.as_ref().unwrap_or(&previous);
                let elapsed = started_at.elapsed();
                if before.0.is_none() {
                    if let Some((core, elapsed)) = seen.process {
                        timing.push_str(&format!("core={} process_seen_ms={}\n", core.name(), elapsed.as_millis()));
                    }
                }
                if before.1.is_none() {
                    if let Some(elapsed) = seen.api {
                        timing.push_str(&format!("api_seen_ms={}\n", elapsed.as_millis()));
                    }
                }
                if before != (seen.process, seen.api) {
                    let _ = std::fs::write(&log, &timing);
                }
                warming_up &= startup_retry(elapsed, state.api_ok);
                let poll_process = cfg!(target_os = "macos") && state.running;
                if let Some(st) = &mut next {
                    st.connecting = warming_up && st.running && st.process_error.is_none()
                        && st.core_error.is_none();
                }
                let changed = next.filter(|next| next != previous.as_ref());
                let delay = poll_delay(&mut stable, &previous, changed.is_some());
                if let Some(next) = changed {
                    if poll_proxy
                        .send_event(UserEvent::Polled(previous.clone(), next))
                        .is_err()
                    {
                        break;
                    }
                }

                if warming_up {
                    // Wait cheaply for the controller, but let a tray action wake us early.
                    while started_at.elapsed() < STARTUP_WINDOW {
                        if requests.recv_timeout(Duration::from_millis(500)).is_ok() {
                            force = true;
                            break;
                        }
                        if poll_process || !Arc::ptr_eq(&previous, &poll_state.lock().unwrap()) {
                            break;
                        }
                        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 9090));
                        if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_ok() {
                            break;
                        }
                    }
                } else {
                    force = requests.recv_timeout(next_check(delay, last_full.elapsed())).is_ok();
                }
                if force {
                    // Coalesce a burst of writes and CLI notifications into one snapshot.
                    thread::sleep(Duration::from_millis(80));
                    let _ = requests.try_recv();
                }
            }
        });

        let mut center = Center::new(proxy.clone());
        #[cfg(any(windows, target_os = "macos"))]
        let mut saving = false;
        let mut dialog_open = false;
        let mut starting = false;
        let mut awaiting_connection = None;
        let mut reconnect_since = None;
        let mut last_state = initial_state;
        event_loop.run(move |event, _, control_flow| {
            if matches!(event, Event::LoopDestroyed) {
                #[cfg(target_os = "macos")]
                icon::stop_watching_theme();
                #[cfg(windows)]
                tweed_win::close();
                center.hide();
                return;
            }
            if !matches!(event, Event::UserEvent(UserEvent::CheckDone(..))) {
                center.schedule(control_flow);
            }

            if let Event::UserEvent(user_ev) = event {
                if let UserEvent::StartFinished { success, .. } = &user_ev {
                    starting = false;
                    awaiting_connection = success.then(std::time::Instant::now);
                }
                let polled = matches!(&user_ev, UserEvent::Polled(..));
                match user_ev {
                    UserEvent::StartupUpdate(version) => {
                        if last_state.available_update != version {
                            Arc::make_mut(&mut last_state).available_update = version;
                            *shared_state.lock().unwrap() = last_state.clone();
                            tray_icon.set_menu(appearance::present(&paths, &last_state, false, &notice, light));
                        }
                    }
                    UserEvent::Toast(t) => {
                        if notifications(&paths, &t) { center.show(t); }
                    }
                    #[cfg(any(windows, target_os = "macos"))]
                    UserEvent::PreferencesReady(error) => {
                        saving = false;
                        if let Some(message) = error {
                            center.show(Toast::settings_error(message));
                        }
                        tray_icon.set_menu(appearance::present(&paths, &last_state, false, &notice, light));
                    }
                    #[cfg(windows)]
                    UserEvent::StartupReady => {
                        tray_icon.set_menu(appearance::present(&paths, &last_state, false, &notice, light));
                    }
                    UserEvent::ToastInput(input) => {
                        match center.handle(input) {
                            Some(toast::Action::Upgrade) => {
                                let _ = proxy.send_event(UserEvent::MenuClicked(MenuId::new("upgrade_client")));
                            }
                            #[cfg(any(windows, target_os = "macos"))]
                            Some(toast::Action::Switch(request)) => {
                                if saving || starting || welcome.connecting() {
                                    center.show(Toast::settings_error("Дождитесь завершения текущего действия"));
                                } else {
                                    saving = true;
                                    run_tool(paths.clone(), proxy.clone(), move |paths| request.apply(paths));
                                }
                            }
                            None => {}
                        }
                    }
                    UserEvent::CheckDone(id,found) => {
                        if center.finish(id,found.as_deref()) {
                            if let Some(v)=found { let _=proxy.send_event(UserEvent::Ask(Dialog::Upgrade(v))); }
                        }
                    }
                    UserEvent::Ask(dialog) => {
                        if !dialog_open {
                            dialog_open=true;
                            let reply=proxy.clone();
                            let tweed = appearance::tweed();
                            thread::spawn(move || {
                                let action=dialog.ask(tweed).then_some(match dialog {
                                    Dialog::Startup=>"vpn_on", Dialog::Upgrade(_)=>"upgrade_client",
                                });
                                let _=reply.send_event(UserEvent::Answer(action));
                            });
                        }
                    }
                    UserEvent::Answer(action) => {
                        dialog_open=false;
                        if let Some(id)=action { let _=proxy.send_event(UserEvent::MenuClicked(MenuId::new(id))); }
                    }
                    UserEvent::Notice(message, failed) => {
                        notice = message.into();
                        if failed {
                            center.show(Toast::upgrade_failed(message));
                        }
                        #[cfg(target_os = "linux")]
                        if !failed && !notice.is_empty() { notify::show(&notice); }
                        tray_icon.set_menu(appearance::present(&paths, &last_state, false, &notice, light));
                    }
                    // An action may have finished while an earlier poll was in flight.
                    UserEvent::Polled(previous, _) if !Arc::ptr_eq(&previous, &last_state) => {}
                    UserEvent::StartFinished { state: mut st, .. } | UserEvent::StateUpdated(mut st) | UserEvent::Polled(_, mut st) => {
                        if !st.connection_ready() && (starting || awaiting_connection.is_some_and(|t| t.elapsed() < STARTUP_WINDOW)) {
                            st.connecting = true;
                        }
                        if reconnecting(&last_state, &st, &mut reconnect_since, Instant::now()) {
                            st.connecting = true;
                        }
                        let entered_wait = st.connecting && !last_state.connecting;
                        let (next, text) = st.indicator();
                        if let Some(started) = awaiting_connection {
                            let expired = started.elapsed() >= STARTUP_WINDOW;
                            if st.connection_ready() || expired {
                                awaiting_connection = None;
                            }
                            if !expired && next == Indicator::Active {
                                let server = st.endpoint.as_deref().unwrap_or("");
                                let toast = Toast::connected(server, st.delays.get(server).copied());
                                if notifications(&paths, &toast) { center.show(toast); }
                            }
                        }
                        let target = if starting || awaiting_connection.is_some() { "WAIT" } else { st.light() };
                        if light != target {
                            light = target;
                            let _ = tray_icon.set_icon(Some(icon::pilot(light)));
                        }
                        if text != tooltip && tray_icon.set_tooltip(Some(&text)).is_ok() {
                            tooltip = text;
                        }
                        let state = Arc::new(st);
                        if !polled || !appearance::update_poll(&last_state, &state, light) {
                            tray_icon.set_menu(appearance::present(&paths, &state, false, &notice, light));
                        }
                        #[cfg(any(windows, target_os = "macos"))]
                        servers::sync(&state);
                        last_state = state;
                        *shared_state.lock().unwrap() = last_state.clone();
                        if entered_wait || (!polled && awaiting_connection.is_some()) {
                            let _ = wake.try_send(());
                        }
                    }
                    #[cfg(windows)]
                    UserEvent::TweedClick(rect,x,y) => {
                        if let Some(rows)=appearance::snapshot(){
                            tweed_win::open(rows,rect,x,y,proxy.clone());
                        }
                    }
                    UserEvent::UpgradeFinished => {
                        match &running_client {
                            Some(client) if client.replaced() => {
                                let _ = proxy.send_event(UserEvent::RefreshClient);
                            }
                            Some(_) => {
                                let mut state = (*last_state).clone();
                                state.available_update.clear();
                                let _ = proxy.send_event(UserEvent::StateUpdated(state));
                                let _ = proxy.send_event(UserEvent::Toast(Toast::current()));
                            }
                            None => {
                                let _ = proxy.send_event(UserEvent::Notice(
                                    "Перезапустите трей для проверки версии", true,
                                ));
                            }
                        }
                    }
                    #[cfg(any(windows, target_os = "macos"))]
                    UserEvent::ThemeChanged => {
                        #[cfg(target_os = "macos")]
                        let _ = tray_icon.set_icon(Some(icon::pilot(light)));
                        #[cfg(windows)]
                        if !appearance::tweed(){center.restyle();}
                    }
                    UserEvent::RefreshClient => {
                        if awaiting_connection.is_some_and(|t|t.elapsed()>Duration::from_secs(30)){
                            awaiting_connection=None;
                            light=last_state.light();
                            let _=tray_icon.set_icon(Some(icon::pilot(light)));
                            appearance::set_light(light);
                        }
                        if let Some(client) = &running_client {
                            match client.restart_if_replaced(&paths.cfg_dir) {
                                Ok(true) => {
                                    *control_flow = ControlFlow::Exit;
                                    return;
                                }
                                Ok(false) => {}
                                Err(e) => {
                                    eprintln!("Не удалось перезапустить трей: {e}");
                                    let message = "Клиент обновлён. Перезапустите трей вручную";
                                    if notice != message {
                                        let _ = proxy.send_event(UserEvent::Notice(message, true));
                                    }
                                }
                            }
                        }
                        #[cfg(any(windows, target_os = "macos"))]
                        {
                            let old = appearance::tweed();
                            appearance::load(&paths);
                            if old != appearance::tweed() {
                                center.restyle();
                                tray_icon.set_menu(appearance::present(&paths, &last_state, false, &notice, light));
                            }
                        }
                    }
                    #[cfg(any(windows, target_os = "macos"))]
                    UserEvent::Setup(event) => welcome.handle(event, &paths, &proxy, starting || saving),
                    #[cfg(any(windows, target_os = "macos"))]
                    UserEvent::Servers(result) => servers::finish(result),
                    UserEvent::MenuClicked(id) => {
                        let Some(action) = MenuAction::parse(&id.0) else { return };
                        #[cfg(any(windows, target_os = "macos"))]
                        if welcome.connecting() && !matches!(action, MenuAction::Appearance(_)) {
                            center.show(Toast::settings_error("Идёт первоначальная настройка VPN"));
                            return;
                        }
                        #[cfg(any(windows, target_os = "macos"))]
                        if matches!(action, MenuAction::Run(Job::Start(_))) && welcome.reopen(&paths, &proxy) { return; }
                        let job = match action {
                            #[cfg(any(windows, target_os = "macos"))]
                            MenuAction::Servers => {
                                servers::open(&paths, &last_state, proxy.clone());
                                return;
                            }
                            #[cfg(any(windows, target_os = "macos"))]
                            MenuAction::Appearance(value) => {
                                if let Err(e) = appearance::save(&paths, &value) {
                                    eprintln!("Не удалось сохранить интерфейс трея: {e}");
                                    notice = "Не удалось сохранить интерфейс трея".into();
                                } else {
                                    center.restyle();
                                }
                                tray_icon.set_menu(appearance::present(&paths, &last_state, false, &notice, light));
                                return;
                            }
                            #[cfg(any(windows, target_os = "macos"))]
                            MenuAction::Tool(action) => {
                                let paths = paths.clone();
                                let reply = proxy.clone();
                                if tools::mutating(&action) {
                                    if saving || starting {
                                        center.show(Toast::settings_error("Дождитесь завершения текущего действия"));
                                        return;
                                    }
                                    if let Some(target) = action.strip_prefix("core:").and_then(Core::parse) {
                                        center.show(Toast::switch(tools::SwitchRequest::new(&paths, target)));
                                        return;
                                    }
                                    saving = true;
                                    run_tool(paths, reply, move |paths| tools::change(paths, &action));
                                } else {
                                    thread::spawn(move || {
                                        if let Err(message) = tools::report(&paths, &action) {
                                            let _ = reply.send_event(UserEvent::Toast(Toast::settings_error(message)));
                                        }
                                    });
                                }
                                return;
                            }
                            #[cfg(any(windows, target_os = "macos"))]
                            MenuAction::Preference(action) => {
                                if saving { return; }
                                saving = true;
                                let paths = paths.clone();
                                let reply = proxy.clone();
                                thread::spawn(move || {
                                    let error = preferences::handle(&paths, &action).err();
                                    let _ = reply.send_event(UserEvent::PreferencesReady(error));
                                    if action.contains(':') && !action.starts_with("hours:")
                                        && !action.starts_with("notifications:") {
                                        let state = fetch_state(&paths, &cached_update(&paths));
                                        if error.is_none() && action.starts_with("use:") {
                                            let _ = reply.send_event(UserEvent::Toast(Toast::subscription(state.server_count)));
                                        }
                                        let _ = reply.send_event(UserEvent::StateUpdated(state));
                                    }
                                });
                                return;
                            }
                            MenuAction::Quit => {
                                *control_flow = ControlFlow::Exit;
                                return;
                            }
                            MenuAction::Dashboard => {
                                let paths = paths.clone();
                                std::thread::spawn(move || open_web_ui(&paths));
                                return;
                            }
                            MenuAction::ToggleCheck => {
                                let result = is_update_check_enabled(&paths)
                                    .and_then(|enabled| set_update_check_enabled(&paths, !enabled));
                                if let Err(e) = &result {
                                    eprintln!("Не удалось изменить автопроверку обновлений: {e}");
                                }
                                tray_icon.set_menu(appearance::present(&paths, &last_state, result.is_err(), &notice, light));
                                return;
                            }

                            MenuAction::Check => {
                                if dialog_open { return; }
                                let Some(id) = center.begin() else { return };
                                center.schedule(control_flow);
                                Job::Check(id)
                            }
                            MenuAction::Run(job) => job,
                        };
                        if matches!(job, Job::Start(_) | Job::Stop) {
                            let connect = matches!(job, Job::Start(_));
                            if starting || (connect && awaiting_connection.is_some()) { return; }
                            awaiting_connection = None;
                            if connect {
                                starting = true;
                                light = "WAIT";
                                appearance::set_light(light);
                                let _ = tray_icon.set_icon(Some(icon::pilot(light)));
                            }
                        }
                        let paths = paths.clone();
                        let reply = proxy.clone();
                        let group = last_state.group.clone();
                        let update = last_state.available_update.clone();
                        thread::spawn(move || actions::execute(job, paths, reply, group, update));
                    }
                }
                if !matches!(*control_flow, ControlFlow::ExitWithCode(_)) {center.schedule(control_flow);}
            }
        });
    }
}
