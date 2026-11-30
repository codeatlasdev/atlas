//! Windows 11 snap layouts: where the page's maximize button is, and what the window answers over it.
//!
//! The title bar is drawn by the page (`WindowControls.svelte`), so Windows has no maximize button to hover. The page
//! measures its own button and reports it ([`MaxButton`]: CSS px as `getBoundingClientRect` gives them, plus
//! `devicePixelRatio`); `snap_win.rs` puts a child window over it that asks [`hit_test`] what a point is. This file is
//! the decision only: no Win32, so the DPI, border and edge cases run in every platform's tests.

/// The page's maximize button. CSS px relative to the viewport (which is the window's client area: the webview fills
/// it), and the ratio of device pixels to CSS px at this moment, page zoom included (`window.devicePixelRatio`).
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
pub struct MaxButton {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub dpr: f64,
}

/// A rectangle in the window's client area, device pixels, `right` and `bottom` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PxRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// What the window's frame does at the moment of the question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// Height of the resize band along the top edge, device pixels (`SM_CYFRAME` at the window's DPI).
    pub top_border: i32,
    /// A maximized window has no resize band.
    pub maximized: bool,
}

/// The answer over the button's window: `HTMAXBUTTON`; `HTTOP` on the rows of the top resize band (the button window
/// covers them, so it must answer for the border itself: passing the question on with `HTTRANSPARENT` reached no window
/// that resizes); or pass it on (`HTTRANSPARENT`) for a point that is not the button, as before it had a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    MaxButton,
    /// The top resize border, under the button's rectangle.
    TopEdge,
    Pass,
}

/// A reported rectangle can lie by a hair: layout units are 1/64 px and `x * dpr` is rarely exact, so an edge that is
/// an integer on screen can come out as 1600.0000000002. Below this, a fraction does not count.
const EDGE_SLACK: f64 = 1e-3;

impl MaxButton {
    /// The button in device pixels, rounded outward (a button that covers half a pixel owns that pixel). `None` for a
    /// rectangle that cannot be a button: not finite, or no area, or no scale.
    pub fn px(&self) -> Option<PxRect> {
        let ok = [self.x, self.y, self.w, self.h, self.dpr]
            .iter()
            .all(|v| v.is_finite());
        if !ok || self.w <= 0.0 || self.h <= 0.0 || self.dpr <= 0.0 {
            return None;
        }
        let edge = |v: f64| v * self.dpr;
        Some(PxRect {
            left: (edge(self.x) + EDGE_SLACK).floor() as i32,
            top: (edge(self.y) + EDGE_SLACK).floor() as i32,
            right: (edge(self.x + self.w) - EDGE_SLACK).ceil() as i32,
            bottom: (edge(self.y + self.h) - EDGE_SLACK).ceil() as i32,
        })
    }
}

/// What a client-area point `(x, y)` (device pixels) is. `button` is the last rectangle the page reported, `None`
/// when it reported none (no button on screen, full screen, not Windows 11).
pub fn hit_test(button: Option<&MaxButton>, point: (i32, i32), frame: Frame) -> Hit {
    let Some(r) = button.and_then(MaxButton::px) else {
        return Hit::Pass;
    };
    let (x, y) = point;
    let inside = x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    // The button reaches the window's top edge, where the first rows are the border that resizes the window: those rows
    // stay the border until the window is maximized (a maximized window has no band, so a flick into the corner counts).
    match (inside, frame.maximized || y >= frame.top_border) {
        (false, _) => Hit::Pass,
        (true, true) => Hit::MaxButton,
        (true, false) => Hit::TopEdge,
    }
}

/// Windows 11 is build 22000 and later. Snap layouts exist only there, and Windows 10 keeps the page's own button
/// (nothing is placed over it).
pub fn is_windows_11(build: u32) -> bool {
    build >= 22000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_windows_11_builds_get_the_native_button() {
        // 19045 is Windows 10 22H2, the last one; 22000 is the first Windows 11; 26100 is 24H2.
        assert!(!is_windows_11(19045));
        assert!(!is_windows_11(21999));
        assert!(is_windows_11(22000));
        assert!(is_windows_11(26100));
    }

    /// Atlas's real button: the middle one of three 46 px buttons that end at the window's right edge and start at its
    /// top (`WindowControls.svelte`: `--caption-controls` 138 px, `--window-pad` + `--title-row` = 48 px tall), in a
    /// 1280 px wide viewport.
    fn button(dpr: f64) -> MaxButton {
        MaxButton {
            x: 1280.0 - 92.0,
            y: 0.0,
            w: 46.0,
            h: 48.0,
            dpr,
        }
    }

    const RESTORED: Frame = Frame {
        top_border: 8,
        maximized: false,
    };
    const MAXIMIZED: Frame = Frame {
        top_border: 8,
        maximized: true,
    };

    /// The centre of the button in device pixels at `dpr`, below the resize band.
    fn centre(dpr: f64) -> (i32, i32) {
        let r = button(dpr).px().unwrap();
        ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
    }

    #[test]
    fn the_button_is_scaled_to_device_pixels_at_every_dpi() {
        let px = |dpr| button(dpr).px().unwrap();
        let r = |left, top, right, bottom| PxRect {
            left,
            top,
            right,
            bottom,
        };
        assert_eq!(px(1.0), r(1188, 0, 1234, 48));
        assert_eq!(px(1.25), r(1485, 0, 1543, 60));
        assert_eq!(px(1.5), r(1782, 0, 1851, 72));
        assert_eq!(px(2.0), r(2376, 0, 2468, 96));
    }

    #[test]
    fn a_fractional_edge_grows_outward_and_an_exact_one_stays() {
        // 100.4 .. 146.4 at 1.25 is 125.5 .. 183.0 device px: the half pixel on the left is the button's.
        let b = MaxButton {
            x: 100.4,
            y: 10.1,
            w: 46.0,
            h: 30.0,
            dpr: 1.25,
        };
        let r = b.px().unwrap();
        assert_eq!((r.left, r.right), (125, 183));
        // 10.1 * 1.25 = 12.625 and (10.1 + 30) * 1.25 = 50.125: the top rounds down and the bottom up, not to nearest.
        assert_eq!(r.top, 12);
        assert_eq!(r.bottom, 51);
        // An edge that multiplies out to 1600.0000000002 is 1600, not 1601.
        let exact = MaxButton {
            x: 1188.4,
            y: 0.0,
            w: 46.0 + 0.000_000_000_1,
            h: 48.0,
            dpr: 1.25,
        };
        assert_eq!(exact.px().unwrap().right, 1543);
    }

    #[test]
    fn page_zoom_is_in_the_ratio_not_in_the_windows_dpi() {
        // Ctrl+= to 125 % on a 100 % display, in a 1280 px window: the viewport is 1024 CSS px wide, the buttons keep
        // their 46 CSS px and so grow to 57.5 device px. The window's own DPI (100 %) would still say 46.
        let zoomed = MaxButton {
            x: 1024.0 - 92.0,
            y: 0.0,
            w: 46.0,
            h: 48.0,
            dpr: 1.25,
        };
        assert_eq!(
            zoomed.px().unwrap(),
            PxRect {
                left: 1165,
                top: 0,
                right: 1223,
                bottom: 60
            }
        );
    }

    #[test]
    fn the_centre_of_the_button_is_the_maximize_button_at_every_dpi() {
        for dpr in [1.0, 1.25, 1.5, 2.0] {
            let b = button(dpr);
            assert_eq!(
                hit_test(Some(&b), centre(dpr), RESTORED),
                Hit::MaxButton,
                "dpr {dpr}"
            );
        }
    }

    #[test]
    fn the_edges_belong_to_the_button_one_pixel_out_does_not() {
        for dpr in [1.0, 1.25, 1.5, 2.0] {
            let b = button(dpr);
            let r = b.px().unwrap();
            let y = (r.top + r.bottom) / 2;
            let x = (r.left + r.right) / 2;
            let at = |p| hit_test(Some(&b), p, RESTORED);
            assert_eq!(at((r.left, y)), Hit::MaxButton, "left edge, dpr {dpr}");
            assert_eq!(at((r.left - 1, y)), Hit::Pass, "minimize side, dpr {dpr}");
            assert_eq!(
                at((r.right - 1, y)),
                Hit::MaxButton,
                "right edge, dpr {dpr}"
            );
            // `right` is exclusive: that pixel is the Close button's.
            assert_eq!(at((r.right, y)), Hit::Pass, "close side, dpr {dpr}");
            assert_eq!(
                at((x, r.bottom - 1)),
                Hit::MaxButton,
                "bottom edge, dpr {dpr}"
            );
            assert_eq!(at((x, r.bottom)), Hit::Pass, "below the row, dpr {dpr}");
        }
    }

    #[test]
    fn the_top_resize_band_stays_a_border_while_the_window_has_one() {
        let b = button(1.0);
        let x = centre(1.0).0;
        // The button reaches the window's top edge: its first rows are the border that resizes the window.
        for y in 0..RESTORED.top_border {
            assert_eq!(hit_test(Some(&b), (x, y), RESTORED), Hit::TopEdge, "y {y}");
        }
        assert_eq!(
            hit_test(Some(&b), (x, RESTORED.top_border), RESTORED),
            Hit::MaxButton
        );
        // Maximized: no band, the whole button answers, down to row 0 (a flick into the corner).
        for y in 0..MAXIMIZED.top_border {
            assert_eq!(
                hit_test(Some(&b), (x, y), MAXIMIZED),
                Hit::MaxButton,
                "y {y}"
            );
        }
    }

    #[test]
    fn the_band_scales_with_the_window_it_is_asked_about() {
        // At 200 % the band is 16 px: row 12 is still the border.
        let b = button(2.0);
        let x = centre(2.0).0;
        let band = Frame {
            top_border: 16,
            maximized: false,
        };
        assert_eq!(hit_test(Some(&b), (x, 12), band), Hit::TopEdge);
        assert_eq!(hit_test(Some(&b), (x, 16), band), Hit::MaxButton);
    }

    #[test]
    fn points_outside_the_button_are_not_the_maximize_button() {
        let b = button(1.0);
        for p in [
            (0, 0),
            (600, 400),
            (-5, 20),
            (1280, 20),
            (1200, -1),
            (1200, 2000),
        ] {
            assert_eq!(hit_test(Some(&b), p, RESTORED), Hit::Pass, "{p:?}");
            assert_eq!(hit_test(Some(&b), p, MAXIMIZED), Hit::Pass, "{p:?}");
        }
    }

    #[test]
    fn without_a_reported_button_nothing_is_the_maximize_button() {
        // Hidden (full screen, no caption buttons on a tiling WM) or not reported yet.
        for p in [(0, 0), (1200, 24), (1188, 48)] {
            assert_eq!(hit_test(None, p, RESTORED), Hit::Pass);
            assert_eq!(hit_test(None, p, MAXIMIZED), Hit::Pass);
        }
    }

    #[test]
    fn a_report_that_cannot_be_a_button_hits_nothing() {
        let bad = [
            MaxButton {
                w: 0.0,
                ..button(1.0)
            },
            MaxButton {
                h: -4.0,
                ..button(1.0)
            },
            MaxButton {
                dpr: 0.0,
                ..button(1.0)
            },
            MaxButton {
                x: f64::NAN,
                ..button(1.0)
            },
            MaxButton {
                w: f64::INFINITY,
                ..button(1.0)
            },
        ];
        for b in bad {
            assert_eq!(b.px(), None, "{b:?}");
            assert_eq!(
                hit_test(Some(&b), (1200, 24), MAXIMIZED),
                Hit::Pass,
                "{b:?}"
            );
        }
    }

    /// Contract with the page: `apps/desktop/src/lib/__fixtures__/maximize-rect.json` is what the frontend's reporter
    /// (`shell/maximizeRect.ts`) sends for a button at (1188, 0) of size 46 x 48 at a ratio of 1.25, and the frontend's
    /// test fails when its output drifts from it. A renamed field would otherwise leave Rust deserializing nothing on
    /// Windows only, with the flyout gone and no error anywhere.
    #[test]
    fn the_pages_report_deserializes_into_the_button() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../apps/desktop/src/lib/__fixtures__/maximize-rect.json"),
        )
        .unwrap();
        let sent: serde_json::Value = serde_json::from_str(&text).unwrap();
        let b: MaxButton = serde_json::from_value(sent["rect"].clone()).unwrap();
        assert_eq!(
            b,
            MaxButton {
                x: 1188.0,
                y: 0.0,
                w: 46.0,
                h: 48.0,
                dpr: 1.25
            }
        );
        assert_eq!(hit_test(Some(&b), (1500, 30), RESTORED), Hit::MaxButton);
    }
}
