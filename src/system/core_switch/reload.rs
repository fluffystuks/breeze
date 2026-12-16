use super::{prepare, restore_groups, tun_enabled, PlatformService, Result, Service};
#[cfg(target_os = "linux")]
use super::linux_backend;
#[cfg(target_os = "macos")]
use super::runtime_service;
use crate::api::api_request;
use crate::config::{meowz, save_config};
use crate::core::Core;
use crate::paths::{write_utf8_file, Paths};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::time::Duration;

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
    timeout: Duration,
) -> Result<()> {
    #[cfg(target_os = "macos")]
    runtime_service(paths)?;
    let home = paths.cfg_dir.join("meowz");
    if PlatformService(paths).running()?.is_none() {
        let candidate = meowz::adapt_profile(paths, yaml)?;
        let staged = prepare(paths, &candidate, &Core::MeowZ.binary(paths), raw, timeout)?;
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
    let candidate = meowz::adapt_profile(paths, yaml)?;
    // A running legacy profile still serves its old UI until the next start.
    // Compare every other field as before and persist the migration atomically.
    let migrated = migrate_dashboard(&active)?;
    let active = migrated.as_deref().unwrap_or(&active);
    let rules_changed = rules_only_reload(active, &candidate)?;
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
        timeout,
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
    let mut files = files;
    if migrated.is_some() {
        files.push((config, candidate.clone()));
    }
    let Some(raw) = raw else {
        return save_config(paths, files);
    };
    check_provider_update(active, &candidate)?;
    refresh_subscription(
        &mut service,
        &home.join("sub.txt"),
        raw,
        || api_request(paths, "PUT", "/providers/proxies/sub", None, 5).map(|_| ()),
        || save_config(paths, files),
    )
}

fn migrate_dashboard(active: &str) -> Result<Option<String>> {
    if !active.lines().any(|line| line == "external-ui: ui") {
        return Ok(None);
    }
    let mut cfg: serde_yaml_ng::Value = serde_yaml_ng::from_str(active)
        .map_err(|_| "Некорректный профиль MeowZ".to_string())?;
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
    assert_eq!(rules_only_reload(&next, &active.replace(": ui", ": ../ui")), Ok(false));
    assert!(rules_only_reload(&next, &next.replace("mode: rule", "mode: direct")).is_err());
    assert!(migrate_dashboard(&next).unwrap().is_none());
}

pub(super) fn rules_only_reload(active: &str, candidate: &str) -> Result<bool> {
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

pub(super) fn reload_rules(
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

pub(super) fn check_provider_update(active: &str, candidate: &str) -> Result<()> {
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
