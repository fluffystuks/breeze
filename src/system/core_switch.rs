//! Core handover. The original mihomo profile is never replaced.
mod reload;
mod startup;
#[cfg(target_os = "macos")]
pub(crate) use startup::{internet_ready, set_mac as set_mac_autostart};
use startup::Startup;
mod validation;
#[cfg(any(windows, test))]
mod windows_process;

pub(crate) use reload::{check_provider_session, prepare_startup_update, update_profile};
use validation::prepare;
pub(crate) use validation::preview;
pub(super) use validation::validate;

use crate::api::{api_get, api_request, percent_encode, wait_for_api};
use crate::config::{meowz, save_config, update_lock};
use crate::core::Core;
use crate::paths::{Paths, PrivateDir};
use crate::presets::get_preset;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;
#[cfg(any(target_os = "macos", test))]
use std::process::Stdio;
use std::time::Duration;

type Result<T> = std::result::Result<T, String>;
type Groups = BTreeMap<String, Option<String>>;
#[cfg(target_os = "macos")]
const PLIST: &str = "/Library/PrivilegedHelperTools/mihomo-lite/meowz.plist";
#[cfg(target_os = "macos")]
const AUTOSTART: &str = "/Library/LaunchDaemons/io.mihomo-lite.meowz.plist";
#[cfg(target_os = "macos")]
const JOB: &str = "system/io.mihomo-lite.meowz";

#[cfg(feature = "macos-host-smoke")]
const SMOKE_HOME: &str = "/Library/PrivilegedHelperTools/io.mihomo-lite.meowz-client-test";

#[cfg(target_os = "macos")]
pub(crate) fn smoke_profile(_paths: &Paths) -> bool {
    #[cfg(feature = "macos-host-smoke")]
    return _paths.cfg_dir == Path::new(SMOKE_HOME).join("profile");
    #[cfg(not(feature = "macos-host-smoke"))]
    false
}

#[cfg(target_os = "macos")]
pub(crate) fn smoke_binary(_paths: &Paths) -> Option<std::path::PathBuf> {
    #[cfg(feature = "macos-host-smoke")]
    if smoke_profile(_paths) {
        return Some(Path::new(SMOKE_HOME).join("meowz"));
    }
    None
}

#[cfg(target_os = "macos")]
fn runtime_service(paths: &Paths) -> Result<(&'static str, &'static str)> {
    #[cfg(feature = "macos-host-smoke")]
    if smoke_binary(paths).is_some() {
        return Ok((
            "/Library/PrivilegedHelperTools/io.mihomo-lite.meowz-client-test/service.plist",
            "system/io.mihomo-lite.meowz-client-test",
        ));
    }
    require_service_home(paths)?;
    Ok((PLIST, JOB))
}

#[cfg(feature = "macos-host-smoke")]
const SMOKE_MIHOMO_PLIST: &str =
    "/Library/PrivilegedHelperTools/io.mihomo-lite.meowz-client-test/mihomo.plist";
#[cfg(feature = "macos-host-smoke")]
const SMOKE_MIHOMO_JOB: &str = "system/io.mihomo-lite.meowz-client-test.mihomo";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CoreInfo {
    pub managed: Result<Core>,
    pub preferred: Result<Core>,
    pub installed: bool,
}

impl CoreInfo {
    pub fn read(paths: &Paths) -> Self {
        Self {
            managed: managed(paths),
            preferred: Core::preference(paths).map_err(|e| e.to_string()),
            installed: Core::MeowZ.binary(paths).is_file(),
        }
    }

    pub fn running(&self, observed: Option<Core>) -> Result<Option<Core>> {
        let expected = self.managed.clone()?;
        if let Some(core) = observed {
            if core != expected {
                return Err(format!(
                    "Обнаружен процесс {}. Клиент настроен на {}.",
                    core.name(),
                    expected.name()
                ));
            }
        }
        Ok(observed)
    }

    pub fn summary(&self) -> String {
        let name = |value: &Result<Core>| {
            value
                .as_ref()
                .map(|core| core.display_name())
                .unwrap_or("ошибка чтения")
        };
        format!(
            "Ядро клиента: {} | Предпочтение: {}",
            name(&self.managed),
            name(&self.preferred)
        )
    }
}

pub(crate) fn managed(paths: &Paths) -> Result<Core> {
    match fs::read_to_string(paths.cfg_dir.join("managed-core.txt")) {
        Ok(s) => Core::parse(s.trim()).ok_or_else(|| "Некорректный managed-core.txt".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Core::Mihomo),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(target_os = "macos")]
fn disposable_vm_trial() -> bool {
    cfg!(feature = "macos-vm-handover")
        && std::env::var("MIHOMO_VM_HANDOVER").as_deref() == Ok("disposable")
        && Command::new("/usr/sbin/sysctl")
            .args(["-n", "hw.model"])
            .output()
            .is_ok_and(|output| output.status.success() && output.stdout.starts_with(b"VirtualMac"))
}

const WINDOWS_MEOWZ: bool = cfg!(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")));
const FULL_SMART_RU: bool = cfg!(target_os = "macos") || WINDOWS_MEOWZ;

pub(crate) const MEOWZ_PRESETS: &str = if FULL_SMART_RU {
    "smart-ru-lite, smart-ru, custom, provider"
} else {
    "smart-ru-lite"
};

// Explicit selection enables a trial. TUN parity is still open.
fn tun_enabled(paths: &Paths, preset: &str) -> bool {
    #[cfg(target_os = "macos")]
    if smoke_profile(paths) || disposable_vm_trial() {
        return true;
    }
    let _ = paths;
    match preset {
        "smart-ru-lite" => cfg!(unix) || WINDOWS_MEOWZ,
        "smart-ru" | "custom" | "provider" => FULL_SMART_RU,
        _ => false,
    }
}

#[cfg(target_os = "macos")]
pub(super) fn require_service_home(paths: &Paths) -> Result<()> {
    let service_home = if Path::new("/opt/homebrew").is_dir() {
        "/opt/homebrew/etc/mihomo"
    } else {
        "/usr/local/etc/mihomo"
    };
    if paths.cfg_dir != Path::new(service_home) {
        return Err("Каталог профиля не соответствует системной службе".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn meowz_autostart() -> bool {
    Path::new(AUTOSTART).exists()
}

#[cfg(target_os = "macos")]
pub(crate) fn mihomo_autostart() -> bool {
    Path::new(super::MAC_AUTOSTART).exists() || brew_autostart()
}

#[cfg(target_os = "macos")]
fn brew_autostart() -> bool {
    if [
        "/Library/LaunchDaemons/sh.brew.mihomo.plist",
        "/Library/LaunchDaemons/homebrew.mxcl.mihomo.plist",
    ]
    .iter()
    .any(|p| Path::new(p).exists())
    {
        return true;
    }
    std::env::home_dir().is_some_and(|home| {
        ["sh.brew.mihomo.plist", "homebrew.mxcl.mihomo.plist"]
            .iter()
            .any(|name| home.join("Library/LaunchAgents").join(name).exists())
    })
}

#[cfg(target_os = "macos")]
pub(crate) fn configure_autostart(paths: &Paths, action: &str) -> Result<()> {
    require_service_home(paths)?;
    let _lock = update_lock(paths)?;
    if managed(paths)? != Core::MeowZ {
        return Err("Ядро изменилось. Повторите команду.".into());
    }
    match action {
        "status" => {
            println!(
                "Автозапуск Breeze Core: {}",
                if meowz_autostart() {
                    "включён"
                } else {
                    "выключен"
                }
            );
            Ok(())
        }
        "off" => remove_system_files(&[AUTOSTART]),
        "on" => {
            if mihomo_autostart() {
                return Err("Сначала отключите автозапуск mihomo".into());
            }
            if !Core::MeowZ.binary(paths).is_file()
                || !Path::new(PLIST).is_file()
                || !paths.cfg_dir.join("meowz/config.yaml").is_file()
            {
                return Err("Не найдены установленное ядро, служба или конфигурация Breeze Core".into());
            }
            crate::config::prepare_start_profile(paths, Core::MeowZ)?;
            startup::set_mac(Core::MeowZ, true)
        }
        _ => Err("Использование: vpn autostart <on|off|status>".into()),
    }
}

#[cfg(target_os = "macos")]
fn remove_system_files(files: &[&str]) -> Result<()> {
    let status = super::mac_admin_status(Command::new("/usr/bin/sudo")
        .args(["/bin/rm", "-f"])
        .args(files))
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Не удалось удалить системные файлы службы".into())
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn check_uninstall(paths: &Paths) -> Result<()> {
    if managed(paths)? == Core::MeowZ
        || Path::new(PLIST).exists()
        || Core::MeowZ.binary(paths).exists()
        || meowz_autostart()
    {
        require_service_home(paths)?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn uninstall_helper(paths: &Paths) -> Result<()> {
    check_uninstall(paths)?;
    let binary = Core::MeowZ.binary(paths);
    if !Path::new(PLIST).exists() && !binary.exists() && !meowz_autostart() {
        return Ok(());
    }
    let _lock = update_lock(paths)?;
    PlatformService(paths).stop(Core::MeowZ)?;
    remove_system_files(&[
        AUTOSTART,
        "/Library/PrivilegedHelperTools/mihomo-lite/meowz.previous",
        PLIST,
        binary.to_str().ok_or("Некорректный путь Breeze Core")?,
    ])
}

#[cfg(unix)]
pub(crate) fn start_meowz(paths: &Paths, restart: bool, cached: bool) -> Result<bool> {
    let began = std::time::Instant::now();
    let _lock = if restart {
        update_lock(paths)?
    } else {
        crate::config::prepare_meowz_start(paths, cached)?
    };
    let prepared = began.elapsed();
    if managed(paths)? != Core::MeowZ {
        return Err("Ядро изменилось. Повторите команду.".into());
    }
    if !tun_enabled(paths, &get_preset(paths)) {
        return Err("Запуск Breeze Core через TUN пока недоступен для этого профиля.".into());
    }
    fs::metadata(paths.config_yaml()).map_err(|e| format!("config.yaml: {e}"))?;
    #[cfg(target_os = "macos")]
    runtime_service(paths)?;
    #[cfg(target_os = "linux")]
    linux_backend::check_home(paths)?;
    let mut service = PlatformService(paths);
    let groups = match service.running()? {
        Some(Core::Mihomo) => return Err("mihomo ещё запущен".into()),
        Some(Core::MeowZ) if !restart => {
            crate::api::check_tun(paths)?;
            return Ok(false);
        }
        Some(Core::MeowZ) => {
            crate::config::prepare_start_profile(paths, Core::MeowZ)?;
            let groups = service.groups()?;
            service.stop(Core::MeowZ)?;
            groups
        }
        None => Groups::new(),
    };
    let launch = std::time::Instant::now();
    let result = start_checked(&mut service, Core::MeowZ, &groups);
    if !restart {
        let _ = crate::paths::write_utf8_file(
            &paths.cfg_dir.join("breeze-start.log"),
            &format!(
                "cached={cached} prepare_ms={} launch_ms={} total_ms={} success={}\n",
                prepared.as_millis(), launch.elapsed().as_millis(), began.elapsed().as_millis(),
                result.is_ok()
            ),
        );
    }
    if let Err(cause) = result {
        return match service.stop(Core::MeowZ) {
            Ok(()) => Err(cause),
            Err(error) => Err(format!("{cause}. Не удалось остановить Breeze Core: {error}")),
        };
    }
    Ok(true)
}

#[cfg(unix)]
pub(crate) fn stop_meowz(paths: &Paths) -> Result<()> {
    let _lock = update_lock(paths)?;
    if managed(paths)? != Core::MeowZ {
        return Err("Ядро изменилось. Повторите команду.".into());
    }
    #[cfg(target_os = "macos")]
    runtime_service(paths)?;
    PlatformService(paths).stop(Core::MeowZ)
}

pub(crate) fn select(paths: &Paths, target: Core) -> Result<()> {
    paths.ensure_cfg_dir().map_err(|e| e.to_string())?;
    let _lock = update_lock(paths)?;
    let source = managed(paths)?;
    if source == target {
        return target.save_preference(paths).map_err(|e| e.to_string());
    }
    let profile = match fs::read_to_string(paths.config_yaml()) {
        Ok(yaml) => yaml,
        Err(e) if e.kind() == io::ErrorKind::NotFound && target == Core::MeowZ => {
            return target.save_preference(paths).map_err(|e| e.to_string());
        }
        Err(e) => return Err(format!("config.yaml: {e}")),
    };
    let mut service = PlatformService(paths);
    let candidate = if target == Core::MeowZ {
        let adapted = meowz::adapt_profile(paths, &profile)?;
        let binary = target.binary(paths);
        #[cfg(windows)]
        if tun_enabled(paths, &get_preset(paths)) {
            if !binary.try_exists().map_err(|e| e.to_string())? {
                windows_backend::install_meowz_locked(paths)?;
            }
            windows_backend::check_trial(paths)?;
        }
        if !binary.is_file() {
            eprintln!("Breeze Core не установлен. Проверены только группы профиля.");
            return target.save_preference(paths).map_err(|e| e.to_string());
        }
        let (work, _) = prepare(paths, adapted, &binary, None, Duration::from_secs(15))?;
        if !tun_enabled(paths, &get_preset(paths)) {
            eprintln!("Пресеты для экспериментального запуска Breeze Core: {MEOWZ_PRESETS}.");
            return target.save_preference(paths).map_err(|e| e.to_string());
        }
        #[cfg(target_os = "macos")]
        let (plist, _) = runtime_service(paths)?;
        #[cfg(target_os = "macos")]
        if !Path::new(plist).is_file() {
            return Err("Не найден файл службы Breeze Core. Выполните vpn upgrade breeze.".into());
        }
        Some(work)
    } else {
        crate::config::prepare_start_profile(paths, Core::Mihomo)?;
        validate(
            &target.binary(paths),
            &paths.cfg_dir,
            Duration::from_secs(15),
        )?;
        None
    };
    #[cfg(target_os = "macos")]
    runtime_service(paths)?;
    #[cfg(target_os = "linux")]
    linux_backend::check_switch(paths, source)?;
    handover(paths, &mut service, source, target, candidate)
}

trait Service {
    fn startup_mode(&self, source: Core, target: Core) -> Result<Startup>;
    fn move_startup(&mut self, from: Core, to: Core, mode: Startup) -> Result<()>;
    fn running(&self) -> Result<Option<Core>>;
    fn stop(&mut self, core: Core) -> Result<()>;
    fn start(&mut self, core: Core) -> Result<()>;
    fn groups(&self) -> Result<Groups>;
    fn choose(&mut self, group: &str, node: &str) -> Result<()>;
}

#[cfg(any(windows, test))]
fn replace_running_files(
    service: &mut impl Service,
    work: PrivateDir,
    files: Vec<(std::path::PathBuf, std::path::PathBuf)>,
) -> Result<()> {
    let groups = service.groups()?;
    println!("Переподключаем Breeze Core…");
    service.stop(Core::MeowZ)?;
    let result = crate::config::commit_checked(work, files, || {
        if let Err(e) = start_checked(service, Core::MeowZ, &groups) {
            if service.running()? == Some(Core::MeowZ) {
                service.stop(Core::MeowZ).map_err(|r| format!("{e}. {r}"))?;
            }
            return Err(e);
        }
        Ok(())
    });
    match result {
        Ok(()) => (),
        Err(crate::config::CommitError::Incomplete(e)) => return Err(e),
        Err(crate::config::CommitError::Unchanged(e)) => {
            start_checked(service, Core::MeowZ, &groups)
                .map_err(|r| format!("{e}. Ошибка отката Breeze Core: {r}"))?;
            return Err(format!("{e}. Прежний Breeze Core восстановлен"));
        }
    }
    Ok(())
}

fn start_checked(service: &mut impl Service, core: Core, expected: &Groups) -> Result<()> {
    if service.running()?.is_some() {
        return Err("Предыдущее ядро ещё работает".into());
    }
    service.start(core)?;
    if service.running()? != Some(core) {
        return Err("Не подтверждён запуск ядра".into());
    }
    restore_groups(service, expected)
}

fn restore_groups(service: &mut impl Service, expected: &Groups) -> Result<()> {
    let current = service.groups()?;
    // A cold start still checks the catalogue, but has no selections to verify again.
    if expected.is_empty() {
        return Ok(());
    }
    for (name, selection) in expected {
        let found = current.get(name).ok_or("В новом ядре отсутствует группа")?;
        if found.is_some() != selection.is_some() {
            return Err("Изменился тип группы".into());
        }
        if found != selection {
            service.choose(name, selection.as_deref().ok_or("Изменился тип группы")?)?;
        }
    }
    let actual = service.groups()?;
    if expected.iter().any(|(k, v)| actual.get(k) != Some(v)) {
        return Err("Не подтверждены процесс или выбор групп".into());
    }
    Ok(())
}

fn handover(
    paths: &Paths,
    service: &mut impl Service,
    source: Core,
    target: Core,
    candidate: Option<PrivateDir>,
) -> Result<()> {
    let running = service.running()?;
    if running.is_some() && running != Some(source) {
        return Err("Запущено другое ядро".into());
    }
    let groups = running.map(|_| service.groups()).transpose()?;
    let home = paths.cfg_dir.join("meowz");
    let backup = paths.cfg_dir.join("meowz.previous");
    if candidate.is_some() && (backup.try_exists().map_err(|e| e.to_string())? || home.is_symlink())
    {
        return Err("Проверьте каталог Breeze Core и резервную копию до переключения".into());
    }
    if candidate.is_some() && home.exists() && !home.join(".managed-by-vpn").is_file() {
        return Err("Каталог meowz не принадлежит клиенту".into());
    }
    let startup = service.startup_mode(source, target)?;
    let mut transferring = false;
    let mut saved = false;
    let mut installed = false;
    let mut attempted = false;
    let result = (|| -> Result<()> {
        if let Some(work) = &candidate {
            if home.try_exists().map_err(|e| e.to_string())? {
                fs::rename(&home, &backup).map_err(|e| e.to_string())?;
                saved = true;
            }
            fs::rename(&work.0, &home).map_err(|e| e.to_string())?;
            installed = true;
        }
        if groups.is_some() {
            service.stop(source)?;
            if service.running()?.is_some() {
                return Err("Не подтверждена остановка предыдущего ядра".into());
            }
        }
        if startup != Startup::Off {
            // A backend may fail after removing the old registration.
            transferring = true;
            service.move_startup(source, target, startup)?;
        }
        if let Some(snapshot) = &groups {
            attempted = true;
            start_checked(service, target, snapshot)?;
        }
        let name = format!("{}\n", target.name());
        save_config(
            paths,
            vec![
                (paths.core_txt(), name.clone()),
                (paths.cfg_dir.join("managed-core.txt"), name),
            ],
        )
    })();
    if let Err(cause) = result {
        let restore_startup = if transferring {
            service.move_startup(target, source, startup)
        } else {
            Ok(())
        };
        let rollback = (|| -> Result<()> {
            if attempted {
                service.stop(target)?;
            }
            if installed {
                fs::rename(&home, &candidate.as_ref().unwrap().0).map_err(|e| e.to_string())?;
            }
            if saved {
                fs::rename(&backup, &home).map_err(|e| e.to_string())?;
            }
            if let Some(snapshot) = &groups {
                match service.running()? {
                    None => start_checked(service, source, snapshot)?,
                    Some(core) if core == source => {}
                    _ => return Err("Остался процесс другого ядра".into()),
                }
            }
            Ok(())
        })();
        if let Err(error) = restore_startup {
            let extra = rollback.err().map(|e| format!(". {e}")).unwrap_or_default();
            return Err(format!("{cause}. Откат не завершён: проверьте автозапуск ({error}){extra}"));
        }
        return match rollback {
            Ok(()) => Err(format!("{cause}. Прежнее состояние восстановлено")),
            Err(error) => Err(format!("{cause}. Откат не завершён: {error}")),
        };
    }
    if saved {
        // The rollback path must be free for the next handover even if a
        // root-owned runtime artifact prevents unprivileged deletion.
        let retired = PrivateDir::new(&paths.cfg_dir).and_then(|dir| {
            let previous = dir.0.join("meowz.previous");
            fs::rename(&backup, &previous)?;
            if let Err(error) = remove_retired(paths, &dir) {
                eprintln!("Не удалось удалить {}: {error}", previous.display());
            }
            Ok(())
        });
        if let Err(error) = retired {
            eprintln!("Не удалось освободить {}: {error}", backup.display());
        }
    }
    Ok(())
}

fn remove_retired(_paths: &Paths, dir: &PrivateDir) -> io::Result<()> {
    let previous = dir.0.join("meowz.previous");
    let result = fs::remove_dir_all(&previous);
    #[cfg(unix)]
    if result.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied) {
        repair_directory_modes(&previous);
        let retry = fs::remove_dir_all(&previous);
        // launchd may have created root-owned directories. Pin the private
        // working directory before sudo and never pass a user path to rm.
        #[cfg(target_os = "macos")]
        if retry.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied)
            && require_service_home(_paths).is_ok()
            && dir.0.parent() == Some(_paths.cfg_dir.as_path())
            && Command::new("/usr/bin/sudo")
                .current_dir(&dir.0)
                .args(["-n", "/bin/rm", "-rf", "./meowz.previous"])
                .status()?.success()
        {
            return Ok(());
        }
        return retry;
    }
    result
}

#[cfg(unix)]
fn repair_directory_modes(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if path.is_symlink() || !path.is_dir() {
        return;
    }
    if let Ok(dir) = fs::File::open(path) {
        let _ = dir.set_permissions(fs::Permissions::from_mode(0o700));
    }
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                repair_directory_modes(&entry.path());
            }
        }
    }
}

fn snapshot(data: &Value) -> Result<Groups> {
    let mut groups = Groups::new();
    for (name, proxy) in data["proxies"].as_object().ok_or("Нет списка групп")? {
        if name == "GLOBAL" || proxy.get("all").is_none() {
            continue;
        }
        let members = proxy["all"].as_array().ok_or("Некорректная группа API")?;
        if members.is_empty() {
            return Err("Пустая группа API".into());
        }
        let selection = if proxy["type"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("selector"))
        {
            let now = proxy["now"].as_str().ok_or("Нет выбранного участника")?;
            if !members.iter().any(|v| v == now) {
                return Err("Нет выбранной ноды".into());
            }
            Some(now.to_owned())
        } else {
            None
        };
        groups.insert(name.clone(), selection);
    }
    if groups.is_empty() {
        return Err("API не вернул группы".into());
    }
    Ok(groups)
}

struct PlatformService<'a>(&'a Paths);

pub(crate) fn observed(paths: &Paths) -> Result<Option<Core>> {
    PlatformService(paths).running()
}

#[cfg(windows)]
pub(crate) fn observed_process() -> Result<(Option<Core>, u32)> {
    windows_process::snapshot()
}

#[cfg(target_os = "macos")]
pub(crate) fn observed_process() -> Result<(Option<Core>, u32)> {
    let mut pid = 0;
    let core = snapshot_core(core_mask(&mut pid), || {
        let mihomo = pgrep(Core::Mihomo)?;
        let meowz = pgrep(Core::MeowZ)?;
        Ok(i32::from(mihomo) | (i32::from(meowz) << 1))
    })?;
    Ok((core, pid as u32))
}

#[cfg(target_os = "macos")]
fn snapshot_core(mask: i32, fallback: impl FnOnce() -> Result<i32>) -> Result<Option<Core>> {
    match if mask < 0 { fallback()? } else { mask } {
        0 => Ok(None),
        1 => Ok(Some(Core::Mihomo)),
        2 => Ok(Some(Core::MeowZ)),
        3 => Err("Обнаружены два ядра".into()),
        _ => Err("Не удалось проверить процессы".into()),
    }
}

#[cfg(target_os = "macos")]
fn core_mask(pid: &mut i32) -> i32 {
    extern "C" {
        fn ml_core_mask(pid: *mut i32) -> std::ffi::c_int;
    }
    // SAFETY: the C helper owns and frees the snapshot.
    unsafe { ml_core_mask(pid) }
}

#[cfg(target_os = "macos")]
pub(super) fn process(core: Core) -> Result<bool> {
    let mask = core_mask(&mut 0);
    if mask < 0 {
        return pgrep(core);
    }
    let bit = if core == Core::Mihomo { 1 } else { 2 };
    Ok(mask & bit != 0)
}

#[cfg(target_os = "macos")]
fn pgrep(core: Core) -> Result<bool> {
    match Command::new("/usr/bin/pgrep")
        .args(["-x", core.name()])
        .stdout(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?
        .code()
    {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err("Не удалось проверить процессы".into()),
    }
}

#[cfg(target_os = "macos")]
fn launchctl(action: &str, args: &[&str]) -> Result<()> {
    let status = super::mac_admin_status(Command::new("/usr/bin/sudo")
        .args(["/bin/launchctl", action])
        .args(args))
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Ошибка launchctl {action}"))
    }
}

#[cfg(target_os = "macos")]
fn job_registered(job: &str) -> Result<bool> {
    // Bootstrap can leave a registered job without a PID.
    Ok(Command::new("/bin/launchctl")
        .args(["print", job])
        .output()
        .map_err(|e| e.to_string())?
        .status
        .success())
}

#[cfg(target_os = "macos")]
fn stop_job(job: &str) -> Result<()> {
    if job_registered(job)? {
        launchctl("bootout", &[job])?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn meowz_exited_at_login(paths: &Paths) -> bool {
    // An explicit VPN stop unregisters the job. Respect that choice.
    meowz_autostart()
        && require_service_home(paths).is_ok()
        && matches!(managed(paths), Ok(Core::MeowZ))
        && matches!(observed(paths), Ok(None))
        && matches!(job_registered(JOB), Ok(true))
}

#[cfg(target_os = "macos")]
fn bootstrap_meowz(
    plist: &str,
    job: &str,
    registered: bool,
    running: impl Fn() -> Result<Option<Core>>,
    mut control: impl FnMut(&str, &[&str]) -> Result<()>,
) -> Result<()> {
    // launchd retains a RunAtLoad job after an early exit. A second
    // bootstrap would fail and the caller's cleanup would only unload it.
    if registered {
        match running()? {
            Some(Core::MeowZ) => return Ok(()),
            Some(Core::Mihomo) => return Err("mihomo ещё запущен".into()),
            None => control("bootout", &[job])?,
        }
    }
    control("bootstrap", &["system", plist])
}

#[cfg(target_os = "macos")]
impl PlatformService<'_> {
    fn platform_running(&self) -> Result<Option<Core>> {
        observed_process().map(|(core, _)| core)
    }

    fn platform_stop(&mut self, core: Core) -> Result<()> {
        match core {
            #[cfg(feature = "macos-host-smoke")]
            Core::Mihomo if smoke_profile(self.0) => stop_job(SMOKE_MIHOMO_JOB)?,
            Core::Mihomo => {
                if !super::mac_mihomo_service(false, self.0) && process(core)? {
                    return Err("Не удалось остановить mihomo".into());
                }
            }
            Core::MeowZ => {
                let (_, job) = runtime_service(self.0)?;
                stop_job(job)?;
            }
        }
        for _ in 0..100 {
            if !process(core)? {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(format!("{} не завершился", core.name()))
    }

    fn platform_start(&mut self, core: Core, tun: bool) -> Result<()> {
        match core {
            #[cfg(feature = "macos-host-smoke")]
            Core::Mihomo if smoke_profile(self.0) => {
                launchctl("bootstrap", &["system", SMOKE_MIHOMO_PLIST])?;
            }
            Core::Mihomo => {
                if !super::mac_mihomo_service(true, self.0) {
                    return Err("Не удалось запустить mihomo".into());
                }
            }
            Core::MeowZ => {
                let (plist, job) = runtime_service(self.0)?;
                bootstrap_meowz(plist, job, job_registered(job)?, || self.running(), launchctl)?;
            }
        }
        #[cfg(feature = "macos-vm-handover")]
        if core == Core::MeowZ
            && std::env::var("MIHOMO_VM_FAIL_READY").as_deref() == Ok("1")
            && disposable_vm_trial()
        {
            return Err("VM trial: injected Breeze Core readiness failure".into());
        }
        self.wait_ready(core, tun)
    }
}

impl PlatformService<'_> {
    fn wait_ready(&self, core: Core, tun: bool) -> Result<()> {
        // Cold TUN setup (especially Windows DNS) can outlast the first API probe.
        let started = std::time::Instant::now();
        let limit = Duration::from_secs(if cfg!(windows) { 30 } else { 20 });
        if tun {
            let mut ready = crate::api::wait_for_tun(self.0);
            while ready.is_err() && core == Core::MeowZ && started.elapsed() < limit {
                if self.running()? != Some(core) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
                ready = crate::api::check_tun(self.0);
            }
            ready?;
        } else if !wait_for_api(self.0) {
            return Err(format!("{} не подтвердил готовность API", core.name()));
        }
        if self.running()? != Some(core) {
            return Err("Не подтверждён запуск ядра".into());
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub(super) fn replace_live(paths: &Paths, binary: &Path, sha: &str, next_start: bool) -> Result<()> {
    use super::upgrade::meowz::privileged;
    let mut service = PlatformService(paths);
    if runtime_service(paths)?.1 != JOB || !job_registered(JOB)? {
        return Err("Breeze Core запущен вне штатной службы".into());
    }
    if next_start {
        // launchd may start before the client. Publish the new inode without
        // unloading the existing job or changing its startup settings.
        return privileged(concat!("next_start=1\n", include_str!("core_switch/replace-macos.sh")), binary, sha);
    }
    let groups = service.groups()?;
    let old_hash = super::upgrade::meowz::installed_hash(&Core::MeowZ.binary(paths))?
        .ok_or("Не найден установленный Breeze Core")?;
    let script = include_str!("core_switch/replace-macos.sh");
    let ready = |service: &mut PlatformService<'_>| {
        service.wait_ready(Core::MeowZ, true)?;
        restore_groups(service, &groups)
    };
    println!("Переподключаем Breeze Core…");
    if let Err(e) = privileged(script, binary, sha) {
        if service.running()? == Some(Core::MeowZ) {
            ready(&mut service)?;
        }
        return Err(e);
    }
    if let Err(e) = ready(&mut service) {
        privileged(script, Path::new("rollback"), &old_hash)
            .and_then(|_| ready(&mut service))
            .map_err(|r| format!("{e}. Ошибка отката Breeze Core: {r}"))?;
        return Err(format!("{e}. Прежний Breeze Core восстановлен"));
    }
    Ok(())
}

impl Service for PlatformService<'_> {
    fn startup_mode(&self, source: Core, target: Core) -> Result<Startup> {
        PlatformService::startup_mode(self, source, target)
    }

    fn move_startup(&mut self, from: Core, to: Core, mode: Startup) -> Result<()> {
        PlatformService::move_startup(self, from, to, mode)
    }

    fn running(&self) -> Result<Option<Core>> {
        self.platform_running()
    }

    fn start(&mut self, core: Core) -> Result<()> {
        let tun = crate::config::prepare_start_profile(self.0, core)?;
        self.platform_start(core, tun)
    }

    fn stop(&mut self, core: Core) -> Result<()> {
        self.platform_stop(core)
    }

    fn groups(&self) -> Result<Groups> {
        snapshot(&api_get(self.0, "/proxies", 3)?)
    }

    fn choose(&mut self, group: &str, node: &str) -> Result<()> {
        api_request(
            self.0,
            "PUT",
            &format!("/proxies/{}", percent_encode(group)),
            Some(&json!({"name":node})),
            3,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

#[cfg(windows)]
pub(crate) mod windows_backend;
#[cfg(windows)]
pub(crate) use windows_backend::lifecycle as windows_lifecycle;

#[cfg(target_os = "linux")]
pub(crate) mod linux_backend;
