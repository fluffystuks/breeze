use super::{menu, MenuId, Paths, TrayState, UserEvent};
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use tao::event_loop::EventLoopProxy;
use tray_icon::menu::{MenuItemKind, Submenu};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconEvent};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemServices::{SS_CENTER, SS_ENDELLIPSIS},
    },
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::*,
    },
};

const WIDTH: i32 = 360;
const HEIGHT: i32 = 356;
const BACK: usize = 1;
const SETTINGS: usize = 2;
const SERVERS: usize = 3;
const FIRST_ACTION: usize = 10;

enum Click {
    Back,
    Settings,
    Action(String),
}

struct Controls {
    proxy: EventLoopProxy<UserEvent>,
    actions: Vec<String>,
    nodes: Vec<String>,
}

thread_local! {
    static CONTROLS: RefCell<Option<Controls>> = const { RefCell::new(None) };
}

pub(super) struct Panel {
    hwnd: HWND,
    font: HFONT,
    title_font: HFONT,
    children: Vec<HWND>,
    settings: bool,
    state: Option<TrayState>,
    toggle_failed: bool,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16()
        .map(|unit| if unit == 0 { 0xfffd } else { unit })
        .chain([0])
        .collect()
}

// COLORREF stores the red channel in the least significant byte.
const BACKGROUND: u32 = 0x00241812;

unsafe fn draw_button(item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    let mut rect = item.rcItem;
    let pressed = item.itemState & ODS_SELECTED != 0;
    let disabled = item.itemState & ODS_DISABLED != 0;
    let mut text = vec![0u16; GetWindowTextLengthW(item.hwndItem) as usize + 1];
    let length = GetWindowTextW(item.hwndItem, text.as_mut_ptr(), text.len() as i32);
    let power = text.starts_with(&[0x23fb]);
    SetDCBrushColor(dc, BACKGROUND);
    let brush = GetStockObject(DC_BRUSH);
    FillRect(dc, &rect, brush as HBRUSH);
    let old_brush = SelectObject(dc, brush);
    let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
    let background = match (disabled, pressed, power) {
        (true, _, _) => 0x00312a23,
        (_, true, _) => 0x00634b36,
        (_, _, true) => 0x00bce254,
        _ => 0x00412f25,
    };
    SetDCBrushColor(dc, background);
    RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, 14, 14);
    SelectObject(dc, old_pen);
    SelectObject(dc, old_brush);
    let font = SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HFONT;
    let old_font = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(
        dc,
        if disabled {
            0x00918a80
        } else if power {
            0x00342010
        } else {
            0x00faece4
        },
    );
    let flags = DT_CENTER | DT_WORDBREAK | DT_NOPREFIX;
    let mut text_bounds = rect;
    DrawTextW(
        dc,
        text.as_mut_ptr(),
        length,
        &mut text_bounds,
        flags | DT_CALCRECT,
    );
    rect.top += (rect.bottom - rect.top - (text_bounds.bottom - text_bounds.top)) / 2;
    DrawTextW(dc, text.as_mut_ptr(), length, &mut rect, flags);
    SelectObject(dc, old_font);
    if item.itemState & ODS_FOCUS != 0 {
        let mut focus = item.rcItem;
        InflateRect(&mut focus, -3, -3);
        DrawFocusRect(dc, &focus);
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match message {
        WM_ACTIVATE if wp & 0xffff == WA_INACTIVE as usize => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_CLOSE => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_ERASEBKGND | WM_CTLCOLORSTATIC => {
            let dc = wp as HDC;
            SetDCBrushColor(dc, BACKGROUND);
            let brush = GetStockObject(DC_BRUSH) as HBRUSH;
            if message == WM_ERASEBKGND {
                let mut area = std::mem::zeroed();
                GetClientRect(hwnd, &mut area);
                FillRect(dc, &area, brush);
                return 1;
            }
            SetTextColor(dc, 0x00f6ede6);
            SetBkMode(dc, TRANSPARENT as i32);
            brush as LRESULT
        }
        WM_DRAWITEM => {
            draw_button(&*(lp as *const DRAWITEMSTRUCT));
            1
        }
        WM_COMMAND => {
            let id = wp & 0xffff;
            let notification = wp >> 16;
            let event = CONTROLS.with(|slot| {
                let mut slot = slot.borrow_mut();
                let controls = slot.as_mut()?;
                let click = match id {
                    BACK if notification == 0 => Click::Back,
                    SETTINGS if notification == 0 => Click::Settings,
                    SERVERS if notification == CBN_SELENDOK as usize => {
                        let index = SendMessageW(lp as HWND, CB_GETCURSEL, 0, 0);
                        Click::Action(format!("node:{}", controls.nodes.get(index as usize)?))
                    }
                    FIRST_ACTION.. if notification == 0 => {
                        Click::Action(controls.actions.get(id - FIRST_ACTION)?.clone())
                    }
                    _ => return None,
                };
                match click {
                    Click::Back | Click::Settings => Some((
                        controls.proxy.clone(),
                        UserEvent::PanelNavigate(matches!(click, Click::Settings)),
                        false,
                    )),
                    Click::Action(id) => {
                        let close = id != "toggle_autocheck";
                        Some((
                            controls.proxy.clone(),
                            UserEvent::MenuClicked(MenuId(id)),
                            close,
                        ))
                    }
                }
            });
            if let Some((proxy, event, close)) = event {
                if close {
                    ShowWindow(hwnd, SW_HIDE);
                }
                let _ = proxy.send_event(event);
            }
            0
        }
        _ => DefWindowProcW(hwnd, message, wp, lp),
    }
}

impl Panel {
    pub(super) fn listen(proxy: EventLoopProxy<UserEvent>) {
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                position,
                rect,
                ..
            } = event
            {
                if super::appearance::tweed() {
                    if button != MouseButton::Middle {
                        let _ = proxy.send_event(UserEvent::TweedClick(
                            rect,
                            position.x as i32,
                            position.y as i32,
                        ));
                    }
                    return;
                }
                if button != MouseButton::Left || CONTROLS.with(|slot| slot.borrow().is_none()) {
                    return;
                }
                let _ =
                    proxy.send_event(UserEvent::PanelClick(position.x as i32, position.y as i32));
            }
        }));
    }

    pub(super) fn install(tray: &TrayIcon, proxy: EventLoopProxy<UserEvent>) -> Option<Self> {
        let hwnd = unsafe {
            let class = wide("MihomoLiteTrayPanel");
            let instance = GetModuleHandleW(null());
            let mut definition: WNDCLASSW = std::mem::zeroed();
            definition.lpfnWndProc = Some(window_proc);
            definition.hInstance = instance;
            definition.lpszClassName = class.as_ptr();
            definition.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            definition.hbrBackground = GetStockObject(DKGRAY_BRUSH) as HBRUSH;
            if RegisterClassW(&definition) == 0 {
                return None;
            }
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.as_ptr(),
                wide("mihomo-lite").as_ptr(),
                WS_POPUP | WS_BORDER | WS_CLIPCHILDREN,
                0,
                0,
                WIDTH,
                HEIGHT,
                null_mut(),
                null_mut(),
                instance,
                null(),
            )
        };
        if hwnd.is_null() {
            return None;
        }
        CONTROLS.with(|slot| {
            *slot.borrow_mut() = Some(Controls {
                proxy: proxy.clone(),
                actions: Vec::new(),
                nodes: Vec::new(),
            });
        });
        tray.set_show_menu_on_left_click(false);
        Some(Self {
            hwnd,
            font: null_mut(),
            title_font: null_mut(),
            children: Vec::new(),
            settings: false,
            state: None,
            toggle_failed: false,
        })
    }

    fn scale(&self, value: i32) -> i32 {
        value * unsafe { GetDpiForWindow(self.hwnd) }.max(96) as i32 / 96
    }

    pub(super) fn toggle(&mut self, x: i32, y: i32, paths: &Paths, state: &TrayState) {
        unsafe {
            if IsWindowVisible(self.hwnd) != 0 {
                ShowWindow(self.hwnd, SW_HIDE);
                return;
            }
            let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return;
            }
            let area = info.rcWork;
            SetWindowPos(
                self.hwnd,
                null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let width = self.scale(WIDTH);
            let height = self.scale(HEIGHT);
            let left = (x - width / 2).clamp(area.left, (area.right - width).max(area.left));
            let top = if y < area.top {
                area.top
            } else {
                (y - height - 8).clamp(area.top, (area.bottom - height).max(area.top))
            };
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                left,
                top,
                width,
                height,
                SWP_NOACTIVATE,
            );
            self.settings = false;
            self.toggle_failed = false;
            self.render(paths, state);
            ShowWindow(self.hwnd, SW_SHOW);
            SetForegroundWindow(self.hwnd);
        }
    }

    pub(super) fn navigate(&mut self, settings: bool, paths: &Paths, state: &TrayState) {
        self.settings = settings;
        self.render(paths, state);
    }

    pub(super) fn refresh(&mut self, paths: &Paths, state: &TrayState, failed: bool) {
        if unsafe { IsWindowVisible(self.hwnd) } != 0
            && (self.state.as_ref() != Some(state) || self.settings || self.toggle_failed != failed)
        {
            self.toggle_failed = failed;
            self.render(paths, state);
        }
    }

    fn control(
        &mut self,
        class: &str,
        text: &str,
        id: usize,
        style: u32,
        rect: [i32; 4],
        enabled: bool,
    ) -> HWND {
        let [x, y, width, height] = rect.map(|value| self.scale(value));
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(text).as_ptr(),
                WS_VISIBLE | WS_CHILD | style | if enabled { 0 } else { WS_DISABLED },
                x,
                y,
                width,
                height,
                self.hwnd,
                id as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            SendMessageW(hwnd, WM_SETFONT, self.font as WPARAM, 1);
            self.children.push(hwnd);
            hwnd
        }
    }

    fn label(&mut self, text: &str, y: i32, large: bool) {
        let hwnd = self.control(
            "STATIC",
            text,
            0,
            SS_CENTER as u32 | SS_ENDELLIPSIS,
            [12, y, 332, 29],
            true,
        );
        if large {
            unsafe {
                SendMessageW(hwnd, WM_SETFONT, self.title_font as WPARAM, 1);
            }
        }
    }

    fn button(&mut self, title: &str, action: &str, rect: [i32; 4], enabled: bool) {
        let id = CONTROLS.with(|slot| {
            let mut slot = slot.borrow_mut();
            let controls = slot.as_mut().unwrap();
            let id = FIRST_ACTION + controls.actions.len();
            controls.actions.push(action.to_owned());
            id
        });
        self.control(
            "BUTTON",
            title,
            id,
            WS_TABSTOP | BS_OWNERDRAW as u32,
            rect,
            enabled,
        );
    }

    fn settings_rows(&mut self, menu: &Submenu, y: &mut i32) {
        for item in menu.items() {
            match item {
                MenuItemKind::Submenu(submenu) => {
                    self.label(&submenu.text(), *y, false);
                    *y += 23;
                    self.settings_rows(&submenu, y);
                }
                MenuItemKind::MenuItem(item) => {
                    if item.is_enabled() {
                        self.button(&item.text(), &item.id().0, [16, *y, 324, 32], true);
                    } else {
                        self.label(&item.text(), *y, false);
                    }
                    *y += 37;
                }
                MenuItemKind::Check(item) => {
                    let prefix = match (item.id().0.starts_with("core:"), item.is_checked()) {
                        (true, true) => "●  ",
                        (true, false) => "○  ",
                        (false, true) => "☑  ",
                        (false, false) => "☐  ",
                    };
                    self.button(
                        &format!("{prefix}{}", item.text()),
                        &item.id().0,
                        [16, *y, 324, 32],
                        item.is_enabled(),
                    );
                    *y += 37;
                }
                _ => {}
            }
        }
    }

    fn clear(&mut self) {
        unsafe {
            for child in self.children.drain(..) {
                DestroyWindow(child);
            }
            DeleteObject(self.font);
            DeleteObject(self.title_font);
        }
    }

    fn render(&mut self, paths: &Paths, state: &TrayState) {
        self.clear();
        let font = |height, weight| unsafe {
            CreateFontW(
                -self.scale(height),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                wide("Segoe UI").as_ptr(),
            )
        };
        let normal = font(14, FW_MEDIUM as i32);
        self.title_font = font(21, FW_SEMIBOLD as i32);
        self.font = normal;
        self.state = Some(state.clone());
        CONTROLS.with(|slot| {
            let mut slot = slot.borrow_mut();
            let controls = slot.as_mut().unwrap();
            controls.actions.clear();
            controls.nodes = state.nodes.clone();
        });
        if self.settings {
            self.control(
                "STATIC",
                "Настройки",
                0,
                SS_CENTER as u32,
                [88, 18, 107, 24],
                true,
            );
            self.control(
                "BUTTON",
                "‹ Назад",
                BACK,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                [14, 12, 72, 30],
                true,
            );
            self.button("Tweed", "appearance:tweed", [198, 12, 74, 30], true);
            self.button("Lite", "tray:lite", [276, 12, 64, 30], true);
            let settings = menu::build_settings(paths, state, self.toggle_failed, true);
            self.settings_rows(&settings, &mut 54);
            return;
        }

        let ready = state.running && state.api_ok && state.process_error.is_none();
        let selectable = ready && !state.group.is_empty() && !state.nodes.is_empty();
        self.label("mihomo-lite", 16, false);
        self.button(
            if state.running {
                "⏻\nОтключить VPN"
            } else {
                "⏻\nПодключиться"
            },
            if state.running { "vpn_off" } else { "vpn_on" },
            [92, 48, 172, 65],
            state.process_error.is_none(),
        );
        let status = if state.process_error.is_some() {
            "Статус неизвестен"
        } else if ready && state.tun_enabled != Some(false) && state.mode != "direct" {
            "Подключен"
        } else if ready && state.mode == "direct" && state.tun_enabled != Some(false) {
            "На паузе"
        } else if ready && state.tun_enabled == Some(false) {
            "TUN выключен"
        } else if state.running {
            "API недоступен"
        } else {
            "VPN выключен"
        };
        self.label(status, 124, true);
        let detail = state
            .process_error
            .as_ref()
            .or(state.core_error.as_ref())
            .cloned()
            .unwrap_or_else(|| match state.delays.get(&state.server) {
                Some(delay) if *delay > 0 => format!("{} · {delay} мс", state.server),
                _ => state.server.clone(),
            });
        self.label(&detail, 157, false);

        let combo = self.control(
            "COMBOBOX",
            "",
            SERVERS,
            WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
            [16, 192, 324, 160],
            selectable,
        );
        unsafe {
            for node in &state.nodes {
                SendMessageW(combo, CB_ADDSTRING, 0, wide(node).as_ptr() as LPARAM);
            }
            if let Some(index) = state.nodes.iter().position(|node| *node == state.current) {
                SendMessageW(combo, CB_SETCURSEL, index, 0);
            }
        }
        for (index, (id, label)) in [
            ("rule", "По правилам"),
            ("global", "Всё через VPN"),
            ("direct", "Напрямую"),
        ]
        .into_iter()
        .enumerate()
        {
            let title = if state.mode == id {
                format!("✓ {label}")
            } else {
                label.to_owned()
            };
            self.button(
                &title,
                &format!("mode:{id}"),
                [[16, 124, 246][index], 233, [104, 118, 94][index], 35],
                ready,
            );
        }
        self.control(
            "BUTTON",
            "Настройки",
            SETTINGS,
            WS_TABSTOP | BS_OWNERDRAW as u32,
            [16, 287, 155, 44],
            true,
        );
        self.button("Маршрутизация", "ui", [185, 287, 155, 44], ready);
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.clear();
        unsafe {
            DestroyWindow(self.hwnd);
            UnregisterClassW(
                wide("MihomoLiteTrayPanel").as_ptr(),
                GetModuleHandleW(null()),
            );
        }
        CONTROLS.with(|slot| {
            slot.borrow_mut().take();
        });
    }
}
