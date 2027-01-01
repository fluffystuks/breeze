use crate::{
    config::update_lock,
    core::Core,
    paths::{Paths, PrivateDir},
    system::core_switch,
};
#[cfg(any(windows, all(test, target_os = "macos")))]
mod pending;

use std::{fs, io::Read, path::Path, process::Command, time::Duration};

pub(in crate::system) fn artifact(source: &str, sha: &str) -> Result<Vec<u8>, String> {
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Нужен SHA-256 бинарника Breeze Core".into());
    }
    let mut bytes = Vec::new();
    if source.starts_with("https://") {
        let agent = ureq::AgentBuilder::new().https_only(true).build();
        super::retry_download(|| {
            bytes.clear();
            agent.get(source)
                .timeout(Duration::from_secs(90))
                .call()?
                .into_reader()
                .take(256 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)?;
            Ok(())
        }).map_err(|e| e.to_string())?;
        if bytes.len() > 256 * 1024 * 1024 {
            return Err("Размер загрузки Breeze Core превысил 256 МиБ".into());
        }
    } else {
        bytes = fs::read(source).map_err(|e| e.to_string())?;
    }
    super::verify_sha256(&bytes, sha)?;
    Ok(bytes)
}

#[cfg(any(windows, target_os = "macos"))]
pub(super) const BINARY_HASH: Option<&str> = option_env!("MEOWZ_BINARY_SHA256");

#[cfg(any(windows, target_os = "macos"))]
pub(in crate::system) fn desktop_archive() -> Result<(Vec<u8>, &'static str), String> {
    let (Some(tag), Some(archive), Some(binary)) = (
        option_env!("MEOWZ_RELEASE_TAG"),
        option_env!("MEOWZ_ARCHIVE_SHA256"),
        BINARY_HASH,
    ) else {
        return Err("Для этой сборки клиента не задан пакет Breeze Core. Используйте vpn upgrade breeze <файл> <SHA256>".into());
    };
    let file = if tag == "meowz-packages" {
        format!("{archive}.zip")
    } else {
        format!("{}.meowz.zip", super::release_asset_name())
    };
    let url = format!(
        "https://github.com/{}/releases/download/{tag}/{file}",
        crate::paths::GITHUB_REPO
    );
    println!("Скачиваем Breeze Core…");
    let bytes = artifact(&url, archive)?;
    println!("Проверяем Breeze Core…");
    Ok((bytes, binary))
}

#[cfg(any(windows, target_os = "macos"))]
pub(in crate::system) fn installed_hash(file: &Path) -> Result<Option<String>, String> {
    let mut input = match fs::File::open(file) {
        Ok(input) => input,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = [0; 32768];
    loop {
        let n = input.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    let actual: String = digest
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(Some(actual))
}

#[cfg(any(windows, target_os = "macos"))]
fn differs(file: &Path, hash: &str, deferred: &str) -> Result<bool, String> {
    Ok(installed_hash(file)?.is_some_and(|actual| {
        !actual.eq_ignore_ascii_case(hash) && deferred != format!("{actual} {hash}")
    }))
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn pending_meowz(paths: &Paths) -> Result<bool, String> {
    let Some(hash) = BINARY_HASH else {
        return Ok(false);
    };
    #[cfg(windows)]
    let deferred = pending::verified_pair(paths).unwrap_or_default();
    #[cfg(target_os = "macos")]
    let deferred = String::new();
    differs(&Core::MeowZ.binary(paths), hash, &deferred)
}

#[cfg(target_os = "macos")]
fn desktop(paths: &Paths, next_start: bool) -> Result<(), String> {
    check_home(paths)?;
    let (data, hash) = desktop_archive()?;
    let work = PrivateDir::new(&std::env::temp_dir()).map_err(|e| e.to_string())?;
    let file = work.0.join("meowz.zip");
    fs::write(&file, data).map_err(|e| e.to_string())?;
    let result = Command::new("/usr/bin/unzip")
        .arg("-p")
        .arg(file)
        .arg("meowz")
        .output()
        .map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err("Ошибка распаковки Breeze Core".into());
    }
    super::verify_sha256(&result.stdout, hash)?;
    install_bytes(paths, &result.stdout, hash, true, next_start)
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
fn only_offer_a_different_installed_kernel() {
    let dir = PrivateDir::new(&std::env::temp_dir()).unwrap();
    let file = dir.0.join("kernel");
    let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert!(!differs(&file, hash, "").unwrap());
    fs::write(&file, b"abc").unwrap();
    assert!(!differs(&file, hash, "").unwrap());
    fs::write(&file, b"old").unwrap();
    assert!(differs(&file, hash, "").unwrap());
    let actual = installed_hash(&file).unwrap().unwrap();
    let pending = format!("{actual} {hash}");
    assert!(!differs(&file, hash, &pending).unwrap());
    assert!(differs(&file, "another-release", &pending).unwrap());
    fs::write(&file, b"custom").unwrap();
    assert!(differs(&file, hash, &pending).unwrap());
}

#[cfg(target_os = "linux")]
pub(super) fn official(paths: &Paths) -> Result<(), String> {
    let (target, sha) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => (
            "x86_64-unknown-linux-musl",
            "1e3dbb0a019f3f9f97de164706fd742858e8c19a21ebb4c78273ac8cf949262d",
        ),
        ("linux", "aarch64") => (
            "aarch64-unknown-linux-musl",
            "1716002747b161886ee29e4ed3fbc9ccca715a43ccc47f44632812ebf37afd5f",
        ),
        _ => return Err("Нет сборки Breeze Core для этой платформы".into()),
    };
    check_home(paths)?;
    let folder = format!("meowz-v1.4.1-{target}");
    let url =
        format!("https://github.com/BryanHeBY/MeowZ/releases/download/v1.4.1/{folder}.tar.gz");
    let archive = artifact(&url, sha)?;
    let work = PrivateDir::new(&std::env::temp_dir()).map_err(|e| e.to_string())?;
    let file = work.0.join("meowz.tar.gz");
    fs::write(&file, archive).map_err(|e| e.to_string())?;
    let result = Command::new("tar")
        .arg("-xOzf")
        .arg(file)
        .arg(format!("{folder}/meowz"))
        .output()
        .map_err(|e| e.to_string())?;
    if !result.status.success() || result.stdout.is_empty() {
        return Err("Ошибка распаковки Breeze Core".into());
    }
    let digest = ring::digest::digest(&ring::digest::SHA256, &result.stdout);
    let hash: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    install_bytes(paths, &result.stdout, &hash, false, false)
}

fn check_home(paths: &Paths) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    core_switch::linux_backend::check_home(paths)?;
    #[cfg(target_os = "macos")]
    core_switch::require_service_home(paths)?;
    #[cfg(windows)]
    {
        let _ = paths;
        core_switch::windows_backend::check_architecture()?;
    }
    Ok(())
}

pub(super) fn install(paths: &Paths, source: &str, sha: &str) -> Result<(), String> {
    check_home(paths)?;
    let bytes = artifact(source, sha)?;
    install_bytes(paths, &bytes, sha, false, false)
}

fn install_bytes(paths: &Paths, bytes: &[u8], sha: &str, official: bool, _next_start: bool) -> Result<(), String> {
    paths.ensure_cfg_dir().map_err(|e| e.to_string())?;
    let _lock = if official { None } else { Some(update_lock(paths)?) };
    let live = core_switch::observed(paths)? == Some(Core::MeowZ);
    if live && !(official && cfg!(target_os = "macos") && core_switch::managed(paths)? == Core::MeowZ) {
        return Err("Сначала остановите Breeze Core через vpn off".into());
    }
    let dir = PrivateDir::new(&paths.cfg_dir).map_err(|e| e.to_string())?;
    let binary = std::path::absolute(
        dir.0
            .join(if cfg!(windows) { "meowz.exe" } else { "meowz-check" }),
    )
    .map_err(|e| e.to_string())?;
    fs::write(&binary, bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    {
        core_switch::windows_backend::check_core_update(paths)?;
        core_switch::windows_backend::check_native_pe(&binary)?;
        if core_switch::managed(paths)? == Core::MeowZ {
            core_switch::windows_backend::check_switch()?;
        }
    }
    let version = Command::new(&binary)
        .arg("-v")
        .current_dir(&dir.0)
        .env("MIHOMO_DIR", &dir.0)
        .output()
        .map_err(|e| e.to_string())?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&version.stdout),
        String::from_utf8_lossy(&version.stderr)
    );
    if !version.status.success() || !text.to_lowercase().contains("meowz") {
        return Err("Бинарник не подтвердил версию Breeze Core".into());
    }
    if core_switch::managed(paths)? == Core::MeowZ {
        core_switch::validate(
            &binary,
            &paths.cfg_dir.join("meowz"),
            Duration::from_secs(15),
        )?;
    }
    super::verify_sha256(&fs::read(&binary).map_err(|e| e.to_string())?, sha)?;
    #[cfg(target_os = "macos")]
    if live {
        return core_switch::replace_live(paths, &binary, sha, _next_start);
    }
    deploy(paths, &binary, sha)?;
    println!(
        "Установлен {} ({} {}, SHA-256 {sha})",
        text.trim(),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    Ok(())
}

#[cfg(windows)]
fn deploy(paths: &Paths, binary: &Path, _: &str) -> Result<(), String> {
    fs::rename(binary, Core::MeowZ.binary(paths)).map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
fn deploy(_: &Paths, binary: &Path, sha: &str) -> Result<(), String> {
    privileged(include_str!("install-macos.sh"), binary, sha)
}

#[cfg(target_os = "macos")]
pub(in crate::system) fn privileged(script: &str, binary: &Path, sha: &str) -> Result<(), String> {
    let mut command = if std::env::args().nth(1).as_deref() == Some("tray") || std::env::var("MIHOMO_TRAY_UPGRADE").as_deref() == Ok("1") {
        // Keep paths and the embedded installer out of AppleScript source.
        let mut command = Command::new("/usr/bin/osascript");
        command.args(["-e", r#"on run argv
    set cmd to "/bin/bash -c " & quoted form of (item 1 of argv) & " install-macos.sh --verified " & quoted form of (item 2 of argv) & " " & quoted form of (item 3 of argv)
    do shell script cmd with administrator privileges
end run"#, script]);
        command
    } else {
        let mut command = Command::new("/usr/bin/sudo");
        command.args(["/bin/bash", "-c", script, "install-macos.sh", "--verified"]);
        command
    };
    let status = command
        .arg(binary)
        .arg(sha)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Ошибка установки службы Breeze Core".into())
    }
}

#[cfg(target_os = "linux")]
fn deploy(_: &Paths, binary: &Path, sha: &str) -> Result<(), String> {
    let unit = include_str!("../mihomo-lite-meowz.service");
    let script = r#"
set -eu
unit=/etc/systemd/system/mihomo-lite-meowz.service
if [ -e "$unit" ] && ! grep -Fxq '# Installed by mihomo-lite' "$unit"; then
    echo "Служба создана вне mihomo-lite" >&2
    exit 1
fi
stage=$(mktemp -d /usr/local/bin/.meowz.XXXXXXXX)
trap 'rm -rf "$stage"' EXIT
install -m 755 "$1" "$stage/meowz"
echo "$2  $stage/meowz" | sha256sum -c -
if systemctl is-active --quiet mihomo-lite-meowz.service; then exit 1; fi
printf '%s' "$3" > "$stage/service"
install -m 644 "$stage/service" "$unit"
systemctl daemon-reload
mv -fT "$stage/meowz" /usr/local/bin/meowz
"#;
    let elevate = if std::env::args().nth(1).as_deref() == Some("tray") {
        "pkexec"
    } else {
        "sudo"
    };
    let status = Command::new(elevate)
        .args(["/bin/sh", "-c", script, "install-meowz"])
        .arg(binary)
        .arg(sha)
        .arg(unit)
        .status()
        .map_err(|e| format!("{elevate}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("Ошибка установки Breeze Core для systemd".into())
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub(super) fn install_locked(paths: &Paths) -> Result<(), String> {
    #[cfg(windows)]
    core_switch::windows_backend::install_meowz_locked(paths)?;
    #[cfg(target_os = "macos")]
    desktop(paths, false)?;
    remember(paths, BINARY_HASH.unwrap_or_default())
}

#[cfg(any(windows, target_os = "macos"))]
fn remember(paths: &Paths, hash: &str) -> Result<(), String> {
    if !hash.is_empty() {
        let work = PrivateDir::new(&paths.cfg_dir).map_err(|e| e.to_string())?;
        let tmp = work.0.join("sha");
        fs::write(&tmp, hash).and_then(|_| fs::rename(tmp, paths.cfg_dir.join("meowz-release.sha256")))
            .map_err(|e| format!("Не удалось сохранить SHA-256 Breeze Core: {e}"))?;
    }
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
pub(super) fn sync(paths: &Paths, previous: &str) -> Result<(), String> {
    use std::io::IsTerminal;
    let Some(target) = BINARY_HASH else { return Ok(()) };
    let binary = Core::MeowZ.binary(paths);
    if !binary.try_exists().map_err(|e| e.to_string())? {
        return Ok(());
    }
    paths.ensure_cfg_dir().map_err(|e| e.to_string())?;
    let _lock = update_lock(paths)?;
    let Some(actual) = installed_hash(&binary)? else { return Ok(()) };
    let known = fs::read_to_string(paths.cfg_dir.join("meowz-release.sha256")).unwrap_or_default();
    if actual.eq_ignore_ascii_case(target) {
        return Ok(());
    }
    #[cfg(windows)]
    if pending::verified_pair(paths).is_ok_and(|pair| pair == format!("{actual} {target}")) {
        if core_switch::observed(paths)? != Some(Core::MeowZ) {
            pending::apply(paths)?;
        }
        return Ok(());
    }
    if recognized(&actual, previous, &known) {
        remember(paths, &actual)?;
    } else {
        let prompt = "Установлена неизвестная сборка Breeze Core. Заменить её официальной? Работающий Breeze Core перейдёт на новую версию при следующем запуске.";
        let accepted = if std::env::var("MIHOMO_TRAY_UPGRADE").as_deref() == Ok("1") {
            crate::tray::kernel_dialog(prompt, true)?
        } else if std::io::stdin().is_terminal() {
            eprintln!("{prompt} [y/N]");
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer).map_err(|e| e.to_string())?;
            matches!(answer.trim(), "y" | "Y" | "да" | "Да")
        } else { false };
        if !accepted {
            println!("Сохранена текущая сборка Breeze Core");
            return Ok(());
        }
    }
    install_or_defer(paths, &actual, target).map(|_| ())
}

#[cfg(any(windows, target_os = "macos"))]
fn install_or_defer(paths: &Paths, _actual: &str, target: &str) -> Result<bool, String> {
    let running = core_switch::observed(paths)? == Some(Core::MeowZ);
    #[cfg(target_os = "macos")]
    {
        desktop(paths, true)?;
        remember(paths, target)?;
    }
    #[cfg(windows)]
    {
        let (archive, _) = desktop_archive()?;
        if running {
            if core_switch::managed(paths)? != Core::MeowZ {
                return Err("Запущен неуправляемый Breeze Core".into());
            }
            core_switch::windows_backend::unpack_release(paths, &archive, target)?;
            pending::save(paths, _actual, target, &archive)?;
        } else {
            core_switch::windows_backend::apply_release(paths, &archive, target)?;
            remember(paths, target)?;
        }
    }
    if running {
        println!("Проверенный Breeze Core будет использован при следующем запуске");
    }
    Ok(!running)
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn checked_install(paths: &Paths) -> Result<bool, String> {
    let _lock = update_lock(paths)?;
    let target = BINARY_HASH.ok_or("Нет сборки Breeze Core")?;
    let actual = installed_hash(&Core::MeowZ.binary(paths))?.ok_or("Breeze Core не установлен")?;
    if actual.eq_ignore_ascii_case(target) {
        return Ok(true);
    }
    install_or_defer(paths, &actual, target)
}

#[cfg(windows)]
pub(crate) fn apply_pending_locked(paths: &Paths) {
    if let Err(e) = pending::apply(paths) {
        eprintln!("Не удалось применить обновление Breeze Core: {e}. Пробую запустить установленную версию.");
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn recognized(actual: &str, previous: &str, known: &str) -> bool {
    [previous, known.trim()].iter().any(|hash| actual.eq_ignore_ascii_case(hash))
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
fn only_known_release_builds_can_be_replaced_silently() {
    assert!(recognized("abc", "ABC", ""));
    assert!(recognized("abc", "", "abc\n"));
    assert!(!recognized("custom", "old", "official"));
    assert!(!recognized("custom", "", ""));
}
