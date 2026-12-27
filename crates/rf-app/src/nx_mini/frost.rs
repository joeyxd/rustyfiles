//! The mini's glass: his wallpaper, small, blurred and a little richer, and the piece of it that lies under the window. Made off the
//! drawing thread and kept in memory until the wallpaper changes.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::{ImageFrame, RenderImage};
use image::{RgbaImage, imageops};
use parking_lot::{Mutex, RwLock};
use rf_core::desktop::geom::{Rect, Size};
use rf_win::desktop::monitors;

use super::{FROST_BLUR, FROST_SATURATION, FROST_W};
use crate::shell::desktop::{source, wall};

struct Frost {
    /// What it was made from: the monitors, the pictures and their times.
    key: String,
    /// Each monitor's place in device pixels and its frosted wallpaper (BGRA).
    screens: Vec<(Rect, RgbaImage)>,
}

static FROST: RwLock<Option<Arc<Frost>>> = RwLock::new(None);
static MAKING: Mutex<()> = Mutex::new(());

/// Makes the frost, or makes it again when the wallpaper is another one. Whether it changed. On a worker.
pub(crate) fn refresh(test_home: Option<&Path>) -> bool {
    let _one = MAKING.lock();
    let infos = monitors::list();
    let stamp = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    // (a test never shows his wallpaper: its made-up home has a picture of its own)
    let test = test_home.map(|h| h.join("wallpaper.jpg"));
    let wp = test.is_none().then(|| source::read_wallpaper(&infos));
    let key = match (&wp, &test) {
        (Some(wp), _) => format!("{wp:?} {:?}", wp.pictures().iter().map(|p| p.as_deref().and_then(stamp)).collect::<Vec<_>>()),
        (None, t) => format!("{t:?} {:?}", infos.iter().map(|m| m.rect).collect::<Vec<_>>()),
    };
    if FROST.read().as_ref().is_some_and(|f| f.key == key) {
        return false;
    }
    let small = |i: usize, r: Rect| -> Option<RgbaImage> {
        let (w, h) = (f64::from(r.width()), f64::from(r.height()));
        let size = Size::new(FROST_W, (f64::from(FROST_W) * h / w.max(1.)).round().max(1.) as u32);
        let (w, h, data) = match (&wp, &test) {
            (Some(wp), _) => {
                let b = wall::render(wp, i, size, None).bitmap;
                (b.width, b.height, b.data.clone())
            }
            (None, Some(t)) => {
                let mut p = image::open(t).ok()?.resize_to_fill(size.w, size.h, imageops::FilterType::Triangle).into_rgba8();
                p.pixels_mut().for_each(|p| p.0.swap(0, 2));
                (p.width(), p.height(), p.into_raw())
            }
            _ => return None,
        };
        Some(frosted(RgbaImage::from_raw(w, h, data)?))
    };
    let screens: Vec<_> = infos.iter().enumerate().filter_map(|(i, m)| Some((m.rect, small(i, m.rect)?))).collect();
    let ready = !screens.is_empty();
    *FROST.write() = ready.then(|| Arc::new(Frost { key, screens }));
    ready
}

fn frosted(small: RgbaImage) -> RgbaImage {
    let mut out = imageops::blur(&small, FROST_BLUR);
    for p in out.pixels_mut() {
        let [b, g, r, _] = p.0.map(f32::from);
        let grey = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let rich = |c: f32| (grey + (c - grey) * FROST_SATURATION).round().clamp(0., 255.) as u8;
        p.0 = [rich(b), rich(g), rich(r), 255];
    }
    out
}

/// The part (x, y, width, height) of a small picture `small` of the monitor `screen` that lies under `window`: moved inside when the
/// window reaches past the monitor, never empty. Pure.
fn piece(window: [i32; 4], screen: Rect, small: (u32, u32)) -> (u32, u32, u32, u32) {
    let along = |a: i32, b: i32, lo: i32, len: i32, n: u32| {
        let k = f64::from(n) / f64::from(len.max(1));
        let size = ((f64::from(b - a) * k).round() as u32).clamp(1, n);
        let at = (f64::from(a - lo) * k).round().clamp(0., f64::from(n - size)) as u32;
        (at, size)
    };
    let (x, w) = along(window[0], window[2], screen.left, screen.width(), small.0);
    let (y, h) = along(window[1], window[3], screen.top, screen.height(), small.1);
    (x, y, w, h)
}

/// The frost under a window (device pixels). `None` until it was made.
pub(crate) fn under(window: [i32; 4]) -> Option<Arc<RenderImage>> {
    let frost = FROST.read().clone()?;
    let (cx, cy) = ((window[0] + window[2]) / 2, (window[1] + window[3]) / 2);
    let off = |r: &Rect| i64::from((r.left - cx).max(cx - r.right).max(0)).pow(2) + i64::from((r.top - cy).max(cy - r.bottom).max(0)).pow(2);
    let (screen, small) = frost.screens.iter().min_by_key(|(r, _)| off(r))?;
    let (x, y, w, h) = piece(window, *screen, small.dimensions());
    // (a smooth curve between the few pixels: stretched by the graphics card alone they show as squares)
    let (tw, th) = (((window[2] - window[0]) / 6).clamp(16, 640) as u32, ((window[3] - window[1]) / 6).clamp(16, 480) as u32);
    let cut = imageops::resize(&*imageops::crop_imm(small, x, y, w, h), tw, th, imageops::FilterType::CatmullRom);
    Some(Arc::new(RenderImage::from_frames([ImageFrame::from_bgra(tw, th, cut.into_raw(), Duration::ZERO).ok()?])))
}

#[cfg(test)]
mod tests {
    use super::{Rect, piece};

    #[test]
    fn the_piece_is_what_lies_under_the_window_and_stays_in_the_picture() {
        let screen = Rect::new(1000, 0, 3000, 1000);
        assert_eq!(piece([1500, 250, 2500, 750], screen, (200, 100)), (50, 25, 100, 50));
        assert_eq!(piece([2500, 750, 3500, 1250], screen, (200, 100)), (100, 50, 100, 50), "past the corner: moved inside");
        assert_eq!(piece([9000, 0, 9100, 100], screen, (200, 100)), (190, 0, 10, 10), "off every screen");
        assert_eq!(piece([0, 0, 9000, 9000], screen, (200, 100)), (0, 0, 200, 100));
    }
}
