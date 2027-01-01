use super::Result;
use crate::config::meowz;
use crate::core::Core;
use crate::paths::{write_utf8_file, Paths, PrivateDir};
use serde_yaml_ng::Value;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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
    let candidate = meowz::adapt_profile(paths, yaml)?;
    let binary = Core::MeowZ.binary(paths);
    if binary.is_file() {
        prepare(paths, candidate, &binary, pending_sub, timeout)?;
    }
    Ok(())
}

// Copy only referenced regular files. Do not copy the subscription URL, logs,
// API state, caches or the contents of arbitrary paths from a provider.
pub(super) fn prepare(
    paths: &Paths,
    candidate: meowz::AdaptedProfile,
    binary: &Path,
    pending_sub: Option<&str>,
    timeout: Duration,
) -> Result<(PrivateDir, String)> {
    let deadline = Instant::now() + timeout;
    let meowz::AdaptedProfile { yaml, document: cfg } = candidate;
    crate::config::require_rules(cfg.get("rules"))?;
    let dir = PrivateDir::new(&paths.cfg_dir).map_err(|e| e.to_string())?;
    let mut missing = Vec::new();
    // A warm profile needs neither bundled preset. Parse each at most once per preparation.
    let bundled = |yaml: &'static str, error: &'static str| {
        std::cell::LazyCell::new(move || serde_yaml_ng::from_str::<Value>(yaml).map_err(|_| error.to_owned()))
    };
    let lite = bundled(crate::presets::PRESET_SMART_RU_LITE_YAML, "Ошибка пресета smart-ru-lite");
    let full = bundled(crate::presets::PRESET_SMART_RU_YAML, "Ошибка пресета smart-ru");
    let home = paths.cfg_dir.join("meowz");
    let managed = super::managed(paths)? == Core::MeowZ;
    for section in ["proxy-providers", "rule-providers"] {
        let Some(items) = cfg.get(section) else {
            continue;
        };
        for (name, spec) in items.as_mapping().ok_or("Некорректные провайдеры")?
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
            let dest = dir.0.join(safe);
            fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
            let rule = section == "rule-providers";
            let mut source = paths.cfg_dir.join(safe);
            // Keep comparing against mihomo's lists when present. A cold selection
            // may have populated only MeowZ's private directory.
            if managed
                && rule
                && matches!(fs::symlink_metadata(&source),
                Err(e) if e.kind() == io::ErrorKind::NotFound)
            {
                if home.is_symlink() {
                    return Err("Недопустимая ссылка на каталог Breeze Core".into());
                }
                source = home.join(safe);
            }
            if source.parent().unwrap().is_symlink() {
                return Err("Ожидался обычный каталог провайдера".into());
            }
            match fs::symlink_metadata(&source) {
                Ok(meta) if meta.is_file() => {
                    fs::copy(source, dest).map_err(|e| format!("{}: {e}", safe.display()))?;
                }
                Ok(_) => return Err("Ожидался обычный файл провайдера".into()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    // Only bootstrap bundled lists. Never request a subscription-supplied URL.
                    let matches = |preset: &Result<Value>| -> Result<bool> {
                        let cfg = preset.as_ref().map_err(Clone::clone)?;
                        Ok(cfg["rule-providers"].get(name) == Some(spec))
                    };
                    if rule && (matches(&lite)? || (super::FULL_SMART_RU && matches(&full)?)) {
                        let url = spec["url"].as_str().ok_or("Нет URL списка правил")?;
                        missing.push((dest, url.to_owned()));
                    } else {
                        return Err(format!(
                            "Нет локального файла провайдера {}",
                            safe.display()
                        ));
                    }
                }
                Err(e) => return Err(format!("{}: {e}", safe.display())),
            }
        }
    }
    // The full provider payload is no longer needed during downloads or validation.
    drop(cfg);
    download_rules(missing, deadline)?;
    write_utf8_file(&dir.0.join("config.yaml"), &yaml).map_err(|e| e.to_string())?;
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .ok_or("Истекло время подготовки Breeze Core")?;
    validate(binary, &dir.0, remaining)?;
    write_utf8_file(&dir.0.join(".managed-by-vpn"), "meowz\n").map_err(|e| e.to_string())?;
    Ok((dir, yaml))
}

fn download_rules(missing: Vec<(std::path::PathBuf, String)>, deadline: Instant) -> Result<()> {
    if missing.is_empty() {
        return Ok(());
    }
    println!(
        "Загружаю недостающие списки правил ({})...",
        missing.len()
    );
    let agent = ureq::AgentBuilder::new().https_only(true).build();
    let mut jobs = Vec::new();
    for (dest, url) in missing {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let agent = agent.clone();
        // DNS can outlive the deadline. Workers never write to the profile.
        std::thread::spawn(move || {
            let _ = tx.send(fetch_rule(&agent, &url, deadline));
        });
        jobs.push((dest, rx));
    }
    for (dest, rx) in jobs {
        let name = dest.file_name().unwrap().to_string_lossy();
        let data = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| format!("Истекло время загрузки {name}"))?
            .map_err(|e| format!("Не удалось загрузить {name}: {e}"))?;
        fs::write(&dest, data).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

fn fetch_rule(agent: &ureq::Agent, url: &str, deadline: Instant) -> Result<Vec<u8>> {
    const MAX: u64 = 16 * 1024 * 1024;
    let timeout = deadline
        .checked_duration_since(Instant::now())
        .ok_or("таймаут")?;
    let response = agent
        .get(url)
        .timeout(timeout)
        .call()
        .map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    response
        .into_reader()
        .take(MAX + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.is_empty() || data.len() as u64 > MAX {
        return Err("некорректный размер списка".into());
    }
    if url.ends_with(".mrs") {
        if !data.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
            return Err("ожидался список MRS в формате Zstandard".into());
        }
    } else {
        let yaml: Value = serde_yaml_ng::from_slice(&data).map_err(|_| "ошибка YAML списка")?;
        if yaml["payload"].as_sequence().is_none_or(Vec::is_empty) {
            return Err("пустой список правил".into());
        }
    }
    Ok(data)
}

pub(in crate::system) fn validate(binary: &Path, home: &Path, timeout: Duration) -> Result<()> {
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
            Ok(Some(s)) => {
                let output = fs::read(&log_path).unwrap_or_default();
                let detail = rejection_detail(&String::from_utf8_lossy(&output));
                return Err(format!("Ядро отклонило конфигурацию ({s}): {detail}"));
            }
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Не удалось дождаться проверки конфигурации".into());
            }
        }
    }
}

// Never echo raw parser output. It can contain whole lines from the subscription.
fn rejection_detail(log: &str) -> String {
    let line = log
        .lines()
        .rev()
        .find_map(|s| s.strip_prefix("Error: "))
        .unwrap_or(log);
    let lower = line.to_ascii_lowercase();
    let mut location = String::new();
    for prefix in ["proxies[", "proxy-groups[", "rules item "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if let Some((n, _)) = rest.split_once(if prefix.ends_with('[') { ']' } else { ':' }) {
                if let Ok(index) = n.parse::<u32>() {
                    location = if prefix == "rules item " {
                        format!("правило №{index}, ")
                    } else {
                        format!("{prefix}{index}], ")
                    };
                }
            }
        }
    }
    let reason = [
        ("vision mux.cool only supports udp", "Vision с Mux.Cool не поддерживает only-tcp"),
        ("vision is incompatible with sing-mux", "несовместимые Vision и sing-mux"),
        ("mux option 'padding' is sing-mux only", "Mux.Cool не поддерживает padding"),
        ("invalid uuid", "некорректный UUID"),
        ("unknown proxy or group", "неизвестный узел или группа"),
        ("unknown rule type", "неизвестный тип правила"),
        ("failed to parse proxy group", "ошибка разбора группы"),
        ("not found for group", "не найден участник группы"),
        ("public-key", "ошибка public-key"),
        ("short-id", "ошибка short-id"),
        ("fingerprint", "ошибка fingerprint"),
        ("proxy-provider", "ошибка провайдера узлов"),
        ("rule-provider", "ошибка провайдера правил"),
        ("static proxy parse failure", "ошибка разбора узла"),
        ("yaml", "ошибка YAML"),
    ]
    .into_iter()
    .find(|(needle, _)| lower.contains(needle))
    .map(|(_, msg)| msg)
    .unwrap_or("причина не распознана");
    format!("{location}{reason}")
}

#[test]
fn rejection_keeps_only_known_fields() {
    assert_eq!(
        rejection_detail("Error: private: mux option 'padding' is sing-mux only (smux/yamux/h2mux)"),
        "Mux.Cool не поддерживает padding"
    );
    assert_eq!(
        rejection_detail("Error: private: vless: flow xtls-rprx-vision is incompatible with sing-mux (smux/yamux/h2mux)"),
        "несовместимые Vision и sing-mux"
    );
    assert_eq!(
        rejection_detail("Error: proxies[0] 'private' (type 'vless'): invalid uuid: token"),
        "proxies[0], некорректный UUID"
    );
    assert_eq!(
        rejection_detail("Error: rules item 12: secret: unknown proxy or group 'private'"),
        "правило №12, неизвестный узел или группа"
    );
    assert_eq!(
        rejection_detail("Error: proxies[secret] https://example.invalid/token"),
        "причина не распознана"
    );
}
