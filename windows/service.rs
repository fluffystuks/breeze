// Demand-start SCM host. The registered command fixes the profile root and
// executable directory. StartService may only select one of the two cores.
use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicPtr, Ordering};

type Handle = *mut c_void;
const NAME: &[u8] = b"mihomo-lite\0";
static STOP: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

#[repr(C)]
struct Entry {
    name: *const u8,
    main: Option<unsafe extern "system" fn(u32, *const *const u8)>,
}
#[repr(C)]
struct Status {
    kind: u32,
    state: u32,
    accepted: u32,
    error: u32,
    detail: u32,
    checkpoint: u32,
    hint: u32,
}

#[link(name = "advapi32")]
extern "system" {
    fn StartServiceCtrlDispatcherA(table: *const Entry) -> i32;
    fn RegisterServiceCtrlHandlerA(name: *const u8, handler: extern "system" fn(u32)) -> Handle;
    fn SetServiceStatus(handle: Handle, status: *const Status) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn CreateEventW(attr: Handle, manual: i32, initial: i32, name: *const u16) -> Handle;
    fn SetEvent(event: Handle) -> i32;
    fn WaitForMultipleObjects(count: u32, handles: *const Handle, all: i32, ms: u32) -> u32;
}

extern "system" fn control(code: u32) {
    if matches!(code, 1 | 5) {
        // The event lives until this single-service process exits.
        unsafe {
            SetEvent(STOP.load(Ordering::Acquire));
        }
    }
}

fn report(handle: Handle, state: u32, error: u32) -> bool {
    let pending = matches!(state, 2 | 3);
    let status = Status {
        kind: 0x10,
        state,
        accepted: if state == 4 { 1 | 4 } else { 0 },
        error,
        detail: 0,
        checkpoint: u32::from(pending),
        hint: if pending { 35000 } else { 0 },
    };
    unsafe { SetServiceStatus(handle, &status) != 0 }
}

unsafe extern "system" fn service_main(count: u32, args: *const *const u8) {
    let event = CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null());
    STOP.store(event, Ordering::Release);
    let handle = RegisterServiceCtrlHandlerA(NAME.as_ptr(), control);
    if handle.is_null() {
        return;
    }
    report(handle, 2, 0);
    // SCM supplies the service name at argv[0].
    let core = if count == 2 && !args.is_null() && !(*args.add(1)).is_null() {
        std::ffi::CStr::from_ptr((*args.add(1)).cast()).to_bytes()
    } else {
        &[]
    };
    let result = if event.is_null() {
        Err(8)
    } else {
        supervise(handle, event, core)
    };
    report(handle, 1, result.err().unwrap_or(0));
}

fn supervise(handle: Handle, event: Handle, core: &[u8]) -> Result<(), u32> {
    let mut home = PathBuf::from(std::env::args_os().nth(2).ok_or(87u32)?);
    let exe = std::env::current_exe().map_err(|_| 2u32)?;
    let dir = exe.parent().ok_or(3u32)?;
    let binary = match core {
        b"mihomo" => "mihomo.exe",
        b"meowz" => {
            home.push("meowz");
            "meowz.exe"
        }
        _ => return Err(87),
    };
    if !home.is_absolute() || !home.join("config.yaml").is_file() {
        return Err(2);
    }
    // Private console for graceful Ctrl+C. Session 0 has no interactive desktop.
    unsafe {
        if super::AllocConsole() == 0 || super::SetConsoleCtrlHandler(0, 0) == 0 {
            return Err(6);
        }
    }
    let mut child = Command::new(dir.join(binary))
        .current_dir(dir)
        .env("GOGC", "50")
        .env("GOMEMLIMIT", "64MiB")
        .arg("-d")
        .arg(&home)
        .arg("-f")
        .arg(home.join("config.yaml"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.raw_os_error().unwrap_or(1) as u32)?;
    let handles = [event, child.as_raw_handle()];
    let wait = |ms| unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, ms) };
    let stopped = report(handle, 4, 0) && wait(u32::MAX) == 0;
    report(handle, 3, 0);
    if child.try_wait().ok().flatten().is_none() {
        unsafe {
            // Install the ignore flag only after spawning the child.
            if super::SetConsoleCtrlHandler(0, 1) != 0 && super::GenerateConsoleCtrlEvent(0, 0) != 0
            {
                WaitForMultipleObjects(1, handles[1..].as_ptr(), 0, 30000);
            }
        }
        let _ = child.kill();
    }
    child.wait().map_err(|_| 1u32)?;
    if stopped {
        Ok(())
    } else {
        Err(1067)
    }
}

pub fn dispatch() -> bool {
    let table = [
        Entry {
            name: NAME.as_ptr(),
            main: Some(service_main),
        },
        Entry {
            name: std::ptr::null(),
            main: None,
        },
    ];
    unsafe { StartServiceCtrlDispatcherA(table.as_ptr()) != 0 }
}
