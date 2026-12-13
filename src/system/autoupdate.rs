#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::Command;
use std::{env, fs, io};

#[cfg(target_os = "macos")]
use super::macos_launch_agent_path;
use crate::paths::{read_trimmed, write_utf8_file, Paths};
#[cfg(windows)]
use crate::windows::install_launcher;

pub fn cmd_autoupdate(paths: &Paths, args: &[String]) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("status");
    let result = match sub {
        _ if sub == "on" || (!sub.is_empty() && sub.bytes().all(|c| c.is_ascii_digit())) => {
            let hours = args.get(1).and_then(|value| value.parse::<u64>().ok())
                .or_else(|| sub.parse().ok()).unwrap_or(2).clamp(1, 168);
            env::current_exe()
                .and_then(|exe| enable_subscription_updates(paths, &exe, hours))
                .and_then(|()| write_utf8_file(&paths.autoupdate_hours(), &format!("{hours}\n")))
                .map(|()| println!("Автообновление подписки включено (каждые {hours} ч.)"))
        }
        "off" => disable_subscription_updates()
            .and_then(|()| remove_update_file(&paths.autoupdate_hours()))
            .map(|()| println!("Автообновление подписки выключено")),
        "status" => subscription_updates_registered().map(|enabled| {
            if enabled {
                let interval = read_trimmed(&paths.autoupdate_hours())
                    .map(|hours| format!(" (каждые {hours} ч.)")).unwrap_or_default();
                println!("Автообновление подписки: включено{interval}");
            } else {
                println!("Автообновление подписки: выключено");
            }
        }),
        _ => {
            eprintln!("Использование: vpn autoupdate <on [часы]|off|status>");
            return 1;
        }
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
  <key>EnvironmentVariables</key><dict><key>MIHOMO_DIR</key><string>{}</string></dict>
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
    if hours > 23 {
        return Err(io::Error::other("Планировщик Windows поддерживает почасовой интервал от 1 до 23 часов"));
    }
    let launcher = install_launcher(paths)?;
    update_scheduler_command(Command::new("schtasks.exe").args([
        "/Create", "/F", "/SC", "HOURLY", "/MO", &hours.to_string(),
        "/TN", "mihomo-lite-autoupdate", "/TR", &format!(r#""{}" update "{}""#, launcher.display(), exe.display()),
    ]))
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
        "[Service]\nType=oneshot\nEnvironment={cfg}\nExecStart={exe} update\n"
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
