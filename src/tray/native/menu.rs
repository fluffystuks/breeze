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

fn item(id: impl Into<String>, title: impl Into<String>, enabled: bool) -> Entry {
    Entry::Item {
        id: id.into(),
        title: title.into(),
        enabled,
        checked: None,
    }
}

fn check(id: impl Into<String>, title: impl Into<String>, enabled: bool, checked: bool) -> Entry {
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
        .map(|core| core.name())
        .unwrap_or("ошибка чтения");
    let mut choices = Vec::new();
    for (core, label) in [
        (Core::Mihomo, "mihomo (рекомендуется)"),
        (Core::MeowZ, "MeowZ (экспериментально)"),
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
            "Установить MeowZ 1.4.1 и Wintun"
        } else {
            "Установить MeowZ 1.4.1"
        };
        choices.push(item("core:install", label, true));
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
            (_, Some(false)) => Some("MeowZ: TUN выключен"),
            (true, None) => Some("MeowZ запущен. Статус TUN неизвестен"),
            (false, None) if state.process_error.is_some() => Some("Статус MeowZ неизвестен"),
            (false, None) => Some("Выбран MeowZ. VPN выключен"),
        }
    } else if !info.installed {
        Some("MeowZ не установлен")
    } else {
        available = format!("MeowZ с TUN: {}", crate::system::core_switch::MEOWZ_PRESETS);
        Some(available.as_str())
    };
    if let Some(note) = note {
        choices.push(item("core_note", note, false));
    }
    menu.push(Entry::Submenu(format!("Ядро VPN · сейчас {name}"), choices));
}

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

    menu.push(Entry::Separator);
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
    #[allow(unused_mut)]
    let mut settings = build_settings(paths, st, toggle_failed, cfg!(target_os = "macos"));
    #[cfg(any(windows, target_os = "macos"))]
    {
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
        settings.push(Entry::Submenu("Интерфейс трея".into(), theme));
    }
    menu.push(Entry::Submenu("Настройки".into(), settings));
    menu.push(Entry::Separator);
    menu.push(item("quit", "Закрыть трей", true));
    menu
}

fn update_available(st: &TrayState) -> bool {
    !st.available_update.is_empty() && is_version_greater(&st.available_update, VERSION)
}

fn build_settings(
    paths: &Paths,
    st: &TrayState,
    toggle_failed: bool,
    include_upgrade: bool,
) -> Vec<Entry> {
    let mut settings = Vec::new();
    append_cores(&mut settings, st);
    settings.push(item(
        "version",
        format!("Текущая версия: mihomo-lite v{VERSION}"),
        false,
    ));
    if update_available(st) {
        if include_upgrade {
            settings.push(item(
                "upgrade_client",
                format!("Обновить до v{}", st.available_update),
                true,
            ));
        }
    } else {
        settings.push(item("check_update", "Проверить обновления", true));
    }
    let setting = is_update_check_enabled(paths);
    let label = if setting.is_err() {
        "Автопроверка недоступна — проверьте update-check.off"
    } else if toggle_failed {
        "Автопроверка — ошибка сохранения"
    } else {
        "Автоматическая проверка обновлений"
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
    if let Some(error) = &st.process_error {
        return error.clone();
    }
    if !st.running {
        return "○ VPN выключен".into();
    }
    if !st.api_ok {
        return "Нет связи с API ядра".into();
    }
    if st.tun_enabled == Some(false) {
        return "TUN выключен".into();
    }
    if st.mode == "direct" {
        return "Пауза · трафик идёт напрямую".into();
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
