mod probe;
use super::{core_switch, update_check::show_update_hint};
use crate::api::{api_get, get_secret, last_delay, resolve_active_chain, resolve_group_name, API_BASE};
use crate::core::Core;
use crate::paths::{Paths, VERSION};
use crate::presets::{get_mode, get_preset};
#[cfg(windows)]
use crate::windows::hidden;
#[cfg(unix)]
use std::process::Command;
use std::time::Duration;

#[cfg(unix)]
fn process_memory(core: Core) -> Option<(i32, f64)> {
    let out = Command::new("ps").args(["-A", "-o", "pid=,rss=,comm="]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let pid = parts.next()?.parse().ok()?;
        let rss_kib: f64 = parts.next()?.parse().ok()?;
        let comm = parts.next()?;
        (comm.rsplit('/').next() == Some(core.name())).then_some((pid, rss_kib / 1024.0))
    })
}

#[cfg(any(target_os = "macos", test))]
fn parse_top_memory(output: &str, pid: i32) -> Option<String> {
    output.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        if fields.next()?.parse::<i32>().ok()? != pid {
            return None;
        }
        let value = fields.next()?.trim_end_matches(['+', '-']);
        let unit = match value.chars().last()? {
            'K' => "КиБ",
            'M' => "МиБ",
            'G' => "ГиБ",
            'B' => "Б",
            _ => return None,
        };
        let number = &value[..value.len() - 1];
        number.parse::<f64>().ok()?;
        Some(format!("{number} {unit}"))
    })
}

#[cfg(target_os = "macos")]
fn mac_memory(pid: i32) -> Option<String> {
    // macOS top can read MEM for the root-owned service without elevation.
    let out = Command::new("/usr/bin/top")
        .args(["-l", "1", "-pid", &pid.to_string(), "-stats", "pid,mem"])
        .output().ok()?;
    parse_top_memory(&String::from_utf8_lossy(&out.stdout), pid)
}

fn memory_label(_core: Core) -> String {
    #[cfg(unix)]
    if let Some((_pid, rss)) = process_memory(_core) {
        #[cfg(target_os = "macos")]
        if let Some(footprint) = mac_memory(_pid) {
            return format!(" | Память macOS: {footprint} | RSS: {rss:.1} МиБ");
        }
        return format!(" | RSS: {rss:.1} МиБ");
    }
    #[cfg(windows)]
    if let Some(mb) = windows_ram_mb(_core) {
        return format!(" | Рабочий набор: {mb:.1} МиБ");
    }
    String::new()
}

// Keep the existing reload threshold based on RSS, independent of status formatting.
pub fn mihomo_ram_mb() -> Option<f64> {
    #[cfg(unix)]
    {
        process_memory(Core::Mihomo).map(|(_, rss)| rss)
    }

    #[cfg(windows)]
    windows_ram_mb(Core::Mihomo)
}

#[cfg(windows)]
fn windows_ram_mb(core: Core) -> Option<f64> {
    let command = format!(
        "(Get-Process -Name {} -ErrorAction Stop | Select-Object -First 1).WorkingSet64",
        core.name()
    );
    let output = hidden("powershell.exe").args(["-NoProfile", "-Command", &command]).output().ok()?;
    let bytes = String::from_utf8_lossy(&output.stdout).trim().parse::<u64>().ok()?;
    Some(bytes as f64 / 1048576.0)
}

#[cfg(unix)]
fn tray_ram_mb() -> Option<f64> {
    let output = Command::new("ps")
        .args(["-Aww", "-o", "rss=,args="])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let name = exe.file_name()?.to_str()?;
    Some(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let (rss, args) = line.trim_start().split_once(char::is_whitespace)?;
                let program = args.trim().strip_suffix(" tray run")?;
                let program = program.rsplit('/').next()?;
                if program != "vpn" && program != name {
                    return None;
                }
                rss.parse::<u64>().ok().map(|kib| kib as f64 / 1024.0)
            })
            .sum(),
    )
}

#[cfg(windows)]
fn tray_ram_mb() -> Option<f64> {
    let command = r#"
        $ErrorActionPreference = 'Stop'
        $trays = Get-CimInstance Win32_Process -Filter "Name='vpn.exe'" |
            Where-Object { $_.CommandLine -match '\s+"?tray"?\s+"?run"?\s*$' }
        [uint64](($trays | Measure-Object -Property WorkingSetSize -Sum).Sum)
    "#;
    let output = hidden("powershell.exe")
        .args(["-NoProfile", "-Command", command])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let bytes = String::from_utf8_lossy(&output.stdout).trim().parse::<u64>().ok()?;
    Some(bytes as f64 / 1048576.0)
}

fn show_status_memory(core: Option<Core>) {
    #[cfg(unix)]
    let core_memory = core.and_then(process_memory);
    #[cfg(unix)]
    let (metric, core_mb) = (
        "RSS",
        match core {
            Some(_) => core_memory.map(|(_, rss)| rss),
            None => Some(0.0),
        },
    );
    #[cfg(windows)]
    let (metric, core_mb) = ("рабочий набор", core.map_or(Some(0.0), windows_ram_mb));

    let tray_mb = tray_ram_mb();
    let total_mb = core_mb.zip(tray_mb).map(|(core, tray)| core + tray);
    let format = |value: Option<f64>| match value {
        Some(mb) => format!("{mb:.1} МиБ"),
        None => "н/д".to_owned(),
    };
    println!(
        "Память ({metric}): ядро {} + трей {} = {}",
        format(core_mb),
        format(tray_mb),
        format(total_mb),
    );
    #[cfg(target_os = "macos")]
    if let Some(footprint) = core_memory.and_then(|(pid, _)| mac_memory(pid)) {
        println!("Память ядра по macOS: {footprint}");
    }
}

pub fn cmd_status(paths: &Paths, measure: bool) -> i32 {
    let preset = get_preset(paths);
    let saved_mode = get_mode(paths);

    let active = {
        let info = core_switch::CoreInfo::read(paths);
        println!("{}", info.summary());
        match core_switch::observed(paths).and_then(|process| info.running(process)) {
            Ok(core) => core,
            Err(e) => {
                eprintln!("Не удалось подтвердить состояние VPN. {e}");
                return 1;
            }
        }
    };
    let Some(core) = active else {
        println!("Статус: ВЫКЛЮЧЕН");
        show_status_memory(None);
        println!("Пресет: {preset} | Режим: {saved_mode}");
        show_update_hint(paths);
        return 0;
    };

    println!("Статус: ВКЛЮЧЁН ({})", core.name());
    show_status_memory(Some(core));

    let mode = match api_get(paths, "/configs", 2) {
        Ok(cfg) => {
            let mode = cfg.get("mode").and_then(|v| v.as_str()).unwrap_or(&saved_mode);
            println!("Пресет: {preset} | Режим: {mode}");
            mode.to_owned()
        }
        Err(_) => {
            println!("Пресет: {preset} | API недоступен ({API_BASE})");
            show_update_hint(paths);
            return 0;
        }
    };

    if let Ok(root) = api_get(paths, "/proxies", 2) {
        if let Some(proxies) = root.get("proxies").and_then(|v| v.as_object()) {
            let group = match mode.as_str() {
                "direct" => "DIRECT".to_owned(),
                "global" => "GLOBAL".to_owned(),
                _ => resolve_group_name(proxies, ""),
            };
            let chain = resolve_active_chain(proxies, &group);
            let leaf = chain.last().unwrap_or(&group);
            if chain.is_empty() {
                println!("Маршрут: {group}");
            } else {
                println!("Сервер ({group}): {}", chain.join(" -> "));
            }
            if matches!(leaf.as_str(), "DIRECT" | "REJECT" | "REJECT-DROP") {
                println!("Пинг сервера неприменим для {leaf}");
            } else if measure {
                match crate::api::measure_delay(paths, leaf) {
                    Ok(d) => println!("Пинг сейчас: {d} мс"),
                    Err(e) => {
                        eprintln!("Не удалось измерить пинг: {e}");
                        return 1;
                    }
                }
            } else if let Some(d) = last_delay(proxies, leaf) {
                println!("Последний замер: {d} мс");
            } else {
                println!("Нет замера задержки. Проверить: vpn status --ping");
            }
        }
    }

    show_update_hint(paths);
    0
}

fn selected_node(
    root: &serde_json::Value,
    mode: &str,
    lookup: impl FnOnce(&str) -> Option<serde_json::Value>,
) -> Option<String> {
    let proxies = root["proxies"].as_object()?;
    let group = match mode {
        "global" => "GLOBAL".to_string(),
        "rule" => resolve_group_name(proxies, ""),
        _ => return None,
    };
    let node = resolve_active_chain(proxies, &group).pop()?;
    let member;
    let entry = match proxies.get(&node) {
        Some(entry) => entry,
        None => {
            member = lookup(&node)?;
            &member
        }
    };
    if entry.get("all").is_some() || entry.get("now").is_some()
        || matches!(entry["type"].as_str()?.to_ascii_lowercase().as_str(),
            "direct" | "reject" | "rejectdrop" | "pass" | "compatible")
    {
        return None;
    }
    Some(node)
}

#[test]
fn doctor_checks_only_selected_leaf_proxies() {
    let root = serde_json::json!({"proxies": {
        "PROXY":{"now":"nested"}, "nested":{"now":"node"}, "node":{"type":"Vless"},
        "GLOBAL":{"now":"alias"}, "alias":{"type":"Direct"}
    }});
    assert_eq!(selected_node(&root, "rule", |_| None).as_deref(), Some("node"));
    assert_eq!(selected_node(&root, "direct", |_| None), None);
    assert_eq!(selected_node(&root, "global", |_| None), None);
}

#[test]
fn doctor_resolves_provider_member() {
    let root = serde_json::json!({"proxies":{"PROXY":{"now":"LT"}}});
    let node = selected_node(&root, "rule", |name| {
        assert_eq!(name, "LT");
        Some(serde_json::json!({"type":"Vless"}))
    });
    assert_eq!(node.as_deref(), Some("LT"));
}

pub fn cmd_doctor(paths: &Paths) -> i32 {
    let preset = get_preset(paths);
    let preset = match preset.as_str() {
        "smart-ru" | "smart-ru-lite" | "provider" | "custom" => preset.as_str(),
        _ => "неизвестен",
    };
    let sec = get_secret(paths);

    println!("=== mihomo-lite doctor (v{VERSION}) ===");
    println!("Платформа: {} / {}", std::env::consts::OS, std::env::consts::ARCH);
    if !paths.subscription_url().metadata().is_ok_and(|m| m.len() > 0) {
        println!("[WARN] Адрес подписки отсутствует или недоступен. Обновление невозможно.");
    }
    let (core, active) = {
        let info = core_switch::CoreInfo::read(paths);
        println!("{}", info.summary());
        if info.preferred.is_err() {
            println!("[WARN] Ошибка чтения core.txt");
        }
        if info.preferred == Ok(Core::MeowZ) || info.installed {
            let state = if info.installed { "найден" } else { "не установлен" };
            println!("MeowZ: {state}");
            if info.preferred != info.managed {
                println!("[WARN] Выбор ядра не применён. Проверьте результат vpn core.");
            }
        }
        let process = core_switch::observed(paths).and_then(|process| info.running(process));
        match (info.managed, process) {
            (Ok(core), Ok(active)) => (core, active),
            (Err(_), _) | (_, Err(_)) => {
                println!("[FAIL] Не удалось определить активное ядро. Проверьте vpn core.");
                return 1;
            }
        }
    };
    let name = core.name();
    if let Some(running) = active {
        let ram = memory_label(running);
        println!("[OK] Процесс: {} запущен{ram}", running.name());
    } else {
        println!("[FAIL] Процесс {name} не запущен (выполните: vpn on)");
    }

    let home = match core {
        Core::Mihomo => paths.cfg_dir.clone(),
        Core::MeowZ => paths.cfg_dir.join("meowz"),
    };
    let config = home.join("config.yaml");
    let binary = core.binary(paths);
    if !binary.exists() {
        println!("[FAIL] Ядро {name} не найдено");
    } else if config.exists() {
        match core_switch::validate(&binary, &home, Duration::from_secs(10)) {
            Ok(()) => println!("[OK] Конфиг принят (пресет: {preset})"),
            Err(reason) if reason.starts_with("Ядро отклонило") || reason.starts_with("При проверке ядро") =>
                println!("[FAIL] {reason}"),
            Err(_) => println!("[FAIL] Не удалось проверить конфиг за 10 секунд"),
        }
    } else {
        println!("[FAIL] Конфиг не найден (выполните vpn add <URL>)");
    }

    if active.is_some() {
        match api_get(paths, "/version", 2) {
            Ok(v) => {
                let ver = v.get("version").and_then(|x| x.as_str())
                    .filter(|s| s.len() <= 24 && s.trim_start_matches('v').split('.')
                        .all(|n| n.parse::<u16>().is_ok())).unwrap_or("версия неизвестна");
                let auth_state = if sec.is_empty() {
                    "без токена — выполните vpn update"
                } else {
                    "защищён токеном"
                };
                println!("[OK] API {API_BASE} отвечает ({name} {ver}, {auth_state})");
                if let Ok(cfg) = api_get(paths, "/configs", 3) {
                    let tun_on = cfg
                        .get("tun")
                        .and_then(|t| t.get("enable"))
                        .and_then(|e| e.as_bool())
                        .unwrap_or(false);
                    let sniff_on = cfg
                        .get("sniffing")
                        .and_then(|s| s.as_bool())
                        .unwrap_or(false);
                    let mode = cfg["mode"].as_str().filter(|m| matches!(*m, "rule" | "global" | "direct")).unwrap_or("?");
                    if !matches!(mode, "direct" | "?") {
                        let root = api_get(paths, "/proxies", 2).ok();
                        let node = root.as_ref().and_then(|r| selected_node(r, mode, |name| {
                            let path = format!("/proxies/{}", crate::api::percent_encode(name));
                            api_get(paths, &path, 2).ok()
                        }));
                        match node.map(|n| crate::api::measure_delay(paths, &n)) {
                            Some(Ok(ms)) => println!("[OK] Узел основной группы → gstatic: {ms} мс"),
                            Some(Err(_)) => println!("[WARN] Не удалось проверить gstatic через выбранный узел"),
                            None => println!("[WARN] В основной группе не найден выбранный прокси"),
                        }
                    }
                    println!(
                        "[{}] TUN по данным API: {} | Sniffer: {} | Режим: {mode}",
                        if tun_on { "OK" } else { "FAIL" },
                        if tun_on { "включён" } else { "выключен" },
                        if sniff_on { "включён" } else { "выключен" }
                    );
                } else {
                    println!("[WARN] API не вернул настройки TUN");
                }
            }
            Err(_) => {
                println!("[FAIL] API {API_BASE} недоступен (или неверный api.secret)");
            }
        }
    }

    if probe::source_available(std::net::SocketAddrV4::new(std::net::Ipv4Addr::new(1, 1, 1, 1), 443)) {
        println!("[OK] Система выбрала исходящий IPv4-адрес (возможен TUN)");
    } else {
        println!("[WARN] Нет исходящего IPv4-адреса для 1.1.1.1. Проверьте интерфейс и маршрут.");
    }
    println!("HTTPS через текущую сеть (без перехода по перенаправлениям):");
    // A system resolver can block past the HTTP timeout.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let probes: Vec<_> = [
        "ya.ru", "www.gstatic.com/generate_204", "www.youtube.com",
        "gemini.google.com", "telegram.org",
    ].into_iter().map(|host| {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || { let _ = tx.send(probe::check(host)); });
        (host, rx)
    }).collect();
    for (host, rx) in probes {
        match rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
            Ok(line) => println!("{line}"),
            Err(_) => println!("[WARN] {host}: проверка не завершилась за 5 секунд"),
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::parse_top_memory;

    #[test]
    fn memory_matches_only_the_requested_pid() {
        let out = "Processes: 500 total\nPID MEM\n111 1G\n12 43M+\n";
        assert_eq!(parse_top_memory(out, 12).as_deref(), Some("43 МиБ"));
        assert_eq!(parse_top_memory(out, 111).as_deref(), Some("1 ГиБ"));
        assert_eq!(parse_top_memory(out, 11), None);
        assert_eq!(parse_top_memory("12 N/A", 12), None);
    }
}
