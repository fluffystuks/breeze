use crate::paths::Paths;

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
        if let Err(e) = crate::windows::sync_launcher(paths, false) {
            eprintln!("Не удалось настроить лаунчер: {e}");
        }
    }
    native::run(paths.clone())
}

#[cfg(any(target_os = "macos", windows, feature = "linux-tray"))]
mod native {
    mod appearance;
    mod client;
    mod icon;
    mod menu;
    mod notify;
    pub(super) mod toast;
    #[cfg(windows)]
    mod tweed_win;
    use toast::{Center, Dialog, Toast};
    #[cfg(target_os = "macos")]
    mod panel;
    #[cfg(windows)]
    mod windows_panel;

    use menu::build_menu;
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
        api_get, api_request, last_delay, percent_encode, resolve_active_chain, resolve_group_name,
        tray_get,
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
        cores: Option<CoreInfo>,
        core_error: Option<String>,
        process_error: Option<String>,
        tun_enabled: Option<bool>,
        running: bool,
        api_ok: bool,
        mode: String,
        group: String,
        server: String,
        endpoint: Option<String>,
        server_count: Option<usize>,
        current: String,
        nodes: Vec<String>,
        delays: HashMap<String, u64>,
        available_update: String,
    }

    impl Default for TrayState {
        fn default() -> Self {
            Self {
                cores: None,
                core_error: None,
                process_error: None,
                tun_enabled: None,
                running: false,
                api_ok: false,
                mode: "off".to_string(),
                group: String::new(),
                server: String::new(),
                endpoint: None,
                server_count: None,
                current: String::new(),
                nodes: Vec::new(),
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
        fn light(&self) -> &'static str {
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
        StateUpdated(TrayState),
        Polled(Arc<TrayState>, TrayState),
        MenuClicked(MenuId),
        RefreshClient,
        Notice(&'static str, bool),
        Started(TrayState),
        Toast(Toast),
        ToastInput(toast::Input),
        CheckDone(u64, Option<String>),
        Ask(Dialog),
        Answer(Option<&'static str>),
        UpgradeFinished,
        #[cfg(windows)]
        TweedClick(tray_icon::Rect, i32, i32),
        #[cfg(windows)]
        ThemeChanged,
        #[cfg(windows)]
        PanelClick(i32, i32),
        #[cfg(windows)]
        PanelNavigate(bool),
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

    // Only the active selector can tell us whether a manual choice changed.
    // For nested groups (including Auto), refresh the whole chain as before.
    fn can_reuse_nodes(st: &TrayState, mode: &str, update: &str) -> bool {
        st.api_ok
            && !st.group.is_empty()
            && !st.current.is_empty()
            && st.server == st.current
            && st.mode.eq_ignore_ascii_case(mode)
            && st.available_update == update
    }

    #[test]
    fn only_stable_manual_selections_can_skip_the_catalogue() {
        let mut st = TrayState {
            running: true,
            api_ok: true,
            mode: "rule".into(),
            group: "PROXY".into(),
            server: "A".into(),
            current: "A".into(),
            ..TrayState::default()
        };
        assert!(can_reuse_nodes(&st, "Rule", ""));
        assert!(!can_reuse_nodes(&st, "direct", ""));
        assert!(!can_reuse_nodes(&st, "rule", "1.1.0"));
        st.current = "Auto".into();
        assert!(!can_reuse_nodes(&st, "rule", ""));
        st.current = "A".into();
        st.api_ok = false;
        assert!(!can_reuse_nodes(&st, "rule", ""));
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
        poll(paths, update, None).expect("a full poll always returns state")
    }

    fn poll(paths: &Paths, update: &str, previous: Option<&TrayState>) -> Option<TrayState> {
        let mut st = TrayState {
            cores: Some(CoreInfo::read(paths)),
            available_update: update.to_string(),
            ..TrayState::default()
        };
        if let Some(info) = &st.cores {
            match core_switch::observed(paths).and_then(|process| info.running(process)) {
                Ok(Some(_)) => st.running = true,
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
        let previous = {
            st.tun_enabled = config.tun.and_then(|tun| tun.enable);
            previous.filter(|old| {
                old.cores == st.cores
                    && old.core_error.is_none()
                    && old.tun_enabled == st.tun_enabled
            })
        };
        if let Some(old) = previous.filter(|old| can_reuse_nodes(old, &config.mode, update)) {
            let path = format!("/proxies/{}", percent_encode(&old.group));
            if tray_get::<Selection>(paths, &path).is_some_and(|s| s.now == old.current) {
                return None;
            }
        }
        st.running = true;
        st.api_ok = true;
        st.mode = config.mode.to_lowercase();

        if let Some(root) = tray_get::<serde_json::Value>(paths, "/proxies") {
            if let Some(proxies) = root.get("proxies").and_then(|v| v.as_object()) {
                let group = resolve_group_name(proxies, "");
                st.group = group.clone();
                if let Some(info) = proxies.get(&group) {
                    st.current = info
                        .get("now")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    st.nodes = info
                        .get("all")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                }
                for n in &st.nodes {
                    if let Some(d) = last_delay(proxies, n) {
                        st.delays.insert(n.clone(), d);
                    }
                }
                let chain = resolve_active_chain(proxies, &group);
                let leaf = |name: &str| {
                    proxies.get(name).is_some_and(|node| {
                        node.get("all").is_none()
                            && node.get("now").is_none()
                            && !matches!(
                                node.get("type").and_then(|v| v.as_str()),
                                None | Some(
                                    "Direct" | "Reject" | "Pass" | "Compatible" | "RejectDrop"
                                )
                            )
                    })
                };
                st.endpoint = chain.last().filter(|n| leaf(n)).cloned();
                if let Some(name) = &st.endpoint {
                    if let Some(delay) = last_delay(proxies, name) {
                        st.delays.insert(name.clone(), delay);
                    }
                }
                if !st.nodes.is_empty() && st.nodes.iter().all(|n| leaf(n)) {
                    st.server_count = Some(st.nodes.len());
                }
                st.server = chain.last().cloned().unwrap_or(group);
            }
        }

        Some(st)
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
        let exe = std::env::current_exe()?;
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
            return crate::system::install_official_meowz(paths);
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

    pub fn run(paths: Paths) -> i32 {
        let running_client = client::RunningClient::detect();
        let event_loop = tray_loop();
        let proxy = event_loop.create_proxy();

        #[cfg(any(windows, target_os = "macos"))]
        appearance::load(&paths);
        let initial_state = Arc::new(fetch_state(&paths, &cached_update(&paths)));
        let mut light = initial_state.light();
        let (_, mut tooltip) = initial_state.indicator();
        #[cfg(any(windows, target_os = "macos"))]
        let mut lite = matches!(crate::system::tray_mode(&paths), Ok("lite"));
        #[cfg(not(any(windows, target_os = "macos")))]
        let lite = true;
        let mut notice = String::new();
        if std::env::var("MIHOMO_TRAY_PREVIOUS_VERSION")
            .is_ok_and(|old| is_version_greater(VERSION, &old))
        {
            notice = format!("Клиент обновлён до v{VERSION}");
            let _ = proxy.send_event(UserEvent::Toast(Toast::updated()));
        }
        let initial_menu = build_menu(&paths, &initial_state, false, lite, &notice);

        let mut builder = TrayIconBuilder::new();
        if let Some(menu) = appearance::present(initial_menu, &initial_state) {
            builder = builder.with_menu(menu);
        }
        let tray_icon = builder
            .with_tooltip(&tooltip)
            .with_icon(icon::pilot(light))
            .build()
            .expect("failed to build tray icon");

        #[cfg(target_os = "macos")]
        {
            panel::install(proxy.clone());
            if !lite && !appearance::tweed() {
                panel::update(&initial_state);
            }
            tray_icon.set_show_menu_on_left_click(lite);
        }

        #[cfg(windows)]
        let mut panel = {
            icon::watch_theme(proxy.clone());
            windows_panel::Panel::listen(proxy.clone());
            if lite || appearance::tweed() {
                None
            } else {
                windows_panel::Panel::install(&tray_icon, proxy.clone())
            }
        };

        let shared_state = Arc::new(Mutex::new(initial_state.clone()));

        // Forward menu click events into event loop
        let menu_proxy = proxy.clone();
        MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
            let _ = menu_proxy.send_event(UserEvent::MenuClicked(ev.id));
        }));

        let poll_paths = paths.clone();
        let poll_proxy = proxy.clone();
        let poll_state = shared_state.clone();
        thread::spawn(move || {
            let mut ticks: u64 = 0;
            loop {
                if poll_proxy.send_event(UserEvent::RefreshClient).is_err() {
                    break;
                }
                let previous = poll_state.lock().unwrap().clone();
                let update = cached_update(&poll_paths);
                // Reconcile delays and provider changes every fifth tick even if the selection is stable.
                let next = poll(
                    &poll_paths,
                    &update,
                    (ticks % 5 != 0).then_some(previous.as_ref()),
                );
                if let Some(next) = next.filter(|next| next != previous.as_ref()) {
                    if poll_proxy
                        .send_event(UserEvent::Polled(previous, next))
                        .is_err()
                    {
                        break;
                    }
                }
                ticks = ticks.wrapping_add(1);
                thread::sleep(Duration::from_secs(12));
            }
        });

        let mut center = Center::new(proxy.clone());
        let mut dialog_open = false;
        let mut awaiting_connection = None;
        let mut last_state = initial_state;
        event_loop.run(move |event, _, control_flow| {
            if matches!(event, Event::LoopDestroyed) {
                #[cfg(windows)]
                tweed_win::close();
                center.hide();
                return;
            }
            if !matches!(event, Event::UserEvent(UserEvent::CheckDone(..))) {
                center.schedule(control_flow);
            }

            if let Event::UserEvent(user_ev) = event {
                if matches!(user_ev, UserEvent::Started(_)) {
                    awaiting_connection = Some(std::time::Instant::now());
                }
                match user_ev {
                    UserEvent::Toast(t) => center.show(t),
                    UserEvent::ToastInput(input) => center.handle(input),
                    UserEvent::CheckDone(id,found) => {
                        if center.finish(id,found.as_deref()) {
                            if let Some(v)=found { let _=proxy.send_event(UserEvent::Ask(Dialog::Upgrade(v))); }
                        }
                    }
                    UserEvent::Ask(dialog) => {
                        if !dialog_open {
                            dialog_open=true;
                            let reply=proxy.clone();
                            thread::spawn(move || {
                                let action=dialog.ask().then_some(match dialog {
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
                        let menu = build_menu(&paths, &last_state, false, lite, &notice);
                        tray_icon.set_menu(appearance::present(menu,&last_state));
                    }
                    // An action may have finished while an earlier poll was in flight.
                    UserEvent::Polled(previous, _) if !Arc::ptr_eq(&previous, &last_state) => {}
                    UserEvent::Started(st) | UserEvent::StateUpdated(st) | UserEvent::Polled(_, st) => {
                        let (next, text) = st.indicator();
                        if let Some(started) = awaiting_connection {
                            let expired = started.elapsed() > Duration::from_secs(30);
                            if st.api_ok || expired {
                                awaiting_connection = None;
                            }
                            if !expired && next == Indicator::Active && st.tun_enabled != Some(false) {
                                let server = st.endpoint.as_deref().unwrap_or("");
                                center.show(Toast::connected(server, st.delays.get(server).copied()));
                            }
                        }
                        let target=if awaiting_connection.is_some() {"WAIT"} else {st.light()};
                        if light!=target && tray_icon.set_icon(Some(icon::pilot(target))).is_ok(){
                            light=target;
                        }
                        if text != tooltip && tray_icon.set_tooltip(Some(&text)).is_ok() {
                            tooltip = text;
                        }
                        let new_menu = build_menu(&paths, &st, false, lite, &notice);
                        tray_icon.set_menu(appearance::present(new_menu,&st));
                        appearance::set_light(light);
                        #[cfg(windows)]
                        if let Some(panel) = &mut panel {
                            panel.refresh(&paths, &st, false);
                        }
                        last_state = Arc::new(st);
                        #[cfg(target_os = "macos")]
                        if !lite && !appearance::tweed() { panel::update(&last_state); }
                        *shared_state.lock().unwrap() = last_state.clone();
                    }
                    #[cfg(windows)]
                    UserEvent::TweedClick(rect,x,y) => {
                        if let Some(rows)=appearance::snapshot(){
                            tweed_win::open(rows,rect,x,y,proxy.clone());
                        }
                    }
                    #[cfg(windows)]
                    UserEvent::PanelClick(x, y) => {
                        if let Some(panel) = &mut panel {
                            panel.toggle(x, y, &paths, &last_state);
                        }
                    }
                    #[cfg(windows)]
                    UserEvent::PanelNavigate(settings) => {
                        if let Some(panel) = &mut panel {
                            panel.navigate(settings, &paths, &last_state);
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
                    #[cfg(windows)]
                    UserEvent::ThemeChanged => {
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
                            let Ok(mode) = crate::system::tray_mode(&paths) else { return };
                            if lite == (mode == "lite") { return; }
                            lite = mode == "lite";
                            #[cfg(windows)]
                            {
                                panel = if lite || appearance::tweed() { None } else {
                                    windows_panel::Panel::install(&tray_icon, proxy.clone())
                                };
                                tray_icon.set_show_menu_on_left_click(panel.is_none());
                            }
                            #[cfg(target_os = "macos")]
                            {
                                tray_icon.set_show_menu_on_left_click(lite);
                                if !lite && !appearance::tweed() { panel::update(&last_state); }
                            }
                            tray_icon.set_menu(appearance::present(build_menu(&paths, &last_state, false, lite, &notice),&last_state));
                        }
                    }
                    UserEvent::MenuClicked(id) => {
                        #[cfg(any(windows, target_os = "macos"))]
                        if let Some(value)=id.0.strip_prefix("appearance:"){
                            if let Err(e)=appearance::save(&paths,value){
                                eprintln!("Не удалось сохранить оформление: {e}");
                                notice="Не удалось сохранить оформление".into();
                            }
                            #[cfg(windows)]
                            tweed_win::close();
                            center.restyle();
                            #[cfg(windows)]
                            {
                                panel=None;
                                if !lite && !appearance::tweed(){panel=windows_panel::Panel::install(&tray_icon,proxy.clone());}
                                tray_icon.set_show_menu_on_left_click(panel.is_none());
                            }
                            tray_icon.set_menu(appearance::present(build_menu(&paths,&last_state,false,lite,&notice),&last_state));
                            appearance::set_light(light);
                            #[cfg(target_os="macos")]
                            if !lite && !appearance::tweed(){panel::update(&last_state);}
                            return;
                        }
                        #[cfg(any(windows,target_os="macos"))]
                        if let Some(mode) = id.0.strip_prefix("tray:") {
                            if let Err(e) = crate::system::set_tray_mode(&paths, mode) {
                                eprintln!("Не удалось сохранить интерфейс трея: {e}");
                                tray_icon.set_menu(appearance::present(build_menu(&paths, &last_state, false, lite, &notice),&last_state));
                            } else {
                                let _ = proxy.send_event(UserEvent::RefreshClient);
                            }
                            return;
                        }
                        let id_str = id.0.as_str();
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
                            let new_menu = build_menu(&paths, &last_state, result.is_err(), lite, &notice);
                            #[cfg(windows)]
                            if let Some(panel) = &mut panel {
                                panel.refresh(&paths, &last_state, result.is_err());
                            }
                            tray_icon.set_menu(appearance::present(new_menu,&last_state));
                            return;
                        }

                        if matches!(id_str, "vpn_on" | "vpn_off") {
                            awaiting_connection = None;
                            if id_str=="vpn_on"{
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
                                let code = crate::system::start_with_feedback(&act_paths,false,&mut critical);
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
                                    let _ = act_proxy.send_event(UserEvent::Started(fresh));
                                    if !update.is_empty() && update != act_upd {
                                        let _=act_proxy.send_event(UserEvent::Toast(Toast::available(&update)));
                                    }
                                    return;
                                }
                                let _ = act_proxy.send_event(UserEvent::StateUpdated(fresh));
                                return;
                            } else if action_id == "vpn_off" {
                                if cmd_off(&act_paths)==0 {
                                    let _=act_proxy.send_event(UserEvent::Toast(Toast::off()));
                                }
                            } else if action_id == "update_sub" {
                                let result = crate::config::try_update_and_reload(&act_paths, None, None);
                                let fresh=fetch_state(&act_paths,&act_upd);
                                let toast=subscription_result(result,fresh.server_count);
                                let _=act_proxy.send_event(UserEvent::Toast(toast));
                                let _=act_proxy.send_event(UserEvent::StateUpdated(fresh));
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
                                let fresh = fetch_state(&act_paths, found.as_deref().unwrap_or(&act_upd));
                                let _ = act_proxy.send_event(UserEvent::StateUpdated(fresh));
                                return;
                            } else if action_id == "upgrade_client" {
                                report("Обновляем клиент…", false);
                                if let Ok(mut updater) = tray_command() {
                                    updater.env("MIHOMO_TRAY_UPGRADE", "1").args(["upgrade", "client"]);
                                    match updater.status() {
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
