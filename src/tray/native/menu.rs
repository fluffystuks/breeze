use super::TrayState;
enum Action {
    Connect,
    Pause,
    Resume,
    Disconnect,
}

fn connection_item(action: Action) -> MenuItem {
    use Action::*;
    let (id, label) = match action {
        Connect => ("vpn_on", "Подключиться"),
        Resume => ("mode:rule", "Вернуться к правилам"),
        Pause => ("mode:direct", "Приостановить VPN"),
        Disconnect => ("vpn_off", "Отключить VPN"),
    };
    MenuItem::with_id(id, label, true, None)
}

use crate::core::Core;
use crate::paths::{Paths, VERSION};
use crate::system::{is_update_check_enabled, is_version_greater};
use tray_icon::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

fn append_cores(menu: &Submenu, state: &TrayState) {
    let Some(info) = &state.cores else { return };
    let name = info
        .managed
        .as_ref()
        .map(|core| core.name())
        .unwrap_or("ошибка чтения");
    let choices = Submenu::new(format!("Ядро VPN · сейчас {name}"), true);
    for (core, label) in [
        (Core::Mihomo, "mihomo (рекомендуется)"),
        (Core::MeowZ, "MeowZ (экспериментально)"),
    ] {
        let checked = info.preferred == Ok(core);
        let _ = choices.append(&CheckMenuItem::with_id(
            format!("core:{}", core.name()),
            label,
            info.managed.is_ok() && (!checked || info.managed != Ok(core)),
            checked,
            None,
        ));
    }
    if !info.installed {
        let label = if cfg!(windows) {
            "Установить MeowZ 1.4.1 и Wintun"
        } else {
            "Установить MeowZ 1.4.1"
        };
        let _ = choices.append(&MenuItem::with_id("core:install", label, true, None));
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
        let _ = choices.append(&MenuItem::with_id("core_note", note, false, None));
    }
    let _ = menu.append(&choices);
}

pub(super) fn build_menu(
    paths: &Paths,
    st: &TrayState,
    toggle_failed: bool,
    _lite: bool,
    notice: &str,
) -> Menu {
    let menu = Menu::new();

    let status = status_label(st);
    let _ = menu.append(&MenuItem::with_id("hdr", status, false, None));
    if !notice.is_empty() {
        let _ = menu.append(&MenuItem::with_id("notice", notice, false, None));
    }
    if let Some(error) = &st.core_error {
        let _ = menu.append(&MenuItem::with_id("core_error", error, false, None));
    }
    let ready = st.process_error.is_none() && st.running && st.api_ok;
    if st.process_error.is_none() {
        if !st.running {
            let _ = menu.append(&connection_item(Action::Connect));
        } else {
            if ready {
                let action = if st.mode == "direct" {
                    Action::Resume
                } else {
                    Action::Pause
                };
                let _ = menu.append(&connection_item(action));
            }
            let _ = menu.append(&connection_item(Action::Disconnect));
        }
    }

    if ready {
        let _ = menu.append(&PredefinedMenuItem::separator());
    }
    if ready && !st.group.is_empty() && !st.nodes.is_empty() {
        let srv_menu = Submenu::new("Сменить сервер", true);
        let _ = srv_menu.append(&MenuItem::with_id("group", &st.group, false, None));
        let _ = srv_menu.append(&MenuItem::with_id("ping", "Проверить задержку", true, None));
        let _ = srv_menu.append(&PredefinedMenuItem::separator());
        for node in &st.nodes {
            let timed;
            let label = match st.delays.get(node) {
                Some(d) if *d > 0 => {
                    timed = format!("{node} · {d} мс");
                    &timed
                }
                _ => node,
            };
            let id = format!("node:{node}");
            let checked = *node == st.current;
            let _ = srv_menu.append(&CheckMenuItem::with_id(id, label, true, checked, None));
        }
        let _ = menu.append(&srv_menu);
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
        let mode_menu = Submenu::new(title, true);
        for (id, title) in modes {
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
    let _ = menu.append(&MenuItem::with_id("ui", "Открыть zashboard", ready, None));
    let _ = menu.append(&MenuItem::with_id(
        "update_sub",
        "Обновить подписку",
        st.process_error.is_none(),
        None,
    ));

    if update_available(st) && !cfg!(target_os = "macos") {
        let _ = menu.append(&MenuItem::with_id(
            "upgrade_client",
            format!("Обновить до v{}", st.available_update),
            true,
            None,
        ));
    }
    let settings = build_settings(paths, st, toggle_failed, cfg!(target_os = "macos"));
    #[cfg(any(windows, target_os = "macos"))]
    {
        let theme = Submenu::new("Оформление", true);
        for (value, label, checked) in [
            ("native", "Native", !super::appearance::tweed()),
            ("tweed", "Tweed", super::appearance::tweed()),
        ] {
            let _ = theme.append(&CheckMenuItem::with_id(
                format!("appearance:{value}"),
                label,
                !checked,
                checked,
                None,
            ));
        }
        let _ = settings.append(&theme);
        let interface = Submenu::new("Интерфейс трея", true);
        for (id, label, checked) in [
            ("tray:graphical", "Graphical", !_lite),
            ("tray:lite", "Lite", _lite),
        ] {
            let _ = interface.append(&CheckMenuItem::with_id(id, label, !checked, checked, None));
        }
        let _ = settings.append(&interface);
    }
    let _ = menu.append(&settings);
    #[cfg(target_os = "macos")]
    super::panel::set_settings((!_lite && !super::appearance::tweed()).then_some(&settings));
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&MenuItem::with_id("quit", "Закрыть трей", true, None));
    menu
}

fn update_available(st: &TrayState) -> bool {
    !st.available_update.is_empty() && is_version_greater(&st.available_update, VERSION)
}

pub(super) fn build_settings(
    paths: &Paths,
    st: &TrayState,
    toggle_failed: bool,
    include_upgrade: bool,
) -> Submenu {
    let settings = Submenu::new("Настройки", true);
    append_cores(&settings, st);
    let _ = settings.append(&MenuItem::with_id(
        "version",
        format!("Текущая версия: mihomo-lite v{VERSION}"),
        false,
        None,
    ));
    if update_available(st) {
        if include_upgrade {
            let _ = settings.append(&MenuItem::with_id(
                "upgrade_client",
                format!("Обновить до v{}", st.available_update),
                true,
                None,
            ));
        }
    } else {
        let _ = settings.append(&MenuItem::with_id(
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
        "Автопроверка — ошибка сохранения"
    } else {
        "Проверять автоматически"
    };
    let _ = settings.append(&CheckMenuItem::with_id(
        "toggle_autocheck",
        label,
        setting.is_ok(),
        setting.unwrap_or(false),
        None,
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
