use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
use std::{env, fs};

use super::tray_process::{is_tray_running, spawn_tray_at, stop_tray};
use super::update_check::{
    fetch_remote_version, is_version_greater, now_unix_secs, write_update_state, UpdateState,
};
use super::{cmd_off, cmd_on, is_mihomo_running};
use crate::paths::{Paths, GITHUB_REPO, VERSION};
#[cfg(windows)]
use crate::windows::hidden;

fn release_asset_name() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    { "mihomo-lite-darwin-arm64" }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    { "mihomo-lite-darwin-amd64" }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    { if cfg!(feature = "linux-tray") { "mihomo-lite-linux-amd64-tray" } else { "mihomo-lite-linux-amd64" } }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    { if cfg!(feature = "linux-tray") { "mihomo-lite-linux-arm64-tray" } else { "mihomo-lite-linux-arm64" } }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    { "mihomo-lite-windows-amd64.exe" }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    { "mihomo-lite-windows-arm64.exe" }
}

pub(super) fn verify_sha256(data: &[u8], expected: &str) -> Result<(), String> {
    let digest = ring::digest::digest(&ring::digest::SHA256, data);
    let actual: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if data.is_empty() || !actual.eq_ignore_ascii_case(expected) {
        return Err("Ошибка SHA-256, обновление отменено".into());
    }
    Ok(())
}

fn client_hash<'a>(manifest: &'a str, asset: &str) -> Result<&'a str, String> {
    let mut matches = manifest.lines().filter_map(|line| {
        let mut fields = line.split_whitespace();
        let hash = fields.next()?;
        (fields.next()? == asset && fields.next().is_none()).then_some(hash)
    });
    match (matches.next(), matches.next()) {
        (Some(hash), None) if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => Ok(hash),
        _ => Err(format!("Нет однозначной SHA-256 для {asset}")),
    }
}

#[cfg(any(windows, test))]
fn replace_client(current: &std::path::Path, new: &std::path::Path) -> Result<(), String> {
    // Windows refuses to overwrite a mapped executable but allows renaming it.
    // Keep recovery files outside PrivateDir, which is deleted on every exit.
    if !new.is_file() {
        return Err(format!("Не найден новый клиент: {}", new.display()));
    }
    let mut nonce = [0; 8];
    getrandom::getrandom(&mut nonce).map_err(|e| e.to_string())?;
    let backup = current.with_extension(format!("{:016x}.old", u64::from_le_bytes(nonce)));
    fs::rename(current, &backup)
        .map_err(|e| format!("Не удалось сохранить {}: {e}", current.display()))?;
    if let Err(install) = fs::rename(new, current) {
        let mut rollback = fs::rename(&backup, current);
        for _ in 0..10 {
            if rollback.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            rollback = fs::rename(&backup, current);
        }
        if let Err(err) = rollback {
            // A scanner may block renaming the mapped file but allow a link.
            fs::hard_link(&backup, current).map_err(|link| {
                format!("Ошибка установки: {install}. Ошибка отката: {err} / {link}. Копия: {}", backup.display())
            })?;
            let _ = fs::remove_file(&backup);
        }
        return Err(format!("Ошибка установки: {install}. Прежний клиент восстановлен"));
    }
    let _ = fs::remove_file(backup);
    Ok(())
}

pub fn upgrade_client(paths: &Paths) -> Result<bool, String> {
    let remote = fetch_remote_version(5)
        .ok_or_else(|| "Не удалось проверить последнюю версию на GitHub".to_string())?;
    if !is_version_greater(&remote, VERSION) {
        println!("У вас уже установлена последняя версия Breeze (v{VERSION})");
        #[cfg(any(windows, target_os = "macos"))]
        meowz::sync(paths, "")?;
        return Ok(false);
    }

    paths.ensure_cfg_dir().map_err(|e| e.to_string())?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(paths.cfg_dir.join("client-upgrade.lock"))
        .map_err(|e| format!("Не удалось открыть блокировку обновления: {e}"))?;
    lock.try_lock().map_err(|e| format!("Не удалось заблокировать обновление клиента: {e}"))?;

    #[cfg(target_os = "macos")]
    {
        let exe = env::current_exe().map_err(|e| e.to_string())?;
        if let Some(prefix) = crate::paths::brew_prefix(&exe) {
            let client = prefix.join("opt/mihomo-lite/bin/vpn");
            let brew = prefix.join("bin/brew");
            for args in [&["update"][..], &["upgrade", "fluffystuks/tap/mihomo-lite"]] {
                let status = Command::new(&brew).args(args).status()
                    .map_err(|e| format!("Не удалось запустить Homebrew: {e}"))?;
                if !status.success() {
                    return Err("Не удалось обновить Breeze через Homebrew".into());
                }
            }
            check_client_version(&client, &remote)
                .map_err(|_| format!("В Homebrew ещё нет v{remote}. Повторите brew upgrade mihomo-lite позже."))?;
            // The running tray watches the opt symlink and reloads after the lock is released.
            return finish_client_upgrade(paths, &client, remote, false);
        }
    }

    let asset = release_asset_name();
    let tag = format!("v{remote}");
    let base = format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}");
    let url = format!("{base}/{asset}");
    println!("Скачиваю Breeze v{remote} ({asset})...");

    let agent = ureq::AgentBuilder::new()
        .https_only(true)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(60))
        .build();
    let sums = agent.get(&format!("{base}/SHA256SUMS.txt")).call()
        .map_err(|e| format!("Ошибка загрузки SHA256SUMS: {e}"))?
        .into_string().map_err(|e| e.to_string())?;
    let expected = client_hash(&sums, asset)?;
    let resp = agent
        .get(&url)
        .set("User-Agent", "Breeze")
        .call()
        .map_err(|e| format!("Ошибка скачивания {url}: {e}"))?;

    const MAX_CLIENT_SIZE: u64 = 64 * 1024 * 1024;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(MAX_CLIENT_SIZE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Ошибка чтения бинарника: {e}"))?;
    if bytes.len() as u64 > MAX_CLIENT_SIZE {
        return Err("Размер клиента превышает 64 МиБ".into());
    }

    println!("Проверяем клиент…");
    verify_sha256(&bytes, expected)?;
    let current_exe = env::current_exe().map_err(|e| format!("Не удалось определить путь exe: {e}"))?;
    let parent = current_exe.parent().ok_or("Не найден каталог клиента")?;
    #[cfg(target_os = "linux")]
    let system_install = current_exe == std::path::Path::new("/usr/local/bin/vpn");
    #[cfg(not(target_os = "linux"))]
    let system_install = false;
    let staging = if system_install { env::temp_dir() } else { parent.to_owned() };
    let work = crate::paths::PrivateDir::new(&staging).map_err(|e| e.to_string())?;
    let tmp_exe = work.0.join(asset);
    fs::write(&tmp_exe, &bytes).map_err(|e| format!("Ошибка записи {}: {e}", tmp_exe.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp_exe, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }

    check_client_version(&tmp_exe, &remote)?;

    // A tray-initiated upgrade hands restart back to the waiting tray.
    let tray_reloads_itself = env::var("MIHOMO_TRAY_UPGRADE").as_deref() == Ok("1");
    // Windows trays detect the new file ID after the upgrade lock is released.
    let tray_was_running = !cfg!(windows) && !tray_reloads_itself && is_tray_running();
    if tray_was_running {
        stop_tray();
        for _ in 0..10 {
            if !is_tray_running() {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    #[cfg(windows)]
    let replaced = replace_client(&current_exe, &tmp_exe);
    #[cfg(unix)]
    let replaced = if system_install {
        install_system_client(&tmp_exe, &current_exe)
    } else {
        fs::rename(&tmp_exe, &current_exe).map_err(|e| format!("Не удалось заменить бинарник: {e}"))
    };
    if let Err(e) = replaced {
        if tray_was_running {
            let _ = spawn_tray_at(&current_exe);
        }
        return Err(e);
    }

    finish_client_upgrade(paths, &current_exe, remote, tray_was_running)
}

fn finish_client_upgrade(
    paths: &Paths, current_exe: &Path, remote: String, tray_was_running: bool,
) -> Result<bool, String> {
    #[cfg(windows)]
    {
        // Only the replacement binary contains the new launcher and migration code.
        let sync = hidden(current_exe).env("MIHOMO_SYNC_LAUNCHER", "1").status();
        if !sync.is_ok_and(|status| status.success()) {
            eprintln!("Не удалось обновить лаунчер. Повторите настройку через vpn status.");
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    let kernel = {
        #[cfg(windows)]
        let mut child = hidden(current_exe);
        #[cfg(target_os = "macos")]
        let mut child = Command::new(current_exe);
        child.args(["upgrade", "client"])
            .env("MIHOMO_SYNC_MEOWZ", meowz::BINARY_HASH.unwrap_or(""))
            .status()
    };

    write_update_state(
        paths,
        &UpdateState {
            checked_at: now_unix_secs(),
            latest_version: remote.clone(),
            notified_version: remote.clone(),
        },
    );

    println!("Клиент Breeze обновлён: v{VERSION} -> v{remote}");
    if tray_was_running {
        if let Err(e) = spawn_tray_at(current_exe) {
            eprintln!("Не удалось вернуть значок трея: {e}");
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    if !kernel.is_ok_and(|s| s.success()) && env::var("MIHOMO_TRAY_UPGRADE").as_deref() != Ok("1") {
        return Err("Клиент обновлён. Повторите обновление Breeze Core через vpn upgrade client".into());
    }
    Ok(true)
}

fn check_client_version(candidate: &Path, version: &str) -> Result<(), String> {
    #[cfg(windows)]
    let mut command = hidden(candidate);
    #[cfg(unix)]
    let mut command = Command::new(candidate);
    let output = command.arg("version").output()
        .map_err(|e| format!("Не удалось запустить скачанный клиент: {e}"))?;
    if !output.status.success() || String::from_utf8_lossy(&output.stdout).trim() != format!("mihomo-lite v{version}") {
        return Err(format!("Скачанный клиент не подтвердил версию v{version}"));
    }
    Ok(())
}

#[cfg(unix)]
fn install_system_client(src: &Path, dest: &Path) -> Result<(), String> {
    let elevate = if env::var("MIHOMO_TRAY_UPGRADE").as_deref() == Ok("1") {
        "pkexec"
    } else {
        "sudo"
    };
    // Stage on the destination filesystem so the last operation is an atomic rename.
    let script = r#"
        set -eu
        staged=$(/usr/bin/mktemp -- "${2}.XXXXXX")
        trap '/usr/bin/rm -f -- "$staged"' EXIT
        /usr/bin/install -m 755 -- "$1" "$staged"
        /usr/bin/mv -fT -- "$staged" "$2"
    "#;
    let status = Command::new(elevate)
        .args(["/bin/sh", "-c", script, "vpn-upgrade"])
        .arg(src)
        .arg(dest)
        .status();
    if !status.is_ok_and(|status| status.success()) {
        return Err(format!("Не удалось установить {}", dest.display()));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn tray_core_install(dest: &Path) -> bool {
    dest == Path::new(crate::paths::MAC_CORE) && env::args().nth(1).as_deref() == Some("tray")
}

fn install_binary(src: &std::path::Path, dest: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if tray_core_install(dest) {
        // Stage in the root-owned service directory and publish by rename.
        // Never interpolate a path in AppleScript or a shell command.
        let digest = ring::digest::digest(&ring::digest::SHA256,
            &fs::read(src).map_err(|e| e.to_string())?);
        let hash: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let script = r#"set -eu
cd /Library/PrivilegedHelperTools/mihomo-lite
stage=$(/usr/bin/mktemp -d .upgrade.XXXXXXXX)
trap '/bin/rm -f "$stage/mihomo"; /bin/rmdir "$stage"' EXIT
/usr/bin/install -o root -g wheel -m 755 "$1" "$stage/mihomo"
actual=$(/usr/bin/shasum -a 256 "$stage/mihomo")
test "${actual%% *}" = "$2"
/bin/mv -f "$stage/mihomo" mihomo"#;
        let status = Command::new("/usr/bin/osascript").args(["-e", r#"on run argv
    set cmd to "/bin/bash -c " & quoted form of (item 1 of argv) & " install " & quoted form of (item 2 of argv) & " " & quoted form of (item 3 of argv)
    do shell script cmd with administrator privileges
end run"#, script]).arg(src).arg(hash).status().map_err(|e| e.to_string())?;
        return if status.success() { Ok(()) } else { Err("Установка mihomo отменена или завершилась ошибкой".into()) };
    }
    #[cfg(unix)]
    let elevate = if cfg!(target_os = "linux") && env::var("MIHOMO_TRAY_UPGRADE").as_deref() == Ok("1") {
        "pkexec"
    } else {
        "sudo"
    };
    #[cfg(unix)]
    if !Command::new(elevate).args(["/usr/bin/install", "-m", "755"]).arg(src).arg(dest)
        .status().is_ok_and(|s| s.success()) {
        return Err(format!("Не удалось установить {}", dest.display()));
    }
    #[cfg(windows)]
    fs::copy(src, dest).map_err(|e| format!("Не удалось установить {}: {e}", dest.display()))?;
    Ok(())
}

fn stop_for_upgrade(paths: &Paths) -> bool {
    if cmd_off(paths) != 0 {
        return false;
    }
    for _ in 0..20 {
        if !is_mihomo_running() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    false
}

fn switch_core(paths: &Paths, candidate: &std::path::Path, work: crate::paths::PrivateDir) -> Result<(), String> {
    let dest = &paths.mihomo_bin;
    let backup = work.0.join("previous-core");
    let had_core = dest.try_exists().map_err(|e| e.to_string())?;
    if had_core {
        fs::copy(dest, &backup).map_err(|e| format!("Не удалось сохранить ядро: {e}"))?;
    }
    let running = is_mihomo_running();
    #[cfg(target_os = "macos")]
    let staged = tray_core_install(dest);
    #[cfg(not(target_os = "macos"))]
    let staged = false;
    // The running process retains its old executable across an atomic rename.
    // Cancelling the authorization prompt must leave that process running.
    if staged {
        install_binary(candidate, dest)?;
    }
    if running && (!had_core || !stop_for_upgrade(paths)) {
        if staged && had_core { install_binary(&backup, dest)?; }
        return Err("Не удалось безопасно остановить ядро".into());
    }
    let installed = if staged { Ok(()) } else { install_binary(candidate, dest) };
    let result = installed.and_then(|_| {
        if running && (cmd_on(paths, true) != 0 || !crate::api::wait_for_api(paths)) {
            return Err("Новое ядро не запустилось или API недоступен".into());
        }
        Ok(())
    });
    if let Err(e) = result {
        if !had_core {
            return Err(e);
        }
        if (is_mihomo_running() && !stop_for_upgrade(paths)) || install_binary(&backup, dest).is_err() {
            std::mem::forget(work);
            return Err(format!("{e}. Не удалось вернуть ядро. Копия: {}", backup.display()));
        }
        if running && (cmd_on(paths, true) != 0 || !crate::api::wait_for_api(paths)) {
            return Err(format!("{e}. Прежнее ядро возвращено, запуск не подтверждён"));
        }
        return Err(format!("{e}. Прежнее ядро восстановлено"));
    }
    Ok(())
}

pub(crate) fn install_release_meowz(paths: &Paths) -> Result<(), String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        paths.ensure_cfg_dir().map_err(|e| e.to_string())?;
        let _lock = crate::config::update_lock(paths)?;
        meowz::install_locked(paths)
    }
    #[cfg(target_os = "linux")]
    { meowz::official(paths) }
}

fn install_meowz(paths: &Paths) -> i32 {
    match install_release_meowz(paths) {
        Ok(()) => 0,
        Err(e) => { eprintln!("{e}"); 1 }
    }
}

#[derive(serde::Deserialize)]
struct MihomoRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(serde::Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: Option<String>,
    digest: Option<String>,
}

impl MihomoRelease {
    fn download(&self, name: &str) -> Result<(String, &str), String> {
        let asset = self.assets.iter().find(|a| a.name == name)
            .ok_or_else(|| format!("В релизе отсутствует {name}"))?;
        let sha = asset.digest.as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| format!("Нет SHA-256 для {name}"))?;
        let url = asset.browser_download_url.clone().unwrap_or_else(|| {
            format!("https://github.com/MetaCubeX/mihomo/releases/download/{}/{name}", self.tag_name.trim())
        });
        Ok((url, sha))
    }
}

pub fn upgrade_core(paths: &Paths) -> i32 {
    #[cfg(windows)]
    if let Err(e) = super::core_switch::windows_backend::check_core_update(paths) {
        eprintln!("{e}");
        return 1;
    }
    match super::core_switch::managed(paths) {
        Ok(crate::core::Core::MeowZ) => return install_meowz(paths),
        Ok(crate::core::Core::Mihomo) => {}
        Err(e) => { eprintln!("{e}"); return 1; }
    }
    #[cfg(target_os = "macos")]
    {
        if paths.mihomo_bin != std::path::Path::new(crate::paths::MAC_CORE) {
            let status = Command::new("brew").args(["upgrade", "mihomo"]).status();
            return i32::from(!status.is_ok_and(|s| s.success()));
        }
    }

    {
        let agent = ureq::AgentBuilder::new()
            .https_only(true)
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(60))
            .build();

        let rel: MihomoRelease = match agent
            .get("https://api.github.com/repos/MetaCubeX/mihomo/releases/latest")
            .set("User-Agent", "Breeze")
            .call()
            .and_then(|r| r.into_json().map_err(|e| ureq::Error::from(std::io::Error::other(e))))
        {
            Ok(v) => v,
            Err(e) => {
                eprintln!("Не удалось получить последнюю версию mihomo с GitHub: {e}");
                return 1;
            }
        };

        let tag = rel.tag_name.trim();
        if tag.is_empty() {
            eprintln!("Не удалось определить тег релиза mihomo");
            return 1;
        }

        if paths.mihomo_bin.exists() {
            if let Ok(out) = Command::new(&paths.mihomo_bin).arg("-v").output() {
                let ver_out = String::from_utf8_lossy(&out.stdout);
                if ver_out.contains(tag) {
                    println!("У вас уже установлена последняя версия mihomo ({tag})");
                    return 0;
                }
            }
        }

        #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
        let asset_name = format!("mihomo-darwin-amd64-compatible-{tag}.gz");
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let asset_name = format!("mihomo-darwin-arm64-{tag}.gz");
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        let asset_name = format!("mihomo-linux-amd64-compatible-{tag}.gz");
        #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
        let asset_name = format!("mihomo-linux-arm64-{tag}.gz");
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        let asset_name = format!("mihomo-windows-amd64-compatible-{tag}.zip");
        #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
        let asset_name = format!("mihomo-windows-arm64-{tag}.zip");

        let (dl_url, expected) = match rel.download(&asset_name) {
            Ok(download) => download,
            Err(e) => {
                eprintln!("{e}");
                return 1;
            }
        };
        println!("Скачиваю mihomo {tag} ({asset_name})...");
        let resp = match agent.get(&dl_url).set("User-Agent", "Breeze").call() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("Ошибка скачивания {dl_url}: {e}");
                return 1;
            }
        };
        let mut bytes = Vec::new();
        if let Err(e) = resp.into_reader().read_to_end(&mut bytes) {
            eprintln!("Ошибка чтения архива: {e}");
            return 1;
        }
        if let Err(e) = verify_sha256(&bytes, expected) {
            eprintln!("{asset_name}: {e}");
            return 1;
        }
        let work = match crate::paths::PrivateDir::new(&env::temp_dir()) {
            Ok(dir) => dir,
            Err(e) => {
                eprintln!("Ошибка временного каталога: {e}");
                return 1;
            }
        };
        let tmp_archive = work.0.join(if cfg!(windows) { "core.zip" } else { "core.gz" });
        if let Err(e) = fs::write(&tmp_archive, &bytes) {
            eprintln!("Ошибка сохранения архива: {e}");
            return 1;
        }

        #[cfg(unix)]
        let candidate = {
            let tmp_bin = work.0.join("mihomo.new");
            let output = match fs::File::create(&tmp_bin) {
                Ok(file) => file,
                Err(e) => {
                    eprintln!("Не удалось создать файл ядра: {e}");
                    return 1;
                }
            };
            let gz_ok = Command::new("gzip")
                .args(["-dc"])
                .arg(&tmp_archive)
                .stdout(output)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            let _ = fs::remove_file(&tmp_archive);
            use std::os::unix::fs::PermissionsExt;
            if !gz_ok || fs::set_permissions(&tmp_bin, fs::Permissions::from_mode(0o755)).is_err() {
                eprintln!("Ошибка распаковки {asset_name}");
                let _ = fs::remove_file(&tmp_bin);
                return 1;
            }
            let valid = Command::new(&tmp_bin)
                .arg("-v")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !valid {
                eprintln!("Ошибка: скачанный mihomo не прошёл проверку -v");
                let _ = fs::remove_file(&tmp_bin);
                return 1;
            }
            tmp_bin
        };

        #[cfg(target_os = "windows")]
        let candidate = {
            let tmp_dir = work.0.join("unpacked");
            let ps_extract = format!(
                "Expand-Archive -Path '{}' -DestinationPath '{}' -Force",
                tmp_archive.to_string_lossy().replace('\'', "''"),
                tmp_dir.to_string_lossy().replace('\'', "''")
            );
            let ok_zip = hidden("powershell.exe")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_extract])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            let _ = fs::remove_file(&tmp_archive);
            if !ok_zip {
                eprintln!("Ошибка распаковки {asset_name}");
                return 1;
            }
            let exe_src = fs::read_dir(&tmp_dir)
                .ok()
                .and_then(|entries| {
                    entries
                        .filter_map(|e| e.ok())
                        .map(|e| e.path())
                        .find(|p| p.extension().and_then(|s| s.to_str()) == Some("exe"))
                });
            let Some(exe_src) = exe_src else {
                eprintln!("Не найден .exe в архиве");
                let _ = fs::remove_dir_all(&tmp_dir);
                return 1;
            };
            let valid = Command::new(&exe_src)
                .arg("-v")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !valid {
                eprintln!("Ошибка: скачанный mihomo.exe не прошёл проверку");
                let _ = fs::remove_dir_all(&tmp_dir);
                return 1;
            }
            exe_src
        };

        if let Err(e) = switch_core(paths, &candidate, work) {
            eprintln!("{e}");
            return 1;
        }
        println!("mihomo обновлён до {tag}");
        0
    }
}

pub(super) mod meowz;

pub fn cmd_upgrade(paths: &Paths, args: &[String]) -> i32 {
    #[cfg(any(windows, target_os = "macos"))]
    if args == ["client"] {
        if let Ok(previous) = env::var("MIHOMO_SYNC_MEOWZ") {
            return match meowz::sync(paths, &previous) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("{e}");
                    if env::var("MIHOMO_TRAY_UPGRADE").as_deref() == Ok("1") {
                        let _ = crate::tray::kernel_dialog(&format!("Клиент обновлён. Breeze Core: {e}"), false);
                    }
                    1
                }
            };
        }
    }
    let target = args.first().map(String::as_str).unwrap_or("");
    let target = if target == "breeze" { "meowz" } else { target };
    if matches!(target, "meowz" | "core") && args.len() > 1 {
        let [_, source, sha] = args else {
            eprintln!("Использование: vpn upgrade breeze <файл|HTTPS-URL> <SHA256>");
            return 1;
        };
        if target == "core" && !matches!(super::core_switch::managed(paths), Ok(crate::core::Core::MeowZ)) {
            eprintln!("Для установки Breeze Core используйте vpn upgrade breeze");
            return 1;
        }
        return match meowz::install(paths, source, sha) {
            Ok(()) => 0,
            Err(e) => { eprintln!("{e}"); 1 }
        };
    }
    if args.len() > 1 {
        eprintln!("Использование: vpn upgrade [client|core|breeze]");
        return 1;
    }
    let mode = if target.is_empty() { "all" } else { target };
    match mode {
        "client" => match upgrade_client(paths) {
            Ok(_) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        "meowz" => install_meowz(paths),
        "core" => upgrade_core(paths),
        "all" => {
            let mut rc = 0;
            if let Err(e) = upgrade_client(paths) {
                eprintln!("{e}");
                rc = 1;
            }
            if matches!(super::core_switch::managed(paths), Ok(crate::core::Core::MeowZ)) {
                #[cfg(target_os = "linux")]
                println!("Для установки Breeze Core выполните vpn upgrade core");
                return rc;
            }
            if upgrade_core(paths) != 0 {
                rc = 1;
            }
            rc
        }
        _ => {
            eprintln!("Использование: vpn upgrade [client|core|breeze]");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_requires_exact_asset_and_valid_digest() {
        let sha = "ab".repeat(32);
        let release: MihomoRelease = serde_json::from_value(serde_json::json!({
            "tag_name": "v1",
            "assets": [
                {"name":"a.zip", "digest":format!("sha256:{sha}")},
                {"name":"b.zip", "digest":null},
                {"name":"c.zip", "digest":"sha256:bad"},
                {"name":"d.zip", "digest":format!("sha256:{sha}"), "browser_download_url":"https://example.invalid/d.zip"}
            ]
        })).unwrap();
        assert_eq!(release.download("a.zip").unwrap(), (
            "https://github.com/MetaCubeX/mihomo/releases/download/v1/a.zip".into(), sha.as_str()
        ));
        assert_eq!(release.download("d.zip").unwrap().0, "https://example.invalid/d.zip");
        for name in ["a", "b.zip", "c.zip"] {
            assert!(release.download(name).is_err());
        }
    }

    #[test]
    fn client_install_preserves_original_on_failure_and_keeps_existing_backup() {
        let work = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
        let exe = work.0.join("vpn.exe");
        fs::write(&exe, b"old").unwrap();
        let backup = exe.with_extension("old");
        fs::write(&backup, b"previous").unwrap();
        assert!(replace_client(&exe, &work.0.join("missing")).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"old");
        assert_eq!(fs::read(&backup).unwrap(), b"previous");
        let staged = work.0.join("new");
        fs::write(&staged, b"new").unwrap();
        replace_client(&exe, &staged).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert_eq!(fs::read(&backup).unwrap(), b"previous");
    }

    #[cfg(windows)]
    #[test]
    fn replace_running_windows_client() {
        let work = crate::paths::PrivateDir::new(&env::temp_dir()).unwrap();
        let exe = work.0.join("vpn.exe");
        let staged = work.0.join("new");
        fs::copy(env::current_exe().unwrap(), &exe).unwrap();
        fs::write(&staged, b"replacement").unwrap();
        let mut child = Command::new(&exe)
            .args(["wait_for_client_replacement", "--ignored"])
            .stdin(Stdio::piped())
            .spawn().unwrap();
        // Deny deletion of the staged file to force rollback while the old image runs.
        use std::os::windows::fs::OpenOptionsExt;
        let locked = fs::OpenOptions::new().read(true).share_mode(1).open(&staged).unwrap();
        let failure = replace_client(&exe, &staged).unwrap_err();
        assert!(failure.contains("восстановлен"), "{failure}");
        assert_eq!(fs::metadata(&exe).unwrap().len(), fs::metadata(env::current_exe().unwrap()).unwrap().len());
        drop(locked);
        let result = replace_client(&exe, &staged);
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
        result.unwrap();
        assert_eq!(fs::read(exe).unwrap(), b"replacement");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "helper for replace_running_windows_client"]
    fn wait_for_client_replacement() {
        let _ = std::io::stdin().read(&mut [0]);
    }

    #[test]
    fn checksums_require_exact_asset_and_intact_bytes() {
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let sums = format!("bad  vpn.exe\n{hash}  vpn\n");
        assert!(verify_sha256(b"abc", client_hash(&sums, "vpn").unwrap()).is_ok());
        assert!(verify_sha256(b"abd", hash).is_err());
        assert!(verify_sha256(b"abc", "").is_err());
        assert!(client_hash(&sums, "other").is_err());
        assert!(client_hash(&sums.repeat(2), "vpn").is_err());
    }
}
