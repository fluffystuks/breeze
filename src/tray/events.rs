// Notifications only invalidate cached data. Always read authoritative state in poll().
use crate::paths::Paths;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{mpsc::SyncSender, OnceLock};

static SENDER: OnceLock<SyncSender<()>> = OnceLock::new();

pub(super) extern "C" fn refresh() {
    if let Some(tx) = SENDER.get() {
        let _ = tx.try_send(());
    }
}

fn channel_name(paths: &Paths) -> String {
    let mut hash = DefaultHasher::new();
    paths.cfg_dir.hash(&mut hash);
    format!("org.mihomo-lite.refresh.{:016x}", hash.finish())
}

pub(super) fn signal(paths: &Paths) {
    platform::signal(&channel_name(paths));
}

fn relevant(event: &notify::Event) -> bool {
    event.need_rescan()
        || event.paths.iter().any(|path| {
            matches!(
                path.file_name().and_then(|n| n.to_str()),
                Some(
                    "config.yaml"
                        | "sub.txt"
                        | "managed-core.txt"
                        | "core.txt"
                        | "api.secret"
                        | "subscriptions.json"
                        | "subscription.url"
                        | "custom-rules.txt"
                        | "preset.txt"
                        | "mode.txt"
                        | "appearance.txt"
                        | "autoupdate.hours"
                        | "update-check.off"
                        | "client-update.state"
                        | "favorites.json"
                )
            )
        })
}

pub(super) fn install(paths: &Paths, tx: SyncSender<()>) -> Option<notify::RecommendedWatcher> {
    let _ = SENDER.set(tx);
    platform::install(&channel_name(paths));
    watch_files(paths, || refresh())
}

fn watch_files(
    paths: &Paths,
    changed: impl Fn() + Send + 'static,
) -> Option<notify::RecommendedWatcher> {
    use notify::{RecursiveMode, Watcher};
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.as_ref().map_or(true, relevant) {
            changed();
        }
    })
    .ok()?;
    watcher
        .watch(&paths.cfg_dir, RecursiveMode::NonRecursive)
        .ok()?;
    Some(watcher)
}

#[cfg(target_os = "macos")]
#[test]
fn config_replacement_wakes_listener() {
    let dir = crate::paths::PrivateDir::new(&std::env::temp_dir()).unwrap();
    let paths = Paths {
        cfg_dir: dir.0.clone(),
        mihomo_bin: dir.0.join("mihomo"),
    };
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let _watcher = watch_files(&paths, move || {
        let _ = tx.try_send(());
    })
    .unwrap();
    let tmp = dir.0.join("temp");
    std::fs::write(&tmp, "mode: rule").unwrap();
    std::fs::rename(tmp, paths.config_yaml()).unwrap();
    rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
}

#[test]
fn ignore_runtime_noise() {
    for (name, expected) in [
        ("tray-startup.log", false),
        ("cache.db", false),
        ("config.yaml", true),
        ("subscriptions.json", true),
        ("mode.txt", true),
    ] {
        let event = notify::Event::default().add_path(name.into());
        assert_eq!(relevant(&event), expected);
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::{c_char, CString};
    extern "C" {
        fn ml_watch_cli(name: *const c_char, callback: extern "C" fn());
        fn ml_watch_desktop(callback: extern "C" fn());
        fn notify_post(name: *const c_char) -> u32;
    }

    pub(super) fn signal(name: &str) {
        let name = CString::new(name).unwrap();
        unsafe {
            notify_post(name.as_ptr());
        }
    }

    pub(super) fn install(name: &str) {
        let name = CString::new(name).unwrap();
        unsafe {
            ml_watch_cli(name.as_ptr(), super::refresh);
            ml_watch_desktop(super::refresh);
        }
    }

    #[test]
    fn cli_notification_wakes_listener() {
        let name = CString::new(format!("org.mihomo-lite.test.{}", std::process::id())).unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        super::SENDER.set(tx).unwrap();
        unsafe {
            ml_watch_cli(name.as_ptr(), super::refresh);
        }
        signal(name.to_str().unwrap());
        rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
    }

    #[test]
    fn observes_child_exit() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("0.15")
            .spawn()
            .unwrap();
        let observed = wait_for_exit(child.id());
        child.wait().unwrap();
        assert!(observed);
    }

    pub(crate) fn wait_for_exit(pid: u32) -> bool {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        unsafe {
            let fd = libc::kqueue();
            if fd < 0 {
                return false;
            }
            let queue = OwnedFd::from_raw_fd(fd);
            let change = libc::kevent {
                ident: pid as _,
                filter: libc::EVFILT_PROC,
                flags: libc::EV_ADD | libc::EV_ONESHOT,
                fflags: libc::NOTE_EXIT,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            let mut event = std::mem::zeroed();
            if libc::kevent(
                queue.as_raw_fd(),
                &change,
                1,
                &mut event,
                1,
                std::ptr::null(),
            ) < 0
            {
                return std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
            }
            event.flags & libc::EV_ERROR == 0 || event.data == libc::ESRCH as isize
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, WAIT_OBJECT_0},
        System::{Power::*, Threading::*},
        UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC},
    };

    pub(super) fn signal(name: &str) {
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        unsafe {
            let event = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
            if !event.is_null() {
                SetEvent(event);
                CloseHandle(event);
            }
        }
    }

    unsafe extern "system" fn power(_: *const c_void, kind: u32, _: *const c_void) -> u32 {
        if kind == PBT_APMRESUMEAUTOMATIC {
            super::refresh();
        }
        0
    }

    pub(super) fn install(name: &str) {
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        // One subscription for the lifetime of the tray process.
        unsafe {
            let mut params = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
                Callback: Some(power),
                Context: null_mut(),
            };
            let mut handle = null_mut();
            PowerRegisterSuspendResumeNotification(
                DEVICE_NOTIFY_CALLBACK,
                (&mut params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(),
                &mut handle,
            );
        }
        let _ = std::thread::Builder::new().spawn(move || unsafe {
            let event = CreateEventW(null(), 0, 0, name.as_ptr());
            if !event.is_null() {
                // Only wait on our own auto-reset event, never an existing manual-reset object.
                if GetLastError() != ERROR_ALREADY_EXISTS {
                    while WaitForSingleObject(event, INFINITE) == WAIT_OBJECT_0 {
                        super::refresh();
                    }
                }
                CloseHandle(event);
            }
        });
    }

    pub(crate) fn wait_for_exit(pid: u32) -> bool {
        unsafe {
            let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if process.is_null() {
                return false;
            }
            let exited = WaitForSingleObject(process, INFINITE) == WAIT_OBJECT_0;
            CloseHandle(process);
            exited
        }
    }
}

// One blocking wait per observed core, without polling or opening the process for writing.
pub(super) fn watch_exit(pid: u32) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static WATCHING: AtomicU32 = AtomicU32::new(0);
    if pid == 0 || WATCHING.swap(pid, Ordering::Relaxed) == pid {
        return;
    }
    let _ = std::thread::Builder::new().spawn(move || {
        if platform::wait_for_exit(pid)
            && WATCHING
                .compare_exchange(pid, 0, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            refresh();
        }
    });
}
