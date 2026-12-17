#[cfg(target_os = "macos")]
use super::*;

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
pub(super) fn set_mac(core: Core, on: bool) -> Result<()> {
    let (plist, dest, job) = files(core);
    if !on {
        return remove_system_files(&[dest]);
    }
    launchctl("enable", &[job])?;
    let status = Command::new("/usr/bin/sudo")
        .args([
            "/usr/bin/install",
            "-o",
            "root",
            "-g",
            "wheel",
            "-m",
            "644",
            plist,
            dest,
        ])
        .status()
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
