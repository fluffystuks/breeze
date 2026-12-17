use super::{MenuId, TrayState, UserEvent};
use std::cell::{OnceCell, RefCell};
use std::ffi::{c_char, CStr, CString};
use std::sync::{Arc, Weak};
use tao::event_loop::EventLoopProxy;
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};

thread_local! {
    static LATEST: RefCell<Weak<TrayState>> = const { RefCell::new(Weak::new()) };
    static EVENTS: OnceCell<EventLoopProxy<UserEvent>> = const { OnceCell::new() };
}

extern "C" {
    fn ml_update(json: *const c_char, action: extern "C" fn(*const c_char));
    fn ml_toggle();
    fn ml_tweed(json: *const c_char, action: extern "C" fn(*const c_char));
    fn ml_close_tweed();
    fn ml_shown() -> bool;
    fn ml_settings(menu: *mut std::ffi::c_void);
}

pub(super) fn set_settings(settings: Option<&tray_icon::menu::Submenu>) {
    use tray_icon::menu::ContextMenu;
    if !super::appearance::tweed() {
        unsafe { ml_close_tweed() };
    }
    // AppKit retains the menu. The tray owns its items until the next rebuild.
    if settings.is_none() {
        LATEST.with(|latest| latest.replace(Weak::new()));
    }
    unsafe { ml_settings(settings.map_or(std::ptr::null_mut(), |menu| menu.ns_menu())) };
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
            if super::appearance::tweed() {
                if matches!(button, MouseButton::Left | MouseButton::Right) {
                    if let Some(rows) = super::appearance::snapshot() {
                        let json = CString::new(serde_json::to_vec(&rows).unwrap()).unwrap();
                        unsafe { ml_tweed(json.as_ptr(), send) }
                    }
                }
                return;
            }
            if button != MouseButton::Left {
                return;
            }
            if !unsafe { ml_shown() } {
                let Some(state) = LATEST.with(|latest| latest.borrow().upgrade()) else {
                    return;
                };
                render(&state);
            }
            unsafe { ml_toggle() };
        }
    }));
}

pub(super) fn update(st: &Arc<TrayState>) {
    LATEST.with(|latest| latest.replace(Arc::downgrade(st)));
    if unsafe { ml_shown() } {
        render(st);
    }
}

fn render(st: &TrayState) {
    let ready = st.running && st.api_ok && st.process_error.is_none();
    let status = match () {
        _ if st.process_error.is_some() => "Статус неизвестен",
        _ if !st.running => "VPN выключен",
        _ if !st.api_ok => "API недоступен",
        _ if st.tun_enabled == Some(false) => "TUN выключен",
        _ if st.mode == "direct" => "На паузе",
        _ => "Подключен",
    };
    let data = serde_json::json!({
        "status": status, "running": st.running, "ready": ready,
        "error": st.process_error.as_ref().or(st.core_error.as_ref()),
        "power": st.process_error.is_none(), "mode": st.mode,
        "server": st.server, "current": st.current, "delay": st.delays.get(&st.server),
        "nodes": st.nodes, "select": ready && !st.group.is_empty() && !st.nodes.is_empty(),
        "active": ready && st.mode != "direct" && st.tun_enabled != Some(false)
    });
    // JSON escapes embedded NULs. AppKit copies the data before returning.
    let json = CString::new(data.to_string()).unwrap();
    unsafe { ml_update(json.as_ptr(), send) };
}
