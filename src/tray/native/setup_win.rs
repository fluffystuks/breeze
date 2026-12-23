use std::{
    cell::Cell,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{
            Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE},
            Gdi::*,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{SetWindowTheme, DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{EnableWindow, SetFocus},
            WindowsAndMessaging::*,
        },
    },
};

thread_local! {
    static SWITCHES:Cell<[bool;2]>=const{Cell::new([true,false])};
    static HANDLE:Cell<HWND>=const{Cell::new(null_mut())};
    static HEADING:Cell<HFONT>=const{Cell::new(null_mut())};
    static FONT:Cell<HFONT>=const{Cell::new(null_mut())};
    static PAPER:Cell<HBRUSH>=const{Cell::new(null_mut())};
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

unsafe fn draw_button(id: usize, item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    let saved = SaveDC(dc);
    let mut r = item.rcItem;
    let dpi = GetDpiForWindow(item.hwndItem) as i32;
    let px = |n: i32| n * dpi / 96;
    let disabled = item.itemState & ODS_DISABLED != 0;
    FillRect(dc, &r, PAPER.get());
    SelectObject(dc, GetStockObject(DC_BRUSH));
    SelectObject(dc, GetStockObject(NULL_PEN));
    if id >= 4 {
        let on = SWITCHES.get()[id - 4];
        SetDCBrushColor(dc, if on { 0x88BCA6 } else { 0x394A51 });
        RoundRect(dc, r.right - px(34), px(4), r.right, px(22), px(18), px(18));
        let x = r.right - px(if on { 16 } else { 32 });
        SetDCBrushColor(dc, if on { 0x1E2426 } else { 0xADD0DE });
        Ellipse(dc, x, px(6), x + px(14), px(20));
        r.right -= px(40);
    } else {
        let fill = match (id, disabled, item.itemState & ODS_SELECTED != 0) {
            (_, _, true) => 0x6C9DB9,
            (2, true, _) => 0x5B7685,
            (2, _, _) => 0x8BBED8,
            _ => 0x293235,
        };
        SetDCBrushColor(dc, fill);
        RoundRect(dc, 0, 0, r.right, r.bottom, px(16), px(16));
    }
    SelectObject(dc, FONT.get());
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(
        dc,
        if id == 2 {
            0x202A30
        } else if disabled {
            0x809BA9
        } else {
            0xBFE0EE
        },
    );
    let mut title = [0u16; 128];
    GetWindowTextW(item.hwndItem, title.as_mut_ptr(), title.len() as i32);
    let align = if id >= 4 { DT_LEFT } else { DT_CENTER };
    DrawTextW(
        dc,
        title.as_ptr(),
        -1,
        &mut r,
        align | DT_VCENTER | DT_SINGLELINE,
    );
    if item.itemState & ODS_FOCUS != 0 {
        InflateRect(&mut r, -px(3), -px(3));
        DrawFocusRect(dc, &r);
    }
    RestoreDC(dc, saved);
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_DESTROY => {
            HANDLE.set(null_mut());

            super::action(0, 0, false, false);
            return 0;
        }
        WM_NCDESTROY => {
            for obj in [
                FONT.replace(null_mut()),
                HEADING.replace(null_mut()),
                PAPER.replace(null_mut()),
            ] {
                if !obj.is_null() {
                    DeleteObject(obj);
                }
            }
        }
        WM_DRAWITEM if matches!(wp, 1 | 2 | 4 | 5) && !PAPER.get().is_null() => {
            draw_button(wp, &*(lp as *const DRAWITEMSTRUCT));
            return 1;
        }
        WM_ERASEBKGND if !PAPER.get().is_null() => {
            let mut r = std::mem::zeroed();
            GetClientRect(hwnd, &mut r);
            FillRect(wp as HDC, &r, PAPER.get());
            return 1;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLORLISTBOX if !PAPER.get().is_null() => {
            SetBkColor(wp as HDC, 0x1E2426);
            SetTextColor(wp as HDC, 0xBFE0EE);
            return PAPER.get() as isize;
        }
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            let event = (wp >> 16) as u32;
            let index = SendMessageW(GetDlgItem(hwnd, 3), CB_GETCURSEL, 0, 0) as usize;
            let checked = |i: i32| {
                if PAPER.get().is_null() {
                    SendMessageW(GetDlgItem(hwnd, i), BM_GETCHECK, 0, 0) == 1
                } else {
                    SWITCHES.get()[i as usize - 4]
                }
            };
            match (id, event) {
                (4 | 5, 0) if !PAPER.get().is_null() => {
                    let mut values = SWITCHES.get();
                    values[id as usize - 4] = !checked(id);
                    SWITCHES.set(values);
                    InvalidateRect(GetDlgItem(hwnd, id), null(), 0);
                }
                (1 | 2, 0) => super::action(id, index, checked(4), checked(5)),
                (3, CBN_SELCHANGE) => {
                    if let Some(&preset) = super::Preset::ALL.get(index) {
                        SetWindowTextW(GetDlgItem(hwnd, 6), wide(super::detail(preset)).as_ptr());
                    }
                }
                _ => {}
            }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

pub(super) fn show(tweed: bool, index: usize) {
    unsafe {
        if !HANDLE.get().is_null() {
            ShowWindow(HANDLE.get(), SW_RESTORE);
            SetForegroundWindow(HANDLE.get());
            return;
        }
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: w!("MihomoLiteWelcome"),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let hwnd = CreateWindowExW(
            0,
            class.lpszClassName,
            w!("mihomo-lite"),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            436,
            472,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            super::action(0, 0, false, false);
            return;
        }
        HANDLE.set(hwnd);
        let scale = |v: i32| v * GetDpiForWindow(hwnd) as i32 / 96;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: scale(436),
            bottom: scale(472),
        };
        AdjustWindowRect(&mut r, style, 0);
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOMOVE | SWP_NOZORDER,
        );
        if tweed {
            SWITCHES.set([true, false]);
            PAPER.set(CreateSolidBrush(0x1E2426));
            let dark = 1i32;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                std::ptr::addr_of!(dark).cast(),
                4,
            );
        }
        let family = if tweed {
            super::super::tweed_win::text_family()
        } else {
            w!("Segoe UI")
        };
        FONT.set(CreateFontW(
            -scale(16),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            family,
        ));
        let add = |id: usize, class, title: &str, flags: u32, x, y, width, height| {
            let flags = if tweed && matches!(id, 1 | 2 | 4 | 5) {
                WS_TABSTOP | BS_OWNERDRAW as u32
            } else {
                flags
            };
            let child = CreateWindowExW(
                0,
                class,
                wide(title).as_ptr(),
                WS_CHILD | WS_VISIBLE | flags,
                scale(x),
                scale(y),
                scale(width),
                scale(height),
                hwnd,
                id as HMENU,
                instance,
                null(),
            );
            SendMessageW(child, WM_SETFONT, FONT.get() as usize, 1);
            child
        };
        let label = |id, text: &str, y, flags| add(id, w!("STATIC"), text, flags, 26, y, 384, 44);
        let heading = if tweed {
            label(8, "mihomo-lite    ·    Настройка VPN", 22, 0)
        } else {
            label(8, "Добро пожаловать", 22, 1)
        };
        HEADING.set(CreateFontW(
            -scale(25),
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            family,
        ));
        SendMessageW(heading, WM_SETFONT, HEADING.get() as usize, 1);
        add(9, w!("STATIC"), "Подписка", 0, 26, 74, 384, 22);
        let paste = add(
            1,
            w!("BUTTON"),
            "Вставить ссылку из буфера",
            WS_TABSTOP,
            26,
            100,
            384,
            36,
        );
        add(10, w!("STATIC"), "Маршрутизация", 0, 26, 156, 384, 22);
        let combo = add(
            3,
            w!("COMBOBOX"),
            "",
            WS_TABSTOP | CBS_DROPDOWNLIST as u32,
            26,
            182,
            384,
            160,
        );
        if tweed {
            SetWindowTheme(combo, w!("DarkMode_CFD"), null());
        }
        for title in super::Preset::ALL.map(super::label) {
            SendMessageW(combo, CB_ADDSTRING, 0, wide(title).as_ptr() as isize);
        }
        SendMessageW(combo, CB_SETCURSEL, index, 0);
        label(6, super::detail(super::Preset::ALL[index]), 218, 0);
        for (id, title, y) in [
            (4, "Запускать трей при входе в систему", 272),
            (5, "Включать VPN при запуске трея", 304),
        ] {
            let check = add(
                id,
                w!("BUTTON"),
                title,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                26,
                y,
                384,
                26,
            );
            if !tweed {
                SendMessageW(check, BM_SETCHECK, usize::from(id == 4), 0);
            }
        }
        label(7, "Вставьте HTTPS-ссылку на подписку.", 350, 1);
        let submit = add(
            2,
            w!("BUTTON"),
            "Сохранить профиль",
            WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            26,
            406,
            384,
            40,
        );
        EnableWindow(submit, 0);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(paste);
    }
}
pub(super) fn close() {
    unsafe {
        DestroyWindow(HANDLE.get());
    }
}
pub(super) fn update(status: &str, busy: bool, ready: bool, saved: bool) {
    unsafe {
        let control = |id| GetDlgItem(HANDLE.get(), id);
        SetWindowTextW(control(7), wide(status).as_ptr());
        let paste = if saved {
            "Подписка сохранена"
        } else {
            "Вставить ссылку из буфера"
        };
        SetWindowTextW(control(1), wide(paste).as_ptr());
        let submit = if saved && !busy {
            "Сохранить настройки"
        } else {
            "Сохранить профиль"
        };
        SetWindowTextW(control(2), wide(submit).as_ptr());
        for id in 1..=5 {
            let enabled = !busy
                && match id {
                    1 | 3 => !saved,
                    2 => ready || saved,
                    _ => true,
                };
            EnableWindow(control(id), enabled.into());
        }
    }
}
