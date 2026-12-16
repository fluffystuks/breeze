use std::process::{Command, Stdio};
use std::path::Path;
use std::{env, io};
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

#[cfg(any(windows, test))]
fn tray_startup_command(launcher: &str, exe: &str) -> String {
    format!(r#""{launcher}" tray "{exe}""#)
}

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
    spawn_tray_at(&env::current_exe()?)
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
    match std::fs::read_to_string(paths.cfg_dir.join("tray-mode.txt")) {
        Ok(value) => match value.trim() {
            "lite" => Ok("lite"),
            "graphical" => Ok("graphical"),
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "Некорректный tray-mode.txt")),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok("graphical"),
        Err(e) => Err(e),
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn set_tray_mode(paths: &Paths, mode: &str) -> io::Result<()> {
    if !matches!(mode, "graphical" | "lite") {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "vpn tray mode [graphical|lite]"));
    }
    crate::paths::write_utf8_file(&paths.cfg_dir.join("tray-mode.txt"), mode)
}

pub fn cmd_tray_mode(paths: &Paths, args: &[String]) -> i32 {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let result = match args {
            [] => tray_mode(paths),
            [mode] => set_tray_mode(paths, mode).map(|_| mode.as_str()),
            _ => {
                eprintln!("vpn tray mode [graphical|lite]");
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
            let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("vpn"));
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
                            exe.display()
                        );
                        let _ = write_utf8_file(&plist, &xml);
                        let _ = Command::new("launchctl").args(["unload"]).arg(&plist).status();
                        let _ = Command::new("launchctl").args(["load"]).arg(&plist).status();
                        println!("Автозапуск иконки в трее включён");
                        0
                    }
                    "off" => {
                        let _ = Command::new("launchctl").args(["unload"]).arg(&plist).status();
                        let _ = fs::remove_file(&plist);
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
                let reg_key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
                let reg_name = "mihomo-lite-tray";
                match as_sub {
                    "on" => {
                        let launcher = match install_launcher(paths) {
                            Ok(path) => path,
                            Err(e) => {
                                eprintln!("Не удалось установить vpn-launcher.exe: {e}");
                                return 1;
                            }
                        };
                        let val = tray_startup_command(&launcher.to_string_lossy(), &exe.to_string_lossy());
                        let result = Command::new("reg")
                            .args(["add", reg_key, "/v", reg_name, "/t", "REG_SZ", "/d", &val, "/f"])
                            .status();
                        if !result.is_ok_and(|s| s.success()) {
                            eprintln!("Не удалось включить автозапуск иконки в трее");
                            return 1;
                        }
                        println!("Автозапуск иконки в трее включён");
                        0
                    }
                    "off" => {
                        let result = Command::new("reg")
                            .args(["delete", reg_key, "/v", reg_name, "/f"])
                            .stderr(Stdio::null())
                            .status();
                        if !result.is_ok_and(|s| s.success()) && Command::new("reg")
                            .args(["query", reg_key, "/v", reg_name])
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status()
                            .is_ok_and(|s| s.success())
                        {
                            eprintln!("Не удалось выключить автозапуск иконки в трее");
                            return 1;
                        }
                        println!("Автозапуск иконки в трее выключен");
                        0
                    }
                    "status" => {
                        let ok = Command::new("reg")
                            .args(["query", reg_key, "/v", reg_name])
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status()
                            .map(|s| s.success())
                            .unwrap_or(false);
                        println!("Автозапуск трея: {}", if ok { "включён" } else { "выключен" });
                        0
                    }
                    _ => {
                        eprintln!("Использование: vpn tray autostart <on|off|status>");
                        1
                    }
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_tray_startup_quotes_path() {
        let cmd = tray_startup_command(r"C:\Мой VPN\vpn-launcher.exe", r"C:\O'Brien & Co\vpn.exe");
        assert_eq!(cmd, r#""C:\Мой VPN\vpn-launcher.exe" tray "C:\O'Brien & Co\vpn.exe""#);
    }

    #[cfg(windows)]
    #[test]
    fn embedded_launcher_uses_gui_subsystem() {
        let temp = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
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
    use std::{fs, path::PathBuf};
    let config = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|p| p.join(".config")))
        .ok_or_else(|| io::Error::other("Нет каталога XDG"))?;
    let dir = config.join("autostart");
    let file = dir.join("mihomo-lite.desktop");
    match action {
        "on" => {
            let exe = env::current_exe()?.into_os_string().into_string()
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
