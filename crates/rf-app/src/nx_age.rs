use gpui_kit::Hsla;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
