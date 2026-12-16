use gpui_kit::Hsla;

use crate::settings::{HeatStyle, Settings};

const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;
const LIMITS: [i64; 6] = [HOUR, DAY, 2 * DAY, 7 * DAY, 30 * DAY, 365 * DAY];

pub fn step(now_ms: i64, modified_ms: i64) -> Option<u8> {
    if modified_ms <= 0 {
        return None;
    }
    let elapsed = now_ms.saturating_sub(modified_ms).max(0);
    Some(LIMITS.partition_point(|&limit| elapsed >= limit) as u8)
}

pub fn color(step: u8, dark: bool) -> Hsla {
    const HUE: [f32; 7] = [15., 32., 48., 135., 172., 200., 222.];
    const SATURATION: [f32; 7] = [0.85, 0.85, 0.80, 0.55, 0.55, 0.60, 0.40];
    let index = usize::from(step).min(HUE.len() - 1);
    Hsla { h: HUE[index] / 360., s: SATURATION[index], l: if dark { 0.66 } else { 0.38 }, a: 1. }
}

// Age has three looks and one switch. Ours colours the Modified date (`age_colors`); upstream's "Recent changes heatmap" (`heatmap`)
// tints the whole item in every view, or shows a column of badges in Details (`heatmap_style`). Two at once would say the same thing
// twice on one row, so the heatmap wins while it is on, wherever it was turned on (the Sort menu, Settings, our title bar).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Dates,
    Whole,
    Badges,
}

/// The look that shows now.
pub fn look(s: &Settings) -> Option<Look> {
    match (s.heatmap, s.heatmap_style) {
        (true, HeatStyle::Row) => Some(Look::Whole),
        (true, HeatStyle::Column) => Some(Look::Badges),
        (false, _) => s.age_colors.then_some(Look::Dates),
    }
}

/// Whether the Modified dates are coloured.
pub fn colours_dates(s: &Settings) -> bool {
    look(s) == Some(Look::Dates)
}

/// Whether age shows in any look: the title bar's control is lit.
pub fn is_on(s: &Settings) -> bool {
    look(s).is_some()
}

/// The title bar's control: off, or back on in the look that was on last.
pub fn toggle(s: &mut Settings) {
    if is_on(s) {
        s.age_whole_item = s.heatmap;
        s.age_colors = false;
        s.heatmap = false;
    } else {
        // (which of the heatmap's two styles it had stays in `heatmap_style`)
        show(s, s.age_whole_item);
    }
}

/// Picks a look and turns it on.
pub fn choose(s: &mut Settings, look: Look) {
    match look {
        Look::Dates => {}
        Look::Whole => s.heatmap_style = HeatStyle::Row,
        Look::Badges => s.heatmap_style = HeatStyle::Column,
    }
    show(s, look != Look::Dates);
}

fn show(s: &mut Settings, heatmap: bool) {
    s.age_whole_item = heatmap;
    s.heatmap = heatmap;
    s.age_colors = !heatmap;
}

#[cfg(test)]
mod tests {
    // (named, not `super::*`: see nx_tabs)
    use super::{DAY, HOUR, HeatStyle, Look, Settings, choose, color, colours_dates, is_on, look, step, toggle};

    #[test]
    fn each_threshold_starts_the_next_step() {
        let now = 400 * DAY;
        for (before, threshold) in [HOUR, 24 * HOUR, 48 * HOUR, 7 * DAY, 30 * DAY, 365 * DAY].into_iter().enumerate() {
            assert_eq!(step(now, now - threshold + 1), Some(before as u8));
            assert_eq!(step(now, now - threshold), Some(before as u8 + 1));
        }
    }

    #[test]
    fn unknown_and_future_dates() {
        assert_eq!(step(DAY, 0), None);
        assert_eq!(step(DAY, -1), None);
        assert_eq!(step(DAY, DAY), Some(0));
        assert_eq!(step(DAY, DAY + 1), Some(0));
    }

    #[test]
    fn seven_distinct_colours_in_each_theme() {
        for dark in [false, true] {
            let colors: Vec<_> = (0..7).map(|step| color(step, dark)).collect();
            for (i, c) in colors.iter().enumerate() {
                assert_eq!(c.l, if dark { 0.66 } else { 0.38 });
                assert!(colors[..i].iter().all(|other| other.h != c.h));
            }
        }
    }

    #[test]
    fn age_never_shows_twice_on_one_row() {
        let mut s = Settings::default();
        assert!(is_on(&s) && colours_dates(&s), "Nitro's default: the dates");
        // upstream's own switches (the Sort menu, Settings) turn the heatmap on beside ours
        s.heatmap = true;
        assert!(is_on(&s) && !colours_dates(&s));
        s.heatmap = false;
        assert!(colours_dates(&s), "and the dates come back with it off");
    }

    #[test]
    fn the_control_comes_back_in_the_look_it_had() {
        let mut s = Settings::default();
        for picked in [Look::Whole, Look::Dates, Look::Badges, Look::Dates, Look::Whole] {
            choose(&mut s, picked);
            assert_eq!(look(&s), Some(picked));
            toggle(&mut s);
            assert!(!is_on(&s));
            toggle(&mut s);
            assert_eq!(look(&s), Some(picked));
        }
    }

    #[test]
    fn settings_and_the_title_bar_agree_on_the_look() {
        // the style picked in Settings > Appearance while the dates are coloured changes nothing until the heatmap is on
        let mut s = Settings::default();
        s.heatmap_style = HeatStyle::Column;
        assert_eq!(look(&s), Some(Look::Dates));
        s.heatmap = true;
        assert_eq!(look(&s), Some(Look::Badges));
        toggle(&mut s);
        toggle(&mut s);
        assert_eq!(look(&s), Some(Look::Badges), "and the title bar's switch brings that one back");
    }
}
