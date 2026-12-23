use super::{Core, Result};

fn record(found: &mut Option<Core>, image: &[u16]) -> Result<()> {
    let len = image.iter().position(|&c| c == 0).unwrap_or(image.len());
    let name = &image[..len];
    let matches = |exe: &[u8]| {
        name.len() == exe.len()
            && name
                .iter()
                .zip(exe)
                .all(|(&c, b)| c <= 127 && (c as u8).eq_ignore_ascii_case(b))
    };
    let core = if matches(b"mihomo.exe") {
        Core::Mihomo
    } else if matches(b"meowz.exe") {
        Core::MeowZ
    } else {
        return Ok(());
    };
    if found.is_some() {
        return Err("Обнаружены несколько процессов ядер Windows".into());
    }
    *found = Some(core);
    Ok(())
}

#[cfg(windows)]
pub(super) fn running() -> Result<Option<Core>> {
    snapshot().map(|(core, _)| core)
}

#[cfg(windows)]
pub(super) fn snapshot() -> Result<(Option<Core>, u32)> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
    };

    let failed = |e| format!("Не удалось проверить процессы ядер Windows: {e}");
    // The snapshot owns one kernel handle. Keep it alive until enumeration ends.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(failed(std::io::Error::last_os_error()));
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut found = None;
    let mut pid = 0;
    let mut ok = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while ok != 0 {
        record(&mut found, &entry.szExeFile)?;
        if found.is_some() && pid == 0 {
            pid = entry.th32ProcessID;
        }
        ok = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
        return Err(failed(error));
    }
    Ok((found, pid))
}

#[test]
fn process_names_require_one_exact_image() {
    let mut found = None;
    let mut add = |name: &str| {
        record(&mut found, &name.encode_utf16().collect::<Vec<_>>())?;
        Ok::<_, String>(found)
    };
    assert_eq!(add("mihomo-lite.exe"), Ok(None));
    assert_eq!(add("meowz.exe.bak"), Ok(None));
    assert_eq!(add("MeOwZ.ExE\0old"), Ok(Some(Core::MeowZ)));
    assert!(add("meowz.exe").is_err());
    assert!(add("mihomo.exe").is_err());
}
