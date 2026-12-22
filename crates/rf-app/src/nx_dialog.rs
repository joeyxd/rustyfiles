// nx: Nitro's crystal for the app's dialogs. The card wears the Board's glass (nx_look::wash, the notice window's lit edge
// from cyan into violet, frontend board/notice.module.css) and the work capsule's twin lights (NoticeCapsule.tsx): two
// comets of the Look's two tints run round the card's edge. A question that destroys something (a Danger button, as
// Shift+Delete's) runs them in the capsule's waiting colours, pink and amber, faster, and its button glows. Without a Look
// the dialog stays upstream's; with animations off (Settings or Windows) the lights stand still.

use std::cell::RefCell;
use std::collections::HashSet;
use std::f32::consts::PI;
use std::time::{Duration, Instant};

use gpui_kit::*;

/// The capsule's colours: its waiting pair, and the emerald it shows for the Look's default cyan.
const PINK: u32 = 0xf472b6;
const AMBER: u32 = 0xfbbf24;
const DEFAULT_TINT: u32 = 0x22d3ee;
const EMERALD: u32 = 0x4ade9b;
/// One lap of a comet round the card, in seconds (the capsule's 2.8π at 1.45 a second), and the waiting pace.
const LAP_S: f32 = 6.07;
const DANGER_PACE: f32 = 1.85;
/// A comet's tail as a share of the edge, the pieces it is drawn in, and its head.
const TAIL: f32 = 0.2;
const STEPS: usize = 30;
const HEAD_R: f32 = 2.6;
/// The card's corners (theme::RADIUS) and how far inside its edge the lights run: the card clips what passes its edge.
const CORNER: f32 = 8.;
const INSET: f32 = 1.6;
/// The lights move at about 40 frames a second, not at the screen's rate: the whole window under the dialog is drawn again
/// for each one. A covered window draws none.
const FRAME: Duration = Duration::from_millis(25);

thread_local! {
    /// The windows a redraw for the lights is on its way to.
    static PENDING: RefCell<HashSet<WindowId>> = RefCell::new(HashSet::new());
}

/// A dialog window under a Look draws no border of Windows' own: since 1.3.4 `theme::style_popup` gives every popup the system's
/// line back on Windows 11, and it would run over the crystal's lit edge and its lights. Without a Look upstream's line stays.
pub(crate) fn own_edge(hwnd: isize) {
    #[cfg(windows)]
    if hwnd != 0 && rf_win::osver::build() >= 22000 && crate::nx_look::tints().is_some() {
        rf_win::window::set_border_color(hwnd, 0xFFFF_FFFE); // DWMWA_COLOR_NONE
    }
    #[cfg(not(windows))]
    let _ = hwnd;
}

fn hexa(color: u32, alpha: f32) -> Hsla {
    Hsla { a: alpha, ..rgb(color).into() }
}

/// The lights' colours for the Look's tints: the capsule's pair, or pink and amber for a question that destroys something.
fn pick((tint, tint2): (u32, u32), danger: bool) -> (u32, u32) {
    if danger {
        (PINK, AMBER)
    } else {
        (if tint == DEFAULT_TINT { EMERALD } else { tint }, tint2)
    }
}

/// The point at `u` (one lap = 1, clockwise from the end of the top-left corner) on the edge of a `w` x `h` rectangle with
/// corners of `r`, from its top-left.
fn edge_point(u: f32, w: f32, h: f32, r: f32) -> (f32, f32) {
    let r = r.min(w / 2.).min(h / 2.).max(0.001);
    let (sw, sh, arc) = ((w - 2. * r).max(0.), (h - 2. * r).max(0.), PI * r / 2.);
    let mut d = u.rem_euclid(1.) * (2. * sw + 2. * sh + 4. * arc);
    let corner = |cx: f32, cy: f32, from: f32, d: f32| (cx + r * (from + d / r).cos(), cy + r * (from + d / r).sin());
    if d < sw {
        return (r + d, 0.);
    }
    d -= sw;
    if d < arc {
        return corner(w - r, r, -PI / 2., d);
    }
    d -= arc;
    if d < sh {
        return (w, r + d);
    }
    d -= sh;
    if d < arc {
        return corner(w - r, h - r, 0., d);
    }
    d -= arc;
    if d < sw {
        return (w - r - d, h);
    }
    d -= sw;
    if d < arc {
        return corner(r, h - r, PI / 2., d);
    }
    d -= arc;
    if d < sh {
        return (0., h - r - d);
    }
    d -= sh;
    corner(r, r, PI, d.min(arc))
}

fn stroke(points: &[Point<Pixels>], width: f32, closed: bool) -> Option<Path> {
    let mut b = PathBuilder::stroke(px(width));
    b.add_polygon(points, closed);
    b.build().ok()
}

fn glow_at(window: &mut Window, c: Point<Pixels>, r: f32, color: Hsla, blur: f32, spread: f32) {
    let dot = Bounds::new(point(c.x - px(r), c.y - px(r)), size(px(2. * r), px(2. * r)));
    let shadow = BoxShadow { color, offset: point(px(0.), px(0.)), blur_radius: px(blur), spread_radius: px(spread), inset: false };
    window.paint_drop_shadows(dot, Corners::all(px(r)), &[shadow]);
}

/// One comet (the capsule's `drawComet`): a pool of its light spilling into the glass, a tail that fades and thins behind
/// it, and a white-hot head in a halo of its colour.
fn comet(window: &mut Window, at: &impl Fn(f32) -> Point<Pixels>, head: f32, color: u32) {
    let c = at(head);
    glow_at(window, c, 20., hexa(color, 0.30), 40., 0.);
    for i in 0..STEPS {
        let (f0, f1) = (i as f32 / STEPS as f32, (i + 1) as f32 / STEPS as f32);
        let piece: Vec<_> = (0..=3).map(|k| at(head - TAIL * (f0 + (f1 - f0) * k as f32 / 3.))).collect();
        let fade = (1. - f0).powf(1.6);
        if let Some(path) = stroke(&piece, HEAD_R * 3.4 * (1. - f0 * 0.6), false) {
            window.paint_path(path, hexa(color, fade * 0.30));
        }
        if let Some(path) = stroke(&piece, (HEAD_R * 1.0 * (1. - f0 * 0.7)).max(0.9), false) {
            window.paint_path(path, hexa(color, fade));
        }
    }
    glow_at(window, c, HEAD_R, hexa(color, 1.), 9., 2.5);
    let r = HEAD_R;
    window.paint_quad(fill(Bounds::new(point(c.x - px(r), c.y - px(r)), size(px(2. * r), px(2. * r))), hexa(0xffffff, 0.97)).corner_radii(Corners::all(px(r))));
}

/// The next frame of the lights in this window, [`FRAME`] from now (one on its way at a time).
fn next_frame(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    if !PENDING.with(|p| p.borrow_mut().insert(id)) {
        return;
    }
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(FRAME).await;
            PENDING.with(|p| p.borrow_mut().remove(&id));
            let _ = cx.update(|window, _| window.refresh());
        })
        .detach();
}

/// What goes over the card, last: the tint's soft inner glow, the lit edge running from the first tint into the second, and the
/// two lights. It asks for the next frame while animations are on. `born`: when the dialog opened. None without a Look.
pub(crate) fn lights(danger: bool, born: Instant) -> Option<AnyElement> {
    let tints = crate::nx_look::tints()?;
    let (a, b) = pick(tints, danger);
    let animate = crate::settings::animations();
    let pace = if danger { DANGER_PACE } else { 1. };
    let paint = move |bounds: Bounds<Pixels>, _: (), window: &mut Window, cx: &mut App| {
        let (o, w, h) = (bounds.origin, f32::from(bounds.size.width), f32::from(bounds.size.height));
        let inner = BoxShadow { color: hexa(a, 0.30), offset: point(px(0.), px(0.)), blur_radius: px(26.), spread_radius: px(-10.), inset: true };
        window.paint_inset_shadows(bounds, Corners::all(px(CORNER)), &[inner]);
        // a track `inset` inside the card's edge
        let track = move |inset: f32| {
            let (iw, ih) = (w - 2. * inset, h - 2. * inset);
            move |u: f32| {
                let (x, y) = edge_point(u, iw, ih, CORNER - inset);
                point(o.x + px(inset + x), o.y + px(inset + y))
            }
        };
        let edge = track(0.5);
        let ring: Vec<_> = (0..240).map(|k| edge(k as f32 / 240.)).collect();
        if let Some(path) = stroke(&ring, 1., true) {
            window.paint_path(path, hexa(0xffffff, 0.08));
        }
        if let Some(path) = stroke(&ring, 1., true) {
            window.paint_path(path, linear_gradient(135., linear_color_stop(hexa(a, 0.85), 0.), linear_color_stop(hexa(a, 0.), 0.45)));
        }
        if let Some(path) = stroke(&ring, 1., true) {
            window.paint_path(path, linear_gradient(135., linear_color_stop(hexa(b, 0.), 0.55), linear_color_stop(hexa(b, 0.75), 1.)));
        }
        let t = if animate { born.elapsed().as_secs_f32() } else { 0. };
        let head = 0.06 + t * pace / LAP_S;
        let lights = track(INSET);
        comet(window, &lights, head, a);
        comet(window, &lights, head + 0.5, b);
        if animate {
            next_frame(window, cx);
        }
    };
    Some(canvas(|_, _, _| {}, paint).absolute().inset_0().into_any_element())
}

/// The destructive button's glow, under a Look.
pub(crate) fn glow<E: Styled>(button: E) -> E {
    if crate::nx_look::tints().is_none() {
        return button;
    }
    button.shadow(vec![BoxShadow { color: hexa(PINK, 0.45), offset: point(px(0.), px(2.)), blur_radius: px(14.), spread_radius: px(0.), inset: false }])
}

#[cfg(test)]
mod tests {
    use super::{AMBER, DEFAULT_TINT, EMERALD, PINK, edge_point, pick};

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01
    }

    #[test]
    fn the_lights_run_round_the_edge() {
        let (w, h, r) = (440., 200., 8.);
        assert!(near(edge_point(0., w, h, r), (r, 0.)));
        assert!(near(edge_point(1., w, h, r), (r, 0.)), "a lap ends where it began");
        assert!(near(edge_point(-0.25, w, h, r), edge_point(0.75, w, h, r)), "behind the start is the end of the lap");
        for k in 0..400 {
            let (x, y) = edge_point(k as f32 / 400., w, h, r);
            assert!((-0.01..=w + 0.01).contains(&x) && (-0.01..=h + 0.01).contains(&y), "inside the card at {k}");
            // on a side, or on a corner's circle
            let on_side = x.abs() < 0.01 || (x - w).abs() < 0.01 || y.abs() < 0.01 || (y - h).abs() < 0.01;
            let (cx, cy) = (x.clamp(r, w - r), y.clamp(r, h - r));
            let on_corner = ((x - cx).hypot(y - cy) - r).abs() < 0.01;
            assert!(on_side || on_corner, "on the edge at {k}: {x}, {y}");
        }
        // half a lap round goes to the far side
        let (_, y) = edge_point(0.5, w, h, r);
        assert!((y - h).abs() < 0.01);
    }

    /// The last word on the border is ours: `own_edge` has to come after upstream's `style_popup` (a sync can move either line).
    #[test]
    fn the_crystal_edge_is_set_after_upstreams_popup_style() {
        let prompt = include_str!("prompt.rs");
        let style = prompt.find("theme::style_popup(w, cx, dark, false)").expect("upstream styles the dialog window");
        let edge = prompt.find("nx_dialog::own_edge(hwnd)").expect("our edge is set");
        assert!(edge > style && edge - style < 200, "right after upstream's style");
    }

    #[test]
    fn a_square_corner_does_not_break_it() {
        assert!(near(edge_point(0.125, 100., 100., 0.), (50., 0.)));
    }

    #[test]
    fn colours_follow_the_look_and_warn_on_a_destructive_question() {
        assert_eq!(pick((0xee2098, 0xdc89fb), false), (0xee2098, 0xdc89fb));
        assert_eq!(pick((DEFAULT_TINT, 0xa78bfa), false), (EMERALD, 0xa78bfa), "the capsule's emerald for the default cyan");
        assert_eq!(pick((0xee2098, 0xdc89fb), true), (PINK, AMBER));
    }
}
