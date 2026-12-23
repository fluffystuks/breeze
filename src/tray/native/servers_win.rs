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
            Dwm::{
                DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
            },
            Gdi::*,
        },
        System::{LibraryLoader::GetModuleHandleW, SystemServices::SS_OWNERDRAW},
        UI::{
            Controls::{
                SetWindowTheme, DRAWITEMSTRUCT, EM_SETCUEBANNER, ODS_DISABLED, ODS_FOCUS,
                ODS_SELECTED,
            },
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
    static SORT:Cell<usize>=const{Cell::new(0)};
    static HIDE_FAILED:Cell<bool>=const{Cell::new(true)};
    static FAVORITES:Cell<bool>=const{Cell::new(false)};
    static ONLINE:Cell<bool>=const{Cell::new(false)};
    static SMALL:Cell<HFONT>=const{Cell::new(null_mut())};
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

// The caller saves the DC, including its stock brush and pen selections.
unsafe fn rounded(dc: HDC, r: RECT, diameter: i32, fill: u32, edge: u32) {
    SelectObject(dc, GetStockObject(DC_BRUSH));
    SelectObject(dc, GetStockObject(DC_PEN));
    SetDCBrushColor(dc, fill);
    SetDCPenColor(dc, edge);
    RoundRect(dc, r.left, r.top, r.right, r.bottom, diameter, diameter);
}

unsafe fn draw_control(id: usize, item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    let saved = SaveDC(dc);
    let dpi = GetDpiForWindow(item.hwndItem) as i32;
    let px = |n: i32| n * dpi / 96;
    let mut r = item.rcItem;
    FillRect(dc, &r, PAPER.get());
    if id == 16 {
        SelectObject(dc, GetStockObject(NULL_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        let lamp = if ONLINE.get() { 0x65AC7C } else { 0x576C76 };
        for (start, end, color) in [
            (0, 26, 0x758791),
            (2, 24, 0x101716),
            (5, 21, lamp),
            (8, 13, if ONLINE.get() { 0x99C8A9 } else { 0x90A0A5 }),
        ] {
            SetDCBrushColor(dc, color);
            Ellipse(dc, px(start), px(start), px(end), px(end));
        }
        RestoreDC(dc, saved);
        return;
    }
    let pressed = item.itemState & ODS_SELECTED != 0;
    let disabled = item.itemState & ODS_DISABLED != 0;
    let tab = matches!(id, 11 | 12);
    let sort = matches!(id, 20..=22);
    let chosen = sort && id == 20 + SORT.get();
    let active = (id == 12) == FAVORITES.get();
    if id == 3 {
        let on = HIDE_FAILED.get();
        let fill = if on { 0x88BCA6 } else { 0x293235 };
        let track = RECT { left: px(3), top: px(8), right: px(31), bottom: px(24) };
        rounded(dc, track, px(16), fill, fill);
        let x = if on { 17 } else { 5 };
        SetDCBrushColor(dc, if on { BACKGROUND } else { 0x90AAB6 });
        SelectObject(dc, GetStockObject(NULL_PEN));
        Ellipse(dc, px(x), px(10), px(x + 12), px(22));
        r.left += px(33);
    } else if tab {
        let line = RECT {
            top: r.bottom - px(if active { 2 } else { 1 }),
            ..r
        };
        SetDCBrushColor(dc, if active { 0x74A6C5 } else { 0x394A51 });
        FillRect(dc, &line, GetStockObject(DC_BRUSH) as HBRUSH);
    } else {
        let fill = match (id, disabled, pressed) {
            (_, _, false) if chosen => 0x8BBED8,
            (5, true, _) => 0x5B7685,
            (5, _, true) => 0x98CCE5,
            (5, _, _) => 0x8BBED8,
            (_, _, true) => 0x2F4149,
            _ => 0x293235,
        };
        rounded(dc, r, px(14), fill, 0x394C54);
    }
    let ink = if id == 5 || (chosen && !pressed) {
        0x202A30
    } else if disabled || (tab && !active) {
        0x809AA6
    } else {
        TEXT
    };
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, ink);
    SelectObject(dc, if sort || id == 3 { SMALL.get() } else { FONT.get() });
    let mut title = vec![0; GetWindowTextLengthW(item.hwndItem) as usize + 1];
    GetWindowTextW(item.hwndItem, title.as_mut_ptr(), title.len() as i32);
    InflateRect(&mut r, -px(5), -px(4));
    DrawTextW(
        dc,
        title.as_ptr(),
        -1,
        &mut r,
        DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
    if item.itemState & ODS_FOCUS != 0 {
        DrawFocusRect(dc, &r);
    }
    RestoreDC(dc, saved);
}

#[path = "flags/mod.rs"]
mod flags;

// The caller saves the DC and selects the label font and foreground.
unsafe fn server_label(dc: HDC, mut rect: RECT, mut text: &str, dpi: i32) {
    let px = |n| n * dpi / 96;
    let format = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
    while !text.is_empty() && rect.left < rect.right {
        let next = text
            .char_indices()
            .find(|&(i, c)| c == '⚡' || flags::flag(&text[i..]).is_some());
        let end = next.map_or(text.len(), |(i, _)| i);
        if end > 0 {
            let part = wide(&text[..end]);
            let len = (part.len() - 1) as i32;
            DrawTextW(dc, part.as_ptr(), len, &mut rect, format);
            if end == text.len() {
                break;
            }
            let mut size = std::mem::zeroed();
            if GetTextExtentPoint32W(dc, part.as_ptr(), len, &mut size) == 0 {
                break;
            }
            rect.left += size.cx;
            text = &text[end..];
        }
        let y = (rect.top + rect.bottom) / 2;
        if let Some(tile) = flags::flag(text) {
            let (w, h) = (px(16), px(12));
            if rect.left + w > rect.right {
                break;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = 32;
            info.bmiHeader.biHeight = -24;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 24;
            SetStretchBltMode(dc, HALFTONE);
            SetBrushOrgEx(dc, 0, 0, null_mut());
            StretchDIBits(
                dc,
                rect.left,
                y - h / 2,
                w,
                h,
                0,
                0,
                32,
                24,
                tile.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            rect.left += w + px(2);
            text = &text["🇩🇪".len()..];
        } else if let Some(rest) = text.strip_prefix('⚡') {
            if rect.left + px(12) > rect.right {
                break;
            }
            let points =
                [(8, 0), (1, 8), (6, 8), (4, 15), (12, 5), (7, 5), (10, 0)].map(|(x, dy)| POINT {
                    x: rect.left + px(x),
                    y: y - px(7) + px(dy),
                });
            SelectObject(dc, GetStockObject(NULL_PEN));
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SetDCBrushColor(dc, 0x37BFFF);
            Polygon(dc, points.as_ptr(), points.len() as i32);
            rect.left += px(13);
            text = rest.trim_start_matches('\u{fe0f}');
        }
    }
}

unsafe fn draw_row(item: &DRAWITEMSTRUCT, row: &Row) {
    let dc = item.hDC;
    let saved = SaveDC(dc);
    let mut rect = item.rcItem;
    let scale = |v: i32| v * GetDpiForWindow(item.hwndItem) as i32 / 96;
    let selected = item.itemState & ODS_SELECTED != 0;
    let tweed = !FIELD.get().is_null();
    let (bg, fg) = match (tweed, selected) {
        (true, _) => (BACKGROUND, TEXT),
        (false, true) => (GetSysColor(COLOR_WINDOW), GetSysColor(COLOR_HIGHLIGHTTEXT)),
        (false, false) => (GetSysColor(COLOR_WINDOW), GetSysColor(COLOR_WINDOWTEXT)),
    };
    SetDCBrushColor(dc, bg);
    FillRect(dc, &rect, GetStockObject(DC_BRUSH) as HBRUSH);
    if selected {
        let mut band = rect;
        InflateRect(&mut band, -scale(2), -scale(1));
        let fill = if tweed {
            0x2F4149
        } else {
            GetSysColor(COLOR_HIGHLIGHT)
        };
        rounded(dc, band, scale(10), fill, fill);
        let marker = RECT {
            left: rect.left + scale(3),
            right: rect.left + scale(6),
            top: rect.top + scale(6),
            bottom: rect.bottom - scale(6),
        };
        SetDCBrushColor(dc, if tweed { 0x75A3B9 } else { fg });
        FillRect(dc, &marker, GetStockObject(DC_BRUSH) as HBRUSH);
    }
    SetBkMode(dc, TRANSPARENT as i32);
    SelectObject(dc, FONT.get());
    SetTextColor(dc, fg);
    let cell = scale(32);
    if tweed {
        SetTextColor(dc, if row.favorite { 0x70B2D8 } else { 0x809BA9 });
    }
    rect.left += scale(2);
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
    SelectObject(dc, SMALL.get());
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
        SetTextColor(
            dc,
            if tweed {
                0x809BA9
            } else if selected {
                fg
            } else {
                GetSysColor(COLOR_GRAYTEXT)
            },
        );
        DrawTextW(
            dc,
            wide(&row.protocol).as_ptr(),
            -1,
            &mut detail,
            flags | DT_END_ELLIPSIS,
        );
    }
    SelectObject(dc, FONT.get());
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
    server_label(dc, rect, &row.label, GetDpiForWindow(item.hwndItem) as i32);
    if item.itemState & ODS_FOCUS != 0 {
        DrawFocusRect(dc, &item.rcItem);
    }
    RestoreDC(dc, saved);
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_DRAWITEM if wp == 14 => {
            let item = &*(lp as *const DRAWITEMSTRUCT);
            let dc = item.hDC;
            let saved = SaveDC(dc);
            let tweed = !PAPER.get().is_null();
            let brush = if tweed { PAPER.get() } else { GetSysColorBrush(COLOR_BTNFACE) };
            FillRect(dc, &item.rcItem, brush);
            SelectObject(dc, SMALL.get());
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, if tweed { 0x90AAB6 } else { GetSysColor(COLOR_BTNTEXT) });
            let mut buf = vec![0; GetWindowTextLengthW(item.hwndItem) as usize + 1];
            let n = GetWindowTextW(item.hwndItem, buf.as_mut_ptr(), buf.len() as i32);
            server_label(dc, item.rcItem, &String::from_utf16_lossy(&buf[..n as usize]), GetDpiForWindow(hwnd) as i32);
            RestoreDC(dc, saved);
            return 1;
        }
        WM_DRAWITEM if matches!(wp, 3 | 5..=7 | 11 | 12 | 16 | 20..=22) && !PAPER.get().is_null() => {
            draw_control(wp, &*(lp as *const DRAWITEMSTRUCT));
            return 1;
        }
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
                SMALL.replace(null_mut()),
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
            let dc = wp as HDC;
            FillRect(dc, &r, PAPER.get());
            let saved = SaveDC(dc);
            let px = |n: i32| n * GetDpiForWindow(hwnd) as i32 / 96;
            let search = RECT { left: px(16), top: px(60), right: px(444), bottom: px(96) };
            rounded(dc, search, px(16), SURFACE, 0x6C9DB9);
            SetDCPenColor(dc, 0x90AAB6);
            Ellipse(dc, px(27), px(71), px(38), px(82));
            MoveToEx(dc, px(36), px(80), null_mut());
            LineTo(dc, px(41), px(85));
            RestoreDC(dc, saved);
            return 1;
        }
        WM_CTLCOLORLISTBOX if lp as HWND == GetDlgItem(hwnd, 8) && !PAPER.get().is_null() => {
            SetBkColor(wp as HDC, BACKGROUND);
            return PAPER.get() as isize;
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
                17 | 18 | 9 => 0x90AAB6,
                15 if !ONLINE.get() => 0x90AAB6,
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
                (20..=22, 0) if !PAPER.get().is_null() => {
                    SORT.set((id - 20) as usize);
                    for button in 20..=22 {
                        InvalidateRect(GetDlgItem(hwnd, button), null(), 0);
                    }
                    super::action(2, id - 20, "");
                }
                (3, 0) if !PAPER.get().is_null() => {
                    HIDE_FAILED.set(!HIDE_FAILED.get());
                    InvalidateRect(from, null(), 0);
                    super::action(3, i32::from(HIDE_FAILED.get()), "");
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
        // Hide the generic application icon beside the title in Tweed.
        let ex_style = if tweed { WS_EX_DLGMODALFRAME } else { 0 };
        let hwnd = CreateWindowExW(
            ex_style,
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
        AdjustWindowRectEx(&mut r, style, 0, ex_style);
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
            // Older Windows versions ignore unsupported caption colors.
            for (attribute, value) in [
                (DWMWA_USE_IMMERSIVE_DARK_MODE, 1u32),
                (DWMWA_CAPTION_COLOR, BACKGROUND),
                (DWMWA_TEXT_COLOR, TEXT),
                (DWMWA_BORDER_COLOR, 0x394C54),
            ] {
                DwmSetWindowAttribute(
                    hwnd,
                    attribute as u32,
                    std::ptr::addr_of!(value).cast(),
                    std::mem::size_of_val(&value) as u32,
                );
            }
        }
        let family = if tweed {
            super::super::tweed_win::text_family()
        } else {
            w!("Segoe UI")
        };
        let font = |size, weight| {
            CreateFontW(
                -scale(size),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                family,
            )
        };
        FONT.set(font(15, 400));
        SMALL.set(font(13, 400));
        BRAND.set(font(20, 700));
        ONLINE.set(false);
        FAVORITES.set(false);
        let add = |id: usize, class, title: &str, flags: u32, x, y, width, height| {
            let flags = match (tweed, id) {
                (true, 3 | 5..=7 | 11 | 12 | 20..=22) => BS_OWNERDRAW as u32,
                (true, 16) => SS_OWNERDRAW,
                (true, 8) => flags & !WS_BORDER,
                _ => flags,
            };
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
                SetWindowTheme(child, w!("DarkMode_Explorer"), null());
            }
            let face = if matches!(id, 9 | 14 | 15 | 17 | 18) {
                SMALL.get()
            } else {
                FONT.get()
            };
            SendMessageW(child, WM_SETFONT, face as usize, 1);
            child
        };
        let brand = add(13, w!("STATIC"), "mihomo-lite", 0, 52, 6, 320, 26);
        SendMessageW(brand, WM_SETFONT, BRAND.get() as usize, 1);
        add(14, w!("STATIC"), "", SS_OWNERDRAW, 52, 32, 338, 23);
        add(15, w!("STATIC"), "", 0, 401, 19, 43, 23);
        add(16, w!("STATIC"), "●", 0, 17, 15, 26, 26);
        add(17, w!("STATIC"), "СЕРВЕР", 0, 50, 187, 190, 20);
        add(18, w!("STATIC"), "ЗАДЕРЖКА", 2, 290, 187, 105, 20);
        for id in [11, 12] {
            add(
                id,
                w!("BUTTON"),
                "",
                (BS_AUTORADIOBUTTON | BS_PUSHLIKE) as u32,
                16 + (id as i32 - 11) * 156,
                145,
                156,
                32,
            );
        }
        let edit = add(
            1,
            w!("EDIT"),
            "",
            ES_AUTOHSCROLL as u32 | if tweed { 0 } else { WS_BORDER },
            if tweed { 47 } else { 16 },
            if tweed { 69 } else { 63 },
            if tweed { 385 } else { 428 },
            if tweed { 21 } else { 28 },
        );
        SendMessageW(
            edit,
            EM_SETCUEBANNER,
            1,
            w!("Поиск сервера или страны") as isize,
        );
        if tweed {
            SORT.set(0);
            HIDE_FAILED.set(true);
            add(20, w!("BUTTON"), "Задержка", 0, 16, 105, 80, 30);
            add(21, w!("BUTTON"), "А–Я", 0, 99, 105, 47, 30);
            add(22, w!("BUTTON"), "★ Сначала", 0, 149, 105, 89, 30);
            add(3, w!("BUTTON"), "Скрыть недоступные", 0, 252, 104, 192, 32);
        } else {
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
        }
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
        add(9, w!("STATIC"), "", 0x4080, 16, 526, 428, 24);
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
pub(super) fn progress(status: &str) {
    let hwnd = HANDLE.get();
    if !hwnd.is_null() {
        unsafe {
            SetWindowTextW(GetDlgItem(hwnd, 9), wide(status).as_ptr());
        }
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
        let tweed = !PAPER.get().is_null();
        ONLINE.set(view.on);
        FAVORITES.set(view.favorites_only);
        caption(9, &view.status);
        caption(14, &view.current);
        InvalidateRect(GetDlgItem(hwnd, 14), null(), 0);
        caption(15, if view.on { "ON" } else { "OFF" });
        caption(16, if view.on { "●" } else { "○" });
        caption(11, &format!("Все серверы   {}", view.total));
        caption(12, &format!("Избранное   {}", view.stars));
        for id in [11, 12] {
            if tweed {
                InvalidateRect(GetDlgItem(hwnd, id), null(), 0);
                continue;
            }
            SendMessageW(
                GetDlgItem(hwnd, id),
                BM_SETCHECK,
                ((id == 12) == view.favorites_only) as usize,
                0,
            );
        }
        if tweed {
            InvalidateRect(GetDlgItem(hwnd, 16), null(), 0);
            caption(5, &view.choose);
        } else {
            caption(5, &view.choose.replace('&', "&&"));
        }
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
