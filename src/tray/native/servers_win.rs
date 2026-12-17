use super::Row;
use std::{
    cell::{Cell, RefCell},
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
            Controls::{SetWindowTheme, DRAWITEMSTRUCT, EM_SETCUEBANNER, ODS_FOCUS, ODS_SELECTED},
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{EnableWindow, SetFocus},
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};

// Win32 COLORREF uses BGR byte order.
const BACKGROUND: u32 = 0x1E2426;
const SURFACE: u32 = 0x151A1B;
const TEXT: u32 = 0xBFE0EE;

thread_local! {
    static HANDLE:Cell<HWND>=const{Cell::new(null_mut())};
    static ROWS:RefCell<Vec<Row>>=const{RefCell::new(Vec::new())};
    static BRAND:Cell<HFONT>=const{Cell::new(null_mut())};
    static FONT:Cell<HFONT>=const{Cell::new(null_mut())};
    static PAPER:Cell<HBRUSH>=const{Cell::new(null_mut())};
    static FIELD:Cell<HBRUSH>=const{Cell::new(null_mut())};
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

// Handle row actions before the list box changes its selection or emits LBN_DBLCLK.
unsafe extern "system" fn list_events(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
        let x = lp as i16 as i32 + GetScrollPos(hwnd, SB_HORZ);
        let cell = 32 * GetDpiForWindow(hwnd) as i32 / 96;
        let y = (lp >> 16) as i16 as i32;
        let hit = SendMessageW(hwnd, LB_ITEMFROMPOINT, 0, lp);
        let index = (hit & 0xffff) as usize;
        let mut rect = std::mem::zeroed::<RECT>();
        if hit >> 16 == 0
            && SendMessageW(
                hwnd,
                LB_GETITEMRECT,
                index,
                std::ptr::addr_of_mut!(rect) as LPARAM,
            ) != LB_ERR as isize
            && (rect.top..rect.bottom).contains(&y)
            && ((0..cell).contains(&x)
                || ((rect.right - cell..rect.right).contains(&x)
                    && ROWS.with_borrow(|rows| rows.get(index).is_some_and(|r| r.probe))))
        {
            if msg == WM_LBUTTONDOWN {
                super::action(if x < cell { 4 } else { 10 }, index as i32, "");
            }
            return 0;
        }
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

unsafe fn draw_row(item: &DRAWITEMSTRUCT, row: &Row) {
    let dc = item.hDC;
    let saved = SaveDC(dc);
    let mut rect = item.rcItem;
    let scale = |v: i32| v * GetDpiForWindow(item.hwndItem) as i32 / 96;
    let selected = item.itemState & ODS_SELECTED != 0;
    let tweed = !FIELD.get().is_null();
    let (bg, fg) = match (tweed, selected) {
        (true, true) => (0x334751, TEXT),
        (true, false) => (SURFACE, TEXT),
        (false, true) => (
            GetSysColor(COLOR_HIGHLIGHT),
            GetSysColor(COLOR_HIGHLIGHTTEXT),
        ),
        (false, false) => (GetSysColor(COLOR_WINDOW), GetSysColor(COLOR_WINDOWTEXT)),
    };
    SetDCBrushColor(dc, bg);
    FillRect(dc, &rect, GetStockObject(DC_BRUSH) as HBRUSH);
    SetBkMode(dc, TRANSPARENT as i32);
    SelectObject(dc, FONT.get());
    SetTextColor(dc, fg);
    let cell = scale(32);
    if tweed && row.favorite {
        SetTextColor(dc, 0x70B2D8);
    }
    let mut star = rect;
    star.right = star.left + cell;
    let flags = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
    DrawTextW(
        dc,
        if row.favorite { w!("★") } else { w!("☆") },
        1,
        &mut star,
        flags | DT_CENTER,
    );
    if row.probe {
        let cx = rect.right - cell / 2;
        let cy = (rect.top + rect.bottom) / 2;
        let points =
            [(2, -7), (-5, 1), (0, 1), (-2, 7), (5, -1), (0, -1), (2, -7)].map(|(x, y)| POINT {
                x: cx + scale(x),
                y: cy + scale(y),
            });
        let pen = CreatePen(
            PS_SOLID,
            scale(1).max(1),
            if row.checking {
                0x78BDE3
            } else if tweed {
                0x90AAB6
            } else {
                fg
            },
        );
        let previous = SelectObject(dc, pen);
        Polyline(dc, points.as_ptr(), points.len() as i32);
        SelectObject(dc, previous);
        DeleteObject(pen);
    }
    rect.left += cell;
    rect.right -= cell;
    let mut ping = rect;
    ping.left = ping.right - scale(76);
    let ink = match row.ms {
        Some(1..=99) if tweed => 0x88BCA6,
        Some(181..) if tweed => 0x7899CF,
        _ if tweed => 0x99B7C4,
        _ => fg,
    };
    SetTextColor(dc, ink);
    DrawTextW(
        dc,
        wide(&row.ping).as_ptr(),
        -1,
        &mut ping,
        flags | DT_RIGHT,
    );
    rect.right = ping.left - scale(5);
    if !row.protocol.is_empty() {
        let mut detail = rect;
        detail.top += scale(21);
        rect.bottom -= scale(19);
        SetTextColor(dc, if tweed { 0x809BA9 } else { fg });
        DrawTextW(
            dc,
            wide(&row.protocol).as_ptr(),
            -1,
            &mut detail,
            flags | DT_END_ELLIPSIS,
        );
    }
    if row.current {
        SetTextColor(dc, if tweed { 0x7ABA9A } else { fg });
        DrawTextW(dc, w!("●"), 1, &mut rect, flags | DT_RIGHT);
        rect.right -= scale(18);
    }
    SetTextColor(
        dc,
        if row.ms == Some(0) {
            GetSysColor(COLOR_GRAYTEXT)
        } else {
            fg
        },
    );
    DrawTextW(
        dc,
        wide(&row.label).as_ptr(),
        -1,
        &mut rect,
        flags | DT_END_ELLIPSIS,
    );
    if item.itemState & ODS_FOCUS != 0 {
        DrawFocusRect(dc, &item.rcItem);
    }
    RestoreDC(dc, saved);
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_DRAWITEM if wp == 8 => {
            let item = &*(lp as *const DRAWITEMSTRUCT);
            ROWS.with_borrow(|rows| {
                if let Some(row) = rows.get(item.itemID as usize) {
                    draw_row(item, row);
                }
            });
            return 1;
        }
        WM_DESTROY => {
            HANDLE.set(null_mut());
            ROWS.with_borrow_mut(Vec::clear);
            super::action(0, 0, "");
            return 0;
        }
        WM_NCDESTROY => {
            for obj in [
                BRAND.replace(null_mut()),
                FONT.replace(null_mut()),
                PAPER.replace(null_mut()),
                FIELD.replace(null_mut()),
            ] {
                if !obj.is_null() {
                    DeleteObject(obj);
                }
            }
        }
        WM_ERASEBKGND if !PAPER.get().is_null() => {
            let mut r = std::mem::zeroed();
            GetClientRect(hwnd, &mut r);
            FillRect(wp as HDC, &r, PAPER.get());
            return 1;
        }
        WM_CTLCOLORLISTBOX | WM_CTLCOLOREDIT if !FIELD.get().is_null() => {
            SetBkColor(wp as HDC, SURFACE);
            SetTextColor(wp as HDC, TEXT);
            return FIELD.get() as isize;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN if !PAPER.get().is_null() => {
            SetBkColor(wp as HDC, BACKGROUND);
            let ink = match GetDlgCtrlID(lp as HWND) {
                13 => 0x9BC5DE,
                14 | 17 | 18 | 9 => 0x90AAB6,
                15 | 16 => 0x88BCA6,
                _ => TEXT,
            };
            SetTextColor(wp as HDC, ink);
            return PAPER.get() as isize;
        }
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            let event = (wp >> 16) as u32;
            let from = lp as HWND;
            let selected = || SendMessageW(GetDlgItem(hwnd, 8), LB_GETCURSEL, 0, 0) as i32;
            match (id, event) {
                (1, EN_CHANGE) => {
                    let mut buf = vec![0; GetWindowTextLengthW(from) as usize + 1];
                    let count = GetWindowTextW(from, buf.as_mut_ptr(), buf.len() as i32);
                    super::action(1, 0, &String::from_utf16_lossy(&buf[..count as usize]));
                }
                (2, CBN_SELCHANGE) => {
                    super::action(2, SendMessageW(from, CB_GETCURSEL, 0, 0) as i32, "")
                }
                (3, 0) => super::action(3, SendMessageW(from, BM_GETCHECK, 0, 0) as i32, ""),
                (5..=7 | 11 | 12, 0) => super::action(id, selected(), ""),
                (8, LBN_SELCHANGE) => super::action(8, selected(), ""),
                _ => {}
            }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

pub(super) fn show(tweed: bool) {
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
            lpszClassName: w!("MihomoLiteServerPicker"),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let hwnd = CreateWindowExW(
            0,
            class.lpszClassName,
            w!("Выбор сервера"),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            460,
            500,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            super::action(0, 0, "");
            return;
        }
        HANDLE.set(hwnd);
        let scale = |v: i32| v * GetDpiForWindow(hwnd) as i32 / 96;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: scale(460),
            bottom: scale(664),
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
            PAPER.set(CreateSolidBrush(BACKGROUND));
            FIELD.set(CreateSolidBrush(SURFACE));
            let dark = 1i32;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                std::ptr::addr_of!(dark).cast(),
                std::mem::size_of_val(&dark) as u32,
            );
        }
        let family = if tweed {
            super::super::tweed_win::text_family()
        } else {
            w!("Segoe UI")
        };
        FONT.set(CreateFontW(
            -scale(15),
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
            let child = CreateWindowExW(
                0,
                class,
                wide(title).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | flags,
                scale(x),
                scale(y),
                scale(width),
                scale(height),
                hwnd,
                id as HMENU,
                instance,
                null(),
            );
            if tweed {
                let theme = match id {
                    2 => w!("DarkMode_CFD"),
                    3 => w!(""), // Let WM_CTLCOLORSTATIC color the checkbox caption.
                    _ => w!("DarkMode_Explorer"),
                };
                SetWindowTheme(child, theme, null());
            }
            SendMessageW(child, WM_SETFONT, FONT.get() as usize, 1);
            child
        };
        BRAND.set(CreateFontW(
            -scale(20),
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
        let brand = add(13, w!("STATIC"), "mihomo-lite", 0, 52, 6, 320, 26);
        SendMessageW(brand, WM_SETFONT, BRAND.get() as usize, 1);
        add(14, w!("STATIC"), "", 0x4080, 52, 32, 338, 23);
        add(15, w!("STATIC"), "", 0, 401, 19, 43, 23);
        add(16, w!("STATIC"), "●", 0, 21, 17, 26, 26);
        add(17, w!("STATIC"), "СЕРВЕР", 0, 48, 184, 190, 20);
        add(18, w!("STATIC"), "ЗАДЕРЖКА", 2, 293, 184, 105, 20);
        for id in [11, 12] {
            add(
                id,
                w!("BUTTON"),
                "",
                (BS_AUTORADIOBUTTON | BS_PUSHLIKE) as u32,
                16 + (id as i32 - 11) * 156,
                141,
                156,
                32,
            );
        }
        let edit = add(
            1,
            w!("EDIT"),
            "",
            WS_BORDER | ES_AUTOHSCROLL as u32,
            16,
            63,
            428,
            28,
        );
        SendMessageW(
            edit,
            EM_SETCUEBANNER,
            1,
            w!("Поиск по названию или стране") as isize,
        );
        let sort = add(
            2,
            w!("COMBOBOX"),
            "",
            CBS_DROPDOWNLIST as u32,
            16,
            103,
            204,
            120,
        );
        for label in ["По задержке", "По названию", "Избранные сначала"]
        {
            SendMessageW(sort, CB_ADDSTRING, 0, wide(label).as_ptr() as isize);
        }
        SendMessageW(sort, CB_SETCURSEL, 0, 0);
        add(
            3,
            w!("BUTTON"),
            "Скрыть недоступные",
            BS_AUTOCHECKBOX as u32,
            239,
            102,
            205,
            28,
        );
        SendMessageW(GetDlgItem(hwnd, 3), BM_SETCHECK, 1, 0);
        let list = add(
            8,
            w!("LISTBOX"),
            "",
            WS_BORDER
                | WS_VSCROLL
                | LBS_NOINTEGRALHEIGHT as u32
                | (LBS_NOTIFY | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32,
            16,
            207,
            428,
            309,
        );
        SendMessageW(list, LB_SETITEMHEIGHT, 0, scale(43) as isize);
        SetWindowSubclass(list, Some(list_events), 1, 0);
        add(9, w!("STATIC"), "", 0, 16, 526, 428, 24);
        add(5, w!("BUTTON"), "Выбрать", 0, 16, 605, 428, 42);
        add(6, w!("BUTTON"), "Проверить все", 0, 16, 558, 210, 37);
        add(7, w!("BUTTON"), "Самый быстрый", 0, 234, 558, 210, 37);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(edit);
    }
}
pub(super) fn close() {
    unsafe {
        DestroyWindow(HANDLE.get());
    }
}
pub(super) fn update(view: &super::View) {
    unsafe {
        let hwnd = HANDLE.get();
        if hwnd.is_null() {
            return;
        }
        let caption = |id, title: &str| {
            SetWindowTextW(GetDlgItem(hwnd, id), wide(title).as_ptr());
        };
        caption(9, &view.status);
        caption(14, &view.current);
        caption(15, if view.on { "ON" } else { "OFF" });
        caption(16, if view.on { "●" } else { "○" });
        caption(11, &format!("Все серверы   {}", view.total));
        caption(12, &format!("Избранное   {}", view.stars));
        for id in [11, 12] {
            SendMessageW(
                GetDlgItem(hwnd, id),
                BM_SETCHECK,
                ((id == 12) == view.favorites_only) as usize,
                0,
            );
        }
        caption(5, &view.choose.replace('&', "&&"));
        caption(
            6,
            if view.testing {
                "Проверяем…"
            } else {
                "Проверить все"
            },
        );
        for (id, enabled) in [(5, view.enabled), (6, view.test), (7, view.fastest)] {
            EnableWindow(GetDlgItem(hwnd, id), enabled as i32);
        }
        let list = GetDlgItem(hwnd, 8);
        let selected = SendMessageW(list, LB_GETCURSEL, 0, 0) as usize;
        let next = view.selected.unwrap_or(usize::MAX);
        if ROWS.with_borrow(|old| old == &view.rows) {
            if selected != next {
                SendMessageW(list, LB_SETCURSEL, next, 0);
            }
            return;
        }
        let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0) as usize;
        let keep = ROWS.with_borrow(|old| {
            old.len() == view.rows.len()
                && old.get(selected).map(|r| r.index) == view.rows.get(next).map(|r| r.index)
        });
        SendMessageW(list, WM_SETREDRAW, 0, 0);
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        for row in &view.rows {
            let star = if row.favorite { "★" } else { "☆" };
            let text = wide(&format!("{star}  {}  {}", row.label, row.ping));
            SendMessageW(list, LB_ADDSTRING, 0, text.as_ptr() as isize);
        }
        ROWS.with_borrow_mut(|old| old.clone_from(&view.rows));
        SendMessageW(list, LB_SETCURSEL, next, 0);
        if keep {
            SendMessageW(list, LB_SETTOPINDEX, top, 0);
        }
        SendMessageW(list, WM_SETREDRAW, 1, 0);
        InvalidateRect(list, null(), 1);
    }
}
