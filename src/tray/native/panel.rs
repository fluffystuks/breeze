use super::{MenuId, UserEvent};
use std::cell::OnceCell;
use std::ffi::{c_char, CStr, CString};
use tao::event_loop::EventLoopProxy;
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};

thread_local! {
    static EVENTS: OnceCell<EventLoopProxy<UserEvent>> = const { OnceCell::new() };
}

extern "C" {
    fn ml_tweed(json: *const c_char, action: extern "C" fn(*const c_char));
    fn ml_close_tweed();
    fn ml_tweed_visible() -> bool;
    fn ml_refresh_tweed(json: *const c_char);
}

pub(super) fn close() {
    unsafe { ml_close_tweed() }
}

// AppKit invokes this synchronously on the main thread with an NSString's UTF8String.
extern "C" fn send(id: *const c_char) {
    let id = unsafe { CStr::from_ptr(id) }.to_string_lossy().into_owned();
    EVENTS.with(|events| {
        if let Some(proxy) = events.get() {
            let _ = proxy.send_event(UserEvent::MenuClicked(MenuId(id)));
        }
    });
}

pub(super) fn refresh_tweed() {
    if unsafe { ml_tweed_visible() } {
        if let Some(rows) = super::appearance::snapshot() {
            let json = CString::new(serde_json::to_vec(&rows).unwrap()).unwrap();
            unsafe { ml_refresh_tweed(json.as_ptr()) }
        }
    }
}

pub(super) fn install(proxy: EventLoopProxy<UserEvent>) {
    EVENTS.with(|events| {
        let _ = events.set(proxy);
    });
    TrayIconEvent::set_event_handler(Some(|event| {
        // tray-icon dispatches synchronously from the status item's mouseDown:.
        if let TrayIconEvent::Click {
            button,
            button_state: MouseButtonState::Down,
            ..
        } = event
        {
            crate::tray::events::refresh();
            if super::appearance::tweed()
                && matches!(button, MouseButton::Left | MouseButton::Right)
            {
                if let Some(rows) = super::appearance::snapshot() {
                    let json = CString::new(serde_json::to_vec(&rows).unwrap()).unwrap();
                    unsafe { ml_tweed(json.as_ptr(), send) }
                }
            }
        }
    }));
}
