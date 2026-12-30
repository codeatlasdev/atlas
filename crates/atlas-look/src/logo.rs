//! The Atlas globe (`assets/logo.svg`) as 8 × 8 pixels, two to a cell.

use crate::color::{Depth, RESET};
use crate::{Out, cells};

const NONE: u32 = u32::MAX;

/// `assets/logo.svg` scaled down to 8 × 8; `NONE` is outside the globe.
#[rustfmt::skip]
const PIXELS: [[u32; 8]; 8] = [
    [NONE, NONE, 0x95aaff, 0x849bff, 0x738bff, 0x5b77ff, NONE, NONE],
    [NONE, 0x96acff, 0x859bff, 0x7089ff, 0x5c77ff, 0x4966ff, 0x3c5afd, NONE],
    [0x91a7ff, 0x8299ff, 0x6d86ff, 0x5975ff, 0x4663ff, 0x3a58fd, 0x3753fc, 0x324ffa],
    [0x7e95ff, 0x6b85ff, 0x5874ff, 0x4562ff, 0x3a57fd, 0x3753fc, 0x314ef9, 0x2e49f8],
    [0x6983ff, 0x5671ff, 0x4361ff, 0x3a57fe, 0x3652fc, 0x304df9, 0x2d48f8, 0x2944f6],
    [0x4f6cff, 0x415fff, 0x3a57fd, 0x3452fa, 0x304df9, 0x2d47f8, 0x2842f6, 0x253ef4],
    [NONE, 0x3956fc, 0x3451fb, 0x314cf9, 0x2c47f8, 0x2842f5, 0x243df4, NONE],
    [NONE, NONE, 0x314bf9, 0x2c46f7, 0x2742f5, 0x243ef2, NONE, NONE],
];

/// Margin, globe, gap.
const LEFT: usize = 2 + 8 + 3;

pub fn with(out: Out, beside: &[String]) -> String {
    let widest = beside.iter().map(|l| cells(l)).max().unwrap_or(0);
    let drawn = out.depth >= Depth::Cube && LEFT + widest <= out.width;
    let mut text = String::new();
    for row in 0..beside.len().max(if drawn { PIXELS.len() / 2 } else { 0 }) {
        text.push_str("  ");
        if drawn {
            match PIXELS.get(row * 2..row * 2 + 2) {
                Some(pair) => half_blocks(out.depth, &pair[0], &pair[1], &mut text),
                None => text.push_str(&" ".repeat(PIXELS[0].len())),
            }
            text.push_str("   ");
        }
        if let Some(line) = beside.get(row) {
            text.push_str(line);
        }
        text.truncate(text.trim_end_matches(' ').len());
        text.push('\n');
    }
    text
}

fn half_blocks(depth: Depth, top: &[u32; 8], bottom: &[u32; 8], text: &mut String) {
    for (&t, &b) in top.iter().zip(bottom) {
        match (t, b) {
            (NONE, NONE) => text.push(' '),
            (NONE, b) => text.push_str(&format!("{}▄{RESET}", depth.code(38, b))),
            (t, NONE) => text.push_str(&format!("{}▀{RESET}", depth.code(38, t))),
            (t, b) => {
                text.push_str(&depth.code(38, t));
                text.push_str(&depth.code(48, b));
                text.push('▀');
                text.push_str(RESET);
            }
        }
    }
}
