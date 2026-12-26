//! A terminal riding a two-finger swipe (#1466). The page sends, once per gesture, where a terminal rests and which page
//! of the slide it is on (`apps/desktop/src/lib/native/ride.ts`, on `term_bounds`); from then on each frame the page
//! paints reports the amount it drew, and that moves the view's own layer, masked to the box the slide is seen through.
//! Never the swipe engine's frame: it is ahead of the page, and the layer ran under the pane's edge, its text with it.
//! The engine only says which gesture runs and when it rests. No picture of the terminal is taken.
//!
//! [`Rides`] is the whole state, pure: what each event does to each view's pose. The view rests at its real frame at all
//! times, so a pose dropped for any reason leaves it at its slot.

use std::collections::HashMap;

/// How long after the engine came to rest a pose the page has not replaced is dropped (a page that died mid-swipe).
pub(crate) const RELEASE_MS: u64 = 500;

/// Horizontal extent of the box a slide is seen through, in the window's points.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
pub struct Clip {
    pub x: f64,
    pub w: f64,
}

/// A view's place in a slide, as the page sends it.
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Ride {
    pub zone: String,
    pub id: Option<String>,
    pub seq: u64,
    /// Pages from the one the gesture began on.
    pub offset: i8,
    pub clip: Clip,
}

/// What to draw: the layer's translation, and the mask in the view's own coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    pub dx: f64,
    pub mask_x: f64,
    pub mask_w: f64,
}

struct Gesture {
    zone: String,
    id: Option<String>,
    seq: u64,
    /// The amount the page last painted, not the engine's.
    drawn: f64,
    rest: bool,
}

impl Gesture {
    fn is(&self, zone: &str, id: Option<&str>, seq: u64) -> bool {
        self.seq == seq && self.zone == zone && self.id.as_deref() == id
    }
}

struct View {
    ride: Ride,
    amount: f64,
}

#[derive(Default)]
pub(crate) struct Rides {
    /// The engine runs one gesture at a time and numbers them all from one counter: nothing is kept per zone, so a tab
    /// group that closed leaves nothing behind.
    gesture: Option<Gesture>,
    views: HashMap<String, View>,
}

impl Rides {
    /// A frame of the engine: which gesture runs, and whether it came to rest. No view moves.
    pub fn frame(&mut self, zone: &str, id: Option<&str>, seq: u64, rest: bool) {
        let drawn = match &self.gesture {
            Some(g) if seq < g.seq => return,
            Some(g) if seq == g.seq => g.drawn,
            _ => 0.0,
        };
        self.gesture = Some(Gesture {
            zone: zone.to_string(),
            id: id.map(String::from),
            seq,
            drawn,
            rest,
        });
    }

    /// The page painted `amount` of the gesture under way. Returns the views it moves. Views of the gesture before keep
    /// their last pose until the page places them again: no jump back.
    pub fn drawn(&mut self, zone: &str, id: Option<&str>, seq: u64, amount: f64) -> Vec<String> {
        let Some(g) = self.gesture.as_mut().filter(|g| g.is(zone, id, seq)) else {
            return Vec::new();
        };
        g.drawn = amount;
        self.views
            .iter_mut()
            .filter(|(_, v)| v.ride.seq == seq && v.ride.zone == zone && v.ride.id.as_deref() == id)
            .map(|(tab, v)| {
                v.amount = amount;
                tab.clone()
            })
            .collect()
    }

    /// The page placed `tab`'s view: with a ride of the gesture under way it travels, else it is at rest.
    pub fn placed(&mut self, tab: &str, ride: Option<Ride>) {
        let riding = ride.and_then(|ride| {
            let g = self.gesture.as_ref()?;
            g.is(&ride.zone, ride.id.as_deref(), ride.seq)
                .then_some(View {
                    amount: g.drawn,
                    ride,
                })
        });
        match riding {
            Some(v) => self.views.insert(tab.to_string(), v),
            None => self.views.remove(tab),
        };
    }

    /// Gesture `seq` came to rest [`RELEASE_MS`] ago: forget it and drop what the page did not. Returns the views
    /// released. A placement that arrives later finds nothing to ride.
    pub fn expire(&mut self, seq: u64) -> Vec<String> {
        if !self
            .gesture
            .as_ref()
            .is_some_and(|g| g.seq == seq && g.rest)
        {
            return Vec::new();
        }
        self.gesture = None;
        let gone: Vec<String> = self
            .views
            .iter()
            .filter(|(_, v)| v.ride.seq <= seq)
            .map(|(tab, _)| tab.clone())
            .collect();
        for tab in &gone {
            self.views.remove(tab);
        }
        gone
    }

    /// `tab`'s pose with its view's frame starting at `frame_x`; `None`: at its slot, unmasked.
    pub fn pose(&self, tab: &str, frame_x: f64) -> Option<Pose> {
        let v = self.views.get(tab)?;
        let clip = v.ride.clip;
        let dx = (f64::from(v.ride.offset) - v.amount) * clip.w;
        Some(Pose {
            dx,
            mask_x: clip.x - frame_x - dx,
            mask_w: clip.w,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f64 = 800.0;

    fn ride(offset: i8, seq: u64) -> Option<Ride> {
        Some(Ride {
            zone: "tab".into(),
            id: Some("g".into()),
            seq,
            offset,
            clip: Clip { x: 100.0, w: W },
        })
    }

    /// A gesture under way with `views` = `(tab, offset)`.
    fn riding(amount: f64, views: &[(&str, i8)]) -> Rides {
        let mut r = Rides::default();
        frame(&mut r, 1, amount, false);
        for (tab, offset) in views {
            r.placed(tab, ride(*offset, 1));
        }
        r
    }

    /// The engine reports, then the page paints that amount.
    fn frame(r: &mut Rides, seq: u64, amount: f64, rest: bool) -> Vec<String> {
        engine(r, seq, rest);
        painted(r, seq, amount)
    }

    fn engine(r: &mut Rides, seq: u64, rest: bool) {
        r.frame("tab", Some("g"), seq, rest);
    }

    fn painted(r: &mut Rides, seq: u64, amount: f64) -> Vec<String> {
        r.drawn("tab", Some("g"), seq, amount)
    }

    fn dx(r: &Rides, tab: &str) -> f64 {
        r.pose(tab, 100.0).map_or(0.0, |p| p.dx)
    }

    #[test]
    fn a_view_follows_the_fingers_and_is_seen_only_through_the_body() {
        let mut r = riding(0.0, &[("a", 0)]);
        assert_eq!(frame(&mut r, 1, 0.25, false), ["a"]);
        assert_eq!(
            r.pose("a", 100.0),
            Some(Pose {
                dx: -200.0,
                mask_x: 200.0,
                mask_w: W
            })
        );
    }

    #[test]
    fn the_end_of_a_slide_keeps_the_final_pose_until_the_page_places_the_view() {
        let mut r = riding(0.6, &[("a", 0), ("b", 1)]);
        frame(&mut r, 1, 1.0, true);
        // The one that left is a page away (masked out), the one that came is on its slot: nothing jumps.
        assert_eq!((dx(&r, "a"), dx(&r, "b")), (-W, 0.0));
        r.placed("a", None);
        r.placed("b", None);
        assert_eq!((r.pose("a", 100.0), r.pose("b", 100.0)), (None, None));
    }

    #[test]
    fn a_cancelled_swipe_brings_the_view_back_to_its_slot() {
        let mut r = riding(0.4, &[("a", 0)]);
        frame(&mut r, 1, 0.0, true);
        assert_eq!(dx(&r, "a"), 0.0);
        r.placed("a", None);
        assert_eq!(r.pose("a", 100.0), None);
    }

    #[test]
    fn a_swipe_to_a_pane_with_no_terminal_carries_the_one_that_leaves_out_of_sight() {
        let mut r = riding(0.0, &[("a", 0)]);
        frame(&mut r, 1, 1.0, true);
        let p = r.pose("a", 100.0).unwrap();
        // The mask starts where the view ends: none of it is drawn.
        assert_eq!((p.dx, p.mask_x), (-W, W));
        assert_eq!(r.expire(1), ["a"]);
        assert_eq!(r.pose("a", 100.0), None);
    }

    #[test]
    fn of_two_terminals_side_by_side_only_the_one_in_the_sliding_group_moves() {
        let mut r = riding(0.0, &[("right", 0)]);
        assert_eq!(frame(&mut r, 1, 0.5, false), ["right"]);
        assert_eq!(r.pose("left", 0.0), None);
    }

    #[test]
    fn a_resize_during_the_swipe_keeps_the_pose_on_the_new_frame() {
        let mut r = riding(0.25, &[("a", 0)]);
        r.placed("a", ride(0, 1));
        let p = r.pose("a", 140.0).unwrap();
        assert_eq!((p.dx, p.mask_x), (-200.0, 160.0));
    }

    #[test]
    fn a_dead_page_leaves_the_view_at_its_slot() {
        let mut r = riding(0.7, &[("a", 0)]);
        // Not while the fingers are still down.
        assert!(r.expire(1).is_empty());
        frame(&mut r, 1, 1.0, true);
        assert_eq!(r.expire(1), ["a"]);
        assert_eq!(r.pose("a", 100.0), None);
        assert!(
            r.gesture.is_none(),
            "nothing kept of a gesture that is over"
        );
        // Its late placement does not move it again.
        r.placed("a", ride(0, 1));
        assert_eq!(r.pose("a", 100.0), None);
    }

    #[test]
    fn a_new_gesture_leaves_the_last_pose_until_the_page_says_where_the_view_is() {
        let mut r = riding(1.0, &[("a", 0)]);
        assert!(frame(&mut r, 2, 0.1, false).is_empty());
        assert_eq!(dx(&r, "a"), -W);
        r.placed("a", ride(-1, 2));
        assert_eq!(dx(&r, "a"), -1.1 * W);
        // The older gesture's release is not this one's.
        assert!(r.expire(1).is_empty());
    }

    #[test]
    fn a_view_moves_on_what_the_page_drew_not_on_the_engine() {
        let mut r = riding(0.0, &[("a", 0)]);
        engine(&mut r, 1, false);
        assert_eq!(dx(&r, "a"), 0.0);
        assert_eq!(painted(&mut r, 1, 0.25), ["a"]);
        assert_eq!(dx(&r, "a"), -200.0);
    }

    #[test]
    fn a_late_report_of_an_older_gesture_is_ignored() {
        let mut r = riding(0.5, &[("a", 0)]);
        engine(&mut r, 2, false);
        assert!(painted(&mut r, 1, 0.9).is_empty());
        assert_eq!(dx(&r, "a"), -400.0);
    }

    #[test]
    fn a_placement_mid_gesture_starts_at_what_the_page_drew() {
        let mut r = riding(0.0, &[]);
        painted(&mut r, 1, 0.1);
        engine(&mut r, 1, false);
        r.placed("a", ride(0, 1));
        assert_eq!(dx(&r, "a"), -80.0);
    }
}
