use super::{prepare, restore_groups, tun_enabled, PlatformService, Result, Service};
#[cfg(target_os = "linux")]
use super::linux_backend;
#[cfg(target_os = "macos")]
use super::runtime_service;
use crate::api::api_request;
use crate::config::{meowz, save_config, CommitError};
use crate::core::Core;
use crate::paths::{write_utf8_file, Paths};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::time::Duration;

pub(crate) fn check_provider_session(paths: &Paths, preset: &str) -> Result<()> {
    if !tun_enabled(paths, preset) {
        return Err(format!(
            "Пресет {preset} недоступен для Breeze Core. Выполните vpn core mihomo, затем vpn preset {preset}"
        ));
    }
    #[cfg(target_os = "macos")]
    runtime_service(paths)?;
    #[cfg(target_os = "linux")]
    linux_backend::check_home(paths)?;
    Ok(())
}

// Startup holds update.lock. Both checks use private staging directories,
// and install_profile rechecks that the service is still stopped before commit.
pub(crate) fn prepare_startup_update(
    paths: &Paths,
    yaml: &str,
    raw: Option<&str>,
    files: Vec<(std::path::PathBuf, String)>,
    timeout: Duration,
    validate_mihomo: impl FnOnce() -> Result<()> + Send,
) -> Result<()> {
    let deadline = std::time::Instant::now() + timeout;
    let staged = check_both_profiles(validate_mihomo, || {
        let candidate = meowz::adapt_profile(paths, yaml)?;
        let remaining = deadline.checked_duration_since(std::time::Instant::now())
            .ok_or("Истекло время подготовки Breeze Core")?;
        let (staged, _) = prepare(paths, candidate, &Core::MeowZ.binary(paths), raw, remaining)?;
        Ok(staged)
    })?;
    install_profile(paths, &mut PlatformService(paths), staged, files, None)
}

fn check_both_profiles<T>(
    mihomo: impl FnOnce() -> Result<()> + Send,
    breeze: impl FnOnce() -> Result<T>,
) -> Result<T> {
    std::thread::scope(|scope| {
        let check = scope.spawn(mihomo);
        let staged = breeze();
        check.join().map_err(|_| "Ошибка потока проверки mihomo")??;
        staged
    })
}

#[test]
fn startup_requires_both_checks_before_install() {
    assert_eq!(check_both_profiles(|| Ok(()), || Ok(42)), Ok(42));
    assert_eq!(check_both_profiles(|| Err("mihomo".into()), || Ok(42)), Err("mihomo".into()));
    assert_eq!(check_both_profiles(|| Ok(()), || Err::<(), _>("breeze".into())), Err("breeze".into()));
}

pub(crate) fn update_profile(
    paths: &Paths,
    yaml: &str,
    raw: Option<&str>,
    files: Vec<(std::path::PathBuf, String)>,
    timeout: Duration,
    changed_preset: Option<&str>,
) -> Result<()> {
    #[cfg(target_os = "macos")]
    runtime_service(paths)?;
    let home = paths.cfg_dir.join("meowz");
    let mut service = PlatformService(paths);
    let running = service.running()?;
    if running.is_none() || (changed_preset.is_some() && running == Some(Core::MeowZ)) {
        let candidate = meowz::adapt_profile(paths, yaml)?;
        let (staged, _) = prepare(paths, candidate, &Core::MeowZ.binary(paths), raw, timeout)?;
        let restart = changed_preset.filter(|_| running.is_some());
        return install_profile(paths, &mut service, staged, files, restart);
    }
    let active = fs::read_to_string(home.join("config.yaml")).map_err(|e| e.to_string())?;
    let candidate = meowz::adapt_profile(paths, yaml)?;
    // A running legacy profile still serves its old UI until the next start.
    // Compare every other field as before and persist the migration atomically.
    let migrated = migrate_dashboard(&active)?;
    let active = migrated.as_deref().unwrap_or(&active);
    let source = home.join("sub.txt");
    let action = profile_update(active, &candidate, raw.map(|new| (source.as_path(), new)))?;
    let config = std::path::absolute(home.join("config.yaml")).map_err(|e| e.to_string())?;
    if service.running()? != Some(Core::MeowZ) {
        return Err(
            "Для проверки выбора серверов при обновлении запустите управляемый Breeze Core".into(),
        );
    }
    let (staged, candidate) = prepare(paths, candidate, &Core::MeowZ.binary(paths), raw, timeout)?;
    if action == Update::Restart {
        let preset = crate::presets::get_preset(paths);
        return install_profile(paths, &mut service, staged, files, Some(&preset));
    }
    if action == Update::Reload {
        return reload_profile(
            &mut service,
            &config,
            &candidate,
            || {
                api_request(
                    paths,
                    "PUT",
                    "/configs",
                    Some(&json!({"path":config})),
                    5,
                )?;
                crate::api::wait_for_tun(paths)
            },
            || save_config(paths, files),
        );
    }
    let mut files = files;
    if migrated.is_some() {
        files.push((config, candidate));
    }
    let Some(raw) = raw else {
        return save_config(paths, files);
    };
    refresh_subscription(
        &mut service,
        &source,
        raw,
        || api_request(paths, "PUT", "/providers/proxies/sub", None, 5).map(|_| ()),
        || save_config(paths, files),
    )
}

pub(super) fn install_profile(
    paths: &Paths,
    service: &mut impl Service,
    staged: crate::paths::PrivateDir,
    files: Vec<(std::path::PathBuf, String)>,
    restart: Option<&str>,
) -> Result<()> {
    let home = paths.cfg_dir.join("meowz");
    let rules = staged.0.join("rule-sets");
    let target = home.join("rule-sets");
    if home.is_symlink() || target.is_symlink() || rules.is_symlink() {
        return Err("Недопустимая ссылка на каталог Breeze Core".into());
    }
    let mut prepared = vec![(home.join("config.yaml"), staged.0.join("config.yaml"))];
    if staged.0.join("sub.txt").is_file() {
        prepared.push((home.join("sub.txt"), staged.0.join("sub.txt")));
    }
    if rules.is_dir() {
        fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        for entry in fs::read_dir(rules).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let dest = target.join(entry.file_name());
            if !entry.file_type().map_err(|e| e.to_string())?.is_file() || dest.is_symlink() {
                return Err("Ожидался обычный файл списка правил".into());
            }
            if dest.is_file() && fs::read(&dest).map_err(|e| e.to_string())?
                == fs::read(entry.path()).map_err(|e| e.to_string())?
            {
                continue;
            }
            prepared.push((dest, entry.path()));
        }
    }
    for (i, (dest, body)) in files.into_iter().enumerate() {
        let new = staged.0.join(format!("pending-{i}"));
        write_utf8_file(&new, &body).map_err(|e| e.to_string())?;
        prepared.push((dest, new));
    }
    let Some(preset) = restart else {
        if service.running()?.is_some() {
            return Err("Во время проверки запустилось ядро".into());
        }
        return crate::config::commit_files(staged, prepared);
    };
    if service.running()? != Some(Core::MeowZ) {
        return Err("Во время проверки изменилось активное ядро".into());
    }
    let original = service.groups()?;
    let mut expected = original.clone();
    if preset != crate::presets::get_preset(paths) {
        use serde_yaml_ng::Value;
        let groups_in = |file: &Path| -> Result<Value> {
            let yaml = fs::read_to_string(file).map_err(|e| e.to_string())?;
            serde_yaml_ng::from_str(&yaml).map_err(|_| "Некорректный профиль Breeze Core".into())
        };
        let before = groups_in(&home.join("config.yaml"))?;
        let after = groups_in(&staged.0.join("config.yaml"))?;
        let has_group = |profile: &Value, name: &str| {
            profile.get("proxy-groups").and_then(Value::as_sequence)
                .is_some_and(|groups| groups.iter().any(|group| group["name"] == name))
        };
        expected.retain(|name, _| !has_group(&before, name) || has_group(&after, name));
    }
    service.stop(Core::MeowZ)?;
    let result = crate::config::commit_checked(staged, prepared, || {
        if let Err(cause) = super::start_checked(service, Core::MeowZ, &expected) {
            service.stop(Core::MeowZ).map_err(|e| format!("{cause}. Ошибка остановки: {e}"))?;
            return Err(cause);
        }
        Ok(())
    });
    match result {
        Ok(()) => Ok(()),
        Err(CommitError::Incomplete(cause)) => Err(cause),
        Err(CommitError::Unchanged(cause)) => {
            super::start_checked(service, Core::MeowZ, &original)
                .map_err(|e| format!("{cause}. Не удалось вернуть Breeze Core: {e}"))?;
            Err(format!("{cause}. Прежний профиль восстановлен"))
        }
    }
}

fn migrate_dashboard(active: &str) -> Result<Option<String>> {
    if !active.lines().any(|line| line == "external-ui: ui") {
        return Ok(None);
    }
    let mut cfg: serde_yaml_ng::Value = serde_yaml_ng::from_str(active)
        .map_err(|_| "Некорректный профиль Breeze Core".to_string())?;
    if cfg["external-ui"] != "ui" {
        return Ok(None);
    }
    cfg["external-ui"] = "../ui".into();
    serde_yaml_ng::to_string(&cfg).map(Some).map_err(|_| "Ошибка сериализации YAML".into())
}

#[test]
fn migrate_only_dashboard() {
    let active = "external-ui: ui\nrules: [MATCH]\nmode: rule";
    let next = migrate_dashboard(active).unwrap().unwrap();
    let yaml = active.replace(": ui", ": ../ui");
    let candidate = meowz::AdaptedProfile { document: serde_yaml_ng::from_str(&yaml).unwrap(), yaml };
    let action = profile_update(&next, &candidate, None).unwrap();
    assert_eq!(action, Update::Unchanged);
    assert!(migrate_dashboard(&next).unwrap().is_none());
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Update {
    Unchanged,
    Reload,
    Restart,
}

pub(super) fn profile_update(
    active: &str,
    candidate: &meowz::AdaptedProfile,
    subscription: Option<(&Path, &str)>,
) -> Result<Update> {
    let after = candidate.document.as_mapping().ok_or("Некорректный профиль Breeze Core")?;
    let new_rules = crate::config::require_rules(after.get("rules"))?;
    if active != candidate.yaml {
        let mut before = serde_yaml_ng::from_str::<serde_yaml_ng::Mapping>(active)
            .map_err(|_| "Некорректный профиль Breeze Core")?;
        let old_rules = before.remove("rules");
        // Inline subscriptions can rotate endpoints and group membership together.
        // Leave provider files and listener, DNS and TUN settings out of this path.
        let mut inline_changed = false;
        if subscription.is_none() && before.contains_key("proxies") && after.contains_key("proxies") {
            for field in ["proxies", "proxy-groups"] {
                if before.get(field) != after.get(field) {
                    inline_changed = true;
                    match after.get(field) {
                        Some(value) => { before.insert(field.into(), value.clone()); }
                        None => { before.remove(field); }
                    }
                }
            }
        }
        if before.len() + 1 != after.len()
            || before.iter().any(|(key, value)| after.get(key) != Some(value))
        {
            return Ok(Update::Restart);
        }
        if inline_changed || old_rules.as_ref() != Some(new_rules) {
            let changed = subscription.is_some_and(|(source, new)| {
                fs::read_to_string(source).as_deref().ok() != Some(new)
            });
            let action = if changed { Update::Restart } else { Update::Reload };
            return Ok(action);
        }
    }
    // Both mappings and rules match. Only a local file provider can refresh in place.
    if subscription.is_some() {
        let sub = after.get("proxy-providers").and_then(|providers| providers.get("sub"));
        if !sub.is_some_and(|s| s["type"] == "file" && s["path"] == "./sub.txt") {
            return Err("Отсутствует файловый провайдер sub".into());
        }
    }
    Ok(Update::Unchanged)
}

pub(super) fn reload_profile(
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

pub(super) fn refresh_subscription(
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

pub(super) fn replace_subscription(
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
