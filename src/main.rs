mod api;
mod completions;
mod config;
mod core;
mod paths;
mod presets;
mod rules;
mod system;
mod tray;
#[cfg(windows)]
mod windows;

use std::env;
use std::io::{self, Write};
use std::process;

use crate::api::{api_get, cmd_ping, cmd_trace, cmd_use};
use crate::completions::cmd_completions;
use crate::config::update_and_reload;
use crate::paths::{Paths, VERSION};
use crate::presets::{get_preset, set_mode, save_preset, Preset};
use crate::rules::cmd_rule;
use crate::system::{
    cmd_autostart, cmd_autoupdate, cmd_doctor, cmd_off, cmd_on, cmd_restart, cmd_status, cmd_tray,
    cmd_uninstall, cmd_update_check, cmd_upgrade, open_web_ui, show_help,
};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    #[cfg(all(debug_assertions, any(target_os = "macos", windows)))]
    if let Ok(example) = env::var("MIHOMO_TOAST_PREVIEW") {
        tray::preview(&example);
        return;
    }
    let paths = Paths::detect();
    if args.is_empty() && env::var_os("BREEZE_PANEL_CHILD").is_some() {
        process::exit(system::panel::serve(&paths));
    }
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("status");

    #[cfg(windows)]
    {
        if args.is_empty() && env::var("MIHOMO_APPLY_PENDING").as_deref() == Ok("1") {
            if let Ok(_lock) = config::acquire_update_lock(&paths, std::time::Duration::from_secs(15)) {
                system::apply_pending_locked(&paths);
            }
            return;
        }
        let force = args.is_empty() && env::var("MIHOMO_SYNC_LAUNCHER").as_deref() == Ok("1");
        // Clients predating the launcher cannot run a post-upgrade hook.
        if force || matches!(cmd, "status" | "on") {
            if let Err(e) = windows::sync_launcher(&paths, force) {
                eprintln!("Не удалось настроить лаунчер: {e}");
                if force {
                    process::exit(1);
                }
            }
            if force {
                return;
            }
        }
    }

    let code = match cmd {
        "on" => {
            let no_update = args
                .iter()
                .skip(1)
                .any(|a| a == "--no-update" || a == "-n");
            cmd_on(&paths, no_update)
        }
        "core" => core::cmd_core(&paths, &args[1..]),
        "off" => cmd_off(&paths),
        "restart" => cmd_restart(&paths),
        "status" => cmd_status(&paths, args.iter().skip(1).any(|a| a == "--ping")),
        "add" => {
            let Some(url) = args.get(1) else {
                eprintln!("Использование: vpn add <HTTPS-ссылка-подписки>");
                process::exit(1);
            };
            let selected_preset = if !paths.preset_txt().exists()
                && !paths.subscription_url().exists()
            {
                println!();
                println!("Выберите набор правил маршрутизации:");
                println!("  1) smart-ru      — готовый пресет (.ru напрямую, YouTube/Discord/TG/AI/Игры/Торренты) [по умолчанию]");
                println!("  2) smart-ru-lite — облегчённый пресет (без игровых списков, меньше RAM, с торрентами)");
                println!("  3) custom        — минимальная база для своих правил (только локальная сеть и пуши напрямую)");
                println!("  4) provider      — правила из самой подписки как есть");
                print!("Выбор [1/2/3/4]: ");
                let _ = io::stdout().flush();
                let mut choice = String::new();
                let _ = io::stdin().read_line(&mut choice);
                match choice.trim() {
                    "2" | "smart-ru-lite" | "lite" => Some("smart-ru-lite"),
                    "3" | "custom" => Some("custom"),
                    "4" | "provider" => Some("provider"),
                    _ => Some("smart-ru"),
                }
            } else {
                None
            };
            update_and_reload(&paths, Some(url), selected_preset)
        }
        "update" if env::var("MIHOMO_SCHEDULED").as_deref() == Ok("1")
            || env::var("XPC_SERVICE_NAME").as_deref() == Ok("com.mihomo-lite.autoupdate") => {
            match config::accounts::run_scheduled(&paths) {
                Ok(()) => 0,
                Err(e) => { eprintln!("{e}"); 1 }
            }
        }
        "update" => {
            if !paths.subscription_url().exists() {
                eprintln!("Ошибка: подписка не настроена. Сначала выполните: vpn add <URL>");
                process::exit(1);
            }
            update_and_reload(&paths, None, None)
        }
        "preset" => match args.get(1).map(|s| s.as_str()) {
            None => {
                println!("Текущий пресет: {}", get_preset(&paths));
                println!("Доступно: smart-ru, smart-ru-lite, custom, provider");
                println!("Переключить: vpn preset <имя>");
                0
            }
            Some(p) if Preset::parse(p).is_some() => {
                let rc = if paths.subscription_url().exists() {
                    update_and_reload(&paths, None, Some(p))
                } else {
                    match save_preset(&paths, p) {
                        Ok(_) => 0,
                        Err(e) => {
                            eprintln!("Ошибка сохранения пресета: {e}");
                            1
                        }
                    }
                };
                if rc == 0 {
                    println!("Пресет переключён на: {p}");
                }
                rc
            }
            Some(other) => {
                eprintln!("Неизвестный пресет: {other} (доступно: smart-ru, smart-ru-lite, custom, provider)");
                1
            }
        },
        "mode" => match args.get(1).map(|s| s.as_str()) {
            None => {
                let cur = api_get(&paths, "/configs", 2)
                    .ok()
                    .and_then(|v| v.get("mode").and_then(|m| m.as_str()).map(|s| s.to_string()))
                    .unwrap_or_else(|| "unknown".to_string());
                println!("Текущий режим: {cur} (доступно: rule, global, direct)");
                0
            }
            Some(m @ ("rule" | "global" | "direct")) => {
                match set_mode(&paths, m) {
                    Ok(true) => println!("Режим переключён на: {m}"),
                    Ok(false) => println!("Режим сохранён: {m} (применится при запуске)"),
                    Err(e) => {
                        eprintln!("{e}");
                        process::exit(1);
                    }
                }
                0
            }
            Some(other) => {
                eprintln!("Неизвестный режим: {other} (доступно: rule, global, direct)");
                1
            }
        },
        "ping" => cmd_ping(&paths, args.get(1).map(|s| s.as_str()).unwrap_or("")),
        "use" => cmd_use(
            &paths,
            args.get(1).map(|s| s.as_str()).unwrap_or(""),
            args.get(2).map(|s| s.as_str()).unwrap_or(""),
        ),
        "trace" | "logs" => {
            let limit = args
                .get(1)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(20);
            cmd_trace(&paths, limit)
        }
        "doctor" => cmd_doctor(&paths),
        "ui" => open_web_ui(&paths),
        "rule" | "rules" => cmd_rule(&paths, &args[1..]),
        "autostart" => cmd_autostart(&paths, args.get(1).map(|s| s.as_str()).unwrap_or("")),
        "autoupdate" => cmd_autoupdate(&paths, &args[1..]),
        "update-check" => cmd_update_check(&paths, args.get(1).map(|s| s.as_str()).unwrap_or("")),
        "tray" => cmd_tray(&paths, &args[1..]),
        "upgrade" => cmd_upgrade(&paths, &args[1..]),
        #[cfg(windows)]
        "service" => system::core_switch::windows_backend::cmd_service(&paths, &args[1..]),
        "uninstall" => cmd_uninstall(&paths),
        "completions" => cmd_completions(args.get(1).map(|s| s.as_str()).unwrap_or("")),
        "-v" | "--version" => {
            println!("Breeze v{VERSION}");
            0
        }
        // Older updaters verify this exact string before replacing vpn.
        "version" => {
            println!("mihomo-lite v{VERSION}");
            0
        }
        "help" | "-h" | "--help" => {
            show_help();
            0
        }
        other => {
            eprintln!("Неизвестная команда: {other}");
            show_help();
            1
        }
    };

    #[cfg(any(windows, target_os = "macos"))]
    {
        let arg = args.get(1).map(String::as_str);
        let changed = match cmd {
            "on" | "off" | "restart" | "use" | "update" | "add" | "upgrade" => true,
            "tray" => arg == Some("mode") && args.len() > 2,
            "mode" | "core" | "preset" | "rule" | "rules" | "autostart" | "autoupdate"
            | "update-check" => !matches!(arg, None | Some("status" | "list")),
            _ => false,
        };
        if changed {
            tray::signal(&paths);
        }
    }
    process::exit(code);
}
