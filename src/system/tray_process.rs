#[cfg(any(not(windows), test))]
use std::process::Command;
use std::process::Stdio;
use std::path::Path;
use std::io;
#[cfg(target_os = "macos")]
use std::fs;
#[cfg(not(target_os = "linux"))]
use std::path::PathBuf;

#[cfg(target_os = "macos")]
use super::macos_launch_agent_path;
#[cfg(target_os = "macos")]
use crate::paths::write_utf8_file;
use crate::paths::Paths;
#[cfg(windows)]
use crate::windows::{hidden, install_launcher};

pub fn is_tray_running() -> bool {
    #[cfg(unix)]
    {
        Command::new("pgrep")
            .args(["-f", "tray run"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    #[cfg(windows)]
    {
        hidden("powershell.exe")
            .args([
                "-NoProfile",
                "-Command",
                "if (Get-CimInstance Win32_Process -Filter \"Name='vpn.exe'\" | Where-Object { $_.CommandLine -like '*tray run*' }) { exit 0 } else { exit 1 }",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

pub fn stop_tray() {
    #[cfg(unix)]
    {
        let _ = Command::new("pkill")
            .args(["-f", "tray run"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    #[cfg(windows)]
    {
        let _ = hidden("powershell.exe")
            .args([
                "-NoProfile",
                "-Command",
                "Get-CimInstance Win32_Process -Filter \"Name='vpn.exe'\" | Where-Object { $_.CommandLine -like '*tray run*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

pub fn spawn_tray_detached() -> io::Result<()> {
    spawn_tray_at(&crate::paths::client_executable()?)
}

pub(super) fn spawn_tray_at(exe: &Path) -> io::Result<()> {
    #[cfg(windows)]
    let mut cmd = hidden(exe);
    #[cfg(not(windows))]
    let mut cmd = Command::new(exe);
    cmd.args(["tray", "run"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    cmd.spawn()?;
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn tray_mode(paths: &Paths) -> io::Result<&'static str> {
    match std::fs::read_to_string(paths.cfg_dir.join("appearance.txt")) {
        Ok(value) if value.trim() == "tweed" => Ok("tweed"),
        Ok(_) => Ok("native"),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok("native"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok("native"),
        Err(e) => Err(e),
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn set_tray_mode(paths: &Paths, mode: &str) -> io::Result<()> {
    if !matches!(mode, "native" | "tweed") {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "vpn tray mode [native|tweed]"));
    }
    crate::paths::write_utf8_file(&paths.cfg_dir.join("appearance.txt"), mode)
}

fn cmd_tray_mode(paths: &Paths, args: &[String]) -> i32 {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let result = match args {
            [] => tray_mode(paths),
            [mode] => set_tray_mode(paths, mode).map(|_| mode.as_str()),
            _ => {
                eprintln!("vpn tray mode [native|tweed]");
                return 1;
            }
        };
        match result {
            Ok(mode) => {
                println!("{mode}");
                0
            }
            Err(e) => {
                eprintln!("Интерфейс трея: {e}");
                1
            }
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (paths, args);
        eprintln!("Выбор интерфейса доступен на macOS и Windows");
        1
    }
}

pub fn cmd_tray(paths: &Paths, args: &[String]) -> i32 {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("on");
    #[cfg(all(target_os = "linux", not(feature = "linux-tray")))]
    if matches!(sub, "run" | "on") {
        return crate::tray::run_tray(paths);
    }
    match sub {
        "mode" => cmd_tray_mode(paths, &args[1..]),
        "run" => crate::tray::run_tray(paths),
        "on" => {
            if is_tray_running() {
                println!("Иконка в трее уже запущена");
                return 0;
            }
            match spawn_tray_detached() {
                Ok(_) => {
                    println!("Иконка mihomo-lite запущена в трее");
                    0
                }
                Err(e) => {
                    eprintln!("Не удалось запустить трей: {e}");
                    1
                }
            }
        }
        "off" => {
            stop_tray();
            println!("Иконка в трее закрыта");
            0
        }
        "status" => {
            println!(
                "Трей: {}",
                if is_tray_running() {
                    "запущен"
                } else {
                    "не запущен (запустить: vpn tray on)"
                }
            );
            0
        }
        "autostart" => {
            #[cfg(not(target_os = "linux"))]
            let as_sub = args.get(1).map(|s| s.as_str()).unwrap_or("status");
            #[cfg(not(target_os = "linux"))]
            let exe = crate::paths::client_executable().unwrap_or_else(|_| PathBuf::from("vpn"));
            #[cfg(target_os = "macos")]
            {
                let plist = macos_launch_agent_path("com.mihomo-lite.tray.plist");
                match as_sub {
                    "on" => {
                        let xml = format!(
                            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.mihomo-lite.tray</string>
  <key>ProgramArguments</key>
  <array><string>{}</string><string>tray</string><string>run</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><false/>
</dict>
</plist>
"#,
                            exe.to_string_lossy().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
                        );
                        // launchd reads LaunchAgents on login. Reloading here would kill
                        // the tray that requested the change or start a duplicate.
                        if write_utf8_file(&plist, &xml).is_err() { return 1; }
                        println!("Автозапуск иконки в трее включён");
                        0
                    }
                    "off" => {
                        if let Err(e) = fs::remove_file(&plist) {
                            if e.kind() != io::ErrorKind::NotFound { return 1; }
                        }
                        println!("Автозапуск иконки в трее выключен");
                        0
                    }
                    "status" => {
                        println!(
                            "Автозапуск трея: {}",
                            if plist.exists() { "включён" } else { "выключен" }
                        );
                        0
                    }
                    _ => {
                        eprintln!("Использование: vpn tray autostart <on|off|status>");
                        1
                    }
                }
            }

            #[cfg(target_os = "windows")]
            {
                if !matches!(as_sub, "on" | "off" | "status") {
                    eprintln!("Использование: vpn tray autostart <on|off|status>");
                    return 1;
                }
                let mut cmd = hidden("powershell.exe");
                if as_sub == "on" {
                    match install_launcher(paths) {
                        Ok(path) => { cmd.env("MIHOMO_LAUNCHER", path); }
                        Err(e) => {
                            eprintln!("Не удалось установить vpn-launcher.exe: {e}");
                            return 1;
                        }
                    }
                }
                let script = concat!(
                    include_str!("../../windows/tray-startup.ps1"),
                    "\nSet-TrayStartup $env:MIHOMO_ACTION $env:MIHOMO_LAUNCHER $env:MIHOMO_CLIENT"
                );
                let output = cmd.args(["-NoProfile", "-NonInteractive", "-Command", script])
                    .env("MIHOMO_CLIENT", exe)
                    .env("MIHOMO_ACTION", as_sub)
                    .stderr(Stdio::inherit())
                    .output();
                let Ok(result) = output else {
                    eprintln!("Не удалось запустить PowerShell");
                    return 1;
                };
                if !result.status.success() {
                    return 1;
                }
                let on = as_sub == "on" || String::from_utf8_lossy(&result.stdout).trim() == "on";
                println!("Автозапуск трея: {}", if on { "включён" } else { "выключен" });
                0
            }

            #[cfg(all(target_os = "linux", feature = "linux-tray"))]
            match linux_autostart(args.get(1).map(String::as_str).unwrap_or("status")) {
                Ok(()) => 0,
                Err(e) => { eprintln!("{e}"); 1 }
            }
            #[cfg(all(target_os = "linux", not(feature = "linux-tray")))]
            {
                eprintln!("Автозапуск трея на Linux не поддерживается в headless-сборке");
                1
            }
        }
        _ => {
            eprintln!("Использование: vpn tray <on|off|status|mode|autostart [on|off|status]>");
            1
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn embedded_launcher_uses_gui_subsystem() {
        let temp = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
        let paths = Paths { cfg_dir: temp.0.clone(), mihomo_bin: PathBuf::new() };
        let launcher = install_launcher(&paths).unwrap();
        let pe = std::fs::read(&launcher).unwrap();
        let header = u32::from_le_bytes(pe[60..64].try_into().unwrap()) as usize;
        assert_eq!(&pe[header + 92..header + 94], &2u16.to_le_bytes());
        assert!(!Command::new(launcher).status().unwrap().success());
    }
}

#[cfg(all(target_os = "linux", feature = "linux-tray"))]
fn linux_autostart(action: &str) -> io::Result<()> {
    use std::{env, fs, path::PathBuf};
    let config = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|p| p.join(".config")))
        .ok_or_else(|| io::Error::other("Нет каталога XDG"))?;
    let dir = config.join("autostart");
    let file = dir.join("mihomo-lite.desktop");
    match action {
        "on" => {
            let exe = crate::paths::client_executable()?.into_os_string().into_string()
                .map_err(|_| io::Error::other("Путь к vpn должен быть в UTF-8"))?;
            if exe.contains(['\n', '\r']) {
                return Err(io::Error::other("Перенос строки в пути к vpn"));
            }
            let quoted = exe.replace('\\', r"\\\\").replace('"', r#"\\""#)
                .replace('$', r"\\$").replace('`', r"\\`").replace('%', "%%");
            fs::create_dir_all(dir)?;
            fs::write(file, format!("[Desktop Entry]\nType=Application\nName=mihomo-lite\nExec=\"{quoted}\" tray on\nTerminal=false\n"))
        }
        "off" if !file.try_exists()? => Ok(()),
        "off" => fs::remove_file(file),
        "status" => {
            println!("Автозапуск трея: {}", if file.try_exists()? { "включён" } else { "выключен" });
            Ok(())
        }
        _ => Err(io::Error::other("vpn tray autostart [on|off|status]")),
    }
}
