use super::TrayState;
enum Action {
    Connect,
    Pause,
    Resume,
    Disconnect,
}

fn connection_item(action: Action) -> Entry {
    use Action::*;
    let (id, label) = match action {
        Connect => ("vpn_on", "Подключиться"),
        Resume => ("mode:rule", "Вернуться к правилам"),
        Pause => ("mode:direct", "Приостановить VPN"),
        Disconnect => ("vpn_off", "Отключить VPN"),
    };
    item(id, label, true)
}

use crate::core::Core;
use crate::paths::{Paths, VERSION};
use crate::system::{is_update_check_enabled, is_version_greater};
pub(super) enum Entry {
    Item {
        id: String,
        title: String,
        enabled: bool,
        checked: Option<bool>,
    },
    Submenu(String, Vec<Entry>),
    Separator,
}

pub(super) fn item(id: impl Into<String>, title: impl Into<String>, enabled: bool) -> Entry {
    Entry::Item {
        id: id.into(),
        title: title.into(),
        enabled,
        checked: None,
    }
}

pub(super) fn check(id: impl Into<String>, title: impl Into<String>, enabled: bool, checked: bool) -> Entry {
    Entry::Item {
        id: id.into(),
        title: title.into(),
        enabled,
        checked: Some(checked),
    }
}

fn append_cores(menu: &mut Vec<Entry>, state: &TrayState) {
    let Some(info) = &state.cores else { return };
    let name = info
        .managed
        .as_ref()
        .map(|core| core.display_name())
        .unwrap_or("ошибка чтения");
    let mut choices = Vec::new();
    for (core, label) in [
        (Core::Mihomo, "mihomo (рекомендуется)"),
        (Core::MeowZ, "Breeze Core (экспериментально)"),
    ] {
        let checked = info.preferred == Ok(core);
        choices.push(check(
            format!("core:{}", core.name()),
            label,
            info.managed.is_ok() && (!checked || info.managed != Ok(core)),
            checked,
        ));
    }
    if !info.installed {
        let label = if cfg!(windows) {
            "Установить Breeze Core и Wintun"
        } else {
            "Установить Breeze Core"
        };
        choices.push(item("core:install", label, true));
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        choices.push(item("tool:core-info", "Состояние и совместимость…", true));
        if info.managed == Ok(Core::Mihomo) {
            choices.push(item("tool:upgrade", "Обновить mihomo…", state.process_error.is_none()));
        }
    }
    let available;
    let note = if let Some(error) = &state.core_error {
        Some(error.as_str())
    } else if info.managed.is_err() {
        Some("Ошибка чтения managed-core.txt")
    } else if info.preferred.is_err() {
        Some("Ошибка чтения core.txt — выберите ядро")
    } else if info.managed == Ok(Core::MeowZ) {
        match (state.running, state.tun_enabled) {
            (_, Some(true)) => None,
            (_, Some(false)) => Some("Breeze Core: TUN выключен"),
            (true, None) => Some("Breeze Core запущен. Статус TUN неизвестен"),
            (false, None) if state.process_error.is_some() => Some("Статус Breeze Core неизвестен"),
            (false, None) => Some("Выбран Breeze Core. VPN выключен"),
        }
    } else if !info.installed {
        Some("Breeze Core не установлен")
    } else {
        available = format!("Breeze Core с TUN: {}", crate::system::core_switch::MEOWZ_PRESETS);
        Some(available.as_str())
    };
    if let Some(note) = note {
        choices.push(item("core_note", note, false));
    }
    menu.push(Entry::Submenu(format!("Ядро VPN · {name}"), choices));
}

#[cfg(target_os = "linux")]
pub(super) fn node_label(st: &TrayState, node: &str) -> String {
    match st.delays.get(node) {
        Some(d) if *d > 0 => format!("{node} · {d} мс"),
        _ => node.to_owned(),
    }
}

pub(super) fn build_menu(
    paths: &Paths,
    st: &TrayState,
    toggle_failed: bool,
    notice: &str,
) -> Vec<Entry> {
    let mut menu = Vec::new();

    if st.checking {
        menu.push(item("hdr", "Проверка подключения…", false));
        return menu;
    }
    let status = status_label(st);
    menu.push(item("hdr", status, false));
    #[cfg(any(windows, target_os = "macos"))]
    let (accounts, dates) = subscriptions(paths, st.process_error.is_none());
    #[cfg(any(windows, target_os = "macos"))]
    if let Some([updated, expires]) = dates {
        menu.push(item("sub_updated", updated, false));
        menu.push(item("sub_expiry", expires, false));
        menu.push(Entry::Separator);
    }
    if !notice.is_empty() {
        menu.push(item("notice", notice, false));
    }
    if let Some(error) = &st.core_error {
        menu.push(item("core_error", error, false));
    }
    let ready = st.process_error.is_none() && st.running && st.api_ok;
    if st.process_error.is_none() {
        if !st.running {
            menu.push(connection_item(Action::Connect));
        } else {
            if ready {
                let action = if st.mode == "direct" {
                    Action::Resume
                } else {
                    Action::Pause
                };
                menu.push(connection_item(action));
            }
            menu.push(connection_item(Action::Disconnect));
        }
    }

    if ready {
        menu.push(Entry::Separator);
    }
    if ready && !st.group.is_empty() && !st.nodes.is_empty() {
        #[cfg(any(windows, target_os = "macos"))]
        menu.push(item("servers", "Выбор сервера…", true));
        #[cfg(target_os = "linux")]
        {
            let mut srv_menu = Vec::with_capacity(st.nodes.len() + 3);
            srv_menu.push(item("group", &st.group, false));
            srv_menu.push(item("ping", "Проверить задержку", true));
            srv_menu.push(Entry::Separator);
            for node in &st.nodes {
                let label = node_label(st, node);
                let id = format!("node:{node}");
                let checked = *node == st.current;
                srv_menu.push(check(id, label, true, checked));
            }
            menu.push(Entry::Submenu("Сменить сервер".into(), srv_menu));
        }
    }

    if ready {
        let modes = [
            ("rule", "По правилам"),
            ("global", "Всё через VPN"),
            ("direct", "Напрямую"),
        ];
        let title = modes
            .iter()
            .find(|(id, _)| *id == st.mode)
            .map(|(_, title)| format!("Режим · {title}"))
            .unwrap_or_else(|| "Режим маршрутизации".into());
        let mut mode_menu = Vec::new();
        for (id, title) in modes {
            mode_menu.push(check(format!("mode:{id}"), title, true, st.mode == id));
        }
        menu.push(Entry::Submenu(title, mode_menu));
    }

    #[cfg(any(windows, target_os = "macos"))]
    menu.push(super::tools::routing(paths, st.process_error.is_none()));

    menu.push(Entry::Separator);
    #[cfg(any(windows, target_os = "macos"))]
    menu.push(accounts);
    menu.push(item("ui", "Веб-панель VPN", ready));
    menu.push(item(
        "update_sub",
        "Обновить подписку",
        st.process_error.is_none(),
    ));

    if update_available(st) && !cfg!(target_os = "macos") {
        menu.push(item(
            "upgrade_client",
            format!("Обновить до v{}", st.available_update),
            true,
        ));
    }
    let settings = build_settings(paths, st, toggle_failed, cfg!(target_os = "macos"));
    menu.push(Entry::Submenu("Настройки".into(), settings));
    menu.push(Entry::Separator);
    menu.push(item("quit", "Закрыть трей", true));
    menu
}

fn update_available(st: &TrayState) -> bool {
    !st.available_update.is_empty() && is_version_greater(&st.available_update, VERSION)
}

#[cfg(any(windows, test))]
fn service_item(installed: bool, state: &TrayState) -> Entry {
    if installed {
        item("service_status", "Служба VPN установлена", false)
    } else if state.running {
        item("service_status", "Для установки службы отключите VPN", false)
    } else {
        item(
            "tool:install-service",
            "Установить службу VPN для запуска без запроса прав…",
            state.process_error.is_none(),
        )
    }
}

#[cfg(test)]
#[test]
fn service_install_requires_stopped_vpn_and_missing_service() {
    let mut state = TrayState::default();
    let enabled = |installed, state: &TrayState| {
        matches!(service_item(installed, state), Entry::Item { id, enabled: true, .. }
            if id == "tool:install-service")
    };
    assert!(enabled(false, &state));
    assert!(!enabled(true, &state));
    state.running = true;
    assert!(!enabled(false, &state));
    state.running = false;
    state.process_error = Some("unknown".into());
    assert!(!enabled(false, &state));
}

fn build_settings(
    paths: &Paths,
    st: &TrayState,
    toggle_failed: bool,
    include_upgrade: bool,
) -> Vec<Entry> {
    let mut settings = Vec::new();
    #[cfg(any(windows, target_os = "macos"))]
    {
        let available = st.process_error.is_none();
        settings.push(super::tools::rule_menu(available));
        settings.push(super::tools::reports(available && st.running && st.api_ok));
        settings.push(Entry::Separator);
        settings.push(item("section:general", "ОСНОВНЫЕ", false));
        settings.extend(preferences(paths));
        let mut theme = Vec::new();
        for (value, label, checked) in [
            ("native", "Native", !super::appearance::tweed()),
            ("tweed", "Tweed", super::appearance::tweed()),
        ] {
            theme.push(check(
                format!("appearance:{value}"),
                label,
                !checked,
                checked,
            ));
        }
        let current = if super::appearance::tweed() { "Tweed" } else { "Native" };
        settings.push(Entry::Submenu(format!("Оформление · {current}"), theme));
        settings.push(Entry::Separator);
        settings.push(item("section:connection", "ПОДКЛЮЧЕНИЕ", false));
    }
    append_cores(&mut settings, st);
    #[cfg(windows)]
    if let Some(installed) = crate::system::core_switch::windows_backend::service_menu_state(paths) {
        settings.push(service_item(installed, st));
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        settings.push(interval_menu(paths));
        settings.push(Entry::Separator);
        settings.push(item("section:updates", "ОБНОВЛЕНИЯ КЛИЕНТА", false));
    }
    settings.push(item("check_update", format!("Проверить обновления · v{VERSION}"), true));
    if update_available(st) && include_upgrade {
        settings.push(item(
            "upgrade_client",
            format!("Обновить до v{}", st.available_update),
            true,
        ));
    }
    let setting = is_update_check_enabled(paths);
    let label = if setting.is_err() {
        "Автопроверка недоступна — проверьте update-check.off"
    } else if toggle_failed {
        "Автопроверка — ошибка сохранения"
    } else {
        "Проверять автоматически"
    };
    settings.push(check(
        "toggle_autocheck",
        label,
        setting.is_ok(),
        setting.unwrap_or(false),
    ));

    settings
}

pub(super) fn status_label(st: &TrayState) -> String {
    use super::Indicator;
    match st.status() {
        Indicator::Off => return "○ VPN выключен".into(),
        Indicator::ApiUnavailable => return "Нет связи с API ядра".into(),
        Indicator::Direct => return "Пауза · трафик идёт напрямую".into(),
        Indicator::Active => {}
        other => return st.status_text(&other).into(),
    }
    if st.server.is_empty() {
        return "Ядро запущено".into();
    }
    match st.delays.get(&st.server) {
        Some(d) if *d > 0 => format!("● {} · {d} мс", st.server),
        _ => format!("● {}", st.server),
    }
}

#[test]
fn status_shows_only_matching_latency_and_prioritizes_errors() {
    let mut st = TrayState {
        running: true,
        api_ok: true,
        server: "Berlin".into(),
        ..Default::default()
    };
    st.delays.insert("Paris".into(), 18);
    assert_eq!(status_label(&st), "● Berlin");
    st.delays.insert("Berlin".into(), 42);
    assert_eq!(status_label(&st), "● Berlin · 42 мс");
    st.mode = "direct".into();
    assert!(status_label(&st).starts_with("Пауза"));
    st.api_ok = false;
    assert!(status_label(&st).contains("API"));
}
#[cfg(any(windows, target_os = "macos"))]
fn subscriptions(paths: &Paths, ready: bool) -> (Entry, Option<[String; 2]>) {
    let Ok(list) = crate::config::accounts::Accounts::load(paths) else {
        return (item("bad_list", "Ошибка чтения подписок", false), None);
    };
    let mut dates = None;
    let mut entries = vec![item("pref:add:", "Добавить из буфера обмена…", true)];
    for a in list.entries {
        let active = list.active.as_ref() == Some(&a.url);
        if active {
            dates = Some(a.dates());
        }
        let id = a.id();
        let mut actions = vec![check(
            format!("pref:use:{id}"),
            if active {
                "Активная"
            } else {
                "Использовать"
            },
            ready && !active,
            active,
        )];
        for (i, label) in a.usage.labels().into_iter().enumerate() {
            actions.push(item(format!("usage:{id}:{i}"), label, false))
        }
        actions.extend([
            Entry::Separator,
            check(
                format!("pref:schedule:{id}"),
                "Автообновление",
                true,
                a.scheduled(),
            ),
            item(format!("pref:rename:{id}"), "Переименовать…", true),
            item(
                format!("pref:replace:{id}"),
                "Заменить ссылку из буфера…",
                !active || ready,
            ),
            item(format!("pref:delete:{id}"), "Удалить…", true),
        ]);
        let label = if active {
            format!("✓ {}", a.name)
        } else {
            a.name
        };
        entries.push(Entry::Submenu(label, actions));
    }
    (Entry::Submenu("Подписки".into(), entries), dates)
}

#[cfg(any(windows, target_os = "macos"))]
fn preferences(paths: &Paths) -> Vec<Entry> {
    use super::preferences::*;
    let startup = startup();
    use Notifications::*;
    let current = Notifications::load(paths);
    let modes = [("all", All), ("quiet", Quiet), ("errors", Errors)]
        .into_iter()
        .map(|(id, mode)| check(format!("pref:notifications:{id}"), mode.label(), true, mode == current))
        .collect();
    vec![
        check(
            "pref:startup",
            "Включать трей при запуске",
            startup.is_some(),
            startup.unwrap_or(false),
        ),
        check(
            "pref:connect",
            "Подключать VPN при запуске",
            true,
            paths.cfg_dir.join(CONNECT).exists(),
        ),
        Entry::Submenu(format!("Уведомления · {}", current.label()), modes),
    ]
}

#[cfg(any(windows, target_os = "macos"))]
fn interval_menu(paths: &Paths) -> Entry {
    let value =
        crate::paths::read_trimmed(&paths.autoupdate_hours()).unwrap_or_else(|| "off".into());
    let mut intervals = vec![check("pref:hours:off", "Выключено", true, value == "off")];
    for n in [1, 2, 4, 6, 12, 24] {
        intervals.push(check(
            format!("pref:hours:{n}"),
            format!("Каждые {n} ч"),
            true,
            value == n.to_string(),
        ));
    }
    intervals.push(item("pref:hours:custom", "Другой интервал…", true));
    let current = if value == "off" {
        "Выкл.".into()
    } else {
        format!("{value} ч")
    };
    Entry::Submenu(format!("Обновление подписок · {current}"), intervals)
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn legacy_subscription_menu_hides_the_link() {
    let home = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: home.0.clone(),
        mihomo_bin: home.0.join("missing"),
    };
    std::fs::write(paths.subscription_url(), "https://example.invalid/secret").unwrap();
    let (Entry::Submenu(_, list), Some(dates)) = subscriptions(&paths, true) else {
        panic!()
    };
    assert_eq!(dates, ["Подписка обновлена · нет данных", "Срок · не указан"]);
    let Entry::Submenu(name, items) = &list[1] else {
        panic!()
    };
    assert_eq!(name, "✓ Подписка 1");
    assert!(matches!(
        items[0],
        Entry::Item {
            enabled: false,
            checked: Some(true),
            ..
        }
    ));
    assert!(items.iter().any(|entry|matches!(entry,Entry::Item{id,checked:Some(true),..} if id.starts_with("pref:schedule:"))));
    for entry in items {
        if let Entry::Item { id, title, .. } = entry {
            assert!(!id.contains("secret") && !title.contains("secret"));
        }
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn interval_menu_keeps_custom_input() {
    let home = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: home.0.clone(),
        mihomo_bin: home.0.join("missing"),
    };
    let Entry::Submenu(title, options) = interval_menu(&paths) else { panic!() };
    assert_eq!(title, "Обновление подписок · Выкл.");
    let ids: Vec<_> = options
        .iter()
        .filter_map(|e| match e {
            Entry::Item { id, .. } => id.strip_prefix("pref:hours:"),
            _ => None,
        })
        .collect();
    assert_eq!(ids, ["off", "1", "2", "4", "6", "12", "24", "custom"]);
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn header_follows_active_subscription_and_disappears_without_one() {
    let home = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths { cfg_dir: home.0.clone(), mihomo_bin: home.0.join("missing") };
    let file = paths.cfg_dir.join("subscriptions.json");
    std::fs::write(file, r#"[{"name":"Old","url":"https://old.invalid"},
        {"name":"New","url":"https://new.invalid","updated_at":1709164800,"usage":{"expire":1893456000}}]"#).unwrap();
    let menu = || build_menu(&paths, &TrayState::default(), false, "");
    assert!(!menu().iter().any(|e| matches!(e, Entry::Item{id,..} if id.starts_with("sub_"))));
    std::fs::write(paths.subscription_url(), "https://new.invalid").unwrap();
    let rows = menu();
    assert!(matches!(&rows[0], Entry::Item{id,..} if id=="hdr"));
    assert!(matches!(&rows[1], Entry::Item{id,title,enabled:false,..} if id=="sub_updated" && title.contains("2024")));
    assert!(matches!(&rows[2], Entry::Item{id,title,enabled:false,..} if id=="sub_expiry" && title.starts_with("Окончание подписки · ") && (title.contains("2029") || title.contains("2030"))));
    assert!(matches!(&rows[3], Entry::Separator));
    assert!(matches!(&rows[4], Entry::Item{id,..} if id=="vpn_on"));
    assert!(matches!(rows.last(), Some(Entry::Item{id,..}) if id=="quit"));
}
