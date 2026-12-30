//! The rules of Images and Videos, with no disk in them: which files count, which place each belongs to, and which are the same picture.
//! They are those of Nitro's `product/flow/explorer/sketch/gather.py`, tried on a real disk. Paths are Windows' (`C:\a\b.png`).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// The first `PICTURES` are of pictures, the rest of films.
pub const EXTENSIONS: [&str; 25] = [
    "jpg", "jpeg", "jfif", "png", "webp", "gif", "avif", "bmp", "tif", "tiff", "heic", "heif", //
    "mp4", "mov", "mkv", "webm", "avi", "m4v", "wmv", "mpg", "mpeg", "mts", "m2ts", "3gp", "ogv",
];
const PICTURES: usize = 12;
/// Folders that belong to programs, not to a person. One that begins with a dot is one too.
const PARTS: [&str; 24] = [
    "node_modules", "target", "dist", "build", "out", "__pycache__", "site-packages", "venv", "dist-info", "local-related", "vendor", "third_party",
    "coverage", "cache", "caches", "tmp", "temp", "obj", "bin", "deriveddatacache", "intermediate", "saved", "bower_components", "windowsapps",
];
/// Windows' own, at the top of a disk.
const SYSTEM: [&str; 9] = [
    "windows", "windows.old", "program files", "program files (x86)", "programdata", "perflogs", "recovery", "system volume information", "msocache",
];
/// Fewer pictures than this are not a place.
const FEWEST: usize = 3;
/// A folder of the disk with pictures in as many others is a folder of projects: each of those is a place.
const PROJECTS: usize = 3;

#[derive(Clone, Debug)]
pub struct Found {
    pub path: String,
    pub film: bool,
    pub size: u64,
    pub modified: i64,
}

pub struct Rules {
    /// The person's own folder (`C:\Users\Ana`).
    pub home: String,
    /// The known folders, with the name Windows shows.
    pub known: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct Place {
    pub path: String,
    pub name: String,
    pub known: bool,
}

/// One picture: where it is in the list of what was found, and how many places on the disk hold it.
#[derive(Clone, Debug)]
pub struct Shot {
    pub at: usize,
    pub homes: u32,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub key: String,
    pub name: String,
    pub path: Option<String>,
    pub known: bool,
    pub dirs: usize,
    pub bytes: u64,
    pub date: i64,
    pub shots: Vec<Shot>,
}

impl Group {
    pub fn total(&self) -> usize {
        self.shots.len()
    }
}

/// Of a file's name or path: a film (`true`), a picture (`false`), or neither.
pub fn film(name: &str) -> Option<bool> {
    let (_, ext) = last(name).rsplit_once('.')?;
    EXTENSIONS.iter().position(|e| ext.eq_ignore_ascii_case(e)).map(|i| i >= PICTURES)
}

/// Smaller than this is an icon or a piece of a page.
pub fn big_enough(film: bool, size: u64) -> bool {
    size >= if film { 300_000 } else { 60_000 }
}

fn last(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

fn folder(path: &str) -> &str {
    path.rfind('\\').map_or("", |i| &path[..i])
}

/// What of `path` is under `dir`, without the separator. Capitals do not count (`eq_ignore_ascii_case` keeps the lengths equal).
fn under<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let dir = dir.trim_end_matches('\\');
    let (head, rest) = (path.get(..dir.len())?, path.get(dir.len()..)?);
    if dir.is_empty() || !same(head, dir) { None } else { rest.strip_prefix('\\') }
}

/// (a person's name may have an accent, and Windows does not tell its capitals apart either)
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase()
}

/// Where the disk ends and its folders begin: `C:`, or `\\server\share`.
fn disk(path: &str) -> usize {
    if let Some(rest) = path.strip_prefix(r"\\") {
        return rest.match_indices('\\').nth(1).map_or(path.len(), |(i, _)| i + 2);
    }
    path.find('\\').unwrap_or(path.len())
}

/// In a folder that is not the person's.
pub fn noise(path: &str, rules: &Rules) -> bool {
    let part = |name: &str| {
        let low = name.to_lowercase();
        low.starts_with('.') || PARTS.contains(&low.as_str())
    };
    if let Some(rest) = under(path, &rules.home) {
        let first = rest.split('\\').next().unwrap_or("");
        return folder(rest).split('\\').any(part) || first.eq_ignore_ascii_case("appdata");
    }
    if under(path, folder(&rules.home)).is_some() {
        return true; // somebody else's
    }
    let rest = path[disk(path)..].trim_start_matches('\\');
    let dirs = folder(rest);
    let top = dirs.split('\\').next().unwrap_or("").to_lowercase();
    top.starts_with('$') || SYSTEM.contains(&top.as_str()) || dirs.split('\\').any(part)
}

/// The place of each file found, one for one.
pub fn places(found: &[Found], rules: &Rules) -> Vec<Place> {
    let own = |path: &str| Place { path: path.into(), name: last(path.trim_end_matches('\\')).into(), known: false };
    // the nearest known folder that holds it, else the folder of his that does
    let of_his = |path: &str| {
        let known = rules.known.iter().filter(|(dir, _)| under(path, dir).is_some()).max_by_key(|(dir, _)| dir.len());
        if let Some((dir, name)) = known {
            return Some(Place { path: dir.clone(), name: name.clone(), known: true });
        }
        let rest = under(path, &rules.home)?;
        Some(own(&path[..rest.find('\\').map_or(rules.home.trim_end_matches('\\').len(), |i| path.len() - rest.len() + i)]))
    };
    // (top folder of the disk, where the one under it ends if there is one)
    let top = |path: &str| {
        let d = disk(path) + 1;
        let end = d + path.get(d..)?.find('\\')?;
        Some((end, path[end + 1..].find('\\').map(|i| end + 1 + i)))
    };
    let mut first: Vec<Option<Place>> = found.iter().map(|f| of_his(&f.path)).collect();
    let mut inside: HashMap<String, HashSet<String>> = HashMap::new();
    for (f, _) in found.iter().zip(&first).filter(|(_, place)| place.is_none()) {
        if let Some((end, Some(next))) = top(&f.path) {
            inside.entry(f.path[..end].to_lowercase()).or_default().insert(f.path[end + 1..next].to_lowercase());
        }
    }
    let mut out = Vec::with_capacity(found.len());
    for (f, place) in found.iter().zip(&mut first) {
        out.push(place.take().unwrap_or_else(|| match top(&f.path) {
            None => own(&f.path[..(disk(&f.path) + 1).min(f.path.len())]),
            Some((end, Some(next))) if inside.get(&f.path[..end].to_lowercase()).is_some_and(|l| l.len() >= PROJECTS) => own(&f.path[..next]),
            Some((end, _)) => own(&f.path[..end]),
        }));
    }
    out
}

/// Those that may be the same as another: only files of one kind and size are opened to compare.
pub fn twins(found: &[Found]) -> Vec<usize> {
    let mut sizes: HashMap<(u64, bool), Vec<usize>> = HashMap::new();
    for (i, f) in found.iter().enumerate() {
        sizes.entry((f.size, f.film)).or_default().push(i);
    }
    let mut out: Vec<usize> = sizes.into_values().filter(|l| l.len() > 1).flatten().collect();
    out.sort_unstable();
    out
}

/// Copies as one: the one with the shortest road stays, and knows how many there are.
fn one_of_each(found: &[Found], signs: &HashMap<usize, u64>, film: bool) -> Vec<Shot> {
    let road = |i: usize| (found[i].path.matches('\\').count(), &found[i].path);
    let (mut out, mut seen): (Vec<Shot>, HashMap<(u64, u64), usize>) = (Vec::new(), HashMap::new());
    for (i, f) in found.iter().enumerate().filter(|(_, f)| f.film == film) {
        match signs.get(&i).map(|&sign| (f.size, sign)) {
            Some(what) if seen.contains_key(&what) => {
                let shot = &mut out[seen[&what]];
                shot.homes += 1;
                if road(i) < road(shot.at) {
                    shot.at = i;
                }
            }
            what => {
                if let Some(what) = what {
                    seen.insert(what, out.len());
                }
                out.push(Shot { at: i, homes: 1 });
            }
        }
    }
    out
}

fn group(found: &[Found], key: String, place: Option<&Place>, mut shots: Vec<Shot>) -> Group {
    shots.sort_by(|a, b| found[b.at].modified.cmp(&found[a.at].modified).then_with(|| found[a.at].path.cmp(&found[b.at].path)));
    Group {
        name: place.map_or_else(|| key.clone(), |p| p.name.clone()),
        path: place.map(|p| p.path.clone()),
        known: place.is_some_and(|p| p.known),
        dirs: shots.iter().map(|s| folder(&found[s.at].path)).collect::<HashSet<_>>().len(),
        bytes: shots.iter().map(|s| found[s.at].size).sum(),
        date: shots.first().map_or(0, |s| found[s.at].modified),
        key,
        shots,
    }
}

/// The places, the one that holds most first.
pub fn by_place(found: &[Found], signs: &HashMap<usize, u64>, rules: &Rules, film: bool) -> Vec<Group> {
    let places = places(found, rules);
    let key = |path: &str| path.trim_end_matches('\\').to_lowercase();
    let mut groups: BTreeMap<String, (Place, Vec<Shot>)> = BTreeMap::new();
    for shot in one_of_each(found, signs, film) {
        let place = &places[shot.at];
        groups.entry(key(&place.path)).or_insert_with(|| (place.clone(), Vec::new())).1.push(shot);
    }
    let least = if film { 1 } else { FEWEST };
    // What is too little for a place of its own belongs to the folder above: a project with one picture is not lost.
    let few: Vec<String> = groups.iter().filter(|(_, (p, l))| l.len() < least && !p.known && p.path.trim_end_matches('\\').contains('\\')).map(|(k, _)| k.clone()).collect();
    for k in few {
        let Some((place, shots)) = groups.remove(&k) else { continue };
        let up = folder(place.path.trim_end_matches('\\'));
        let up = if up.len() < disk(up) + 1 { format!("{up}\\") } else { up.to_string() };
        let name = last(up.trim_end_matches('\\')).to_string();
        groups.entry(key(&up)).or_insert_with(|| (Place { path: up, name, known: false }, Vec::new())).1.extend(shots);
    }
    let mut out: Vec<Group> = groups.into_iter().filter(|(_, (_, shots))| shots.len() >= least)
        .map(|(key, (place, shots))| group(found, key, Some(&place), shots)).collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.total())); // (stable: equal ones stay by name)
    out
}

/// The same pictures by month, the newest first. `month` writes a time as `2026-12`, as the person's clock has it.
pub fn by_month(places: &[Group], found: &[Found], month: &dyn Fn(i64) -> String) -> Vec<Group> {
    let mut groups: BTreeMap<String, Vec<Shot>> = BTreeMap::new();
    for shot in places.iter().flat_map(|g| &g.shots) {
        groups.entry(month(found[shot.at].modified)).or_default().push(shot.clone());
    }
    groups.into_iter().rev().map(|(key, shots)| group(found, key, None, shots)).collect()
}

/// A face that shows the whole place: one of each folder, then the second of each.
pub fn face(found: &[Found], group: &Group, most: usize) -> Vec<usize> {
    let (mut dirs, mut at): (Vec<VecDeque<usize>>, HashMap<&str, usize>) = (Vec::new(), HashMap::new());
    for shot in &group.shots {
        let i = *at.entry(folder(&found[shot.at].path)).or_insert_with(|| {
            dirs.push(VecDeque::new());
            dirs.len() - 1
        });
        dirs[i].push_back(shot.at);
    }
    let mut out = Vec::new();
    while out.len() < most && !dirs.is_empty() {
        out.extend(dirs.iter_mut().filter_map(VecDeque::pop_front));
        dirs.retain(|d| !d.is_empty());
    }
    out.truncate(most);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(path: &str, size: u64, modified: i64) -> Found {
        Found { path: path.into(), film: film(path).unwrap(), size, modified }
    }
    fn rules() -> Rules {
        Rules { home: r"C:\Users\Ana".into(), known: vec![(r"C:\Users\Ana\Pictures".into(), "Imágenes".into()), (r"C:\Users\Ana\Downloads".into(), "Descargas".into()), (r"C:\Users\Ana\Pictures\Screenshots Pro".into(), "Capturas".into())] }
    }

    #[test]
    fn a_name_says_whether_it_is_a_picture_a_film_or_neither() {
        for (name, want) in [("a.JPG", Some(false)), ("a.jpeg", Some(false)), ("a.png", Some(false)), ("a.webp", Some(false)), ("a.gif", Some(false)), ("a.avif", Some(false)), ("a.heic", Some(false)), ("a.bmp", Some(false)), ("a.tiff", Some(false)),
            ("b.mp4", Some(true)), ("b.MOV", Some(true)), ("b.mkv", Some(true)), ("b.webm", Some(true)), ("b.avi", Some(true)), ("b.m4v", Some(true)), ("b.wmv", Some(true)),
            ("a.svg", None), ("a.ico", None), ("a.ts", None), ("a.txt", None), ("png", None), ("", None), ("a.", None), (r"C:\x.png\readme", None)] {
            assert_eq!(film(name), want, "{name}");
        }
        assert!(EXTENSIONS.contains(&"jpg") && EXTENSIONS.contains(&"mp4") && !EXTENSIONS.contains(&"svg"));
    }

    #[test]
    fn small_ones_are_pieces_of_a_page() {
        assert!(!big_enough(false, 59_999) && big_enough(false, 60_000) && !big_enough(true, 299_999) && big_enough(true, 300_000));
    }

    #[test]
    fn folders_of_programs_are_noise_and_the_name_of_the_file_never_is() {
        let r = rules();
        for path in [r"C:\DEV\app\node_modules\x\a.png", r"C:\DEV\app\Target\a.png", r"C:\DEV\app\.git\a.png", r"C:\DEV\Nitro\.worktrees\w\a.png", r"C:\DEV\app\dist\img\a.png", r"C:\DEV\py\__pycache__\a.png",
            r"C:\Windows\Web\Wallpaper\a.jpg", r"C:\Program Files\App\a.png", r"c:\program files (x86)\App\a.png", r"C:\ProgramData\x\a.png", r"C:\$Recycle.Bin\S-1\a.png", r"D:\System Volume Information\a.png",
            r"C:\Users\Ana\AppData\Local\x\a.png", r"C:\Users\Otro\Pictures\a.png", r"C:\Users\Public\Pictures\a.png", r"C:\DEV\game\DerivedDataCache\a.png", r"C:\DEV\game\Saved\Shots\a.png", r"C:\DEV\x\cache\a.png", r"C:\DEV\x\temp\a.png"] {
            assert!(noise(path, &r), "{path}");
        }
        for path in [r"C:\DEV\app\target.png", r"C:\DEV\Targets\a.png", r"C:\DEV\Windows\a.png", r"C:\Users\Ana\Pictures\a.png", r"c:\users\ANA\Downloads\build.jpg", r"D:\Fotos\a.jpg", r"C:\a.png", r"C:\Users\Ana\a.png"] {
            assert!(!noise(path, &r), "{path}");
        }
    }

    #[test]
    fn a_place_is_a_known_folder_a_folder_of_his_or_a_project() {
        let r = rules();
        // C:\DEV holds pictures in three folders: each is a place. D:\Fotos holds them in two: it is one place itself.
        let l = vec![
            f(r"C:\DEV\Nitro\art\a.png", 70_001, 1), f(r"C:\DEV\Islandia\b.png", 70_002, 2), f(r"c:\dev\Real\deep\er\c.png", 70_003, 3), f(r"C:\DEV\loose.png", 70_004, 4),
            f(r"D:\Fotos\2025\d.jpg", 70_005, 5), f(r"D:\Fotos\2026\e.jpg", 70_006, 6), f(r"D:\top.jpg", 70_007, 7),
            f(r"C:\Users\Ana\Pictures\g.jpg", 70_008, 8), f(r"C:\Users\Ana\Pictures\Screenshots Pro\h.png", 70_009, 9), f(r"C:\Users\Ana\Proyecto\x\i.png", 70_010, 10), f(r"C:\Users\Ana\j.png", 70_011, 11),
        ];
        let p: Vec<_> = places(&l, &r).into_iter().map(|p| (p.path, p.name, p.known)).collect();
        let want = [(r"C:\DEV\Nitro", "Nitro", false), (r"C:\DEV\Islandia", "Islandia", false), (r"C:\DEV\Real", "Real", false), (r"C:\DEV", "DEV", false), (r"D:\Fotos", "Fotos", false), (r"D:\Fotos", "Fotos", false), (r"D:\", r"D:", false),
            (r"C:\Users\Ana\Pictures", "Imágenes", true), (r"C:\Users\Ana\Pictures\Screenshots Pro", "Capturas", true), (r"C:\Users\Ana\Proyecto", "Proyecto", false), (r"C:\Users\Ana", "Ana", false)];
        assert_eq!(p.len(), want.len());
        for (got, want) in p.iter().zip(want) {
            assert!(got.0.eq_ignore_ascii_case(want.0) && got.1.eq_ignore_ascii_case(want.1) && got.2 == want.2, "{got:?} is not {want:?}");
        }
    }

    #[test]
    fn only_files_of_the_same_size_and_kind_are_compared() {
        let l = vec![f(r"C:\A\a.png", 70_000, 1), f(r"C:\B\b.png", 70_000, 2), f(r"C:\B\c.png", 70_001, 3), f(r"C:\B\d.jpg", 400_000, 3), f(r"C:\B\e.mp4", 400_000, 3)];
        assert_eq!(twins(&l), [0, 1]);
    }

    /// Months as the test wants them: 100 "days" each.
    fn month(ms: i64) -> String {
        format!("2026-{:02}", ms / 100 + 1)
    }

    #[test]
    fn places_hold_their_pictures_newest_first_and_copies_are_one() {
        let r = rules();
        let mut l = Vec::new();
        for i in 0..5 { l.push(f(&format!(r"C:\DEV\Nitro\art\n{i}.png"), 70_000 + i, 10 + i as i64)); }
        for i in 0..4 { l.push(f(&format!(r"C:\DEV\Islandia\{i}\s.png"), 80_000 + i, 150 + i as i64)); }
        for i in 0..2 { l.push(f(&format!(r"C:\DEV\Pocos\p{i}.png"), 90_000 + i, 1)); } // two are not a place
        l.push(f(r"C:\DEV\Nitro\copies\deep\n4.png", 70_004, 999)); // 11: the same picture as 4, deeper and newer: 4 stays, with one more home
        l.push(f(r"C:\DEV\Pocos\otra.png", 70_004, 5)); // 12: shallower than 4: this one stays instead of both
        l.push(f(r"C:\DEV\Nitro\art\same-size.png", 70_003, 7)); // 13: the same size as 3 and another picture
        l.push(f(r"C:\DEV\Nitro\one.mp4", 400_000, 3)); // 14: a film: no picture place knows of it
        let signs: HashMap<usize, u64> = [(4, 1), (11, 1), (12, 1), (3, 2), (13, 3)].into();
        let g = by_place(&l, &signs, &r, false);
        let seen: Vec<_> = g.iter().map(|g| (g.key.as_str(), g.name.as_str(), g.total(), g.dirs, g.bytes, g.date)).collect();
        assert_eq!(seen, [
            (r"c:\dev\nitro", "Nitro", 5, 1, 70_000 + 70_001 + 70_002 + 70_003 + 70_003, 13),
            (r"c:\dev\islandia", "Islandia", 4, 4, 320_006, 153),
            (r"c:\dev\pocos", "Pocos", 3, 1, 90_000 + 90_001 + 70_004, 5),
        ]);
        assert_eq!(g[0].shots.iter().map(|s| (s.at, s.homes)).collect::<Vec<_>>(), [(3, 1), (2, 1), (1, 1), (0, 1), (13, 1)]);
        assert_eq!(g[2].shots.iter().map(|s| (s.at, s.homes)).collect::<Vec<_>>(), [(12, 3), (9, 1), (10, 1)], "newest first, then by path; three homes");
        assert!(g.iter().all(|g| g.path.is_some() && !g.known));
        // Films: one is enough to be a place.
        let films = by_place(&l, &signs, &r, true);
        assert_eq!(films.iter().map(|g| (g.name.as_str(), g.total())).collect::<Vec<_>>(), [("Nitro", 1)]);

        let m = by_month(&g, &l, &month);
        assert_eq!(m.iter().map(|g| (g.key.as_str(), g.path.clone(), g.total(), g.date)).collect::<Vec<_>>(), [("2026-02", None, 4, 153), ("2026-01", None, 8, 13)], "the newest month first");
        assert_eq!(m.iter().map(|g| g.total()).sum::<usize>(), g.iter().map(|g| g.total()).sum::<usize>(), "both ways hold the same pictures");
    }

    #[test]
    fn a_project_with_one_picture_goes_to_the_folder_above() {
        let r = rules();
        let mut l: Vec<_> = (0..4u64).map(|i| f(&format!(r"C:\DEV\Nitro\n{i}.png"), 70_000 + i, 1)).collect();
        for (i, path) in [r"C:\DEV\Uno\a.png", r"C:\DEV\Dos\deep\b.png", r"C:\DEV\Dos\c.png", r"C:\Users\Ana\Solo\d.png", r"D:\Una\e.png", r"D:\Otra\f.png", r"D:\g.png"].iter().enumerate() {
            l.push(f(path, 80_000 + i as u64, 1));
        }
        let g = by_place(&l, &HashMap::new(), &r, false);
        let seen: Vec<_> = g.iter().map(|g| (g.key.as_str(), g.name.as_str(), g.path.as_deref().unwrap(), g.total())).collect();
        assert_eq!(seen, [(r"c:\dev\nitro", "Nitro", r"C:\DEV\Nitro", 4), (r"c:\dev", "DEV", r"C:\DEV", 3), ("d:", "D:", r"D:\", 3)]);
    }

    #[test]
    fn a_face_takes_one_of_each_folder_in_turn() {
        let r = rules();
        let mut l = Vec::new();
        for (d, n) in [("a", 5), ("b", 2), ("c", 1)] { for i in 0..n { l.push(f(&format!(r"C:\Users\Ana\Pictures\{d}\{i}.png"), 70_000 + l.len() as u64, 100 - l.len() as i64)); } }
        let g = by_place(&l, &HashMap::new(), &r, false);
        assert_eq!(g.len(), 1);
        // newest first: a0 a1 a2 a3 a4 b0 b1 c0 -> one of a, one of b, one of c, the second of a...
        assert_eq!(face(&l, &g[0], 5), [0, 5, 7, 1, 6]);
        assert_eq!(face(&l, &g[0], 99), [0, 5, 7, 1, 6, 2, 3, 4]);
    }

    #[test]
    fn nothing_is_nothing_and_fifty_thousand_take_a_moment() {
        let r = rules();
        assert!(by_place(&[], &HashMap::new(), &r, false).is_empty() && places(&[], &r).is_empty() && twins(&[]).is_empty());
        let l: Vec<_> = (0..50_000u64).map(|i| f(&format!(r"C:\DEV\p{}\d{}\{i}.png", i % 40, i % 900), 70_000 + i, i as i64)).collect();
        let t = std::time::Instant::now();
        let g = by_place(&l, &HashMap::new(), &r, false);
        assert_eq!((g.len(), g.iter().map(|g| g.total()).sum::<usize>()), (40, 50_000));
        assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
    }
}
