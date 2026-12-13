#![windows_subsystem = "windows"]

use std::os::windows::process::CommandExt;
use std::process::{Command, ExitCode, Stdio};

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(mode), Some(binary), None) = (args.next(), args.next(), args.next()) else {
        return ExitCode::FAILURE;
    };
    let mut child = Command::new(binary);
    if mode == "core" {
        // Task Scheduler sets the working directory to the configuration directory.
        let Ok(dir) = std::env::current_dir() else {
            return ExitCode::FAILURE;
        };
        child.env("GOGC", "50").env("GOMEMLIMIT", "64MiB").arg("-d").arg(dir);
    } else if mode == "tray" {
        child.args(["tray", "on"]);
    } else if mode == "update" {
        child.arg("update");
    } else {
        return ExitCode::FAILURE;
    }
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    child
        .creation_flags(CREATE_NO_WINDOW)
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
