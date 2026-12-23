use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
fn executable_id(path: &Path) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = path.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
fn executable_id(path: &Path) -> io::Result<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::GetFileInformationByHandle;

    let file = std::fs::File::open(path)?;
    let mut info = std::mem::MaybeUninit::uninit();
    // SAFETY: file owns the live handle and the API initializes info on success.
    let info = unsafe {
        if GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) == 0 {
            return Err(io::Error::last_os_error());
        }
        info.assume_init()
    };
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok((u64::from(info.dwVolumeSerialNumber), index))
}

pub(super) struct RunningClient {
    exe: PathBuf,
    id: (u64, u64),
}

impl RunningClient {
    pub(super) fn detect() -> Option<Self> {
        // On Linux current_exe can point to a deleted file after replacement.
        let exe = crate::paths::client_executable().ok()?;
        let id = executable_id(&exe).ok()?;
        Some(Self { exe, id })
    }

    pub(super) fn replaced(&self) -> bool {
        executable_id(&self.exe).is_ok_and(|id| id != self.id)
    }

    // Returns true when the replacement has started and the old tray should exit.
    pub(super) fn restart_if_replaced(&self, cfg_dir: &Path) -> io::Result<bool> {
        if !self.replaced() {
            return Ok(false);
        }
        // A periodic poll can race the updater while it synchronizes the launcher.
        let _lock = match std::fs::File::open(cfg_dir.join("client-upgrade.lock")) {
            Ok(file) => {
                if file.try_lock_shared().is_err() {
                    return Ok(false);
                }
                Some(file)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            Err(std::process::Command::new(&self.exe)
                .env("MIHOMO_TRAY_PREVIOUS_VERSION", crate::paths::VERSION)
                .args(["tray", "run"])
                .exec())
        }
        #[cfg(any(target_os = "macos", windows))]
        {
            // AppKit registers the status item with the graphical session.
            // Start a fresh process so it gets its own registration.
            #[cfg(target_os = "macos")]
            let mut command = {
                use std::os::unix::process::CommandExt;
                let mut command = std::process::Command::new(&self.exe);
                // launchd cleans up the old LaunchAgent's process group on exit.
                command.process_group(0);
                command
            };
            #[cfg(windows)]
            let mut command = crate::windows::hidden(&self.exe);
            command
                .env("MIHOMO_TRAY_PREVIOUS_VERSION", crate::paths::VERSION)
                .args(["tray", "run"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()?;
            Ok(true)
        }
    }
}

#[test]
fn tray_detects_replacement_but_ignores_staging_and_rollback() {
    let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let exe = dir.0.join("vpn");
    let staged = dir.0.join("new");
    let old = dir.0.join("old");
    std::fs::write(&exe, "old").unwrap();
    let client = RunningClient {
        id: executable_id(&exe).unwrap(),
        exe: exe.clone(),
    };
    std::fs::write(&staged, "new").unwrap();
    assert!(!client.replaced());
    std::fs::rename(&exe, &old).unwrap();
    assert!(!client.replaced());
    std::fs::rename(&old, &exe).unwrap();
    assert!(!client.replaced());
    std::fs::rename(staged, &exe).unwrap();
    assert!(client.replaced());
    let lock = std::fs::File::create(dir.0.join("client-upgrade.lock")).unwrap();
    lock.lock().unwrap();
    assert!(!client.restart_if_replaced(&dir.0).unwrap());
}
