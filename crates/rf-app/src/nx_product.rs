//! nx: one product. What upstream offers that Nitro already has in another place is decided here, so that the two never run
//! side by side: upstream's Dock (with its Start, its tray host and its window switcher), its desktop, and rustyfiles as the
//! Windows shell. Nitro's dock, Start drawer, notification area and desktop are in that place. Two of each would both hide the
//! taskbar, both take the Windows key and both ask for the tray icons.
//!
//! Upstream's code stays as it is and keeps its tests: stage 7 (COVERAGE 24.9, Windows with no Explorer at all) may use parts of it.

use gpui_kit::assets::IconName as L;

use crate::run_mode::Mode;
use crate::settings::Settings;
use crate::settings_nav::Sub;

/// Whether upstream's own desktop parts run and are offered. A test build keeps them: upstream's tests are about them.
pub(crate) const UPSTREAM_DESKTOP: bool = cfg!(test);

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
    use super::{brings_upstream_desktop, hold_off, is_desktop_page};
    use crate::run_mode::{Facts, Mode, mode_of};
    use crate::settings::Settings;
    use crate::settings_nav::{Cat, SUBS, Sub};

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
    fn an_imported_file_never_brings_the_dock() {
        let mut s = Settings::parse_migrated("dock_enabled = true\n").unwrap();
        assert!(s.dock_enabled);
        hold_off(&mut s);
        assert!(!s.dock_enabled);
    }
}
