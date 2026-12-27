//! "Lo último que sirve aquí": the newest files of the usual places that the program takes. One job off the drawing thread, from the
//! places' own lists (never a walk of the disk). Nothing here writes a name to a log.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rf_core::Entry;

/// From the question to the row, or no row this time.
pub(crate) const SOON: Duration = Duration::from_millis(200);
/// For the page, once somebody asked for it.
pub(crate) const PAGE: Duration = Duration::from_secs(3);
pub(crate) const CARDS: usize = 3;
pub(crate) const TILES: usize = 24;

#[derive(Clone, Debug)]
pub(crate) struct Found {
    pub dir: PathBuf,
    pub entry: Entry,
}

impl Found {
    pub fn path(&self) -> PathBuf {
        self.dir.join(&*self.entry.name)
    }

    /// When it came here: a file copied or moved in keeps its old date of change, so the later of the two.
    pub fn when(&self) -> i64 {
        self.entry.modified_ms.max(self.entry.created_ms)
    }
}

/// A whole file of his, on this PC: no folder, nothing hidden, no half of a download, nothing that opening would have to fetch.
fn counts(e: &Entry) -> bool {
    !e.is_dir() && !e.is_hidden() && !e.is_system() && !e.is_cloud_placeholder() && !matches!(&*e.ext, "crdownload" | "part" | "partial" | "tmp" | "download")
}

pub(crate) fn fits(name: &str, spec: &str) -> bool {
    spec.trim().is_empty() || nitro_explorer_dialog::proto::matches(spec, name)
}

/// Those of `all` that the file type `spec` takes, in the same order.
pub(crate) fn fitting(all: &[Found], spec: &str) -> Vec<Found> {
    all.iter().filter(|f| fits(&f.entry.name, spec)).cloned().collect()
}

/// The files of the top level of `dirs`, the newest first. `None` when `until` came before the end.
pub(crate) fn scan(dirs: &[PathBuf], until: Instant) -> Option<Vec<Found>> {
    let mut all = Vec::new();
    for dir in dirs {
        // (a folder that is not there, or may not be read, only gives nothing)
        let _ = rf_win::list_dir(dir, 512, &|| Instant::now() >= until, &mut |some| {
            all.extend(some.into_iter().filter(counts).map(|entry| Found { dir: dir.clone(), entry }));
        });
        if Instant::now() >= until {
            return None;
        }
    }
    Some(newest_first(all))
}

fn newest_first(mut all: Vec<Found>) -> Vec<Found> {
    all.sort_by_key(|f| std::cmp::Reverse(f.when()));
    all
}

/// The folders asked: the usual places and the screenshots inside Pictures, each once, none on the network.
pub(crate) fn folders(places: &[super::ask::Place], shots: &Path) -> Vec<PathBuf> {
    use super::ask::{Spot, key};
    let usual = places.iter().filter(|p| !matches!(p.spot, Spot::Latest | Spot::Drive | Spot::Been)).map(|p| p.path.clone());
    let mut out: Vec<PathBuf> = Vec::new();
    for p in usual.chain([shots.to_path_buf()]) {
        if !p.as_os_str().is_empty() && !out.iter().any(|o| key(o) == key(&p)) && !rf_win::drives::is_network_path(&p) {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_core::{EntryKind, attrs};

    fn file(name: &str, modified: i64, created: i64, attr: u32) -> Found {
        Found { dir: r"C:\d".into(), entry: Entry::new(name, EntryKind::File, 1, modified, created, attr) }
    }

    #[test]
    fn the_three_newest_that_fit_are_whole_files_he_can_see() {
        let all: Vec<Found> = vec![
            file("old.png", 10, 10, 0),
            file("notes.txt", 99, 99, 0),
            file("moved in.jpg", 5, 80, 0),
            file("new.PNG", 90, 90, 0),
            file("half.png.crdownload", 95, 95, 0),
            file("half.part", 96, 96, 0),
            file("~x.tmp", 97, 97, 0),
            file("secret.png", 98, 98, attrs::HIDDEN),
            file("desktop.png", 98, 98, attrs::SYSTEM),
            file("cloud.png", 98, 98, attrs::OFFLINE),
            file("middle.webp", 50, 50, 0),
        ];
        let all = newest_first(all.into_iter().filter(|f| counts(&f.entry)).collect());
        let names = |spec: &str| fitting(&all, spec).iter().take(CARDS).map(|f| f.entry.name.to_string()).collect::<Vec<_>>();
        assert_eq!(names("*.png;*.jpg;*.webp"), ["new.PNG", "moved in.jpg", "middle.webp"]);
        assert_eq!(names("*.*"), ["notes.txt", "new.PNG", "moved in.jpg"]);
        assert_eq!(names(""), ["notes.txt", "new.PNG", "moved in.jpg"]);
        assert_eq!(names("*.pdf"), Vec::<String>::new());
    }

    #[test]
    fn only_the_top_of_a_folder_is_read_and_late_is_nothing() {
        let dir = std::env::temp_dir().join(format!("nx-mini-latest-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("inside")).unwrap();
        std::fs::write(dir.join("a.png"), "a").unwrap();
        std::fs::write(dir.join("inside").join("b.png"), "b").unwrap();
        let dirs = [dir.clone(), dir.join("not there")];
        let got = scan(&dirs, Instant::now() + Duration::from_secs(5)).unwrap();
        assert_eq!(got.iter().map(Found::path).collect::<Vec<_>>(), [dir.join("a.png")]);
        assert!(scan(&dirs, Instant::now()).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
