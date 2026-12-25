//! `changes`: waits until one of some folders is no longer what a token says. The token carries what was seen, so nothing is kept here
//! between two questions and nothing that changes between them is lost.

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use rf_core::attrs;
use rf_win::{DriveKind, drives};
use serde_json::json;

use crate::item::{absolute, list, metadata, one, see_placeholders, server};
use crate::{Answer, Code, Fail, LOOK_ROUND, fail};

const PATHS: usize = 16;
/// A burst of changes is told once, this long after it pauses.
const PAUSE: Duration = Duration::from_millis(100);
/// How often a path that cannot be watched, or that may have gone, is looked for.
const RETRY: Duration = Duration::from_millis(500);

/// What a path looked like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    /// A folder's rev, or a file's.
    Rev(u64),
    /// A folder too big to read in time: when its names last changed.
    Written(u64),
    /// It could not be read.
    Away,
}

impl Mark {
    fn of(path: &Path, before: Option<Mark>, time: Duration) -> Mark {
        let Ok(meta) = metadata(path) else { return Mark::Away };
        if meta.file_attributes() & attrs::DIRECTORY == 0 {
            return one(path).map_or(Mark::Away, |(row, _)| Mark::Rev(row.hash()));
        }
        let written = Mark::Written(meta.last_write_time());
        if matches!(before, Some(Mark::Written(_))) {
            return written;
        }
        list(path, Instant::now() + time).map_or(Mark::Away, |l| l.rev().map_or(written, Mark::Rev))
    }

    fn text(self) -> String {
        match self {
            Mark::Rev(n) => format!("r{n:x}"),
            Mark::Written(n) => format!("w{n:x}"),
            Mark::Away => "x".into(),
        }
    }

    fn read(text: &str) -> Option<Mark> {
        let number = |hex: &str| u64::from_str_radix(hex, 16).ok();
        match text.split_at_checked(1)? {
            ("r", hex) => number(hex).map(Mark::Rev),
            ("w", hex) => number(hex).map(Mark::Written),
            ("x", "") => Some(Mark::Away),
            _ => None,
        }
    }
}

fn token(paths: &[PathBuf], marks: &[Mark]) -> String {
    let mut h = DefaultHasher::new();
    paths.hash(&mut h);
    marks.iter().fold(format!("{:x}", h.finish()), |token, mark| token + "-" + &mark.text())
}

/// The marks of a token that was given for these very paths.
fn read_token(paths: &[PathBuf], text: &str) -> Result<Vec<Mark>, Fail> {
    let marks: Option<Vec<Mark>> = text.split('-').skip(1).map(Mark::read).collect();
    marks.filter(|m| m.len() == paths.len() && token(paths, m) == text)
        .ok_or_else(|| fail(Code::BadRequest, "since is not a token of these paths"))
}

/// The paths of one question. What is on a server is read on a thread of its own and for a limited time: a server that falls asleep would
/// hold the other paths back for Windows' twenty seconds. The one that was late is not touched again in this question; awake again, it
/// is a change of the next one.
struct Paths<'a> {
    all: &'a [PathBuf],
    on_server: Vec<bool>,
    asleep: Vec<bool>,
    limit: Duration,
}

impl<'a> Paths<'a> {
    /// All the servers are asked at once, for `limit` at the most. Only a no is a no: one that is still being asked is tried.
    fn new(all: &'a [PathBuf], limit: Duration) -> Self {
        let until = Instant::now() + limit;
        let servers: Vec<_> = all.iter().map(|path| server(path)).collect();
        let on_server = servers.iter().map(Option::is_some).collect();
        let asked: Vec<_> = servers.into_iter().map(|server| server.and_then(|s| aside(move || rf_win::netprobe::answers(&s)))).collect();
        let asleep = asked.into_iter().map(|rx| rx.and_then(|rx| rx.recv_timeout(until.saturating_duration_since(Instant::now())).ok()) == Some(false)).collect();
        Self { all, on_server, asleep, limit }
    }

    /// What `read` says of each of `which`; nothing of the ones that sleep.
    fn each<T: Send + 'static>(&mut self, which: &[usize], read: impl Fn(usize, &Path) -> T + Clone + Send + 'static) -> Vec<Option<T>> {
        let until = Instant::now() + self.limit;
        let far: Vec<_> = which.iter().map(|&i| {
            let (path, read) = (self.all[i].clone(), read.clone());
            (self.on_server[i] && !self.asleep[i]).then(|| aside(move || read(i, &path))).flatten()
        }).collect();
        which.iter().zip(far).map(|(&i, far)| {
            if !self.on_server[i] {
                return Some(read(i, &self.all[i]));
            }
            let said = far.and_then(|rx| rx.recv_timeout(until.saturating_duration_since(Instant::now())).ok());
            self.asleep[i] = said.is_none();
            said
        }).collect()
    }

    fn marks(&mut self, which: &[usize], before: Option<&[Mark]>, share: Duration) -> Vec<Mark> {
        let before = before.map(<[Mark]>::to_vec);
        let marks = self.each(which, move |i, path| Mark::of(path, before.as_ref().map(|b| b[i]), share));
        marks.into_iter().map(|m| m.unwrap_or(Mark::Away)).collect()
    }

    /// When each path was last written; nothing when it cannot be read.
    fn times(&mut self) -> Vec<Option<u64>> {
        let which: Vec<usize> = (0..self.all.len()).collect();
        self.each(&which, |_, path| metadata(path).ok().map(|m| m.last_write_time())).into_iter().map(Option::flatten).collect()
    }
}

/// Does `work` on a thread of its own, which may be left behind.
fn aside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<Receiver<T>> {
    let (tx, rx) = channel();
    std::thread::Builder::new().name("nx-door-server".into()).spawn(move || {
        see_placeholders();
        let _ = tx.send(work());
    }).ok()?;
    Some(rx)
}

/// Whether the path is on a disk that the person may take out. A watch keeps its folder open and Windows would refuse to let the disk
/// go, so there the folder is looked at again and again instead.
fn comes_out(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let mut start = text.chars();
    let (Some(letter), Some(':')) = (start.next(), start.next()) else { return false };
    match drives::kind_of(letter) {
        DriveKind::Removable | DriveKind::Optical => true,
        DriveKind::Fixed => drives::external_bus(letter),
        _ => false,
    }
}

/// `reading`: the time that reading the folders once may take, all together. `over`: nobody waits for the answer any more.
pub fn changes(paths: &[String], since: Option<&str>, end: Instant, reading: Duration, over: &AtomicBool) -> Answer {
    if paths.is_empty() || paths.len() > PATHS {
        return Err(fail(Code::BadRequest, format!("paths must be 1 to {PATHS}")));
    }
    let paths: Vec<PathBuf> = paths.iter().map(|p| absolute(p)).collect::<Result<_, _>>()?;
    wait(Paths::new(&paths, reading / 3), since, end, reading, over)
}

fn wait(mut look: Paths, since: Option<&str>, end: Instant, reading: Duration, over: &AtomicBool) -> Answer {
    let paths = look.all;
    let all: Vec<usize> = (0..paths.len()).collect();
    let share = reading / paths.len() as u32;
    let Some(since) = since else {
        return Ok(json!({"token": token(paths, &look.marks(&all, None, share)), "changed": []}));
    };
    let before = read_token(paths, since)?;
    // The times and the watch begin before the folders are read: what happens in between is seen. The watch ends with this call.
    let mut times = look.times();
    let (tx, rx) = channel();
    let watches: Vec<_> = paths.iter().enumerate().map(|(i, path)| {
        if look.asleep[i] || comes_out(path) {
            return None;
        }
        let dir = if metadata(path).ok()?.file_attributes() & attrs::DIRECTORY != 0 { path } else { path.parent()? };
        let tx = tx.clone();
        rf_win::watch::watch_dir_changes(dir, PAUSE, move |_| {
            let _ = tx.send(i);
        }).ok()
    }).collect();
    let mut now = look.marks(&all, Some(&before), share);
    let mut changed: BTreeSet<usize> = (0..paths.len()).filter(|&i| now[i] != before[i]).collect();
    let mut round = Instant::now();
    while changed.is_empty() && !over.load(Ordering::Relaxed) {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let heard: BTreeSet<usize> = match rx.recv_timeout(left.min(LOOK_ROUND)) {
            Ok(i) => std::iter::once(i).chain(rx.try_iter()).collect(),
            Err(_) if round.elapsed() < RETRY => continue,
            Err(_) => {
                let seen = std::mem::replace(&mut times, look.times());
                round = Instant::now();
                all.iter().copied().filter(|&i| {
                    // (what is not watched is known by its time; a stick's folders, FAT and exFAT, have none that moves: they are read again)
                    let moved = watches[i].is_none() && (times[i] != seen[i] || (!look.on_server[i] && matches!(now[i], Mark::Rev(_))));
                    moved || times[i].is_none() != (now[i] == Mark::Away)
                }).collect()
            }
        };
        let heard: Vec<usize> = heard.into_iter().collect();
        for (&i, mark) in heard.iter().zip(look.marks(&heard, Some(&before), share)) {
            now[i] = mark;
            // (a big folder's mark does not see a file that only grew: there the watch is believed)
            if now[i] != before[i] || matches!(now[i], Mark::Written(_)) {
                changed.insert(i);
            }
        }
    }
    let changed: Vec<&PathBuf> = changed.iter().map(|&i| &paths[i]).collect();
    Ok(json!({"token": token(paths, &now), "changed": changed}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, ask, code, door};
    use serde_json::Value;

    #[test]
    fn a_token_at_once_then_a_wait_that_a_new_file_ends() {
        let (a, b) = (Folder::new(), Folder::new());
        let door = door();
        let paths = json!([a.path, b.path]);
        let first = ask(&door, json!({"cmd": "changes", "paths": paths}));
        assert_eq!(first["changed"], json!([]));
        let wait = |since: &Value, ms: u64| ask(&door, json!({"cmd": "changes", "paths": paths, "since": since, "wait_ms": ms}));

        // nothing happens: it waits its time and gives the same token back
        let started = Instant::now();
        let quiet = wait(&first["token"], 700);
        assert_eq!((&quiet["ok"], &quiet["changed"], &quiet["token"]), (&json!(true), &json!([]), &first["token"]));
        assert!(started.elapsed() >= Duration::from_millis(690), "{:?}", started.elapsed());

        // a file is made while it waits
        let (woken, made) = std::thread::scope(|s| {
            let waiting = s.spawn(|| (wait(&first["token"], 8000), Instant::now()));
            std::thread::sleep(Duration::from_millis(600));
            let made = Instant::now();
            b.file("new.txt", b"x");
            let (reply, at) = waiting.join().unwrap();
            println!("changes: woke {} ms after the file was made", at.duration_since(made).as_millis());
            (reply, at.duration_since(made))
        });
        assert_eq!(woken["changed"], json!([b.path]));
        assert!(made < Duration::from_secs(1), "{made:?}");

        // what happens between two questions is not lost: it answers at once
        a.file("between.txt", b"x");
        let started = Instant::now();
        let late = wait(&woken["token"], 8000);
        assert_eq!(late["changed"], json!([a.path]));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(wait(&late["token"], 0)["changed"], json!([]));

        // a token of other paths is refused
        assert_eq!(code(&ask(&door, json!({"cmd": "changes", "paths": [a.path], "since": first["token"]}))), "bad_request");
    }

    #[test]
    fn a_folder_that_goes_and_comes_back_is_a_change_and_a_wait_does_not_hold_it() {
        let folder = Folder::new();
        let sub = folder.dir("sub");
        let door = door();
        let wait = |since: &Value| ask(&door, json!({"cmd": "changes", "paths": [sub], "since": since, "wait_ms": 8000}));
        let mut token = ask(&door, json!({"cmd": "changes", "paths": [sub]}))["token"].clone();
        for gone in [true, false] {
            token = std::thread::scope(|s| {
                let waiting = s.spawn(|| wait(&token));
                std::thread::sleep(Duration::from_millis(400));
                if gone { std::fs::remove_dir(&sub).unwrap() } else { std::fs::create_dir(&sub).unwrap() }
                let started = Instant::now();
                let reply = waiting.join().unwrap();
                assert_eq!(reply["changed"], json!([sub]), "gone: {gone}");
                assert!(started.elapsed() < Duration::from_secs(3));
                reply["token"].clone()
            });
        }
    }

    #[test]
    fn a_server_that_sleeps_does_not_silence_the_other_paths() {
        let folder = Folder::new();
        let far = PathBuf::from(r"\\nx-door-asleep\share");
        let paths = [folder.path.clone(), far];
        let over = AtomicBool::new(false);
        let ask = |since: Option<&str>, ms: u64| {
            let look = Paths { all: &paths, on_server: vec![false, true], asleep: vec![false, true], limit: Duration::from_millis(300) };
            wait(look, since, Instant::now() + Duration::from_millis(ms), Duration::from_secs(1), &over).unwrap()
        };
        let first = ask(None, 0);
        let token = first["token"].as_str().unwrap();
        assert_eq!(ask(Some(token), 700)["changed"], json!([]));
        folder.file("new.txt", b"x");
        assert_eq!(ask(Some(token), 5000)["changed"], json!([folder.path]));
        // who is not waited for ends at once
        over.store(true, Ordering::Relaxed);
        let started = Instant::now();
        let quiet = ask(Some(ask(None, 0)["token"].as_str().unwrap()), 8000);
        assert!(quiet["changed"] == json!([]) && started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_server_that_falls_asleep_is_left_alone_after_its_time() {
        let paths: Vec<PathBuf> = [r"C:\", r"\\nx-door-asleep\share", r"\\nx-door-awake\share"].map(PathBuf::from).into();
        let mut look = Paths { all: &paths, on_server: vec![false, true, true], asleep: vec![false; 3], limit: Duration::from_millis(300) };
        for limit in [1500, 200] {
            let started = Instant::now();
            let said = look.each(&[0, 1, 2], |i, _| {
                if i == 1 {
                    std::thread::sleep(Duration::from_secs(4));
                }
                i
            });
            assert_eq!(said, [Some(0), None, Some(2)]);
            // (the second time it is not asked: nobody waits for it)
            assert!(started.elapsed() < Duration::from_millis(limit), "{:?}", started.elapsed());
        }
    }

    #[test]
    fn a_folder_that_is_not_watched_is_read_again() {
        // (as a stick's: its folder keeps its time when a name comes)
        let folder = Folder::new();
        let paths = [folder.path.clone()];
        let look = || Paths { all: &paths, on_server: vec![false], asleep: vec![false], limit: Duration::from_millis(300) };
        let before = look().marks(&[0], None, Duration::from_secs(1));
        folder.file("new.txt", b"x");
        assert_ne!(look().marks(&[0], Some(&before), Duration::from_secs(1)), before);
    }

    #[test]
    fn a_folder_too_big_to_read_goes_by_the_time_of_its_names() {
        let folder = Folder::new();
        folder.file("a", b"");
        let mark = Mark::of(&folder.path, None, Duration::ZERO);
        assert!(matches!(mark, Mark::Written(_)));
        assert_eq!(Mark::of(&folder.path, Some(mark), Duration::from_secs(5)), mark);
        assert_eq!(Mark::read(&mark.text()), Some(mark));
        std::thread::sleep(Duration::from_millis(20));
        folder.file("b", b"");
        assert_ne!(Mark::of(&folder.path, Some(mark), Duration::from_secs(5)), mark);
    }
}
