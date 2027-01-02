mod autoupdate;
pub(crate) mod core_switch;
mod diagnostics;
pub(crate) mod panel;
mod tray_process;
mod update_check;
mod upgrade;

pub use autoupdate::cmd_autoupdate;
pub(crate) use autoupdate::update_hours;
pub use diagnostics::{cmd_doctor, cmd_status};
pub use tray_process::cmd_tray;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use tray_process::{set_tray_mode, tray_mode};
#[cfg(any(not(target_os = "linux"), feature = "linux-tray"))]
use tray_process::stop_tray;
pub use update_check::cmd_update_check;
#[cfg(any(target_os = "macos", windows, feature = "linux-tray"))]
pub use update_check::{
    check_client_update, is_update_check_enabled, is_version_greater, read_update_state,
    set_update_check_enabled,
};
pub use upgrade::cmd_upgrade;
#[cfg(windows)]
pub(crate) use upgrade::meowz::apply_pending_locked;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use upgrade::meowz::{checked_install, pending_meowz};
#[cfg(any(target_os = "macos", windows, feature = "linux-tray"))]
pub(crate) use upgrade::install_release_meowz;

#[cfg(windows)]
use crate::windows::hidden;
use std::env;
#[cfg(unix)]
use std::fs;
use std::io::{self, Write};
#[cfg(unix)]
use std::path::PathBuf;
use std::process::Command;
#[cfg(not(target_os = "macos"))]
use std::process::Stdio;
use std::time::Duration;

use crate::api::{get_secret, API_BASE};
use crate::config::update_cfg;
use crate::core::Core;
#[cfg(target_os = "macos")]
use crate::paths::write_utf8_file;
use crate::paths::Paths;

pub fn show_help() {
    println!(
        r#"Breeze
Использование: vpn <команда>

Основные команды:
  on [--no-update]            Обновить подписку и запустить VPN (mihomo TUN)
  off                         Остановить VPN
  restart                     Перезапустить VPN (сброс памяти)
  status [--ping]             Статус и память. --ping измеряет задержку активного узла
  core [mihomo|breeze]         Показать или выбрать ядро (Breeze Core экспериментально на Linux, macOS и Windows amd64/ARM64 с smart-ru-lite, на macOS и Windows также smart-ru, custom и provider)
  add <URL>                   Добавить или заменить HTTPS-ссылку подписки
  update                      Обновить подписку и перезагрузить конфиг
  ui                          Открыть панель Breeze с маршрутами и правилами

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
  update-check [on|off|status]         Автопроверка обновлений клиента при запуске VPN или трея
  tray mode [native|tweed]             Интерфейс трея (macOS, Windows)
  tray [on|off|status|autostart]       Иконка в системном трее / Menu Bar
  upgrade [client|core]                Обновить клиент (включая установленный Breeze Core на macOS и Windows) или ядро
  upgrade breeze                        Установить Breeze Core из релиза клиента (Linux: официальный)
  upgrade breeze <файл|HTTPS-URL> <SHA256>  Установить или заменить Breeze Core
  uninstall                            Удалить задачи, конфиги и автозапуск
  completions <zsh|bash|powershell>    Вывести скрипт автодополнения
  --version                            Показать версию клиента
  help                                 Показать эту справку"#,
        max_hours = autoupdate::MAX_HOURS
    );
    #[cfg(windows)]
    println!("  service [install|remove|status]      Служба VPN для Windows");
}

pub fn is_mihomo_running() -> bool {
    is_core_running(Core::Mihomo)
}

fn is_core_running(core: Core) -> bool {
    #[cfg(target_os = "macos")]
    {
        // The lifecycle test supplies a fake process table alongside its sudo stub.
        #[cfg(debug_assertions)]
        if env::var_os("MIHOMO_TEST_PGREP").is_some() {
            return Command::new("pgrep")
                .args(["-x", core.name()])
                .status()
                .is_ok_and(|s| s.success());
        }
        core_switch::process(core).unwrap_or(true)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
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

fn web_ui_url(secret: &str) -> String {
    let mut url = format!("{API_BASE}/ui/");
    if !secret.is_empty() {
        let encoded = crate::api::percent_encode(secret);
        url.push_str(&format!("#/setup?hostname=127.0.0.1&port=9090&secret={encoded}&http=true"));
    }
    url
}

#[test]
fn dashboard_routes_and_fragments() {
    assert_eq!(web_ui_url(""), "http://127.0.0.1:9090/ui/");
    assert!(web_ui_url("a&b").ends_with("/ui/#/setup?hostname=127.0.0.1&port=9090&secret=a%26b&http=true"));
}

pub fn open_web_ui(paths: &Paths) -> i32 {
    match panel::start(paths) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Не удалось открыть Breeze ({e}), открываю панель ядра");
            launch_ui(&web_ui_url(&get_secret(paths)))
        }
    }
}

fn launch_ui(url: &str) -> i32 {
    #[cfg(target_os = "macos")]
    if !Command::new("open").arg(url).status().is_ok_and(|s| s.success()) {
        return 1;
    }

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
fn mac_can_start_mihomo() -> Result<(), String> {
    if is_core_running(Core::MeowZ) {
        return Err("Breeze Core уже запущен. Остановите его перед запуском mihomo.".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn mac_admin_status(cmd: &mut Command) -> std::io::Result<std::process::ExitStatus> {
    if std::env::args().nth(1).as_deref() != Some("tray") {
        return cmd.status();
    }
    mac_tray_admin_status(cmd)
}

#[cfg(target_os = "macos")]
fn mac_tray_admin_status(cmd: &Command) -> std::io::Result<std::process::ExitStatus> {
    // Preserve passwordless service rules. Never prompt on the tray's inherited tty.
    let output = Command::new("/usr/bin/sudo")
        .env("LC_ALL", "C")
        .arg("-n")
        .args(cmd.get_args())
        .output()?;
    if output.status.success() || !String::from_utf8_lossy(&output.stderr)
        .contains("sudo: a password is required")
    {
        return Ok(output.status);
    }
    let mut args = cmd.get_args();
    let mut prompt = Command::new("/usr/bin/osascript");
    prompt.args(["-e", r#"on run argv
    set cmd to ""
    repeat with part in argv
        set cmd to cmd & " " & quoted form of (contents of part)
    end repeat
    do shell script cmd with administrator privileges
end run"#]);
    if let Some(program) = args.next() {
        if program == "brew" {
            let brew = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
                .into_iter().find(|p| std::path::Path::new(p).is_file())
                .ok_or(std::io::ErrorKind::NotFound)?;
            prompt.arg(brew);
        } else {
            prompt.arg(program);
        }
    }
    prompt.args(args).stdin(std::process::Stdio::null()).status()
}

#[cfg(target_os = "macos")]
fn mac_mihomo_service(start: bool, paths: &Paths) -> bool {
    if start {
        if let Err(e) = mac_can_start_mihomo() {
            eprintln!("{e}");
            return false;
        }
    }
    let binary = Core::Mihomo.binary(paths);
    // Debug lifecycle tests provide a stub via PATH.
    let sudo = if cfg!(debug_assertions) { "sudo" } else { "/usr/bin/sudo" };
    let mut cmd = Command::new(sudo);
    if binary == std::path::Path::new(crate::paths::MAC_CORE) {
        if start {
            let bootstrap = || mac_admin_status(Command::new(sudo)
                .args(["/bin/launchctl", "bootstrap", "system", MAC_SERVICE]))
                .is_ok_and(|s| s.success());
            // A registered job may still be waiting for internet at boot.
            return bootstrap() || is_mihomo_running()
                || (mac_mihomo_service(false, paths) && bootstrap());
        } else {
            cmd.args(["/bin/launchctl", "bootout", "system/io.mihomo-lite.core"]);
        }
    } else {
        cmd.args(["brew", "services", if start { "start" } else { "stop" }, "mihomo"]);
        if start {
            if let Some(dir) = brew_plist(&binary) {
                cmd.arg(format!("--file={}", dir.0.join("sh.brew.mihomo.plist").display()));
                return mac_admin_status(&mut cmd).is_ok_and(|s| s.success());
            }
        }
    }
    mac_admin_status(&mut cmd).is_ok_and(|s| s.success())
}

#[derive(Debug)]
pub(crate) enum LifecycleError {
    MihomoService(String),
    Other(String),
}

impl From<String> for LifecycleError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

fn exit_code(result: Result<(), LifecycleError>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(LifecycleError::MihomoService(message) | LifecycleError::Other(message)) => {
            eprintln!("{message}");
            1
        }
    }
}

#[cfg(unix)]
fn unix_lifecycle<T>(
    paths: &Paths,
    action: impl FnOnce() -> Result<T, String>,
    success: &str,
) -> Option<Result<T, LifecycleError>> {
    let result = match core_switch::managed(paths) {
        Ok(Core::Mihomo) => return None,
        Ok(Core::MeowZ) => action(),
        Err(e) => Err(e),
    };
    Some(result.inspect(|_| println!("{success}")).map_err(Into::into))
}

pub fn cmd_on(paths: &Paths, no_update: bool) -> i32 {
    exit_code(start_with_feedback(paths, no_update).map(|started| {
        if started {
            update_check::check_on_start(paths);
        }
    }))
}

// True only for a new start. The tray reports readiness before checking for updates.
pub(crate) fn start_with_feedback(paths: &Paths, no_update: bool) -> Result<bool, LifecycleError> {
    #[cfg(unix)]
    if let Some(result) = unix_lifecycle(
        paths, || core_switch::start_meowz(paths, false, no_update), "VPN включён (Breeze Core)",
    ) {
        return result;
    }

    #[cfg(target_os = "linux")]
    if is_core_running(Core::MeowZ) {
        return Err(LifecycleError::Other("Breeze Core уже запущен. Проверьте vpn core.".into()));
    }
    #[cfg(windows)]
    if managed_core_running(paths)? {
        crate::api::check_tun(paths)?;
        println!("VPN уже включён");
        return Ok(false);
    }

    #[cfg(target_os = "macos")]
    if is_mihomo_running() {
        crate::api::check_tun(paths)?;
        println!("VPN уже включён");
        return Ok(false);
    }

    #[cfg(target_os = "macos")]
    mac_can_start_mihomo()?;

    if !no_update && paths.subscription_url().exists() {
        if let Err(e) = update_cfg(paths) {
            if paths.config_yaml().exists() {
                eprintln!("Предупреждение: не удалось обновить подписку ({e}). Запускаю текущий конфиг.");
            } else {
                return Err(e.into());
            }
        }
    }

    if !paths.config_yaml().exists() {
        return Err(format!(
            "Конфиг не найден ({}). Сначала добавьте подписку: vpn add <URL>",
            paths.config_yaml().display()
        ).into());
    }

    #[cfg(unix)]
    let _lock = crate::config::update_lock(paths)?;
    #[cfg(unix)]
    let tun = crate::config::prepare_start_profile(paths, Core::Mihomo)?;

    #[cfg(target_os = "macos")]
    {
        if is_mihomo_running() {
            crate::api::check_tun(paths)?;
            println!("VPN уже включён");
            return Ok(false);
        }
        if !mac_mihomo_service(true, paths) {
            return Err(LifecycleError::MihomoService("Не удалось запустить службу mihomo".into()));
        }
    }

    #[cfg(target_os = "linux")]
    {
        let already_running = is_mihomo_running();
        core_switch::linux_backend::control_mihomo_locked(paths, "start")?;
        if already_running {
            crate::api::check_tun(paths)?;
            return Ok(false);
        }
    }

    #[cfg(unix)]
    if tun {
        crate::api::wait_for_tun(paths)?;
        println!("VPN включён (mihomo TUN)");
    } else {
        println!("Служба mihomo запущена. Работа TUN не подтверждена.");
    }

    #[cfg(windows)]
    {
        core_switch::windows_lifecycle(paths, true)?;
        println!("Ядро запущено");
    }
    Ok(true)
}

pub fn cmd_off(_paths: &Paths) -> i32 {
    #[cfg(unix)]
    if let Some(result) = unix_lifecycle(_paths, || core_switch::stop_meowz(_paths), "VPN выключен") {
        return exit_code(result);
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
        let result = crate::config::update_lock(_paths).and_then(|_lock| {
            core_switch::linux_backend::control_mihomo_locked(_paths, "stop")
        });
        if let Err(e) = result {
            eprintln!("{e}");
            return 1;
        }
        println!("VPN выключен");
        0
    }

    #[cfg(windows)]
    exit_code(core_switch::windows_lifecycle(_paths, false).map(|()| println!("VPN выключен")))
}

pub fn cmd_restart(paths: &Paths) -> i32 {
    #[cfg(unix)]
    if let Some(result) = unix_lifecycle(
        paths,
        || core_switch::start_meowz(paths, true, true).map(|_| ()),
        "VPN перезапущен (Breeze Core)",
    ) {
        if result.is_ok() {
            update_check::check_on_start(paths);
        }
        return exit_code(result);
    }

    // Don't tear down a working session if the saved profile cannot start.
    let preflight = crate::config::update_lock(paths).and_then(|_lock| {
        crate::config::prepare_start_profile(paths, core_switch::managed(paths)?)
    });
    if let Err(error) = preflight {
        eprintln!("{error}");
        return 1;
    }
    if cmd_off(paths) != 0 {
        return 1;
    }
    std::thread::sleep(Duration::from_millis(500));
    cmd_on(paths, true)
}

pub fn managed_core_running(paths: &Paths) -> Result<bool, String> {
    let info = core_switch::CoreInfo::read(paths);
    let observed = core_switch::observed(paths)?;
    info.running(observed).map(|core| core.is_some())
}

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
            eprintln!("Сначала отключите автозапуск Breeze Core");
            return 1;
        }
        if paths.mihomo_bin == std::path::Path::new(crate::paths::MAC_CORE) {
            let result = match sub {
                "on" => core_switch::set_mac_autostart(Core::Mihomo, true),
                "off" => {
                    let sudo = if cfg!(debug_assertions) { "sudo" } else { "/usr/bin/sudo" };
                    return i32::from(!Command::new(sudo)
                        .args(["/bin/rm", "-f", MAC_AUTOSTART])
                        .status().is_ok_and(|s| s.success()));
                }
                "status" => {
                    let enabled = std::path::Path::new(MAC_AUTOSTART).exists();
                    println!("Автозапуск VPN: {}", if enabled { "включён" } else { "выключен" });
                    return 0;
                }
                _ => return 1,
            };
            return match result {
                Ok(()) => 0,
                Err(error) => {
                    eprintln!("{error}");
                    1
                }
            };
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
    match core_switch::linux_backend::autostart(paths, sub) {
        Ok(()) => 0,
        Err(e) => { eprintln!("{e}"); 1 }
    }

    #[cfg(windows)]
    match core_switch::windows_backend::autostart(paths, sub) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn macos_launch_agent_path(name: &str) -> PathBuf {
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
        for unit in ["/etc/systemd/system/mihomo.service", "/etc/systemd/system/mihomo-lite-meowz.service"] {
            if !std::path::Path::new(unit).try_exists()? ||
                !fs::read_to_string(unit)?.lines().any(|line| line == "# Installed by mihomo-lite") {
                continue;
            }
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
    #[cfg(target_os = "linux")]
    if matches!(core_switch::managed(paths), Ok(Core::MeowZ)) {
        if let Err(e) = core_switch::linux_backend::check_home(paths) {
            eprintln!("{e}");
            return 1;
        }
    }
    #[cfg(target_os = "macos")]
    if let Err(e) = core_switch::check_uninstall(paths) {
        eprintln!("{e}");
        return 1;
    }

    print!(
        "Удалить Breeze (автозапуск и конфиги в {})? [y/N]: ",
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
    #[cfg(all(target_os = "linux", not(feature = "linux-tray")))]
    let tray = 0;
    #[cfg(any(not(target_os = "linux"), feature = "linux-tray"))]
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
    {
        const VPN_SUDOERS: &str = "/private/etc/sudoers.d/mihomo-lite-vpn";
        if std::path::Path::new(VPN_SUDOERS).exists()
            && !Command::new("/usr/bin/sudo")
                .args(["/bin/rm", "-f", VPN_SUDOERS,
                    "/Library/PrivilegedHelperTools/mihomo-lite/move-startup"])
                .status()
                .is_ok_and(|s| s.success())
        {
            eprintln!("Не удалось удалить правило sudo для VPN");
            return 1;
        }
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
        if let Err(e) = core_switch::windows_backend::remove_service(paths) {
            eprintln!("{e}");
            return 1;
        }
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
                foreach ($filename in 'Breeze.lnk', 'mihomo-lite.lnk') {
                    $link = Join-Path ([Environment]::GetFolderPath('Programs')) $filename
                    if (Test-Path -LiteralPath $link) {
                        $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
                        if ($shortcut.TargetPath -eq (Join-Path $dir 'vpn-launcher.exe')) {
                            Remove-Item -LiteralPath $link -Force
                        }
                    }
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
                Write-Host 'Breeze удалён.'
            } catch {
                Write-Error "Не удалось удалить Breeze: $_"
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
            eprintln!("Не удалось запустить удаление Breeze: {e}");
            return 1;
        }
        println!("Удаление Breeze завершится после выхода vpn.");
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
        println!("Breeze удалён.");
    }
    0
}
