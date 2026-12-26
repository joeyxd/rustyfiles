//! nx: one product. What upstream offers that Nitro already has in another place is decided here, so that the two never run
//! side by side: upstream's Dock (with its Start, its tray host and its window switcher), its desktop, and rustyfiles as the
//! Windows shell. Nitro's dock, Start drawer, notification area and desktop are in that place. Two of each would both hide the
//! taskbar, both take the Windows key and both ask for the tray icons.
//!
//! Upstream's code stays as it is and keeps its tests: stage 7 (COVERAGE 24.9, Windows with no Explorer at all) may use parts of it.

use rf_ui::IconName as L;
use gpui::{AnyElement, IntoElement as _, div};

use crate::addons::Manifest;
use crate::run_mode::Mode;
use crate::settings::Settings;
use crate::settings_nav::{Place, Sub};
use crate::theme::Palette;

/// Whether upstream's own desktop parts run and are offered. A test build keeps them: upstream's tests are about them.
pub(crate) const UPSTREAM_DESKTOP: bool = cfg!(test);

/// Whether the window speaks as upstream's project: its update channels and downloads, its "What's new" tab (its notes are about its
/// Dock and those channels), its strips that ask for a star or a coffee, its community links. In Nitro the explorer is updated with
/// Nitro, and the author is named and linked on the About page. A test build keeps them: upstream's tests are about them.
pub(crate) const UPSTREAM_PROJECT: bool = cfg!(test);

/// The "Dock and shell" category of Settings: with the Dock and the desktop away it holds one page, "Windows integration". That
/// name is cut short in the list, so the list says "Windows" (the same word in every language) and the page keeps its own title.
pub(crate) const SHELL_CATEGORY: (L, &str) = if UPSTREAM_DESKTOP { (L::PanelBottom, "Dock ve kabuk") } else { (L::AppWindow, "Windows") };

/// What "How it runs" says while the switches make no mode: upstream's text sends people to its Dock page.
pub(crate) fn custom_mode_text(upstream: &'static str) -> &'static str {
    if UPSTREAM_DESKTOP {
        return upstream;
    }
    crate::nx_i18n::tr(
        "Tus interruptores (en las páginas Inicio y Windows) no coinciden con ninguno de estos modos. Al elegir un modo se configuran juntos.",
        "Your switches (on the Startup and Windows pages) don't match one of these modes. Choosing a mode sets them together.",
    )
}

/// Whether a Settings page is listed, found by the search and linked from other pages.
pub(crate) fn page_shown(sub: Sub) -> bool {
    UPSTREAM_DESKTOP || !is_desktop_page(sub)
}

fn is_desktop_page(sub: Sub) -> bool {
    matches!(sub, Sub::DockGeneral | Sub::DockLeft | Sub::DockMiddle | Sub::DockRight | Sub::Desktop)
}

/// Where a link to a Settings page lands (`--settings=dock`, a notice's button, an old link): a page that is not listed gives way to
/// its category, which opens its one page left when it has one.
pub(crate) fn listed_place(place: Place) -> Place {
    if UPSTREAM_DESKTOP { place } else { without_desktop_page(place) }
}

fn without_desktop_page(place: Place) -> Place {
    if place.sub.is_some_and(is_desktop_page) { Place::cat(place.cat) } else { place }
}

/// The add-ons the store lists, less the ones that do what Nitro does, on the same place of the screen: rustyisland and notchi are a
/// second bar at the top (Windows' notifications, the music's controls, the clipboard), rustywallpaper a second live wallpaper,
/// rustygroups a second arrangement of the desktop's icons. One that is installed stays listed, or it could not be removed.
pub(crate) fn addons_shown(mut m: Manifest) -> Manifest {
    if !UPSTREAM_DESKTOP {
        m.addons.retain(|a| !stands_in_for_nitro(&a.id) || crate::addons::installed(&a.id).is_some());
    }
    m
}

fn stands_in_for_nitro(addon: &str) -> bool {
    STAND_INS.contains(&addon)
}

const STAND_INS: [&str; 4] = ["rustyisland", "notchi", "rustygroups", "rustywallpaper"];

/// What the season's decorations do here: upstream's text begins with its Dock.
pub(crate) fn seasonal_text(upstream: &'static str) -> &'static str {
    if UPSTREAM_DESKTOP {
        return upstream;
    }
    crate::nx_i18n::tr(SEASONAL.0, SEASONAL.1)
}

const SEASONAL: (&str, &str) = (
    "Del 10 de diciembre al 7 de enero hay hielo en los campos de búsqueda. Nada se mueve, así que no consume recursos.",
    "From 10 December to 7 January there is ice on the search boxes. Nothing moves, so it costs nothing.",
);

/// How HyperTask is opened here: upstream's text sends people to its Dock.
pub(crate) fn hypertask_usage(upstream: &'static str) -> &'static str {
    if UPSTREAM_DESKTOP {
        return upstream;
    }
    crate::nx_i18n::tr(HYPERTASK.0, HYPERTASK.1)
}

const HYPERTASK: (&str, &str) = (
    "Se abre con el botón Abrir o desde el menú Inicio. Si quieres, también con un acceso directo en el escritorio o con Ctrl+Shift+Esc (abajo).",
    "It opens with the Open button or from the Start menu. If you like, also with a shortcut on the desktop or with Ctrl+Shift+Esc (below).",
);

fn credit() -> &'static str {
    crate::nx_i18n::tr("Código abierto de Özer Güzel, con licencia MIT.", "Open source by Özer Güzel, under the MIT licence.")
}

/// The About page's rows in place of upstream's updates, GitHub and community: who updates this program, and whose work it is.
pub(crate) fn about_rows(p: &Palette) -> Vec<AnyElement> {
    use crate::nx_i18n::tr;
    use crate::settings_view::{card, link_row, section};
    let open = |url: &'static str| {
        std::thread::spawn(move || {
            let _ = rf_win::shell::open(std::path::Path::new(url));
        });
    };
    vec![
        card(
            p,
            L::RefreshCw,
            tr("Actualizaciones", "Updates"),
            Some(tr("Llegan junto con las de Nitro. Aquí no hay nada que descargar.", "They come together with Nitro's. There is nothing to download here.")),
            div().into_any_element(),
        ),
        section(p, tr("Basado en RustyFiles", "Based on RustyFiles")),
        link_row(
            p,
            "nx-upstream",
            L::Globe,
            tr("El proyecto RustyFiles", "The RustyFiles project"),
            Some(credit()),
            move |_, _| open(crate::installer::REPO),
        ),
        link_row(p, "nx-author", L::Coffee, tr("Invítale un café a su autor", "Buy its author a coffee"), None, move |_, _| open(crate::installer::DONATE)),
    ]
}

/// Whether "How it runs" (Settings, General) offers a mode.
pub(crate) fn mode_shown(mode: Mode) -> bool {
    UPSTREAM_DESKTOP || !brings_upstream_desktop(mode)
}

fn brings_upstream_desktop(mode: Mode) -> bool {
    matches!(mode, Mode::WithDock | Mode::Shell)
}

/// At every load of the settings: a file from RustyFiles itself (an import, an old backup) may have its Dock on.
pub(crate) fn on_load(s: &mut Settings) {
    if !UPSTREAM_DESKTOP {
        hold_off(s);
    }
}

fn hold_off(s: &mut Settings) {
    s.dock_enabled = false;
}

#[cfg(test)]
mod tests {
    use super::{HYPERTASK, SEASONAL, brings_upstream_desktop, credit, hold_off, is_desktop_page, stands_in_for_nitro, without_desktop_page};
    use crate::run_mode::{Facts, Mode, mode_of};
    use crate::settings::Settings;
    use crate::settings_nav::{Cat, Place, SUBS, Sub, place_from_arg};

    #[test]
    fn only_the_windows_integration_page_is_left_of_dock_and_shell() {
        let left: Vec<Sub> = SUBS.iter().filter(|i| i.cat == Cat::Shell && !is_desktop_page(i.sub)).map(|i| i.sub).collect();
        assert_eq!(left, [Sub::Integration], "a new page of upstream's in Dock and shell: is it one of the parts Nitro has itself?");
        assert!(SUBS.iter().filter(|i| is_desktop_page(i.sub)).all(|i| i.cat == Cat::Shell), "no other category loses a page");
    }

    #[test]
    fn the_modes_that_start_upstreams_dock_are_the_ones_left_out() {
        for mode in Mode::ALL {
            let facts = |dock| Facts { default_fm: true, catch_explorer: true, background: true, start_with_windows: true, dock, shell: Some(mode == Mode::Shell) };
            let needs_dock = mode_of(&facts(true)) == Some(mode);
            assert_eq!(needs_dock, brings_upstream_desktop(mode), "{mode:?}");
        }
    }

    #[test]
    fn a_link_to_a_page_that_is_not_listed_opens_its_category() {
        for link in ["dock", "shell/dockright", "shell/desktop"] {
            assert_eq!(without_desktop_page(place_from_arg(link)), Place::cat(Cat::Shell), "{link}");
        }
        for i in SUBS.iter().filter(|i| !is_desktop_page(i.sub)) {
            assert_eq!(without_desktop_page(Place::sub(i.sub)), Place::sub(i.sub), "{:?}", i.sub);
        }
        assert_eq!(without_desktop_page(Place::cat(Cat::Shell)), Place::cat(Cat::Shell));
    }

    #[test]
    fn only_what_nitro_does_itself_is_left_out_of_the_add_ons() {
        let list = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../addons.json")).unwrap();
        let list: crate::addons::Manifest = serde_json::from_slice(&list).unwrap();
        let ids: Vec<&str> = list.addons.iter().map(|a| a.id.as_str()).collect();
        let out: Vec<&str> = ids.iter().copied().filter(|id| stands_in_for_nitro(id)).collect();
        assert_eq!(out, super::STAND_INS, "an id in the list changed, or an add-on is gone: {ids:?}");
    }

    #[test]
    fn our_words_in_place_of_upstreams_do_not_speak_of_its_dock() {
        for (es, en) in [SEASONAL, HYPERTASK] {
            assert!(es != en && ![es, en].iter().any(|t| t.contains("Dock")), "{en}");
        }
    }

    /// The gates are off in a test build (upstream's tests are about what they hold back), so what a test can see is that each hook
    /// still stands in upstream's file: a sync that takes a file whole would drop it without a word.
    #[test]
    fn every_gate_still_stands_in_upstreams_files() {
        let count = |text: &str, hook: &str| text.matches(hook).count();
        let (project, desktop) = ("nx_product::UPSTREAM_PROJECT", "nx_product::UPSTREAM_DESKTOP");
        assert_eq!(count(include_str!("whats_new.rs"), project), 1, "the What's new tab");
        assert_eq!(count(include_str!("installer.rs"), project), 2, "the star and coffee strips");
        assert_eq!(count(include_str!("suggest.rs"), project), 1, "the invitations to its Discord server and to review it");
        let settings = include_str!("settings_view.rs");
        assert_eq!(count(settings, project), 3, "About: the channels, the rows, the What's new switch");
        assert_eq!(count(settings, desktop), 4, "its clipboard history, the snip, the season on the Dock and the desktop, the Windows shell");
        assert_eq!(count(settings, "nx_product::listed_place(place)"), 1, "links to a page that is not listed");
        let addons = include_str!("addons_page.rs");
        assert_eq!(count(addons, desktop), 2, "the Dock's switches of hypersnip and HyperTask");
        assert_eq!(count(addons, "nx_product::addons_shown("), 1, "what Nitro does itself");
    }

    #[test]
    fn about_credits_the_author_and_the_licence() {
        assert!(credit().contains("Özer Güzel") && credit().contains("MIT"), "the MIT licence asks for it: {}", credit());
    }

    #[test]
    fn an_imported_file_never_brings_the_dock() {
        let mut s = Settings::parse_migrated("dock_enabled = true\n").unwrap();
        assert!(s.dock_enabled);
        hold_off(&mut s);
        assert!(!s.dock_enabled);
    }
}
