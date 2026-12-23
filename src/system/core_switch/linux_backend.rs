use super::*;

fn unit(core: Core) -> &'static str {
    match core {
        Core::Mihomo => "mihomo.service",
        Core::MeowZ => "mihomo-lite-meowz.service",
    }
}

pub(crate) fn check_home(paths: &Paths) -> Result<()> {
    if paths.cfg_dir != Path::new("/etc/mihomo") {
        return Err("Каталог профиля не соответствует системной службе /etc/mihomo".into());
    }
    Ok(())
}

fn enabled(core: Core) -> Result<bool> {
    Ok(mode(core)? != Startup::Off)
}

fn mode(core: Core) -> Result<Startup> {
    let output = Command::new("systemctl")
        .args(["is-enabled", unit(core)])
        .output()
        .map_err(|e| e.to_string())?;
    match String::from_utf8_lossy(&output.stdout).trim() {
        "disabled" => Ok(Startup::Off),
        "enabled" => Ok(Startup::Enabled),
        "enabled-runtime" => Ok(Startup::Runtime),
        _ => Err(format!("Проверьте установку службы {}", unit(core))),
    }
}

pub(super) fn check_switch(paths: &Paths, source: Core) -> Result<()> {
    check_home(paths)?;
    if source == Core::Mihomo {
        if !Core::MeowZ.binary(paths).is_file() || !tun_enabled(paths, &get_preset(paths)) {
            return Err("Требуются /usr/local/bin/meowz и пресет smart-ru-lite".into());
        }
    }
    Ok(())
}

pub(crate) fn control_mihomo(paths: &Paths, action: &str) -> Result<()> {
    let _lock = update_lock(paths)?;
    if managed(paths)? != Core::Mihomo {
        return Err("Ядро изменилось. Повторите команду.".into());
    }
    if action == "start" && observed(paths)? == Some(Core::MeowZ) {
        return Err("Breeze Core уже запущен. Проверьте vpn core.".into());
    }
    control(action, Core::Mihomo)
}

fn control(action: &str, core: Core) -> Result<()> {
    control_unit(action, core, false)
}

fn control_unit(action: &str, core: Core, runtime: bool) -> Result<()> {
    let mut command = if std::env::args().nth(1).as_deref() == Some("tray") {
        Command::new("pkexec")
    } else {
        Command::new("sudo")
    };
    command.arg("/usr/bin/systemctl");
    if runtime {
        command.arg("--runtime");
    }
    let status = command
        .args([action, unit(core)])
        .status()
        .map_err(|e| format!("systemctl {action}: {e}"))?;
    if !status.success() {
        return Err(format!(
            "Не удалось выполнить systemctl {action} {}",
            unit(core)
        ));
    }
    Ok(())
}

pub(crate) fn autostart(paths: &Paths, action: &str) -> Result<()> {
    let _lock = update_lock(paths)?;
    let core = managed(paths)?;
    if core == Core::MeowZ {
        check_home(paths)?;
    }
    match action {
        "status" => {
            println!(
                "Автозапуск {}: {}",
                core.name(),
                if enabled(core)? {
                    "включён"
                } else {
                    "выключен"
                }
            );
            Ok(())
        }
        "on" => {
            if core == Core::MeowZ {
                if enabled(Core::Mihomo)? || !tun_enabled(paths, &get_preset(paths)) {
                    return Err("Проверьте пресет и автозапуск mihomo".into());
                }
                validate(
                    &core.binary(paths),
                    &paths.cfg_dir.join("meowz"),
                    Duration::from_secs(15),
                )?;
            }
            control("enable", core)
        }
        "off" => control("disable", core),
        _ => Err("Использование: vpn autostart <on|off|status>".into()),
    }
}

impl PlatformService<'_> {
    pub(super) fn platform_running(&self) -> Result<Option<Core>> {
        let mut active = None;
        for core in [Core::Mihomo, Core::MeowZ] {
            let output = Command::new("pgrep")
                .args(["-x", core.name()])
                .output()
                .map_err(|e| e.to_string())?;
            match output.status.code() {
                Some(1) => continue,
                Some(0) => {}
                _ => return Err("Не удалось проверить процессы ядер".into()),
            }
            if active.is_some() || String::from_utf8_lossy(&output.stdout).lines().count() != 1 {
                return Err("Обнаружены несколько процессов ядер".into());
            }
            active = Some(core);
        }
        Ok(active)
    }

    pub(super) fn platform_stop(&mut self, core: Core) -> Result<()> {
        check_home(self.0)?;
        control("stop", core)?;
        if self.running()? == Some(core) {
            return Err(format!("{} остался запущен вне службы", core.name()));
        }
        Ok(())
    }

    pub(super) fn platform_start(&mut self, core: Core) -> Result<()> {
        check_home(self.0)?;
        if core == Core::MeowZ && enabled(Core::Mihomo)? {
            return Err("Отключите автозапуск mihomo".into());
        }
        control("start", core)?;
        if !wait_for_api(self.0) {
            return Err(format!("{} не подтвердил готовность API", core.name()));
        }
        Ok(())
    }
}

impl PlatformService<'_> {
    pub(super) fn startup_mode(&self, source: Core, target: Core) -> Result<Startup> {
        if enabled(target)? {
            return Err(format!(
                "Уже включён автозапуск другого ядра ({})",
                target.name()
            ));
        }
        mode(source)
    }

    pub(super) fn move_startup(&mut self, from: Core, to: Core, startup: Startup) -> Result<()> {
        let runtime = startup == Startup::Runtime;
        if enabled(from)? {
            control_unit("disable", from, runtime)?;
        }
        if enabled(from)? {
            return Err(format!("Автозапуск {} остался включён", from.name()));
        }
        if !enabled(to)? {
            control_unit("enable", to, runtime)?;
        }
        if mode(to)? != startup {
            return Err(format!("Не подтверждён автозапуск {}", to.name()));
        }
        Ok(())
    }
}
