//! The icons conditional formatting puts in cells, drawn as Excel's are.

use office_engine::display::Item;

use super::{r, scale_path};
use crate::conditional::Icon;

const RED: &str = "#e0393e";
const YELLOW: &str = "#f5c242";
const GREEN: &str = "#3ea055";
const BLUE: &str = "#4472c4";
const PALE: &str = "#d0d7e5";
const GRAY: &str = "#737373";
const DARK: &str = "#404040";
const WHITE: &str = "#ffffff";

const DISC: &str = "M0 6a6 6 0 1 0 12 0a6 6 0 1 0 -12 0Z";
const UP: &str = "M6 0L12 6L8.5 6L8.5 12L3.5 12L3.5 6L0 6Z";
const UP_A_BIT: &str = "M11.1 0.9L11.1 9.4L8.7 6.9L4.4 11.1L0.9 7.6L5.1 3.3L2.6 0.9Z";
const ACROSS: &str = "M0 3.5L6 3.5L6 0L12 6L6 12L6 8.5L0 8.5Z";
const DOWN_A_BIT: &str = "M11.1 11.1L11.1 2.6L8.7 5.1L4.4 0.9L0.9 4.4L5.1 8.7L2.6 11.1Z";
const DOWN: &str = "M3.5 0L8.5 0L8.5 6L12 6L6 12L0 6L3.5 6Z";
const FLAG: &str = "M1 0L2.5 0L2.5 1L11 1L8 4.5L11 8L2.5 8L2.5 12L1 12Z";
const STAR: &str = "M6 0.2L7.5 4.4L12 4.6L8.5 7.4L9.7 11.6L6 9.2L2.3 11.6L3.5 7.4L0 4.6L4.5 4.4Z";
const TRIANGLES: [&str; 3] = ["M1 1L11 1L6 11Z", "M1 5L11 5L11 7L1 7Z", "M6 1L11 11L1 11Z"];
const SIGNS: [&str; 3] = ["M6 0L12 6L6 12L0 6Z", "M6 0.5L12 11.5L0 11.5Z", DISC];
/// A cross, an exclamation mark and a tick, as lines: on a disc, and on their own.
const ON_DISC: [&str; 3] = ["M3.7 3.7L8.3 8.3M8.3 3.7L3.7 8.3", "M6 2.4L6 7M6 8.2L6 9.8", "M3 6.2L5.2 8.4L9 3.9"];
const ALONE: [&str; 3] = ["M1.5 1.5L10.5 10.5M10.5 1.5L1.5 10.5", "M6 0.5L6 7.8M6 9.3L6 11.7", "M1 6.5L4.5 10L11 2"];
const BARS: [&str; 4] =
    ["M0 9L2.4 9L2.4 12L0 12Z", "M3.2 6L5.6 6L5.6 12L3.2 12Z", "M6.4 3L8.8 3L8.8 12L6.4 12Z", "M9.6 0L12 0L12 12L9.6 12Z"];
const BOXES: [&str; 4] =
    ["M0 6.5L5.5 6.5L5.5 12L0 12Z", "M6.5 6.5L12 6.5L12 12L6.5 12Z", "M0 0L5.5 0L5.5 5.5L0 5.5Z", "M6.5 0L12 0L12 5.5L6.5 5.5Z"];
/// What's still empty of a star's inside, and of a circle's, by how full it is.
const STAR_EMPTY: [&str; 2] =
    ["M6 2.1L7.1 5.1L10.2 5.2L7.7 7.1L8.6 10.1L6 8.3L3.4 10.1L4.3 7.1L1.8 5.2L4.9 5.1Z", "M6 2.1L7.1 5.1L10.2 5.2L7.7 7.1L8.6 10.1L6 8.3Z"];
const CIRCLE_EMPTY: [&str; 4] =
    ["M1 6a5 5 0 1 0 10 0a5 5 0 1 0 -10 0Z", "M6 6L11 6A5 5 0 1 1 6 1Z", "M6 11A5 5 0 0 1 6 1Z", "M6 6L1 6A5 5 0 0 1 6 1Z"];

/// Draws an icon `size` pixels big at (`x`, `y`).
pub(super) fn draw(icon: &Icon, x: f64, y: f64, size: f64, items: &mut Vec<Item>) {
    let k = size / 12.0;
    let set = icon.set.as_str();
    let mut put = |d: &str, color: &str, line: f64| {
        let (fill, stroke) = if line > 0.0 { (None, Some(color.into())) } else { (Some(color.into()), None) };
        // The quarters are all black and white, so on a dark page they turn light, as text does.
        let ink = set == "5Quarters" && color == DARK;
        items.push(Item::Path { x: r(x), y: r(y), d: scale_path(d, k), fill, stroke, sw: r(line * k), dash: "solid", ink });
    };
    let count = match set.as_bytes().first() {
        Some(b'4') => 4,
        Some(b'5') => 5,
        _ => 3,
    };
    let i = icon.index.min(count - 1);
    // Three-icon sets go red, yellow, green, and the longer ones keep the ends.
    let ends = if i == 0 {
        RED
    } else if i == count - 1 {
        GREEN
    } else {
        YELLOW
    };
    let mut filled = |parts: &[&str; 4], n: usize| {
        for (parts, color) in [(&parts[..n], BLUE), (&parts[n..], PALE)] {
            if !parts.is_empty() {
                put(&parts.concat(), color, 0.0);
            }
        }
    };
    match set {
        "4Rating" => filled(&BARS, i + 1),
        "5Rating" => filled(&BARS, i),
        "5Boxes" => filled(&BOXES, i),
        "5Quarters" => {
            put(DISC, DARK, 0.0);
            if let Some(empty) = CIRCLE_EMPTY.get(i) {
                put(empty, WHITE, 0.0);
            }
        }
        "3Stars" => {
            put(STAR, YELLOW, 0.0);
            if let Some(empty) = STAR_EMPTY.get(i) {
                put(empty, WHITE, 0.0);
            }
        }
        "3Arrows" | "3ArrowsGray" | "4Arrows" | "4ArrowsGray" | "5Arrows" | "5ArrowsGray" => {
            let shapes: &[&str] = match count {
                3 => &[DOWN, ACROSS, UP],
                4 => &[DOWN, DOWN_A_BIT, UP_A_BIT, UP],
                _ => &[DOWN, DOWN_A_BIT, ACROSS, UP_A_BIT, UP],
            };
            put(shapes[i], if set.ends_with("Gray") { GRAY } else { ends }, 0.0);
        }
        "3Triangles" => put(TRIANGLES[i], ends, 0.0),
        "3Flags" => put(FLAG, ends, 0.0),
        "3Signs" => put(SIGNS[i], ends, 0.0),
        "3Symbols" => {
            put(DISC, ends, 0.0);
            put(ON_DISC[i], WHITE, 1.6);
        }
        "3Symbols2" => put(ALONE[i], ends, 2.4),
        "3TrafficLights2" => {
            put("M0 0L12 0L12 12L0 12Z", DARK, 0.0);
            put("M1.5 6a4.5 4.5 0 1 0 9 0a4.5 4.5 0 1 0 -9 0Z", ends, 0.0);
        }
        "4RedToBlack" => put(DISC, [DARK, "#a6a6a6", "#f4a6a0", RED][i], 0.0),
        "4TrafficLights" => put(DISC, [DARK, RED, YELLOW, GREEN][i], 0.0),
        _ => put(DISC, ends, 0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_band_of_every_icon_set_looks_different() {
        let drawn = |set: &str, index| {
            let mut items = Vec::new();
            draw(&Icon { set: set.into(), index }, 0.0, 0.0, 12.0, &mut items);
            format!("{items:?}")
        };
        let sets = [
            "3Arrows",
            "3ArrowsGray",
            "3Flags",
            "3Signs",
            "3Stars",
            "3Symbols",
            "3Symbols2",
            "3TrafficLights1",
            "3TrafficLights2",
            "3Triangles",
            "4Arrows",
            "4ArrowsGray",
            "4Rating",
            "4RedToBlack",
            "4TrafficLights",
            "5Arrows",
            "5ArrowsGray",
            "5Boxes",
            "5Quarters",
            "5Rating",
        ];
        for set in sets {
            let bands: Vec<String> = (0..usize::from(set.as_bytes()[0] - b'0')).map(|i| drawn(set, i)).collect();
            for (i, band) in bands.iter().enumerate() {
                assert!(!bands[..i].contains(band), "{set} {i}");
            }
        }
    }
}
