//! `gathered`: every picture, or every film, of this PC as one place (`gather.rs` has the rules). The list is made in memory from the names
//! index, on a thread of its own, when somebody asks and the one there is is some seconds old. It writes nothing, and never opens a file
//! that is only online.

use std::collections::HashMap;
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use image::metadata::Orientation;
use image::{ImageDecoder, ImageReader};
use parking_lot::Mutex;
use rf_core::attrs;
use rf_win::KnownFolder;
use rf_win::indexer::{self, State};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::gather::{EXTENSIONS, Found, Group, Rules, big_enough, Shot, by_month, by_place, face, film, noise, twins};
use crate::item::see_placeholders;
use crate::{Answer, Code, Sources, fail};

const KNOWN: [KnownFolder; 6] =
    [KnownFolder::Downloads, KnownFolder::Documents, KnownFolder::Pictures, KnownFolder::Videos, KnownFolder::Music, KnownFolder::Desktop];
/// How old a list may be when somebody asks: older, the next one is begun.
const FRESH: Duration = Duration::from_secs(5);
/// The most files of one ending that are taken from the index.
const MOST: usize = 200_000;
/// The pictures of a group's face.
const FACE: usize = 40;
/// Those of a face whose shape is read before the list is given: the page looks for a wide one among them.
const SHAPED: usize = 12;
const SLICE: u64 = 4096;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Which {
    Image,
    Video,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum By {
    #[default]
    Place,
    Month,
}

/// What was read of a file. It holds while the file has the same size and time.
#[derive(Clone, Copy, Default)]
struct Told {
    size: u64,
    modified: i64,
    sign: Option<u64>,
    /// `Some(None)`: it was looked into, and it does not say.
    shape: Option<Option<(u32, u32)>>,
}

struct List {
    rev: String,
    found: Vec<Found>,
    online: Vec<bool>,
    /// By which, then by place and by month.
    groups: [[Vec<Group>; 2]; 2],
}

impl List {
    fn groups(&self, which: Which, by: By) -> &[Group] {
        &self.groups[usize::from(which == Which::Video)][usize::from(by == By::Month)]
    }
}

#[derive(Default)]
struct Held {
    list: Option<Arc<List>>,
    at: Option<Instant>,
    making: bool,
}

#[derive(Default)]
pub struct Gathered {
    held: Mutex<Held>,
    told: Mutex<HashMap<String, Told>>,
}

/// One question of the page.
pub struct Asked<'a> {
    pub which: Which,
    pub by: By,
    pub key: Option<&'a str>,
    pub from: usize,
    pub count: usize,
}

impl Gathered {
    pub fn answer(self: &Arc<Self>, sources: &dyn Sources, asked: &Asked, until: Instant) -> Answer {
        let nothing = |state: &str| Ok(json!({"state": state, "rev": "", "total": 0, "groups": []}));
        let roots = indexer::status();
        let ready: Vec<String> = roots.iter().filter(|(_, state, ..)| *state == State::Ready).map(|(root, ..)| root.to_string_lossy().into_owned()).collect();
        // (switched on and not started yet, as in the seconds after a start: on its way)
        let coming = roots.is_empty() || roots.iter().any(|(_, state, ..)| *state == State::Building);
        if !sources.index_on() || ready.is_empty() && !coming {
            return nothing("off");
        }
        let list = self.held.lock().list.clone();
        if !ready.is_empty() {
            self.renew(ready, rules(sources), list.is_none());
        }
        match list {
            Some(list) => self.say(&list, asked, until),
            None => nothing("reading"),
        }
    }

    /// Begins a new list when there is none or it is not fresh, and nobody is making one.
    fn renew(self: &Arc<Self>, roots: Vec<String>, rules: Rules, first: bool) {
        let mut held = self.held.lock();
        if held.making || !first && held.at.is_some_and(|at| at.elapsed() < FRESH) {
            return;
        }
        let all = self.clone();
        held.making = std::thread::Builder::new().name("nx-door-gather".into()).spawn(move || {
            see_placeholders();
            let list = all.make(names(&roots), &rules);
            let mut held = all.held.lock();
            // (the index may be busy with something else for a moment: that is not a PC without pictures)
            if let Some(list) = list {
                held.list = Some(Arc::new(list));
            }
            (held.at, held.making) = (Some(Instant::now()), false);
        }).is_ok();
    }

    fn make(&self, names: Option<Vec<String>>, rules: &Rules) -> Option<List> {
        let mut found = Vec::new();
        let mut online = Vec::new();
        for path in names?.into_iter().filter(|path| !noise(path, rules)) {
            let Some(film) = film(&path) else { continue };
            let Ok(m) = std::fs::symlink_metadata(&path) else { continue };
            if !m.is_file() || !big_enough(film, m.len()) {
                continue;
            }
            online.push(m.file_attributes() & (attrs::OFFLINE | attrs::RECALL_ON_OPEN | attrs::RECALL_ON_DATA_ACCESS) != 0);
            found.push(Found { path, film, size: m.len(), modified: rf_core::format::filetime_to_unix_ms(m.last_write_time()) });
        }
        let known = |f: &Found, told: &HashMap<String, Told>| told.get(&f.path).copied().filter(|t| (t.size, t.modified) == (f.size, f.modified));
        let mut kept: HashMap<String, Told> = {
            let told = self.told.lock();
            found.iter().map(|f| (f.path.clone(), known(f, &told).unwrap_or(Told { size: f.size, modified: f.modified, ..Default::default() }))).collect()
        };
        let mut signs = HashMap::new();
        for i in twins(&found).into_iter().filter(|&i| !online[i]) {
            let Some(told) = kept.get_mut(&found[i].path) else { continue };
            if told.sign.is_none() {
                told.sign = sign(&found[i]);
            }
            signs.extend(told.sign.map(|s| (i, s)));
        }
        let groups = [false, true].map(|film| {
            let places = by_place(&found, &signs, rules, film);
            let months = by_month(&places, &found, &month);
            [places, months]
        });
        for i in groups[0][0].iter().flat_map(|g| face(&found, g, SHAPED)).filter(|&i| !online[i]) {
            if let Some(told) = kept.get_mut(&found[i].path).filter(|t| t.shape.is_none()) {
                told.shape = Some(shape(&found[i].path));
            }
        }
        let mut rev = DefaultHasher::new();
        for f in &found {
            (&f.path, f.size, f.modified).hash(&mut rev);
        }
        {
            // (what a page read meanwhile is kept)
            let mut told = self.told.lock();
            for (path, now) in &mut kept {
                if let Some(was) = told.get(path).filter(|t| (t.size, t.modified) == (now.size, now.modified)) {
                    now.shape = now.shape.or(was.shape);
                }
            }
            *told = kept;
        }
        Some(List { rev: format!("{:016x}", rev.finish()), found, online, groups })
    }

    fn say(&self, list: &List, asked: &Asked, until: Instant) -> Answer {
        let groups = list.groups(asked.which, asked.by);
        let Some(key) = asked.key else {
            let all: Vec<Value> = groups.iter().map(|g| {
                let items: Vec<Value> = face(&list.found, g, FACE).into_iter().filter_map(|i| {
                    let homes = g.shots.iter().find(|s| s.at == i)?.homes;
                    Some(self.shot(list, i, homes, None))
                }).collect();
                json!({"key": g.key, "name": g.name, "path": g.path, "known": g.known, "total": g.total(), "dirs": g.dirs, "bytes": g.bytes, "date": g.date, "items": items})
            }).collect();
            return Ok(json!({"state": "ready", "rev": list.rev, "total": groups.iter().map(Group::total).sum::<usize>(), "groups": all}));
        };
        let group = groups.iter().find(|g| g.key == key).ok_or_else(|| fail(Code::Gone, "That place holds no pictures any more"))?;
        let page = group.shots.iter().skip(asked.from).take(asked.count);
        // (one that is gone since the list was made is left out, and the next question begins a new list)
        let there = |s: &&Shot| std::fs::symlink_metadata(&list.found[s.at].path).is_ok();
        let items: Vec<Value> = page.clone().filter(there).map(|s| self.shot(list, s.at, s.homes, Some(until))).collect();
        if items.len() < page.len() {
            self.held.lock().at = None;
        }
        Ok(json!({"state": "ready", "rev": list.rev, "total": group.total(), "items": items, "next": asked.from + page.len()}))
    }

    /// One picture as an item of the door. Its shape is read here only `until` then.
    fn shot(&self, list: &List, i: usize, homes: u32, until: Option<Instant>) -> Value {
        let f = &list.found[i];
        let told = self.told.lock().get(&f.path).copied().filter(|t| (t.size, t.modified) == (f.size, f.modified)).and_then(|t| t.shape);
        let read = until.is_some_and(|until| Instant::now() < until) && !f.film && !list.online[i];
        let shape = told.unwrap_or_else(|| {
            let shape = read.then(|| shape(&f.path))?;
            if let Some(t) = self.told.lock().get_mut(&f.path).filter(|t| (t.size, t.modified) == (f.size, f.modified)) {
                t.shape = Some(shape);
            }
            shape
        });
        let name = f.path.rsplit('\\').next().unwrap_or(&f.path);
        let ext = name.rsplit_once('.').map(|(_, ext)| ext.to_lowercase());
        json!({
            "path": f.path, "name": name, "kind": if f.film { "video" } else { "image" }, "dir": false, "ext": ext, "size": f.size, "modified": f.modified,
            "hidden": false, "link": false, "online_only": list.online[i], "id": null, "homes": homes, "w": shape.map(|s| s.0), "h": shape.map(|s| s.1),
        })
    }
}

fn rules(sources: &dyn Sources) -> Rules {
    let text = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
    Rules {
        home: KnownFolder::Profile.path().map(text).unwrap_or_default(),
        known: KNOWN.iter().filter_map(|&k| Some((text(k.path()?), sources.known_title(k)))).collect(),
    }
}

/// Every name with one of the endings, from the index alone. `None`: it did not answer.
fn names(roots: &[String]) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for root in roots {
        for ext in EXTENSIONS {
            out.extend(indexer::search(&format!("*.{ext}"), Path::new(root), false, MOST)?.into_iter().map(|p| p.to_string_lossy().into_owned()));
        }
    }
    out.sort_unstable();
    out.dedup();
    Some(out)
}

/// A file's beginning, middle and end: two of the same size with the same three slices are the same picture.
fn sign(f: &Found) -> Option<u64> {
    let mut file = File::open(&f.path).ok()?;
    let mut hash = DefaultHasher::new();
    for at in [0, f.size / 2, f.size.saturating_sub(SLICE)] {
        let mut slice = Vec::with_capacity(SLICE as usize);
        file.seek(SeekFrom::Start(at)).ok()?;
        (&mut file).take(SLICE).read_to_end(&mut slice).ok()?;
        slice.hash(&mut hash);
    }
    Some(hash.finish())
}

/// Width and height as it is seen, from its first bytes: a photo from a phone may lie on its side and say so.
fn shape(path: &str) -> Option<(u32, u32)> {
    let mut decoder = ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    let turned = matches!(decoder.orientation(), Ok(Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH));
    (w > 0 && h > 0).then_some(if turned { (h, w) } else { (w, h) })
}

/// `2026-12`, as the person's clock has it.
fn month(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m").to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, ask, code, door, far, png};
    use serde_json::json;

    fn asked(which: Which, by: By, key: Option<&str>) -> Asked<'_> {
        Asked { which, by, key, from: 0, count: 200 }
    }

    /// A picture of at least 60 KB: a small one with more behind it, as cameras write them.
    fn photo(w: u32, h: u32, more: u8) -> Vec<u8> {
        let mut bytes = png(w, h, 255);
        bytes.resize(70_000, more);
        bytes
    }

    #[test]
    fn with_the_index_off_it_says_so_and_bad_questions_are_refused() {
        let door = door();
        assert_eq!(ask(&door, json!({"cmd": "gathered", "kind": "image"})), json!({"ok": true, "state": "off", "rev": "", "total": 0, "groups": []}));
        for bad in [json!({"cmd": "gathered"}), json!({"cmd": "gathered", "kind": "audio"}), json!({"cmd": "gathered", "kind": "image", "by": "year"}), json!({"cmd": "gathered", "kind": "image", "count": 501}), json!({"cmd": "gathered", "kind": "image", "extra": 1})] {
            assert_eq!(code(&ask(&door, bad.clone())), "bad_request", "{bad}");
        }
    }

    #[test]
    fn a_disk_of_pictures_is_told_as_places_months_and_pages() {
        let folder = Folder::new();
        let base = folder.path.join("Ana");
        for dir in [r"Pictures\Playa", r"Proyecto\deep", "AppData"] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
        }
        let at = |name: &str, bytes: &[u8]| {
            std::fs::write(base.join(name), bytes).unwrap();
            base.join(name).to_string_lossy().into_owned()
        };
        let mut names = vec![at(r"Pictures\Playa\copy.png", &photo(30, 20, 1)), at(r"Pictures\one.png", &photo(30, 20, 1)), at(r"Pictures\two.png", &photo(20, 30, 2)), at(r"Pictures\three.png", &photo(20, 30, 3))];
        names.extend([at(r"AppData\no.png", &photo(9, 9, 4)), at(r"Pictures\small.png", b"icon"), at(r"Pictures\broken.png", &[7; 70_000]), at(r"Proyecto\deep\film.mp4", &[1; 300_000]), at(r"Proyecto\gone.png", &photo(9, 9, 5))]);
        std::fs::remove_file(names.last().unwrap()).unwrap();
        let rules = Rules { home: base.to_string_lossy().into_owned(), known: vec![(base.join("Pictures").to_string_lossy().into_owned(), "Imágenes".into())] };
        let all = Gathered::default();
        assert!(all.make(None, &rules).is_none(), "an index that does not answer gives no list");
        let list = all.make(Some(names.clone()), &rules).unwrap();
        let places = all.say(&list, &asked(Which::Image, By::Place, None), far()).unwrap();
        assert_eq!((&places["state"], &places["total"], places["groups"].as_array().unwrap().len()), (&json!("ready"), &json!(4), 1), "{places}");
        let one = &places["groups"][0];
        assert_eq!((&one["name"], &one["known"], &one["total"], one["items"].as_array().unwrap().len()), (&json!("Imágenes"), &json!(true), &json!(4), 4));
        let key = one["key"].as_str().unwrap();
        let page = all.say(&list, &asked(Which::Image, By::Place, Some(key)), far()).unwrap();
        let of = |name: &str| page["items"].as_array().unwrap().iter().find(|i| i["name"] == name).unwrap_or_else(|| panic!("{name} in {page}")).clone();
        assert_eq!((&of("one.png")["homes"], &of("one.png")["w"], &of("one.png")["h"]), (&json!(2), &json!(30), &json!(20)), "the copy is not another picture");
        assert_eq!((&of("two.png")["homes"], &of("two.png")["w"], &of("two.png")["kind"], &of("two.png")["id"]), (&json!(1), &json!(20), &json!("image"), &json!(null)));
        assert_eq!(&of("broken.png")["w"], &json!(null));
        let second = all.say(&list, &Asked { from: 3, ..asked(Which::Image, By::Place, Some(key)) }, far()).unwrap();
        assert_eq!((second["items"].as_array().unwrap().len(), &second["items"][0]), (1, &page["items"][3]));
        assert_eq!((&page["next"], &second["next"]), (&json!(4), &json!(4)));
        assert_eq!(all.say(&list, &asked(Which::Image, By::Place, Some("no")), far()).unwrap_err().code, Code::Gone);
        let films = all.say(&list, &asked(Which::Video, By::Place, None), far()).unwrap();
        assert_eq!((&films["total"], &films["groups"][0]["name"], &films["groups"][0]["items"][0]["kind"]), (&json!(1), &json!("Proyecto"), &json!("video")));
        let months = all.say(&list, &asked(Which::Image, By::Month, None), far()).unwrap();
        let (key, ms) = (months["groups"][0]["key"].as_str().unwrap(), months["groups"][0]["date"].as_i64().unwrap());
        assert!(key.len() == 7 && key == month(ms) && months["groups"][0]["path"].is_null() && months["total"] == 4, "{months}");

        // One that is gone meanwhile is left out of its page, and the page after it begins where it did.
        std::fs::remove_file(base.join(r"Pictures\three.png")).unwrap();
        let less = all.say(&list, &asked(Which::Image, By::Place, Some(&list.groups[0][0][0].key)), far()).unwrap();
        assert_eq!((less["items"].as_array().unwrap().len(), &less["next"], &less["total"]), (3, &json!(4), &json!(4)));
        at(r"Pictures\three.png", &photo(20, 30, 3));

        // The next list knows what did not change, and has another name only when something did.
        let again = all.make(Some(names.clone()), &rules).unwrap();
        assert!(all.told.lock().values().any(|t| t.sign.is_some() && t.shape == Some(Some((30, 20)))));
        assert_eq!(all.make(Some(names.clone()), &rules).unwrap().rev, again.rev);
        at(r"Pictures\two.png", &photo(40, 10, 9));
        let changed = all.make(Some(names), &rules).unwrap();
        let page = all.say(&changed, &asked(Which::Image, By::Place, Some(&changed.groups[0][0][0].key)), far()).unwrap();
        assert!(page["items"].as_array().unwrap().iter().any(|i| i["name"] == "two.png" && i["w"] == 40), "{page}");
    }

    #[test]
    fn what_is_only_online_is_told_and_never_opened() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = Folder::new();
        let mut names = Vec::new();
        for name in ["a.png", "b.png", "c.png"] {
            let path = folder.file(name, &photo(30, 20, 1));
            crate::testing::set_attributes(&path, attrs::OFFLINE);
            names.push(path.to_string_lossy().into_owned());
        }
        // held by somebody who shares them with nobody: opening one to read would fail, and it would be one of three
        let _held: Vec<_> = names.iter().map(|n| std::fs::OpenOptions::new().read(true).share_mode(0).open(n).unwrap()).collect();
        let rules = Rules { home: folder.path.to_string_lossy().into_owned(), known: Vec::new() };
        let all = Gathered::default();
        let list = all.make(Some(names), &rules).unwrap();
        let key = list.groups[0][0][0].key.clone();
        let page = all.say(&list, &asked(Which::Image, By::Place, Some(&key)), far()).unwrap();
        assert_eq!(page["total"], 3);
        assert!(page["items"].as_array().unwrap().iter().all(|i| i["online_only"] == true && i["homes"] == 1 && i["w"].is_null()), "{page}");
    }

    #[test]
    fn a_list_is_made_once_at_a_time() {
        let all = Arc::new(Gathered::default());
        let rules = || Rules { home: String::new(), known: Vec::new() };
        all.held.lock().making = true;
        all.renew(vec![], rules(), true);
        assert!(all.held.lock().list.is_none());
        all.held.lock().making = false;
        all.renew(vec![], rules(), true);
        let started = Instant::now();
        while all.held.lock().making {
            assert!(started.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        let first = all.held.lock().list.clone().unwrap();
        all.renew(vec![], rules(), false);
        assert!(!all.held.lock().making && Arc::ptr_eq(&first, all.held.lock().list.as_ref().unwrap()), "it is fresh");
    }
}
