//! nx: icon tabs. Joi, 8 Dec: "when there are too many tabs they become icons". When equal-width tabs would be narrower than
//! the width their buttons need, every tab but the active one shrinks to a small square with its icon, and the active tab keeps
//! its name, its terminal button and its close button. A plain folder has no icon of its own (they would all be the same
//! folder), so it gets a letter tile in a colour taken from its path; known places keep their icons.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::Icon;
use gpui_kit::*;
use rf_core::Location;

use crate::theme::{self, Palette};

/// Below this width a tab hides its terminal button (workspace.rs `roomy`): icon tabs start there, so every full tab has it.
/// The icon, the two buttons (the terminal one keeps its place even where it waits for the pointer) and the gaps take 98 px: at
/// 110 a full tab had 12 px left for its name and every tab read "…".
pub const ROOMY_W: f32 = 150.;
/// An icon tab: the tile and its margins.
pub const ICON_W: f32 = 36.;
/// The active tab among icon tabs: never narrower than this, so its name and buttons show.
pub const ACTIVE_MIN_W: f32 = 150.;
const GAP: f32 = 4.;

/// Icon tabs when the strip's equal share per tab is under `ROOMY_W` (one tab never shrinks to an icon).
pub fn icon_mode(strip: f32, tabs: usize) -> bool {
    tabs > 1 && (strip - GAP) / tabs as f32 - GAP < ROOMY_W
}

/// Whether icon tabs fit the strip without scrolling: every icon, and the active tab at its narrowest.
pub fn icon_fits(strip: f32, tabs: usize) -> bool {
    tabs.saturating_sub(1) as f32 * (ICON_W + GAP) + ACTIVE_MIN_W + 2. * GAP <= strip
}

/// The active tab's width among icon tabs: what the icons leave, within `ACTIVE_MIN_W..=max_w` (the strip scrolls beyond).
pub fn active_width(strip: f32, tabs: usize, max_w: f32) -> f32 {
    let icons = tabs.saturating_sub(1) as f32 * (ICON_W + GAP);
    (strip - GAP - icons - GAP).clamp(ACTIVE_MIN_W, max_w.max(ACTIVE_MIN_W))
}

/// What an icon tab shows: Windows' own picture (the Windows theme), a known place's icon, or a letter tile.
pub(super) fn glyph(shell: Option<Arc<RenderImage>>, windows_home: bool, icon: L, location: &Location, title: &str, p: &Palette) -> AnyElement {
    if let Location::Path(path) = location {
        if icon == L::Folder && known_folder(path).is_none() {
            return tile(&letter(title), &path.to_string_lossy(), p);
        }
        if icon == L::HardDrive {
            return tile(&letter(&path.to_string_lossy()), &path.to_string_lossy(), p);
        }
    }
    if let Some(image) = shell {
        return img(image).size(px(16.)).flex_shrink_0().into_any_element();
    }
    if windows_home {
        return crate::icons::windows_home_icon(px(16.));
    }
    let icon = match location {
        Location::Path(path) => known_folder(path).unwrap_or(icon),
        _ => icon,
    };
    Icon::new(icon).size(px(16.)).flex_shrink_0().text_color(p.text_secondary).into_any_element()
}

fn tile(letter: &str, key: &str, p: &Palette) -> AnyElement {
    let hue = hue(key);
    let (bg, ink) = if p.dark { (hsla(hue, 0.62, 0.58, 0.34), hsla(hue, 0.85, 0.86, 1.)) } else { (hsla(hue, 0.62, 0.52, 0.22), hsla(hue, 0.7, 0.3, 1.)) };
    div()
        .size(px(20.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS_SM)
        .bg(bg)
        .text_color(ink)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .child(letter.to_string())
        .into_any_element()
}

/// The first letter or digit of a name, upper case ("?" for a name with none).
pub fn letter(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
}

/// A hue in 0..1 that stays the same for a path in every session (FNV-1a over its lower-case text).
pub fn hue(key: &str) -> f32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in key.to_lowercase().bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    (h % 360) as f32 / 360.
}

fn home() -> Option<&'static Path> {
    static HOME: OnceLock<Option<PathBuf>> = OnceLock::new();
    HOME.get_or_init(|| std::env::var_os("USERPROFILE").map(PathBuf::from)).as_deref()
}

/// The user's own folders (also inside OneDrive) keep an icon that says what they are.
fn known_folder(path: &Path) -> Option<L> {
    known_folder_in(path, home()?)
}

fn known_folder_in(path: &Path, home: &Path) -> Option<L> {
    let parent = path.parent()?;
    let in_home = same(parent, home)
        || (parent.parent().is_some_and(|pp| same(pp, home))
            && parent.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with("onedrive")));
    if !in_home {
        return None;
    }
    match path.file_name()?.to_string_lossy().to_lowercase().as_str() {
        "desktop" | "escritorio" => Some(L::Monitor),
        "documents" | "documentos" => Some(L::FileText),
        "downloads" | "descargas" => Some(L::ArrowDownToLine),
        "pictures" | "imágenes" | "imagenes" => Some(L::Image),
        "music" | "música" | "musica" => Some(L::Music),
        "videos" | "vídeos" => Some(L::Video),
        _ => None,
    }
}

fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().to_string_lossy().trim_end_matches(['\\', '/']).eq_ignore_ascii_case(b.as_os_str().to_string_lossy().trim_end_matches(['\\', '/']))
}

#[cfg(test)]
mod tests {
    // (named, not `super::*`: the glob brings gpui's own `test` attribute, which then expands itself without end)
    use super::{ACTIVE_MIN_W, L, ROOMY_W, active_width, hue, icon_fits, icon_mode, known_folder_in, letter};
    use std::path::Path;

    #[test]
    fn tabs_turn_to_icons_only_when_they_would_hide_their_buttons() {
        // 900 px of strip: 5 tabs get 175 px each (full), 6 get 145 px (icons)
        assert!(!icon_mode(900., 5));
        assert!(icon_mode(900., 6));
        // one tab never becomes an icon, however narrow the window
        assert!(!icon_mode(60., 1));
    }

    #[test]
    fn the_active_tab_keeps_room_for_its_name_and_buttons() {
        assert_eq!(active_width(900., 8, 220.), 220.);
        assert_eq!(active_width(400., 8, 220.), ACTIVE_MIN_W);
        let w = active_width(500., 8, 220.);
        assert!(w >= ROOMY_W && w <= 220.);
        // 7 icons and the narrowest active tab: 7 * 40 + 150 + 8 = 438 px
        assert!(icon_fits(438., 8));
        assert!(!icon_fits(437., 8));
    }

    #[test]
    fn a_full_tab_has_room_for_a_name() {
        // pl_3 + pr_1, the icon, the terminal and close buttons, three gap_2
        let chrome = 12. + 4. + 14. + 22. + 22. + 3. * 8.;
        assert!(ROOMY_W - chrome >= 50., "a short folder name, not an ellipsis");
    }

    #[test]
    fn a_tile_has_a_letter_and_a_steady_colour() {
        assert_eq!(letter("nitro-explorer"), "N");
        assert_eq!(letter("_build"), "B");
        assert_eq!(letter("2026 fotos"), "2");
        assert_eq!(letter("éxitos"), "É");
        assert_eq!(letter("..."), "?");
        assert_eq!(hue(r"C:\DEV\Nitro"), hue(r"c:\dev\nitro"));
        assert_ne!(hue(r"C:\DEV\Nitro"), hue(r"C:\DEV\nitro-explorer"));
        assert!((0. ..1.).contains(&hue("x")));
    }

    #[test]
    fn the_users_own_folders_keep_their_icons() {
        let home = Path::new(r"C:\Users\Joi");
        assert_eq!(known_folder_in(Path::new(r"C:\Users\Joi\Downloads"), home), Some(L::ArrowDownToLine));
        assert_eq!(known_folder_in(Path::new(r"c:\users\joi\documents"), home), Some(L::FileText));
        assert_eq!(known_folder_in(Path::new(r"C:\Users\Joi\OneDrive\Escritorio"), home), Some(L::Monitor));
        assert_eq!(known_folder_in(Path::new(r"C:\DEV\Downloads"), home), None);
        assert_eq!(known_folder_in(Path::new(r"C:\Users\Joi\Projects"), home), None);
    }
}
