use super::TrayState;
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
    let choices = Submenu::new(format!("Ядро · {name}"), true);
    for (core, label) in [
        (Core::Mihomo, "mihomo"),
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

pub(super) fn build_menu(paths: &Paths, st: &TrayState, toggle_failed: bool) -> Menu {
    let menu = Menu::new();

    let status = status_label(st);
    let _ = menu.append(&MenuItem::with_id("hdr", status, false, None));
    if let Some(error) = &st.core_error {
        let _ = menu.append(&MenuItem::with_id("core_error", error, false, None));
    }
    let ready = st.process_error.is_none() && st.running && st.api_ok;
    let _ = menu.append(&PredefinedMenuItem::separator());
    if !st.running && st.process_error.is_none() {
        let _ = menu.append(&MenuItem::with_id("vpn_on", "Подключиться", true, None));
    } else if ready && st.mode == "direct" {
        let _ = menu.append(&MenuItem::with_id(
            "mode:rule",
            "Вернуться к правилам",
            true,
            None,
        ));
    } else if ready {
        let _ = menu.append(&MenuItem::with_id(
            "mode:direct",
            "Приостановить VPN",
            true,
            None,
        ));
    }

    if ready && !st.group.is_empty() && !st.nodes.is_empty() {
        let srv_menu = Submenu::new("Сменить сервер", true);
        let _ = srv_menu.append(&MenuItem::with_id("group", &st.group, false, None));
        let _ = srv_menu.append(&MenuItem::with_id("ping", "Проверить задержку", true, None));
        let _ = srv_menu.append(&PredefinedMenuItem::separator());
        for node in &st.nodes {
            let label = match st.delays.get(node) {
                Some(d) if *d > 0 => format!("{node} · {d} мс"),
                _ => node.clone(),
            };
            let id = format!("node:{node}");
            let checked = *node == st.current;
            let _ = srv_menu.append(&CheckMenuItem::with_id(id, label, true, checked, None));
        }
        let _ = menu.append(&srv_menu);
    }

    if ready {
        let mode_menu = Submenu::new("Режим маршрутизации", true);
        for (id, title) in [
            ("rule", "По правилам"),
            ("global", "Всё через VPN"),
            ("direct", "Напрямую"),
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

    if ready || st.process_error.is_none() && !st.running {
        let _ = menu.append(&PredefinedMenuItem::separator());
    }
    let _ = menu.append(&MenuItem::with_id("ui", "Открыть Web UI", ready, None));
    let _ = menu.append(&MenuItem::with_id(
        "update_sub",
        "Обновить подписку",
        st.process_error.is_none(),
        None,
    ));

    let settings = Submenu::new("Настройки", true);
    append_cores(&settings, st);
    let _ = settings.append(&MenuItem::with_id(
        "version",
        format!("mihomo-lite · v{VERSION}"),
        false,
        None,
    ));
    if !st.available_update.is_empty() && is_version_greater(&st.available_update, VERSION) {
        let _ = menu.append(&MenuItem::with_id(
            "upgrade_client",
            format!("Обновить до v{}", st.available_update),
            true,
            None,
        ));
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
        "Автопроверка обновлений — не удалось сохранить"
    } else {
        "Автопроверка обновлений"
    };
    let _ = settings.append(&CheckMenuItem::with_id(
        "toggle_autocheck",
        label,
        setting.is_ok(),
        setting.unwrap_or(false),
        None,
    ));

    let _ = menu.append(&settings);
    let _ = menu.append(&PredefinedMenuItem::separator());
    if st.running && st.process_error.is_none() {
        let _ = menu.append(&MenuItem::with_id("vpn_off", "Отключить VPN", true, None));
    }
    let _ = menu.append(&MenuItem::with_id("quit", "Закрыть трей", true, None));
    menu
}

fn status_label(st: &TrayState) -> String {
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
