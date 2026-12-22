// nx: Nitro's shared Look for Explorer windows, drawn the way the Board and the chat windows draw it
// (frontend board.module.css `.root.crystal` and crystalLook.ts): deep navy glass at the Look's opacity over
// Windows' acrylic frost, the tint fading through a faint white into the second tint, a lit top edge, and
// the neon lifting the text towards white.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures::{StreamExt, channel::mpsc};
use gpui_kit::{AnyElement, App, Hsla, IntoElement, Styled, div, linear_color_stop, linear_gradient, px};
use parking_lot::{Mutex, RwLock};
use rf_win::glass::{self, LookParams};
use rf_win::watch::{self, DirWatch};
use serde::{Deserialize, Deserializer};

use crate::settings::{self, BackdropPref, Settings};
use crate::theme::Palette;

static CURRENT: RwLock<Option<Look>> = RwLock::new(None);
static SURFACE_WASH: OnceLock<&'static AtomicU8> = OnceLock::new();

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Look {
    #[serde(deserialize_with = "deserialize_color")]
    tint: u32,
    #[serde(default = "default_tint2", deserialize_with = "deserialize_color")]
    tint2: u32,
    #[serde(deserialize_with = "deserialize_color")]
    ink: u32,
    opacity: u8,
    glow: u8,
    blur: u8,
}

fn default_tint2() -> u32 {
    0xa78bfa
}

fn deserialize_color<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    let color = String::deserialize(deserializer)?;
    if let Some(hex) = color.strip_prefix('#') {
        if hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return u32::from_str_radix(hex, 16).map_err(serde::de::Error::custom);
        }
    }
    Err(serde::de::Error::custom("expected #rrggbb"))
}

fn parse(input: &[u8]) -> Option<Look> {
    // Serde also accepts a positional array for a struct.
    if input.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return None;
    }
    let look: Look = serde_json::from_slice(input).ok()?;
    (look.opacity <= 100 && look.glow <= 100 && look.blur <= 100).then_some(look)
}

fn next_look(current: Option<Look>, parsed: Option<Look>) -> Option<Look> {
    parsed.or(current)
}

fn hexa(color: u32, alpha: f32) -> Hsla {
    Hsla { a: alpha, ..gpui_kit::rgb(color).into() }
}

/// CSS `color-mix(in srgb, a <weight>, b)`: `weight` of `a`, the rest of `b`.
fn mix(a: u32, b: u32, weight: f32) -> u32 {
    let channel = |shift: u32| {
        let (x, y) = (f32::from(((a >> shift) & 0xff) as u8), f32::from(((b >> shift) & 0xff) as u8));
        ((x * weight + y * (1.0 - weight)).round() as u32).min(255)
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

fn is_light(color: u32) -> bool {
    let channel = |shift: u32| f32::from(((color >> shift) & 0xff) as u8) / 255.0;
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0) > 0.55
}

/// WCAG's relative luminance.
fn luminance(color: u32) -> f32 {
    let channel = |shift: u32| {
        let c = f32::from(((color >> shift) & 0xff) as u8) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

/// The tint where it is ink (button names, icons, the selected tab's folder): a dark one (his #4400ff) is lifted towards white
/// until it reads on the glass, 4.5 to 1. The washes and the selection keep the tint itself.
fn legible(tint: u32) -> u32 {
    let ground = luminance(0x0a101b) + 0.05;
    (0..=20).map(|step| mix(tint, 0xffffff, 1.0 - step as f32 * 0.05)).find(|c| (luminance(*c) + 0.05) / ground >= 4.5).unwrap_or(0xffffff)
}

/// The Board's colours, value for value: ink lifted by the neon (`--crystal-neon-light`, up to 55 % white),
/// the secondary and muted text mixed towards the Board's blue-greys, the glass a deep navy at the Look's
/// opacity, and the tint as the accent, the selection and the active tab, lit brighter as the neon grows.
fn map_palette(palette: &mut Palette, look: Look) {
    let glow = f32::from(look.glow) / 100.0;
    let opacity = f32::from(look.opacity) / 100.0;
    let ink = mix(look.ink, 0xffffff, 1.0 - glow * 0.55);
    palette.dark = true;
    palette.text = hexa(ink, 1.0);
    palette.text_secondary = hexa(mix(ink, 0x3f5579, 0.60), 1.0);
    palette.text_tertiary = hexa(mix(ink, 0x314a6e, 0.45), 1.0);
    palette.window_bg = hexa(0x05080f, opacity);
    palette.content_bg = hexa(0x0a101b, opacity * 0.35);
    palette.address_bar_bg = None; // a theme's own address bar colour would stand as a solid block on the glass
    palette.titlebar_bg = hexa(0x05080f, 0.0);
    palette.sidebar_bg = hexa(0x000000, 0.0);
    palette.card_bg = hexa(0x080c14, 0.96);
    palette.tile_bg = hexa(0xffffff, 0.05);
    palette.tile_hover = hexa(0xffffff, 0.085);
    palette.border = hexa(0xffffff, 0.10);
    palette.divider = hexa(0xffffff, 0.07);
    palette.hover = hexa(0xffffff, 0.06);
    palette.pressed = hexa(0xffffff, 0.10);
    let accent = legible(look.tint);
    palette.accent = hexa(accent, 1.0);
    palette.accent_text = if is_light(accent) { hexa(0x05080f, 0.92) } else { hexa(0xffffff, 0.95) };
    palette.selection = hexa(look.tint, 0.16 + glow * 0.08);
    palette.selection_border = hexa(look.tint, 0.45 + glow * 0.45);
    palette.tab_active = hexa(look.tint, 0.10 + glow * 0.06);
}

/// While a Look is in use the window wears the Board's frost (Windows' acrylic), unless the explorer's own setting chose a
/// material other than the default: that choice wins (Lorely's rule, a surface may have its own look).
fn map_backdrop(chosen: BackdropPref, look: Option<Look>) -> BackdropPref {
    if look.is_some() && chosen == BackdropPref::Mica { BackdropPref::Acrylic } else { chosen }
}

pub(crate) fn backdrop(chosen: BackdropPref) -> BackdropPref {
    map_backdrop(chosen, *CURRENT.read())
}

/// The Board's wash over the glass (158°: the tint at 10 %, a white at 5 % by 42 %, the second tint at 9 %) and its lit top
/// edge. None without a Look, and upstream's one-colour tint stays.
pub(crate) fn wash() -> Option<Vec<AnyElement>> {
    let look = (*CURRENT.read())?;
    let clear = hexa(0xffffff, 0.0);
    Some(vec![
        div()
            .absolute()
            .inset_0()
            .bg(linear_gradient(158., linear_color_stop(hexa(look.tint, 0.10), 0.), linear_color_stop(hexa(0xffffff, 0.05), 0.42)))
            .into_any_element(),
        div()
            .absolute()
            .inset_0()
            .bg(linear_gradient(158., linear_color_stop(clear, 0.42), linear_color_stop(hexa(look.tint2, 0.09), 1.)))
            .into_any_element(),
        div().absolute().top_0().left_0().right_0().h(px(1.)).bg(hexa(0xffffff, 0.14)).into_any_element(),
    ])
}

fn map_glass(mut params: LookParams, look: Option<Look>) -> LookParams {
    if let Some(look) = look {
        params.frost = f32::from(look.blur);
    }
    params
}

fn map_surface(fallback: u8, look: Option<Look>) -> u8 {
    look.map_or(fallback, |look| look.opacity)
}

fn map_tint(look: Option<Look>) -> Option<u32> {
    look.map(|look| look.tint)
}

pub(crate) fn apply_palette(palette: &mut Palette) {
    // (the pure black theme stays black: nothing may show through it)
    if settings::theme_override() == settings::ThemePref::Black {
        return;
    }
    if let Some(look) = *CURRENT.read() {
        map_palette(palette, look);
    }
}

pub(crate) fn tint() -> Option<u32> {
    map_tint(*CURRENT.read())
}

/// The Look's two tints, for the dialogs' lights (nx_dialog). None without a Look.
pub(crate) fn tints() -> Option<(u32, u32)> {
    CURRENT.read().map(|look| (look.tint, look.tint2))
}

pub(crate) fn glass_look(params: LookParams) -> LookParams {
    map_glass(params, *CURRENT.read())
}

pub(crate) fn surface(fallback: u8) -> u8 {
    map_surface(fallback, *CURRENT.read())
}

pub(crate) fn bind_surface(surface: &'static AtomicU8) {
    let _ = SURFACE_WASH.set(surface);
}

fn look_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("NITRO_EXPLORER_LOOK_FILE") {
        return Some(path.into());
    }
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Nitro").join("crystal-look.json"))
}

fn reload(path: &Path, wake: &Mutex<mpsc::Sender<()>>) {
    // The startup read and watch callbacks must publish in the order they read.
    let mut wake = wake.lock();
    let parsed = std::fs::read(path).ok().and_then(|bytes| parse(&bytes));
    let mut current = CURRENT.write();
    let next = next_look(*current, parsed);
    if next != *current {
        *current = next;
        drop(current);
        // A queued wake always reads the latest Look.
        let _ = wake.try_send(());
    }
}

fn start_watch(path: PathBuf, wake: mpsc::Sender<()>) -> Option<DirWatch> {
    let dir = path.parent()?;
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    if !dir.is_dir() {
        log::info!("Nitro Look: folder missing, skipping watch: {}", dir.display());
        return None;
    }
    let wake = Arc::new(Mutex::new(wake));
    let watch = watch::watch_dir_changes(dir, Duration::from_millis(150), {
        let path = path.clone();
        let wake = wake.clone();
        move |changes| {
            if changes.rescan || changes.names.iter().any(|changed| changed.to_lowercase() == name) {
                reload(&path, &wake);
            }
        }
    });
    // Watch first so an edit during startup cannot go unnoticed.
    reload(&path, &wake);
    watch.map_err(|error| log::warn!("Nitro Look: could not watch {}: {error}", dir.display())).ok()
}

pub(crate) fn start(cx: &mut App) {
    // (Settings::backdrop_in_use lives in rf-settings since upstream split it out: it asks the Look through this)
    let _ = settings::NX_BACKDROP.set(backdrop);
    let Some(path) = look_path() else { return };
    let (wake, mut wakes) = mpsc::channel(1);
    cx.spawn(async move |cx| {
        let _watch = cx.background_executor().spawn(async move { start_watch(path, wake) }).await;
        while let Some(()) = wakes.next().await {
            cx.update(|cx| {
                let look = *CURRENT.read();
                let prefs = cx.global::<Settings>();
                glass::set_look(map_glass(prefs.hyperglass_look(), look));
                if let Some(surface) = SURFACE_WASH.get() {
                    surface.store(map_surface(prefs.hg_surface.min(100), look), Ordering::Relaxed);
                }
                settings::apply_component_theme(cx);
                cx.refresh_windows();
            });
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r##"{"tint":"#ee2098","tint2":"#DC89FB","ink":"#eef2f8","opacity":51,"glow":48,"blur":62}"##;

    #[test]
    fn parses_all_six_keys() {
        assert_eq!(parse(VALID.as_bytes()), Some(Look {
            tint: 0xee2098, tint2: 0xdc89fb, ink: 0xeef2f8, opacity: 51, glow: 48, blur: 62,
        }));
    }

    #[test]
    fn defaults_only_missing_tint2() {
        let without_tint2 = VALID.replace(r##""tint2":"#DC89FB","##, "");
        assert_eq!(parse(without_tint2.as_bytes()).unwrap().tint2, 0xa78bfa);
        assert!(parse(VALID.replace(r##""#DC89FB""##, "null").as_bytes()).is_none());
    }

    #[test]
    fn rejects_extra_and_duplicate_keys() {
        for field in [r#""extra":0,"#, r#""opacity":51,"#] {
            assert!(parse(VALID.replacen('{', &format!("{{{field}"), 1).as_bytes()).is_none());
        }
    }

    #[test]
    fn rejects_missing_key_and_non_object() {
        assert!(parse(VALID.replace(r#""glow":48,"#, "").as_bytes()).is_none());
        assert!(parse(br##"["#ee2098","#dc89fb","#eef2f8",51,48,62]"##).is_none());
    }

    #[test]
    fn rejects_bad_colors() {
        for color in ["#fff", "ee2098", "#gg0000", "#+12345", " #ee2098", "#ee2098ff"] {
            assert!(parse(VALID.replace("#ee2098", color).as_bytes()).is_none(), "{color}");
        }
    }

    #[test]
    fn rejects_bad_numbers() {
        for field in [r#""opacity":51"#, r#""glow":48"#, r#""blur":62"#] {
            let (key, _) = field.split_once(':').unwrap();
            for number in ["101", "-1", "0.5", "true", r#""51""#] {
                assert!(parse(VALID.replace(field, &format!("{key}:{number}")).as_bytes()).is_none());
            }
        }
    }

    #[test]
    fn keeps_last_good_look_after_partial_write_or_deletion() {
        let valid = next_look(None, parse(VALID.as_bytes()));
        assert!(valid.is_some());
        assert_eq!(next_look(valid, parse(&VALID.as_bytes()[..VALID.len() - 1])), valid);
        assert_eq!(next_look(valid, None), valid);
        assert_eq!(next_look(None, None), None);
        let changed = parse(VALID.replace("#ee2098", "#112233").as_bytes()).unwrap();
        assert_eq!(next_look(valid, Some(changed)), Some(changed));
    }

    #[test]
    fn maps_tint_to_rgb() {
        assert_eq!(map_tint(parse(VALID.as_bytes())), Some(0xee2098));
        assert_eq!(map_tint(None), None);
    }

    #[test]
    fn mixes_like_css_color_mix() {
        assert_eq!(mix(0xffffff, 0x000000, 1.0), 0xffffff);
        assert_eq!(mix(0xffffff, 0x000000, 0.0), 0x000000);
        assert_eq!(mix(0xeef2f8, 0x3f5579, 0.60), 0xa8b3c5, "the Board's own #a8b3c5");
        assert!(is_light(0x22d3ee) && !is_light(0xee2098) && !is_light(0x05080f));
    }

    #[test]
    fn a_dark_tint_is_lifted_until_it_reads_and_the_others_stay() {
        for tint in [0xee2098, 0x22d3ee, 0xfa9200, 0xffffff] {
            assert_eq!(legible(tint), tint, "{tint:06x}");
        }
        for tint in [0x4400ff, 0x000000, 0x7a0000] {
            let lifted = legible(tint);
            assert_ne!(lifted, tint);
            assert!((luminance(lifted) + 0.05) / (luminance(0x0a101b) + 0.05) >= 4.5, "{lifted:06x}");
        }
        let mut palette = Palette::dark();
        let look = Look { tint: 0x4400ff, glow: 0, ..parse(VALID.as_bytes()).unwrap() };
        map_palette(&mut palette, look);
        assert_eq!(palette.accent, hexa(legible(0x4400ff), 1.0));
        assert_eq!(palette.selection, hexa(0x4400ff, 0.16), "the selection keeps the tint");
    }

    #[test]
    fn maps_the_boards_colours() {
        let mut palette = Palette { address_bar_bg: Some(hexa(0x0c0910, 1.0)), ..Palette::light() };
        let look = parse(VALID.as_bytes()).unwrap();
        map_palette(&mut palette, look);
        assert_eq!(palette.address_bar_fill(), palette.content_bg, "the address bar is glass too, whatever a theme says");
        assert!(palette.dark, "the Board's glass is dark whatever Windows' theme");
        // neon 48: the ink lifted 26.4 % towards white
        assert_eq!(palette.text, hexa(mix(0xeef2f8, 0xffffff, 1.0 - 0.48 * 0.55), 1.0));
        assert_eq!(palette.window_bg, hexa(0x05080f, 0.51));
        assert_eq!(palette.content_bg, hexa(0x0a101b, 0.51 * 0.35));
        assert_eq!(palette.accent, hexa(0xee2098, 1.0));
        assert_eq!(palette.selection_border, hexa(0xee2098, 0.45 + 0.48 * 0.45));
        let mut plain = Palette::dark();
        map_palette(&mut plain, Look { glow: 0, ..look });
        assert_eq!(plain.text, hexa(0xeef2f8, 1.0), "no neon, the ink as it is");
    }

    #[test]
    fn the_boards_frost_unless_the_explorer_chose_its_own_material() {
        let look = parse(VALID.as_bytes());
        assert_eq!(map_backdrop(BackdropPref::Mica, look), BackdropPref::Acrylic);
        for own in [BackdropPref::MicaAlt, BackdropPref::Solid, BackdropPref::Glass, BackdropPref::Acrylic] {
            assert_eq!(map_backdrop(own, look), own);
        }
        assert_eq!(map_backdrop(BackdropPref::Mica, None), BackdropPref::Mica);
    }

    #[test]
    fn maps_glass_and_surface_or_keeps_settings() {
        let params = LookParams::default();
        assert_eq!(map_glass(params, None), params);
        assert_eq!(map_surface(23, None), 23);
        let look = parse(VALID.as_bytes());
        assert_eq!(map_glass(params, look), LookParams { frost: 62.0, ..params });
        assert_eq!(map_surface(23, look), 51);
    }
}
