pub(crate) mod accounts;
pub(crate) mod meowz;
mod profile;
mod subscription;
pub(crate) use subscription::transport_reason;
mod title;

use profile::build_profile;
pub(crate) use profile::require_rules;
use subscription::{fetch_subscription, Format, Subscription};

use std::env;
use std::fs;
#[cfg(not(windows))]
use std::process::Command;
use std::time::{Duration, Instant};
use std::path::PathBuf;

use crate::api::{ensure_secret, reload_mihomo};
use crate::core::Core;
use crate::paths::{read_trimmed, write_utf8_file, Paths};
use crate::presets::{get_mode, get_preset};
use crate::system::is_mihomo_running;

pub(crate) fn save_config(paths: &Paths, files: Vec<(PathBuf, String)>) -> Result<(), String> {
    save_checked(paths, files, || Ok(())).map_err(CommitError::message)
}

// Both system services start from YAML, including at login without the CLI.
// Keep the generated profiles and mode.txt in the same rollback transaction.
pub(crate) fn save_mode(
    paths: &Paths,
    mode: &str,
    apply: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let mut files = vec![(paths.mode_txt(), format!("{mode}\n"))];
    let mut profiles = vec![paths.config_yaml()];
    if crate::system::core_switch::managed(paths)? == Core::MeowZ {
        profiles.push(paths.cfg_dir.join("meowz/config.yaml"));
    }
    for path in profiles {
        if path.try_exists().map_err(|e| e.to_string())? {
            let (cfg, yaml) = read_profile(&path)?;
            if let Some(yaml) = set_profile_mode(cfg, yaml, mode)? {
                files.push((path, yaml));
            }
        }
    }
    save_checked(paths, files, apply).map_err(CommitError::message)
}

fn read_profile(path: &std::path::Path) -> Result<(serde_yaml_ng::Mapping, String), String> {
    if path.is_symlink() || path.parent().is_some_and(|p| p.is_symlink()) {
        return Err("Недопустимая ссылка на профиль VPN".into());
    }
    let yaml = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let cfg: serde_yaml_ng::Mapping = serde_yaml_ng::from_str(&yaml)
        .map_err(|_| "Некорректный YAML профиля VPN")?;
    Ok((cfg, yaml))
}

fn set_profile_mode(
    mut cfg: serde_yaml_ng::Mapping,
    mut yaml: String,
    mode: &str,
) -> Result<Option<String>, String> {
    if let Some(old) = cfg.get("mode").and_then(|v| v.as_str()) {
        if old == mode {
            return Ok(None);
        }
        // Generated profiles use a plain top-level scalar. Preserve their exact
        // formatting, including the indentation used when inserting local rules.
        if matches!(old, "direct" | "global" | "rule") {
            let mut offset = 0;
            for line in yaml.split_inclusive('\n') {
                if line.strip_prefix("mode: ").is_some_and(|v| v.trim_end() == old) {
                    let start = offset + "mode: ".len();
                    yaml.replace_range(start..start + old.len(), mode);
                    return Ok(Some(yaml));
                }
                offset += line.len();
            }
        }
    }
    cfg.insert("mode".into(), mode.into());
    serde_yaml_ng::to_string(&cfg).map(Some).map_err(|_| "Не удалось записать режим в профиль".into())
}

// Called under the update lock before a cached start or restart. Repair
// profiles written by clients that persisted the mode only in mode.txt.
pub(crate) fn prepare_start_profile(paths: &Paths, core: Core) -> Result<bool, String> {
    let path = match core {
        Core::MeowZ => paths.cfg_dir.join("meowz/config.yaml"),
        Core::Mihomo => paths.config_yaml(),
    };
    let (cfg, yaml) = read_profile(&path)?;
    require_rules(cfg.get("rules"))?;
    let tun = cfg.get("tun").is_some_and(|t| t["enable"].as_bool() == Some(true));
    if core == Core::MeowZ && !tun {
        return Err("В профиле Breeze Core выключен TUN".into());
    }
    if paths.mode_txt().try_exists().map_err(|e| e.to_string())? {
        if let Some(yaml) = set_profile_mode(cfg, yaml, &get_mode(paths))? {
            save_config(paths, vec![(path, yaml)])?;
        }
    }
    Ok(tun)
}

fn save_checked(
    paths: &Paths,
    files: Vec<(PathBuf, String)>,
    check: impl FnOnce() -> Result<(), String>,
) -> Result<(), CommitError> {
    let dir = crate::paths::PrivateDir::new(&paths.cfg_dir).map_err(|e| e.to_string())?;
    let mut prepared = Vec::new();
    for (i, (dest, body)) in files.into_iter().enumerate() {
        let new = dir.0.join(format!("new-{i}"));
        write_utf8_file(&new, &body).map_err(|e| format!("{}: {e}", dest.display()))?;
        prepared.push((dest, new));
    }
    commit_checked(dir, prepared, check)
}

pub(crate) fn commit_files(
    dir: crate::paths::PrivateDir,
    files: Vec<(PathBuf, PathBuf)>,
) -> Result<(), String> {
    commit_checked(dir, files, || Ok(())).map_err(CommitError::message)
}

pub(crate) enum CommitError {
    Unchanged(String),
    Incomplete(String),
}

impl CommitError {
    fn message(self) -> String {
        match self {
            Self::Unchanged(message) | Self::Incomplete(message) => message,
        }
    }
}

impl From<String> for CommitError {
    fn from(message: String) -> Self {
        Self::Unchanged(message)
    }
}

// Keep the backups until the new profile has also passed its runtime checks.
pub(crate) fn commit_checked(
    dir: crate::paths::PrivateDir,
    files: Vec<(PathBuf, PathBuf)>,
    check: impl FnOnce() -> Result<(), String>,
) -> Result<(), CommitError> {
    let mut staged = Vec::new();
    for (i, (dest, new)) in files.into_iter().enumerate() {
        let old = dir.0.join(format!("old-{i}"));
        let backup = if dest.try_exists().map_err(|e| e.to_string())? {
            fs::copy(&dest, &old).map_err(|e| format!("{}: {e}", dest.display()))?;
            Some(old)
        } else {
            None
        };
        staged.push((dest, new, backup));
    }
    let mut installed = 0;
    let result = staged.iter().try_for_each(|(dest, new, _)| {
        fs::rename(new, dest).map_err(|e| format!("Ошибка записи {}: {e}", dest.display()))?;
        installed += 1;
        Ok(())
    }).and_then(|_| check());
    if let Err(cause) = result {
        let mut failed = false;
        for (path, _, backup) in staged[..installed].iter().rev() {
            let result = match backup {
                Some(old) => fs::rename(old, path),
                None => fs::remove_file(path),
            };
            failed |= result.is_err();
        }
        if failed {
            let location = dir.0.display().to_string();
            std::mem::forget(dir);
            return Err(CommitError::Incomplete(format!(
                "{cause}. Откат не завершён. Копии для восстановления: {location}"
            )));
        }
        return Err(CommitError::Unchanged(cause));
    }
    Ok(())
}

pub(crate) fn update_lock(paths: &Paths) -> Result<fs::File, String> {
    acquire_update_lock(paths, Duration::ZERO)
}

pub(crate) fn acquire_update_lock(paths: &Paths, wait: Duration) -> Result<fs::File, String> {
    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true)
        .open(paths.cfg_dir.join("update.lock")).map_err(|e| e.to_string())?;
    let began = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(fs::TryLockError::WouldBlock) if began.elapsed() < wait => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(format!("Не удалось заблокировать обновление: {e}")),
        }
    }
}

#[cfg(unix)]
pub(crate) fn prepare_meowz_start(paths: &Paths, cached: bool) -> Result<fs::File, String> {
    // Keep ownership through service startup so another writer cannot replace the profile.
    let lock = acquire_update_lock(paths, Duration::from_secs(5))?;
    use crate::system::core_switch;
    if core_switch::managed(paths)? != crate::core::Core::MeowZ {
        return Err("Ядро изменилось. Повторите команду.".into());
    }
    if !cached && paths.subscription_url().exists() && core_switch::observed(paths)?.is_none() {
        let update = accounts::Accounts::load(paths).and_then(|accounts| {
            update_locked(paths, accounts, UpdateRequest::startup())
        });
        if let Err(error) = update {
            if !paths.cfg_dir.join("meowz/config.yaml").is_file() {
                return Err(error);
            }
            eprintln!("Не удалось обновить подписку ({error}). Запускаю текущий профиль Breeze Core.");
        }
    }
    Ok(lock)
}

#[derive(Default)]
enum Apply {
    #[default]
    Reload,
    SaveOnly { timeout: u64 },
}

#[derive(Default)]
struct UpdateRequest<'a> {
    url: Option<&'a str>,
    preset: Option<&'a str>,
    apply: Apply,
    cached: Option<Subscription>,
    rules_edit: Option<(&'a str, &'a str)>,
}

impl UpdateRequest<'_> {
    fn startup() -> Self {
        Self { apply: Apply::SaveOnly { timeout: 5 }, ..Self::default() }
    }
}

pub fn update_cfg(paths: &Paths) -> Result<(), String> {
    update(paths, UpdateRequest::startup())
}

fn update(paths: &Paths, request: UpdateRequest<'_>) -> Result<(), String> {
    paths.ensure_cfg_dir()
        .map_err(|e| format!("Не удалось создать {}: {e}", paths.cfg_dir.display()))?;
    let _lock = update_lock(paths)?;
    update_locked(paths, accounts::Accounts::load(paths)?, request)
}

pub(crate) fn apply_rules(paths: &Paths, before: &str, after: &str) -> Result<(), String> {
    update(paths, UpdateRequest { rules_edit: Some((before, after)), ..Default::default() })
}

pub(crate) fn read_rules(paths: &Paths) -> Result<Option<String>, String> {
    match fs::read_to_string(paths.custom_rules()) {
        Ok(content) => Ok(Some(content)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("Не удалось прочитать custom-rules.txt".into()),
    }
}

fn update_locked(
    paths: &Paths,
    accounts: accounts::Accounts,
    request: UpdateRequest<'_>,
) -> Result<(), String> {
    let UpdateRequest { url: new_url, preset: new_preset, apply, cached, rules_edit } = request;
    if let Some((before, _)) = rules_edit {
        if read_rules(paths)?.as_deref().unwrap_or_default() != before {
            return Err("Правила изменились. Откройте редактор заново".into());
        }
    }
    let timeout_override = match apply {
        Apply::SaveOnly { timeout } => Some(timeout),
        Apply::Reload => None,
    };
    let preset = new_preset
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| get_preset(paths));
    let saved_mode = get_mode(paths);

    let url = match new_url.filter(|s| !s.is_empty()) {
        Some(u) => u.to_string(),
        None => read_trimmed(&paths.subscription_url()).ok_or_else(|| {
            format!(
                "Не найден файл со ссылкой: {}\nДобавьте подписку командой: vpn add <URL>",
                paths.subscription_url().display()
            )
        })?,
    };

    if url.contains('\n') || url.contains('\r') {
        return Err("Ошибка: ссылка должна занимать одну строку".into());
    }
    #[cfg(target_os = "macos")]
    let local_fixture = crate::system::core_switch::smoke_profile(paths)
        && url.strip_prefix("http://127.0.0.1:")
            .and_then(|rest| rest.strip_suffix("/subscription"))
            .is_some_and(|port| port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p > 0));
    #[cfg(not(target_os = "macos"))]
    let local_fixture = false;
    if !local_fixture && !url.starts_with("https://") {
        return Err("Ошибка: подписка требует HTTPS. Укажите HTTPS-ссылку через vpn add".into());
    }

    let managed_meowz = crate::system::core_switch::managed(paths)? == crate::core::Core::MeowZ;
    if managed_meowz {
        crate::system::core_switch::check_provider_session(paths, &preset)?;
    }
    let api_secret = ensure_secret(paths).map_err(|e| format!("Ошибка секрета API: {e}"))?;
    let timeout = timeout_override
        .or_else(|| env::var("VPN_UPDATE_TIMEOUT").ok().and_then(|v| v.parse().ok()))
        .unwrap_or(20);

    println!("Скачиваю свежую подписку (пресет: {preset})...");
    let started = Instant::now();
    let from_cache = cached.is_some();
    let Subscription { body: raw_body, format, usage, title } = if let Some(data) = cached {
        data
    } else if timeout_override.is_some() {
        // DNS and device discovery can outlive an HTTP timeout. Only the caller writes files.
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let source = url.clone();
        std::thread::spawn(move || {
            let _ = tx.send(fetch_subscription(&source, timeout, local_fixture));
        });
        rx.recv_timeout(Duration::from_secs(timeout))
            .map_err(|_| "Истекло время загрузки подписки")??
    } else {
        fetch_subscription(&url, timeout, local_fixture)?
    };

    // The smoke fixture supplies a YAML file provider instead of URI links.
    let file_fixture = local_fixture && raw_body.starts_with("proxies:\n") && !raw_body.contains("proxy-groups:");
    let clash = match format {
        Format::Clash(parsed) if !file_fixture => Some(profile::clash_document(&raw_body, parsed)?),
        other => {
            drop(other);
            None
        }
    };
    let is_clash = clash.is_some();
    if file_fixture {
        println!("Обновляю тестовый файловый провайдер sub");
    } else if !is_clash {
        println!("Обнаружена V2Ray/base64 подписка — собираю конфиг (пресет: {preset})...");
    }
    let saved_rules;
    let custom = if let Some((_, after)) = rules_edit {
        Some(after)
    } else {
        saved_rules = read_rules(paths)?;
        saved_rules.as_deref()
    };
    let cfg_yaml = build_profile(
        clash, &saved_mode, &api_secret, &preset, custom,
    )?;
    if let Some((_, after)) = rules_edit {
        let has_rules = after.lines().map(str::trim).any(|s| !s.is_empty() && !s.starts_with('#'));
        if has_rules && !cfg_yaml.lines().any(|line| line.starts_with("rules:")) {
            return Err("Профиль не содержит раздела rules".into());
        }
    }
    let cfg_yaml = if file_fixture {
        format!(r#"mixed-port: 7890
allow-lan: false
bind-address: 127.0.0.1
external-controller: 127.0.0.1:9090
secret: "{api_secret}"
mode: rule
tun: {{enable: true, stack: system, auto-route: true}}
dns: {{enable: false}}
proxy-providers:
  sub:
    type: file
    path: ./sub.txt
proxy-groups:
  - {{name: Smoke, type: select, use: [sub]}}
rules:
  - IP-CIDR,192.0.2.1/32,Smoke,no-resolve
  - MATCH,REJECT
"#)
    } else if local_fixture {
        cfg_yaml.lines()
            .filter(|line| !line.starts_with("external-ui:") && !line.starts_with("external-ui-url:"))
            .map(|line| format!("{line}\n"))
            .collect()
    } else {
        cfg_yaml
    };

    let raw = (!is_clash).then_some(raw_body.as_str());
    let validate = || validate_mihomo(paths, &cfg_yaml, raw, started, timeout_override);
    let parallel_start = managed_meowz && timeout_override.is_some();
    if !parallel_start {
        validate()?;
    }

    // Both update and on use this path. A preview must never replace mihomo's YAML.
    let remaining = || timeout_override.map_or(Duration::from_secs(15), |seconds| {
        Duration::from_secs(seconds).saturating_sub(started.elapsed())
    });
    if !managed_meowz && matches!(crate::core::Core::preference(paths), Ok(crate::core::Core::MeowZ)) {
        if let Err(reason) = crate::system::core_switch::preview(
            paths, &cfg_yaml, (!is_clash).then_some(raw_body.as_str()), remaining(),
        ) {
            eprintln!("Не удалось подготовить профиль Breeze Core ({reason}). Обновляется только mihomo.");
        }
    }

    let mut files = Vec::new();
    if paths.config_yaml().try_exists().map_err(|e| e.to_string())? {
        let old = fs::read_to_string(paths.config_yaml()).map_err(|e| e.to_string())?;
        files.push((paths.cfg_dir.join("config.yaml.bak"), old));
    }
    let cache = accounts.entries.iter().find(|a| a.url == url).map(|a| a.cache(paths));
    files.push(accounts.refreshed(paths, &url, usage, title, from_cache)?);
    files.push((paths.subscription_url(), format!("{url}\n")));
    if let Some(p) = new_preset.filter(|s| !s.is_empty()) {
        files.push((paths.preset_txt(), format!("{p}\n")));
    }
    if let Some((before, after)) = rules_edit {
        if read_rules(paths)?.as_deref().unwrap_or_default() != before {
            return Err("Правила изменились. Откройте редактор заново".into());
        }
        files.push((paths.custom_rules(), after.to_owned()));
    }
    if managed_meowz {
        if !is_clash {
            files.push((paths.sub_txt(), raw_body.clone()));
        }
        files.push((paths.config_yaml(), cfg_yaml.clone()));
        if parallel_start {
            crate::system::core_switch::prepare_startup_update(
                paths, &cfg_yaml, raw, files, remaining(), validate,
            )?;
        } else {
            crate::system::core_switch::update_profile(
                paths, &cfg_yaml, raw, files, remaining(),
                new_preset.filter(|p| *p != get_preset(paths)),
            )?;
        }
        if let Some(path) = cache { let _ = fs::remove_file(path); }
        println!("Профиль Breeze Core обновлён");
        return Ok(());
    }
    if !is_clash {
        files.push((paths.sub_txt(), raw_body));
    }
    files.push((paths.config_yaml(), cfg_yaml));
    let live = matches!(apply, Apply::Reload) && is_mihomo_running();
    let mut attempted = false;
    let result = save_checked(paths, files, || {
        if live {
            attempted = true;
            if !reload_mihomo(paths) {
                return Err("Не удалось применить обновлённый профиль".into());
            }
        }
        Ok(())
    });
    if let Err(error) = result {
        // A timeout may mean the API applied the candidate without replying.
        if attempted && matches!(error, CommitError::Unchanged(_))
            && (!paths.config_yaml().exists() || !reload_mihomo(paths))
        {
            return Err(format!("{}; не удалось подтвердить восстановление профиля", error.message()));
        }
        return Err(error.message());
    }

    if let Some(path) = cache { let _ = fs::remove_file(path); }
    if new_url.is_some() {
        println!(
            "Ссылка подписки сохранена в {}",
            paths.subscription_url().display()
        );
    }
    println!("Конфиг обновлён успешно!");
    Ok(())
}

fn validate_mihomo(
    paths: &Paths,
    cfg_yaml: &str,
    raw: Option<&str>,
    started: Instant,
    timeout_override: Option<u64>,
) -> Result<(), String> {
    // Validate via mihomo -t in temp directory
    let work = crate::paths::PrivateDir::new(&env::temp_dir())
        .map_err(|e| format!("Ошибка создания temp dir: {e}"))?;
    let work_dir = &work.0;
    let tmp_cfg = work_dir.join("config.yaml");
    let tmp_sub = work_dir.join("sub.txt");
    let test_cfg = if let Some(raw_body) = raw {
        write_utf8_file(&tmp_sub, raw_body)
            .map_err(|e| format!("Ошибка записи sub.txt: {e}"))?;
        let replaced = cfg_yaml.replace(
            "    path: ./sub.txt",
            &format!("    path: {}", tmp_sub.to_string_lossy()),
        );
        let validate_path = work_dir.join("validate.yaml");
        write_utf8_file(&validate_path, &replaced)
            .map_err(|e| format!("Ошибка записи validate.yaml: {e}"))?;
        validate_path
    } else {
        write_utf8_file(&tmp_cfg, cfg_yaml)
            .map_err(|e| format!("Ошибка записи config.yaml: {e}"))?;
        tmp_cfg.clone()
    };

    println!("Проверяю конфиг через mihomo -t...");
    #[cfg(windows)]
    let mut cmd = crate::windows::hidden(&paths.mihomo_bin);
    #[cfg(not(windows))]
    let mut cmd = Command::new(&paths.mihomo_bin);
    cmd.env("GOGC", "50").env("GOMEMLIMIT", "64MiB").args(["-t", "-f"])
        .arg(&test_cfg)
        .arg("-d")
        .arg(&paths.cfg_dir);
    if raw.is_some() {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let existing = env::var("SAFE_PATHS").unwrap_or_default();
        let combined = if existing.is_empty() {
            work_dir.to_string_lossy().to_string()
        } else {
            format!("{existing}{sep}{}", work_dir.to_string_lossy())
        };
        cmd.env("SAFE_PATHS", combined);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Не удалось запустить {} -t: {e}", paths.mihomo_bin.display()))?;
    let status = if let Some(limit) = timeout_override {
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if started.elapsed() >= Duration::from_secs(limit) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Истекло время проверки подписки".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    } else {
        child.wait().map_err(|e| e.to_string())?
    };
    drop(work);

    if !status.success() {
        return Err("Проверка не прошла! Старый конфиг и ссылка сохранены.".into());
    }
    Ok(())
}

pub fn update_and_reload(
    paths: &Paths,
    new_url: Option<&str>,
    new_preset: Option<&str>,
) -> i32 {
    match try_update_and_reload(paths, new_url, new_preset) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

pub(crate) fn try_update_and_reload(
    paths: &Paths,
    new_url: Option<&str>,
    new_preset: Option<&str>,
) -> Result<(), String> {
    update(paths, UpdateRequest { url: new_url, preset: new_preset, ..Default::default() })
}

#[cfg(test)]
mod meow_fixtures;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_start_reconciles_old_modes_and_checks_breeze_tun() {
        let home = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
        let paths = Paths { cfg_dir: home.0.clone(), mihomo_bin: home.0.join("missing") };
        fs::create_dir(home.0.join("meowz")).unwrap();
        fs::write(paths.mode_txt(), "global\n").unwrap();
        let breeze = home.0.join("meowz/config.yaml");
        for (core, path) in [(Core::Mihomo, paths.config_yaml()), (Core::MeowZ, breeze.clone())] {
            fs::write(&path, "mode: 'direct'\ntun: {enable: true}\nrules: ['MATCH,REJECT']\n").unwrap();
            assert!(prepare_start_profile(&paths, core).unwrap());
            let (cfg, _) = read_profile(&path).unwrap();
            assert_eq!(cfg["mode"], "global");
            assert_eq!(cfg["rules"][0], "MATCH,REJECT");
        }
        for invalid in ["tun: {enable: false}\nrules: ['MATCH,REJECT']", "tun: {enable: true}\nrules: []"] {
            fs::write(&breeze, invalid).unwrap();
            assert!(prepare_start_profile(&paths, Core::MeowZ).is_err());
            assert_eq!(fs::read_to_string(&breeze).unwrap(), invalid);
        }
    }

    #[test]
    fn invalid_provider_keeps_previous_subscription_and_profile() {
        let home = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
        let paths = Paths { cfg_dir: home.0.clone(), mihomo_bin: home.0.join("missing") };
        let previous = "rules: ['MATCH,REJECT']\n";
        fs::write(paths.config_yaml(), previous).unwrap();
        fs::write(paths.subscription_url(), "https://old.invalid").unwrap();
        fs::write(paths.custom_rules(), "DOMAIN,local.invalid,DIRECT\n").unwrap();
        for body in ["proxies: []\n", "proxies: []\nrules: []\n"] {
            let cached = Subscription {
                body: body.into(), format: Format::Clash(None), usage: Default::default(), title: None,
            };
            let err = update_locked(&paths, accounts::Accounts::load(&paths).unwrap(), UpdateRequest {
                url: Some("https://new.invalid"),
                preset: Some("provider"),
                cached: Some(cached),
                ..UpdateRequest::startup()
            }).unwrap_err();
            assert!(err.contains("rules"), "{err}");
            assert_eq!(fs::read_to_string(paths.config_yaml()).unwrap(), previous);
            assert_eq!(fs::read_to_string(paths.subscription_url()).unwrap(), "https://old.invalid");
            assert!(!paths.preset_txt().exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn edited_rules_commit_with_both_profile_formats_and_reject_stale_edits() {
        for clash in [true, false] {
            let home = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
            let paths = Paths { cfg_dir: home.0.clone(), mihomo_bin: "/usr/bin/true".into() };
            let rule = "DOMAIN-SUFFIX,example.org,DIRECT\n";
            let update = |before, after| {
                let cached = Subscription {
                    body: "proxies: []\nrules:\n  - MATCH,REJECT\n".into(),
                    format: if clash { Format::Clash(None) } else { Format::Uri },
                    usage: Default::default(),
                    title: None,
                };
                update_locked(&paths, accounts::Accounts::load(&paths).unwrap(), UpdateRequest {
                    url: Some("https://example.invalid/test"),
                    preset: Some("custom"),
                    cached: Some(cached),
                    rules_edit: Some((before, after)),
                    ..UpdateRequest::startup()
                })
            };
            update("", rule).unwrap();
            let saved = fs::read_to_string(paths.config_yaml()).unwrap();
            assert!(saved.contains(rule.trim()));
            assert!(update("", "MATCH,DIRECT").unwrap_err().contains("Правила изменились"));
            assert_eq!(fs::read_to_string(paths.custom_rules()).unwrap(), rule);
            assert_eq!(fs::read_to_string(paths.config_yaml()).unwrap(), saved);
            update(rule, "").unwrap();
            assert!(!fs::read_to_string(paths.config_yaml()).unwrap().contains(rule.trim()));
        }
    }

    #[cfg(unix)]
    #[test]
    fn startup_waits_for_update_and_keeps_exclusive_access() {
        let home = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
        let paths = Paths { cfg_dir: home.0.clone(), mihomo_bin: home.0.join("missing") };
        fs::write(paths.cfg_dir.join("managed-core.txt"), "meowz").unwrap();
        let writer = update_lock(&paths).unwrap();
        assert!(update_lock(&paths).is_err());
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            drop(writer);
        });
        let startup = prepare_meowz_start(&paths, true).unwrap();
        release.join().unwrap();
        assert!(update_lock(&paths).is_err());
        drop(startup);
        // A concurrent fork can retain the descriptor briefly until exec.
        acquire_update_lock(&paths, Duration::from_secs(1)).unwrap();
    }

    #[test]
    fn profile_and_rules_roll_back_together_on_reload_failure() {
        let home = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
        let paths = Paths { cfg_dir: home.0.clone(), mihomo_bin: home.0.join("missing") };
        let catalogue = paths.cfg_dir.join("subscriptions.json");
        let previous = r#"[{"name":"Test","url":"https://example.invalid","updated_at":42}]"#;
        fs::write(&catalogue, previous).unwrap();
        let files = vec![
            (paths.custom_rules(), "new rules".into()),
            (paths.config_yaml(), "new profile".into()),
            (catalogue.clone(), previous.replace("42", "99")),
        ];
        fs::write(paths.config_yaml(), "original").unwrap();
        let result = save_checked(&paths, files, || Err("reload failed".into()));
        assert!(matches!(result, Err(CommitError::Unchanged(_))));
        assert_eq!(fs::read_to_string(catalogue).unwrap(), previous);
        assert!(!paths.custom_rules().exists());
        assert_eq!(fs::read_to_string(paths.config_yaml()).unwrap(), "original");
    }

    #[test]
    fn failed_core_install_restores_wintun() {
        let home = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
        let stage = crate::paths::PrivateDir::new(&home.0).unwrap();
        let dll = home.0.join("wintun.dll");
        let replacement = stage.0.join("wintun.dll");
        fs::write(&dll, [0xff, 1]).unwrap();
        fs::write(&replacement, [0xff, 2]).unwrap();
        let files = vec![
            (dll.clone(), replacement),
            (home.0.join("meowz.exe"), stage.0.join("missing.exe")),
        ];
        assert!(commit_files(stage, files).is_err());
        assert_eq!(fs::read(dll).unwrap(), [0xff, 1]);
        assert!(!home.0.join("meowz.exe").exists());
    }

    #[test]
    fn failed_commit_restores_subscription() {
        let work = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
        let paths = Paths { cfg_dir: work.0.clone(), mihomo_bin: work.0.join("missing") };
        let url = paths.subscription_url();
        fs::write(&url, "old").unwrap();
        let files = vec![
            (url.clone(), "new".into()),
            (paths.sub_txt(), "data".into()),
            (work.0.join("missing/config.yaml"), "cfg".into()),
        ];
        assert!(save_config(&paths, files).is_err());
        assert_eq!(fs::read_to_string(url).unwrap(), "old");
        assert!(!paths.sub_txt().exists());
        assert!(update(&paths, UpdateRequest { url: Some("http://example.org"), ..Default::default() })
            .unwrap_err().contains("HTTPS"));
        assert!(!paths.api_secret().exists());
    }
}
