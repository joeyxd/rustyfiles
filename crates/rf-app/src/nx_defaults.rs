use crate::settings::Settings;
use rf_core::previewpane::PreviewPos;

pub const VERSION: u32 = 2;

pub fn apply(s: &mut Settings) {
    if s.nx_defaults >= VERSION {
        return;
    }
    if s.nx_defaults < 1 {
        first(s);
    }
    // 2: the Open / Save window is the mini, and the size kept was the old window's.
    s.picker_size = None;
    s.nx_defaults = VERSION;
}

fn first(s: &mut Settings) {
    s.dual_pane_new_tabs = true;
    s.reveal_single_pane = true;
    s.sidebar_tree = true;
    s.sidebar_tree_follow = true;
    s.preview_open = true;
    s.preview_position = PreviewPos::Bottom;
    s.columns.git = true;
    s.age_colors = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_load_enables_nitro_defaults() {
        // (migrate() leaves the defaults out of a test build, so the load's own step is called here)
        let mut s = Settings::parse_migrated(r#"
dual_pane_new_tabs = false
reveal_single_pane = false
sidebar_tree = false
sidebar_tree_follow = false
preview_open = false
preview_position = 'right'
age_colors = false
[columns]
git = false
"#).unwrap();
        apply(&mut s);
        assert!(s.dual_pane_new_tabs);
        assert!(s.reveal_single_pane);
        assert!(s.sidebar_tree);
        assert!(s.sidebar_tree_follow);
        assert!(s.preview_open);
        assert_eq!(s.preview_position, PreviewPos::Bottom);
        assert!(s.columns.git);
        assert!(s.age_colors);
        assert_eq!(s.nx_defaults, VERSION);
    }

    #[test]
    fn each_step_runs_once_for_who_has_not_had_it() {
        let mut s = Settings { nx_defaults: 1, age_colors: false, preview_open: false, picker_size: Some([1100, 700]), ..Settings::default() };
        apply(&mut s);
        assert!(!s.age_colors && !s.preview_open, "the first step does not come again");
        assert_eq!((s.picker_size, s.nx_defaults), (None, VERSION));
        s.picker_size = Some([800, 500]);
        apply(&mut s);
        assert_eq!(s.picker_size, Some([800, 500]), "the size he leaves the mini at stays");
    }

    #[test]
    fn second_apply_keeps_user_choice() {
        let mut s = Settings::default();
        apply(&mut s);
        s.dual_pane_new_tabs = false;
        apply(&mut s);
        assert!(!s.dual_pane_new_tabs);
    }

    #[test]
    fn current_and_newer_versions_keep_their_settings() {
        for nx_defaults in [VERSION, VERSION + 1] {
            let mut s = Settings { nx_defaults, age_colors: false, ..Settings::default() };
            let before = toml::to_string(&s).unwrap();
            apply(&mut s);
            assert_eq!(toml::to_string(&s).unwrap(), before);
        }
    }
}
