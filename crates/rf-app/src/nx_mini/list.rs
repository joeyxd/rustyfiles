//! Upstream's list inside the mini (a child module of `folder_view`, for its private fields): tiles of the mini's own size, and a
//! layout that is put on at every folder and never kept.

use gpui::*;
use rf_core::{SortDir, SortKey, SortThen};
use rf_ui::{h_flex, v_flex};

use super::{FolderView, GridStyle, GroupBy, Location, ViewMode};
use crate::image_cache::ImageCache;
use crate::nx_mini::{INK, TILE_FACE, TILE_GAP, TILE_H, TILE_R, TILE_W, hexa};
use crate::theme::Palette;

/// As many tiles in a row as fit at the drawing's width, and their width so that they fill it. Pure.
pub(crate) fn tile_w(avail: f32) -> f32 {
    let n = ((avail + 6.) / TILE_W).floor().max(1.);
    (avail / n - TILE_GAP - 0.05).max(40.)
}

/// A picture as the tiles have it: all the same size, filled.
pub(super) fn picture(im: std::sync::Arc<RenderImage>) -> (AnyElement, Pixels, (Pixels, Pixels)) {
    let (w, h) = (px(TILE_FACE.0), px(TILE_FACE.1));
    (img(im).w(w).h(h).flex_shrink_0().object_fit(ObjectFit::Cover).rounded(px(TILE_R)).into_any_element(), h, (w, h))
}

/// A tile: the face, and the name under it.
pub(super) fn tile(face: AnyElement, name: AnyElement) -> Div {
    v_flex().p_1().gap(px(5.)).items_center().child(div().w(px(TILE_FACE.0)).h(px(TILE_FACE.1)).flex().flex_shrink_0().items_center().justify_center().child(face)).child(name)
}

impl FolderView {
    /// This list is the mini's from now on.
    pub(crate) fn nx_begin(&mut self, cx: &mut Context<Self>) {
        self.nx_mini = true;
        self.nx_layout();
        self.rebuild_visible();
        cx.notify();
    }

    /// The mini's look over the folder's own order; Downloads newest first, in groups by date.
    pub(super) fn nx_layout(&mut self) {
        self.view_mode = ViewMode::Grid;
        self.grid_style = GridStyle::Tiles;
        self.adaptive_pending = false;
        self.photo_group = false;
        if self.location().path().is_some_and(crate::nx_mini::is_downloads) {
            self.pending_layout_properties = None;
            self.sort.key = SortKey::Modified;
            self.sort.dir = SortDir::Desc;
            self.sort_then = SortThen::NONE;
            self.sorted_cache = None;
            self.group = GroupBy::Modified;
        }
    }

    /// Nothing is chosen here, and the keyboard has no place here either: Down begins at the first, not at what was chosen before.
    pub(crate) fn nx_clear(&mut self, cx: &mut Context<Self>) {
        self.selected.clear();
        (self.cursor, self.anchor, self.focus_walk) = (None, None, false);
        cx.notify();
    }

    /// Enter on Home: a folder is gone to; a recent file is shown in its folder, marked, as a press on it does, so that the foot says it
    /// before it is sent. Whether something there had the keyboard.
    pub(super) fn nx_home_enter(&mut self, cx: &mut Context<Self>) -> bool {
        if !matches!(self.location(), Location::Home) {
            return false;
        }
        let Some(path) = self.home_selected.clone() else { return false };
        let Some(&(_, folder)) = self.home_groups.iter().flat_map(|g| &g.items).find(|(p, _)| *p == path) else { return false };
        match path.parent().zip(path.file_name()).filter(|_| !folder) {
            Some((dir, name)) => {
                self.set_reselect(name.to_string_lossy().into_owned());
                self.navigate(Location::Path(dir.to_path_buf()), cx);
            }
            None => self.navigate(Location::Path(path), cx),
        }
        true
    }

    /// Whether a screen reader chose something since the last time this was asked.
    pub(crate) fn nx_was_read(&mut self) -> bool {
        std::mem::take(&mut self.nx_read)
    }

    /// The first file (or folder) shown is chosen. Whether there was one.
    pub(crate) fn nx_first(&mut self, folder: bool, cx: &mut Context<Self>) -> bool {
        let Some(vi) = self.visible.iter().position(|&i| self.entries[i as usize].is_dir() == folder) else { return false };
        self.select_only(vi);
        self.reveal_item(vi);
        cx.notify();
        true
    }

    /// How many are shown, and whether all of them are files.
    pub(crate) fn nx_count(&self) -> (usize, bool) {
        (self.visible.len(), self.visible.iter().all(|&i| !self.entries[i as usize].is_dir()))
    }

    /// The shown file at `path`, for its face.
    pub(crate) fn nx_find(&self, path: &std::path::Path) -> Option<crate::nx_mini::latest::Found> {
        let i = *self.selected.iter().find(|&&i| self.path_of(i).is_some_and(|p| p == path))?;
        Some(crate::nx_mini::latest::Found { dir: self.parent_of(i)?.to_path_buf(), entry: self.entries[i as usize].clone() })
    }

    pub(crate) fn nx_scroll(&self) -> ScrollHandle {
        self.scroll.0.borrow().base_handle.clone()
    }

    pub(crate) fn nx_images(&self) -> Entity<ImageCache> {
        self.images.clone()
    }

    /// A group's line: its name and how many.
    pub(super) fn nx_head(&self, label: &SharedString, n: usize, row: usize, height: Pixels, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let key = label.to_string();
        h_flex()
            .id(("mini-group", row)).h(height).px_1p5().pb_1().gap_2().items_end().text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD).text_color(hexa(INK, 0.92)).cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| this.select_group(&key, cx)))
            .child(crate::i18n::td(label))
            .child(div().font_weight(FontWeight::NORMAL).text_color(p.text_secondary).child(n.to_string()))
            .into_any_element()
    }
}

/// What a screen reader's "select" does to the tile at `vi`: chooses it, as an arrow key does. Not a press at the tile's middle, which is
/// GPUI's own answer: the middle of a tile cut by the list's end is on the green button.
pub(super) fn read(vi: usize, cx: &Context<FolderView>) -> impl FnMut(Option<&accesskit::ActionData>, &mut Window, &mut App) + 'static {
    let me = cx.entity().downgrade();
    move |_, window, cx| {
        let _ = me.update(cx, |v, cx| {
            window.focus(&v.focus, cx);
            v.select_only(vi);
            v.nx_read = true;
            cx.notify();
        });
    }
}

/// The height of a row of tiles, for the names' line height.
pub(super) fn row_h(name_line: f32) -> f32 {
    TILE_H.max(TILE_FACE.1 + 17. + 2. * name_line)
}

#[cfg(test)]
mod tests {
    use super::super::acted_on_of;
    use super::{TILE_GAP, tile_w};

    #[test]
    fn enter_in_the_list_sends_what_is_marked_in_the_order_shown() {
        let shown = [9, 4, 7, 1];
        assert_eq!(acted_on_of(&[1, 9, 4].into(), false, Some(7), &shown), [9, 4, 1], "never the one the keyboard is on");
        assert!(acted_on_of(&[].into(), false, Some(7), &shown).is_empty(), "nothing marked is the green button");
    }

    #[test]
    fn six_tiles_fill_the_row_as_drawn_and_a_narrow_list_has_fewer() {
        for (avail, n) in [(710., 6), (590., 5), (100., 1), (1500., 12)] {
            let w = tile_w(avail);
            // upstream's own count of columns, from the width given to it
            assert_eq!((avail / (w + TILE_GAP)).floor() as usize, n, "{avail}: {w}");
        }
    }
}
