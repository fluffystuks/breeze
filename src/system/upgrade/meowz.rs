use crate::{
    config::update_lock,
    core::Core,
    paths::{Paths, PrivateDir},
    system::core_switch,
};
use std::{fs, io::Read, path::Path, process::Command, time::Duration};

pub(in crate::system) fn artifact(source: &str, sha: &str) -> Result<Vec<u8>, String> {
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Нужен SHA-256 бинарника MeowZ".into());
    }
    let mut bytes = Vec::new();
    if source.starts_with("https://") {
        let agent = ureq::AgentBuilder::new().https_only(true).build();
        agent
            .get(source)
            .timeout(Duration::from_secs(90))
            .call()
            .map_err(|e| e.to_string())?
            .into_reader()
            .take(256 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 256 * 1024 * 1024 {
            return Err("Размер загрузки MeowZ превысил 256 МиБ".into());
        }
    } else {
        bytes = fs::read(source).map_err(|e| e.to_string())?;
    }
    super::verify_sha256(&bytes, sha)?;
    Ok(bytes)
}

#[cfg(any(windows, target_os = "macos"))]
const BINARY_HASH: Option<&str> = option_env!("MEOWZ_BINARY_SHA256");

#[cfg(any(windows, target_os = "macos"))]
pub(in crate::system) fn desktop_archive() -> Result<(Vec<u8>, &'static str), String> {
    let (Some(tag), Some(archive), Some(binary)) = (
        option_env!("MEOWZ_RELEASE_TAG"),
        option_env!("MEOWZ_ARCHIVE_SHA256"),
        BINARY_HASH,
    ) else {
        return Err("Для этой сборки клиента не задан пакет MeowZ. Используйте vpn upgrade meowz <файл> <SHA256>".into());
    };
    let url = format!(
        "https://github.com/{}/releases/download/{tag}/{}.meowz.zip",
        crate::paths::GITHUB_REPO,
        super::release_asset_name()
    );
    Ok((artifact(&url, archive)?, binary))
}

#[cfg(any(windows, target_os = "macos"))]
fn differs(file: &Path, hash: &str) -> Result<bool, String> {
    let mut input = match fs::File::open(file) {
        Ok(input) => input,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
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
    Ok(!actual.eq_ignore_ascii_case(hash))
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn pending_meowz(paths: &Paths) -> Result<bool, String> {
    let Some(hash) = BINARY_HASH else {
        return Ok(false);
    };
    differs(&Core::MeowZ.binary(paths), hash)
}

#[cfg(target_os = "macos")]
pub(super) fn desktop(paths: &Paths) -> Result<(), String> {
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
        return Err("Ошибка распаковки MeowZ".into());
    }
    super::verify_sha256(&result.stdout, hash)?;
    install_bytes(paths, &result.stdout, hash)
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
fn only_offer_a_different_installed_kernel() {
    let dir = PrivateDir::new(&std::env::temp_dir()).unwrap();
    let file = dir.0.join("kernel");
    let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert!(!differs(&file, hash).unwrap());
    fs::write(&file, b"abc").unwrap();
    assert!(!differs(&file, hash).unwrap());
    fs::write(&file, b"old").unwrap();
    assert!(differs(&file, hash).unwrap());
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
        _ => return Err("Нет сборки MeowZ для этой платформы".into()),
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
        return Err("Ошибка распаковки MeowZ".into());
    }
    let digest = ring::digest::digest(&ring::digest::SHA256, &result.stdout);
    let hash: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    install_bytes(paths, &result.stdout, &hash)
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
    install_bytes(paths, &bytes, sha)
}

fn install_bytes(paths: &Paths, bytes: &[u8], sha: &str) -> Result<(), String> {
    paths.ensure_cfg_dir().map_err(|e| e.to_string())?;
    let _lock = update_lock(paths)?;
    if core_switch::observed(paths)? == Some(Core::MeowZ) {
        return Err("Сначала остановите MeowZ через vpn off".into());
    }
    let dir = PrivateDir::new(&paths.cfg_dir).map_err(|e| e.to_string())?;
    let binary = std::path::absolute(
        dir.0
            .join(if cfg!(windows) { "meowz.exe" } else { "meowz" }),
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
        return Err("Бинарник не подтвердил версию MeowZ".into());
    }
    if core_switch::managed(paths)? == Core::MeowZ {
        core_switch::validate(
            &binary,
            &paths.cfg_dir.join("meowz"),
            Duration::from_secs(15),
        )?;
    }
    super::verify_sha256(&fs::read(&binary).map_err(|e| e.to_string())?, sha)?;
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
    let script = include_str!("install-macos.sh");
    let mut command = if std::env::args().nth(1).as_deref() == Some("tray") {
        // Keep paths and the embedded installer out of AppleScript source.
        let mut command = Command::new("/usr/bin/osascript");
        command.args(["-e", r#"on run argv
    set cmd to "/bin/bash -c " & quoted form of (item 1 of argv) & " install-macos.sh --verified " & quoted form of (item 2 of argv) & " " & quoted form of (item 3 of argv)
    do shell script cmd with administrator privileges
end run"#, script]);
        command
    } else {
        let mut command = Command::new("/bin/bash");
        command.args(["-c", script, "install-macos.sh", "--verified"]);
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
        Err("Ошибка установки службы MeowZ".into())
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
        Err("Ошибка установки MeowZ для systemd".into())
    }
}
