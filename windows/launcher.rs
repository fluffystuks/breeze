#![windows_subsystem = "windows"]

mod service;

use std::os::windows::process::CommandExt;
use std::process::{Command, ExitCode, Stdio};

#[link(name = "kernel32")]
extern "system" {
    fn AllocConsole() -> i32;
    fn AttachConsole(pid: u32) -> i32;
    fn GetConsoleWindow() -> isize;
    fn GetConsoleProcessList(buffer: *mut u32, length: u32) -> u32;
    fn SetConsoleCtrlHandler(handler: usize, ignore: i32) -> i32;
    fn GenerateConsoleCtrlEvent(event: u32, group: u32) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn ShowWindow(window: isize, command: i32) -> i32;
}

// Both cores listen for Ctrl+C. Only signal their private console, never a user's shell.
fn interrupt(pid: u32) -> bool {
    let mut processes = [0u32; 2];
    // SAFETY: this short-lived GUI helper has no console. The buffer holds two PIDs.
    unsafe {
        AttachConsole(pid) != 0
            && GetConsoleProcessList(processes.as_mut_ptr(), 2) == 2
            && processes.contains(&pid)
            && processes.contains(&std::process::id())
            && SetConsoleCtrlHandler(0, 1) != 0
            && GenerateConsoleCtrlEvent(0, 0) != 0
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(mode), Some(binary)) = (args.next(), args.next()) else {
        return ExitCode::FAILURE;
    };
    if mode == "service" {
        return if args.next().is_none() && service::dispatch() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if mode == "interrupt" {
        let pid = binary.to_str().and_then(|value| value.parse::<u32>().ok());
        return if args.next().is_none() && pid.is_some_and(interrupt) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let meowz = (mode == "core" || mode == "core-config")
        && std::path::Path::new(&binary)
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("meowz.exe"));
    // Existing Task Scheduler entries launch the core directly at logon.
    // The client owns the release hashes and the shared profile lock.
    if mode == "core" && meowz && args.len() == 0 {
        if let Some(home) = std::path::Path::new(&binary).parent().filter(|p| p.is_absolute()) {
            if home.join("meowz-update.pending").is_file() {
                let _ = Command::new(home.join("bin").join("vpn.exe"))
                    .env("MIHOMO_DIR", home)
                    .env("MIHOMO_APPLY_PENDING", "1")
                    .creation_flags(0x08000000)
                    .status();
            }
        }
    }
    let mut child = Command::new(binary);
    if mode == "core-config" {
        let (Some(dir), Some(config), None) = (args.next(), args.next(), args.next()) else {
            return ExitCode::FAILURE;
        };
        if !std::path::Path::new(&dir).is_absolute() || !std::path::Path::new(&config).is_absolute()
        {
            return ExitCode::FAILURE;
        }
        child
            .env("GOGC", "50")
            .env("GOMEMLIMIT", "64MiB")
            .arg("-d")
            .arg(dir)
            .arg("-f")
            .arg(config);
    } else if args.next().is_some() {
        return ExitCode::FAILURE;
    } else if mode == "core" {
        // Task Scheduler sets the working directory to the configuration directory.
        let Ok(dir) = std::env::current_dir() else {
            return ExitCode::FAILURE;
        };
        child
            .env("GOGC", "50")
            .env("GOMEMLIMIT", "64MiB")
            .arg("-d")
            .arg(&dir)
            .arg("-f")
            .arg(dir.join("config.yaml"));
    } else if mode == "login" {
        child.args(["on", "--no-update"]);
    } else if mode == "tray" {
        child.args(["tray", "run"]);
    } else if mode == "update" {
        child.env("MIHOMO_SCHEDULED", "1").arg("update");
    } else {
        return ExitCode::FAILURE;
    }
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    if mode == "core" || mode == "core-config" {
        // SAFETY: the launcher owns this console. Its child inherits it until shutdown.
        unsafe {
            // Clear the inherited Ctrl+C ignore flag before the core inherits it.
            if AllocConsole() == 0 || SetConsoleCtrlHandler(0, 0) == 0 {
                return ExitCode::FAILURE;
            }
            ShowWindow(GetConsoleWindow(), 0);
        }
    } else {
        child.creation_flags(CREATE_NO_WINDOW);
    }
    child
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Keep scheduled updates active until completion and report failures to Windows.
    if mode == "update" {
        return match child.status() {
            Ok(status) if status.success() => ExitCode::SUCCESS,
            _ => ExitCode::FAILURE,
        };
    }
    match child.spawn() {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
