use crate::paths::Paths;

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
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use serde_json::json;
    use tao::event::Event;
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tray_icon::menu::{
        CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu,
    };
    use tray_icon::{Icon, TrayIconBuilder};

    use crate::api::{
        api_get, api_request, last_delay, percent_encode, resolve_active_chain, resolve_group_name, tray_get,
    };
    use crate::config::update_and_reload;
    use crate::{core::Core, system::core_switch::{self, CoreInfo}};
    use crate::paths::{Paths, VERSION};
    use crate::presets::save_mode;
    use crate::system::{
        cmd_off, cmd_on, fetch_remote_version, is_update_check_enabled,
        is_version_greater, now_unix_secs, open_web_ui, read_update_state,
        set_update_check_enabled, write_update_state, UpdateState,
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
        assert_eq!(state.indicator(), (Indicator::Active, "mihomo-lite: Test".into()));
        state.mode = "direct".into();
        assert_eq!(state.indicator().0, Indicator::Paused);
    }

    enum UserEvent {
        StateUpdated(TrayState),
        Polled(Arc<TrayState>, TrayState),
        MenuClicked(MenuId),
    }

    fn make_shield_icon(r: u8, g: u8, b: u8) -> Icon {
        let size: u32 = 32;
        let mut rgba = vec![0u8; (size * size * 4) as usize];

        // Simple 6-point shield polygon rasterization
        let poly: [(f32, f32); 6] = [
            (16.0, 2.0),
            (28.0, 7.0),
            (27.0, 17.0),
            (16.0, 30.0),
            (5.0, 17.0),
            (4.0, 7.0),
        ];

        for y in 0..size {
            for x in 0..size {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                if point_in_polygon(px, py, &poly) {
                    let dist = min_edge_distance(px, py, &poly);
                    let idx = ((y * size + x) * 4) as usize;
                    if dist < 1.8 {
                        // White border
                        rgba[idx] = 255;
                        rgba[idx + 1] = 255;
                        rgba[idx + 2] = 255;
                        rgba[idx + 3] = 255;
                    } else {
                        rgba[idx] = r;
                        rgba[idx + 1] = g;
                        rgba[idx + 2] = b;
                        rgba[idx + 3] = 255;
                    }
                }
            }
        }

        Icon::from_rgba(rgba, size, size).expect("valid tray icon RGBA")
    }

    fn point_in_polygon(x: f32, y: f32, poly: &[(f32, f32)]) -> bool {
        let mut inside = false;
        let mut j = poly.len() - 1;
        for i in 0..poly.len() {
            let (xi, yi) = poly[i];
            let (xj, yj) = poly[j];
            let intersect = ((yi > y) != (yj > y))
                && (x < (xj - xi) * (y - yi) / (yj - yi + f32::EPSILON) + xi);
            if intersect {
                inside = !inside;
            }
            j = i;
        }
        inside
    }

    fn min_edge_distance(px: f32, py: f32, poly: &[(f32, f32)]) -> f32 {
        let mut best = f32::MAX;
        for i in 0..poly.len() {
            let (x1, y1) = poly[i];
            let (x2, y2) = poly[(i + 1) % poly.len()];
            let dx = x2 - x1;
            let dy = y2 - y1;
            let len_sq = dx * dx + dy * dy;
            let t = if len_sq > 0.0 {
                (((px - x1) * dx + (py - y1) * dy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cx = x1 + t * dx;
            let cy = y1 + t * dy;
            let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            if d < best {
                best = d;
            }
        }
        best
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
        st.api_ok && !st.group.is_empty() && !st.current.is_empty()
            && st.server == st.current && st.mode.eq_ignore_ascii_case(mode)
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
        })).unwrap();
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
                st.server = chain.last().cloned().unwrap_or(group);
            }
        }

        Some(st)
    }

    fn check_update_if_due(paths: &Paths, manual: bool) -> String {
        if !manual && !matches!(is_update_check_enabled(paths), Ok(true)) {
            return String::new();
        }
        let st = read_update_state(paths);
        let now = now_unix_secs();
        if !manual && now.saturating_sub(st.checked_at) < 12 * 3600 {
            if is_version_greater(&st.latest_version, VERSION) {
                return st.latest_version;
            }
            return String::new();
        }
        if let Some(remote) = fetch_remote_version(4) {
            let has_update = is_version_greater(&remote, VERSION);
            let notified = if has_update {
                remote.clone()
            } else {
                st.notified_version
            };
            write_update_state(
                paths,
                &UpdateState {
                    checked_at: now,
                    latest_version: remote.clone(),
                    notified_version: notified,
                },
            );
            if has_update {
                return remote;
            }
        }
        String::new()
    }

    fn append_cores(menu: &Menu, state: &TrayState) {
        let Some(info) = &state.cores else { return };
        let name = info.managed.as_ref().map(|core| core.name()).unwrap_or("ошибка чтения");
        let choices = Submenu::new(format!("Ядро клиента ({name})"), true);
        for (core, label) in [(Core::Mihomo, "mihomo"), (Core::MeowZ, "MeowZ (экспериментально)")] {
            let checked = info.preferred == Ok(core);
            let _ = choices.append(&CheckMenuItem::with_id(
                format!("core:{}", core.name()), label, info.managed.is_ok() && (!checked || info.managed != Ok(core)), checked, None,
            ));
        }
        if !info.installed {
            let label = if cfg!(windows) {
                "Установить MeowZ 1.4.1 и Wintun"
            } else {
                "Установить MeowZ 1.4.1"
            };
            let _ = choices.append(&MenuItem::with_id(
                "core:install", label, true, None,
            ));
        }
        let note = if let Some(error) = &state.core_error {
            error.as_str()
        } else if info.managed.is_err() {
            "Ошибка чтения managed-core.txt"
        } else if info.preferred.is_err() {
            "Ошибка чтения core.txt — выберите ядро"
        } else if info.managed == Ok(Core::MeowZ) {
            match (state.running, state.tun_enabled) {
                (_, Some(true)) => "MeowZ: TUN включён",
                (_, Some(false)) => "MeowZ: TUN выключен",
                (true, None) => "MeowZ запущен. Статус TUN неизвестен",
                (false, None) if state.process_error.is_some() => "Статус MeowZ неизвестен",
                (false, None) => "Выбран MeowZ. VPN выключен",
            }
        } else if !info.installed {
            "MeowZ не установлен"
        } else {
            "MeowZ с TUN доступен для smart-ru-lite"
        };
        let _ = choices.append(&MenuItem::with_id("core_note", note, false, None));
        let _ = menu.append(&choices);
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
        let paths = Paths { cfg_dir: dir.0.clone(), mihomo_bin: dir.0.join("mihomo") };
        let initial = CoreInfo::read(&paths);
        let error = select_core(&paths, "install").unwrap_err();
        assert!(error.contains("системной службе"), "{error}");
        assert_eq!(CoreInfo::read(&paths), initial);
    }

    #[test]
    fn tray_and_cli_share_preference_without_changing_the_managed_core() {
        let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
        let paths = Paths { cfg_dir: dir.0.clone(), mihomo_bin: dir.0.join("mihomo") };
        let initial = CoreInfo::read(&paths);
        assert!(select_core(&paths, "invalid").is_err());
        assert_eq!(CoreInfo::read(&paths), initial);
        select_core(&paths, "meowz").unwrap();
        let selected = CoreInfo::read(&paths);
        assert_ne!(selected, initial);
        assert_eq!(selected.preferred, Ok(Core::MeowZ));
        assert_eq!(selected.managed, Ok(Core::Mihomo));
        assert_eq!(selected.summary(), "Ядро клиента: mihomo | Предпочтение: meowz");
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

    fn build_menu(paths: &Paths, st: &TrayState, toggle_failed: bool) -> Menu {
        let menu = Menu::new();

        if let Some(error) = &st.process_error {
            let _ = menu.append(&MenuItem::with_id("hdr", error, false, None));
            append_cores(&menu, st);
            let _ = menu.append(&MenuItem::with_id("quit", "Закрыть иконку", true, None));
            return menu;
        }

        let status_label = if !st.running {
            "○ VPN: Выключен".to_string()
        } else if !st.api_ok {
            "⏸ VPN: API недоступен".to_string()
        } else if st.mode == "direct" {
            "⏸ VPN: Пауза (Direct)".to_string()
        } else {
            let srv = if st.server.is_empty() {
                &st.mode
            } else {
                &st.server
            };
            format!("● VPN: {srv}")
        };
        let _ = menu.append(&MenuItem::with_id("hdr", status_label, false, None));
        let _ = menu.append(&PredefinedMenuItem::separator());

        if !st.running {
            let _ = menu.append(&MenuItem::with_id("vpn_on", "▶ Подключиться (vpn on)", true, None));
        } else if st.mode == "direct" {
            let _ = menu.append(&MenuItem::with_id("mode:rule", "▶ Продолжить VPN (Rule)", true, None));
        } else {
            let _ = menu.append(&MenuItem::with_id("mode:direct", "⏸ Пауза (Direct)", true, None));
        }

        append_cores(&menu, st);

        if st.running && !st.group.is_empty() && !st.nodes.is_empty() {
            let srv_menu = Submenu::new(format!("Сменить сервер ({})", st.group), true);
            let _ = srv_menu.append(&MenuItem::with_id("ping", "↻ Пинг серверов", true, None));
            let _ = srv_menu.append(&PredefinedMenuItem::separator());
            for node in &st.nodes {
                let label = match st.delays.get(node) {
                    Some(d) => format!("{node}  ({d} ms)"),
                    None => node.clone(),
                };
                let id = format!("node:{node}");
                let checked = *node == st.current;
                let _ = srv_menu.append(&CheckMenuItem::with_id(id, label, true, checked, None));
            }
            let _ = menu.append(&srv_menu);
        }

        if st.running {
            let mode_menu = Submenu::new(format!("Режим ({})", st.mode), true);
            for (id, title) in [
                ("rule", "По правилам (Rule)"),
                ("global", "Всё через VPN (Global)"),
                ("direct", "Напрямую (Direct)"),
            ] {
                let _ = mode_menu.append(&CheckMenuItem::with_id(
                    format!("mode:{id}"),
                    title,
                    true,
                    st.mode == id,
                    None,
                ));
            }
            let _ = menu.append(&mode_menu);
        }

        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&MenuItem::with_id("ui", "Открыть Web UI", true, None));
        let _ = menu.append(&MenuItem::with_id("update_sub", "Обновить подписку", true, None));

        if !st.available_update.is_empty() && is_version_greater(&st.available_update, VERSION) {
            let _ = menu.append(&MenuItem::with_id(
                "upgrade_client",
                format!("⬆ Обновить клиент (v{})", st.available_update),
                true,
                None,
            ));
        } else {
            let _ = menu.append(&MenuItem::with_id(
                "check_update",
                "Проверить обновления",
                true,
                None,
            ));
        }

        let setting = is_update_check_enabled(paths);
        let label = if setting.is_err() {
            "Автопроверка недоступна — проверьте update-check.off"
        } else if toggle_failed {
            "Автопроверка обновлений — не удалось сохранить"
        } else {
            "Автопроверка обновлений"
        };
        let _ = menu.append(&CheckMenuItem::with_id(
            "toggle_autocheck", label, setting.is_ok(), setting.unwrap_or(false), None,
        ));

        let _ = menu.append(&PredefinedMenuItem::separator());
        if st.running {
            let _ = menu.append(&MenuItem::with_id("vpn_off", "Выключить VPN (vpn off)", true, None));
        }
        let _ = menu.append(&MenuItem::with_id("quit", "Закрыть иконку", true, None));
        menu
    }

    pub fn run(paths: Paths) -> i32 {
        #[allow(unused_mut)]
        let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
        #[cfg(target_os = "macos")]
        {
            use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
            event_loop.set_activation_policy(ActivationPolicy::Accessory);
        }
        let proxy = event_loop.create_proxy();

        let icon_active = make_shield_icon(0x22, 0xC5, 0x5E);
        let icon_paused = make_shield_icon(0xF5, 0x9E, 0x0B);
        let icon_off = make_shield_icon(0x6B, 0x72, 0x80);

        let presentation = move |st: &TrayState| {
            let (indicator, tooltip) = st.indicator();
            let icon = match indicator {
                Indicator::Off => &icon_off,
                Indicator::Paused => &icon_paused,
                Indicator::Active => &icon_active,
            };
            (icon.clone(), tooltip)
        };
        let initial_state = Arc::new(fetch_state(&paths, ""));
        let (icon, tooltip) = presentation(&initial_state);
        let initial_menu = build_menu(&paths, &initial_state, false);

        let tray_icon = TrayIconBuilder::new()
            .with_menu(Box::new(initial_menu))
            .with_tooltip(&tooltip)
            .with_icon(icon)
            .build()
            .expect("failed to build tray icon");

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
                let previous = poll_state.lock().unwrap().clone();
                let update = if ticks % 50 == 0 {
                    check_update_if_due(&poll_paths, false)
                } else {
                    previous.available_update.clone()
                };
                // The initial menu already has a fresh list. Reconcile delays and
                // provider changes every fifth tick even if the selection is stable.
                let next = if ticks == 0 {
                    (previous.available_update != update).then(|| TrayState {
                        available_update: update,
                        ..(*previous).clone()
                    })
                } else {
                    poll(&poll_paths, &update, (ticks % 5 != 0).then_some(previous.as_ref()))
                };
                if let Some(next) = next.filter(|next| next != previous.as_ref()) {
                    if poll_proxy.send_event(UserEvent::Polled(previous, next)).is_err() {
                        break;
                    }
                }
                ticks = ticks.wrapping_add(1);
                thread::sleep(Duration::from_secs(12));
            }
        });

        let mut last_state = initial_state;
        event_loop.run(move |event, _, control_flow| {
            *control_flow = ControlFlow::Wait;

            if let Event::UserEvent(user_ev) = event {
                match user_ev {
                    // An action may have finished while an earlier poll was in flight.
                    UserEvent::Polled(previous, _) if !Arc::ptr_eq(&previous, &last_state) => {}
                    UserEvent::StateUpdated(st) | UserEvent::Polled(_, st) => {
                        let (icon, tooltip) = presentation(&st);
                        let _ = tray_icon.set_icon(Some(icon));
                        let _ = tray_icon.set_tooltip(Some(tooltip));
                        let new_menu = build_menu(&paths, &st, false);
                        tray_icon.set_menu(Some(Box::new(new_menu)));
                        last_state = Arc::new(st);
                        *shared_state.lock().unwrap() = last_state.clone();
                    }
                    UserEvent::MenuClicked(id) => {
                        let id_str = id.0.as_str();
                        if id_str == "quit" {
                            *control_flow = ControlFlow::Exit;
                            return;
                        }
                        if id_str == "ui" {
                            open_web_ui(&paths);
                            return;
                        }
                        if id_str == "toggle_autocheck" {
                            let result = is_update_check_enabled(&paths)
                                .and_then(|enabled| set_update_check_enabled(&paths, !enabled));
                            if let Err(e) = &result {
                                eprintln!("Не удалось изменить автопроверку обновлений: {e}");
                            }
                            let new_menu = build_menu(&paths, &last_state, result.is_err());
                            tray_icon.set_menu(Some(Box::new(new_menu)));
                            return;
                        }

                        let action_id = id_str.to_string();
                        let act_paths = paths.clone();
                        let act_proxy = proxy.clone();
                        let act_group = last_state.group.clone();
                        let act_upd = last_state.available_update.clone();

                        thread::spawn(move || {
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
                                cmd_on(&act_paths, false);
                            } else if action_id == "vpn_off" {
                                cmd_off(&act_paths);
                            } else if action_id == "update_sub" {
                                update_and_reload(&act_paths, None, None);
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
                            } else if action_id == "check_update" {
                                let found = check_update_if_due(&act_paths, true);
                                let fresh = fetch_state(&act_paths, &found);
                                let _ = act_proxy.send_event(UserEvent::StateUpdated(fresh));
                                return;
                            } else if action_id == "upgrade_client" {
                                if let Ok(exe) = std::env::current_exe() {
                                    #[cfg(target_os = "macos")]
                                    let mut updater = std::process::Command::new(exe);
                                    #[cfg(target_os = "linux")]
                                    let mut updater = {
                                        let mut command = std::process::Command::new(exe);
                                        command.env("MIHOMO_TRAY_UPGRADE", "1");
                                        command
                                    };
                                    #[cfg(windows)]
                                    let mut updater = crate::windows::hidden(exe);
                                    if let Err(e) = updater.args(["upgrade", "client"]).spawn() {
                                        eprintln!("Не удалось запустить обновление: {e}");
                                    }
                                }
                                return;
                            }

                            let fresh = fetch_state(&act_paths, &act_upd);
                            let _ = act_proxy.send_event(UserEvent::StateUpdated(fresh));
                        });
                    }
                }
            }
        });
    }
}
