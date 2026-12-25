//! `inside`: a folder in pages that agree with each other.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rf_core::sort::natural_cmp;
use rf_core::{Entry, SortDir, SortKey, SortSpec};
use serde_json::json;

use crate::item::{Item, Row, folder, list, rev_text};
use crate::kind::Kind;
use crate::{Answer, Sort};

/// How a page is ordered and whether it has the hidden things.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Order {
    pub sort: Sort,
    pub desc: bool,
    pub hidden: bool,
}

/// A folder as the first page of a trip found it.
struct Kept {
    path: String,
    order: Order,
    /// `None`: its reading was cut.
    rev: Option<u64>,
    volume: u64,
    rows: Vec<Row>,
}

const KEEP: Duration = Duration::from_secs(60);
const FOLDERS: usize = 8;

#[derive(Default)]
struct Shelf {
    /// Each with when it was last asked for.
    kept: Vec<(Instant, Arc<Kept>)>,
    /// A thread is there to forget them.
    swept: bool,
}

/// The orders kept.
#[derive(Default)]
pub struct Pages(Mutex<Shelf>);

impl Pages {
    /// The first page (`from` 0) reads the folder; the next ones go on with what it found, whatever has changed since: their `rev` is the
    /// first one's. A next page whose order is no longer kept reads the folder again, and its `rev` tells.
    pub fn inside(self: &Arc<Self>, path: &str, from: usize, count: usize, order: Order, until: Instant) -> Answer {
        let dir = folder(path)?;
        let key = dir.to_string_lossy().to_lowercase();
        let kept = match self.kept(&key, order).filter(|_| from > 0) {
            Some(kept) => kept,
            None => self.read(&dir, key, order, count, until)?,
        };
        let items: Vec<_> = kept.rows.iter().skip(from).take(count).map(|r| Item::new(&dir.join(&*r.entry.name), r, kept.volume)).collect();
        let mut page = json!({"total": kept.rows.len(), "items": items, "rev": kept.rev.map(rev_text)});
        if kept.rev.is_none() {
            page["more"] = json!(true);
        }
        Ok(page)
    }

    fn kept(&self, path: &str, order: Order) -> Option<Arc<Kept>> {
        let mut all = self.0.lock();
        let (asked, kept) = all.kept.iter_mut().find(|(asked, k)| k.path == path && k.order == order && asked.elapsed() < KEEP)?;
        *asked = Instant::now();
        Some(kept.clone())
    }

    fn read(self: &Arc<Self>, dir: &Path, path: String, order: Order, count: usize, until: Instant) -> Result<Arc<Kept>, crate::Fail> {
        let listing = list(dir, until)?;
        let rev = listing.rev();
        // the folder has not changed: nor has its order
        if let Some(kept) = self.kept(&path, order).filter(|k| rev.is_some() && k.rev == rev) {
            return Ok(kept);
        }
        let rows = sorted(listing.rows, order);
        let kept = Arc::new(Kept { path, order, rev, volume: listing.volume, rows });
        let mut shelf = self.0.lock();
        let all = &mut shelf.kept;
        // every order of a folder that has changed goes
        all.retain(|(_, k)| k.path != kept.path || (k.rev == rev && k.order != order));
        if kept.rows.len() > count {
            if all.len() == FOLDERS {
                let oldest = all.iter().enumerate().min_by_key(|(_, (asked, _))| *asked).map_or(0, |(i, _)| i);
                all.swap_remove(oldest);
            }
            all.push((Instant::now(), kept.clone()));
            if !std::mem::replace(&mut shelf.swept, true) {
                self.forget_later();
            }
        }
        Ok(kept)
    }

    /// The big lists leave the memory when their minute is over, asked again or not. One thread, while there is something kept.
    fn forget_later(self: &Arc<Self>) {
        let pages = Arc::downgrade(self);
        let _ = std::thread::Builder::new().name("nx-door-pages".into()).spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(5));
                let Some(pages) = pages.upgrade() else { return };
                let mut shelf = pages.0.lock();
                shelf.kept.retain(|(asked, _)| asked.elapsed() < KEEP);
                if shelf.kept.is_empty() {
                    shelf.swept = false;
                    return;
                }
            }
        });
    }
}

/// In the order of the Explorer's own list: folders first, numbers by their value, equal ones by name.
fn sorted(rows: Vec<Row>, order: Order) -> Vec<Row> {
    let rows: Vec<Row> = rows.into_iter().filter(|r| order.hidden || !r.entry.is_hidden()).collect();
    let entries: Vec<Entry> = rows.iter().map(|r| r.entry.clone()).collect();
    let mut idx: Vec<u32> = (0..rows.len() as u32).collect();
    let dir = if order.desc { SortDir::Desc } else { SortDir::Asc };
    let key = match order.sort {
        Sort::Name => SortKey::Name,
        Sort::Modified => SortKey::Modified,
        Sort::Size => SortKey::Size,
        Sort::Kind => SortKey::Type,
    };
    if order.sort == Sort::Kind {
        // (the Explorer's Type is the extension; the door's kind is wider)
        idx.sort_unstable_by(|&x, &y| {
            let (a, b) = (&entries[x as usize], &entries[y as usize]);
            let by_kind = Kind::of(a.is_dir(), &a.ext).cmp(&Kind::of(b.is_dir(), &b.ext)).then_with(|| natural_cmp(&a.name, &b.name));
            b.is_dir().cmp(&a.is_dir()).then(if order.desc { by_kind.reverse() } else { by_kind })
        });
    } else {
        SortSpec { key, dir, ..Default::default() }.sort_indices(&entries, &mut idx);
    }
    idx.into_iter().map(|i| rows[i as usize].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, ask, door, names, touch};

    #[test]
    fn pages_of_1203_files_agree_while_a_file_is_added() {
        let folder = Folder::new();
        for i in 0..1203 {
            folder.file(&format!("file {i}.txt"), b"");
        }
        let door = door();
        let page = |from: usize| ask(&door, json!({"cmd": "inside", "path": folder.path, "from": from, "count": 500}));
        let first = page(0);
        folder.file("file 0 added.txt", b"");
        let pages = [first, page(500), page(1000), page(1500)];
        let all: Vec<String> = pages.iter().flat_map(|p| names(&p["items"])).collect();
        // numbers by their value: 2 before 10
        assert_eq!(all, (0..1203).map(|i| format!("file {i}.txt")).collect::<Vec<_>>());
        for p in &pages {
            assert_eq!((&p["total"], &p["rev"]), (&json!(1203), &pages[0]["rev"]));
        }
        // the next trip sees it, under another rev, and the old order is gone
        let again = page(0);
        assert_eq!(again["total"], 1204);
        assert_ne!(again["rev"], pages[0]["rev"]);
        assert_eq!(page(1000)["rev"], again["rev"]);
        assert_eq!(door.pages.0.lock().kept.len(), 1);
        // the same folder untouched is the same order, not a new one
        let kept = door.pages.0.lock().kept[0].1.clone();
        page(0);
        assert!(Arc::ptr_eq(&kept, &door.pages.0.lock().kept[0].1));
    }

    #[test]
    fn every_order_and_its_reverse() {
        let folder = Folder::new();
        folder.dir("dir 10");
        folder.dir("dir 2");
        for (i, (name, size)) in [("b.txt", 5), ("a10.zip", 1), ("a2.jpg", 9), ("c.jpg", 5)].iter().enumerate() {
            touch(&folder.file(name, &vec![0; *size]), 1_700_000_000 - i as u64);
        }
        let door = door();
        let files = |sort: &str, desc: bool| {
            let all = names(&ask(&door, json!({"cmd": "inside", "path": folder.path, "sort": sort, "desc": desc}))["items"]);
            assert!(all[..2].iter().all(|n| n.starts_with("dir")), "folders first: {all:?}");
            all[2..].join(" ")
        };
        assert_eq!(files("name", false), "a2.jpg a10.zip b.txt c.jpg");
        assert_eq!(files("name", true), "c.jpg b.txt a10.zip a2.jpg");
        assert_eq!(files("modified", false), "c.jpg a2.jpg a10.zip b.txt");
        assert_eq!(files("modified", true), "b.txt a10.zip a2.jpg c.jpg");
        assert_eq!(files("size", false), "a10.zip b.txt c.jpg a2.jpg");
        assert_eq!(files("size", true), "a2.jpg c.jpg b.txt a10.zip");
        assert_eq!(files("kind", false), "a2.jpg c.jpg b.txt a10.zip");
        assert_eq!(files("kind", true), "a10.zip b.txt c.jpg a2.jpg");
        // a folder that fits in its page is not kept
        assert!(door.pages.0.lock().kept.is_empty());
    }

    #[test]
    fn at_most_eight_folders_are_kept() {
        let folder = Folder::new();
        let door = door();
        for i in 0..10 {
            let dir = folder.dir(&i.to_string());
            std::fs::write(dir.join("a"), b"").unwrap();
            std::fs::write(dir.join("b"), b"").unwrap();
            ask(&door, json!({"cmd": "inside", "path": dir, "count": 1}));
        }
        let mut kept: Vec<_> = door.pages.0.lock().kept.iter().map(|(_, k)| k.path.chars().last().unwrap()).collect();
        kept.sort_unstable();
        assert_eq!(kept, ['2', '3', '4', '5', '6', '7', '8', '9']);
    }
}
