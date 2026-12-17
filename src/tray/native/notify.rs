// Called on the action worker so the tray stays responsive.
#[cfg(target_os = "macos")]
pub(super) fn dialog(tweed: bool, critical: bool, message: &str) -> bool {
    extern "C" {
        fn ml_dialog(tweed: bool, critical: bool, message: *const std::ffi::c_char) -> bool;
    }
    let Ok(text) = std::ffi::CString::new(message) else {
        return false;
    };
    // SAFETY: the worker keeps text alive through the synchronous AppKit call.
    unsafe { ml_dialog(tweed, critical, text.as_ptr()) }
}

#[cfg(windows)]
pub(super) fn dialog(tweed: bool, critical: bool, message: &str) -> bool {
    use windows_sys::core::w;
    use windows_sys::Win32::UI::Controls::{
        TaskDialogIndirect, TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{IDCANCEL, IDYES};

    if tweed {
        if let Some(choice) = super::tweed_win::confirm(critical, message) {
            return choice;
        }
    }
    let text: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: IDYES,
            pszButtonText: if critical {
                w!("Повторить")
            } else {
                w!("Обновить")
            },
        },
        TASKDIALOG_BUTTON {
            nButtonID: IDCANCEL,
            pszButtonText: if critical {
                w!("Закрыть")
            } else {
                w!("Позже")
            },
        },
    ];
    // SAFETY: unused fields are nullable pointers, optional callbacks or integers.
    let mut config: TASKDIALOGCONFIG = unsafe { std::mem::zeroed() };
    config.cbSize = std::mem::size_of_val(&config) as u32;
    config.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION;
    config.pszWindowTitle = w!("mihomo-lite");
    config.pszMainInstruction = if critical {
        w!("Не удалось запустить mihomo")
    } else {
        w!("Доступна новая версия")
    };
    config.pszContent = text.as_ptr();
    config.cButtons = buttons.len() as u32;
    config.pButtons = buttons.as_ptr();
    config.nDefaultButton = IDCANCEL;
    let mut choice = IDCANCEL;
    // SAFETY: the button array and all UTF-16 strings outlive the modal call.
    let result = unsafe {
        TaskDialogIndirect(
            &config,
            &mut choice,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if result < 0 {
        eprintln!("Не удалось открыть диалог mihomo-lite");
        return false;
    }
    choice == IDYES
}

#[cfg(target_os = "linux")]
use std::process::Command;
#[cfg(target_os = "linux")]
pub(super) fn confirm_upgrade(message: &str) -> bool {
    let mut command = {
        let mut cmd = Command::new("zenity");
        cmd.args([
            "--question",
            "--no-markup",
            "--default-cancel",
            "--title=mihomo-lite",
            "--ok-label=Обновить",
            "--cancel-label=Позже",
            "--text",
            message,
        ]);
        cmd
    };
    match command.output() {
        Ok(out) if out.status.success() => true,
        Ok(out) if out.status.code() == Some(1) => false,
        _ => {
            show(message);
            false
        }
    }
}

#[cfg(target_os = "linux")]
pub(super) fn show(message: &str) {
    let mut cmd = Command::new("notify-send");
    cmd.args(["--app-name=mihomo-lite", "--", "mihomo-lite", message]);
    std::thread::spawn(move || {
        let _ = cmd.status();
    });
}
