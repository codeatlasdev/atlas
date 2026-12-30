//! How many colours the terminal shows, and the one palette. Each colour is readable on a dark and on a light
//! background (3 : 1 or more on both), since a terminal does not say which one it has.

use crate::Tone;

pub const RESET: &str = "\x1b[0m";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Depth {
    None,
    /// The 16 colours of the person's own theme.
    Basic,
    /// The 256 colour cube.
    Cube,
    Full,
}

impl Depth {
    /// <https://no-color.org>, `CLICOLOR_FORCE` and `FORCE_COLOR`, then what the terminal says of itself.
    pub fn detect(terminal: bool) -> Self {
        // An old Windows console prints the codes as text unless it is asked not to.
        #[cfg(windows)]
        if terminal && anstyle_query::windows::enable_ansi_colors() == Some(false) {
            return Depth::None;
        }
        Self::from_env(terminal, |name| {
            std::env::var(name).ok().filter(|v| !v.is_empty())
        })
    }

    fn from_env(terminal: bool, var: impl Fn(&str) -> Option<String>) -> Self {
        let on = |name| var(name).is_some_and(|v| v != "0");
        if var("NO_COLOR").is_some() {
            return Depth::None;
        }
        let term = var("TERM").unwrap_or_default();
        if !(on("CLICOLOR_FORCE") || on("FORCE_COLOR") || terminal && term != "dumb") {
            return Depth::None;
        }
        let full = var("COLORTERM").is_some_and(|v| v == "truecolor" || v == "24bit");
        if full || var("WT_SESSION").is_some() {
            Depth::Full
        } else if term.contains("256") {
            Depth::Cube
        } else {
            Depth::Basic
        }
    }

    pub(crate) fn paint(self, tone: Tone, text: &str) -> String {
        if self == Depth::None || text.is_empty() {
            return text.to_string();
        }
        let (rgb, basic) = match tone {
            Tone::Strong => return format!("\x1b[1m{text}{RESET}"),
            Tone::Dim => (0x82828c, 90),
            Tone::Accent => (0x4f7cff, 36),
            Tone::Good => (0x16a34a, 32),
            Tone::Warn => (0xd97706, 33),
            Tone::Bad => (0xef4444, 31),
        };
        let code = match self {
            Depth::Basic => format!("\x1b[{basic}m"),
            _ => self.code(38, rgb),
        };
        format!("{code}{text}{RESET}")
    }

    /// `rgb` as text (`ground` 38) or background (48).
    pub(crate) fn code(self, ground: u8, rgb: u32) -> String {
        let [_, r, g, b] = rgb.to_be_bytes();
        match self {
            Depth::Full => format!("\x1b[{ground};2;{r};{g};{b}m"),
            _ => format!("\x1b[{ground};5;{}m", cube(r, g, b)),
        }
    }
}

/// The nearest colour of the 6 × 6 × 6 cube or the 24 greys.
fn cube(r: u8, g: u8, b: u8) -> u8 {
    const STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let near = |v: u8| (0..6).min_by_key(|&i| STEPS[i].abs_diff(v)).unwrap_or(0);
    let off = |x: u8, y: u8| u32::from(x.abs_diff(y)).pow(2);
    let (i, j, k) = (near(r), near(g), near(b));
    let grey = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
    let step = (grey.saturating_sub(3) / 10).min(23) as u8;
    let level = 8 + 10 * step;
    if off(level, r) + off(level, g) + off(level, b)
        < off(STEPS[i], r) + off(STEPS[j], g) + off(STEPS[k], b)
    {
        232 + step
    } else {
        (16 + 36 * i + 6 * j + k) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn depth(terminal: bool, vars: &[(&str, &str)]) -> Depth {
        Depth::from_env(terminal, |name| {
            vars.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn colour_follows_the_terminal_and_the_person_can_say_no_or_yes() {
        let xterm = ("TERM", "xterm-256color");
        let full = ("COLORTERM", "truecolor");
        assert_eq!(depth(true, &[xterm, full]), Depth::Full);
        assert_eq!(depth(true, &[xterm]), Depth::Cube);
        assert_eq!(depth(true, &[("TERM", "xterm")]), Depth::Basic);
        assert_eq!(depth(true, &[("TERM", "dumb")]), Depth::None);
        assert_eq!(depth(false, &[xterm, full]), Depth::None);
        assert_eq!(depth(false, &[xterm, ("FORCE_COLOR", "1")]), Depth::Cube);
        assert_eq!(depth(false, &[xterm, ("FORCE_COLOR", "0")]), Depth::None);
        assert_eq!(
            depth(
                true,
                &[xterm, full, ("NO_COLOR", "1"), ("FORCE_COLOR", "1")]
            ),
            Depth::None
        );
    }

    #[test]
    fn the_cube_keeps_a_hue_and_a_grey() {
        assert_eq!(cube(0x4f, 0x7c, 0xff), 69);
        assert_eq!(cube(0x82, 0x82, 0x8c), 102);
        assert_eq!(cube(8, 8, 8), 232);
        assert_eq!(cube(255, 255, 255), 231);
    }
}
