//! `places`: where a person starts from.

use std::sync::Arc;
use std::time::Instant;

use parking_lot::{Condvar, Mutex};
use rf_win::{Drive, DriveKind, KnownFolder, drives};
use serde_json::{Value, json};

use crate::{Answer, Sources};

const KNOWN: [(KnownFolder, &str); 7] = [
    (KnownFolder::Downloads, "downloads"),
    (KnownFolder::Documents, "documents"),
    (KnownFolder::Pictures, "images"),
    (KnownFolder::Videos, "videos"),
    (KnownFolder::Music, "music"),
    (KnownFolder::Desktop, "desktop"),
    (KnownFolder::Profile, "home"),
];
const LAST: usize = 8;

/// The drives as they were last read. A disk that sleeps answers after seconds and holds the whole list back, so they are asked once
/// for everybody, and who cannot wait gets what is known.
#[derive(Default)]
pub struct Drives {
    seen: Mutex<Seen>,
    came: Condvar,
}

#[derive(Default)]
struct Seen {
    last: Vec<Drive>,
    answers: u64,
    asking: bool,
}

impl Drives {
    /// The drives, and whether they had to be told without their answer.
    fn read(self: &Arc<Self>, until: Instant, ask: fn() -> Vec<Drive>) -> (Vec<Drive>, bool) {
        let mut seen = self.seen.lock();
        if !seen.asking {
            let all = self.clone();
            seen.asking = std::thread::Builder::new().name("nx-door-drives".into()).spawn(move || {
                let last = ask();
                let mut seen = all.seen.lock();
                *seen = Seen { last, answers: seen.answers + 1, asking: false };
                all.came.notify_all();
            }).is_ok();
        }
        let before = seen.answers;
        while seen.answers == before {
            if self.came.wait_until(&mut seen, until).timed_out() {
                break;
            }
        }
        if seen.answers != before {
            return (seen.last.clone(), false);
        }
        let listed = !(drives::hidden() | drives::policy_hidden());
        let there = drives::letters_of_mask(listed).into_iter().filter(|&l| drives::letter_present(l));
        let known = |l: char| seen.last.iter().find(|d| d.letter == l).cloned();
        (there.map(|letter| known(letter).unwrap_or_else(|| Drive {
            root: format!("{letter}:\\").into(), letter, label: String::new(), kind: drives::kind_of(letter), total: 0, free: 0,
            fs: String::new(), external: false, no_media: false,
        })).collect(), true)
    }
}

pub fn places(sources: &dyn Sources, drives: &Arc<Drives>, until: Instant) -> Answer {
    let mut places: Vec<Value> = KNOWN.iter().filter_map(|&(folder, name)| {
        Some(json!({"group": "known", "name": name, "title": sources.known_title(folder), "path": folder.path()?}))
    }).collect();
    let pinned = sources.pinned();
    let last = sources.last_folders(LAST);
    let (drives, more) = drives.read(until, drives::visible_drives);
    places.extend(drives.iter().map(|d| {
        let kind = match d.kind {
            DriveKind::Fixed => "fixed",
            DriveKind::Removable => "removable",
            DriveKind::Network => "network",
            DriveKind::Optical => "optical",
            DriveKind::RamDisk => "ram",
            DriveKind::Unknown => "unknown",
        };
        let ready = !d.no_media && d.total > 0;
        json!({"group": "drive", "title": sources.drive_title(d), "path": d.root, "kind": kind, "free": d.free, "size": d.total, "ready": ready})
    }));
    places.extend(pinned.into_iter().map(|(title, path)| json!({"group": "pinned", "title": title, "path": path})));
    let mut out = json!({"places": places, "last": last});
    if more {
        out["more"] = json!(true);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{TestSources, ask, door_with};

    #[test]
    fn a_disk_that_sleeps_does_not_take_the_other_drives_with_it() {
        fn slow() -> Vec<Drive> {
            std::thread::sleep(std::time::Duration::from_millis(400));
            drives::visible_drives()
        }
        let (all, soon) = (Arc::new(Drives::default()), || Instant::now() + std::time::Duration::from_millis(50));
        let system = |list: &[Drive]| list.iter().find(|d| d.letter == 'C').map(|d| d.total);
        // nothing known yet: the letter alone; a second question does not ask the disks again
        for _ in 0..2 {
            let (list, more) = all.read(soon(), slow);
            assert_eq!((system(&list), more), (Some(0), true));
        }
        let (list, more) = all.read(crate::testing::far(), slow);
        assert!(system(&list) > Some(0) && !more);
        assert_eq!(all.seen.lock().answers, 1);
        // from then on what was last read is told at once
        let (list, more) = all.read(soon(), slow);
        assert!(system(&list) > Some(0) && more);
    }

    #[test]
    fn known_folders_drives_pins_and_the_last_ones() {
        let sources = TestSources { last: Box::new(|| vec![r"C:\b".into(), r"C:\a".into()]), ..Default::default() };
        let reply = ask(&door_with(sources), json!({"cmd": "places"}));
        let all = reply["places"].as_array().unwrap();
        let of = |group: &str| all.iter().filter(|p| p["group"] == group).collect::<Vec<_>>();
        assert!(of("known").iter().any(|p| p["name"] == "downloads"), "{reply}");
        assert!(of("drive").iter().any(|p| p["ready"] == true && p["size"].as_u64() > p["free"].as_u64()));
        assert_eq!(of("pinned"), [&json!({"group": "pinned", "title": "Pin", "path": r"C:\pin"})]);
        assert!(all.iter().all(|p| p["title"].is_string() && p["path"].is_string()));
        assert_eq!(reply["last"], json!([r"C:\b", r"C:\a"]));
    }
}
