//! `look`: what a folder is at a glance.

use std::path::Path;
use std::time::Instant;

use rf_core::SortSpec;
use rf_win::KnownFolder;
use serde_json::{Map, Value, json};

use crate::Answer;
use crate::item::{Item, Listing, Row, folder, list, rev_text};
use crate::kind::{Facts, Kind, shape};

const NEWEST: usize = 3;

pub fn look(path: &str, most: usize, until: Instant) -> Answer {
    let dir = folder(path)?;
    let downloads = KnownFolder::Downloads.path().is_some_and(|d| rf_win::known::same_folder(&d, &dir));
    Ok(glance(&dir, &list(&dir, until)?, most, downloads))
}

fn glance(dir: &Path, listing: &Listing, most: usize, downloads: bool) -> Value {
    let shown: Vec<&Row> = listing.rows.iter().filter(|r| !r.entry.is_hidden()).collect();
    let mut count = [0usize; Kind::ALL.len()];
    for row in &shown {
        count[Kind::of(row.entry.is_dir(), &row.entry.ext) as usize] += 1;
    }
    let of = |kind: Kind| count[kind as usize];
    let facts = Facts {
        downloads,
        git: listing.rows.iter().any(|r| &*r.entry.name == ".git"),
        things: shown.len(),
        files: shown.len() - of(Kind::Folder),
        pictures: of(Kind::Image) + of(Kind::Video),
        audio: of(Kind::Audio),
    };
    let item = |row: &&Row| Item::new(&dir.join(&*row.entry.name), row, listing.volume);
    let names = SortSpec::default();
    let mut newest: Vec<&Row> = shown.iter().copied().filter(|r| !r.entry.is_dir()).collect();
    first(&mut newest, NEWEST, |a, b| b.entry.modified_ms.cmp(&a.entry.modified_ms).then_with(|| names.compare(&a.entry, &b.entry)));
    let mut items = shown;
    first(&mut items, most, |a, b| names.compare(&a.entry, &b.entry));
    json!({
        "total": facts.things,
        "kinds": Kind::ALL.iter().map(|&(kind, name)| (name.to_string(), json!(of(kind)))).collect::<Map<_, _>>(),
        "shape": shape(facts),
        "newest": newest.iter().map(item).collect::<Vec<_>>(),
        "items": items.iter().map(item).collect::<Vec<_>>(),
        "rev": listing.rev().map(rev_text),
        "more": listing.cut,
    })
}

/// Keeps the first `n` in order, without sorting the rest (a hundred thousand names are sorted for a page, not for a card).
fn first<T>(all: &mut Vec<T>, n: usize, compare: impl Fn(&T, &T) -> std::cmp::Ordering) {
    if n < all.len() {
        if n > 0 {
            all.select_nth_unstable_by(n - 1, &compare);
        }
        all.truncate(n);
    }
    all.sort_unstable_by(compare);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, ask, door, far, names, touch};
    use rf_core::attrs;

    #[test]
    fn a_folder_at_a_glance() {
        let folder = Folder::new();
        for (i, name) in ["10.jpg", "2.jpg", "1.jpg", "song.mp3", "notes.txt", "clip.mp4"].iter().enumerate() {
            touch(&folder.file(name, b"abc"), 1_700_000_000 + i as u64);
        }
        folder.dir("zeta");
        crate::testing::set_attributes(&folder.file("unseen.jpg", b""), attrs::HIDDEN);
        let door = door();
        let look = ask(&door, json!({"cmd": "look", "path": folder.path, "most": 4}));
        assert_eq!((&look["total"], &look["shape"], &look["more"]), (&json!(7), &json!("cards"), &json!(false)));
        assert_eq!(look["kinds"], json!({"folder": 1, "image": 3, "video": 1, "audio": 1, "document": 1, "code": 0, "archive": 0, "app": 0, "other": 0}));
        assert_eq!(names(&look["items"]), ["zeta", "1.jpg", "2.jpg", "10.jpg"]);
        assert_eq!(names(&look["newest"]), ["clip.mp4", "notes.txt", "song.mp3"]);
        assert_eq!(look["newest"][0]["modified"], 1_700_000_005_000_i64);
        assert_eq!((&look["items"][0]["size"], &look["items"][1]["size"]), (&json!(null), &json!(3)));
        // the same rev as a page of it, and none for the items when none are asked for
        assert_eq!(ask(&door, json!({"cmd": "inside", "path": folder.path}))["rev"], look["rev"]);
        assert_eq!(ask(&door, json!({"cmd": "look", "path": folder.path, "most": 0}))["items"], json!([]));
    }

    #[test]
    fn downloads_and_git_have_their_shapes_and_a_cut_look_says_more() {
        let folder = Folder::new();
        for i in 0..6 {
            folder.file(&format!("{i}.png"), b"");
        }
        let listing = list(&folder.path, far()).unwrap();
        assert_eq!(glance(&folder.path, &listing, 1, false)["shape"], "player");
        assert_eq!(glance(&folder.path, &listing, 1, true)["shape"], "time");
        crate::testing::set_attributes(&folder.dir(".git"), attrs::HIDDEN);
        assert_eq!(glance(&folder.path, &list(&folder.path, far()).unwrap(), 1, false)["shape"], "table");
        let cut = glance(&folder.path, &list(&folder.path, Instant::now()).unwrap(), 1, false);
        assert_eq!((&cut["more"], &cut["rev"]), (&json!(true), &json!(null)));
    }
}
