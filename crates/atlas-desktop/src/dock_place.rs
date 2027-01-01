//! Where the agent dock's bar and what opens beside it go (`dock.rs`): pure, in logical px.

use serde::{Deserialize, Serialize};

/// Gap between the bar and the screen edge it is on, logical px.
const EDGE_GAP: f64 = 8.0;
/// Gap between the bar and what opens beside it, logical px.
const PANEL_GAP: f64 = 10.0;
/// Room around what is drawn for its shadow, logical px.
const PAD: f64 = 14.0;

/// The screen edge the bar is on.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    #[default]
    Right,
    Left,
    Bottom,
}

/// A rectangle in logical px.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn padded_into(self, screen: Rect) -> Rect {
        let x = (self.x - PAD).max(screen.x);
        let y = (self.y - PAD).max(screen.y);
        Rect {
            x,
            y,
            w: (self.x + self.w + PAD).min(screen.x + screen.w) - x,
            h: (self.y + self.h + PAD).min(screen.y + screen.h) - y,
        }
    }

    fn union(self, o: Rect) -> Rect {
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        Rect {
            x,
            y,
            w: (self.x + self.w).max(o.x + o.w) - x,
            h: (self.y + self.h).max(o.y + o.h) - y,
        }
    }

    fn within(self, origin: Rect) -> Rect {
        Rect {
            x: self.x - origin.x,
            y: self.y - origin.y,
            ..self
        }
    }
}

/// What opens beside the bar (popover, bubble, name label), as the page asks for it.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct PanelAsk {
    pub w: f64,
    pub h: f64,
    /// Where its middle wants to be, from the start of the bar along the edge (a face's middle); `None`: the bar's.
    #[serde(default)]
    pub along: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct LayoutAsk {
    pub bar: (f64, f64),
    #[serde(default)]
    pub panel: Option<PanelAsk>,
    /// The bar is tucked away (`auto_hide`): what is drawn is a sliver that touches the edge.
    #[serde(default)]
    pub tucked: bool,
}

/// The window in screen coordinates, and where to draw the bar and the panel inside it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Layout {
    pub window: Rect,
    pub bar: Rect,
    pub panel: Option<Rect>,
}

/// Where everything goes on `screen` (its work area): the bar on `edge`, its middle `at` of the way along, never off
/// the screen; the panel beside it, grown toward the middle of the screen, shrunk to fit; the window around what is
/// drawn. The bar does not move when a panel opens.
pub fn layout(edge: Edge, at: f64, screen: Rect, ask: LayoutAsk) -> Layout {
    let gap = if ask.tucked { 0.0 } else { EDGE_GAP };
    let (bw, bh) = ask.bar;
    let at = at.clamp(0.0, 1.0);
    // `.max(lo)` on the upper bound: a screen smaller than what is drawn keeps the start edge.
    let keep = |v: f64, lo: f64, len: f64, room: f64| {
        v.clamp(
            lo + EDGE_GAP,
            (lo + room - len - EDGE_GAP).max(lo + EDGE_GAP),
        )
    };
    let bar = match edge {
        Edge::Right | Edge::Left => Rect {
            x: if edge == Edge::Right {
                screen.x + screen.w - gap - bw
            } else {
                screen.x + gap
            },
            y: keep(screen.y + at * screen.h - bh / 2.0, screen.y, bh, screen.h),
            w: bw,
            h: bh,
        },
        Edge::Bottom => Rect {
            x: keep(screen.x + at * screen.w - bw / 2.0, screen.x, bw, screen.w),
            y: screen.y + screen.h - gap - bh,
            w: bw,
            h: bh,
        },
    };
    let panel = ask.panel.map(|p| match edge {
        Edge::Right | Edge::Left => {
            let w = p.w.min(screen.w - bw - gap - PANEL_GAP - EDGE_GAP);
            let h = p.h.min(screen.h - 2.0 * EDGE_GAP);
            let middle = bar.y + p.along.unwrap_or(bh / 2.0);
            Rect {
                x: if edge == Edge::Right {
                    bar.x - PANEL_GAP - w
                } else {
                    bar.x + bar.w + PANEL_GAP
                },
                y: keep(middle - h / 2.0, screen.y, h, screen.h),
                w,
                h,
            }
        }
        Edge::Bottom => {
            let w = p.w.min(screen.w - 2.0 * EDGE_GAP);
            let h = p.h.min(screen.h - bh - gap - PANEL_GAP - EDGE_GAP);
            let middle = bar.x + p.along.unwrap_or(bw / 2.0);
            Rect {
                x: keep(middle - w / 2.0, screen.x, w, screen.w),
                y: bar.y - PANEL_GAP - h,
                w,
                h,
            }
        }
    });
    // A tucked bar is only its sliver: no shadow room around it, so it takes no click but on the edge itself.
    let mut window = if ask.tucked {
        bar
    } else {
        bar.padded_into(screen)
    };
    if let Some(p) = panel {
        window = window.union(p.padded_into(screen));
    }
    Layout {
        window,
        bar: bar.within(window),
        panel: panel.map(|p| p.within(window)),
    }
}

/// The edge a bar dropped with the pointer at `(x, y)` goes to, the nearest of the three, and how far along it.
pub fn snap((x, y): (f64, f64), screen: Rect) -> (Edge, f64) {
    let along_y = ((y - screen.y) / screen.h).clamp(0.0, 1.0);
    let along_x = ((x - screen.x) / screen.w).clamp(0.0, 1.0);
    let (left, right, bottom) = (
        x - screen.x,
        screen.x + screen.w - x,
        screen.y + screen.h - y,
    );
    if bottom < left && bottom < right {
        (Edge::Bottom, along_x)
    } else if left < right {
        (Edge::Left, along_y)
    } else {
        (Edge::Right, along_y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect {
        x: 0.0,
        y: 25.0,
        w: 1500.0,
        h: 900.0,
    };

    fn ask(bar: (f64, f64), panel: Option<(f64, f64)>) -> LayoutAsk {
        LayoutAsk {
            bar,
            panel: panel.map(|(w, h)| PanelAsk { w, h, along: None }),
            tucked: false,
        }
    }

    /// Where the bar is on the screen, from a layout.
    fn bar_on_screen(l: &Layout) -> Rect {
        Rect {
            x: l.window.x + l.bar.x,
            y: l.window.y + l.bar.y,
            ..l.bar
        }
    }

    fn inside(r: Rect, s: Rect) -> bool {
        r.x >= s.x && r.y >= s.y && r.x + r.w <= s.x + s.w && r.y + r.h <= s.y + s.h
    }

    #[test]
    fn the_bar_sits_on_its_edge_at_its_place_and_the_window_is_only_that_and_its_shadow() {
        let l = layout(Edge::Right, 0.5, SCREEN, ask((56.0, 200.0), None));
        let bar = bar_on_screen(&l);
        assert_eq!((bar.x, bar.y), (1500.0 - 8.0 - 56.0, 25.0 + 450.0 - 100.0));
        assert_eq!((l.window.w, l.window.h), (56.0 + 14.0 + 8.0, 228.0));
        let left = bar_on_screen(&layout(Edge::Left, 0.0, SCREEN, ask((56.0, 200.0), None)));
        assert_eq!(
            (left.x, left.y),
            (8.0, 25.0 + 8.0),
            "the top end stays on screen"
        );
        let low = bar_on_screen(&layout(Edge::Bottom, 1.0, SCREEN, ask((200.0, 56.0), None)));
        assert_eq!((low.x, low.y), (1500.0 - 8.0 - 200.0, 925.0 - 8.0 - 56.0));
    }

    /// The defect to avoid: opening the popover must not move the face that was pressed.
    #[test]
    fn opening_the_popover_never_moves_the_bar_and_stays_on_screen() {
        for (edge, at) in [
            (Edge::Right, 0.5),
            (Edge::Right, 0.02),
            (Edge::Left, 0.98),
            (Edge::Bottom, 0.0),
            (Edge::Bottom, 0.5),
            (Edge::Bottom, 1.0),
        ] {
            let size = if edge == Edge::Bottom {
                (260.0, 56.0)
            } else {
                (56.0, 260.0)
            };
            let idle = layout(edge, at, SCREEN, ask(size, None));
            let open = layout(edge, at, SCREEN, ask(size, Some((380.0, 560.0))));
            assert_eq!(bar_on_screen(&open), bar_on_screen(&idle), "{edge:?} {at}");
            assert!(
                inside(open.window, SCREEN),
                "{edge:?} {at} {:?}",
                open.window
            );
            let (b, p) = (open.bar, open.panel.unwrap());
            let apart = match edge {
                Edge::Right => p.x + p.w <= b.x,
                Edge::Left => b.x + b.w <= p.x,
                Edge::Bottom => p.y + p.h <= b.y,
            };
            assert!(
                apart,
                "the panel grows inward, beside the bar: {edge:?} {b:?} {p:?}"
            );
            assert_eq!((p.w, p.h), (380.0, 560.0));
        }
    }

    #[test]
    fn a_popover_taller_than_the_screen_is_shrunk_to_it() {
        let small = Rect { h: 500.0, ..SCREEN };
        let l = layout(
            Edge::Right,
            0.5,
            small,
            ask((56.0, 200.0), Some((380.0, 560.0))),
        );
        assert_eq!(l.panel.unwrap().h, 500.0 - 16.0);
        assert!(inside(l.window, small));
    }

    /// A bubble or a name label sits beside the face it is about.
    #[test]
    fn a_panel_asked_for_a_face_is_centred_on_it() {
        let mut a = ask((56.0, 300.0), Some((200.0, 40.0)));
        a.panel.as_mut().unwrap().along = Some(50.0);
        let l = layout(Edge::Right, 0.5, SCREEN, a);
        let p = l.panel.unwrap();
        assert_eq!(p.y + p.h / 2.0, l.bar.y + 50.0);
    }

    /// Tucked away, the window is the sliver itself, flush with the edge: nothing else takes a click.
    #[test]
    fn a_tucked_bar_is_a_sliver_on_the_edge() {
        let a = LayoutAsk {
            tucked: true,
            ..ask((4.0, 200.0), None)
        };
        let l = layout(Edge::Right, 0.5, SCREEN, a);
        assert_eq!((l.window.x + l.window.w, l.window.w), (1500.0, 4.0));
    }

    #[test]
    fn a_dropped_bar_goes_to_the_nearest_edge_and_keeps_how_far_along_it_was() {
        assert_eq!(snap((1400.0, 250.0), SCREEN), (Edge::Right, 0.25));
        assert_eq!(snap((20.0, 700.0), SCREEN), (Edge::Left, 0.75));
        assert_eq!(snap((750.0, 900.0), SCREEN), (Edge::Bottom, 0.5));
        assert_eq!(snap((9000.0, -50.0), SCREEN), (Edge::Right, 0.0));
    }

    /// A monitor with another origin (a second display) is placed in its own coordinates.
    #[test]
    fn the_second_display_is_placed_in_its_own_coordinates() {
        let second = Rect {
            x: -1920.0,
            y: 100.0,
            w: 1920.0,
            h: 1080.0,
        };
        let l = layout(Edge::Right, 0.5, second, ask((56.0, 200.0), None));
        assert_eq!(bar_on_screen(&l).x, -8.0 - 56.0);
    }
}
