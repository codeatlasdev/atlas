//! Windows 11 snap layouts over the page's own maximize button. Why this shape: docs/desktop.md, "Windows: the title
//! bar and snap layouts".
//!
//! Windows shows the flyout only when the window under the pointer answers `WM_NCHITTEST` with `HTMAXBUTTON`. Over the
//! page that window is WebView2's own (a child of the main window that belongs to the browser process): it cannot be
//! subclassed and the main window's procedure is never asked. So the page reports its button ([`snap_max_rect`]) and
//! a small child window of the main window, created here and raised above WebView2, sits exactly over it:
//!
//! - it answers `HTMAXBUTTON` (through [`hit_test`]) and, on the rows of the top resize border it covers, `HTTOP`; it
//!   never paints, so the
//!   page's button shows through;
//! - it takes the mouse there, so the page sees none: hover and press go back to the page as `snap://max` events
//!   (`enter`, `leave`, `down`, `up`) for it to draw, and a release that began on the button maximizes or restores;
//! - the main window answers `WM_GETTITLEBARINFOEX` with that window's rectangle for the maximize button, which is how
//!   newer Windows 11 builds place the flyout (Windows Terminal and others do the same).
//!
//! Keyboard and screen readers keep using the page's own button; the native window only takes the mouse. Everything
//! here runs on the window's thread. Windows 10 has no flyout: nothing is created there.

use std::cell::Cell;
use std::sync::LazyLock;

use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, FindWindowExW,
    GWLP_USERDATA, GetWindowLongPtrW, GetWindowRect, HTCAPTION, HTMAXBUTTON, HTTOP, HTTRANSPARENT,
    HWND_TOP, IsZoomed, LWA_ALPHA, MSGFLT_ALLOW, RegisterClassExW, SM_CYFRAME, SW_MAXIMIZE,
    SW_RESTORE, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SendMessageW, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TITLEBARINFOEX, WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK,
    WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_NCRBUTTONDOWN,
    WM_NCRBUTTONUP, WM_SIZE, WM_WINDOWPOSCHANGED, WNDCLASSEXW, WS_CHILD, WS_CLIPSIBLINGS,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOPARENTNOTIFY, WS_EX_NOREDIRECTIONBITMAP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

use crate::snap_hit::{Frame, Hit, MaxButton, hit_test, is_windows_11};

/// What the page hears: `"enter"`, `"leave"`, `"down"` or `"up"` (`shell/maximizeRect.ts`, `maxButtonState`).
pub const EVENT: &str = "snap://max";
const CLASS: PCWSTR = w!("AtlasMaximizeButton");
/// The main window's subclass that keeps the button on top and answers `WM_GETTITLEBARINFOEX`.
const PARENT_SUBCLASS: usize = 0x4154_4d58;
/// `WM_GETTITLEBARINFOEX` (winuser.h), the message that asks where each caption button is.
const WM_GETTITLEBARINFOEX: u32 = 0x033F;
/// Index of the maximize button in `TITLEBARINFOEX::rgrect` / `rgstate` (0 title bar, 1 reserved, 2 minimize, 3 maximize).
const MAXIMIZE_SLOT: usize = 3;

/// Whether this Windows has the flyout at all. Asked once.
static SUPPORTED: LazyLock<bool> = LazyLock::new(|| {
    let mut v = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: ntdll's RtlGetVersion only fills the struct it is given, whose size field is set.
    let ok = unsafe { windows::Wdk::System::SystemServices::RtlGetVersion(&mut v) }.is_ok();
    ok && is_windows_11(v.dwBuildNumber)
});

/// The page's maximize button moved, appeared or went away (`None`: not on screen, or full screen). Rust converts it to
/// device pixels and moves the native window over it. Windows 10: nothing to do, and no error for the page to retry.
#[tauri::command]
pub async fn snap_max_rect(app: AppHandle, rect: Option<MaxButton>) -> Result<(), String> {
    if !*SUPPORTED {
        return Ok(());
    }
    let win = app.get_window("main").ok_or("no main window")?;
    let parent = win.hwnd().map_err(|e| e.to_string())?.0 as isize;
    let handle = app.clone();
    // The window procedure of a window belongs to the thread that made it: place it there.
    win.run_on_main_thread(move || place(&handle, parent, rect))
        .map_err(|e| e.to_string())
}

/// The native window's state, owned by the window itself (`GWLP_USERDATA`, freed at `WM_NCDESTROY`).
struct Sink {
    app: AppHandle,
    parent: HWND,
    button: Cell<Option<MaxButton>>,
    tracking: Cell<bool>,
    pressed: Cell<bool>,
}

fn place(app: &AppHandle, parent: isize, rect: Option<MaxButton>) {
    let parent = HWND(parent as _);
    // SAFETY: plain user32 calls on a window of this thread; `sink_of` only reads what `create` stored.
    unsafe {
        let existing = FindWindowExW(Some(parent), None, CLASS, PCWSTR::null()).ok();
        let Some(hwnd) = existing.or_else(|| rect.and_then(|_| create(app, parent))) else {
            return;
        };
        let Some(sink) = sink_of(hwnd) else { return };
        match rect.and_then(|r| r.px().map(|p| (r, p))) {
            Some((r, p)) => {
                sink.button.set(Some(r));
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOP),
                    p.left,
                    p.top,
                    p.right - p.left,
                    p.bottom - p.top,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            None => {
                sink.button.set(None);
                sink.tracking.set(false);
                sink.pressed.set(false);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
                );
            }
        }
    }
}

/// The window state of `hwnd`, if it is one of ours and alive.
///
/// # Safety
/// `hwnd` must be a window of this thread.
unsafe fn sink_of<'a>(hwnd: HWND) -> Option<&'a Sink> {
    // SAFETY: USERDATA holds the `Box<Sink>` leaked by `create`, until `WM_NCDESTROY` zeroes it.
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Sink).as_ref() }
}

/// Make the window, hidden until it has a place, and hook the main window.
///
/// # Safety
/// `parent` must be the main window, on this thread.
unsafe fn create(app: &AppHandle, parent: HWND) -> Option<HWND> {
    // SAFETY: registers a class whose procedure is below; the module handle is this executable's.
    let module = unsafe { GetModuleHandleW(None) }.ok()?;
    let instance = HINSTANCE(module.0);
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(sink_proc),
        hInstance: instance,
        lpszClassName: CLASS,
        // No cursor, no background brush: it never paints.
        ..Default::default()
    };
    // A second registration (the class survives the window) fails harmlessly with "already exists".
    // SAFETY: `class` is complete and outlives the call.
    unsafe { RegisterClassExW(&class) };
    let state = |app: &AppHandle| {
        Box::into_raw(Box::new(Sink {
            app: app.clone(),
            parent,
            button: Cell::new(None),
            tracking: Cell::new(false),
            pressed: Cell::new(false),
        }))
    };
    let make = |ex, state: *mut Sink| {
        // SAFETY: a child of the main window; `state` is read once, by `WM_NCCREATE`, which hands it to the window.
        unsafe {
            CreateWindowExW(
                ex | WS_EX_NOPARENTNOTIFY | WS_EX_NOACTIVATE,
                CLASS,
                PCWSTR::null(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                0,
                0,
                0,
                0,
                Some(parent),
                None,
                Some(instance),
                Some(state as *const _),
            )
        }
    };
    // Layered, with no bitmap of its own: the shape Windows Terminal gives the window over its content, composed as
    // nothing. A manifest that does not declare Windows 8 refuses a layered child; then the plain child still answers.
    // A failed creation that got as far as `WM_NCCREATE` frees its state at `WM_NCDESTROY`, one that did not leaks it
    // (a few bytes, once): freeing here too could free it twice.
    let hwnd = make(WS_EX_LAYERED | WS_EX_NOREDIRECTIONBITMAP, state(app))
        .and_then(|h| {
            // SAFETY: `h` was just created, layered.
            unsafe { SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA) }.map(|()| h)
        })
        .or_else(|_| make(WS_EX_NOREDIRECTIONBITMAP, state(app)))
        .ok()?;
    // SAFETY: the main window is of this thread; the subclass keeps no data of its own.
    unsafe {
        let _ = SetWindowSubclass(parent, Some(parent_proc), PARENT_SUBCLASS, 0);
        // An elevated app only gets this message from a lower-integrity sender with the filter open.
        let _ = ChangeWindowMessageFilterEx(parent, WM_GETTITLEBARINFOEX, MSGFLT_ALLOW, None);
    }
    Some(hwnd)
}

fn screen_point(lparam: LPARAM) -> POINT {
    // The low and high words are signed 16-bit screen coordinates (negative on a monitor left of or above the primary).
    POINT {
        x: i32::from(lparam.0 as i16),
        y: i32::from((lparam.0 >> 16) as i16),
    }
}

fn emit(sink: &Sink, what: &str) {
    let _ = sink.app.emit_to("main", EVENT, what);
}

unsafe extern "system" fn sink_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: every call below is on this window or its parent, from this window's own thread.
    unsafe {
        if msg == WM_NCCREATE {
            let create = lparam.0 as *const CREATESTRUCTW;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*create).lpCreateParams as isize);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let Some(sink) = sink_of(hwnd) else {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        };
        match msg {
            WM_NCHITTEST => {
                let mut p = screen_point(lparam);
                let _ = ScreenToClient(sink.parent, &mut p);
                let frame = Frame {
                    top_border: GetSystemMetricsForDpi(SM_CYFRAME, GetDpiForWindow(sink.parent)),
                    maximized: IsZoomed(sink.parent).as_bool(),
                };
                match hit_test(sink.button.get().as_ref(), (p.x, p.y), frame) {
                    Hit::MaxButton => LRESULT(HTMAXBUTTON as isize),
                    Hit::TopEdge => LRESULT(HTTOP as isize),
                    Hit::Pass => LRESULT(HTTRANSPARENT as isize),
                }
            }
            // The button's own mouse messages carry `HTMAXBUTTON`; on the border rows (`HTTOP`) the default procedure
            // does what it does for any border: the cursor, and a drag that resizes the window.
            WM_NCMOUSEMOVE if wparam.0 == HTMAXBUTTON as usize => {
                if !sink.tracking.replace(true) {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE | TME_NONCLIENT,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut track);
                    emit(sink, "enter");
                }
                LRESULT(0)
            }
            // Moving from the button onto the border rows under it ends the hover the page is drawing.
            WM_NCMOUSEMOVE => {
                if sink.tracking.replace(false) {
                    sink.pressed.set(false);
                    emit(sink, "leave");
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_NCMOUSELEAVE => {
                sink.tracking.set(false);
                sink.pressed.set(false);
                emit(sink, "leave");
                LRESULT(0)
            }
            // Handled here, not by the default procedure, which would track a caption button of the system's own metrics.
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wparam.0 == HTMAXBUTTON as usize => {
                sink.pressed.set(true);
                emit(sink, "down");
                LRESULT(0)
            }
            WM_NCLBUTTONUP if wparam.0 == HTMAXBUTTON as usize => {
                // Only a press that began on the button counts, as for every caption button.
                if sink.pressed.replace(false) {
                    let cmd = if IsZoomed(sink.parent).as_bool() {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    };
                    let _ = ShowWindow(sink.parent, cmd);
                    emit(sink, "up");
                }
                LRESULT(0)
            }
            // The secondary button is the window's: its system menu, as over the rest of the title bar.
            WM_NCRBUTTONDOWN | WM_NCRBUTTONUP => SendMessageW(
                sink.parent,
                msg,
                Some(WPARAM(HTCAPTION as usize)),
                Some(lparam),
            ),
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                // SAFETY: the box `create` leaked; USERDATA is zero now, so nothing reads it again.
                drop(Box::from_raw((sink as *const Sink).cast_mut()));
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// Keeps the button above its siblings (WebView2's host and the framework's resize child are raised on every resize)
/// and says where it is when Windows asks.
unsafe extern "system" fn parent_proc(
    parent: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    // SAFETY: the main window's own procedure chain, on its thread.
    unsafe {
        let result = DefSubclassProc(parent, msg, wparam, lparam);
        match msg {
            WM_SIZE | WM_WINDOWPOSCHANGED => {
                if let Ok(sink) = FindWindowExW(Some(parent), None, CLASS, PCWSTR::null()) {
                    let _ = SetWindowPos(
                        sink,
                        Some(HWND_TOP),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                    );
                }
            }
            WM_GETTITLEBARINFOEX => {
                let info = lparam.0 as *mut TITLEBARINFOEX;
                let sink = FindWindowExW(Some(parent), None, CLASS, PCWSTR::null()).ok();
                let mut rect = RECT::default();
                if let (Some(info), Some(sink)) = (info.as_mut(), sink)
                    && info.cbSize as usize >= size_of::<TITLEBARINFOEX>()
                    && sink_of(sink).is_some_and(|s| s.button.get().is_some())
                    && GetWindowRect(sink, &mut rect).is_ok()
                {
                    // The default answer is for a window with no caption: every button invisible.
                    info.rgrect[MAXIMIZE_SLOT] = rect;
                    info.rgstate[MAXIMIZE_SLOT] = 0;
                    return LRESULT(1);
                }
            }
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(parent, Some(parent_proc), id);
            }
            _ => {}
        }
        result
    }
}
