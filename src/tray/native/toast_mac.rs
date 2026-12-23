use super::{input, Frame, Input, Toast};
use std::ffi::{c_char, CString};
extern "C" {
    fn ml_toast(
        title: *const c_char,
        detail: *const c_char,
        status: *const c_char,
        lamp: u32,
        ink: u32,
        opacity: f64,
        y: f64,
        tweed: bool,
        action: i32,
        event: extern "C" fn(i32),
    );
    fn ml_hide_toast();
    #[cfg(not(test))]
    fn ml_toast_motion_enabled() -> bool;
    fn ml_toast_frame(opacity: f64, y: f64, lamp: u32);
}
extern "C" fn callback(code: i32) {
    input(match code {
        1 => Input::Enter,
        2 => Input::Leave,
        3 => Input::Upgrade,
        4 => Input::Switch(crate::core::Core::Mihomo),
        5 => Input::Switch(crate::core::Core::MeowZ),
        _ => Input::Close,
    });
}
#[cfg(not(test))]
pub(super) fn motion_enabled() -> bool {
    unsafe { ml_toast_motion_enabled() }
}
pub(super) fn apply(frame: Frame) {
    unsafe { ml_toast_frame(frame.opacity, frame.y, frame.lamp) }
}
pub(super) fn show(t: &Toast, frame: Frame) {
    let (_, ink) = t.colors();
    let strings = [t.title, &t.detail, t.status].map(|s| CString::new(s).unwrap_or_default());
    // AppKit copies all three strings synchronously on the main thread.
    unsafe {
        ml_toast(
            strings[0].as_ptr(),
            strings[1].as_ptr(),
            strings[2].as_ptr(),
            frame.lamp,
            ink,
            frame.opacity,
            frame.y,
            super::super::appearance::tweed(),
            match &t.action {
                Some(super::Action::Upgrade) => 3,
                Some(super::Action::Switch(request)) => match request.target {
                    crate::core::Core::Mihomo => 4,
                    crate::core::Core::MeowZ => 5,
                },
                None => 0,
            },
            callback,
        )
    }
}
pub(super) fn hide() {
    unsafe { ml_hide_toast() }
}
