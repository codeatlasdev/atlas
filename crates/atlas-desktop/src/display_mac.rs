//! The displays of this Mac: for screen capture, and for an agent window that must be on none of them (`agent_mode.rs`).

use std::ffi::c_void;

use crate::agent_mode::Rect;

/// One active display as the OS reports it right now.
pub struct ActiveDisplay {
    /// `CGDirectDisplayID`.
    pub id: u32,
    pub bounds: Rect,
}

#[repr(C)]
struct CGRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

type List = unsafe extern "C" fn(u32, *mut u32, *mut u32) -> i32;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetOnlineDisplayList(max: u32, out: *mut u32, count: *mut u32) -> i32;
    fn CGGetActiveDisplayList(max: u32, out: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayBounds(id: u32) -> CGRect;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayCopyDisplayMode(id: u32) -> *mut c_void;
    fn CGDisplayModeGetPixelWidth(m: *mut c_void) -> usize;
    fn CGDisplayModeRelease(m: *mut c_void);
}

fn listed(by: List) -> Vec<ActiveDisplay> {
    let mut n = 0u32;
    // SAFETY: CoreGraphics C API with correctly sized buffers; the getter takes any id from the list.
    unsafe {
        by(0, std::ptr::null_mut(), &mut n);
        let mut ids = vec![0u32; n as usize];
        by(n, ids.as_mut_ptr(), &mut n);
        ids.truncate(n as usize);
        ids.into_iter()
            .map(|id| (id, CGDisplayBounds(id)))
            .map(|(id, b)| ActiveDisplay {
                id,
                bounds: Rect {
                    x: b.x,
                    y: b.y,
                    w: b.w,
                    h: b.h,
                },
            })
            .collect()
    }
}

/// Every display that shows something now.
pub fn active_displays() -> Vec<ActiveDisplay> {
    listed(CGGetActiveDisplayList)
}

/// The bounds of every display, one that sleeps too, in global top-left points.
pub fn displays() -> Vec<Rect> {
    listed(CGGetOnlineDisplayList)
        .into_iter()
        .map(|d| d.bounds)
        .collect()
}

/// Pixels per point of display `id`, `points` wide: the pixel width of its current mode over that. One without a readable
/// mode is 1x, not a failed capture.
pub fn scale(id: u32, points: f64) -> f64 {
    // SAFETY: CoreGraphics C API; the copied mode is released.
    let pixels = unsafe {
        let mode = CGDisplayCopyDisplayMode(id);
        if mode.is_null() {
            return 1.0;
        }
        let width = CGDisplayModeGetPixelWidth(mode) as f64;
        CGDisplayModeRelease(mode);
        width
    };
    if points > 0.0 {
        (pixels / points).max(1.0)
    } else {
        1.0
    }
}

/// Height in points of the primary display: the origin of Cocoa's bottom-left coordinate system.
pub fn primary_height() -> f64 {
    // SAFETY: plain getters.
    unsafe { CGDisplayBounds(CGMainDisplayID()).h }
}
