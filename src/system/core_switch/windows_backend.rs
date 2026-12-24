use super::*;
use crate::system::LifecycleError;
use crate::windows::{hidden, install_launcher};
use base64::{engine::general_purpose::STANDARD, Engine};

mod service;

pub(crate) fn service_menu_state(paths: &Paths) -> Option<bool> {
    if !service::default_home(paths) {
        return None;
    }
    service::installed(paths).ok()
}

pub(crate) fn install_service(paths: &Paths) -> Result<()> {
    service::configure(paths, "install")
}

pub(crate) fn cmd_service(paths: &Paths, args: &[String]) -> i32 {
    let action = match args {
        [] => "status",
        [action] => action.as_str(),
        _ => "",
    };
    match service::configure(paths, action) {
        Ok(()) => 0,
        Err(message) => {
            eprintln!("{message}");
            1
        }
    }
}

pub(in crate::system) fn remove_service(paths: &Paths) -> Result<()> {
    if service::installed(paths)? {
        service::configure(paths, "remove")?;
    }
    Ok(())
}

fn literal(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "''"))
}

fn absolute(path: &Path) -> Result<std::path::PathBuf> {
    std::path::absolute(path).map_err(|e| e.to_string())
}

fn encode_script(script: &str) -> String {
    let utf16: Vec<_> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    STANDARD.encode(utf16)
}

fn powershell(script: &str) -> Command {
    let mut command = hidden("powershell.exe");
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-EncodedCommand",
        &encode_script(script),
    ]);
    command
}

fn elevated(script: &str) -> Result<()> {
    let encoded = encode_script(script);
    // Keep the command line short even for the full installer. The elevated
    // process receives the script as a single encoded PowerShell argument.
    let status = powershell(
        "$ErrorActionPreference = 'Stop'; \
         $p = Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -PassThru \
           -ArgumentList '-NoProfile -NonInteractive -EncodedCommand', $env:MIHOMO_SETUP; $p.WaitForExit(); exit $p.ExitCode"
    )
    .env("MIHOMO_SETUP", encoded)
    .status()
    .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Ошибка повышенного запуска ({status})"))
    }
}

pub(in crate::system) fn check_native_pe(path: &Path) -> Result<()> {
    use std::io::{Read, Seek, SeekFrom};

    let read_header = || -> io::Result<bool> {
        let mut file = fs::File::open(path)?;
        let mut dos = [0; 64];
        file.read_exact(&mut dos)?;
        let offset = u32::from_le_bytes(dos[60..64].try_into().unwrap());
        file.seek(SeekFrom::Start(u64::from(offset)))?;
        let mut pe = [0; 6];
        file.read_exact(&mut pe)?;
        let machine = if cfg!(target_arch = "aarch64") {
            0xaa64
        } else {
            0x8664
        };
        Ok(dos.starts_with(b"MZ")
            && &pe[..4] == b"PE\0\0"
            && u16::from_le_bytes([pe[4], pe[5]]) == machine)
    };
    match read_header() {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!(
            "Архитектура PE не совпадает с клиентом: {}",
            path.display()
        )),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

const STARTUP_TASK: &str = "mihomo-lite-autostart";

fn startup_registered() -> Result<bool> {
    let status = powershell(&format!(
        "$ErrorActionPreference = 'Stop'; if (Get-ScheduledTask -TaskPath '\\' | \
         Where-Object TaskName -eq '{STARTUP_TASK}') {{ exit 2 }}"
    ))
    .status()
    .map_err(|e| e.to_string())?;
    match status.code() {
        Some(0) => Ok(false),
        Some(2) => Ok(true),
        _ => Err("Не удалось проверить автозапуск Windows".into()),
    }
}

pub(in crate::system) fn check_switch() -> Result<()> {
    if startup_registered()? {
        return Err("Перед заменой ядра выполните vpn autostart off".into());
    }
    Ok(())
}

pub(crate) fn autostart(paths: &Paths, sub: &str) -> Result<()> {
    paths.ensure_cfg_dir().map_err(|e| e.to_string())?;
    let _lock = update_lock(paths)?;
    if service::installed(paths)? {
        let on = service::login(paths, sub)?;
        println!(
            "Автозапуск VPN: {}",
            if on {
                "включён"
            } else {
                "выключен"
            }
        );
        return Ok(());
    }
    match sub {
        "status" => {
            let state = if startup_registered()? {
                "включён"
            } else {
                "выключен"
            };
            println!("Автозапуск VPN: {state}");
        }
        "off" => {
            if startup_registered()? {
                elevated(&format!(
                    "$ErrorActionPreference = 'Stop'; Unregister-ScheduledTask -TaskPath '\\' \
                     -TaskName '{STARTUP_TASK}' -Confirm:$false"
                ))?;
                check_switch()?;
            }
            println!("Автозапуск VPN выключен");
        }
        "on" => {
            let core = managed(paths)?;
            let home = match core {
                Core::Mihomo => paths.cfg_dir.clone(),
                Core::MeowZ => {
                    check_trial(paths)?;
                    let home = paths.cfg_dir.join("meowz");
                    validate(&core.binary(paths), &home, Duration::from_secs(15))?;
                    home
                }
            };
            let launcher = install_launcher(paths).map_err(|e| e.to_string())?;
            let binary = absolute(&core.binary(paths))?;
            let args = format!("core \"{}\"", binary.display()).replace('\'', "''");
            elevated(&format!(
                "$ErrorActionPreference = 'Stop'; \
                 $a = New-ScheduledTaskAction -Execute {} -Argument '{args}' -WorkingDirectory {}; \
                 $user = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name; \
                 $t = New-ScheduledTaskTrigger -AtLogOn -User $user; \
                 $s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero); \
                 $p = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest; \
                 Register-ScheduledTask -TaskName '{STARTUP_TASK}' -Action $a -Trigger $t -Settings $s -Principal $p -Force | Out-Null",
                literal(&launcher), literal(&absolute(&home)?)
            ))?;
            if !startup_registered()? {
                return Err("Не удалось подтвердить автозапуск VPN".into());
            }
            println!("Автозапуск VPN включён ({})", core.name());
        }
        _ => return Err("Использование: vpn autostart <on|off|status>".into()),
    }
    Ok(())
}

pub(in crate::system) fn check_architecture() -> Result<()> {
    let native = if cfg!(target_arch = "aarch64") {
        "ARM64"
    } else {
        "AMD64"
    };
    if std::env::var_os("PROCESSOR_ARCHITEW6432").is_some()
        || std::env::var("PROCESSOR_ARCHITECTURE")
            .is_ok_and(|arch| !arch.eq_ignore_ascii_case(native))
    {
        return Err("Для Breeze Core нужен клиент под архитектуру Windows".into());
    }
    Ok(())
}

pub(in crate::system) fn check_core_update(paths: &Paths) -> Result<()> {
    if service::installed(paths)? {
        return Err("Перед изменением ядер выполните vpn off и vpn service remove. После обновления выполните vpn service install.".into());
    }
    Ok(())
}

const RELEASE_FILES: [&str; 4] = ["LICENSE.meowz.txt", "LICENSE.wintun.txt", "wintun.dll", "meowz.exe"];

pub(in crate::system) fn unpack_release(paths: &Paths, data: &[u8], hash: &str) -> Result<PrivateDir> {
    check_architecture()?;
    let work = PrivateDir::new(&paths.cfg_dir).map_err(|e| e.to_string())?;
    let archive = work.0.join("meowz.zip");
    fs::write(&archive, data).map_err(|e| e.to_string())?;
    let unpack = work.0.join("unpacked");
    let status = powershell(&format!(
        "$ErrorActionPreference = 'Stop'; Expand-Archive -LiteralPath {} -DestinationPath {}",
        literal(&archive),
        literal(&unpack)
    ))
    .status()
    .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("Ошибка распаковки Breeze Core".into());
    }
    let source = unpack;
    let binary = source.join("meowz.exe");
    check_native_pe(&binary)?;
    crate::system::upgrade::verify_sha256(&fs::read(&binary).map_err(|e| e.to_string())?, hash)?;
    check_native_pe(&source.join("wintun.dll"))?;
    let home = paths.cfg_dir.join("meowz");
    if managed(paths)? == Core::MeowZ {
        // Process discovery counts meowz.exe instances, including short-lived probes.
        let probe = source.join("meowz-check.exe");
        fs::rename(&binary, &probe).map_err(|e| e.to_string())?;
        validate(&probe, &home, Duration::from_secs(15))?;
        fs::rename(&probe, &binary).map_err(|e| e.to_string())?;
    }
    Ok(work)
}

pub(in crate::system) fn apply_release(paths: &Paths, data: &[u8], hash: &str) -> Result<()> {
    let work = unpack_release(paths, data, hash)?;
    let source = work.0.join("unpacked");
    let protected = service::installed(paths)?;
    let dll_hash = service::hash(&source.join("wintun.dll"))?;
    if PlatformService(paths).running()? == Some(Core::MeowZ) {
        return Err("Breeze Core уже запущен".into());
    }
    let files = RELEASE_FILES
        .into_iter()
        .map(|name| (paths.cfg_dir.join(name), source.join(name)))
        .collect();
    crate::config::commit_checked(work, files, || {
        if protected {
            service::update_meowz(paths, hash, &dll_hash)?;
        }
        Ok(())
    }).map_err(|e| match e {
        crate::config::CommitError::Unchanged(e) | crate::config::CommitError::Incomplete(e) => e,
    })
}

pub(in crate::system) fn install_meowz_locked(paths: &Paths) -> Result<()> {
    check_core_update(paths)?;
    check_architecture()?;
    println!("Скачиваю Breeze Core и Wintun из релиза Breeze…");
    let (data, hash) = crate::system::upgrade::meowz::desktop_archive()?;
    let work = unpack_release(paths, &data, hash)?;
    let source = work.0.join("unpacked");
    let mut service = PlatformService(paths);
    let live = service.running()? == Some(Core::MeowZ);
    if live && managed(paths)? != Core::MeowZ {
        return Err("Запущен неуправляемый Breeze Core".into());
    }
    let files = RELEASE_FILES
        .into_iter()
        .map(|name| (paths.cfg_dir.join(name), source.join(name)))
        .collect();
    if live {
        replace_running_files(&mut service, work, files)?;
    } else {
        crate::config::commit_files(work, files)?;
    }
    println!("Установлены Breeze Core и Wintun из релиза Breeze");
    Ok(())
}

pub(crate) fn check_trial(paths: &Paths) -> Result<()> {
    check_architecture()?;
    if !tun_enabled(paths, &get_preset(paths)) {
        return Err(format!("Пресеты для экспериментального запуска Breeze Core: {MEOWZ_PRESETS}."));
    }
    for path in [Core::MeowZ.binary(paths), paths.cfg_dir.join("wintun.dll")] {
        check_native_pe(&path)?;
    }
    let status = powershell(
        "$ErrorActionPreference = 'Stop'; \
         if (Get-CimInstance Win32_Service | Where-Object { $_.PathName -match 'meowz[.]exe' }) { exit 3 }",
    )
    .status()
    .map_err(|e| e.to_string())?;
    match status.code() {
        Some(0) => Ok(()),
        Some(3) => Err("Для ручного запуска требуется удалить SCM-службу Breeze Core".into()),
        _ => Err("Не удалось проверить автозапуск и службы Windows".into()),
    }
}

// Cold PowerShell DNS setup can outlast the normal four-second API probe.
fn wait_for_core_api(paths: &Paths, core: Core) -> bool {
    let started = std::time::Instant::now();
    loop {
        if wait_for_api(paths) {
            return true;
        }
        if core != Core::MeowZ
            || started.elapsed() >= Duration::from_secs(30)
            || windows_process::running() != Ok(Some(core))
        {
            return false;
        }
    }
}

pub(crate) fn lifecycle(paths: &Paths, start: bool) -> std::result::Result<(), LifecycleError> {
    paths.ensure_cfg_dir().map_err(|e| e.to_string())?;
    let _lock = update_lock(paths)?;
    let core = managed(paths)?;
    let mut service = PlatformService(paths);
    let running = CoreInfo::read(paths).running(service.running()?)?;
    match (start, running) {
        (true, None) => {
            if let Err(cause) = service.start(core) {
                let message = match service.stop(core) {
                    Ok(()) => cause,
                    Err(error) => format!("{cause}. Не удалось остановить ядро: {error}"),
                };
                return Err(match core {
                    Core::Mihomo => LifecycleError::MihomoService(message),
                    Core::MeowZ => LifecycleError::Other(message),
                });
            }
            Ok(())
        }
        (false, Some(_)) => service.stop(core).map_err(Into::into),
        _ => Ok(()),
    }
}

impl PlatformService<'_> {
    pub(super) fn platform_running(&self) -> Result<Option<Core>> {
        windows_process::running()
    }

    pub(super) fn platform_stop(&mut self, core: Core) -> Result<()> {
        if self.running()? != Some(core) {
            return Ok(());
        }
        if service::installed(self.0)? {
            service::stop()?;
            if self.running()?.is_some() {
                return Err("Работает ядро вне службы mihomo-lite".into());
            }
            return Ok(());
        }
        let bin = literal(&absolute(&core.binary(self.0))?);
        let launcher = install_launcher(self.0).map_err(|e| e.to_string())?;
        // Older mihomo builds may ignore Ctrl+C. Keep the validated process
        // handle for the fallback, never terminate by name or recycled PID.
        let finish = match core {
            Core::Mihomo => {
                "if ($signal.ExitCode -ne 0 -or !$p[0].WaitForExit(8000)) { \
                    if (!$p[0].HasExited) { $p[0].Kill() } }"
            }
            Core::MeowZ => "if ($signal.ExitCode -ne 0) { exit 4 }",
        };
        let stop = format!(
            "$signal = Start-Process -FilePath {} -ArgumentList @('interrupt', $p[0].Id) -PassThru; \
             $signal.WaitForExit(); {finish}",
            literal(&launcher)
        );
        elevated(&format!(
            "$ErrorActionPreference = 'Stop'; \
             $p = @(Get-Process {} -ErrorAction SilentlyContinue); \
             if ($p.Count -eq 0) {{ exit 0 }}; \
             if ($p.Count -ne 1 -or $p[0].Path -ne {bin}) {{ exit 2 }}; \
             $null = $p[0].Handle; {stop}; \
             if (!$p[0].WaitForExit(30000)) {{ exit 3 }}",
            core.name(),
        ))?;
        if self.running()?.is_some() {
            return Err("Процесс ядра остался после остановки".into());
        }
        Ok(())
    }

    pub(super) fn platform_start(&mut self, core: Core) -> Result<()> {
        if core == Core::MeowZ {
            crate::system::upgrade::meowz::apply_pending_locked(self.0);
            check_trial(self.0)?;
        }
        let home = match core {
            Core::Mihomo => self.0.cfg_dir.clone(),
            Core::MeowZ => self.0.cfg_dir.join("meowz"),
        };
        let home = absolute(&home)?;
        let config = home.join("config.yaml");
        let binary = absolute(&core.binary(self.0))?;
        if !config.is_file() || !binary.is_file() {
            return Err(format!(
                "Требуются {} и {}",
                binary.display(),
                config.display()
            ));
        }
        let api = std::net::SocketAddr::from(([127, 0, 0, 1], 9090));
        if std::net::TcpStream::connect_timeout(&api, Duration::from_millis(300)).is_ok() {
            return Err("Порт API 127.0.0.1:9090 уже занят".into());
        }
        if service::installed(self.0)? {
            return service::start(self.0, core);
        }
        let launcher = install_launcher(self.0).map_err(|e| e.to_string())?;
        elevated(&format!(
            "$ErrorActionPreference = 'Stop'; \
             if (Get-Process mihomo,meowz -ErrorAction SilentlyContinue) {{ exit 2 }}; \
             $p = Start-Process -FilePath {} -WorkingDirectory {} -PassThru \
                -ArgumentList ('core-config \"{{0}}\" \"{{1}}\" \"{{2}}\"' -f {}, {}, {}); \
             $p.WaitForExit(); exit $p.ExitCode",
            literal(&absolute(&launcher)?),
            literal(&home),
            literal(&binary),
            literal(&home),
            literal(&config),
        ))?;
        if !wait_for_core_api(self.0, core) || self.running()? != Some(core) {
            return Err(format!("{} не подтвердил готовность API", core.name()));
        }
        Ok(())
    }
}

impl PlatformService<'_> {
    pub(super) fn startup_mode(&self, source: Core, target: Core) -> Result<Startup> {
        // The per-user login action already follows managed-core.txt.
        if service::installed(self.0)? {
            service::check_files(self.0, target)?;
            if self.running()?.is_some() {
                service::check_files(self.0, source)?;
            }
            return Ok(Startup::Off);
        }
        Ok(if startup_registered()? {
            Startup::Enabled
        } else {
            Startup::Off
        })
    }

    pub(super) fn move_startup(&mut self, _: Core, to: Core, _: Startup) -> Result<()> {
        let home = match to {
            Core::Mihomo => self.0.cfg_dir.clone(),
            Core::MeowZ => self.0.cfg_dir.join("meowz"),
        };
        let binary = absolute(&to.binary(self.0))?;
        let args = format!("core \"{}\"", binary.display()).replace('\'', "''");
        // Preserve the launcher, principal, logon trigger, delay and task settings.
        elevated(&format!(
            "$ErrorActionPreference = 'Stop'; \
             $t = Get-ScheduledTask -TaskPath '\\' -TaskName '{STARTUP_TASK}'; \
             if (@($t.Actions).Count -ne 1) {{ throw 'Unexpected VPN task' }}; \
             $a = New-ScheduledTaskAction -Execute $t.Actions[0].Execute -Argument '{args}' -WorkingDirectory {}; \
             Set-ScheduledTask -TaskPath '\\' -TaskName '{STARTUP_TASK}' -Action $a | Out-Null; \
             $v = (Get-ScheduledTask -TaskPath '\\' -TaskName '{STARTUP_TASK}').Actions[0]; \
             if ($v.Arguments -ne $a.Arguments -or $v.WorkingDirectory -ne $a.WorkingDirectory) {{ throw 'VPN task update failed' }}",
             literal(&absolute(&home)?)
        ))
    }
}
