//! Meters and charts, in characters: they show over ssh and in any terminal.

use std::collections::VecDeque;
use tui_core::width::width;

pub const OFF: &str = "\x1b[0m";
pub const BOLD: &str = "\x1b[1m";
pub const DIM: &str = "\x1b[38;5;244m";
pub const RED: u8 = 203;
pub const YEL: u8 = 214;
pub const GRN: u8 = 150;
pub const BLU: u8 = 110;
pub const GRY: u8 = 245;
pub const FAINT: u8 = 240;
/// A cell that is not lit.
const DARK: u8 = 236;

pub fn colour(index: u8, text: &str) -> String {
    format!("\x1b[38;5;{index}m{text}{OFF}")
}

/// `percent` as lit cells out of `cells`. With a `mark`, a line stands where it
/// is and the cells warm up toward it, so how near is seen and not worked out.
pub fn meter(percent: f64, cells: usize, mark: Option<f64>) -> String {
    let percent = percent.clamp(0.0, 100.0);
    let segments = cells - mark.is_some() as usize;
    let mut lit = (percent / 100.0 * segments as f64).round() as usize;
    // A little is not nothing.
    if percent >= 0.5 {
        lit = lit.max(1);
    }
    let at = |p: f64| (p / 100.0 * segments as f64).round() as usize;
    let mut out = String::new();
    for i in 0..segments {
        if mark.is_some_and(|m| at(m) == i) {
            out += &colour(GRY, "\u{2502}");
        }
        let index = match mark.map(at) {
            _ if i >= lit => DARK,
            None => BLU,
            Some(m) if i >= m => RED,
            Some(m) if i * 4 >= m => YEL,
            Some(_) => GRN,
        };
        out += &colour(index, "\u{2589}");
    }
    out
}

/// The last readings of one thing, in percent.
#[derive(Debug, Clone, Default)]
pub struct History(VecDeque<f32>);

impl History {
    /// Five minutes, at one every two seconds.
    const KEPT: usize = 150;

    pub fn push(&mut self, percent: f64) {
        if self.0.len() == Self::KEPT {
            self.0.pop_front();
        }
        self.0.push_back(percent.clamp(0.0, 100.0) as f32);
    }

    /// `rows` lines of `cells`, the newest reading at the right edge and one
    /// column for each, then a line saying how far back it goes.
    pub fn chart(&self, cells: usize, rows: usize, seconds_each: u64) -> Vec<String> {
        const PART: [char; 9] = [
            ' ', '\u{2581}', '\u{2582}', '\u{2583}', '\u{2584}', '\u{2585}', '\u{2586}',
            '\u{2587}', '\u{2588}',
        ];
        let shown: Vec<f32> = self.0.iter().rev().take(cells).rev().copied().collect();
        let before = cells - shown.len();
        let mut out = Vec::new();
        for row in (0..rows).rev() {
            let mut line = String::new();
            for v in &shown {
                let eighths = (v / 100.0 * (rows * 8) as f32).round() as usize;
                // Every reading leaves a mark, so a quiet stretch is not a gap.
                let eighths = eighths.max(1);
                line.push(PART[eighths.saturating_sub(row * 8).min(8)]);
            }
            let empty = if row == 0 { "\u{00b7}" } else { " " }.repeat(before);
            out.push(format!("{}{}", colour(DARK, &empty), colour(BLU, &line)));
        }
        let peak = shown.iter().copied().fold(0.0, f32::max);
        let back = match shown.len() as u64 * seconds_each {
            s if s < 120 => format!("last {s} s"),
            s => format!("last {} min", s / 60),
        };
        let peak = format!("peak {peak:.0}%");
        let gap = cells.saturating_sub(width(&back) + width(&peak)).max(1);
        out.push(format!("{DIM}{back}{}{peak}{OFF}", " ".repeat(gap)));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tui_core::width::unstyled;

    #[test]
    fn a_meter_is_as_wide_as_it_was_told() {
        for percent in [0.0, 1.0, 33.3, 99.9, 100.0, 250.0] {
            for mark in [None, Some(20.0)] {
                let m = meter(percent, 10, mark);
                assert_eq!(width(&unstyled(&m)), 10, "{percent} {mark:?}");
            }
        }
        let lit = |p| meter(p, 10, None).matches("38;5;110m").count();
        assert_eq!([lit(0.0), lit(1.0), lit(50.0), lit(100.0)], [0, 1, 5, 10]);
    }

    #[test]
    fn a_chart_ends_at_now_and_keeps_its_width() {
        let mut h = History::default();
        for p in [0.0, 50.0, 100.0] {
            h.push(p);
        }
        let lines: Vec<String> = h.chart(20, 2, 2);
        let lines: Vec<String> = lines.iter().map(|l| unstyled(l).into_owned()).collect();
        assert_eq!(lines[0], format!("{}\u{2588}", " ".repeat(19)));
        assert_eq!(
            lines[1],
            format!("{}\u{2581}\u{2588}\u{2588}", "\u{b7}".repeat(17))
        );
        assert_eq!(lines[2], "last 6 s   peak 100%");
        for _ in 0..500 {
            h.push(1.0);
        }
        assert_eq!(h.0.len(), History::KEPT);
        assert!(h.chart(150, 2, 2)[2].contains("last 5 min"));
    }
}
