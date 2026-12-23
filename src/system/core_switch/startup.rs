#[cfg(target_os = "macos")]
use super::*;

#[cfg(target_os = "macos")]
const ONLINE_SCRIPT: &str = include_str!("online-macos.sh");

#[cfg(target_os = "macos")]
fn has_pid(status: &str) -> bool {
    status.lines().any(|line| {
        line.trim().strip_prefix("pid = ")
            .and_then(|pid| pid.parse::<u32>().ok())
            .is_some_and(|pid| pid > 0)
    })
}

#[cfg(target_os = "macos")]
#[test]
fn registered_job_without_pid_does_not_block_tray_fallback() {
    assert!(!has_pid("state = exited\nlast exit code = 1"));
    assert!(!has_pid("last pid = 123"));
    assert!(has_pid("state = running\n\tpid = 123\n"));
}

#[cfg(target_os = "macos")]
pub(crate) fn internet_ready(paths: &Paths) -> bool {
    // A live launchd wrapper already probes the network. A registered
    // job without a PID may have exited early and needs the tray fallback.
    if let Ok(core) = managed(paths) {
        let (_, plist, job) = files(core);
        if Path::new(plist).exists() && Command::new("/bin/launchctl")
            .args(["print", job])
            .output()
            .is_ok_and(|out| out.status.success() && has_pid(&String::from_utf8_lossy(&out.stdout)))
        {
            return false;
        }
    }
    Command::new("/bin/sh")
        .args(["-c", ONLINE_SCRIPT])
        .status()
        .is_ok_and(|status| status.success())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Startup {
    Off,
    Enabled,
    #[cfg(target_os = "linux")]
    Runtime,
}

#[cfg(target_os = "macos")]
fn files(core: Core) -> (&'static str, &'static str, &'static str) {
    match core {
        Core::Mihomo => (
            super::super::MAC_SERVICE,
            super::super::MAC_AUTOSTART,
            "system/io.mihomo-lite.core",
        ),
        Core::MeowZ => (PLIST, AUTOSTART, JOB),
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn set_mac(core: Core, on: bool) -> Result<()> {
    let (plist, dest, job) = files(core);
    if !on {
        return remove_system_files(&[dest]);
    }
    let staging = PrivateDir::new(&std::env::temp_dir()).map_err(|e| e.to_string())?;
    let autostart = staging.0.join("autostart.plist");
    fs::copy(plist, &autostart).map_err(|e| e.to_string())?;
    // Keep the original program and arguments as positional parameters to the shell.
    for arg in [dest, "mihomo-lite-autostart", ONLINE_SCRIPT, "-c", "/bin/sh"] {
        let status = Command::new("/usr/bin/plutil")
            .args(["-insert", "ProgramArguments.0", "-string", arg, "--"])
            .arg(&autostart)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("Не удалось подготовить службу автозапуска VPN".into());
        }
    }
    if core == Core::MeowZ {
        launchctl("enable", &[job])?;
    }
    let sudo = if core == Core::Mihomo && cfg!(debug_assertions) {
        "sudo"
    } else {
        "/usr/bin/sudo"
    };
    let status = super::super::mac_admin_status(Command::new(sudo)
        .args([
            "/usr/bin/install",
            "-o",
            "root",
            "-g",
            "wheel",
            "-m",
            "644",
        ])
        .arg(autostart)
        .arg(dest))
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("Не удалось включить автозапуск {}", core.name()));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
impl PlatformService<'_> {
    pub(super) fn startup_mode(&self, source: Core, target: Core) -> Result<Startup> {
        if smoke_profile(self.0) || disposable_vm_trial() {
            return Ok(Startup::Off);
        }
        if brew_autostart() {
            return Err("Отключите стороннюю службу mihomo в Homebrew перед переключением".into());
        }
        if Path::new(files(target).1)
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            return Err(format!(
                "Уже включён автозапуск другого ядра ({})",
                target.name()
            ));
        }
        if !Path::new(files(source).1)
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            return Ok(Startup::Off);
        }
        if self.0.mihomo_bin != Path::new(crate::paths::MAC_CORE)
            || !Path::new(files(source).0).is_file()
            || !Path::new(files(target).0).is_file()
        {
            return Err("Для переноса автозапуска нужны обе службы mihomo-lite".into());
        }
        Ok(Startup::Enabled)
    }

    pub(super) fn move_startup(&mut self, from: Core, to: Core, _: Startup) -> Result<()> {
        let helper = "/Library/PrivilegedHelperTools/mihomo-lite/move-startup";
        if Path::new(helper).is_file() {
            if !Path::new(files(from).1).exists() && Path::new(files(to).1).is_file() {
                return Ok(());
            }
            let status = super::super::mac_admin_status(
                Command::new("/usr/bin/sudo").args([helper, to.name()]),
            ).map_err(|e| e.to_string())?;
            return if status.success() {
                Ok(())
            } else {
                Err("Не удалось перенести автозапуск VPN".into())
            };
        }
        if Path::new(files(from).1)
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            set_mac(from, false)?;
        }
        if !Path::new(files(to).1)
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            set_mac(to, true)?;
        }
        Ok(())
    }
}
