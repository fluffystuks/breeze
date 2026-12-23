use super::super::appearance::tweed;
use super::{input, Frame, Input, Toast};
use std::{
    cell::Cell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
};

thread_local! {
    static ORIGIN:Cell<(i32,i32,u32,i32)>=const {Cell::new((0,0,96,0))};
    static ACTION: Cell<Option<(RECT, Input)>> = const { Cell::new(None) };
    static LAMP:Cell<u32>=const {Cell::new(0)};
    static WINDOW:Cell<HWND>=const {Cell::new(null_mut())};
    static IMAGE:Cell<HBITMAP>=const {Cell::new(null_mut())};
    static INSIDE:Cell<bool>=const {Cell::new(false)};
}
const CLASS: *const u16 = w!("MihomoLiteTweed");
fn rgb(n: u32) -> u32 {
    n.swap_bytes() >> 8
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE=>return MA_NOACTIVATE as _,
        WM_LBUTTONDOWN => {
            let pt = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
            if let Some((_, action)) = ACTION.get().filter(|(rect, _)| PtInRect(rect, pt) != 0) {
                input(action);
            } else {
                input(Input::Close);
            }
        }
        WM_MOUSEMOVE=>track(hwnd),
        0x02A3 /* WM_MOUSELEAVE */=>leave(),
        WM_ERASEBKGND=>return 1,
        WM_PAINT=>{
            let mut ps:PAINTSTRUCT=zeroed();
            let dc=BeginPaint(hwnd,&mut ps);
            let bitmap=IMAGE.get();
            if !bitmap.is_null(){
                let src=CreateCompatibleDC(dc);
                let old=SelectObject(src,bitmap);
                let r=ps.rcPaint;
                BitBlt(dc,r.left,r.top,r.right-r.left,r.bottom-r.top,src,r.left,r.top,SRCCOPY);
                SelectObject(src,old);
                DeleteDC(src);
            }
            EndPaint(hwnd,&ps);
        }
        _=>return DefWindowProcW(hwnd,msg,wp,lp)
    }
    0
}

unsafe fn track(hwnd: HWND) {
    if INSIDE.get() {
        return;
    }
    let mut request = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    if TrackMouseEvent(&mut request) != 0 {
        INSIDE.set(true);
        input(Input::Enter);
    }
}
fn leave() {
    if INSIDE.replace(false) {
        input(Input::Leave);
    }
}

struct Row {
    text: Vec<u16>,
    widths: Vec<i32>,
    font: HFONT,
    ink: u32,
    height: i32,
    width: i32,
}

// Measure and paint with the same per-glyph advances, including fractional tracking.
unsafe fn rows(dc: HDC, text: &str, font: HFONT, spacing: f64, ink: u32, max: i32) -> Vec<Row> {
    let old = SelectObject(dc, font);
    let mut result = Vec::new();
    let data: Vec<_> = text.encode_utf16().collect();
    let mut remaining = &data[..];
    while !remaining.is_empty() {
        let mut size: SIZE = zeroed();
        let mut positions = vec![0; remaining.len()];
        if GetTextExtentExPointW(
            dc,
            remaining.as_ptr(),
            remaining.len() as i32,
            i32::MAX,
            null_mut(),
            positions.as_mut_ptr(),
            &mut size,
        ) == 0
        {
            break;
        }
        for (i, p) in positions.iter_mut().enumerate() {
            *p += (spacing * i as f64).round() as i32;
        }
        let mut end = positions.iter().take_while(|x| **x <= max).count().max(1);
        if end < remaining.len() {
            if let Some(i) = remaining[..end].iter().rposition(|c| *c == 32) {
                end = i.max(1)
            }
            if (0xD800..=0xDBFF).contains(&remaining[end - 1]) {
                end += 1;
            }
        }
        positions.truncate(end);
        let width = positions[end - 1];
        for i in (1..end).rev() {
            positions[i] -= positions[i - 1];
        }
        result.push(Row {
            text: remaining[..end].to_vec(),
            widths: positions,
            font,
            ink,
            height: size.cy,
            width,
        });
        remaining = &remaining[end..];
        while remaining.first() == Some(&32) {
            remaining = &remaining[1..];
        }
    }
    SelectObject(dc, old);
    result
}

pub(crate) unsafe fn draw_lamp(dc: HDC, cy: i32, scale: f64, lamp: u32, tweed: bool) {
    let px = |n: i32| (n as f64 * scale).round() as i32;
    if !tweed {
        SetDCBrushColor(dc, rgb(lamp));
        let y = cy - px(13) / 2;
        Ellipse(dc, px(16), y, px(29) + 1, y + px(13) + 1);
        return;
    }
    let highlight = (0..3)
        .map(|i| ((((lamp >> (8 * i)) & 255) * 66 + 255 * 34) / 100) << (8 * i))
        .sum::<u32>();
    for (x, y, d, c) in [
        (17, -13, 26, 0x918775),
        (19, -11, 22, 0x161710),
        (22, -8, 16, lamp),
        (25, -5, 5, highlight),
    ] {
        SetDCBrushColor(dc, rgb(c));
        Ellipse(dc, px(x), cy + px(y), px(x + d) + 1, cy + px(y + d) + 1);
    }
}

unsafe fn render(hwnd: HWND, t: &Toast, dpi: u32, lamp: u32) -> (HBITMAP, i32, i32) {
    let scale = dpi as f64 / 96.;
    let px = |n: i32| (n as f64 * scale).round() as i32;
    let screen = GetDC(hwnd);
    let dc = CreateCompatibleDC(screen);
    let face = |name, size, weight, italic| {
        CreateFontW(
            -px(size),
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
    let family = if tweed() {
        super::super::tweed_win::text_family()
    } else {
        w!("Segoe UI")
    };
    let brand = if tweed() {
        face(family, 17, 700, 0)
    } else {
        face(family, 12, 600, 0)
    };
    let main = face(family, if tweed() { 15 } else { 14 }, 500, 0);
    let small = face(family, 12, if tweed() { 500 } else { 400 }, 0);
    let mono = face(w!("Consolas"), 11, 400, 0);
    let (_, ink) = t.colors();
    let (bg, border, primary, secondary) = if tweed() {
        (0x26241E, 0x7A6950, 0xEEE0BF, 0xB6AA90)
    } else if super::super::icon::light(w!("AppsUseLightTheme")) {
        (0xF7F6F3, 0xD9D7D2, 0x292A28, 0x74726E)
    } else {
        (0x252526, 0x434345, 0xF2F1ED, 0xA8A8A9)
    };
    let max = px(if tweed() { 231 } else { 292 });
    let tracking = if tweed() { scale } else { 0. };
    let mut lines = rows(
        dc,
        "mihomo-lite",
        brand,
        -0.7 * tracking,
        if tweed() { 0xDEC59B } else { primary },
        max,
    );
    lines.extend(rows(dc, t.title, main, -0.2 * tracking, primary, max));
    lines.extend(rows(dc, &t.detail, small, 0., secondary, max));
    let status = if tweed() {
        rows(dc, t.status, mono, scale, ink, px(44))
    } else {
        vec![]
    };
    let diameter = 30;
    let block = lines.iter().map(|r| r.height + px(3)).sum::<i32>() - px(3);
    let (width, body) = (
        px(350),
        px(if tweed() { 84 } else { 82 }).max(block + px(if tweed() { 30 } else { 28 })),
    );
    let buttons = match &t.action {
        Some(super::Action::Upgrade) => Some(("Попозже", "Обновить сейчас", Input::Upgrade)),
        Some(super::Action::Switch(request)) => Some(("Отмена", "Переключить", Input::Switch(request.target))),
        None => None,
    };
    let height = body + if buttons.is_some() { px(44) } else { 0 };
    ACTION.set(None);
    let image = CreateCompatibleBitmap(screen, width, height);
    let previous = SelectObject(dc, image);
    let pen = SelectObject(dc, GetStockObject(NULL_PEN));
    let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
    SetDCBrushColor(dc, rgb(border));
    RoundRect(dc, 0, 0, width + 1, height + 1, px(diameter), px(diameter));
    let b = px(1);
    SetDCBrushColor(dc, rgb(bg));
    RoundRect(
        dc,
        b,
        b,
        width + 1 - b,
        height + 1 - b,
        px(diameter - 2),
        px(diameter - 2),
    );
    let cy = body / 2;
    draw_lamp(dc, cy, scale, lamp, tweed());

    SetBkMode(dc, TRANSPARENT as _);
    let paint = |r: &Row, x, y| {
        let old = SelectObject(dc, r.font);
        SetTextColor(dc, rgb(r.ink));
        ExtTextOutW(
            dc,
            x,
            y,
            0,
            null(),
            r.text.as_ptr(),
            r.text.len() as u32,
            r.widths.as_ptr(),
        );
        SelectObject(dc, old);
    };
    let mut y = (body - block) / 2;
    for r in &lines {
        paint(r, px(if tweed() { 58 } else { 42 }), y);
        y += r.height + px(3);
    }
    if let Some(r) = status.first() {
        paint(r, px(333) - r.width, cy - r.height / 2);
    }
    if let Some((cancel, confirm, action)) = buttons {
        for (left, right, label, fill, ink) in [
            (16, 130, cancel, border, primary),
            (140, 334, confirm, 0x426837, 0xFFFFFF),
        ] {
            let rect = RECT {
                left: px(left), right: px(right), top: body, bottom: body + px(30),
            };
            if left == 140 {
                ACTION.set(Some((rect, action)));
            }
            SetDCBrushColor(dc, rgb(fill));
            RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, px(14), px(14));
            for row in rows(dc, label, main, 0., ink, rect.right - rect.left) {
                paint(&row, (rect.left + rect.right - row.width) / 2,
                    (rect.top + rect.bottom - row.height) / 2);
            }
        }
    }
    SelectObject(dc, brush);
    SelectObject(dc, pen);
    SelectObject(dc, previous);
    DeleteDC(dc);
    ReleaseDC(hwnd, screen);
    for f in [brand, main, small, mono] {
        DeleteObject(f);
    }
    (image, width, height)
}

pub(super) fn show(t: &Toast, frame: Frame) {
    // All HWND and GDI resources belong to the tray event thread.
    unsafe {
        let mut hwnd = WINDOW.get();
        let mut mouse: POINT = zeroed();
        GetCursorPos(&mut mouse);
        let monitor = if hwnd.is_null() {
            MonitorFromPoint(mouse, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
        };
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as _;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        let work = info.rcWork;
        if hwnd.is_null() {
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: CLASS,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                ..zeroed()
            };
            RegisterClassW(&class);
            hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                CLASS,
                null(),
                WS_POPUP,
                work.left,
                work.top,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return;
            }
            WINDOW.set(hwnd);
        }
        let (mut dpi, mut dy) = (96, 96);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        let (image, w, h) = render(hwnd, t, dpi, frame.lamp);
        let old = IMAGE.replace(image);
        if !old.is_null() {
            DeleteObject(old);
        }
        let margin = (20 * dpi as i32 + 48) / 96;
        let x = work.right - w - margin;
        let y = work.bottom - h - margin;
        let d = (30 * dpi as i32 + 48) / 96;
        let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, d, d);
        if SetWindowRgn(hwnd, region, 0) == 0 {
            DeleteObject(region);
        }
        ORIGIN.set((x, y, dpi, ACTION.get().map_or(h, |(rect, _)| rect.top)));
        LAMP.set(frame.lamp);
        SetLayeredWindowAttributes(hwnd, 0, (frame.opacity * 255.).round() as u8, LWA_ALPHA);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y + (frame.y * dpi as f64 / 96.).round() as i32,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        InvalidateRect(hwnd, null(), 0);
        if WindowFromPoint(mouse) == hwnd {
            track(hwnd)
        } else {
            leave()
        }
    }
}
pub(super) fn hide() {
    unsafe {
        let hwnd = WINDOW.replace(null_mut());
        if !hwnd.is_null() {
            DestroyWindow(hwnd);
        }
        let image = IMAGE.replace(null_mut());
        if !image.is_null() {
            DeleteObject(image);
        }
        INSIDE.set(false);
    }
}

#[cfg(not(test))]
pub(super) fn motion_enabled() -> bool {
    let mut enabled = 0i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        ) != 0
            && enabled != 0
    }
}
pub(super) fn apply(frame: Frame) {
    unsafe {
        let hwnd = WINDOW.get();
        if hwnd.is_null() {
            return;
        }
        let (x, y, dpi, h) = ORIGIN.get();
        let scale = dpi as f64 / 96.;
        if LAMP.replace(frame.lamp) != frame.lamp {
            let dc = CreateCompatibleDC(null_mut());
            let old = SelectObject(dc, IMAGE.get());
            SelectObject(dc, GetStockObject(NULL_PEN));
            SelectObject(dc, GetStockObject(DC_BRUSH));
            draw_lamp(dc, h / 2, scale, frame.lamp, tweed());
            SelectObject(dc, old);
            DeleteDC(dc);
            let dirty = RECT {
                left: 0,
                top: 0,
                right: (45. * scale).ceil() as i32,
                bottom: h,
            };
            InvalidateRect(hwnd, &dirty, 0);
        }
        SetLayeredWindowAttributes(hwnd, 0, (frame.opacity * 255.).round() as u8, LWA_ALPHA);
        SetWindowPos(
            hwnd,
            null_mut(),
            x,
            y + (frame.y * scale).round() as i32,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}
