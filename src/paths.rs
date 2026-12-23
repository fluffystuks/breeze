use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASE_CHANNEL: &str = "latest/download";
pub const GITHUB_REPO: &str = "fluffystuks/mihomo-lite";

// Homebrew removes old Cellar versions. LaunchAgents and the tray must follow opt.
#[cfg(target_os = "macos")]
pub(crate) fn brew_prefix(exe: &Path) -> Option<PathBuf> {
    // macOS may return the launch symlink (bin/vpn or opt/...) from current_exe.
    let resolved = exe.canonicalize().ok()?;
    keg_prefix(&resolved).map(Path::to_owned)
}

#[cfg(target_os = "macos")]
fn keg_prefix(exe: &Path) -> Option<&Path> {
    let formula = exe.parent()?.parent()?.parent()?;
    if !exe.ends_with("bin/vpn") || !formula.ends_with("Cellar/mihomo-lite") {
        return None;
    }
    formula.parent()?.parent()
}

pub(crate) fn client_executable() -> io::Result<PathBuf> {
    let exe = env::current_exe()?;
    #[cfg(target_os = "macos")]
    if let Some(prefix) = brew_prefix(&exe) {
        return Ok(prefix.join("opt/mihomo-lite/bin/vpn"));
    }
    Ok(exe)
}

#[derive(Debug, Clone)]
pub struct Paths {
    pub cfg_dir: PathBuf,
    pub mihomo_bin: PathBuf,
}

impl Paths {
    pub fn detect() -> Self {
        let cfg_dir = detect_cfg_dir();
        #[cfg(unix)]
        for name in ["config.yaml", "config.yaml.bak", "subscription.url", "subscriptions.json", "sub.txt", "api.secret"] {
            use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
            if let Ok(file) = fs::OpenOptions::new().read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(cfg_dir.join(name))
            {
                if let Ok(meta) = file.metadata() {
                    if meta.is_file() && meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 != 0 {
                        if let Err(e) = file.set_permissions(fs::Permissions::from_mode(0o600)) {
                            eprintln!("Не удалось закрыть доступ к {name}: {e}");
                        }
                    }
                }
            }
        }
        let mihomo_bin = detect_mihomo_bin(&cfg_dir);
        Self {
            cfg_dir,
            mihomo_bin,
        }
    }

    pub fn core_txt(&self) -> PathBuf {
        self.cfg_dir.join("core.txt")
    }

    pub fn config_yaml(&self) -> PathBuf {
        self.cfg_dir.join("config.yaml")
    }

    pub fn subscription_url(&self) -> PathBuf {
        self.cfg_dir.join("subscription.url")
    }

    pub fn sub_txt(&self) -> PathBuf {
        self.cfg_dir.join("sub.txt")
    }

    pub fn api_secret(&self) -> PathBuf {
        self.cfg_dir.join("api.secret")
    }

    pub fn preset_txt(&self) -> PathBuf {
        self.cfg_dir.join("preset.txt")
    }

    pub fn mode_txt(&self) -> PathBuf {
        self.cfg_dir.join("mode.txt")
    }

    pub fn custom_rules(&self) -> PathBuf {
        self.cfg_dir.join("custom-rules.txt")
    }

    pub fn update_check_off(&self) -> PathBuf {
        self.cfg_dir.join("update-check.off")
    }

    pub fn client_update_state(&self) -> PathBuf {
        self.cfg_dir.join("client-update.state")
    }

    pub fn autoupdate_hours(&self) -> PathBuf {
        self.cfg_dir.join("autoupdate.hours")
    }

    pub fn autoupdate_log(&self) -> PathBuf {
        self.cfg_dir.join("autoupdate.log")
    }

    pub fn ensure_cfg_dir(&self) -> io::Result<()> {
        fs::create_dir_all(&self.cfg_dir)
    }
}

pub fn detect_cfg_dir() -> PathBuf {
    if let Ok(override_dir) = env::var("MIHOMO_DIR") {
        if !override_dir.trim().is_empty() {
            return PathBuf::from(override_dir);
        }
    }

    #[cfg(target_os = "macos")]
    {
        if Path::new("/opt/homebrew").is_dir() {
            PathBuf::from("/opt/homebrew/etc/mihomo")
        } else {
            PathBuf::from("/usr/local/etc/mihomo")
        }
    }

    #[cfg(target_os = "linux")]
    {
        PathBuf::from("/etc/mihomo")
    }

    #[cfg(target_os = "windows")]
    {
        let local = env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(local).join("mihomo")
    }
}

#[cfg(target_os = "macos")]
pub const MAC_CORE: &str = "/Library/PrivilegedHelperTools/mihomo-lite/mihomo";

pub fn detect_mihomo_bin(cfg_dir: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    let bin_name = "mihomo.exe";
    #[cfg(not(target_os = "windows"))]
    let bin_name = "mihomo";

    #[cfg(target_os = "macos")]
    if Path::new(MAC_CORE).is_file() {
        return PathBuf::from(MAC_CORE);
    }

    if let Some(found) = find_in_path(bin_name) {
        return found;
    }

    #[cfg(target_os = "macos")]
    {
        for candidate in ["/opt/homebrew/bin/mihomo", "/usr/local/bin/mihomo"] {
            if Path::new(candidate).is_file() {
                return PathBuf::from(candidate);
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        for candidate in ["/usr/local/bin/mihomo", "/usr/bin/mihomo"] {
            if Path::new(candidate).is_file() {
                return PathBuf::from(candidate);
            }
        }
    }

    cfg_dir.join(bin_name)
}

pub fn find_in_path(program: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let full = dir.join(program);
        if full.is_file() {
            return Some(full);
        }
    }
    None
}

pub struct PrivateDir(pub PathBuf);

impl PrivateDir {
    pub fn new(parent: &Path) -> io::Result<Self> {
        let mut id = [0; 16];
        getrandom::getrandom(&mut id).map_err(|e| io::Error::other(e.to_string()))?;
        let path = parent.join(format!(".mihomo-{:032x}", u128::from_le_bytes(id)));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn write_utf8_file(path: &Path, content: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let dir = PrivateDir::new(path.parent().unwrap_or(Path::new(".")))?;
        let tmp = dir.0.join("data");
        let mut file = fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(&tmp)?;
        file.write_all(content.as_bytes())?;
        fs::rename(tmp, path)
    }
    #[cfg(not(unix))]
    fs::write(path, content.as_bytes())
}

pub fn read_trimmed(path: &Path) -> Option<String> {
    let s = fs::read_to_string(path).ok()?;
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[cfg(target_os = "macos")]
    #[test]
    fn only_mihomo_lite_kegs_use_brew() {
        let path = Path::new("/opt/homebrew/Cellar/mihomo-lite/1.3.16_1/bin/vpn");
        assert_eq!(keg_prefix(path), Some(Path::new("/opt/homebrew")));
        for other in ["/Users/test/.local/bin/vpn", "/opt/homebrew/Cellar/other/1/bin/vpn",
                      "/tmp/mihomo-lite/1/bin/vpn", "/opt/homebrew/Cellar/mihomo-lite/1/bin/tool"] {
            assert_eq!(keg_prefix(Path::new(other)), None);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn brew_resolves_linked_client() {
        let work = PrivateDir::new(&env::temp_dir()).unwrap();
        let keg = work.0.join("Cellar/mihomo-lite/1.3.16/bin");
        fs::create_dir_all(&keg).unwrap();
        fs::write(keg.join("vpn"), b"").unwrap();
        let link = work.0.join("vpn");
        std::os::unix::fs::symlink(keg.join("vpn"), &link).unwrap();
        assert_eq!(brew_prefix(&link), Some(work.0.canonicalize().unwrap()));
    }

    #[test]
    fn private_files_and_cleanup() {
        let work = PrivateDir::new(&env::temp_dir()).unwrap();
        let path = work.0.join("config.yaml");
        assert_eq!(fs::metadata(&work.0).unwrap().permissions().mode() & 0o777, 0o700);
        for body in ["old", "new"] {
            write_utf8_file(&path, body).unwrap();
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(fs::read_to_string(&path).unwrap(), body);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        }
        drop(work);
        assert!(!path.exists());
    }
}
