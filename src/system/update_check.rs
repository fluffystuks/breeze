use std::{fs, io};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::paths::{write_utf8_file, Paths, GITHUB_REPO, RELEASE_CHANNEL, VERSION};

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

pub fn is_update_check_enabled(paths: &Paths) -> io::Result<bool> {
    match fs::symlink_metadata(paths.update_check_off()) {
        Ok(meta) if meta.is_file() => Ok(false),
        Ok(_) => Err(io::Error::other("update-check.off должен быть обычным файлом")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

pub fn set_update_check_enabled(paths: &Paths, enabled: bool) -> io::Result<()> {
    let flag = paths.update_check_off();
    if enabled {
        match fs::remove_file(flag) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    } else if is_update_check_enabled(paths)? {
        write_utf8_file(&flag, "")
    } else {
        Ok(())
    }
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
        .https_only(true)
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
        .all(|p| p.parse::<u32>().is_ok() && p.bytes().all(|b| b.is_ascii_digit()))
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

pub fn check_client_update(paths: &Paths) -> Option<String> {
    let checked_at = now_unix_secs();
    let remote = fetch_remote_version(4)?;
    let has_update = is_version_greater(&remote, VERSION);
    let mut state = read_update_state(paths);
    state.checked_at = checked_at;
    state.latest_version = remote.clone();
    if has_update {
        state.notified_version = remote.clone();
    }
    write_update_state(paths, &state);
    Some(if has_update { remote } else { String::new() })
}

pub(super) fn check_on_start(paths: &Paths) {
    if matches!(is_update_check_enabled(paths), Ok(true))
        && check_client_update(paths).is_some_and(|version| !version.is_empty())
    {
        show_update_hint(paths);
    }
}

pub(super) fn show_update_hint(paths: &Paths) {
    if !matches!(is_update_check_enabled(paths), Ok(true)) {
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

pub fn cmd_update_check(paths: &Paths, arg: &str) -> i32 {
    let result = match arg {
        "on" | "off" => {
            let enabled = arg == "on";
            set_update_check_enabled(paths, enabled).map(|()| enabled)
        }
        "" | "status" => is_update_check_enabled(paths),
        _ => {
            eprintln!("Использование: vpn update-check [on|off|status]");
            return 1;
        }
    };
    match result {
        Ok(enabled) => {
            let state = if enabled { "включена" } else { "выключена" };
            println!("Автопроверка обновлений клиента: {state}");
            0
        }
        Err(e) => {
            eprintln!("Ошибка автопроверки обновлений клиента ({}): {e}", paths.update_check_off().display());
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version_compare() {
        assert!(is_version_greater("1.0.1", "1.0.0"));
        assert!(is_version_greater("1.2.0", "1.1.9"));
        assert!(is_version_greater("v2.0.0", "1.9.9"));
        assert!(!is_version_greater("1.0.0", "1.0.0"));
        assert!(!is_version_greater("0.9.9", "1.0.0"));
    }
}
