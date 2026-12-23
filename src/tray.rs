use crate::paths::Paths;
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
    #[cfg(any(windows, target_os = "macos"))]
    mod preferences;
    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn kernel_dialog(prompt: &str, confirm: bool) -> Result<bool, String> {
        if confirm {
            return Ok(preferences::dialog("confirm", prompt, "")?.is_some());
        }
        report::window("Обновление MeowZ", prompt, false).map_err(str::to_string)?;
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
    use std::time::Duration;

    use serde_json::json;
    use tao::event::Event;
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tray_icon::menu::{MenuEvent, MenuId};
    use tray_icon::TrayIconBuilder;

    use crate::api::{
        api_get, api_request, percent_encode, tray_get,
    };
    use crate::paths::{Paths, VERSION};
    use crate::presets::save_mode;
    use crate::system::{
        check_client_update, cmd_off, is_update_check_enabled, is_version_greater, open_web_ui,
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
        Paused,
        Active,
    }

    impl TrayState {
        fn connection_ready(&self) -> bool {
            self.api_ok && self.tun_enabled != Some(false)
        }

        fn light(&self) -> &'static str {
            if self.checking || self.connecting {
                return "WAIT";
            }
            if self.process_error.is_some()
                || self.core_error.is_some()
                || (self.running && (!self.api_ok || self.tun_enabled == Some(false)))
            {
                "ERR"
            } else if !self.running || self.mode == "direct" {
                "OFF"
            } else {
                "ON"
            }
        }
        fn indicator(&self) -> (Indicator, String) {
            if self.connecting {
                return (Indicator::Paused, "mihomo-lite: Подключение…".into());
            }
            if self.checking {
                return (Indicator::Paused, "mihomo-lite: Проверка подключения…".into());
            }
            if let Some(e) = &self.process_error {
                return (Indicator::Paused, format!("mihomo-lite: {e}"));
            }
            if !self.running {
                (Indicator::Off, "mihomo-lite: Выключен".into())
            } else if !self.api_ok {
                (Indicator::Paused, "mihomo-lite: API недоступен".into())
            } else if self.mode == "direct" {
                (Indicator::Paused, "mihomo-lite: Пауза (Direct)".into())
            } else {
                (Indicator::Active, format!("mihomo-lite: {}", self.server))
            }
        }
    }

    #[test]
    fn tray_indicator_tracks_startup_and_mode() {
        let mut state = TrayState::default();
        assert_eq!(state.indicator().0, Indicator::Off);
        state.running = true;
        assert_eq!(state.indicator().0, Indicator::Paused);
        state.api_ok = true;
        state.mode = "rule".into();
        state.server = "Test".into();
        assert_eq!(
            state.indicator(),
            (Indicator::Active, "mihomo-lite: Test".into())
        );
        state.mode = "direct".into();
        assert_eq!(state.indicator().0, Indicator::Paused);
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
    struct Mode {
        mode: String,
        tun: Option<TunConfig>,
    }

    #[derive(serde::Deserialize)]
    struct TunConfig {
        enable: Option<bool>,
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
        let mut st = TrayState {
            subscriptions_modified: paths.cfg_dir.join("subscriptions.json").metadata().and_then(|m| m.modified()).ok(),
            cores: Some(CoreInfo::read(paths)),
            available_update: update.to_string(),
            ..TrayState::default()
        };
        if let Some(info) = &st.cores {
            let process = core_switch::observed(paths);
            match process.and_then(|process| info.running(process)) {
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
        }
        let Some(config) = tray_get::<Mode>(paths, "/configs") else {
            return Some(st);
        };
        if let Some(t) = timing {
            t.api.get_or_insert(t.start.elapsed());
        }
        let previous = {
            st.tun_enabled = config.tun.and_then(|tun| tun.enable);
            previous.filter(|old| {
                old.subscriptions_modified == st.subscriptions_modified
                    && old.cores == st.cores
                    && old.core_error.is_none()
                    && old.tun_enabled == st.tun_enabled
            })
        };
        if let Some(old) = previous.filter(|old| can_reuse_nodes(old, &config.mode)) {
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
        st.running = true;
        st.api_ok = true;
        st.mode = config.mode.to_lowercase();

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

    fn subscription_result(result: Result<(), String>, count: Option<usize>) -> Toast {
        let Err(text) = result else {
            return Toast::subscription(count);
        };
        let reason = if text.starts_with("Не найден файл со ссылкой") {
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
            "Проверьте подключение и профиль подписки"
        };
        Toast::subscription_error(reason)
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
            "Ядро клиента: mihomo | Предпочтение: meowz"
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
    fn login_start(mut start: impl FnMut(bool) -> i32, retry: impl FnOnce() -> bool) -> i32 {
        let code = start(false);
        if code != 0 && retry() {
            // The first attempt already refreshed the subscription.
            return start(true);
        }
        code
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn login_retries_once_with_saved_profile() {
        for (first, allowed, second) in [(0, true, 1), (1, false, 0), (1, true, 0), (1, true, 1)] {
            let mut attempts = Vec::new();
            let code = login_start(|cached| {
                attempts.push(cached);
                if cached { second } else { first }
            }, || allowed);
            if first != 0 && allowed {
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
            "Не подтверждён запуск ядра", "Не найден файл службы MeowZ",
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
        assert!(st.connection_ready());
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

    fn notifications(paths: &Paths) -> bool {
        #[cfg(any(windows, target_os = "macos"))]
        return !paths.cfg_dir.join(preferences::MUTED).exists();
        #[cfg(target_os = "linux")]
        { let _ = paths; true }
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
        if !welcome.pending() {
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
                    while still_needed() {
                        if core_switch::internet_ready() {
                            online = true;
                            break;
                        }
                        thread::sleep(Duration::from_secs(3));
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
            #[cfg(any(windows, target_os = "macos"))]
            if just_updated && version.is_empty() {
                tools::offer_meowz(&update_paths);
            }
            let _ = update_proxy.send_event(UserEvent::StartupUpdate(version));
        });

        let poll_paths = paths.clone();
        let poll_proxy = proxy.clone();
        let poll_state = shared_state.clone();
        let poller = thread::spawn(move || {
            let mut ticks: u64 = 0;
            let mut warming_up = true;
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
                // Reconcile delays and provider changes every fifth tick even if the selection is stable.
                let before = (seen.process, seen.api);
                let mut next = poll(
                    &poll_paths,
                    &update,
                    (ticks % 5 != 0).then_some(previous.as_ref()),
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
                let connecting = previous.connecting;
                let poll_process = cfg!(target_os = "macos") && state.running;
                if let Some(st) = &mut next {
                    st.connecting = warming_up && st.running && st.process_error.is_none()
                        && st.core_error.is_none();
                }
                if let Some(next) = next.filter(|next| next != previous.as_ref()) {
                    if poll_proxy
                        .send_event(UserEvent::Polled(previous, next))
                        .is_err()
                    {
                        break;
                    }
                }
                ticks = ticks.wrapping_add(1);
                if warming_up {
                    // Avoid spawning PowerShell repeatedly while the API is still offline.
                    while started_at.elapsed() < STARTUP_WINDOW {
                        thread::sleep(Duration::from_millis(500));
                        if poll_process {
                            break;
                        }
                        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 9090));
                        if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_ok() {
                            break;
                        }
                    }
                } else {
                    thread::park_timeout(if connecting { Duration::from_secs(1) } else { Duration::from_secs(12) });
                }
            }
        });

        let mut center = Center::new(proxy.clone());
        #[cfg(any(windows, target_os = "macos"))]
        let mut saving = false;
        let mut dialog_open = false;
        let mut starting = false;
        let mut awaiting_connection = None;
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
                        if notifications(&paths) || t.is_error() { center.show(t); }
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
                        if center.handle(input) {
                            let _ = proxy.send_event(UserEvent::MenuClicked(MenuId::new("upgrade_client")));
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
                        let (next, text) = st.indicator();
                        if let Some(started) = awaiting_connection {
                            let expired = started.elapsed() >= STARTUP_WINDOW;
                            if st.connection_ready() || expired {
                                awaiting_connection = None;
                            }
                            if notifications(&paths) && !expired && next == Indicator::Active && st.tun_enabled != Some(false) {
                                let server = st.endpoint.as_deref().unwrap_or("");
                                center.show(Toast::connected(server, st.delays.get(server).copied()));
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
                        if !polled && awaiting_connection.is_some() {
                            poller.thread().unpark();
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
                        #[cfg(target_os = "macos")]
                        let login = id.0 == "login_on";
                        #[cfg(target_os = "macos")]
                        let id = if login { MenuId::new("vpn_on") } else { id };
                        #[cfg(any(windows, target_os = "macos"))]
                        if welcome.connecting() && !id.0.starts_with("appearance:") {
                            center.show(Toast::settings_error("Идёт первоначальная настройка VPN"));
                            return;
                        }
                        #[cfg(any(windows, target_os = "macos"))]
                        if id.0 == "vpn_on" && welcome.reopen(&paths, &proxy) { return; }
                        #[cfg(any(windows, target_os = "macos"))]
                        if id.0 == "servers" {
                            servers::open(&paths, &last_state, proxy.clone());
                            return;
                        }
                        #[cfg(any(windows, target_os = "macos"))]
                        if let Some(value) = id.0.strip_prefix("appearance:") {
                            if let Err(e) = appearance::save(&paths, value) {
                                eprintln!("Не удалось сохранить интерфейс трея: {e}");
                                notice = "Не удалось сохранить интерфейс трея".into();
                            } else {
                                center.restyle();
                            }
                            tray_icon.set_menu(appearance::present(&paths, &last_state, false, &notice, light));
                            return;
                        }
                        let id_str = id.0.as_str();
                        #[cfg(any(windows, target_os = "macos"))]
                        if let Some(action) = id_str.strip_prefix("tool:").or_else(|| id_str.starts_with("core:").then_some(id_str)) {
                            let action = action.to_owned();
                            let paths = paths.clone();
                            let reply = proxy.clone();
                            if tools::mutating(&action) {
                                if saving || starting {
                                    center.show(Toast::settings_error("Дождитесь завершения текущего действия"));
                                    return;
                                }
                                saving = true;
                                thread::spawn(move || {
                                    let result = tools::change(&paths, &action);
                                    if let Ok(Some(message)) = result {
                                        let _ = reply.send_event(UserEvent::Toast(Toast::completed(message)));
                                    }
                                    let fresh = fetch_state(&paths, &cached_update(&paths));
                                    let _ = reply.send_event(UserEvent::StateUpdated(fresh));
                                    let _ = reply.send_event(UserEvent::PreferencesReady(result.err()));
                                });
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
                        if let Some(action) = id_str.strip_prefix("pref:") {
                            if saving { return; }
                            saving = true;
                            let action = action.to_owned();
                            let paths = paths.clone();
                            let reply = proxy.clone();
                            thread::spawn(move || {
                                let error = preferences::handle(&paths, &action).err();
                                let _ = reply.send_event(UserEvent::PreferencesReady(error));
                                if action.contains(':') && !action.starts_with("hours:") {
                                    let state = fetch_state(&paths, &cached_update(&paths));
                                    if error.is_none() && action.starts_with("use:") {
                                        let _ = reply.send_event(UserEvent::Toast(Toast::subscription(state.server_count)));
                                    }
                                    let _ = reply.send_event(UserEvent::StateUpdated(state));
                                }
                            });
                            return;
                        }
                        if id_str == "quit" {
                            *control_flow = ControlFlow::Exit;
                            return;
                        }
                        if id_str == "ui" {
                            let paths = paths.clone();
                            std::thread::spawn(move || open_web_ui(&paths));
                            return;
                        }
                        if id_str == "toggle_autocheck" {
                            let result = is_update_check_enabled(&paths)
                                .and_then(|enabled| set_update_check_enabled(&paths, !enabled));
                            if let Err(e) = &result {
                                eprintln!("Не удалось изменить автопроверку обновлений: {e}");
                            }
                            tray_icon.set_menu(appearance::present(&paths, &last_state, result.is_err(), &notice, light));
                            return;
                        }

                        if matches!(id_str, "vpn_on" | "vpn_off") {
                            if starting || (id_str == "vpn_on" && awaiting_connection.is_some()) {
                                return;
                            }
                            awaiting_connection = None;
                            if id_str=="vpn_on"{
                                starting = true;
                                light="WAIT";
                                appearance::set_light(light);
                                let _=tray_icon.set_icon(Some(icon::pilot(light)));
                            }
                        }
                        let check_id = if id_str=="check_update" {
                            if dialog_open {return}
                            let Some(id)=center.begin() else {return};
                            center.schedule(control_flow);
                            Some(id)
                        } else {None};
                        let action_id = id_str.to_string();
                        let act_paths = paths.clone();
                        let act_proxy = proxy.clone();
                        let act_group = last_state.group.clone();
                        let act_upd = last_state.available_update.clone();

                        thread::spawn(move || {
                            let report = |message: &'static str, failed| {
                                let _ = act_proxy.send_event(UserEvent::Notice(message, failed));
                            };
                            #[cfg(target_os = "linux")]
                            if let Some(id) = action_id.strip_prefix("core:") {
                                let result = select_core(&act_paths, id);
                                let mut fresh = fetch_state(&act_paths, &act_upd);
                                if let Err(e) = result {
                                    fresh.core_error = Some(e);
                                }
                                let _ = act_proxy.send_event(UserEvent::StateUpdated(fresh));
                                return;
                            }
                            if action_id == "vpn_on" {
                                let mut critical=false;
                                let mut start = |cached| crate::system::start_with_feedback(&act_paths, cached, &mut critical);
                                #[cfg(target_os = "macos")]
                                let code = if login && matches!(core_switch::managed(&act_paths), Ok(Core::MeowZ)) {
                                    let began = std::time::Instant::now();
                                    let mut log = String::new();
                                    login_start(|cached| {
                                        let attempt = crate::system::connect_meowz(&act_paths, cached);
                                        if let Err(error) = &attempt {
                                            log.push_str(&format!("reason={}\n", login_failure(error)));
                                        }
                                        let result = i32::from(attempt.is_err());
                                        log.push_str(&format!("cached={cached} result={result} elapsed_ms={}\n", began.elapsed().as_millis()));
                                        let _ = crate::paths::write_utf8_file(&act_paths.cfg_dir.join("tray-connect.log"), &log);
                                        result
                                    }, || {
                                        thread::sleep(Duration::from_secs(3));
                                        act_paths.cfg_dir.join(preferences::CONNECT).exists()
                                            && matches!(core_switch::managed(&act_paths), Ok(Core::MeowZ))
                                            && matches!(core_switch::observed(&act_paths), Ok(None))
                                    })
                                } else {
                                    start(false)
                                };
                                #[cfg(not(target_os = "macos"))]
                                let code = start(false);
                                let update = cached_update(&act_paths);
                                let fresh = fetch_state(&act_paths, &update);
                                if critical {
                                    let _=act_proxy.send_event(UserEvent::Ask(Dialog::Startup));
                                } else if code!=0 {
                                    let reason=if !act_paths.config_yaml().exists() {
                                        "Нет готового профиля VPN"
                                    } else { "Не удалось включить VPN. Проверьте профиль и службу" };
                                    let _=act_proxy.send_event(UserEvent::Toast(Toast::connection_error(reason)));
                                } else {
                                    // The service may start before its API is ready. Reuse the
                                    // next state from the regular tray poll in that case.
                                    let _ = act_proxy.send_event(UserEvent::StartFinished { state: fresh, success: true });
                                    if !update.is_empty() && update != act_upd {
                                        let _=act_proxy.send_event(UserEvent::Toast(Toast::available(&update)));
                                    }
                                    return;
                                }
                                let _ = act_proxy.send_event(UserEvent::StartFinished { state: fresh, success: false });
                                return;
                            } else if action_id == "vpn_off" {
                                if cmd_off(&act_paths)==0 {
                                    let _=act_proxy.send_event(UserEvent::Toast(Toast::off()));
                                }
                            } else if action_id == "update_sub" {
                                let result = crate::config::try_update_and_reload(&act_paths, None, None);
                                let fresh = result.is_ok().then(|| fetch_state(&act_paths, &act_upd));
                                let toast = subscription_result(result, fresh.as_ref().and_then(|st| st.server_count));
                                let _ = act_proxy.send_event(UserEvent::Toast(toast));
                                if let Some(state) = fresh {
                                    let _ = act_proxy.send_event(UserEvent::StateUpdated(state));
                                }
                                return;
                            } else if action_id == "ping" {
                                let enc = percent_encode(&act_group);
                                let _ = api_get(
                                    &act_paths,
                                    &format!("/group/{enc}/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000"),
                                    8,
                                );
                            } else if let Some(mode) = action_id.strip_prefix("mode:") {
                                let _ = save_mode(&act_paths, mode);
                                let _ = api_request(
                                    &act_paths,
                                    "PATCH",
                                    "/configs",
                                    Some(&json!({ "mode": mode })),
                                    2,
                                );
                                let _ = api_request(&act_paths, "DELETE", "/connections", None, 2);
                            } else if let Some(node) = action_id.strip_prefix("node:") {
                                if let Err(e) = crate::api::switch_node(&act_paths, &act_group, node) {
                                    eprintln!("Не удалось переключить сервер: {e}");
                                }
                            } else if let Some(id) = check_id {
                                let found = check_client_update(&act_paths);
                                let _=act_proxy.send_event(UserEvent::CheckDone(id,found.clone()));
                                #[cfg(any(windows, target_os = "macos"))]
                                if found.as_deref() == Some("") {
                                    tools::offer_meowz(&act_paths);
                                }
                                let fresh = fetch_state(&act_paths, found.as_deref().unwrap_or(&act_upd));
                                let _ = act_proxy.send_event(UserEvent::StateUpdated(fresh));
                                return;
                            } else if action_id == "upgrade_client" {
                                report("Скачиваем клиент…", false);
                                if let Ok(mut updater) = tray_command() {
                                    #[cfg(windows)]
                                    if let Ok(log) = std::fs::File::create(act_paths.cfg_dir.join("client-upgrade.log")) {
                                        updater.stderr(log);
                                    }
                                    updater.env("MIHOMO_TRAY_UPGRADE", "1").args(["upgrade", "client"]);
                                    #[cfg(any(windows, target_os = "macos"))]
                                    let result = updater.stdout(std::process::Stdio::piped()).spawn().and_then(|mut child| {
                                        use std::io::{BufRead, BufReader};
                                        if let Some(output) = child.stdout.take() {
                                            let events = act_proxy.clone();
                                            // A launched service can inherit the pipe. Wait only for the updater.
                                            thread::spawn(move || {
                                                for line in BufReader::new(output).lines().map_while(Result::ok) {
                                                    let stage = match line.as_str() {
                                                        "Проверяем клиент…" => "Проверяем клиент…",
                                                        "Скачиваем MeowZ…" => "Скачиваем MeowZ…",
                                                        "Проверяем MeowZ…" => "Проверяем MeowZ…",
                                                        "Переподключаем MeowZ…" => "Переподключаем MeowZ…",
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
                                            let _ = act_proxy.send_event(UserEvent::UpgradeFinished);
                                            return;
                                        }
                                        _ => {}
                                    }
                                }
                                report("Не удалось обновить клиент", true);
                                return;
                            }

                            let fresh = fetch_state(&act_paths, &act_upd);
                            let _ = act_proxy.send_event(UserEvent::StateUpdated(fresh));
                        });
                    }
                }
                if !matches!(*control_flow, ControlFlow::ExitWithCode(_)) {center.schedule(control_flow);}
            }
        });
    }
}
