use super::{core_switch, update_check::show_update_hint};
use crate::api::{api_get, get_secret, last_delay, resolve_active_chain, resolve_group_name, API_BASE};
use crate::core::Core;
use crate::paths::{Paths, VERSION};
use crate::presets::{get_mode, get_preset};
#[cfg(windows)]
use crate::windows::hidden;
use std::process::{Command, Stdio};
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

pub fn cmd_doctor(paths: &Paths) -> i32 {
    let preset = get_preset(paths);
    let sec = get_secret(paths);

    println!("=== mihomo-lite doctor (v{VERSION}) ===");
    println!("Платформа: {} / {}", std::env::consts::OS, std::env::consts::ARCH);
    println!("Конфиг-директория: {}", paths.cfg_dir.display());
    let (core, active) = {
        let info = core_switch::CoreInfo::read(paths);
        println!("{}", info.summary());
        if let Err(e) = info.preferred.as_ref() {
            println!("[WARN] Ошибка чтения core.txt ({e})");
        }
        if info.preferred == Ok(Core::MeowZ) || info.installed {
            let state = if info.installed { "найден" } else { "не установлен" };
            println!("MeowZ: {state} ({})", Core::MeowZ.binary(paths).display());
            if info.preferred != info.managed {
                println!("[WARN] Выбор ядра не применён. Проверьте результат vpn core.");
            }
        }
        let process = core_switch::observed(paths).and_then(|process| info.running(process));
        match (info.managed, process) {
            (Ok(core), Ok(active)) => (core, active),
            (Err(e), _) | (_, Err(e)) => {
                println!("[FAIL] {e}");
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
        println!("[FAIL] Ядро {name} не найдено: {}", binary.display());
    } else if config.exists() {
        let valid = Command::new(&binary)
            .args(["-t", "-f"])
            .arg(&config)
            .arg("-d")
            .arg(&home)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if valid {
            println!(
                "[OK] Конфиг валиден ({} | пресет: {preset})",
                config.display()
            );
        } else {
            println!("[FAIL] Ошибка в конфиге: {}", config.display());
        }
    } else {
        println!(
            "[FAIL] Конфиг не найден: {} (выполните: vpn add <URL>)",
            config.display()
        );
    }

    if active.is_some() {
        match api_get(paths, "/version", 2) {
            Ok(v) => {
                let ver = v.get("version").and_then(|x| x.as_str()).unwrap_or("ok");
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
                    let mode = cfg.get("mode").and_then(|m| m.as_str()).unwrap_or("?");
                    println!(
                        "[{}] TUN: {} | Sniffer: {} | Режим: {mode}",
                        if tun_on { "OK" } else { "FAIL" },
                        if tun_on { "включён" } else { "выключен" },
                        if sniff_on { "включён" } else { "выключен" }
                    );
                }
            }
            Err(_) => {
                println!("[FAIL] API {API_BASE} недоступен (или неверный api.secret)");
            }
        }
    }

    println!("HTTPS через текущую сеть (без перехода по перенаправлениям):");
    std::thread::scope(|scope| {
        let probes: Vec<_> = [
            "ya.ru", "www.gstatic.com/generate_204", "www.youtube.com",
            "gemini.google.com", "telegram.org",
        ].into_iter().map(|host| (host, scope.spawn(move || {
            let agent = ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(4)).build();
            match agent.head(&format!("https://{host}")).call() {
                Ok(response) => format!("[OK] {host}: HTTP {}", response.status()),
                Err(ureq::Error::Status(code, _)) => format!("[WARN] {host}: HTTP {code}"),
                Err(ureq::Error::Transport(t)) => format!("[WARN] {host}: {}", crate::config::transport_reason(&t)),
            }
        }))).collect();
        for (host, probe) in probes {
            println!("{}", probe.join().unwrap_or_else(|_| format!("[WARN] {host}: ошибка проверки")));
        }
    });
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
