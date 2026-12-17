use tray_icon::Icon;

// Pilot Light D, in 24 x 24 logical coordinates.
fn sample(state: &str, x: f32, y: f32, ink: u8) -> Option<[u8; 3]> {
    let d = x * x + y * y;
    if d > 10.5 * 10.5 {
        return None;
    }
    if d >= 8.6 * 8.6 {
        return Some([ink; 3]);
    }
    Some(match state {
        "ON" if d <= 6.6 * 6.6 => [58, 235, 135],
        "WAIT" if x <= 0. && d <= 6.6 * 6.6 => [255, 187, 49],
        "ERR" if d <= 6.9 * 6.9 => [226, 35, 51],
        "OFF" if (5.1 * 5.1..=6.6 * 6.6).contains(&d) => [128, 142, 158],
        _ => [16, 24, 34],
    })
}

pub(super) fn pilot(state: &str) -> Icon {
    #[cfg(target_os = "macos")]
    let dark = unsafe {
        extern "C" {
            fn ml_tray_dark_appearance() -> bool;
        }
        ml_tray_dark_appearance()
    };
    #[cfg(windows)]
    let dark = !light(windows_sys::core::w!("SystemUsesLightTheme"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let dark = true;
    let ink = if dark { 245 } else { 24 };
    let size = if cfg!(target_os = "macos") { 36u32 } else { 32 };
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    let coord = |i: u32| (i as f32 + 0.5) * 24.0 / (size * 8) as f32 - 12.0;
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0u32; 3];
            let mut n = 0;
            for i in 0..64 {
                if let Some(rgb) = sample(state, coord(x * 8 + i % 8), coord(y * 8 + i / 8), ink) {
                    n += 1;
                    for k in 0..3 {
                        sum[k] += u32::from(rgb[k]);
                    }
                }
            }
            data.extend(sum.map(|v| ((v + n / 2) / n.max(1)) as u8));
            data.push(((255 * n + 32) / 64) as u8);
        }
    }
    Icon::from_rgba(data, size, size).unwrap()
}

#[cfg(windows)]
pub(super) fn light(key: *const u16) -> bool {
    use windows_sys::core::w;
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            root: isize,
            path: *const u16,
            key: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut u32,
            size: *mut u32,
        ) -> i32;
    }
    let mut value = 0;
    unsafe {
        RegGetValueW(
            -2147483647,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            key,
            16,
            std::ptr::null_mut(),
            &mut value,
            &mut 4,
        );
    }
    value != 0
}

#[test]
fn pilot_states() {
    for s in ["ON", "OFF", "WAIT", "ERR"] {
        assert_eq!(sample(s, 9., 0., 245), Some([245; 3]));
        assert_eq!(sample(s, 11., 0., 24), None);
    }
    let at = |s, x| sample(s, x, 0., 24).unwrap();
    assert_eq!(at("OFF", 0.), [16, 24, 34]);
    assert_eq!(at("OFF", 6.), [128, 142, 158]);
    assert_eq!(at("WAIT", -3.), [255, 187, 49]);
    assert_eq!(at("WAIT", 3.), at("OFF", 0.));
    assert_eq!(at("ERR", 0.), [226, 35, 51]);
    assert_eq!(at("ERR", 4.), at("ERR", 0.));
    assert_eq!(at("ON", 0.), [58, 235, 135]);
}

#[cfg(target_os = "macos")]
thread_local! {
    static THEME_EVENTS: std::cell::OnceCell<tao::event_loop::EventLoopProxy<super::UserEvent>> =
        const { std::cell::OnceCell::new() };
}

#[cfg(target_os = "macos")]
pub(super) fn watch_theme(
    tray: &tray_icon::TrayIcon,
    proxy: tao::event_loop::EventLoopProxy<super::UserEvent>,
) {
    extern "C" {
        fn ml_tray_watch_appearance(
            status_item: *const std::ffi::c_void,
            changed: extern "C" fn(),
        );
    }

    extern "C" fn changed() {
        THEME_EVENTS.with(|slot| {
            if let Some(proxy) = slot.get() {
                let _ = proxy.send_event(super::UserEvent::ThemeChanged);
            }
        });
    }

    if let Some(item) = tray.ns_status_item() {
        THEME_EVENTS.with(|slot| {
            let _ = slot.set(proxy);
        });
        unsafe { ml_tray_watch_appearance(std::ptr::from_ref(&*item).cast(), changed) };
    }
}

#[cfg(target_os = "macos")]
pub(super) fn stop_watching_theme() {
    extern "C" {
        fn ml_tray_stop_watching_appearance();
    }
    unsafe { ml_tray_stop_watching_appearance() };
}

// Register on the existing tray-icon HWND. No polling, extra window or worker.
#[cfg(windows)]
pub(super) fn watch_theme(proxy: tao::event_loop::EventLoopProxy<super::UserEvent>) {
    use windows_sys::Win32::{
        Foundation::*,
        System::Threading::GetCurrentThreadId,
        UI::{Shell::*, WindowsAndMessaging::*},
    };
    thread_local! {
        static EVENTS:std::cell::OnceCell<tao::event_loop::EventLoopProxy<super::UserEvent>>=const {std::cell::OnceCell::new()};
    }
    unsafe extern "system" fn changed(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        if matches!(msg, WM_SETTINGCHANGE | WM_THEMECHANGED) {
            EVENTS.with(|slot| {
                if let Some(proxy) = slot.get() {
                    let _ = proxy.send_event(super::UserEvent::ThemeChanged);
                }
            });
        }
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(changed), id);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
    unsafe extern "system" fn attach(hwnd: HWND, _: LPARAM) -> BOOL {
        let mut buf = [0; 64];
        let n = GetClassNameW(hwnd, buf.as_mut_ptr(), 64);
        if buf[..n as usize]
            .iter()
            .copied()
            .eq("tray_icon_app".encode_utf16())
        {
            SetWindowSubclass(hwnd, Some(changed), 1, 0);
            return 0;
        }
        1
    }
    EVENTS.with(|slot| {
        let _ = slot.set(proxy);
    });
    unsafe {
        EnumThreadWindows(GetCurrentThreadId(), Some(attach), 0);
    }
}
