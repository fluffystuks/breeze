use super::{MenuId, TrayState, UserEvent};
use std::cell::OnceCell;
use std::ffi::{c_char, CStr, CString};
use tao::event_loop::EventLoopProxy;
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};

thread_local! {
    static EVENTS: OnceCell<EventLoopProxy<UserEvent>> = const { OnceCell::new() };
}

extern "C" {
    fn ml_update(json: *const c_char, action: extern "C" fn(*const c_char));
    fn ml_toggle();
    fn ml_settings(menu: *mut std::ffi::c_void);
}

pub(super) fn set_settings(settings: &tray_icon::menu::Submenu) {
    use tray_icon::menu::ContextMenu;
    // AppKit retains the menu. The tray owns its items until the next rebuild.
    unsafe { ml_settings(settings.ns_menu()) };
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

pub(super) fn install(proxy: EventLoopProxy<UserEvent>, state: &TrayState) {
    EVENTS.with(|events| {
        let _ = events.set(proxy);
    });
    update(state);
    TrayIconEvent::set_event_handler(Some(|event| {
        // tray-icon dispatches synchronously from the status item's mouseDown:.
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Down,
            ..
        } = event
        {
            unsafe { ml_toggle() };
        }
    }));
}

pub(super) fn update(st: &TrayState) {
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
        "server": st.server, "current": st.current, "delays": st.delays,
        "nodes": st.nodes, "select": ready && !st.group.is_empty() && !st.nodes.is_empty(),
        "active": ready && st.mode != "direct" && st.tun_enabled != Some(false)
    });
    // JSON escapes embedded NULs. AppKit copies the data before returning.
    let json = CString::new(data.to_string()).unwrap();
    unsafe { ml_update(json.as_ptr(), send) };
}
