use super::{rgb, text_family, toast};
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, SystemServices::SS_NOPREFIX},
        UI::{
            Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::SetFocus,
            WindowsAndMessaging::*,
        },
    },
};

// An empty standard dialog template followed by zero menu, class and title words.
#[repr(C, align(4))]
struct Template {
    header: DLGTEMPLATE,
    strings: [u16; 3],
}

struct Prompt {
    critical: bool,
    message: Vec<u16>,
    fonts: [HFONT; 3],
    scale: f64,
}

pub(in crate::tray::native) fn confirm(critical: bool, message: &str) -> Option<bool> {
    // The modal loop and its child controls finish before the stack data is released.
    unsafe {
        let template = Template {
            header: DLGTEMPLATE {
                style: WS_POPUP | WS_CLIPCHILDREN | DS_CENTER as u32,
                dwExtendedStyle: WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                cdit: 0,
                x: 0,
                y: 0,
                cx: 220,
                cy: 110,
            },
            strings: [0; 3],
        };
        let mut prompt = Prompt {
            critical,
            message: message.encode_utf16().chain([0]).collect(),
            fonts: [null_mut(); 3],
            scale: 1.,
        };
        let result = DialogBoxIndirectParamW(
            GetModuleHandleW(null()),
            &template.header,
            null_mut(),
            Some(procedure),
            &mut prompt as *mut Prompt as LPARAM,
        );
        for font in prompt.fonts {
            if !font.is_null() {
                DeleteObject(font);
            }
        }
        match result {
            -1 | 0 => None,
            id => Some(id == IDYES as isize),
        }
    }
}

impl Prompt {
    fn px(&self, n: i32) -> i32 {
        (n as f64 * self.scale).round() as i32
    }

    unsafe fn init(&mut self, hwnd: HWND) {
        self.scale = GetDpiForWindow(hwnd).max(96) as f64 / 96.;
        let scale = self.scale;
        let p = |n: i32| (n as f64 * scale).round() as i32;
        let mut rect = zeroed();
        GetWindowRect(hwnd, &mut rect);
        let (width, height) = (p(394), p(218));
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            (rect.left + rect.right - width) / 2,
            (rect.top + rect.bottom - height) / 2,
            width,
            height,
            SWP_NOACTIVATE,
        );
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, p(30), p(30));
        if !region.is_null() && SetWindowRgn(hwnd, region, 0) == 0 {
            DeleteObject(region);
        }
        SetWindowTextW(hwnd, w!("mihomo-lite"));
        let face = |size, weight| {
            CreateFontW(
                -p(size),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as _,
                0,
                0,
                CLEARTYPE_QUALITY as _,
                0,
                text_family(),
            )
        };
        self.fonts = [face(20, 700), face(17, 700), face(14, 500)];
    }

    unsafe fn add_controls(&self, hwnd: HWND) {
        let p = |n| self.px(n);
        let heading = if self.critical {
            w!("Не удалось запустить mihomo")
        } else {
            w!("Доступна новая версия")
        };
        let cancel = if self.critical {
            w!("Закрыть")
        } else {
            w!("Позже")
        };
        let accept = if self.critical {
            w!("Повторить")
        } else {
            w!("Обновить")
        };
        for (id, text, x, y, width, height, font) in [
            (101, w!("mihomo-lite"), 51, 18, 312, 29, 0),
            (102, heading, 22, 60, 350, 26, 1),
            (103, self.message.as_ptr(), 22, 93, 350, 62, 2),
            (IDCANCEL, cancel, 144, 164, 110, 35, 2),
            (IDYES, accept, 264, 164, 110, 35, 2),
        ] {
            let (class, style) = if id == IDCANCEL || id == IDYES {
                (w!("BUTTON"), WS_TABSTOP | BS_OWNERDRAW as u32)
            } else {
                (w!("STATIC"), SS_NOPREFIX)
            };
            let child = CreateWindowExW(
                0,
                class,
                text,
                WS_CHILD | WS_VISIBLE | style,
                p(x),
                p(y),
                p(width),
                p(height),
                hwnd,
                id as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            if child.is_null() {
                EndDialog(hwnd, -1);
                return;
            }
            SendMessageW(child, WM_SETFONT, self.fonts[font] as WPARAM, 0);
        }
        SendMessageW(hwnd, DM_SETDEFID, IDCANCEL as _, 0);
        SetFocus(GetDlgItem(hwnd, IDCANCEL));
    }

    unsafe fn button(&self, item: &DRAWITEMSTRUCT) {
        let dc = item.hDC;
        let saved = SaveDC(dc);
        let primary = item.CtlID == IDYES as u32;
        let mut rect = item.rcItem;
        SelectObject(dc, GetStockObject(NULL_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SetDCBrushColor(dc, rgb(0x26241E));
        FillRect(dc, &rect, GetStockObject(DC_BRUSH));
        let pressed = item.itemState & ODS_SELECTED != 0;
        SetDCBrushColor(
            dc,
            rgb(if pressed {
                0x9E9178
            } else if primary {
                0xDEC59B
            } else {
                0x403B2E
            }),
        );
        RoundRect(dc, 0, 0, rect.right, rect.bottom, self.px(16), self.px(16));
        SelectObject(dc, self.fonts[2]);
        SetBkMode(dc, TRANSPARENT as _);
        SetTextColor(
            dc,
            rgb(if primary || pressed {
                0x26241E
            } else {
                0xEEE0BF
            }),
        );
        let mut text = [0; 32];
        let count = GetWindowTextW(item.hwndItem, text.as_mut_ptr(), 32);
        DrawTextW(
            dc,
            text.as_ptr(),
            count,
            &mut rect,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER,
        );
        if item.itemState & ODS_FOCUS != 0 {
            InflateRect(&mut rect, -self.px(5), -self.px(5));
            DrawFocusRect(dc, &rect);
        }
        RestoreDC(dc, saved);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if msg == WM_INITDIALOG {
        (*(lp as *mut Prompt)).init(hwnd);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp);
        (*(lp as *const Prompt)).add_controls(hwnd);
        return 0;
    }
    let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Prompt;
    if data.is_null() {
        return 0;
    }
    match msg {
        WM_CLOSE => {
            EndDialog(hwnd, IDCANCEL as _);
        }
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            if id != IDYES && id != IDCANCEL {
                return 0;
            }
            EndDialog(hwnd, id as _);
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORDLG => {
            let dc = wp as HDC;
            let ink = match GetDlgCtrlID(lp as HWND) {
                101 => 0xDEC59B,
                102 => 0xEEE0BF,
                _ => 0xCFC2A6,
            };
            SetTextColor(dc, rgb(ink));
            SetBkColor(dc, rgb(0x26241E));
            SetDCBrushColor(dc, rgb(0x26241E));
            return GetStockObject(DC_BRUSH) as isize;
        }
        WM_DRAWITEM => (*data).button(&*(lp as *const DRAWITEMSTRUCT)),
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r = zeroed();
            GetClientRect(hwnd, &mut r);
            let prompt = &*data;
            SelectObject(dc, GetStockObject(NULL_PEN));
            SelectObject(dc, GetStockObject(DC_BRUSH));
            for (inset, c) in [(0, 0x7A6950), (1, 0x26241E)] {
                SetDCBrushColor(dc, rgb(c));
                let d = prompt.px(30 - 2 * inset);
                let b = prompt.px(inset);
                RoundRect(dc, b, b, r.right - b + 1, r.bottom - b + 1, d, d);
            }
            let lamp = if prompt.critical { 0xB44E39 } else { 0xCC9547 };
            toast::draw_lamp(dc, prompt.px(31), prompt.scale, lamp, true);
            EndPaint(hwnd, &ps);
        }
        _ => return 0,
    }
    1
}
