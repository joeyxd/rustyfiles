//! nx: What the door's looks (crate nx-door) ask of the running Explorer. The settings live on the drawing loop, so the two that a look
//! needs are copied when they change and read from here.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::App;
use nx_door::{Door, Sources};
use parking_lot::Mutex;
use rf_win::{Drive, KnownFolder};

use crate::settings::Settings;

#[derive(Clone, Default)]
struct Chosen {
    /// `None`: he never touched them, and the known folders are pinned.
    pinned: Option<Vec<PathBuf>>,
    names_index: bool,
}

struct Running(Arc<Mutex<Chosen>>);

pub(crate) fn door(cx: &mut App) -> Arc<Door> {
    let chosen = Arc::new(Mutex::new(Chosen::default()));
    let kept = chosen.clone();
    let take = move |cx: &mut App| {
        let s = cx.global::<Settings>();
        *kept.lock() = Chosen { pinned: s.pinned.clone(), names_index: s.name_index };
    };
    take(cx);
    cx.observe_global::<Settings>(take).detach();
    Door::new(Running(chosen))
}

impl Sources for Running {
    fn known_title(&self, folder: KnownFolder) -> String {
        crate::i18n::td(folder.title())
    }

    fn drive_title(&self, drive: &Drive) -> String {
        crate::places::drive_name(drive)
    }

    /// As the sidebar has them (`Places::refresh`, `places::pin_title`).
    fn pinned(&self) -> Vec<(String, PathBuf)> {
        let known = rf_win::known_folders();
        let pins = self.0.lock().pinned.clone().unwrap_or_else(|| known.iter().map(|(_, path)| path.clone()).collect());
        let title = |path: &PathBuf| match known.iter().find(|(_, p)| p == path) {
            Some((folder, _)) => self.known_title(*folder),
            None => rf_win::localized::label_if_known(path).map_or_else(|| rf_core::history::pin_name(path), |label| label.to_string()),
        };
        pins.into_iter().map(|path| (title(&path), path)).collect()
    }

    /// (not `folder_history::listed`: that one sets the sidebar's own list, and keeps its rows in place instead of newest first)
    fn last_folders(&self, most: usize) -> Vec<PathBuf> {
        crate::folder_history::latest(&crate::folder_history::snapshot(), most, &[])
    }

    fn alias(&self, text: &str) -> Option<String> {
        crate::aliases::resolve(text)
    }

    fn index_on(&self) -> bool {
        self.0.lock().names_index
    }

    fn scorer(&self, words: &str) -> Box<dyn Fn(&str) -> Option<i32> + Sync> {
        let words = crate::quick_search::fold(words);
        Box::new(move |name| crate::quick_search::score(name, &words))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nx_door_pins_are_the_known_folders_until_he_chooses_and_words_score_as_the_search_does() {
        let chosen = Arc::new(Mutex::new(Chosen::default()));
        let running = Running(chosen.clone());
        assert_eq!(running.pinned().len(), rf_win::known_folders().len());
        assert!(!running.index_on());
        *chosen.lock() = Chosen { pinned: Some(vec![r"C:\work\Test".into()]), names_index: true };
        assert_eq!(running.pinned(), [("Test".to_string(), PathBuf::from(r"C:\work\Test"))]);
        assert!(running.index_on());
        let score = running.scorer("CANCION");
        assert!(score("canción.mp3") > score("mi canción.mp3") && score("mi canción.mp3").is_some());
        assert_eq!(score("other.mp3"), None);
        for (typed, name) in [("diseno", "Diseño final.psd"), ("musica", "Música.lnk"), ("ultimo indice", "último índice.docx"), ("diseño", "diseno.txt")] {
            assert!(running.scorer(typed)(name).is_some(), "{typed} -> {name}");
        }
    }

    #[test]
    fn nx_door_leaves_the_old_verbs_to_the_loop() {
        let door = Door::new(Running(Arc::default()));
        let soon = std::time::Instant::now() + std::time::Duration::from_secs(5);
        for cmd in ["state", "open", "arrange", "icon", "undo", "close"] {
            assert_eq!(door.answer(&format!(r#"{{"cmd":"{cmd}"}}"#), soon, &|| false), None);
        }
        assert!(door.answer(r#"{"cmd":"look"}"#, soon, &|| false).unwrap().contains("bad_request"));
    }
}
