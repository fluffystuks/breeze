#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::Command;
#[cfg(target_os = "linux")]
use std::env;
use std::{fs, io};

#[cfg(target_os = "macos")]
use super::macos_launch_agent_path;
use crate::paths::{read_trimmed, write_utf8_file, Paths};
#[cfg(windows)]
use crate::windows::install_launcher;

pub(super) const MAX_HOURS: u64 = 168;

#[derive(Debug, PartialEq)]
enum AutoUpdate {
    On(u64),
    Off,
    Status,
}

pub(crate) fn update_hours(value: &str) -> Option<u64> {
    value.parse::<u64>().ok()
        .filter(|hours| value.bytes().all(|b| b.is_ascii_digit()) && (1..=MAX_HOURS).contains(hours))
}

fn parse_autoupdate(args: &[String]) -> Result<AutoUpdate, String> {
    let value = match args {
        [] => return Ok(AutoUpdate::Status),
        [sub] if sub == "status" => return Ok(AutoUpdate::Status),
        [sub] if sub == "off" => return Ok(AutoUpdate::Off),
        [sub] if sub == "on" => return Ok(AutoUpdate::On(2)),
        [sub, value] if sub == "on" => value,
        [value] => value,
        _ => return Err("Использование: vpn autoupdate [on [часы]|часы|off|status]".into()),
    };
    update_hours(value)
        .map(AutoUpdate::On)
        .ok_or_else(|| format!("Интервал автообновления должен быть целым числом от 1 до {MAX_HOURS} часов"))
}

pub fn cmd_autoupdate(paths: &Paths, args: &[String]) -> i32 {
    let command = match parse_autoupdate(args) {
        Ok(command) => command,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let result = match command {
        AutoUpdate::On(hours) => {
            crate::paths::client_executable()
                .and_then(|exe| enable_subscription_updates(paths, &exe, hours))
                .and_then(|()| write_utf8_file(&paths.autoupdate_hours(), &format!("{hours}\n")))
                .map(|()| println!("Автообновление подписки включено (каждые {hours} ч.)"))
        }
        AutoUpdate::Off => disable_subscription_updates()
            .and_then(|()| remove_update_file(&paths.autoupdate_hours()))
            .map(|()| println!("Автообновление подписки выключено")),
        AutoUpdate::Status => subscription_updates_registered().map(|enabled| {
            if enabled {
                let interval = read_trimmed(&paths.autoupdate_hours())
                    .map(|hours| format!(" (каждые {hours} ч.)")).unwrap_or_default();
                println!("Автообновление подписки: включено{interval}");
            } else {
                println!("Автообновление подписки: выключено");
            }
        }),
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
  <key>EnvironmentVariables</key><dict><key>MIHOMO_SCHEDULED</key><string>1</string><key>MIHOMO_DIR</key><string>{}</string></dict>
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
    use base64::Engine;

    let launcher = install_launcher(paths)?;
    let script = include_str!("../../windows/autoupdate.ps1");
    let encoded = base64::engine::general_purpose::STANDARD
        .encode(script.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
    let output = crate::windows::hidden("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
        .env("MIHOMO_LAUNCHER", launcher)
        .env("MIHOMO_CLIENT", exe)
        .env("MIHOMO_UPDATE_HOURS", hours.to_string())
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim()));
    }
    Ok(())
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
        "[Service]\nType=oneshot\nEnvironment={cfg}\nEnvironment=MIHOMO_SCHEDULED=1\nExecStart={exe} update\n"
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

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<AutoUpdate, String> {
        let args: Vec<_> = args.iter().map(|arg| arg.to_string()).collect();
        parse_autoupdate(&args)
    }

    #[test]
    fn accepts_default_explicit_and_short_intervals() {
        assert_eq!(parse(&[]), Ok(AutoUpdate::Status));
        assert_eq!(parse(&["status"]), Ok(AutoUpdate::Status));
        assert_eq!(parse(&["off"]), Ok(AutoUpdate::Off));
        assert_eq!(parse(&["on"]), Ok(AutoUpdate::On(2)));
        assert_eq!(parse(&["on", "6"]), Ok(AutoUpdate::On(6)));
        assert_eq!(parse(&["4"]), Ok(AutoUpdate::On(4)));
    }

    #[test]
    fn enforces_weekly_limit_in_both_forms() {
        let max = 168;
        for hours in [1, 23, 24, 25, 167, max] {
            let text = hours.to_string();
            assert_eq!(parse(&[&text]), Ok(AutoUpdate::On(hours)));
            assert_eq!(parse(&["on", &text]), Ok(AutoUpdate::On(hours)));
        }
        let above = (max + 1).to_string();
        for bad in ["", "abc", "-1", "+1", "0", "1.5", " 6", "18446744073709551616", &above] {
            assert!(parse(&[bad]).is_err(), "{bad:?}");
            assert!(parse(&["on", bad]).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn rejects_extra_arguments() {
        assert!(parse(&["on", "2", "3"]).is_err());
        for sub in ["4", "off", "status"] {
            assert!(parse(&[sub, "6"]).is_err());
        }
    }
}
