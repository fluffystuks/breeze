use super::{input, Input, Toast};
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
        WM_LBUTTONDOWN=>input(Input::Close),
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

unsafe fn render(hwnd: HWND, t: &Toast, dpi: u32) -> (HBITMAP, i32, i32) {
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
    let brand = face(w!("Georgia"), 17, 700, 1);
    let old = SelectObject(dc, brand);
    let mut family = [0u16; 64];
    GetTextFaceW(dc, 64, family.as_mut_ptr());
    SelectObject(dc, old);
    let brand = if String::from_utf16_lossy(&family).starts_with("Georgia") {
        brand
    } else {
        DeleteObject(brand);
        face(w!("Times New Roman"), 17, 700, 1)
    };
    let main = face(w!("Segoe UI"), 15, 500, 0);
    let small = face(w!("Segoe UI"), 12, 400, 0);
    let mono = face(w!("Consolas"), 11, 400, 0);
    let (lamp, ink) = t.colors();
    let mut lines = rows(dc, "mihomo-lite", brand, -0.7 * scale, 0xDEC59B, px(231));
    lines.extend(rows(dc, t.title, main, -0.2 * scale, 0xEEE0BF, px(231)));
    lines.extend(rows(dc, &t.detail, small, 0., 0xB6AA90, px(231)));
    let status = rows(dc, t.status, mono, scale, ink, px(44));
    let block = lines.iter().map(|r| r.height + px(3)).sum::<i32>() - px(3);
    let (width, height) = (px(350), px(84).max(block + px(30)));
    let image = CreateCompatibleBitmap(screen, width, height);
    let previous = SelectObject(dc, image);
    let pen = SelectObject(dc, GetStockObject(NULL_PEN));
    let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
    SetDCBrushColor(dc, rgb(0x7A6950));
    RoundRect(dc, 0, 0, width + 1, height + 1, px(12), px(12));
    let b = px(1);
    SetDCBrushColor(dc, rgb(0x26241E));
    RoundRect(dc, b, b, width + 1 - b, height + 1 - b, px(10), px(10));
    let cy = height / 2;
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
    SelectObject(dc, brush);
    SelectObject(dc, pen);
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
    let mut y = (height - block) / 2;
    for r in &lines {
        paint(r, px(58), y);
        y += r.height + px(3);
    }
    if let Some(r) = status.first() {
        paint(r, px(333) - r.width, cy - r.height / 2);
    }
    SelectObject(dc, previous);
    DeleteDC(dc);
    ReleaseDC(hwnd, screen);
    for f in [brand, main, small, mono] {
        DeleteObject(f);
    }
    (image, width, height)
}

pub(super) fn show(t: &Toast) {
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
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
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
        let (image, w, h) = render(hwnd, t, dpi);
        let old = IMAGE.replace(image);
        if !old.is_null() {
            DeleteObject(old);
        }
        let margin = (20 * dpi as i32 + 48) / 96;
        let x = work.right - w - margin;
        let y = work.bottom - h - margin;
        let d = (12 * dpi as i32 + 48) / 96;
        let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, d, d);
        if SetWindowRgn(hwnd, region, 0) == 0 {
            DeleteObject(region);
        }
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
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
