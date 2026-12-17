use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::{env, fs, io};

use crate::paths::{read_trimmed, write_utf8_file, Paths, PrivateDir, VERSION};

pub fn hidden(program: impl AsRef<std::ffi::OsStr>) -> Command {
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

pub fn install_launcher(paths: &Paths) -> io::Result<PathBuf> {
    let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/vpn-launcher.exe"));
    paths.ensure_cfg_dir()?;
    let dir = std::path::absolute(&paths.cfg_dir)?;
    let launcher = dir.join("vpn-launcher.exe");
    if !fs::read(&launcher).is_ok_and(|data| data.as_slice() == bytes) {
        let work = PrivateDir::new(&dir)?;
        let tmp = work.0.join("vpn-launcher.exe");
        fs::write(&tmp, bytes)?;
        fs::rename(tmp, &launcher)?;
    }
    Ok(launcher)
}

pub fn sync_launcher(paths: &Paths, force: bool) -> io::Result<()> {
    use base64::Engine;

    let marker = paths.cfg_dir.join("launcher.version");
    if !force && paths.cfg_dir.join("vpn-launcher.exe").is_file()
        && read_trimmed(&marker).as_deref() == Some(VERSION)
    {
        return Ok(());
    }
    // A failed forced repair must remain retryable even on the same version.
    if marker.try_exists()? {
        fs::remove_file(&marker)?;
    }
    let launcher = install_launcher(paths)?;
    let core = crate::system::core_switch::managed(paths).map_err(io::Error::other)?;
    let home = match core {
        crate::core::Core::MeowZ => paths.cfg_dir.join("meowz"),
        crate::core::Core::Mihomo => paths.cfg_dir.clone(),
    };
    let script = concat!(include_str!("../windows/tray-startup.ps1"), "\n", include_str!("../windows/migrate.ps1"));
    let encoded = base64::engine::general_purpose::STANDARD
        .encode(script.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
    let status = hidden("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
        .env("MIHOMO_LAUNCHER", launcher)
        .env("MIHOMO_CLIENT", env::current_exe()?)
        .env("MIHOMO_CONFIG_DIR", std::path::absolute(home)?)
        .env("MIHOMO_CORE", std::path::absolute(core.binary(paths))?)
        .status()?;
    if !status.success() {
        return Err(io::Error::other("не удалось обновить настройки планировщика или трея"));
    }
    write_utf8_file(&marker, VERSION)
}
