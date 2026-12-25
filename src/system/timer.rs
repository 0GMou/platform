//! The clock of an exam, in a small window that stays above the others, even with a program in full
//! screen. It can be dragged, and it never takes the keyboard from what the learner is using.

use std::cell::RefCell;
use std::sync::Mutex;
use std::{mem, ptr};

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    CreateSolidBrush, DEFAULT_CHARSET, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, FW_SEMIBOLD, FillRect, FrameRect, InvalidateRect,
    MONITOR_DEFAULTTONULL, MonitorFromPoint, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, GetWindowRect, HTCAPTION, HWND_TOPMOST, IDC_SIZEALL, LoadCursorW, MSG,
    PostQuitMessage, RegisterClassW, SM_CXSCREEN, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SetTimer, SetWindowPos, ShowWindow, WM_CLOSE, WM_DESTROY,
    WM_DPICHANGED, WM_NCHITTEST, WM_NCRBUTTONUP, WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_sys::w;

use super::Clock;

/// Size at 96 points per inch, and distance to the edges of the screen.
const WIDTH: i32 = 148;
const HEIGHT: i32 = 48;
const MARGIN: i32 = 16;
const DIGITS: i32 = 28;
/// How often it looks at the time, in milliseconds.
const TICK: u32 = 200;
/// Seconds before the end in which it changes its color.
const HURRY: i64 = 5 * 60;

// The colors of the interface, with the order that Windows uses: blue, green, red.
const BACKGROUND: COLORREF = 0x0d0d0d;
const TEXT: COLORREF = 0xf2f2f2;
const EDGE: COLORREF = 0x4a4a4a;
const ACCENT: COLORREF = 0x2d2de0;

struct Shown {
    clock: Clock,
    left: i64,
}

thread_local! {
    /// Each clock has its own thread.
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

/// Where the learner left the last one.
static CORNER: Mutex<Option<(i32, i32)>> = Mutex::new(None);

pub fn show(title: &str, clock: Clock) {
    let Some(left) = clock() else { return };
    SHOWN.set(Some(Shown { clock, left }));
    let class = w!("ExamTimer");
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    // SAFETY: the window belongs to this thread, which attends to it until it is destroyed, and every
    // pointer is to a value that lives until its call ends.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(ptr::null());
        let mut kind: WNDCLASSW = mem::zeroed();
        kind.lpfnWndProc = Some(attend);
        kind.hInstance = instance;
        kind.hCursor = LoadCursorW(ptr::null_mut(), IDC_SIZEALL);
        kind.lpszClassName = class;
        // The second time it already exists.
        RegisterClassW(&kind);
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            WIDTH,
            HEIGHT,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        );
        if window.is_null() {
            return;
        }
        place(window);
        ShowWindow(window, SW_SHOWNOACTIVATE);
        SetTimer(window, 1, TICK, None);
        let mut message: MSG = mem::zeroed();
        while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}

/// Puts it where the last one was, or in a corner of the main screen.
unsafe fn place(window: HWND) {
    // SAFETY: the window exists.
    unsafe {
        let scale = |size: i32| size * GetDpiForWindow(window) as i32 / 96;
        let (width, height) = (scale(WIDTH), scale(HEIGHT));
        let corner = CORNER.lock().unwrap().filter(|(x, y)| {
            // That screen may not be there anymore.
            let center = POINT {
                x: x + width / 2,
                y: y + height / 2,
            };
            !MonitorFromPoint(center, MONITOR_DEFAULTTONULL).is_null()
        });
        let own = (
            GetSystemMetrics(SM_CXSCREEN) - width - scale(MARGIN),
            scale(MARGIN),
        );
        let (x, y) = corner.unwrap_or(own);
        SetWindowPos(window, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE);
    }
}

unsafe extern "system" fn attend(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
) -> LRESULT {
    // SAFETY: Windows calls it from the thread of the window, with the values of each message.
    unsafe {
        match message {
            WM_TIMER => tick(window),
            WM_PAINT => paint(window),
            // All of it is good to drag it, and it has no menu.
            WM_NCHITTEST => return HTCAPTION as LRESULT,
            WM_NCRBUTTONUP | WM_CLOSE => {}
            WM_DPICHANGED => {
                let area = &*(second as *const RECT);
                let (width, height) = (area.right - area.left, area.bottom - area.top);
                let flags = SWP_NOACTIVATE | SWP_NOZORDER;
                SetWindowPos(
                    window,
                    ptr::null_mut(),
                    area.left,
                    area.top,
                    width,
                    height,
                    flags,
                );
                InvalidateRect(window, ptr::null(), 0);
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(window, message, first, second),
        }
    }
    0
}

unsafe fn tick(window: HWND) {
    let (now, before) = SHOWN.with_borrow_mut(|shown| {
        let Some(shown) = shown else {
            return (None, 0);
        };
        let now = (shown.clock)();
        let before = shown.left;
        shown.left = now.unwrap_or(before);
        (now, before)
    });
    // SAFETY: the window exists, as this is one of its messages.
    unsafe {
        let mut area: RECT = mem::zeroed();
        GetWindowRect(window, &mut area);
        *CORNER.lock().unwrap() = Some((area.left, area.top));
        let Some(now) = now else {
            DestroyWindow(window);
            return;
        };
        if now != before {
            InvalidateRect(window, ptr::null(), 0);
            // Another window could have been put above since.
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, flags);
        }
    }
}

/// It is drawn aside and shown at once, so that it is never seen without the time.
unsafe fn paint(window: HWND) {
    let left = SHOWN.with_borrow(|shown| shown.as_ref().map_or(0, |shown| shown.left));
    let (hours, minutes, seconds) = (left / 3600, left / 60 % 60, left % 60);
    let text = format!("{hours}:{minutes:02}:{seconds:02}");
    let mut text: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: the window exists, and what is created here is deleted before leaving.
    unsafe {
        let dots = GetDpiForWindow(window) as i32;
        let mut order: PAINTSTRUCT = mem::zeroed();
        let screen = BeginPaint(window, &mut order);
        let mut area: RECT = mem::zeroed();
        GetWindowRect(window, &mut area);
        area.right -= mem::take(&mut area.left);
        area.bottom -= mem::take(&mut area.top);
        let (width, height) = (area.right, area.bottom);
        let canvas = CreateCompatibleDC(screen);
        let sheet = CreateCompatibleBitmap(screen, width, height);
        let blank = SelectObject(canvas, sheet);
        let is_late = left <= HURRY;
        let (inside, edge) = match is_late {
            true => (ACCENT, ACCENT),
            false => (BACKGROUND, EDGE),
        };
        for (color, draw) in [(inside, FillRect as Draw), (edge, FrameRect as Draw)] {
            let brush = CreateSolidBrush(color);
            draw(canvas, &area, brush);
            DeleteObject(brush);
        }
        let font = CreateFontW(
            -DIGITS * dots / 96,
            0,
            0,
            0,
            FW_SEMIBOLD as i32,
            0,
            0,
            0,
            u32::from(DEFAULT_CHARSET),
            0,
            0,
            u32::from(CLEARTYPE_QUALITY),
            0,
            w!("Bahnschrift"),
        );
        let previous = SelectObject(canvas, font);
        SetBkMode(canvas, TRANSPARENT as i32);
        SetTextColor(canvas, TEXT);
        let flags = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
        DrawTextW(
            canvas,
            text.as_mut_ptr(),
            text.len() as i32,
            &mut area,
            flags,
        );
        BitBlt(screen, 0, 0, width, height, canvas, 0, 0, SRCCOPY);
        SelectObject(canvas, previous);
        DeleteObject(font);
        SelectObject(canvas, blank);
        DeleteObject(sheet);
        DeleteDC(canvas);
        EndPaint(window, &order);
    }
}

type Draw = unsafe extern "system" fn(
    windows_sys::Win32::Graphics::Gdi::HDC,
    *const RECT,
    windows_sys::Win32::Graphics::Gdi::HBRUSH,
) -> i32;
