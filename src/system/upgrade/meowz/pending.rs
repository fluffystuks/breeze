// Windows can keep both the executable and Wintun mapped until shutdown.
// Persist the original verified archive so the next start needs no network.
use super::*;

const MARKER: &str = "meowz-update.pending";
const ZIP: &str = "meowz-update.zip";

pub(super) fn save(paths: &Paths, actual: &str, target: &str, data: &[u8]) -> Result<(), String> {
    let dir = PrivateDir::new(&paths.cfg_dir).map_err(|e| e.to_string())?;
    fs::write(dir.0.join(ZIP), data).map_err(|e| e.to_string())?;
    fs::write(dir.0.join(MARKER), format!("{actual} {target}")).map_err(|e| e.to_string())?;
    let files = [ZIP, MARKER].map(|n| (paths.cfg_dir.join(n), dir.0.join(n)));
    crate::config::commit_files(dir, files.into())
}

fn read_archive(paths: &Paths, expected: &str) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    fs::File::open(paths.cfg_dir.join(ZIP))
        .and_then(|f| f.take(256 * 1024 * 1024 + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    super::super::verify_sha256(&data, expected)?;
    Ok(data)
}

#[cfg(windows)]
pub(super) fn verified_pair(paths: &Paths) -> Result<String, String> {
    let pair = fs::read_to_string(paths.cfg_dir.join(MARKER)).map_err(|e| e.to_string())?;
    read_archive(
        paths,
        option_env!("MEOWZ_ARCHIVE_SHA256").ok_or("Нет SHA-256 архива")?,
    )?;
    Ok(pair)
}

fn consume(
    paths: &Paths,
    binary: &Path,
    target: &str,
    expected: &str,
    install: impl FnOnce(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let marker = paths.cfg_dir.join(MARKER);
    if !marker.is_file() {
        return Ok(());
    }
    let pair = fs::read_to_string(&marker).map_err(|e| e.to_string())?;
    if let Some(actual) = installed_hash(binary)? {
        if actual != target && pair == format!("{actual} {target}") {
            let data = read_archive(paths, expected)?;
            install(&data)?;
            remember(paths, target)?;
        }
    }
    fs::remove_file(marker).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(paths.cfg_dir.join(ZIP));
    Ok(())
}

#[cfg(windows)]
pub(super) fn apply(paths: &Paths) -> Result<(), String> {
    let (Some(target), Some(expected)) = (BINARY_HASH, option_env!("MEOWZ_ARCHIVE_SHA256")) else {
        return Ok(());
    };
    consume(
        paths,
        &Core::MeowZ.binary(paths),
        target,
        expected,
        |data| core_switch::windows_backend::apply_release(paths, data, target),
    )
}

#[test]
fn offline_restart_rechecks_package_and_preserves_custom_builds() {
    let dir = PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: dir.0.clone(),
        mihomo_bin: dir.0.join("mihomo.exe"),
    };
    let binary = dir.0.join("meowz.exe");
    fs::write(&binary, b"old").unwrap();
    let actual = installed_hash(&binary).unwrap().unwrap();
    let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let queue = || save(&paths, &actual, "target", b"abc").unwrap();
    queue();
    fs::write(dir.0.join(ZIP), b"bad").unwrap();
    assert!(consume(&paths, &binary, "target", hash, |_| panic!()).is_err());
    queue();
    assert!(consume(&paths, &binary, "target", hash, |_| Err("locked".into())).is_err());
    assert_eq!(fs::read(&binary).unwrap(), b"old");
    consume(&paths, &binary, "target", hash, |data| {
        assert_eq!(data, b"abc");
        Ok(())
    })
    .unwrap();
    assert!(!dir.0.join(ZIP).exists());
    consume(&paths, &binary, "target", hash, |_| panic!()).unwrap();
    queue();
    consume(&paths, &binary, "other-release", hash, |_| panic!()).unwrap();
    queue();
    fs::write(&binary, b"custom").unwrap();
    consume(&paths, &binary, "target", hash, |_| panic!()).unwrap();
    assert_eq!(fs::read(&binary).unwrap(), b"custom");
}
