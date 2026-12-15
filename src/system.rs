mod autoupdate;
#[cfg(target_os = "macos")]
pub(crate) mod core_switch;
mod tray_process;
mod update_check;
mod upgrade;

pub use autoupdate::cmd_autoupdate;
pub use tray_process::cmd_tray;
#[cfg(not(target_os = "linux"))]
use tray_process::stop_tray;
pub use update_check::cmd_update_check;
use update_check::show_update_hint;
#[cfg(any(target_os = "macos", windows))]
pub use update_check::{
    fetch_remote_version, is_update_check_enabled, is_version_greater, now_unix_secs,
    read_update_state, set_update_check_enabled, write_update_state, UpdateState,
};
pub use upgrade::cmd_upgrade;
#[cfg(any(target_os = "macos", windows))]
pub use upgrade::upgrade_client;

#[cfg(windows)]
use crate::windows::{hidden, install_launcher};
use std::env;
use std::fs;
use std::io::{self, Write};
#[cfg(unix)]
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::api::{api_get, get_secret, last_delay, resolve_active_chain, resolve_group_name, API_BASE};
use crate::config::update_cfg;
use crate::core::Core;
#[cfg(target_os = "macos")]
use crate::paths::write_utf8_file;
use crate::paths::{Paths, VERSION};
use crate::presets::{get_mode, get_preset};

pub fn show_help() {
    println!(
        r#"Использование: vpn <команда>

Основные команды:
  on [--no-update]            Обновить подписку и запустить VPN (mihomo TUN)
  off                         Остановить VPN
  restart                     Перезапустить VPN (сброс памяти)
  status [--ping]             Статус и память. --ping измеряет задержку активного узла
  core [mihomo|meowz]         Показать ядро или сохранить выбор без переключения (MeowZ только на macOS)
  add <URL>                   Добавить или заменить HTTPS-ссылку подписки
  update                      Обновить подписку и перезагрузить конфиг
  ui                          Открыть веб-панель (с автоподстановкой токена)

Управление в терминале:
  ping [группа]               Пинг серверов группы (от быстрого к медленному)
  use [номер|имя] [группа]    Переключить сервер прямо в консоли
  mode [rule|global|direct]   Показать или переключить режим (сохраняется)
  trace [N]                   Последние N соединений (домен -> правило -> маршрут)
  doctor                      Диагностика сервиса, API, TUN, sniffer и маршрутов

Пресеты и правила:
  preset [smart-ru|smart-ru-lite|custom|provider]  Выбрать пресет правил
  rule list                          Показать свои маршруты (с номерами)
  rule add <куда> <домен|IP>         Добавить маршрут (direct|vpn|block|ai|yt|tg|ds|games)
  rule add "<сырое правило>"         Добавить сырое правило Clash
  rule rm <номер|текст>              Удалить маршрут по номеру или подстроке
  rule edit                          Редактировать custom-rules.txt (с автоприменением)
  rule apply                         Применить изменения из custom-rules.txt

Система:
  autostart [on|off|status]            Автозапуск VPN при входе в систему
  autoupdate [on [часы]|часы|off|status]
                                      Обновлять подписку каждые 1–{max_hours} ч. (по умолчанию 2 ч.)
  update-check [on|off|status]         Автопроверка обновлений клиента в трее
  tray [on|off|status|autostart]       Иконка в системном трее / Menu Bar
  upgrade [client|core]                Обновить клиент mihomo-lite и ядро mihomo
  uninstall                            Удалить задачи, конфиги и автозапуск
  completions <zsh|bash|powershell>    Вывести скрипт автодополнения
  version                              Показать версию клиента
  help                                 Показать эту справку"#,
        max_hours = autoupdate::MAX_HOURS
    );
}

pub fn is_mihomo_running() -> bool {
    is_core_running(Core::Mihomo)
}

fn is_core_running(core: Core) -> bool {
    #[cfg(unix)]
    {
        Command::new("pgrep")
            .args(["-x", core.name()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    #[cfg(windows)]
    {
        let image = format!("{}.exe", core.name());
        hidden("tasklist")
            .args(["/FI", &format!("IMAGENAME eq {image}"), "/NH"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains(&image))
            .unwrap_or(false)
    }
}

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
    if let Some(mb) = mihomo_ram_mb() {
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
    {
        let out = hidden("tasklist")
            .args(["/FI", "IMAGENAME eq mihomo.exe", "/FO", "CSV", "/NH"])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if !line.to_lowercase().contains("mihomo.exe") {
                continue;
            }
            if let Some(mem_col) = line.rsplit(',').next() {
                let digits: String = mem_col.chars().filter(|c| c.is_ascii_digit()).collect();
                if let Ok(kb) = digits.parse::<f64>() {
                    return Some(kb / 1024.0);
                }
            }
        }
        None
    }
}

pub fn open_web_ui(paths: &Paths) -> i32 {
    let sec = get_secret(paths);
    let url = if sec.is_empty() {
        format!("{API_BASE}/ui/")
    } else {
        format!(
            "{API_BASE}/ui/#/setup?hostname=127.0.0.1&port=9090&secret={}&http=true",
            crate::api::percent_encode(&sec)
        )
    };

    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(&url).status();

    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open")
        .arg(&url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    #[cfg(target_os = "windows")]
    {
        let script = format!("$ErrorActionPreference = 'Stop'; Start-Process -FilePath '{url}'");
        let result = hidden("powershell.exe")
            .args(["-NoProfile", "-Command", &script])
            .status();
        if !result.is_ok_and(|s| s.success()) {
            eprintln!("Не удалось открыть веб-панель VPN");
            return 1;
        }
    }

    0
}

#[cfg(target_os = "macos")]
const MAC_SERVICE: &str = "/Library/PrivilegedHelperTools/mihomo-lite/service.plist";
#[cfg(target_os = "macos")]
const MAC_AUTOSTART: &str = "/Library/LaunchDaemons/io.mihomo-lite.core.plist";

#[cfg(target_os = "macos")]
fn brew_plist(bin: &std::path::Path) -> Option<crate::paths::PrivateDir> {
    let prefix = bin.parent()?.parent()?;
    let template = prefix.join("opt/mihomo/sh.brew.mihomo.plist");
    if !template.is_file() {
        return None;
    }
    let dir = crate::paths::PrivateDir::new(&env::temp_dir()).ok()?;
    let file = dir.0.join("sh.brew.mihomo.plist");
    fs::copy(template, &file).ok()?;
    // Homebrew ignores user env files for root services. Preserve any other
    // variables already supplied by the formula.
    let mut edit = Command::new("/usr/bin/plutil");
    edit.args(["-insert", "EnvironmentVariables", "-json", "{}"]).arg(&file);
    if !edit.output().ok()?.status.success() {
        Command::new("/usr/bin/plutil").args(["-extract", "EnvironmentVariables", "json", "-o", "-"])
            .arg(&file).output().ok().filter(|o| o.status.success())?;
    }
    for (key, value) in [("GOGC", "50"), ("GOMEMLIMIT", "64MiB")] {
        Command::new("/usr/bin/plutil")
            .args(["-insert", &format!("EnvironmentVariables.{key}"), "-string", value])
            .arg(&file).output().ok().filter(|o| o.status.success())?;
    }
    Some(dir)
}

#[cfg(target_os = "macos")]
fn mac_can_start_mihomo() -> bool {
    if is_core_running(Core::MeowZ) {
        eprintln!("MeowZ уже запущен. Остановите его перед запуском mihomo.");
        return false;
    }
    true
}

#[cfg(target_os = "macos")]
fn mac_mihomo_service(start: bool, paths: &Paths) -> bool {
    if start && !mac_can_start_mihomo() {
        return false;
    }
    let binary = Core::Mihomo.binary(paths);
    let mut cmd = Command::new("sudo");
    if binary == std::path::Path::new(crate::paths::MAC_CORE) {
        if start {
            // After a crash the job can still be registered with launchd.
            return cmd.args(["launchctl", "bootstrap", "system", MAC_SERVICE])
                .status().is_ok_and(|s| s.success())
                || Command::new("sudo").args(["launchctl", "kickstart", "system/io.mihomo-lite.core"])
                    .status().is_ok_and(|s| s.success());
        } else {
            cmd.args(["launchctl", "bootout", "system/io.mihomo-lite.core"]);
        }
    } else {
        cmd.args(["brew", "services", if start { "start" } else { "stop" }, "mihomo"]);
        if start {
            if let Some(dir) = brew_plist(&binary) {
                cmd.arg(format!("--file={}", dir.0.join("sh.brew.mihomo.plist").display()));
                return cmd.status().is_ok_and(|s| s.success());
            }
        }
    }
    cmd.status().is_ok_and(|s| s.success())
}

#[cfg(target_os = "macos")]
fn mac_lifecycle(paths: &Paths, action: impl FnOnce() -> Result<(), String>, success: &str) -> Option<i32> {
    let result = match core_switch::managed(paths) {
        Ok(Core::Mihomo) => return None,
        Ok(Core::MeowZ) => action(),
        Err(e) => Err(e),
    };
    Some(match result {
        Ok(()) => {
            println!("{success}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    })
}

pub fn cmd_on(paths: &Paths, no_update: bool) -> i32 {
    #[cfg(target_os = "macos")]
    if let Some(code) = mac_lifecycle(paths, || core_switch::start_meowz(paths, false), "VPN включён (MeowZ)") {
        return code;
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if is_mihomo_running() {
        println!("VPN уже включён");
        return 0;
    }

    #[cfg(target_os = "macos")]
    if !mac_can_start_mihomo() {
        return 1;
    }

    if !no_update && paths.subscription_url().exists() {
        if let Err(e) = update_cfg(paths, None, None, Some(5)) {
            if paths.config_yaml().exists() {
                eprintln!("Предупреждение: не удалось обновить подписку ({e}). Запускаю текущий конфиг.");
            } else {
                eprintln!("{e}");
                return 1;
            }
        }
    }

    if !paths.config_yaml().exists() {
        eprintln!(
            "Конфиг не найден ({}). Сначала добавьте подписку: vpn add <URL>",
            paths.config_yaml().display()
        );
        return 1;
    }

    #[cfg(target_os = "macos")]
    {
        if is_mihomo_running() {
            println!("VPN уже включён");
            return 0;
        }
        if mac_mihomo_service(true, paths) {
            println!("VPN включён (mihomo TUN)");
            0
        } else {
            eprintln!("Не удалось запустить службу mihomo");
            1
        }
    }

    #[cfg(target_os = "linux")]
    {
        let status = Command::new("sudo")
            .args(["systemctl", "start", "mihomo"])
            .status();
        match status {
            Ok(s) if s.success() => {
                println!("VPN включён (systemd mihomo)");
                0
            }
            _ => {
                eprintln!("Не удалось запустить systemd-сервис mihomo");
                1
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if is_mihomo_running() {
            println!("VPN уже включён");
            return 0;
        }
        let bin = paths.mihomo_bin.to_string_lossy().replace('\'', "''");
        let dir = paths.cfg_dir.to_string_lossy().replace('\'', "''");
        let launcher = match install_launcher(paths) {
            Ok(path) => path.to_string_lossy().replace('\'', "''"),
            Err(e) => {
                eprintln!("Не удалось установить vpn-launcher.exe: {e}");
                return 1;
            }
        };
        let ps_cmd = format!(
            "$ErrorActionPreference = 'Stop'; Start-Process -FilePath '{launcher}' -WorkingDirectory '{dir}' -ArgumentList 'core \"{bin}\"' -Verb RunAs -WindowStyle Hidden"
        );
        let status = hidden("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_cmd])
            .status();
        match status {
            Ok(s) if s.success() && (0..15).any(|_| {
                std::thread::sleep(Duration::from_millis(100));
                is_mihomo_running()
            }) => {
                println!("VPN включён (mihomo TUN)");
                0
            }
            _ => {
                eprintln!("Не удалось запустить mihomo.exe");
                1
            }
        }
    }
}

pub fn cmd_off(_paths: &Paths) -> i32 {
    #[cfg(target_os = "macos")]
    if let Some(code) = mac_lifecycle(_paths, || core_switch::stop_meowz(_paths), "VPN выключен") {
        return code;
    }

    #[cfg(target_os = "macos")]
    {
        if !mac_mihomo_service(false, _paths) && is_mihomo_running() {
            eprintln!("Не удалось остановить службу mihomo");
            return 1;
        }
        println!("VPN выключен");
        0
    }

    #[cfg(target_os = "linux")]
    {
        if !Command::new("sudo").args(["systemctl", "stop", "mihomo"])
            .status().is_ok_and(|s| s.success()) {
            eprintln!("Не удалось остановить службу mihomo");
            return 1;
        }
        println!("VPN выключен");
        0
    }

    #[cfg(target_os = "windows")]
    {
        if is_mihomo_running() {
            let result = hidden("powershell.exe")
                .args([
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    "$ErrorActionPreference = 'Stop'; $p = Start-Process -FilePath 'taskkill.exe' -ArgumentList '/F /IM mihomo.exe' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode",
                ])
                .status();
            if !result.is_ok_and(|s| s.success()) && is_mihomo_running() {
                eprintln!("Не удалось остановить mihomo.exe");
                return 1;
            }
        }
        println!("VPN выключен");
        0
    }
}

pub fn cmd_restart(paths: &Paths) -> i32 {
    #[cfg(target_os = "macos")]
    if let Some(code) = mac_lifecycle(paths, || core_switch::start_meowz(paths, true), "VPN перезапущен (MeowZ)") {
        return code;
    }

    if cmd_off(paths) != 0 {
        return 1;
    }
    std::thread::sleep(Duration::from_millis(500));
    cmd_on(paths, true)
}

pub fn managed_core_running(paths: &Paths) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        let info = core_switch::CoreInfo::read(paths);
        let observed = core_switch::observed(paths)?;
        info.running(observed).map(|core| core.is_some())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = paths;
        Ok(is_mihomo_running())
    }
}

pub fn cmd_status(paths: &Paths, measure: bool) -> i32 {
    let preset = get_preset(paths);
    let saved_mode = get_mode(paths);

    #[cfg(target_os = "macos")]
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
    #[cfg(not(target_os = "macos"))]
    let active = is_mihomo_running().then_some(Core::Mihomo);
    let Some(core) = active else {
        println!("Статус: ВЫКЛЮЧЕН");
        println!("Пресет: {preset} | Режим: {saved_mode}");
        show_update_hint(paths);
        return 0;
    };

    let ram_str = memory_label(core);
    println!("Статус: ВКЛЮЧЁН ({}){ram_str}", core.name());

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
    println!("Конфиг-директория: {}", paths.cfg_dir.display());
    #[cfg(target_os = "macos")]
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
                println!("[WARN] Выбор ядра не применён. Для MeowZ ещё идёт проверка TUN.");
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
    #[cfg(not(target_os = "macos"))]
    let (core, active) = (Core::Mihomo, is_mihomo_running().then_some(Core::Mihomo));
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

    let probe = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(4))
        .build();
    if probe.head("https://ya.ru").call().is_ok() {
        println!("[OK] Доступ к РФ-сайтам (ya.ru) работает");
    } else {
        println!("[WARN] ya.ru не ответил за 4с");
    }
    if probe.head("https://www.gstatic.com/generate_204").call().is_ok() {
        println!("[OK] Доступ к зарубежным сайтам работает");
    } else {
        println!("[WARN] gstatic.com не ответил за 4с");
    }
    0
}

#[cfg_attr(target_os = "linux", allow(unused_variables))]
pub fn cmd_autostart(paths: &Paths, arg: &str) -> i32 {
    let sub = if arg.is_empty() { "status" } else { arg };
    #[cfg(target_os = "macos")]
    {
        match core_switch::managed(paths) {
            Ok(Core::MeowZ) => return match core_switch::configure_autostart(paths, sub) {
                Ok(()) => 0,
                Err(e) => { eprintln!("{e}"); 1 }
            },
            Ok(Core::Mihomo) => {}
            Err(e) => { eprintln!("{e}"); return 1; }
        }
        if sub == "on" && core_switch::meowz_autostart() {
            eprintln!("Сначала отключите автозапуск MeowZ");
            return 1;
        }
        if paths.mihomo_bin == std::path::Path::new(crate::paths::MAC_CORE) {
            let result = match sub {
                "on" => Command::new("sudo")
                    .args(["install", "-o", "root", "-g", "wheel", "-m", "644", MAC_SERVICE, MAC_AUTOSTART])
                    .status(),
                "off" => Command::new("sudo").args(["rm", "-f", MAC_AUTOSTART]).status(),
                "status" => {
                    let enabled = std::path::Path::new(MAC_AUTOSTART).exists();
                    println!("Автозапуск VPN: {}", if enabled { "включён" } else { "выключен" });
                    return 0;
                }
                _ => return 1,
            };
            return if result.is_ok_and(|s| s.success()) { 0 } else { 1 };
        }
        match sub {
            "on" => {
                if !mac_mihomo_service(true, paths) {
                    eprintln!("Не удалось изменить автозапуск mihomo");
                    return 1;
                }
                let _ = fs::remove_file(paths.cfg_dir.join("autostart.off"));
                println!("Автозапуск VPN включён (brew services)");
                0
            }
            "off" => {
                if !mac_mihomo_service(false, paths) {
                    eprintln!("Не удалось изменить автозапуск mihomo");
                    return 1;
                }
                let _ = write_utf8_file(&paths.cfg_dir.join("autostart.off"), "");
                println!("Автозапуск VPN выключен");
                0
            }
            "status" => {
                if paths.cfg_dir.join("autostart.off").exists() {
                    println!("Автозапуск VPN: выключен");
                } else {
                    println!("Автозапуск VPN: включён");
                }
                0
            }
            _ => {
                eprintln!("Использование: vpn autostart <on|off|status>");
                1
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        match sub {
            "on" => {
                if !Command::new("sudo").args(["systemctl", "enable", "mihomo"]).status()
                    .is_ok_and(|s| s.success()) {
                    eprintln!("Не удалось изменить автозапуск mihomo");
                    return 1;
                }
                println!("Автозапуск VPN включён (systemd)");
                0
            }
            "off" => {
                if !Command::new("sudo").args(["systemctl", "disable", "mihomo"]).status()
                    .is_ok_and(|s| s.success()) {
                    eprintln!("Не удалось изменить автозапуск mihomo");
                    return 1;
                }
                println!("Автозапуск VPN выключен");
                0
            }
            "status" => {
                let ok = Command::new("systemctl")
                    .args(["is-enabled", "--quiet", "mihomo"])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                println!("Автозапуск VPN: {}", if ok { "включён" } else { "выключен" });
                0
            }
            _ => {
                eprintln!("Использование: vpn autostart <on|off|status>");
                1
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let task = "mihomo-lite-autostart";
        match sub {
            "on" => {
                use base64::Engine;

                let bin = paths.mihomo_bin.to_string_lossy().replace('\'', "''");
                let dir = paths.cfg_dir.to_string_lossy().replace('\'', "''");
                let launcher = match install_launcher(paths) {
                    Ok(path) => path.to_string_lossy().replace('\'', "''"),
                    Err(e) => {
                        eprintln!("Не удалось установить vpn-launcher.exe: {e}");
                        return 1;
                    }
                };
                let ps = format!(
                    "$ErrorActionPreference = 'Stop'; \
                     $a = New-ScheduledTaskAction -Execute '{launcher}' -Argument 'core \"{bin}\"' -WorkingDirectory '{dir}'; \
                     $t = New-ScheduledTaskTrigger -AtLogOn; $t.Delay = 'PT5S'; \
                     $s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero); \
                     $p = New-ScheduledTaskPrincipal -UserId ([System.Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType Interactive -RunLevel Highest; \
                     Register-ScheduledTask -TaskName '{task}' -Action $a -Trigger $t -Settings $s -Principal $p -Force | Out-Null"
                );
                let script_bytes: Vec<u8> = ps.encode_utf16().flat_map(u16::to_le_bytes).collect();
                let encoded = base64::engine::general_purpose::STANDARD.encode(script_bytes);
                let elevate = format!(
                    "$ErrorActionPreference = 'Stop'; \
                     $p = Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -Wait -PassThru \
                     -ArgumentList '-NoProfile -ExecutionPolicy Bypass -EncodedCommand {encoded}'; \
                     exit $p.ExitCode"
                );
                let result = hidden("powershell.exe")
                    .args(["-NoProfile", "-Command", &elevate])
                    .status();
                if !result.is_ok_and(|s| s.success()) {
                    eprintln!("Не удалось включить автозапуск VPN");
                    return 1;
                }
                println!("Автозапуск VPN включён");
                0
            }
            "off" => {
                if windows_task_exists(task) {
                    let result = hidden("powershell.exe")
                        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &format!("$ErrorActionPreference = 'Stop'; $p = Start-Process schtasks.exe -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList '/Delete /TN \"{task}\" /F'; exit $p.ExitCode")])
                        .status();
                    if !result.is_ok_and(|s| s.success()) {
                        eprintln!("Не удалось выключить автозапуск VPN");
                        return 1;
                    }
                }
                println!("Автозапуск VPN выключен");
                0
            }
            "status" => {
                let ok = windows_task_exists(task);
                println!("Автозапуск VPN: {}", if ok { "включён" } else { "выключен" });
                0
            }
            _ => {
                eprintln!("Использование: vpn autostart <on|off|status>");
                1
            }
        }
    }
}

#[cfg(windows)]
fn windows_task_exists(task: &str) -> bool {
    Command::new("schtasks.exe")
        .args(["/Query", "/TN", task])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(target_os = "macos")]
fn macos_launch_agent_path(name: &str) -> PathBuf {
    let home = env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join(name)
}

#[cfg(unix)]
fn remove_unix_client() -> io::Result<()> {
    let home = env::var_os("HOME").map(PathBuf::from).ok_or_else(|| io::Error::other("Нет HOME"))?;
    let exe = env::current_exe()?;
    #[cfg(target_os = "macos")]
    let installed = home.join(".local/bin/vpn");
    #[cfg(target_os = "linux")]
    let installed = PathBuf::from("/usr/local/bin/vpn");
    if exe != installed {
        return Ok(());
    }
    for (profile, shell) in [(".bashrc", "bash"), (".zshrc", "zsh")] {
        let path = home.join(profile);
        if !path.try_exists()? {
            continue;
        }
        let text = fs::read_to_string(&path)?;
        let line = format!(r#"eval "$(vpn completions {shell})""#);
        let cleaned: String = text.split_inclusive('\n').filter(|l| l.trim_end() != line).collect();
        if cleaned != text {
            fs::write(path, cleaned)?;
        }
    }
    #[cfg(target_os = "linux")]
    {
        let unit = "/etc/systemd/system/mihomo.service";
        if fs::read_to_string(unit)?.lines().any(|line| line == "# Installed by mihomo-lite") {
            if !Command::new("sudo").args(["rm", "-f", unit]).status()?.success()
                || !Command::new("sudo").args(["systemctl", "daemon-reload"]).status()?.success() {
                return Err(io::Error::other("Не удалось удалить службу"));
            }
        }
        if !Command::new("sudo").args(["rm", "-f", "/usr/local/bin/vpn"]).status()?.success() {
            return Err(io::Error::other("Не удалось удалить vpn"));
        }
    }
    #[cfg(target_os = "macos")]
    fs::remove_file(exe)?;
    Ok(())
}

pub fn cmd_uninstall(paths: &Paths) -> i32 {
    #[cfg(target_os = "macos")]
    if let Err(e) = core_switch::check_uninstall(paths) {
        eprintln!("{e}");
        return 1;
    }

    print!(
        "Удалить mihomo-lite (автозапуск и конфиги в {})? [y/N]: ",
        paths.cfg_dir.display()
    );
    let _ = io::stdout().flush();
    let mut ans = String::new();
    if io::stdin().read_line(&mut ans).is_err() {
        return 0;
    }
    if !matches!(ans.trim().to_lowercase().as_str(), "y" | "yes") {
        println!("Отменено.");
        return 0;
    }

    if cmd_off(paths) != 0 {
        return 1;
    }
    #[cfg(target_os = "linux")]
    let tray = 0;
    #[cfg(not(target_os = "linux"))]
    let tray = {
        stop_tray();
        cmd_tray(paths, &["autostart".to_string(), "off".to_string()])
    };
    let update = cmd_autoupdate(paths, &["off".to_string()]);
    let autostart = cmd_autostart(paths, "off");
    if tray != 0 || update != 0 || autostart != 0 {
        return 1;
    }

    #[cfg(target_os = "macos")]
    if let Err(e) = core_switch::uninstall_helper(paths) {
        eprintln!("{e}");
        return 1;
    }

    #[cfg(target_os = "macos")]
    if paths.mihomo_bin == std::path::Path::new(crate::paths::MAC_CORE) {
        let removed = Command::new("sudo")
            .args(["rm", "-f", MAC_SERVICE, crate::paths::MAC_CORE])
            .status();
        if !removed.is_ok_and(|s| s.success()) {
            eprintln!("Не удалось удалить ядро mihomo");
            return 1;
        }
    }

    #[cfg(windows)]
    {
        // Windows locks the running executable until this process exits.
        let dir = match std::path::absolute(&paths.cfg_dir) {
            Ok(dir) => dir,
            Err(e) => {
                eprintln!("Не удалось определить путь для удаления: {e}");
                return 1;
            }
        };
        let script = r#"
            $ErrorActionPreference = 'Stop'
            try {
                Get-Process -Id ([int]$env:MIHOMO_UNINSTALL_PID) -ErrorAction SilentlyContinue |
                    Wait-Process
                $dir = $env:MIHOMO_UNINSTALL_DIR
                if (Test-Path -LiteralPath $dir) {
                    Remove-Item -LiteralPath $dir -Recurse -Force
                }
                $bin = Join-Path $dir 'bin'
                $path = [Environment]::GetEnvironmentVariable('Path', 'User')
                if ($path) {
                    $entries = $path -split ';'
                    $remaining = @($entries | Where-Object { $_.TrimEnd('\') -ne $bin })
                    if ($remaining.Count -ne $entries.Count) {
                        [Environment]::SetEnvironmentVariable('Path', ($remaining -join ';'), 'User')
                    }
                }
                Write-Host 'mihomo-lite удалён.'
            } catch {
                Write-Error "Не удалось удалить mihomo-lite: $_"
                exit 1
            }
        "#;
        if let Err(e) = hidden("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
            .current_dir(env::temp_dir())
            .env("MIHOMO_UNINSTALL_DIR", dir)
            .env("MIHOMO_UNINSTALL_PID", std::process::id().to_string())
            .spawn()
        {
            eprintln!("Не удалось запустить удаление mihomo-lite: {e}");
            return 1;
        }
        println!("Удаление mihomo-lite завершится после выхода vpn.");
    }
    #[cfg(not(windows))]
    {
        if let Err(e) = fs::remove_dir_all(&paths.cfg_dir) {
            // The user owns the contents, but /etc itself belongs to root.
            let removed = e.kind() == io::ErrorKind::PermissionDenied
                && matches!(paths.cfg_dir.to_str(), Some("/etc/mihomo" | "/opt/homebrew/etc/mihomo" | "/usr/local/etc/mihomo"))
                && Command::new("sudo").arg("rmdir").arg(&paths.cfg_dir).status().is_ok_and(|s| s.success());
            if !removed && e.kind() != io::ErrorKind::NotFound {
                eprintln!("Не удалось удалить {}: {e}", paths.cfg_dir.display());
                return 1;
            }
        }
        if let Err(e) = remove_unix_client() {
            eprintln!("Не удалось завершить удаление: {e}");
            return 1;
        }
        println!("mihomo-lite удалён.");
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
