//! macOS core handover. The original mihomo profile is never replaced.
use crate::api::{api_get, api_request, percent_encode, wait_for_api};
use crate::config::{meowz, save_config, update_lock};
use crate::core::Core;
use crate::paths::{write_utf8_file, Paths, PrivateDir};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Component, Path};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, String>;
type Groups = BTreeMap<String, Option<String>>;
const PLIST: &str = "/Library/PrivilegedHelperTools/mihomo-lite/meowz.plist";
const JOB: &str = "system/io.mihomo-lite.meowz";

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

// Validation alone cannot certify TUN routing. No macOS profile has passed P0 yet.
fn approved_for_tun(_profile: &str) -> bool {
    false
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
    let mut service = MacService(paths);
    let candidate = if target == Core::MeowZ {
        let yaml = meowz::adapt(&profile)?;
        let binary = target.binary(paths);
        if !binary.is_file() {
            eprintln!("MeowZ не установлен. Проверены только группы профиля.");
            return target.save_preference(paths).map_err(|e| e.to_string());
        }
        let work = prepare(paths, &yaml, &binary, None, Duration::from_secs(15))?;
        if !approved_for_tun(&profile) {
            eprintln!("MeowZ принял конфигурацию. Совпадение маршрутизации и DNS в TUN пока не подтверждено.");
            return target.save_preference(paths).map_err(|e| e.to_string());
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
    let service_home = if Path::new("/opt/homebrew").is_dir() {
        "/opt/homebrew/etc/mihomo"
    } else {
        "/usr/local/etc/mihomo"
    };
    if paths.cfg_dir != Path::new(service_home) {
        return Err("Каталог профиля не соответствует системной службе".into());
    }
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

fn validate(binary: &Path, home: &Path, timeout: Duration) -> Result<()> {
    let logs = PrivateDir::new(&std::env::temp_dir()).map_err(|e| e.to_string())?;
    let log_path = logs.0.join("validation.log");
    let log = fs::File::create(&log_path).map_err(|e| e.to_string())?;
    let mut child = Command::new(binary)
        .arg("-t")
        .arg("-d")
        .arg(home)
        .arg("-f")
        .arg(home.join("config.yaml"))
        .env("MIHOMO_DIR", home)
        .current_dir(home)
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
    if service.running()? != Some(core) || expected.iter().any(|(k, v)| actual.get(k) != Some(v)) {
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
        if let Err(e) = fs::remove_dir_all(backup) {
            eprintln!("Не удалось удалить прежний каталог MeowZ: {e}");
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

struct MacService<'a>(&'a Paths);

pub(crate) fn observed(paths: &Paths) -> Result<Option<Core>> {
    MacService(paths).running()
}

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

impl Service for MacService<'_> {
    fn running(&self) -> Result<Option<Core>> {
        match (process(Core::Mihomo)?, process(Core::MeowZ)?) {
            (false, false) => Ok(None),
            (true, false) => Ok(Some(Core::Mihomo)),
            (false, true) => Ok(Some(Core::MeowZ)),
            (true, true) => Err("Обнаружены два ядра".into()),
        }
    }

    fn stop(&mut self, core: Core) -> Result<()> {
        match core {
            Core::Mihomo => {
                if !super::mac_mihomo_service(false, self.0) && process(core)? {
                    return Err("Не удалось остановить mihomo".into());
                }
            }
            Core::MeowZ => {
                // A failed bootstrap can leave a registered job without a PID.
                if Command::new("/bin/launchctl")
                    .args(["print", JOB])
                    .output()
                    .map_err(|e| e.to_string())?
                    .status
                    .success()
                {
                    launchctl("bootout", &[JOB])?;
                }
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

    fn start(&mut self, core: Core) -> Result<()> {
        match core {
            Core::Mihomo => {
                if !super::mac_mihomo_service(true, self.0) {
                    return Err("Не удалось запустить mihomo".into());
                }
            }
            Core::MeowZ => launchctl("bootstrap", &["system", PLIST])?,
        }
        if !wait_for_api(self.0) || self.running()? != Some(core) {
            return Err(format!("{} не подтвердил готовность API", core.name()));
        }
        Ok(())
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
