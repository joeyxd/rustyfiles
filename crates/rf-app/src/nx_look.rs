// nx: Nitro's shared Look for Explorer windows.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures::{StreamExt, channel::mpsc};
use gpui_kit::App;
use parking_lot::{Mutex, RwLock};
use rf_win::glass::{self, LookParams};
use rf_win::watch::{self, DirWatch};
use serde::{Deserialize, Deserializer};

use crate::settings::{self, Settings};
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

fn map_palette(palette: &mut Palette, look: Look) {
    let ink: gpui_kit::Hsla = gpui_kit::rgb(look.ink).into();
    palette.text = ink;
    palette.text_secondary = gpui_kit::Hsla { a: 0.72, ..ink };
    palette.text_tertiary = gpui_kit::Hsla { a: 0.50, ..ink };
    let opacity = f32::from(look.opacity) / 100.0;
    palette.window_bg.a = opacity;
    palette.content_bg.a = opacity;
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
    if let Some(look) = *CURRENT.read() {
        map_palette(palette, look);
    }
}

pub(crate) fn tint() -> Option<u32> {
    map_tint(*CURRENT.read())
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
    fn maps_ink_and_opacity() {
        let mut palette = Palette::dark();
        let ink: gpui_kit::Hsla = gpui_kit::rgb(0xeef2f8).into();
        map_palette(&mut palette, parse(VALID.as_bytes()).unwrap());
        assert_eq!(palette.text, ink);
        assert_eq!(palette.text_secondary, gpui_kit::Hsla { a: 0.72, ..ink });
        assert_eq!(palette.text_tertiary, gpui_kit::Hsla { a: 0.50, ..ink });
        assert_eq!(palette.window_bg.a, 0.51);
        assert_eq!(palette.content_bg.a, 0.51);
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
