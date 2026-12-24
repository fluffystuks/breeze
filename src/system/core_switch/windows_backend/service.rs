use super::*;
use std::path::PathBuf;

fn location() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("ProgramFiles").ok_or("Нет ProgramFiles")?)
            .join("mihomo-lite"),
    )
}

pub(super) fn default_home(paths: &Paths) -> bool {
    std::env::var_os("LOCALAPPDATA")
        .is_some_and(|p| PathBuf::from(p).join("mihomo") == paths.cfg_dir)
}

pub(super) fn installed(paths: &Paths) -> Result<bool> {
    if !default_home(paths) {
        return Ok(false);
    }
    let dir = location()?;
    match fs::read_to_string(dir.join("profile.txt")) {
        Ok(home) if Path::new(&home) == paths.cfg_dir => Ok(true),
        Ok(_) => Err("Служба принадлежит другому профилю Windows".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

fn script(code: &str) -> Result<String> {
    let output = powershell(&format!("$ErrorActionPreference='Stop'; {code}"))
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "Служба mihomo-lite: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

// The login action runs unelevated and reads the committed core at login.
pub(super) fn login(paths: &Paths, action: &str) -> Result<bool> {
    let change = match action {
        "on" => {
            let launcher = install_launcher(paths).map_err(|e| e.to_string())?;
            let client = std::env::current_exe().map_err(|e| e.to_string())?;
            format!(
                r#"$value = '"{{0}}" login "{{1}}"' -f {}, {}; $key.SetValue($name,$value)"#,
                literal(&launcher),
                literal(&client)
            )
        }
        "off" => "$key.DeleteValue($name,$false)".into(),
        "status" => String::new(),
        _ => return Err("Использование: vpn autostart <on|off|status>".into()),
    };
    let result = script(&format!(
        r#"
        $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\Microsoft\Windows\CurrentVersion\Run')
        $name = 'mihomo-lite-service'
        {change}
        if ($null -ne $key.GetValue($name)) {{ 'on' }} else {{ 'off' }}
        $key.Close()"#
    ))?;
    match result.as_str() {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err("Не удалось проверить автозапуск службы".into()),
    }
}

pub(super) fn hash(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    let mut bytes = [0; 65536];
    loop {
        use std::io::Read;
        let n = file.read(&mut bytes).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        digest.update(&bytes[..n]);
    }
    Ok(digest
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

pub(super) fn update_meowz(paths: &Paths, exe: &str, dll: &str) -> Result<()> {
    elevated(&format!(
        "$profileDir={}; $hashes=@{{'meowz.exe'='{exe}';'wintun.dll'='{dll}'}}\n{}",
        literal(&paths.cfg_dir),
        include_str!("../../../../windows/update-service-meowz.ps1")
    ))
}

pub(super) fn configure(paths: &Paths, action: &str) -> Result<()> {
    if !default_home(paths) {
        return Err("Служба поддерживает только стандартный профиль Windows".into());
    }
    let _lock = update_lock(paths)?;
    let exists = installed(paths)?;
    let remove = match action {
        "status" => {
            println!(
                "Служба VPN: {}",
                if exists {
                    script("(Get-Service mihomo-lite).Status.ToString()")?
                } else {
                    "не установлена".into()
                }
            );
            return Ok(());
        }
        "install" if !exists => false,
        "remove" if exists => true,
        "install" => return Err("Служба уже установлена".into()),
        "remove" => return Ok(()),
        _ => return Err("Использование: vpn service <install|remove|status>".into()),
    };
    if PlatformService(paths).running()?.is_some() {
        return Err("Сначала выполните vpn off".into());
    }
    let owner = script("[Security.Principal.WindowsIdentity]::GetCurrent().User.Value")?;
    if !owner.starts_with("S-1-") || !owner[1..].bytes().all(|c| c == b'-' || c.is_ascii_digit()) {
        return Err("Не удалось определить владельца профиля".into());
    }
    let mut files = String::new();
    if !remove {
        check_architecture()?;
        if paths.mihomo_bin != paths.cfg_dir.join("mihomo.exe") {
            return Err("Для службы нужен mihomo.exe из каталога mihomo-lite".into());
        }
        install_launcher(paths).map_err(|e| e.to_string())?;
        let mut names = vec!["vpn-launcher.exe", "mihomo.exe"];
        if Core::MeowZ.binary(paths).is_file() {
            names.extend(["meowz.exe", "wintun.dll"]);
        }
        for name in names {
            let path = paths.cfg_dir.join(name);
            check_native_pe(&path)?;
            files.push_str(&format!("'{name}'='{}';", hash(&path)?));
        }
    }
    let migrate = !remove && startup_registered()?;
    let code = format!(
        "$owner='{owner}'; $profileDir={}; $remove=${remove}; $files=@{{{files}}}\n{}",
        literal(&paths.cfg_dir),
        include_str!("../../../../windows/service.ps1")
    );
    // Keep an existing Run command intact until elevation succeeds.
    let existing = migrate && login(paths, "status")?;
    if migrate && !existing {
        login(paths, "on")?;
    }
    if let Err(e) = elevated(&code) {
        if migrate && !existing {
            login(paths, "off")?;
        }
        return Err(e);
    }
    if existing {
        login(paths, "on")?;
    } else if remove {
        login(paths, "off")?;
    }
    if installed(paths)? == remove {
        return Err("Состояние службы не подтверждено".into());
    }
    println!(
        "Служба VPN {}",
        if remove {
            "удалена"
        } else {
            "установлена"
        }
    );
    Ok(())
}

pub(super) fn check_files(paths: &Paths, core: Core) -> Result<()> {
    verify_files(paths, core, &location()?)
}

fn verify_files(paths: &Paths, core: Core, dir: &Path) -> Result<()> {
    let mut files = vec![core.binary(paths)];
    if core == Core::MeowZ {
        files.push(paths.cfg_dir.join("wintun.dll"));
    }
    for file in files {
        let copy = dir.join(file.file_name().ok_or("Нет имени файла")?);
        if !copy.is_file() || hash(&copy)? != hash(&file)? {
            return Err(
                "Состав ядер изменился. Выполните vpn service remove и vpn service install.".into(),
            );
        }
    }
    Ok(())
}

pub(super) fn start(paths: &Paths, core: Core) -> Result<()> {
    check_files(paths, core)?;
    let status = hidden("sc.exe")
        .args(["start", "mihomo-lite", core.name()])
        .output()
        .map_err(|e| e.to_string())?;
    if !status.status.success() {
        return Err("Не удалось запустить службу mihomo-lite".into());
    }
    if !wait_for_core_api(paths, core) || PlatformService(paths).running()? != Some(core) {
        let _ = stop();
        return Err(format!("{} не подтвердил готовность API", core.name()));
    }
    Ok(())
}

pub(super) fn stop() -> Result<()> {
    script(
        r#"$s = Get-Service -Name 'mihomo-lite'
        if ($s.Status -ne 'Stopped') {
            $s.Stop()
            $s.WaitForStatus('Stopped',[TimeSpan]::FromSeconds(35))
        }"#,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protected_copies_must_match_the_selected_core_and_driver() {
        let home = PrivateDir::new(&std::env::temp_dir()).unwrap();
        let dir = PrivateDir::new(&std::env::temp_dir()).unwrap();
        let paths = Paths {
            cfg_dir: home.0.clone(),
            mihomo_bin: home.0.join("mihomo.exe"),
        };
        for file in ["mihomo.exe", "meowz.exe", "wintun.dll"] {
            fs::write(home.0.join(file), file).unwrap();
            fs::write(dir.0.join(file), file).unwrap();
        }
        verify_files(&paths, Core::MeowZ, &dir.0).unwrap();
        fs::write(home.0.join("wintun.dll"), "different").unwrap();
        assert!(verify_files(&paths, Core::MeowZ, &dir.0).is_err());
        verify_files(&paths, Core::Mihomo, &dir.0).unwrap();
        fs::remove_file(dir.0.join("mihomo.exe")).unwrap();
        assert!(verify_files(&paths, Core::Mihomo, &dir.0).is_err());
    }
}
