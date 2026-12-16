use super::TrayState;
use crate::core::Core;
use crate::paths::{Paths, VERSION};
use crate::system::{is_update_check_enabled, is_version_greater};
use tray_icon::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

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

pub(super) fn build_menu(paths: &Paths, st: &TrayState, toggle_failed: bool) -> Menu {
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
