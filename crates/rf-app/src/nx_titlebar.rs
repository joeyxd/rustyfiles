use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, tooltip::Tooltip};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_core::previewpane::PreviewPos;

use super::preview_dock;
use crate::actions::{GoSettings, ToggleDualPane, TogglePreview};
use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::nx_i18n::tr;
use crate::settings::{self, Settings};
use crate::theme::{self, Palette};

const GAP: f32 = 4.;
const ICON_BUTTON: f32 = 28.;
const LABEL_WIDTHS: [f32; 5] = [94., 124., 100., 100., 48.];
const FEATURES_LABEL_WIDTH: f32 = 98.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// Only the Features button, as its icon: a window too narrow for the active tab beside the button's name (upstream's
    /// minimum is 320 px, four windows side by side).
    Menu,
    FeaturesOnly,
    Icons,
    Labels,
}

/// The toggles live in the Features menu, not in the bar.
fn folded(tier: Tier) -> bool {
    matches!(tier, Tier::Menu | Tier::FeaturesOnly)
}

pub fn tier(viewport_w: f32) -> Tier {
    if viewport_w >= 1280. {
        Tier::Labels
    } else if viewport_w >= 760. {
        Tier::Icons
    } else {
        Tier::FeaturesOnly
    }
}

#[cfg(test)]
pub fn width(viewport_w: f32) -> f32 {
    width_of(tier(viewport_w))
}

pub fn width_of(tier: Tier) -> f32 {
    let count = LABEL_WIDTHS.len() as f32;
    match tier {
        Tier::Menu => ICON_BUTTON + GAP,
        Tier::FeaturesOnly => FEATURES_LABEL_WIDTH + GAP,
        Tier::Icons => (count + 1.) * (ICON_BUTTON + GAP),
        Tier::Labels => LABEL_WIDTHS.iter().sum::<f32>() + FEATURES_LABEL_WIDTH + (count + 1.) * GAP,
    }
}

fn smaller(tier: Tier) -> Option<Tier> {
    match tier {
        Tier::Labels => Some(Tier::Icons),
        Tier::Icons => Some(Tier::FeaturesOnly),
        Tier::FeaturesOnly | Tier::Menu => None,
    }
}

/// The controls' tier and whether the tabs are icons, for `base` px of strip before the controls. Tabs give way first (they
/// become icons at the tier the window's width picks); the controls give way only when even icon tabs would not fit, so the
/// active tab, its name and its terminal button are never cut. As tabs open, both only ever get smaller. Last, when the
/// active tab at its narrowest has no room beside the Features button's name, the button keeps only its icon.
pub fn fit(viewport_w: f32, base: f32, tabs: usize) -> (Tier, bool) {
    let mut tier = tier(viewport_w);
    let strip = |tier| (base - width_of(tier)).max(120.);
    let icons = super::nx_tabs::icon_mode(strip(tier), tabs);
    while icons && !super::nx_tabs::icon_fits(strip(tier), tabs) {
        match smaller(tier) {
            Some(next) => tier = next,
            None => break,
        }
    }
    if tier == Tier::FeaturesOnly && base - width_of(tier) < super::nx_tabs::ACTIVE_MIN_W + 2. * GAP {
        tier = Tier::Menu;
    }
    (tier, icons)
}

#[derive(Clone, Copy)]
struct Toggle {
    id: &'static str,
    label: &'static str,
    icon: L,
    on: bool,
    run: fn(&mut Window, &mut App),
    shortcut: Option<&'static str>,
}

impl Toggle {
    fn menu_item(self) -> Item {
        let item = Item::action(self.label, MenuIcon::Lucide(self.icon), self.run).checked(self.on);
        match self.shortcut {
            Some(shortcut) => item.hint(shortcut),
            None => item,
        }
    }
}

pub(super) fn render(tier: Tier, dual_on: bool, preview_on: bool, p: Palette, cx: &App) -> impl IntoElement + use<> {
    let s = cx.global::<Settings>();
    let toggles = [
        Toggle {
            id: "nx-dual-pane", label: tr("Panel doble", "Dual panel"), icon: L::Columns2, on: dual_on,
            run: |w, cx| w.dispatch_action(Box::new(ToggleDualPane), cx), shortcut: Some("Ctrl+Shift+D"),
        },
        Toggle {
            id: "nx-folder-tree", label: tr("Árbol de carpetas", "Folder tree"), icon: L::FolderTree, on: s.sidebar_tree,
            run: |_, cx| settings::update(cx, |s| {
                s.sidebar_tree = !s.sidebar_tree;
                s.sidebar_open |= s.sidebar_tree;
            }), shortcut: None,
        },
        Toggle {
            id: "nx-preview", label: tr("Vista previa", "Preview"), icon: L::PanelRight, on: preview_on,
            run: |w, cx| w.dispatch_action(Box::new(TogglePreview), cx), shortcut: Some("Alt+P"),
        },
        Toggle {
            id: "nx-age-colors", label: tr("Antigüedad", "Age colours"), icon: L::CalendarClock, on: crate::nx_age::is_on(s),
            run: |_, cx| settings::update(cx, crate::nx_age::toggle), shortcut: None,
        },
        Toggle {
            id: "nx-git-column", label: "Git", icon: L::GitBranch, on: s.columns.git,
            run: |_, cx| settings::update(cx, |s| s.columns.git = !s.columns.git), shortcut: None,
        },
    ];

    let group = h_flex().flex_shrink_0().mb(px(2.)).pl(px(GAP)).gap(px(GAP));
    let group = group.when(!folded(tier), |group| {
        group.children(toggles.into_iter().zip(LABEL_WIDTHS).map(|(toggle, label_width)| {
            let tip = match toggle.id {
                "nx-git-column" => tr("Columna de estado Git (solo dentro de un repositorio)", "Git status column (only inside a repository)").into(),
                "nx-age-colors" => tr("Antigüedad en colores (clic derecho: la fecha, el elemento entero o una columna)", "Age in colours (right click: the date, the whole item or a column)").into(),
                _ => match toggle.shortcut {
                    Some(shortcut) => format!("{} ({shortcut})", toggle.label).into(),
                    None => toggle.label.into(),
                },
            };
            let label = (tier == Tier::Labels).then_some(toggle.label);
            button(toggle.id, toggle.icon, label.map_or(ICON_BUTTON, |_| label_width), label, tip, p)
                .aria_label(toggle.label)
                .aria_toggled(if toggle.on { Toggled::True } else { Toggled::False })
                .when(toggle.on, |d| d.bg(p.selection))
                .on_click(move |_, w, cx| (toggle.run)(w, cx))
                .when(toggle.id == "nx-preview", |d| {
                    d.on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_mouse_up(MouseButton::Right, |ev, w, cx| {
                            cx.stop_propagation();
                            preview_menu(menu_pos(ev.position.x), w, cx);
                        })
                })
                .when(toggle.id == "nx-age-colors", |d| {
                    d.on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_mouse_up(MouseButton::Right, |ev, w, cx| {
                            cx.stop_propagation();
                            age_menu(menu_pos(ev.position.x), w, cx);
                        })
                })
        }))
    });
    let features = tr("Funciones", "Features");
    let (features_width, label) = if matches!(tier, Tier::Icons | Tier::Menu) { (ICON_BUTTON, None) } else { (FEATURES_LABEL_WIDTH, Some(features)) };
    group.child(button("nx-features", L::Sparkles, features_width, label, features.into(), p)
        .aria_label(features)
        .on_click(move |ev, w, cx| features_menu(tier, toggles, menu_pos(ev.position().x), w, cx)))
}

fn button(id: &'static str, icon: L, width: f32, label: Option<&'static str>, tip: SharedString, p: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .role(Role::Button)
        .w(px(width))
        .h(px(28.))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(GAP))
        .rounded(theme::RADIUS_SM)
        .text_xs()
        .text_color(p.text)
        .hover(move |style| style.bg(p.hover))
        .occlude()
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .child(Icon::new(icon).size(px(16.)).flex_shrink_0())
        .children(label.map(|label| div().min_w_0().truncate().child(label)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn menu_pos(x: Pixels) -> Point<Pixels> {
    point(x - px(14.), theme::titlebar_h())
}

fn preview_menu(pos: Point<Pixels>, w: &mut Window, cx: &mut App) {
    let current = cx.global::<Settings>().preview_position;
    let items = [
        (PreviewPos::Bottom, tr("Abajo", "Bottom"), L::PanelBottom),
        (PreviewPos::Right, tr("A la derecha", "Right"), L::PanelRight),
    ].into_iter().map(|(position, label, icon)| {
        Item::action(label, MenuIcon::Lucide(icon), move |_, cx| preview_dock::set_preview_position(cx, position)).checked(current == position)
    }).collect();
    fluent_menu::show_context(Menu { quick: Vec::new(), items }, pos, w, cx);
}

/// The three looks of age: our coloured dates and upstream's heatmap in its two styles.
fn age_menu(pos: Point<Pixels>, w: &mut Window, cx: &mut App) {
    use crate::nx_age::Look;
    let now = crate::nx_age::look(cx.global::<Settings>());
    let items = [
        (Look::Dates, tr("Colorear la fecha", "Colour the date"), L::CalendarClock),
        (Look::Whole, tr("Colorear el elemento entero", "Tint the whole item"), L::Rows2),
        (Look::Badges, tr("Columna con la edad (Detalles)", "Age column (Details)"), L::Columns3),
    ].into_iter().map(|(look, label, icon)| {
        Item::action(label, MenuIcon::Lucide(icon), move |_, cx| settings::update(cx, |s| crate::nx_age::choose(s, look))).checked(now == Some(look))
    }).collect();
    fluent_menu::show_context(Menu { quick: Vec::new(), items }, pos, w, cx);
}

fn features_menu(tier: Tier, toggles: [Toggle; 5], pos: Point<Pixels>, w: &mut Window, cx: &mut App) {
    let mut items = Vec::new();
    if folded(tier) {
        items.extend(toggles.into_iter().map(Toggle::menu_item));
    }
    let s = cx.global::<Settings>();
    let check = |label, icon, on, change: fn(&mut Settings)| {
        Item::action(label, MenuIcon::Lucide(icon), move |_, cx| settings::update(cx, change)).checked(on)
    };
    items.extend([
        check(tr("Etiquetas de color en la barra lateral", "Colour tags in the sidebar"), L::Tag,
            !s.sidebar_hidden.iter().any(|k| k == "tags"), |s| {
                if s.sidebar_hidden.iter().any(|k| k == "tags") {
                    s.sidebar_hidden.retain(|k| k != "tags");
                } else {
                    s.sidebar_hidden.push("tags".into());
                }
            }),
        check(tr("Columnas de commits Git", "Git commit columns"), L::GitBranch,
            s.columns.git_message && s.columns.git_author && s.columns.git_date, |s| {
                let on = !(s.columns.git_message && s.columns.git_author && s.columns.git_date);
                s.columns.git_message = on;
                s.columns.git_author = on;
                s.columns.git_date = on;
            }),
        check(tr("Rutas de ambos paneles", "Both panes' paths"), L::Columns2,
            s.dual_pane_paths, |s| s.dual_pane_paths = !s.dual_pane_paths),
        check(tr("Paneles apilados", "Stacked panes"), L::Rows2,
            !s.dual_pane_vertical, |s| s.dual_pane_vertical = !s.dual_pane_vertical),
        check(tr("Detalles al pasar el cursor", "Hover details"), L::Info,
            s.item_hover_details, |s| s.item_hover_details = !s.item_hover_details),
        check(tr("Barras de espacio en unidades", "Drive usage bars"), L::HardDrive,
            s.sidebar_drive_bars, |s| s.sidebar_drive_bars = !s.sidebar_drive_bars),
        check(tr("Botón de terminal en pestañas", "Terminal button on tabs"), L::Terminal,
            s.tab_terminal_button, |s| s.tab_terminal_button = !s.tab_terminal_button),
        Item::Separator,
        Item::action(tr("Todas las opciones…", "All settings…"), MenuIcon::Lucide(L::Settings), |w, cx| {
            w.dispatch_action(Box::new(GoSettings), cx);
        }).hint("Ctrl+,"),
    ]);
    fluent_menu::show_context(Menu { quick: Vec::new(), items }, pos, w, cx);
}

#[cfg(test)]
mod tests {
    use super::{Tier, fit, tier, width, width_of};

    #[test]
    fn tabs_become_icons_first_then_the_controls_fold() {
        // his window: 1295 px wide, 1073 px of strip before the controls (labels take 588)
        assert_eq!(fit(1295., 1073., 3), (Tier::Labels, false));
        assert_eq!(fit(1295., 1073., 4), (Tier::Labels, true));
        assert_eq!(fit(1295., 1073., 9), (Tier::Labels, true));
        assert_eq!(fit(1295., 1073., 10), (Tier::Icons, true));
        assert_eq!(fit(1295., 1073., 40), (Tier::FeaturesOnly, true));
        // one tab never turns into an icon, and never folds the controls
        assert_eq!(fit(1295., 1073., 1), (Tier::Labels, false));
    }

    #[test]
    fn a_narrow_window_keeps_its_active_tab() {
        // measured 17 Dec: the strip before the controls is the window's width less ~230 px
        // three windows side by side on his screen (568 px): the button keeps its name, two icons and the active tab fit
        assert_eq!(fit(568., 338., 9), (Tier::FeaturesOnly, true));
        // four side by side (426 px) and upstream's minimum (320 px): only the icon, so the active tab is not cut
        assert_eq!(fit(426., 196., 9), (Tier::Menu, true));
        assert_eq!(fit(426., 196., 1), (Tier::Menu, false));
        assert_eq!(fit(334., 104., 2), (Tier::Menu, true));
        assert!(width_of(Tier::Menu) < width_of(Tier::FeaturesOnly));
        // a wide window with many tabs never drops the button's name
        assert_eq!(fit(1295., 1073., 40).0, Tier::FeaturesOnly);
    }

    #[test]
    fn titlebar_tier_boundaries() {
        assert_eq!(tier(759.), Tier::FeaturesOnly);
        assert_eq!(tier(760.), Tier::Icons);
        assert_eq!(tier(1279.), Tier::Icons);
        assert_eq!(tier(1280.), Tier::Labels);
    }

    #[test]
    fn titlebar_width_increases_at_each_tier() {
        assert!(width(759.) < width(760.));
        assert_eq!(width(760.), width(1279.));
        assert!(width(1279.) < width(1280.));
    }
}
