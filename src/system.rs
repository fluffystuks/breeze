#[cfg(windows)]
use crate::windows::{hidden, install_launcher};
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::api::{api_get, get_secret, last_delay, resolve_active_chain, resolve_group_name, API_BASE};
use crate::config::update_cfg;
use crate::paths::{read_trimmed, write_utf8_file, Paths, GITHUB_REPO, RELEASE_CHANNEL, VERSION};
use crate::presets::{get_mode, get_preset};

pub fn show_help() {
    println!(
        r#"Использование: vpn <команда>

Основные команды:
  on [--no-update]            Обновить подписку и запустить VPN (mihomo TUN)
  off                         Остановить VPN
  restart                     Перезапустить VPN (сброс памяти)
  status                      Статус, сервер, пинг, RAM/CPU (по умолчанию)
  add <URL>                   Добавить или заменить HTTPS-ссылку подписки
  update                      Обновить подписку и перезагрузить конфиг
  ui                          Открыть веб-панель (с автоподстановкой токена)

Управление в терминале:
  ping [группа]               Пинг всех серверов (от быстрого к медленному)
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
  autoupdate [on [часы]|off|status]    Автообновление подписки (по умолч. раз в 2 ч.)
  update-check [on|off|status]         Автопроверка обновлений клиента
  tray [on|off|status|autostart]       Иконка в системном трее / Menu Bar
  upgrade [client|core]                Обновить клиент mihomo-lite и ядро mihomo
  uninstall                            Удалить задачи, конфиги и автозапуск
  completions <zsh|bash|powershell>    Вывести скрипт автодополнения
  version                              Показать версию клиента
  help                                 Показать эту справку"#
    );
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn is_version_greater(remote: &str, local: &str) -> bool {
    let parse = |s: &str| -> Option<Vec<u32>> {
        let parts: Vec<u32> = s
            .trim()
            .trim_start_matches(['v', 'V'])
            .split('.')
            .map(|p| p.parse::<u32>().ok())
            .collect::<Option<Vec<_>>>()?;
        if parts.is_empty() {
            None
        } else {
            Some(parts)
        }
    };
    let (Some(mut r), Some(mut l)) = (parse(remote), parse(local)) else {
        return false;
    };
    let max_len = r.len().max(l.len());
    r.resize(max_len, 0);
    l.resize(max_len, 0);
    r > l
}

pub fn is_update_check_enabled(paths: &Paths) -> bool {
    !paths.update_check_off().exists()
}

#[derive(Debug, Default, Clone)]
pub struct UpdateState {
    pub checked_at: u64,
    pub latest_version: String,
    pub notified_version: String,
}

pub fn read_update_state(paths: &Paths) -> UpdateState {
    let mut st = UpdateState::default();
    let Ok(content) = fs::read_to_string(paths.client_update_state()) else {
        return st;
    };
    for line in content.lines() {
        if let Some(v) = line.strip_prefix("checked_at=") {
            if let Ok(ts) = v.trim().parse::<u64>() {
                st.checked_at = ts;
            }
        } else if let Some(v) = line.strip_prefix("latest_version=") {
            st.latest_version = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("notified_version=") {
            st.notified_version = v.trim().to_string();
        }
    }
    st
}

pub fn write_update_state(paths: &Paths, st: &UpdateState) {
    let body = format!(
        "checked_at={}\nlatest_version={}\nnotified_version={}\n",
        st.checked_at, st.latest_version, st.notified_version
    );
    let _ = write_utf8_file(&paths.client_update_state(), &body);
}

pub fn fetch_remote_version(timeout_secs: u64) -> Option<String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(timeout_secs))
        .timeout_read(Duration::from_secs(timeout_secs))
        .build();
    let text = agent
        .get(&format!("https://github.com/{GITHUB_REPO}/releases/{RELEASE_CHANNEL}/VERSION"))
        .set("User-Agent", "mihomo-lite")
        .call()
        .ok()?
        .into_string()
        .ok()?;
    let trimmed = text.trim();
    if trimmed.split('.').count() == 3 && trimmed
        .split('.')
        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

pub fn is_mihomo_running() -> bool {
    #[cfg(unix)]
    {
        Command::new("pgrep")
            .args(["-x", "mihomo"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    #[cfg(windows)]
    {
        hidden("tasklist")
            .args(["/FI", "IMAGENAME eq mihomo.exe", "/NH"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("mihomo.exe"))
            .unwrap_or(false)
    }
}

pub fn mihomo_ram_mb() -> Option<f64> {
    #[cfg(unix)]
    {
        let out = Command::new("ps")
            .args(["-A", "-o", "rss=,comm="])
            .output()
            .ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            let rss_kb: f64 = parts.next()?.parse().ok()?;
            let comm = parts.next().unwrap_or("");
            if comm == "mihomo" || comm.ends_with("/mihomo") {
                return Some(rss_kb / 1024.0);
            }
        }
        None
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
fn mac_service(start: bool, paths: &Paths) -> bool {
    let mut cmd = Command::new("sudo");
    if paths.mihomo_bin == std::path::Path::new(crate::paths::MAC_CORE) {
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
    }
    cmd.status().is_ok_and(|s| s.success())
}

pub fn cmd_on(paths: &Paths, no_update: bool) -> i32 {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if is_mihomo_running() {
        println!("VPN уже включён");
        return 0;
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
        if mac_service(true, paths) {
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
        let ps_cmd = format!(
            "$ErrorActionPreference = 'Stop'; Start-Process -FilePath '{bin}' -ArgumentList '-d \"{dir}\"' -Verb RunAs -WindowStyle Hidden"
        );
        let status = hidden("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_cmd])
            .status();
        match status {
            Ok(s) if s.success() && is_mihomo_running() => {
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
    {
        if !mac_service(false, _paths) && is_mihomo_running() {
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
    if cmd_off(paths) != 0 {
        return 1;
    }
    std::thread::sleep(Duration::from_millis(500));
    cmd_on(paths, true)
}

pub fn cmd_status(paths: &Paths) -> i32 {
    let preset = get_preset(paths);
    let saved_mode = get_mode(paths);

    if !is_mihomo_running() {
        println!("Статус: ВЫКЛЮЧЕН");
        println!("Пресет: {preset} | Режим: {saved_mode}");
        show_update_hint(paths);
        return 0;
    }

    let ram_str = mihomo_ram_mb()
        .map(|mb| format!(" | RAM: {mb:.1} MB"))
        .unwrap_or_default();
    println!("Статус: ВКЛЮЧЁН (mihomo){ram_str}");

    match api_get(paths, "/configs", 2) {
        Ok(cfg) => {
            let mode = cfg.get("mode").and_then(|v| v.as_str()).unwrap_or(&saved_mode);
            println!("Пресет: {preset} | Режим: {mode}");
        }
        Err(_) => {
            println!("Пресет: {preset} | API недоступен ({API_BASE})");
            show_update_hint(paths);
            return 0;
        }
    }

    if let Ok(root) = api_get(paths, "/proxies", 2) {
        if let Some(proxies) = root.get("proxies").and_then(|v| v.as_object()) {
            let group = resolve_group_name(proxies, "");
            let chain = resolve_active_chain(proxies, &group);
            if !chain.is_empty() {
                let leaf = chain.last().unwrap();
                let ping = match last_delay(proxies, leaf) {
                    Some(d) => format!("{d} ms"),
                    None => "—".to_string(),
                };
                println!("Сервер ({group}): {}", chain.join(" -> "));
                println!("Пинг: {ping}");
            }
        }
    }

    show_update_hint(paths);
    0
}

fn show_update_hint(paths: &Paths) {
    if !is_update_check_enabled(paths) {
        return;
    }
    let st = read_update_state(paths);
    if !st.latest_version.is_empty() && is_version_greater(&st.latest_version, VERSION) {
        println!(
            "Доступно обновление mihomo-lite v{} (текущая v{}). Выполните: vpn upgrade client",
            st.latest_version, VERSION
        );
    }
}

pub fn cmd_doctor(paths: &Paths) -> i32 {
    let preset = get_preset(paths);
    let sec = get_secret(paths);

    println!("=== mihomo-lite doctor (v{VERSION}) ===");
    println!("Конфиг-директория: {}", paths.cfg_dir.display());
    if is_mihomo_running() {
        let ram = mihomo_ram_mb()
            .map(|mb| format!(" | RAM {mb:.1} MB"))
            .unwrap_or_default();
        println!("[OK] Процесс: mihomo запущен{ram}");
    } else {
        println!("[FAIL] Процесс mihomo не запущен (выполните: vpn on)");
    }

    if !paths.mihomo_bin.exists() {
        println!("[FAIL] Ядро mihomo не найдено: {}", paths.mihomo_bin.display());
    } else if paths.config_yaml().exists() {
        let valid = Command::new(&paths.mihomo_bin)
            .args(["-t", "-f"])
            .arg(paths.config_yaml())
            .arg("-d")
            .arg(&paths.cfg_dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if valid {
            println!(
                "[OK] Конфиг валиден ({} | пресет: {preset})",
                paths.config_yaml().display()
            );
        } else {
            println!("[FAIL] Ошибка в конфиге: {}", paths.config_yaml().display());
        }
    } else {
        println!(
            "[FAIL] Конфиг не найден: {} (выполните: vpn add <URL>)",
            paths.config_yaml().display()
        );
    }

    if is_mihomo_running() {
        match api_get(paths, "/version", 2) {
            Ok(v) => {
                let ver = v.get("version").and_then(|x| x.as_str()).unwrap_or("ok");
                let auth_state = if sec.is_empty() {
                    "без токена — выполните vpn update"
                } else {
                    "защищён токеном"
                };
                println!("[OK] API {API_BASE} отвечает (mihomo {ver}, {auth_state})");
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

pub fn cmd_update_check(paths: &Paths, arg: &str) -> i32 {
    match arg {
        "on" => {
            let _ = fs::remove_file(paths.update_check_off());
            println!("Автопроверка обновлений клиента включена");
            0
        }
        "off" => {
            let _ = write_utf8_file(&paths.update_check_off(), "");
            println!("Автопроверка обновлений клиента выключена");
            0
        }
        "" | "status" => {
            if is_update_check_enabled(paths) {
                println!("Автопроверка обновлений клиента: включена");
            } else {
                println!("Автопроверка обновлений клиента: выключена");
            }
            0
        }
        _ => {
            eprintln!("Использование: vpn update-check <on|off|status>");
            1
        }
    }
}

#[cfg(any(windows, test))]
fn tray_startup_command(launcher: &str, exe: &str) -> String {
    format!(r#""{launcher}" tray "{exe}""#)
}

#[cfg_attr(target_os = "linux", allow(unused_variables))]
pub fn cmd_autostart(paths: &Paths, arg: &str) -> i32 {
    let sub = if arg.is_empty() { "status" } else { arg };
    #[cfg(target_os = "macos")]
    {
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
                if !mac_service(true, paths) {
                    eprintln!("Не удалось изменить автозапуск mihomo");
                    return 1;
                }
                let _ = fs::remove_file(paths.cfg_dir.join("autostart.off"));
                println!("Автозапуск VPN включён (brew services)");
                0
            }
            "off" => {
                if !mac_service(false, paths) {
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

pub fn cmd_autoupdate(paths: &Paths, args: &[String]) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("status");
    let result = match sub {
        _ if sub == "on" || (!sub.is_empty() && sub.bytes().all(|c| c.is_ascii_digit())) => {
            let hours = args.get(1).and_then(|value| value.parse::<u64>().ok())
                .or_else(|| sub.parse().ok()).unwrap_or(2).clamp(1, 168);
            env::current_exe()
                .and_then(|exe| enable_subscription_updates(paths, &exe, hours))
                .and_then(|()| write_utf8_file(&paths.autoupdate_hours(), &format!("{hours}\n")))
                .map(|()| println!("Автообновление подписки включено (каждые {hours} ч.)"))
        }
        "off" => disable_subscription_updates()
            .and_then(|()| remove_update_file(&paths.autoupdate_hours()))
            .map(|()| println!("Автообновление подписки выключено")),
        "status" => subscription_updates_registered().map(|enabled| {
            if enabled {
                let interval = read_trimmed(&paths.autoupdate_hours())
                    .map(|hours| format!(" (каждые {hours} ч.)")).unwrap_or_default();
                println!("Автообновление подписки: включено{interval}");
            } else {
                println!("Автообновление подписки: выключено");
            }
        }),
        _ => {
            eprintln!("Использование: vpn autoupdate <on [часы]|off|status>");
            return 1;
        }
    };
    if let Err(e) = result {
        eprintln!("Ошибка автообновления подписки: {e}");
        return 1;
    }
    0
}

fn remove_update_file(path: &std::path::Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn update_scheduler_command(command: &mut Command) -> io::Result<()> {
    let status = command.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{command:?}: {status}")))
    }
}

#[cfg(target_os = "macos")]
fn enable_subscription_updates(paths: &Paths, exe: &std::path::Path, hours: u64) -> io::Result<()> {
    let plist = macos_launch_agent_path("com.mihomo-lite.autoupdate.plist");
    let escape = |path: &std::path::Path| {
        path.to_string_lossy().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    };
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.mihomo-lite.autoupdate</string>
  <key>ProgramArguments</key>
  <array><string>{}</string><string>update</string></array>
  <key>StartInterval</key><integer>{}</integer>
  <key>EnvironmentVariables</key><dict><key>MIHOMO_DIR</key><string>{}</string></dict>
  <key>StandardOutPath</key><string>{}</string>
  <key>StandardErrorPath</key><string>{}</string>
</dict>
</plist>
"#,
        escape(exe),
        hours * 3600,
        escape(&std::path::absolute(&paths.cfg_dir)?),
        escape(&paths.autoupdate_log()),
        escape(&paths.autoupdate_log())
    );
    if subscription_updates_registered()? {
        update_scheduler_command(Command::new("launchctl").arg("unload").arg(&plist))?;
    }
    write_utf8_file(&plist, &xml)?;
    let result = update_scheduler_command(Command::new("launchctl").arg("load").arg(&plist));
    if result.is_err() {
        remove_update_file(&plist)?;
    }
    result
}

#[cfg(target_os = "macos")]
fn subscription_updates_registered() -> io::Result<bool> {
    let output = Command::new("launchctl").arg("list").output()?;
    if !output.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).lines().any(|line| {
        line.split_whitespace().last() == Some("com.mihomo-lite.autoupdate")
    }))
}

#[cfg(target_os = "macos")]
fn disable_subscription_updates() -> io::Result<()> {
    let plist = macos_launch_agent_path("com.mihomo-lite.autoupdate.plist");
    if subscription_updates_registered()? {
        update_scheduler_command(Command::new("launchctl").arg("unload").arg(&plist))?;
    }
    remove_update_file(&plist)
}

#[cfg(target_os = "windows")]
fn enable_subscription_updates(paths: &Paths, exe: &std::path::Path, hours: u64) -> io::Result<()> {
    if hours > 23 {
        return Err(io::Error::other("Планировщик Windows поддерживает почасовой интервал от 1 до 23 часов"));
    }
    let launcher = install_launcher(paths)?;
    update_scheduler_command(Command::new("schtasks.exe").args([
        "/Create", "/F", "/SC", "HOURLY", "/MO", &hours.to_string(),
        "/TN", "mihomo-lite-autoupdate", "/TR", &format!(r#""{}" update "{}""#, launcher.display(), exe.display()),
    ]))
}

#[cfg(target_os = "windows")]
fn subscription_updates_registered() -> io::Result<bool> {
    Ok(Command::new("schtasks.exe").args(["/Query", "/TN", "mihomo-lite-autoupdate"])
        .output()?.status.success())
}

#[cfg(target_os = "windows")]
fn disable_subscription_updates() -> io::Result<()> {
    if subscription_updates_registered()? {
        update_scheduler_command(Command::new("schtasks.exe").args([
            "/Delete", "/TN", "mihomo-lite-autoupdate", "/F",
        ]))?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
const UPDATE_TIMER: &str = "mihomo-lite-autoupdate.timer";
#[cfg(target_os = "linux")]
const UPDATE_SERVICE: &str = "mihomo-lite-autoupdate.service";

#[cfg(target_os = "linux")]
fn update_unit_dir() -> io::Result<PathBuf> {
    if let Some(dir) = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|dir| dir.is_absolute()) {
        return Ok(dir.join("systemd/user"));
    }
    env::var_os("HOME").map(PathBuf::from).map(|home| home.join(".config/systemd/user"))
        .ok_or_else(|| io::Error::other("Не задан HOME"))
}

#[cfg(target_os = "linux")]
fn enable_subscription_updates(paths: &Paths, exe: &std::path::Path, hours: u64) -> io::Result<()> {
    let dir = update_unit_dir()?;
    let quote = |value: &std::path::Path, prefix: &str| -> io::Result<String> {
        let value = value.to_str().filter(|value| !value.chars().any(char::is_control))
            .ok_or_else(|| io::Error::other("Путь несовместим с форматом systemd"))?;
        Ok(format!("\"{prefix}{}\"", value.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%")))
    };
    let cfg = quote(&std::path::absolute(&paths.cfg_dir)?, "MIHOMO_DIR=")?;
    let exe = quote(exe, ":")?;
    write_utf8_file(&dir.join(UPDATE_SERVICE), &format!(
        "[Service]\nType=oneshot\nEnvironment={cfg}\nExecStart={exe} update\n"
    ))?;
    write_utf8_file(&dir.join(UPDATE_TIMER), &format!(
        "[Timer]\nOnActiveSec={hours}h\nOnUnitActiveSec={hours}h\n\n[Install]\nWantedBy=timers.target\n"
    ))?;
    update_scheduler_command(Command::new("systemctl").args(["--user", "daemon-reload"]))?;
    update_scheduler_command(Command::new("systemctl").args(["--user", "restart", UPDATE_TIMER]))?;
    if let Err(e) = update_scheduler_command(Command::new("systemctl").args(["--user", "enable", UPDATE_TIMER])) {
        update_scheduler_command(Command::new("systemctl").args(["--user", "stop", UPDATE_TIMER]))?;
        return Err(e);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn subscription_updates_registered() -> io::Result<bool> {
    if !update_unit_dir()?.join(UPDATE_TIMER).try_exists()? {
        return Ok(false);
    }
    let output = Command::new("systemctl").args(["--user", "is-enabled", UPDATE_TIMER]).output()?;
    match String::from_utf8_lossy(&output.stdout).trim() {
        "enabled" | "enabled-runtime" => Ok(true),
        "disabled" | "masked" | "masked-runtime" => Ok(false),
        _ => Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim())),
    }
}

#[cfg(target_os = "linux")]
fn disable_subscription_updates() -> io::Result<()> {
    let dir = update_unit_dir()?;
    let timer = dir.join(UPDATE_TIMER);
    if timer.try_exists()? {
        update_scheduler_command(Command::new("systemctl").args(["--user", "disable", "--now", UPDATE_TIMER]))?;
        remove_update_file(&timer)?;
        remove_update_file(&dir.join(UPDATE_SERVICE))?;
        update_scheduler_command(Command::new("systemctl").args(["--user", "daemon-reload"]))?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_launch_agent_path(name: &str) -> PathBuf {
    let home = env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join(name)
}

pub fn is_tray_running() -> bool {
    #[cfg(unix)]
    {
        Command::new("pgrep")
            .args(["-f", "tray run"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    #[cfg(windows)]
    {
        hidden("powershell.exe")
            .args([
                "-NoProfile",
                "-Command",
                "if (Get-CimInstance Win32_Process -Filter \"Name='vpn.exe'\" | Where-Object { $_.CommandLine -like '*tray run*' }) { exit 0 } else { exit 1 }",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

pub fn stop_tray() {
    #[cfg(unix)]
    {
        let _ = Command::new("pkill")
            .args(["-f", "tray run"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    #[cfg(windows)]
    {
        let _ = hidden("powershell.exe")
            .args([
                "-NoProfile",
                "-Command",
                "Get-CimInstance Win32_Process -Filter \"Name='vpn.exe'\" | Where-Object { $_.CommandLine -like '*tray run*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

pub fn spawn_tray_detached() -> io::Result<()> {
    let exe = env::current_exe()?;
    #[cfg(windows)]
    let mut cmd = hidden(exe);
    #[cfg(not(windows))]
    let mut cmd = Command::new(exe);
    cmd.args(["tray", "run"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    cmd.spawn()?;
    Ok(())
}

pub fn cmd_tray(paths: &Paths, args: &[String]) -> i32 {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("on");
    match sub {
        "run" => crate::tray::run_tray(paths),
        "on" => {
            if is_tray_running() {
                println!("Иконка в трее уже запущена");
                return 0;
            }
            match spawn_tray_detached() {
                Ok(_) => {
                    println!("Иконка mihomo-lite запущена в трее");
                    0
                }
                Err(e) => {
                    eprintln!("Не удалось запустить трей: {e}");
                    1
                }
            }
        }
        "off" => {
            stop_tray();
            println!("Иконка в трее закрыта");
            0
        }
        "status" => {
            println!(
                "Трей: {}",
                if is_tray_running() {
                    "запущен"
                } else {
                    "не запущен (запустить: vpn tray on)"
                }
            );
            0
        }
        "autostart" => {
            #[cfg(not(target_os = "linux"))]
            let as_sub = args.get(1).map(|s| s.as_str()).unwrap_or("status");
            #[cfg(not(target_os = "linux"))]
            let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("vpn"));
            #[cfg(target_os = "macos")]
            {
                let plist = macos_launch_agent_path("com.mihomo-lite.tray.plist");
                match as_sub {
                    "on" => {
                        let xml = format!(
                            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.mihomo-lite.tray</string>
  <key>ProgramArguments</key>
  <array><string>{}</string><string>tray</string><string>run</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><false/>
</dict>
</plist>
"#,
                            exe.display()
                        );
                        let _ = write_utf8_file(&plist, &xml);
                        let _ = Command::new("launchctl").args(["unload"]).arg(&plist).status();
                        let _ = Command::new("launchctl").args(["load"]).arg(&plist).status();
                        println!("Автозапуск иконки в трее включён");
                        0
                    }
                    "off" => {
                        let _ = Command::new("launchctl").args(["unload"]).arg(&plist).status();
                        let _ = fs::remove_file(&plist);
                        println!("Автозапуск иконки в трее выключен");
                        0
                    }
                    "status" => {
                        println!(
                            "Автозапуск трея: {}",
                            if plist.exists() { "включён" } else { "выключен" }
                        );
                        0
                    }
                    _ => {
                        eprintln!("Использование: vpn tray autostart <on|off|status>");
                        1
                    }
                }
            }

            #[cfg(target_os = "windows")]
            {
                let reg_key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
                let reg_name = "mihomo-lite-tray";
                match as_sub {
                    "on" => {
                        let launcher = match install_launcher(paths) {
                            Ok(path) => path,
                            Err(e) => {
                                eprintln!("Не удалось установить vpn-launcher.exe: {e}");
                                return 1;
                            }
                        };
                        let val = tray_startup_command(&launcher.to_string_lossy(), &exe.to_string_lossy());
                        let result = Command::new("reg")
                            .args(["add", reg_key, "/v", reg_name, "/t", "REG_SZ", "/d", &val, "/f"])
                            .status();
                        if !result.is_ok_and(|s| s.success()) {
                            eprintln!("Не удалось включить автозапуск иконки в трее");
                            return 1;
                        }
                        println!("Автозапуск иконки в трее включён");
                        0
                    }
                    "off" => {
                        let result = Command::new("reg")
                            .args(["delete", reg_key, "/v", reg_name, "/f"])
                            .stderr(Stdio::null())
                            .status();
                        if !result.is_ok_and(|s| s.success()) && Command::new("reg")
                            .args(["query", reg_key, "/v", reg_name])
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status()
                            .is_ok_and(|s| s.success())
                        {
                            eprintln!("Не удалось выключить автозапуск иконки в трее");
                            return 1;
                        }
                        println!("Автозапуск иконки в трее выключен");
                        0
                    }
                    "status" => {
                        let ok = Command::new("reg")
                            .args(["query", reg_key, "/v", reg_name])
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status()
                            .map(|s| s.success())
                            .unwrap_or(false);
                        println!("Автозапуск трея: {}", if ok { "включён" } else { "выключен" });
                        0
                    }
                    _ => {
                        eprintln!("Использование: vpn tray autostart <on|off|status>");
                        1
                    }
                }
            }

            #[cfg(target_os = "linux")]
            {
                eprintln!("Автозапуск трея на Linux не поддерживается в headless-сборке");
                1
            }
        }
        _ => {
            eprintln!("Использование: vpn tray <on|off|status|autostart [on|off|status]>");
            1
        }
    }
}

fn release_asset_name() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    { "mihomo-lite-darwin-arm64" }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    { "mihomo-lite-darwin-amd64" }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    { "mihomo-lite-linux-amd64" }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    { "mihomo-lite-linux-arm64" }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    { "mihomo-lite-windows-amd64.exe" }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    { "mihomo-lite-windows-arm64.exe" }
}

fn verify_sha256(data: &[u8], expected: &str) -> Result<(), String> {
    let digest = ring::digest::digest(&ring::digest::SHA256, data);
    let actual: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if data.is_empty() || !actual.eq_ignore_ascii_case(expected) {
        return Err("Ошибка SHA-256, обновление отменено".into());
    }
    Ok(())
}

fn client_hash<'a>(manifest: &'a str, asset: &str) -> Result<&'a str, String> {
    let mut matches = manifest.lines().filter_map(|line| {
        let mut fields = line.split_whitespace();
        let hash = fields.next()?;
        (fields.next()? == asset && fields.next().is_none()).then_some(hash)
    });
    match (matches.next(), matches.next()) {
        (Some(hash), None) => Ok(hash),
        _ => Err(format!("Нет однозначной SHA-256 для {asset}")),
    }
}

#[cfg(any(windows, test))]
fn replace_client(current: &std::path::Path, new: &std::path::Path) -> Result<(), String> {
    let old = current.with_extension("old");
    fs::rename(current, &old).map_err(|e| format!("Не удалось сохранить клиент: {e}"))?;
    if let Err(e) = fs::rename(new, current) {
        fs::rename(&old, current).map_err(|err| {
            format!("Ошибка установки: {e}. Ошибка отката: {err}. Копия: {}", old.display())
        })?;
        return Err(format!("Ошибка установки: {e}. Прежний клиент восстановлен"));
    }
    let _ = fs::remove_file(old);
    Ok(())
}

pub fn upgrade_client(paths: &Paths) -> Result<bool, String> {
    let remote = fetch_remote_version(5)
        .ok_or_else(|| "Не удалось проверить последнюю версию на GitHub".to_string())?;
    if !is_version_greater(&remote, VERSION) {
        println!("У вас уже установлена последняя версия mihomo-lite (v{VERSION})");
        return Ok(false);
    }

    let asset = release_asset_name();
    let tag = if cfg!(feature = "preview") { "rust-build".to_owned() } else { format!("v{remote}") };
    let base = format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}");
    let url = format!("{base}/{asset}");
    println!("Скачиваю mihomo-lite v{remote} ({asset})...");

    let agent = ureq::AgentBuilder::new()
        .https_only(true)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(60))
        .build();
    let sums = agent.get(&format!("{base}/SHA256SUMS.txt")).call()
        .map_err(|e| format!("Ошибка загрузки SHA256SUMS: {e}"))?
        .into_string().map_err(|e| e.to_string())?;
    let expected = client_hash(&sums, asset)?;
    let resp = agent
        .get(&url)
        .set("User-Agent", "mihomo-lite")
        .call()
        .map_err(|e| format!("Ошибка скачивания {url}: {e}"))?;

    let mut bytes = Vec::new();
    resp.into_reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Ошибка чтения бинарника: {e}"))?;

    verify_sha256(&bytes, expected)?;
    let current_exe = env::current_exe().map_err(|e| format!("Не удалось определить путь exe: {e}"))?;
    let parent = current_exe.parent().ok_or("Не найден каталог клиента")?;
    #[cfg(target_os = "linux")]
    let system_install = current_exe == std::path::Path::new("/usr/local/bin/vpn");
    #[cfg(not(target_os = "linux"))]
    let system_install = false;
    let staging = if system_install { env::temp_dir() } else { parent.to_owned() };
    let work = crate::paths::PrivateDir::new(&staging).map_err(|e| e.to_string())?;
    let tmp_exe = work.0.join(asset);
    fs::write(&tmp_exe, &bytes).map_err(|e| format!("Ошибка записи {}: {e}", tmp_exe.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp_exe, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }

    let tray_was_running = is_tray_running();
    if tray_was_running {
        stop_tray();
        std::thread::sleep(Duration::from_millis(300));
    }

    #[cfg(windows)]
    let replaced = replace_client(&current_exe, &tmp_exe);
    #[cfg(unix)]
    let replaced = if system_install {
        install_binary(&tmp_exe, &current_exe)
    } else {
        fs::rename(&tmp_exe, &current_exe).map_err(|e| format!("Не удалось заменить бинарник: {e}"))
    };
    if let Err(e) = replaced {
        if tray_was_running {
            let _ = spawn_tray_detached();
        }
        return Err(e);
    }

    #[cfg(windows)]
    {
        // Only the replacement binary contains the new launcher and migration code.
        let sync = hidden(&current_exe).env("MIHOMO_SYNC_LAUNCHER", "1").status();
        if !sync.is_ok_and(|status| status.success()) {
            eprintln!("Не удалось обновить лаунчер. Повторите настройку через vpn status.");
        }
    }

    write_update_state(
        paths,
        &UpdateState {
            checked_at: now_unix_secs(),
            latest_version: remote.clone(),
            notified_version: remote.clone(),
        },
    );

    println!("Клиент mihomo-lite обновлён: v{VERSION} -> v{remote}");
    if tray_was_running {
        let _ = spawn_tray_detached();
    }
    Ok(true)
}

fn install_binary(src: &std::path::Path, dest: &std::path::Path) -> Result<(), String> {
    #[cfg(unix)]
    if !Command::new("sudo").args(["install", "-m", "755"]).arg(src).arg(dest)
        .status().is_ok_and(|s| s.success()) {
        return Err(format!("Не удалось установить {}", dest.display()));
    }
    #[cfg(windows)]
    fs::copy(src, dest).map_err(|e| format!("Не удалось установить {}: {e}", dest.display()))?;
    Ok(())
}

fn stop_for_upgrade(paths: &Paths) -> bool {
    if cmd_off(paths) != 0 {
        return false;
    }
    for _ in 0..20 {
        if !is_mihomo_running() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    false
}

fn switch_core(paths: &Paths, candidate: &std::path::Path, work: crate::paths::PrivateDir) -> Result<(), String> {
    let dest = &paths.mihomo_bin;
    let backup = work.0.join("previous-core");
    let had_core = dest.try_exists().map_err(|e| e.to_string())?;
    if had_core {
        fs::copy(dest, &backup).map_err(|e| format!("Не удалось сохранить ядро: {e}"))?;
    }
    let running = is_mihomo_running();
    if running && (!had_core || !stop_for_upgrade(paths)) {
        return Err("Не удалось безопасно остановить ядро".into());
    }
    let result = install_binary(candidate, dest).and_then(|_| {
        if running && (cmd_on(paths, true) != 0 || !crate::api::wait_for_api(paths)) {
            return Err("Новое ядро не запустилось или API недоступен".into());
        }
        Ok(())
    });
    if let Err(e) = result {
        if !had_core {
            return Err(e);
        }
        if (is_mihomo_running() && !stop_for_upgrade(paths)) || install_binary(&backup, dest).is_err() {
            std::mem::forget(work);
            return Err(format!("{e}. Не удалось вернуть ядро. Копия: {}", backup.display()));
        }
        if running && (cmd_on(paths, true) != 0 || !crate::api::wait_for_api(paths)) {
            return Err(format!("{e}. Прежнее ядро возвращено, запуск не подтверждён"));
        }
        return Err(format!("{e}. Прежнее ядро восстановлено"));
    }
    Ok(())
}

pub fn upgrade_core(paths: &Paths) -> i32 {
    #[cfg(target_os = "macos")]
    {
        if paths.mihomo_bin != std::path::Path::new(crate::paths::MAC_CORE) {
            let status = Command::new("brew").args(["upgrade", "mihomo"]).status();
            return i32::from(!status.is_ok_and(|s| s.success()));
        }
    }

    {
        let agent = ureq::AgentBuilder::new()
            .https_only(true)
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(60))
            .build();

        let rel: serde_json::Value = match agent
            .get("https://api.github.com/repos/MetaCubeX/mihomo/releases/latest")
            .set("User-Agent", "mihomo-lite")
            .call()
            .and_then(|r| r.into_json().map_err(|e| ureq::Error::from(std::io::Error::other(e))))
        {
            Ok(v) => v,
            Err(e) => {
                eprintln!("Не удалось получить последнюю версию mihomo с GitHub: {e}");
                return 1;
            }
        };

        let tag = rel
            .get("tag_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if tag.is_empty() {
            eprintln!("Не удалось определить тег релиза mihomo");
            return 1;
        }

        if paths.mihomo_bin.exists() {
            if let Ok(out) = Command::new(&paths.mihomo_bin).arg("-v").output() {
                let ver_out = String::from_utf8_lossy(&out.stdout);
                if ver_out.contains(tag) {
                    println!("У вас уже установлена последняя версия mihomo ({tag})");
                    return 0;
                }
            }
        }

        #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
        let asset_name = format!("mihomo-darwin-amd64-compatible-{tag}.gz");
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let asset_name = format!("mihomo-darwin-arm64-{tag}.gz");
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        let asset_name = format!("mihomo-linux-amd64-compatible-{tag}.gz");
        #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
        let asset_name = format!("mihomo-linux-arm64-{tag}.gz");
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        let asset_name = format!("mihomo-windows-amd64-compatible-{tag}.zip");
        #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
        let asset_name = format!("mihomo-windows-arm64-{tag}.zip");

        let asset_obj = rel
            .get("assets")
            .and_then(|a| a.as_array())
            .and_then(|arr| {
                arr.iter()
                    .find(|item| item.get("name").and_then(|n| n.as_str()) == Some(&asset_name))
            });

        let dl_url = asset_obj
            .and_then(|a| a.get("browser_download_url").and_then(|u| u.as_str()))
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                format!("https://github.com/MetaCubeX/mihomo/releases/download/{tag}/{asset_name}")
            });

        println!("Скачиваю mihomo {tag} ({asset_name})...");
        let Some(expected) = asset_obj.and_then(|a| a["digest"].as_str())
            .and_then(|d| d.strip_prefix("sha256:")) else {
            eprintln!("Нет SHA-256 для {asset_name}");
            return 1;
        };
        let resp = match agent.get(&dl_url).set("User-Agent", "mihomo-lite").call() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("Ошибка скачивания {dl_url}: {e}");
                return 1;
            }
        };
        let mut bytes = Vec::new();
        if let Err(e) = resp.into_reader().read_to_end(&mut bytes) {
            eprintln!("Ошибка чтения архива: {e}");
            return 1;
        }
        if let Err(e) = verify_sha256(&bytes, expected) {
            eprintln!("{asset_name}: {e}");
            return 1;
        }
        let work = match crate::paths::PrivateDir::new(&env::temp_dir()) {
            Ok(dir) => dir,
            Err(e) => {
                eprintln!("Ошибка временного каталога: {e}");
                return 1;
            }
        };
        let tmp_archive = work.0.join(if cfg!(windows) { "core.zip" } else { "core.gz" });
        if let Err(e) = fs::write(&tmp_archive, &bytes) {
            eprintln!("Ошибка сохранения архива: {e}");
            return 1;
        }

        #[cfg(unix)]
        let candidate = {
            let tmp_bin = work.0.join("mihomo.new");
            let output = match fs::File::create(&tmp_bin) {
                Ok(file) => file,
                Err(e) => {
                    eprintln!("Не удалось создать файл ядра: {e}");
                    return 1;
                }
            };
            let gz_ok = Command::new("gzip")
                .args(["-dc"])
                .arg(&tmp_archive)
                .stdout(output)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            let _ = fs::remove_file(&tmp_archive);
            use std::os::unix::fs::PermissionsExt;
            if !gz_ok || fs::set_permissions(&tmp_bin, fs::Permissions::from_mode(0o755)).is_err() {
                eprintln!("Ошибка распаковки {asset_name}");
                let _ = fs::remove_file(&tmp_bin);
                return 1;
            }
            let valid = Command::new(&tmp_bin)
                .arg("-v")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !valid {
                eprintln!("Ошибка: скачанный mihomo не прошёл проверку -v");
                let _ = fs::remove_file(&tmp_bin);
                return 1;
            }
            tmp_bin
        };

        #[cfg(target_os = "windows")]
        let candidate = {
            let tmp_dir = work.0.join("unpacked");
            let ps_extract = format!(
                "Expand-Archive -Path '{}' -DestinationPath '{}' -Force",
                tmp_archive.to_string_lossy().replace('\'', "''"),
                tmp_dir.to_string_lossy().replace('\'', "''")
            );
            let ok_zip = hidden("powershell.exe")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_extract])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            let _ = fs::remove_file(&tmp_archive);
            if !ok_zip {
                eprintln!("Ошибка распаковки {asset_name}");
                return 1;
            }
            let exe_src = fs::read_dir(&tmp_dir)
                .ok()
                .and_then(|entries| {
                    entries
                        .filter_map(|e| e.ok())
                        .map(|e| e.path())
                        .find(|p| p.extension().and_then(|s| s.to_str()) == Some("exe"))
                });
            let Some(exe_src) = exe_src else {
                eprintln!("Не найден .exe в архиве");
                let _ = fs::remove_dir_all(&tmp_dir);
                return 1;
            };
            let valid = Command::new(&exe_src)
                .arg("-v")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !valid {
                eprintln!("Ошибка: скачанный mihomo.exe не прошёл проверку");
                let _ = fs::remove_dir_all(&tmp_dir);
                return 1;
            }
            exe_src
        };

        if let Err(e) = switch_core(paths, &candidate, work) {
            eprintln!("{e}");
            return 1;
        }
        println!("mihomo обновлён до {tag}");
        0
    }
}

pub fn cmd_upgrade(paths: &Paths, target: &str) -> i32 {
    let mode = if target.is_empty() { "all" } else { target };
    match mode {
        "client" => match upgrade_client(paths) {
            Ok(_) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        "core" => upgrade_core(paths),
        "all" => {
            let mut rc = 0;
            if let Err(e) = upgrade_client(paths) {
                eprintln!("{e}");
                rc = 1;
            }
            if upgrade_core(paths) != 0 {
                rc = 1;
            }
            rc
        }
        _ => {
            eprintln!("Использование: vpn upgrade [client|core]");
            1
        }
    }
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
    use super::*;

    #[test]
    fn failed_client_install_restores_original() {
        let work = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
        let exe = work.0.join("vpn.exe");
        fs::write(&exe, b"old").unwrap();
        assert!(replace_client(&exe, &work.0.join("missing")).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"old");
    }

    #[test]
    fn checksums_require_exact_asset_and_intact_bytes() {
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let sums = format!("bad  vpn.exe\n{hash}  vpn\n");
        assert!(verify_sha256(b"abc", client_hash(&sums, "vpn").unwrap()).is_ok());
        assert!(verify_sha256(b"abd", hash).is_err());
        assert!(verify_sha256(b"abc", "").is_err());
        assert!(client_hash(&sums, "other").is_err());
        assert!(client_hash(&sums.repeat(2), "vpn").is_err());
    }

    #[test]
    fn hidden_tray_startup_quotes_path() {
        let cmd = tray_startup_command(r"C:\Мой VPN\vpn-launcher.exe", r"C:\O'Brien & Co\vpn.exe");
        assert_eq!(cmd, r#""C:\Мой VPN\vpn-launcher.exe" tray "C:\O'Brien & Co\vpn.exe""#);
    }

    #[cfg(windows)]
    #[test]
    fn embedded_launcher_uses_gui_subsystem() {
        let temp = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
        let paths = Paths { cfg_dir: temp.0.clone(), mihomo_bin: PathBuf::new() };
        let launcher = install_launcher(&paths).unwrap();
        let pe = fs::read(&launcher).unwrap();
        let header = u32::from_le_bytes(pe[60..64].try_into().unwrap()) as usize;
        assert_eq!(&pe[header + 92..header + 94], &2u16.to_le_bytes());
        assert!(!Command::new(launcher).status().unwrap().success());
    }

    #[test]
    fn test_version_compare() {
        assert!(is_version_greater("1.0.1", "1.0.0"));
        assert!(is_version_greater("1.2.0", "1.1.9"));
        assert!(is_version_greater("v2.0.0", "1.9.9"));
        assert!(!is_version_greater("1.0.0", "1.0.0"));
        assert!(!is_version_greater("0.9.9", "1.0.0"));
    }
}
