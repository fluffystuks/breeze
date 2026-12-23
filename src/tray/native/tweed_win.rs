// A transient owned popup per level. Windows keeps the accessible strings and
// scroll position in a LISTBOX. All callbacks execute on the tray thread.
use super::{appearance::Row, toast, MenuId, UserEvent};
use std::{
    cell::Cell,
    mem::zeroed,
    ptr::{null, null_mut},
    rc::Rc,
};
use tao::event_loop::EventLoopProxy;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, WM_MOUSELEAVE},
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT},
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};

// Shared by the menu and toast. Resolve the optional local font once, on demand.
pub(super) fn text_family() -> *const u16 {
    static AVENIR: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    unsafe extern "system" fn found(
        _: *const LOGFONTW,
        _: *const TEXTMETRICW,
        _: u32,
        data: LPARAM,
    ) -> i32 {
        *(data as *mut bool) = true;
        0
    }
    let available = AVENIR.get_or_init(|| unsafe {
        let dc = GetDC(null_mut());
        if dc.is_null() {
            return false;
        }
        let mut present = false;
        // EnumFontFamiliesW calls the callback synchronously.
        EnumFontFamiliesW(
            dc,
            w!("Avenir Next"),
            Some(found),
            (&mut present as *mut bool) as LPARAM,
        );
        ReleaseDC(null_mut(), dc);
        present
    });
    if *available {
        w!("Avenir Next")
    } else {
        w!("Segoe UI")
    }
}

thread_local! {
    static ANCHOR:Cell<Option<RECT>>=const {Cell::new(None)};
    static DISMISSED:Cell<Option<std::time::Instant>>=const {Cell::new(None)};
    static ROOT:Cell<HWND>=const {Cell::new(null_mut())};
    static PREVIOUS:Cell<HWND>=const {Cell::new(null_mut())};
}
struct Popup {
    hwnd: HWND,
    list: HWND,
    parent: HWND,
    child: Cell<HWND>,
    child_row: Cell<Option<usize>>,
    rows: Vec<Row>,
    scale: f64,
    selected: Cell<Option<usize>>,
    pressed: Cell<Option<usize>>,
    proxy: EventLoopProxy<UserEvent>,
    fonts: [HFONT; 8],
}
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            for f in self.fonts {
                DeleteObject(f);
            }
        }
    }
}
unsafe fn get(hwnd: HWND) -> Option<Rc<Popup>> {
    if hwnd.is_null() {
        return None;
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Popup;
    if ptr.is_null() {
        return None;
    }
    // One strong reference lives in GWLP_USERDATA through WM_NCDESTROY.
    Rc::increment_strong_count(ptr);
    Some(Rc::from_raw(ptr))
}
pub(super) fn close() {
    unsafe {
        let hwnd = ROOT.replace(null_mut());
        if hwnd.is_null() {
            return;
        }
        let restore = GetForegroundWindow() == hwnd;
        DestroyWindow(hwnd);
        let prev = PREVIOUS.replace(null_mut());
        if restore && !prev.is_null() {
            SetForegroundWindow(prev);
        }
    }
}
pub(super) fn listen(proxy: EventLoopProxy<UserEvent>) {
    use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left | MouseButton::Right,
            button_state,
            position,
            rect,
            ..
        } = event
        {
            if matches!(button_state, MouseButtonState::Down) {
                crate::tray::events::refresh();
            } else if super::appearance::tweed() {
                let _ = proxy.send_event(UserEvent::TweedClick(
                    rect,
                    position.x as i32,
                    position.y as i32,
                ));
            }
        }
    }));
}

pub(super) fn refresh() {
    unsafe {
        let (Some(old), Some(anchor)) = (get(ROOT.get()), ANCHOR.get()) else {
            return;
        };
        if let Some(rows) = super::appearance::snapshot() {
            // Create the replacement before retiring the old menu to retain focus.
            let next = Popup::create(rows, anchor, null_mut(), old.proxy.clone());
            if let Some(menu) = get(next) {
                menu.restore_selection(&old);
                DestroyWindow(old.hwnd);
            }
        }
    }
}

pub(super) fn open(
    rows: Vec<Row>,
    rect: tray_icon::Rect,
    x: i32,
    y: i32,
    proxy: EventLoopProxy<UserEvent>,
) {
    unsafe {
        if !ROOT.get().is_null() {
            close();
            return;
        }
        // Explorer may take focus on mouse-down before forwarding the icon's mouse-up.
        if DISMISSED
            .take()
            .is_some_and(|t| t.elapsed().as_millis() < 400)
        {
            return;
        }
        PREVIOUS.set(GetForegroundWindow());
        let anchor = if rect.size.width == 0 || rect.size.height == 0 {
            RECT {
                left: x - 8,
                right: x + 8,
                top: y - 8,
                bottom: y + 8,
            }
        } else {
            let (left, top) = (rect.position.x as i32, rect.position.y as i32);
            RECT {
                left,
                top,
                right: left + rect.size.width as i32,
                bottom: top + rect.size.height as i32,
            }
        };
        ANCHOR.set(Some(anchor));
        Popup::create(rows, anchor, null_mut(), proxy);
    }
}
const CLASS: *const u16 = w!("MihomoLiteTweedMenu");
fn rgb(c: u32) -> u32 {
    c.swap_bytes() >> 8
}
fn height(row: &Row) -> i32 {
    match row.id.as_str() {
        "hdr" => 66,
        "separator" if row.settings => 13,
        "separator" => 11,
        id if id.starts_with("section:") => 27,
        "sub_updated" | "sub_expiry" => 20,
        "toggle_autocheck" if row.title.chars().count() > 32 => 50,
        _ => 33,
    }
}
impl Popup {
    fn px(&self, n: i32) -> i32 {
        (n as f64 * self.scale).round() as i32
    }
    unsafe fn create(
        rows: Vec<Row>,
        anchor: RECT,
        parent: HWND,
        proxy: EventLoopProxy<UserEvent>,
    ) -> HWND {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            style: CS_DROPSHADOW,
            ..zeroed()
        };
        RegisterClassW(&class);
        let monitor = MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as _;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return null_mut();
        }
        let work = info.rcWork;
        let (mut dx, mut dy) = (96, 96);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let scale = dx as f64 / 96.;
        let px = |n: i32| (n as f64 * scale).round() as i32;
        let pad = px(7);
        let w = px(if rows.first().is_some_and(|r| r.settings) { 304 } else { 286 }).min(work.right - work.left);
        let h =
            (rows.iter().map(|r| px(height(r))).sum::<i32>() + 2 * pad).min(work.bottom - work.top);
        let root = parent.is_null();
        let x = if root {
            (anchor.left + anchor.right - w) / 2
        } else if anchor.right + w <= work.right {
            anchor.right
        } else {
            anchor.left - w
        };
        let y = if root && anchor.top - h >= work.top {
            anchor.top - h
        } else if root {
            anchor.bottom
        } else {
            anchor.top
        };
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | if root { 0 } else { WS_EX_NOACTIVATE },
            CLASS,
            w!("mihomo-lite"),
            WS_POPUP | WS_CLIPCHILDREN,
            x.clamp(work.left, work.right - w),
            y.clamp(work.top, work.bottom - h),
            w,
            h,
            parent,
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return hwnd;
        }
        let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, px(30), px(30));
        if SetWindowRgn(hwnd, region, 0) == 0 {
            DeleteObject(region);
        }
        let list = CreateWindowExW(
            0,
            w!("LISTBOX"),
            null(),
            WS_VISIBLE
                | WS_CHILD
                | (LBS_HASSTRINGS | LBS_OWNERDRAWVARIABLE | LBS_NOINTEGRALHEIGHT) as u32,
            pad,
            pad,
            w - 2 * pad,
            h - 2 * pad,
            hwnd,
            null_mut(),
            instance,
            null(),
        );
        if list.is_null() {
            DestroyWindow(hwnd);
            return null_mut();
        }
        let face = |name, size: f64, weight, italic| {
            CreateFontW(
                -(size * scale).round() as i32,
                0,
                0,
                0,
                weight,
                italic,
                0,
                0,
                DEFAULT_CHARSET as _,
                0,
                0,
                CLEARTYPE_QUALITY as _,
                0,
                name,
            )
        };
        let fonts = [
            face(text_family(), 13.5, 500, 0),
            face(text_family(), 20., 700, 0),
            face(text_family(), 12., 500, 0),
            face(w!("Segoe UI"), 12., 600, 0),
            face(w!("Segoe UI"), 19., 400, 0),
            face(text_family(), 10., 500, 0),
            face(text_family(), 14., 500, 0),
            face(w!("Segoe UI Symbol"), 18., 400, 0),
        ];
        let menu = Rc::new(Self {
            hwnd,
            list,
            parent,
            rows,
            scale,
            proxy,
            fonts,
            child: Cell::new(null_mut()),
            child_row: Cell::new(None),
            selected: Cell::new(None),
            pressed: Cell::new(None),
        });
        let ptr = Rc::into_raw(menu.clone());
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != ptr as isize {
            drop(Rc::from_raw(ptr));
            DestroyWindow(hwnd);
            return null_mut();
        }
        if SetWindowSubclass(list, Some(events), 1, hwnd as usize) == 0 {
            DestroyWindow(hwnd);
            return null_mut();
        }
        for row in &menu.rows {
            let mut text: Vec<u16> = row.title.encode_utf16().collect();
            if row.checked {
                text.extend(" ✓".encode_utf16());
            }
            text.push(0);
            let index = SendMessageW(list, LB_ADDSTRING, 0, text.as_ptr() as isize);
            if index < 0 {
                DestroyWindow(hwnd);
                return null_mut();
            }
            SendMessageW(
                list,
                LB_SETITEMHEIGHT,
                index as usize,
                px(height(row)) as isize,
            );
        }
        if root {
            ROOT.set(hwnd);
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(list);
        } else {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        hwnd
    }
    unsafe fn restore_selection(&self, old: &Self) {
        let Some(index) = old.child_row.get().or(old.selected.get()) else { return };
        let target = &old.rows[index];
        let Some(i) = self.rows.iter().position(|row| {
            if target.children.is_empty() {
                row.id == target.id
            } else {
                !row.children.is_empty() && row.title == target.title
            }
        }) else { return };
        self.select(Some(i));
        if let Some(previous) = get(old.child.get()) {
            self.activate(false, false);
            if let Some(child) = get(self.child.get()) {
                child.restore_selection(&previous);
            }
        }
    }
    unsafe fn collapse(&self) {
        self.child_row.set(None);
        let child = self.child.replace(null_mut());
        if !child.is_null() {
            DestroyWindow(child);
        }
    }
    unsafe fn select(&self, i: Option<usize>) {
        let i = i.filter(|&n| self.rows.get(n).is_some_and(|r| r.enabled));
        if self.selected.replace(i) != i {
            SendMessageW(self.list, LB_SETCURSEL, i.unwrap_or(usize::MAX), 0);
            InvalidateRect(self.list, null(), 0);
        }
    }
    unsafe fn navigate(&self, down: bool) {
        let n = self.rows.len();
        let mut i = self.selected.get().unwrap_or(if down { n - 1 } else { 0 });
        for _ in 0..n {
            i = (i + if down { 1 } else { n - 1 }) % n;
            if self.rows[i].enabled {
                self.select(Some(i));
                break;
            }
        }
    }
    unsafe fn activate(&self, execute: bool, keyboard: bool) {
        let Some(i) = self.selected.get() else { return };
        let row = &self.rows[i];
        if row.children.is_empty() {
            if execute {
                self.collapse();
                if matches!(row.id.as_str(), "servers" | "ui" | "quit" | "upgrade_client") {
                    close();
                }
                let _ = self
                    .proxy
                    .send_event(UserEvent::MenuClicked(MenuId(row.id.clone())));
            }
        } else {
            let closing = self.child_row.get() == Some(i);
            self.collapse();
            if closing {
                return;
            }
            let mut a = zeroed();
            GetWindowRect(self.hwnd, &mut a);
            let mut item: RECT = zeroed();
            SendMessageW(
                self.list,
                LB_GETITEMRECT,
                i,
                (&mut item as *mut RECT) as isize,
            );
            a.top += item.top;
            let child = Self::create(row.children.clone(), a, self.hwnd, self.proxy.clone());
            self.child.set(child);
            self.child_row.set((!child.is_null()).then_some(i));
            if keyboard {
                if let Some(m) = get(child) {
                    m.navigate(true);
                }
            }
        }
    }
    unsafe fn draw(&self, item: &DRAWITEMSTRUCT) {
        let Some(row) = self.rows.get(item.itemID as usize) else {
            return;
        };
        let dc = item.hDC;
        let saved = SaveDC(dc);
        let r = item.rcItem;
        SetViewportOrgEx(dc, r.left, r.top, null_mut());
        SelectObject(dc, GetStockObject(NULL_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SetBkMode(dc, TRANSPARENT as _);
        let p = |v| self.px(v);
        let rect = |x, y, w, h, r, c| {
            SetDCBrushColor(dc, rgb(c));
            RoundRect(
                dc,
                p(x),
                p(y),
                p(x + w) + 1,
                p(y + h) + 1,
                p(2 * r),
                p(2 * r),
            );
        };
        let label = |s: &str, font: usize, c, x, y, end, h, right| {
            SelectObject(dc, self.fonts[font]);
            SetTextColor(dc, rgb(c));
            let data: Vec<u16> = s.encode_utf16().collect();
            let mut bounds = RECT {
                left: p(x),
                right: p(end),
                top: p(y),
                bottom: p(y + h),
            };
            DrawTextW(
                dc,
                data.as_ptr(),
                data.len() as _,
                &mut bounds,
                DT_NOPREFIX
                    | DT_SINGLELINE
                    | DT_VCENTER
                    | DT_END_ELLIPSIS
                    | if right { DT_RIGHT } else { 0 },
            );
        };
        SetDCBrushColor(dc, rgb(0x26241E));
        Rectangle(dc, 0, 0, r.right - r.left + 1, r.bottom - r.top + 1);
        let hot = self.selected.get() == Some(item.itemID as usize);
        let width = if row.settings { 290 } else { 272 };
        if hot && row.enabled {
            rect(
                0,
                0,
                width,
                height(row),
                7,
                if self.pressed.get() == Some(item.itemID as usize) {
                    0x514733
                } else {
                    0x403B2E
                },
            );
        }
        match row.id.as_str() {
            id if id.starts_with("section:") => {
                SetTextCharacterExtra(dc, (1.4 * self.scale).round() as i32);
                label(&row.title, 5, 0xA99B80, 11, 5, 279, 22, false);
                SetTextCharacterExtra(dc, 0);
            }
            "separator" if row.settings => rect(8, 6, 274, 1, 0, 0x514A39),
            "separator" => rect(8, 5, 256, 1, 0, 0x4E4738),
            "sub_updated" | "sub_expiry" => {
                label(&row.title, 2, 0xB6AA90, 11, 0, 261, 20, false);
            }
            "hdr" => {
                let (lamp, ink) = match row.value.as_str() {
                    "ON" => (0x7CAC65, 0x9ABA7A),
                    "ERR" => (0xB44E39, 0xD47C66),
                    "WAIT" => (0xCC9547, 0xDBB276),
                    _ => (0x524E42, 0xA19884),
                };
                SetViewportOrgEx(dc, r.left - p(6), r.top, null_mut());
                toast::draw_lamp(dc, p(33), self.scale, lamp, true);
                SetViewportOrgEx(dc, r.left, r.top, null_mut());
                SetTextCharacterExtra(dc, (-0.7 * self.scale).round() as i32);
                label("mihomo-lite", 1, 0xDEC59B, 49, 11, 218, 24, false);
                SetTextCharacterExtra(dc, 0);
                // Measure the short status at the current DPI. Leave room for
                // glyph overhang instead of clipping it to a fixed label box.
                SelectObject(dc, self.fonts[3]);
                SetTextColor(dc, rgb(ink));
                let status: Vec<u16> = row.value.encode_utf16().collect();
                let mut size = zeroed();
                GetTextExtentPoint32W(dc, status.as_ptr(), status.len() as _, &mut size);
                let left = p(259) - size.cx;
                TextOutW(
                    dc,
                    left,
                    p(33) - size.cy / 2,
                    status.as_ptr(),
                    status.len() as _,
                );
                let end = ((left as f64 / self.scale).floor() as i32 - 7).min(220);
                label(&row.title, 2, 0xB6AA90, 49, 38, end, 16, false);
            }
            _ => {
                let preset = row.id.starts_with("tool:preset:");
                let mut end = width - 11;
                if row.id == "vpn_on" || row.id == "vpn_off" {
                    rect(232, 9, 29, 15, 3, 0x6B604C);
                    rect(233, 10, 27, 13, 2, 0x1B1A15);
                    rect(
                        if row.checked { 248 } else { 235 },
                        12,
                        10,
                        9,
                        1,
                        if row.value == "WAIT" {
                            0xCC9547
                        } else if row.checked {
                            0x9ABA7A
                        } else {
                            0x887E69
                        },
                    );
                    end = 225;
                } else if preset || (row.settings && (!row.children.is_empty() || row.id == "check_update")) {
                    if preset {
                        if row.checked {
                            label("✓", 7, 0xA6BC88, end - 20, 0, end, 33, true);
                        }
                        end -= 23;
                    }
                    if !row.children.is_empty() {
                        label("›", 4, 0xB6AA90, end - 17, 0, end, 33, true);
                        end -= 21;
                    }
                    if !row.value.is_empty() {
                        SelectObject(dc, self.fonts[2]);
                        let data: Vec<u16> = row.value.encode_utf16().collect();
                        let mut size = zeroed();
                        GetTextExtentPoint32W(dc, data.as_ptr(), data.len() as _, &mut size);
                        let start = end - ((size.cx as f64 / self.scale).ceil() as i32 + 2).min(125);
                        label(&row.value, 2, 0xB6AA90, start, 0, end, 33, true);
                        end = start - 7;
                    }
                } else if row.settings && row.checked {
                    label("✓", 7, 0xA6BC88, end - 20, 0, end, height(row), true);
                    end -= 23;
                } else if !row.children.is_empty() {
                    label("›", 4, 0xB6AA90, 244, 0, 261, 33, true);
                    end = 240;
                    if !row.value.is_empty() {
                        label(&row.value, 2, 0xB6AA90, 106, 0, 240, 33, true);
                        end = 100;
                    }
                } else if row.checked || row.id == "ui" {
                    label(
                        if row.checked { "✓" } else { "↗" },
                        0,
                        if row.checked { 0x9ABA7A } else { 0xB6AA90 },
                        242,
                        0,
                        261,
                        height(row),
                        true,
                    );
                    end = 237;
                }
                if row.settings && height(row) > 33 {
                    SelectObject(dc, self.fonts[6]);
                    SetTextColor(dc, rgb(if row.enabled { 0xEEE0BF } else { 0x9E9178 }));
                    let text: Vec<u16> = row.title.encode_utf16().collect();
                    let mut bounds = RECT {
                        left: p(11),
                        top: p(7),
                        right: p(245),
                        bottom: p(49),
                    };
                    DrawTextW(
                        dc,
                        text.as_ptr(),
                        text.len() as _,
                        &mut bounds,
                        DT_NOPREFIX | DT_WORDBREAK | DT_END_ELLIPSIS,
                    );
                } else {
                    label(
                        &row.title,
                        if row.settings || preset { 6 } else { 0 },
                        if !row.enabled && !(preset && row.checked) {
                            0x9E9178
                        } else if row.id == "quit" {
                            0xC3B69C
                        } else {
                            0xEEE0BF
                        },
                        11,
                        0,
                        end,
                        33,
                        false,
                    );
                }
            }
        }
        RestoreDC(dc, saved);
    }
}

unsafe extern "system" fn events(
    list: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    let Some(mut m) = get(data as HWND) else {
        return DefSubclassProc(list, msg, wp, lp);
    };
    match msg {
        WM_KEYDOWN => {
            while let Some(child) = get(m.child.get()) {
                m = child;
            }
            match wp {
                27 => close(),
                38 | 40 => m.navigate(wp == 40),
                13 | 32 | 39 => m.activate(wp != 39, true),
                37 => {
                    if let Some(parent) = get(m.parent) {
                        parent.collapse()
                    }
                }
                _ => return DefSubclassProc(list, msg, wp, lp),
            }
            return 0;
        }
        WM_MOUSELEAVE => {
            // Clear hover without destroying a submenu across the window gap.
            m.pressed.set(None);
            m.select(None);
            return 0;
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            let mut tracking: TRACKMOUSEEVENT = zeroed();
            tracking.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
            tracking.dwFlags = TME_LEAVE;
            tracking.hwndTrack = list;
            TrackMouseEvent(&mut tracking);
            let hit = SendMessageW(list, LB_ITEMFROMPOINT, 0, lp) as usize;
            m.select((hit >> 16 == 0).then_some(hit & 65535));
            if msg == WM_LBUTTONDOWN {
                m.pressed.set(m.selected.get());
                InvalidateRect(list, null(), 0);
            } else if msg == WM_LBUTTONUP {
                let pressed = m.pressed.take();
                InvalidateRect(list, null(), 0);
                if pressed.is_some() && pressed == m.selected.get() {
                    m.activate(true, false);
                }
            }
            return 0;
        }
        WM_MOUSEWHEEL => {
            m.select(None);
            m.collapse();
            let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0);
            let delta = if (wp as i32) < 0 { 3 } else { -3 };
            SendMessageW(
                list,
                LB_SETTOPINDEX,
                (top + delta).clamp(0, m.rows.len() as isize - 1) as usize,
                0,
            );
            return 0;
        }
        _ => {}
    }
    DefSubclassProc(list, msg, wp, lp)
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(m) = get(hwnd) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_CLOSE => {
            close();
            return 0;
        }
        WM_NCDESTROY => {
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *const Popup;
            drop(Rc::from_raw(ptr));
            if ROOT.get() == hwnd {
                ROOT.set(null_mut());
            }
        }
        WM_ACTIVATE if wp & 65535 == 0 && ROOT.get() == hwnd => {
            let mut cursor = zeroed();
            if GetCursorPos(&mut cursor) != 0
                && ANCHOR.get().is_some_and(|r| PtInRect(&r, cursor) != 0)
            {
                DISMISSED.set(Some(std::time::Instant::now()));
            }
            PREVIOUS.set(null_mut());
            close();
            return 0;
        }
        WM_MOUSEACTIVATE if !m.parent.is_null() => return MA_NOACTIVATE as _,
        WM_MEASUREITEM => {
            let item = &mut *(lp as *mut MEASUREITEMSTRUCT);
            if let Some(r) = m.rows.get(item.itemID as usize) {
                item.itemHeight = m.px(height(r)) as u32;
            }
            return 1;
        }
        WM_DRAWITEM => {
            m.draw(&*(lp as *const DRAWITEMSTRUCT));
            return 1;
        }
        WM_CTLCOLORLISTBOX => {
            SetDCBrushColor(wp as HDC, rgb(0x26241E));
            return GetStockObject(DC_BRUSH) as _;
        }
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r = zeroed();
            GetClientRect(hwnd, &mut r);
            SelectObject(dc, GetStockObject(NULL_PEN));
            SelectObject(dc, GetStockObject(DC_BRUSH));
            for (b, c) in [(0, 0x7A6950), (1, 0x26241E)] {
                SetDCBrushColor(dc, rgb(c));
                let d = m.px(30 - 2 * b);
                let b = m.px(b);
                RoundRect(dc, b, b, r.right - b + 1, r.bottom - b + 1, d, d);
            }
            EndPaint(hwnd, &ps);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

#[path = "confirm_win.rs"]
mod confirm_win;
pub(super) use confirm_win::confirm;
