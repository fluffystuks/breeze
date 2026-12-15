//! Core handover. The original mihomo profile is never replaced.
use crate::api::{api_get, api_request, percent_encode, wait_for_api};
use crate::config::{meowz, save_config, update_lock};
use crate::core::Core;
use crate::paths::{write_utf8_file, Paths, PrivateDir};
use crate::presets::get_preset;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Component, Path};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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
                .map(|core| core.name())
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

// Explicit selection enables a trial for this preset. P0 parity is still open.
fn tun_enabled(paths: &Paths, preset: &str) -> bool {
    #[cfg(target_os = "macos")]
    if smoke_profile(paths) || disposable_vm_trial() {
        return true;
    }
    let _ = paths;
    preset == "smart-ru-lite" && cfg!(any(unix, all(windows, any(target_arch = "x86_64", target_arch = "aarch64"))))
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
fn mihomo_autostart() -> bool {
    if [
        super::MAC_AUTOSTART,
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
                "Автозапуск MeowZ: {}",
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
            if !tun_enabled(paths, &get_preset(paths)) {
                return Err("Автозапуск MeowZ доступен для smart-ru-lite".into());
            }
            if mihomo_autostart() {
                return Err("Сначала отключите автозапуск mihomo".into());
            }
            if !Core::MeowZ.binary(paths).is_file()
                || !Path::new(PLIST).is_file()
                || !paths.cfg_dir.join("meowz/config.yaml").is_file()
            {
                return Err("Не найдены установленное ядро, служба или конфигурация MeowZ".into());
            }
            let status = Command::new("/usr/bin/sudo")
                .args([
                    "/usr/bin/install",
                    "-o",
                    "root",
                    "-g",
                    "wheel",
                    "-m",
                    "644",
                    PLIST,
                    AUTOSTART,
                ])
                .status()
                .map_err(|e| e.to_string())?;
            if status.success() {
                Ok(())
            } else {
                Err("Не удалось включить автозапуск MeowZ".into())
            }
        }
        _ => Err("Использование: vpn autostart <on|off|status>".into()),
    }
}

#[cfg(target_os = "macos")]
fn remove_system_files(files: &[&str]) -> Result<()> {
    let status = Command::new("/usr/bin/sudo")
        .args(["/bin/rm", "-f"])
        .args(files)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Не удалось удалить системные файлы MeowZ".into())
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
        PLIST,
        binary.to_str().ok_or("Некорректный путь MeowZ")?,
    ])
}

#[cfg(unix)]
pub(crate) fn start_meowz(paths: &Paths, restart: bool) -> Result<()> {
    let _lock = update_lock(paths)?;
    if managed(paths)? != Core::MeowZ {
        return Err("Ядро изменилось. Повторите команду.".into());
    }
    if !tun_enabled(paths, &get_preset(paths)) {
        return Err("Запуск MeowZ через TUN пока недоступен для этого профиля.".into());
    }
    fs::metadata(paths.config_yaml()).map_err(|e| format!("config.yaml: {e}"))?;
    #[cfg(target_os = "macos")]
    runtime_service(paths)?;
    #[cfg(target_os = "linux")]
    linux_backend::check_home(paths)?;
    let mut service = PlatformService(paths);
    let groups = match service.running()? {
        Some(Core::Mihomo) => return Err("mihomo ещё запущен".into()),
        Some(Core::MeowZ) if !restart => return Ok(()),
        Some(Core::MeowZ) => {
            let groups = service.groups()?;
            service.stop(Core::MeowZ)?;
            groups
        }
        None => Groups::new(),
    };
    if let Err(cause) = start_checked(&mut service, Core::MeowZ, &groups) {
        return match service.stop(Core::MeowZ) {
            Ok(()) => Err(cause),
            Err(error) => Err(format!("{cause}. Не удалось остановить MeowZ: {error}")),
        };
    }
    Ok(())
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
    #[cfg(target_os = "macos")]
    if source == Core::MeowZ && !smoke_profile(paths) && meowz_autostart() {
        return Err(
            "Перед возвратом на mihomo отключите автозапуск MeowZ через vpn autostart off".into(),
        );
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
        let yaml = meowz::adapt(&profile)?;
        let binary = target.binary(paths);
        if !binary.is_file() {
            eprintln!("MeowZ не установлен. Проверены только группы профиля.");
            return target.save_preference(paths).map_err(|e| e.to_string());
        }
        #[cfg(windows)]
        if tun_enabled(paths, &get_preset(paths)) {
            windows_backend::check_trial(paths)?;
        }
        let work = prepare(paths, &yaml, &binary, None, Duration::from_secs(15))?;
        if !tun_enabled(paths, &get_preset(paths)) {
            eprintln!("Экспериментальный запуск MeowZ доступен для пресета smart-ru-lite.");
            return target.save_preference(paths).map_err(|e| e.to_string());
        }
        #[cfg(target_os = "macos")]
        let (plist, _) = runtime_service(paths)?;
        #[cfg(target_os = "macos")]
        if !Path::new(plist).is_file() {
            return Err("Не найден файл службы MeowZ. Запустите experiments/meowz/install-macos.sh.".into());
        }
        #[cfg(target_os = "macos")]
        if !smoke_profile(paths) && !disposable_vm_trial() && mihomo_autostart() {
            return Err("Перед переключением отключите автозапуск mihomo через vpn autostart off.".into());
        }
        Some(work)
    } else {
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
    #[cfg(windows)]
    windows_backend::check_switch()?;
    handover(paths, &mut service, source, target, candidate)
}

// A failed preview never replaces the live configuration or disables mihomo updates.
pub(crate) fn preview(
    paths: &Paths,
    yaml: &str,
    pending_sub: Option<&str>,
    timeout: Duration,
) -> Result<()> {
    if timeout.is_zero() {
        return Err("Исчерпан таймаут обновления".into());
    }
    let candidate = meowz::adapt(yaml)?;
    let binary = Core::MeowZ.binary(paths);
    if binary.is_file() {
        prepare(paths, &candidate, &binary, pending_sub, timeout)?;
    }
    Ok(())
}

// Copy only referenced regular files. Do not copy the subscription URL, logs,
// API state, caches or the contents of arbitrary paths from a provider.
fn prepare(
    paths: &Paths,
    yaml: &str,
    binary: &Path,
    pending_sub: Option<&str>,
    timeout: Duration,
) -> Result<PrivateDir> {
    let dir = PrivateDir::new(&paths.cfg_dir).map_err(|e| e.to_string())?;
    let cfg: serde_yaml_ng::Value = serde_yaml_ng::from_str(yaml).map_err(|_| "Ошибка YAML")?;
    for section in ["proxy-providers", "rule-providers"] {
        let Some(items) = cfg.get(section) else {
            continue;
        };
        for (_, spec) in items.as_mapping().ok_or("Некорректные провайдеры")?
        {
            let Some(file) = spec.get("path") else {
                continue;
            };
            let rel = Path::new(file.as_str().ok_or("Некорректный путь провайдера")?);
            let safe = rel.strip_prefix("./").unwrap_or(rel);
            let parts: Vec<_> = safe.components().collect();
            let allowed = match parts.as_slice() {
                [Component::Normal(name)] => section == "proxy-providers" && *name == "sub.txt",
                [Component::Normal(folder), Component::Normal(_)] => {
                    section == "rule-providers" && *folder == "rule-sets"
                }
                _ => false,
            };
            if !allowed {
                return Err(
                    "Не поддерживается путь провайдера за пределами sub.txt и rule-sets".into(),
                );
            }
            if section == "proxy-providers" {
                if let Some(sub) = pending_sub {
                    write_utf8_file(&dir.0.join(safe), sub).map_err(|e| e.to_string())?;
                    continue;
                }
            }
            let source = paths.cfg_dir.join(safe);
            let meta =
                fs::symlink_metadata(&source).map_err(|_| "Нет локального файла провайдера")?;
            if !meta.is_file() || source.parent().unwrap().is_symlink() {
                return Err("Ожидался обычный файл провайдера".into());
            }
            let dest = dir.0.join(safe);
            fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
            fs::copy(source, dest).map_err(|e| e.to_string())?;
        }
    }
    write_utf8_file(&dir.0.join("config.yaml"), yaml).map_err(|e| e.to_string())?;
    validate(binary, &dir.0, timeout)?;
    write_utf8_file(&dir.0.join(".managed-by-vpn"), "meowz\n").map_err(|e| e.to_string())?;
    Ok(dir)
}

pub(super) fn validate(binary: &Path, home: &Path, timeout: Duration) -> Result<()> {
    let logs = PrivateDir::new(&std::env::temp_dir()).map_err(|e| e.to_string())?;
    let log_path = logs.0.join("validation.log");
    let log = fs::File::create(&log_path).map_err(|e| e.to_string())?;
    let binary = std::path::absolute(binary).map_err(|e| e.to_string())?;
    let home = std::path::absolute(home).map_err(|e| e.to_string())?;
    let mut command = Command::new(binary);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .arg("-t")
        .arg("-d")
        .arg(&home)
        .arg("-f")
        .arg(home.join("config.yaml"))
        .env("MIHOMO_DIR", &home)
        .current_dir(&home)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .spawn()
        .map_err(|e| format!("Ошибка запуска проверки: {e}"))?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => {
                // Some versions skip an entire selector and still exit successfully.
                let output = fs::read(&log_path).map_err(|e| e.to_string())?;
                let text = String::from_utf8_lossy(&output).to_ascii_lowercase();
                if text.contains("failed to parse proxy group")
                    || text.contains("not found for group")
                {
                    return Err("При проверке ядро потеряло группу или её участника".into());
                }
                return Ok(());
            }
            Ok(Some(s)) => return Err(format!("Ядро отклонило конфигурацию ({s})")),
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Не удалось дождаться проверки конфигурации".into());
            }
        }
    }
}

trait Service {
    fn running(&self) -> Result<Option<Core>>;
    fn stop(&mut self, core: Core) -> Result<()>;
    fn start(&mut self, core: Core) -> Result<()>;
    fn groups(&self) -> Result<Groups>;
    fn choose(&mut self, group: &str, node: &str) -> Result<()>;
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

pub(crate) fn check_provider_session(paths: &Paths, preset: &str) -> Result<()> {
    if !tun_enabled(paths, preset) {
        return Err("Обновление MeowZ недоступно до допуска профиля к TUN".into());
    }
    #[cfg(target_os = "macos")]
    runtime_service(paths)?;
    #[cfg(target_os = "linux")]
    linux_backend::check_home(paths)?;
    Ok(())
}

pub(crate) fn update_profile(
    paths: &Paths,
    yaml: &str,
    raw: Option<&str>,
    files: Vec<(std::path::PathBuf, String)>,
) -> Result<()> {
    #[cfg(target_os = "macos")]
    runtime_service(paths)?;
    let home = paths.cfg_dir.join("meowz");
    if PlatformService(paths).running()?.is_none() {
        let candidate = meowz::adapt(yaml)?;
        let staged = prepare(paths, &candidate, &Core::MeowZ.binary(paths), raw, Duration::from_secs(15))?;
        let mut files = files;
        files.push((home.join("config.yaml"), candidate));
        if let Some(raw) = raw {
            files.push((home.join("sub.txt"), raw.to_owned()));
        }
        let rules = staged.0.join("rule-sets");
        if rules.is_dir() {
            for entry in fs::read_dir(rules).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let dest = home.join("rule-sets").join(entry.file_name());
                if !dest.is_file() || fs::read(entry.path()).map_err(|e| e.to_string())?
                    != fs::read(&dest).map_err(|e| e.to_string())?
                {
                    return Err("Набор правил MeowZ изменился. Заново подготовьте профиль через vpn core mihomo и vpn core meowz.".into());
                }
            }
        }
        return save_config(paths, files);
    }
    let active = fs::read_to_string(home.join("config.yaml")).map_err(|e| e.to_string())?;
    let candidate = meowz::adapt(yaml)?;
    let rules_changed = rules_only_reload(&active, &candidate)?;
    let source = home.join("sub.txt");
    let config = std::path::absolute(home.join("config.yaml")).map_err(|e| e.to_string())?;
    if rules_changed
        && raw.is_some_and(|new| fs::read_to_string(&source).as_deref().ok() != Some(new))
    {
        return Err("Одновременное изменение правил и подписки MeowZ пока недоступно".into());
    }
    let mut service = PlatformService(paths);
    if service.running()? != Some(Core::MeowZ) {
        return Err(
            "Для проверки выбора серверов при обновлении запустите управляемый MeowZ".into(),
        );
    }
    let _staged = prepare(
        paths,
        &candidate,
        &Core::MeowZ.binary(paths),
        raw,
        Duration::from_secs(15),
    )?;
    if rules_changed {
        return reload_rules(
            &mut service,
            &config,
            &candidate,
            || {
                api_request(
                    paths,
                    "PUT",
                    "/configs?force=true",
                    Some(&json!({"path":config})),
                    5,
                )
                .map(|_| ())
            },
            || save_config(paths, files),
        );
    }
    let Some(raw) = raw else {
        return save_config(paths, files);
    };
    check_provider_update(&active, &candidate)?;
    refresh_subscription(
        &mut service,
        &home.join("sub.txt"),
        raw,
        || api_request(paths, "PUT", "/providers/proxies/sub", None, 5).map(|_| ()),
        || save_config(paths, files),
    )
}

fn rules_only_reload(active: &str, candidate: &str) -> Result<bool> {
    let parse = |yaml: &str| {
        serde_yaml_ng::from_str::<serde_yaml_ng::Mapping>(yaml)
            .map_err(|_| "Некорректный профиль MeowZ".to_string())
    };
    let mut before = parse(active)?;
    let mut after = parse(candidate)?;
    let old_rules = before.remove("rules");
    let new_rules = after.remove("rules");
    if before != after
        || !new_rules
            .as_ref()
            .is_some_and(serde_yaml_ng::Value::is_sequence)
    {
        return Err(
            "MeowZ пока поддерживает полную перезагрузку только при изменении списка rules".into(),
        );
    }
    Ok(old_rules != new_rules)
}

fn reload_rules(
    service: &mut impl Service,
    path: &Path,
    candidate: &str,
    mut reload: impl FnMut() -> Result<()>,
    commit: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let selected = service.groups()?;
    replace_profile_file(
        path,
        candidate,
        "конфигурация",
        &mut || {
            reload()?;
            restore_groups(service, &selected)
        },
        commit,
    )
}

fn refresh_subscription(
    service: &mut impl Service,
    path: &Path,
    raw: &str,
    mut reload: impl FnMut() -> Result<()>,
    commit: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let selected = service.groups()?;
    replace_subscription(
        path,
        raw,
        &mut || {
            reload()?;
            restore_groups(service, &selected)
        },
        commit,
    )
}

fn check_provider_update(active: &str, candidate: &str) -> Result<()> {
    let parse = |yaml: &str| {
        serde_yaml_ng::from_str::<serde_yaml_ng::Value>(yaml)
            .map_err(|_| "Некорректный профиль MeowZ".to_string())
    };
    let active = parse(active)?;
    let candidate = parse(candidate)?;
    if active != candidate {
        return Err(
            "Обновление меняет конфигурацию MeowZ. Полная перезагрузка пока недоступна".into(),
        );
    }
    let sub = &candidate["proxy-providers"]["sub"];
    if sub["type"] != "file" || sub["path"] != "./sub.txt" {
        return Err("Отсутствует файловый провайдер sub".into());
    }
    Ok(())
}

fn replace_subscription(
    path: &Path,
    raw: &str,
    refresh: &mut impl FnMut() -> Result<()>,
    commit: impl FnOnce() -> Result<()>,
) -> Result<()> {
    replace_profile_file(path, raw, "подписка", refresh, commit)
}

fn replace_profile_file(
    path: &Path,
    raw: &str,
    subject: &str,
    refresh: &mut impl FnMut() -> Result<()>,
    commit: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let previous = fs::read_to_string(path).map_err(|e| e.to_string())?;
    if previous == raw {
        return commit();
    }
    write_utf8_file(path, raw).map_err(|e| e.to_string())?;
    if let Err(cause) = refresh().and_then(|_| commit()) {
        let rollback = write_utf8_file(path, &previous)
            .map_err(|e| e.to_string())
            .and_then(|_| refresh());
        return match rollback {
            Ok(()) => Err(format!("{cause}. Прежняя {subject} восстановлена")),
            Err(error) => Err(format!("{cause}. Откат не завершён: {error}")),
        };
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
        return Err("Проверьте каталог MeowZ и резервную копию до переключения".into());
    }
    if candidate.is_some() && home.exists() && !home.join(".managed-by-vpn").is_file() {
        return Err("Каталог meowz не принадлежит клиенту".into());
    }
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
        if let Some(snapshot) = &groups {
            service.stop(source)?;
            if service.running()?.is_some() {
                return Err("Не подтверждена остановка предыдущего ядра".into());
            }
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
            if let Err(error) = fs::remove_dir_all(&previous) {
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

#[cfg(target_os = "macos")]
fn process(core: Core) -> Result<bool> {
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
    let status = Command::new("/usr/bin/sudo")
        .args(["/bin/launchctl", action])
        .args(args)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Ошибка launchctl {action}"))
    }
}

#[cfg(target_os = "macos")]
fn stop_job(job: &str) -> Result<()> {
    // Bootstrap can leave a registered job without a PID.
    if Command::new("/bin/launchctl")
        .args(["print", job])
        .output()
        .map_err(|e| e.to_string())?
        .status
        .success()
    {
        launchctl("bootout", &[job])?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
impl PlatformService<'_> {
    fn platform_running(&self) -> Result<Option<Core>> {
        match (process(Core::Mihomo)?, process(Core::MeowZ)?) {
            (false, false) => Ok(None),
            (true, false) => Ok(Some(Core::Mihomo)),
            (false, true) => Ok(Some(Core::MeowZ)),
            (true, true) => Err("Обнаружены два ядра".into()),
        }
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

    fn platform_start(&mut self, core: Core) -> Result<()> {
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
                let (plist, _) = runtime_service(self.0)?;
                launchctl("bootstrap", &["system", plist])?;
            }
        }
        #[cfg(feature = "macos-vm-handover")]
        if core == Core::MeowZ
            && std::env::var("MIHOMO_VM_FAIL_READY").as_deref() == Ok("1")
            && disposable_vm_trial()
        {
            return Err("VM trial: injected MeowZ readiness failure".into());
        }
        if !wait_for_api(self.0) || self.running()? != Some(core) {
            return Err(format!("{} не подтвердил готовность API", core.name()));
        }
        Ok(())
    }

}

impl Service for PlatformService<'_> {
    fn running(&self) -> Result<Option<Core>> {
        self.platform_running()
    }

    fn start(&mut self, core: Core) -> Result<()> {
        self.platform_start(core)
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

#[cfg(all(test, unix))]
mod tests;

#[cfg(windows)]
pub(crate) mod windows_backend;
#[cfg(windows)]
pub(crate) use windows_backend::lifecycle as windows_lifecycle;

#[cfg(target_os = "linux")]
pub(crate) mod linux_backend;
