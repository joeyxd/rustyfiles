//! nx: The verbs of the door that DO (DOOR.md 4, LIVE.md 1): copy, move, bin, rename, new_folder, new_file, undo of a job, jobs, answer
//! and job; `acts/pack.rs` has unpack and pack, `acts/run.rs` what opens something: run, menu and the clipboard. The checks
//! run here, on the client's thread, right before the start; the work is an ordinary operation of the Status Center (`Hands::start`)
//! on the engine that exists, with the door's own questions in its tracker.

#[path = "acts/pack.rs"]
mod pack;
#[path = "acts/run.rs"]
mod run;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rf_win::fastcopy::{self, Conflict, Resolve};
use rf_win::fileops::{self, Held, HeldSkipped, NoRoom, Tracker, Transfer};
use rf_win::nx_engine::{self, Keep, Question, Skipped};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::item::{self, Item};
use crate::jobs::{Asked, Begun, By, Choice, Do, Each, Fit, Hands, Pair, Record, Rule, Start, State, Table, THINGS, What, WindowAsk, ms};
use crate::{Answer, Code, Door, Fail, fail};
pub use run::{Outside, reach};

pub(crate) const VERBS: [&str; 14] = [
    "copy", "move", "bin", "rename", "new_folder", "jobs", "answer", "job", "run", "unpack", "pack", "clip", "menu", "new_file",
];
/// How long `rename` and `new_folder` wait for what they make.
const MADE_WAIT: Duration = Duration::from_secs(2);
const LISTED: usize = 200;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Thing {
    path: String,
    id: Option<String>,
    size: Option<u64>,
    modified: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Clash {
    #[default]
    Ask,
    KeepBoth,
    Skip,
}

/// A password as it was typed: no log, no list and no error of the door says it.
pub(crate) struct Secret(String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("(not shown)")
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // (the plain error would quote what it was given)
        String::deserialize(d).map(Secret).map_err(|_| serde::de::Error::custom("text must be a text"))
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Act {
    Copy {
        things: Vec<Thing>,
        to: String,
        #[serde(default)]
        clash: Clash,
        act: String,
        #[serde(default)]
        by: By,
    },
    Move {
        things: Vec<Thing>,
        to: String,
        #[serde(default)]
        clash: Clash,
        act: String,
        #[serde(default)]
        by: By,
    },
    Bin {
        things: Vec<Thing>,
        act: String,
        #[serde(default)]
        by: By,
    },
    Rename {
        thing: Thing,
        name: String,
        act: String,
        #[serde(default)]
        by: By,
    },
    NewFolder {
        #[serde(rename = "in")]
        inside: String,
        name: String,
        act: String,
        #[serde(default)]
        by: By,
    },
    NewFile {
        #[serde(rename = "in")]
        inside: String,
        name: String,
        act: String,
        #[serde(default)]
        by: By,
    },
    Unpack {
        things: Vec<Thing>,
        to: Option<String>,
        #[serde(default)]
        own: bool,
        act: String,
        #[serde(default)]
        by: By,
    },
    Pack {
        things: Vec<Thing>,
        to: String,
        name: String,
        act: String,
        #[serde(default)]
        by: By,
    },
    Run {
        what: run::What,
        path: Option<String>,
        address: Option<String>,
        #[serde(rename = "in")]
        inside: Option<String>,
        /// (said each time: a program is never started because nobody said whose hand it was)
        by: By,
    },
    Clip {
        #[serde(rename = "do")]
        what: run::Clipboard,
        #[serde(default)]
        paths: Vec<String>,
        to: Option<String>,
        act: Option<String>,
        #[serde(default)]
        by: By,
    },
    /// (a point as the page has it, which may be between two pixels)
    Menu {
        #[serde(default)]
        paths: Vec<String>,
        folder: Option<String>,
        x: f64,
        y: f64,
    },
    Undo {
        job: String,
        act: String,
        #[serde(default)]
        by: By,
    },
    Jobs {
        since: Option<String>,
        wait_ms: Option<u64>,
    },
    Answer {
        job: String,
        question: String,
        choice: String,
        #[serde(default)]
        each: Vec<Each>,
        text: Option<Secret>,
        #[serde(default)]
        by: By,
    },
    Job {
        job: String,
        #[serde(rename = "do")]
        what: Do,
    },
}

pub(crate) fn run(door: &Arc<Door>, hands: &Arc<dyn Hands>, act: Act, deadline: Instant, gone: &dyn Fn() -> bool) -> Answer {
    match act {
        Act::Copy { things, to, clash, act, by } => transfer(door, hands, Transfer::Copy, things, &to, clash, &act, by),
        Act::Move { things, to, clash, act, by } => transfer(door, hands, Transfer::Move, things, &to, clash, &act, by),
        Act::Bin { things, act, by } => bin(door, hands, things, &act, by),
        Act::Rename { thing, name, act, by } => rename(door, hands, thing, name, &act, by),
        Act::NewFolder { inside, name, act, by } => new_thing(door, hands, What::NewFolder, &inside, name, &act, by),
        Act::NewFile { inside, name, act, by } => new_thing(door, hands, What::NewFile, &inside, name, &act, by),
        Act::Unpack { things, to, own, act, by } => pack::unpack(door, hands, &things, to.as_deref(), own, &act, by),
        Act::Pack { things, to, name, act, by } => pack::pack(door, hands, &things, &to, name, &act, by),
        Act::Run { what, path, address, inside, by } => run::run(door, hands, what, path.as_deref(), address.as_deref(), inside.as_deref(), by),
        Act::Clip { what, paths, to, act, by } => run::clip(door, hands, what, &paths, to.as_deref(), act.as_deref(), by),
        Act::Menu { paths, folder, x, y } => run::menu(hands, &paths, folder.as_deref(), (x.round() as i32, y.round() as i32)),
        Act::Undo { job, act, by } => undo(door, hands, &job, &act, by),
        Act::Jobs { since, wait_ms } => {
            let wait = crate::at_most("wait_ms", wait_ms.map(|ms| ms as usize), crate::MAX_WAIT_MS as usize, crate::MAX_WAIT_MS as usize)?;
            let _place = door.waits.enter(Instant::now()).ok_or_else(|| fail(Code::Busy, "Too many waits at once, ask again"))?;
            // (half a second before the client's own deadline: the reply still has to travel)
            let end = (Instant::now() + Duration::from_millis(wait as u64)).min(deadline.checked_sub(Duration::from_millis(500)).unwrap_or(deadline));
            Ok(door.jobs.jobs(hands, since.as_deref(), end, gone))
        }
        Act::Answer { job, question, choice, each, text, by } => {
            person(by)?;
            if job.starts_with('w') {
                return Err(fail(Code::Denied, "A question of the Explorer's own window is answered there"));
            }
            door.jobs.answer(&job, &question, &choice, &each, text.map(|t| t.0), by)?;
            Ok(json!({}))
        }
        Act::Job { job, what } => job_do(door, hands, &job, what),
    }
}

fn person(by: By) -> Result<(), Fail> {
    if by == By::Window {
        return Err(fail(Code::BadRequest, "by is hand or max"));
    }
    Ok(())
}

fn named(act: &str, by: By) -> Result<(), Fail> {
    person(by)?;
    if act.is_empty() || act.chars().count() > 64 {
        return Err(fail(Code::BadRequest, "act must have 1 to 64 letters"));
    }
    Ok(())
}

fn job_of(id: String) -> Answer {
    Ok(json!({"job": id}))
}

fn lower(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

/// Whether `inner` is `outer` or lies in it.
fn within(inner: &Path, outer: &Path) -> bool {
    let (i, o) = (lower(inner), lower(outer));
    i == o || i.starts_with(&format!("{o}\\"))
}

/// A folder as its disk writes it: no short names and no junctions on the way, and this PC's own share of a disk (`\\pc\c$`) is the disk.
fn real(path: &Path) -> PathBuf {
    let Ok(real) = path.canonicalize() else { return path.to_owned() };
    let text = real.to_string_lossy();
    let Some(unc) = text.strip_prefix(r"\\?\UNC\") else { return PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)) };
    let mut parts = unc.splitn(3, '\\').skip(1);
    let (share, rest) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    match share.strip_suffix('$').filter(|d| d.len() == 1 && d.as_bytes()[0].is_ascii_alphabetic()) {
        Some(drive) => PathBuf::from(format!("{drive}:\\{rest}")),
        None => PathBuf::from(format!(r"\\{unc}")),
    }
}

/// His places (4.1), read once for an act: a drive, a known folder itself or a folder that holds one, and the folders of Windows and its
/// programs with all they hold. By their ids too: a thing has many paths.
struct Places {
    known: Vec<String>,
    windows: Vec<String>,
    ids: HashSet<String>,
    parents: HashMap<PathBuf, PathBuf>,
}

impl Places {
    fn new() -> Self {
        let known = [rf_win::KnownFolder::Desktop, rf_win::KnownFolder::Downloads, rf_win::KnownFolder::Documents, rf_win::KnownFolder::Pictures,
            rf_win::KnownFolder::Music, rf_win::KnownFolder::Videos, rf_win::KnownFolder::Profile];
        let known: Vec<PathBuf> = known.iter().filter_map(|k| k.path()).collect();
        let windows: Vec<PathBuf> = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData"].iter()
            .filter_map(|v| std::env::var_os(v)).map(PathBuf::from).filter(|p| p.parent().is_some()).collect();
        let ids = known.iter().chain(&windows).filter_map(|p| id_of(p)).collect();
        let both = |v: Vec<PathBuf>| v.iter().flat_map(|p| [lower(p), if there(p) { lower(&real(p)) } else { lower(p) }]).collect();
        Places { known: both(known), windows: both(windows), ids, parents: HashMap::new() }
    }

    fn has(&mut self, path: &Path, now: Option<&Item>) -> bool {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return true };
        if now.and_then(|i| i.id.as_ref()).is_some_and(|id| self.ids.contains(id)) {
            return true;
        }
        let parent = self.parents.entry(parent.to_owned()).or_insert_with(|| real(parent));
        let real = now.map_or_else(|| parent.join(name), |i| parent.join(&i.name));
        let inside = |inner: &str, outer: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'));
        [lower(path), lower(&real)].iter().any(|p| self.known.iter().any(|k| inside(k, p)) || self.windows.iter().any(|w| inside(p, w) || inside(w, p)))
    }
}

/// Whether the disk or the server of a path answers (a server that sleeps is asked for two seconds, not twenty).
fn there(path: &Path) -> bool {
    item::server(path).is_none_or(|s| rf_win::netprobe::answers(&s))
}

fn id_of(path: &Path) -> Option<String> {
    if !there(path) {
        return None;
    }
    item::one(path).ok().and_then(|(row, volume)| Item::new(path, &row, volume).id)
}

/// Why Windows will not take a name, or None.
pub(crate) fn bad_name(name: &str) -> Option<String> {
    const KEPT: [&str; 22] = ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1",
        "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9"];
    if name.trim().is_empty() {
        return Some("A name cannot be empty".into());
    }
    if name.encode_utf16().count() > 255 {
        return Some("A name can have at most 255 letters".into());
    }
    if let Some(c) = name.chars().find(|c| c.is_control() || r#"<>:"/\|?*"#.contains(*c)) {
        return Some(format!("A name cannot hold {c:?}"));
    }
    if name.ends_with(['.', ' ']) {
        return Some("A name cannot end in a dot or a space".into());
    }
    let stem = name.split('.').next().unwrap_or("").trim_end().to_uppercase();
    KEPT.contains(&stem.as_str()).then(|| format!("Windows keeps the name {stem} for itself"))
}

/// What the person saw is what is touched: each thing as it is now, or `changed` with every one that differs.
fn seen(things: &[Thing], moving: bool) -> Result<Vec<(PathBuf, Item)>, Fail> {
    if things.is_empty() {
        return Err(fail(Code::BadRequest, "things is empty"));
    }
    if things.len() > THINGS {
        return Err(fail(Code::Busy, format!("At most {THINGS} things in one act")));
    }
    let mut out = Vec::with_capacity(things.len());
    let mut changed = Vec::new();
    let mut places = moving.then(Places::new);
    for thing in things {
        let path = item::absolute(&thing.path)?;
        let now = match item::one(&path) {
            Ok((row, volume)) => Some(Item::new(&path, &row, volume)),
            Err(f) if f.code == Code::Gone => None,
            Err(f) => return Err(f),
        };
        let same = now.as_ref().is_some_and(|now| match &thing.id {
            Some(id) => now.id.as_deref() == Some(id.as_str()),
            None => now.size == thing.size && now.modified == thing.modified,
        });
        match now {
            Some(now) if same => {
                if places.as_mut().is_some_and(|p| p.has(&path, Some(&now))) {
                    return Err(fail(Code::Denied, format!("{} is one of his places, or holds one: it is never moved, renamed or sent to the bin", path.display())));
                }
                out.push((path, now));
            }
            now => changed.push(json!({"path": path.to_string_lossy(), "item": now})),
        }
    }
    if !changed.is_empty() {
        let mut f = fail(Code::Changed, format!("{} of the things changed since they were seen", changed.len()));
        f.more = Some(json!({"things": changed}));
        return Err(f);
    }
    Ok(out)
}

/// A folder of the request that is there.
fn folder(path: &str) -> Result<PathBuf, Fail> {
    let path = item::resolve(path)?;
    if item::metadata(&path)?.file_attributes() & 0x10 == 0 {
        return Err(fail(Code::BadRequest, format!("Not a folder: {}", path.display())));
    }
    Ok(path)
}

fn names(paths: &[PathBuf]) -> String {
    let first = paths.first().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match paths.len() {
        0 | 1 => first,
        n => format!("{first} and {} more", n - 1),
    }
}

fn transfer(door: &Arc<Door>, hands: &Arc<dyn Hands>, kind: Transfer, things: Vec<Thing>, to: &str, clash: Clash, act: &str, by: By) -> Answer {
    named(act, by)?;
    if let Some(id) = door.jobs.same_act(act) {
        return job_of(id);
    }
    let to = folder(to)?;
    let move_ = kind == Transfer::Move;
    let seen = seen(&things, move_)?;
    if let Some((p, _)) = seen.iter().find(|(p, i)| i.dir && within(&to, p)) {
        return Err(fail(Code::InsideItself, format!("{} cannot go into itself", p.display())));
    }
    let brings = seen.iter().filter(|(_, i)| i.online_only).count();
    let paths: Vec<PathBuf> = seen.into_iter().map(|(p, _)| p).collect();
    let (what, verb) = if move_ { (What::Move, "Moving") } else { (What::Copy, "Copying") };
    let title = format!("{verb} {} to {}", names(&paths), to.display());
    let id = match door.jobs.begin(Some(act), by, what, title, Some(to.clone()), paths.len(), brings)? {
        Begun::Same(id) => return job_of(id),
        Begun::New(id) => id,
    };
    // (a move into its own folder is done, and nothing changes)
    let (here, paths): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| move_ && p.parent() == Some(to.as_path()));
    if paths.is_empty() {
        door.jobs.end(&id, |j| {
            j.made = here;
            j.state = State::Done;
        });
        return job_of(id);
    }
    let things = paths.clone();
    let work = move |t: &Arc<Tracker>| {
        // a copy beside itself goes on its own: the engine names it as the Explorer does, and it never meets itself as a clash
        let (beside, rest): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| p.parent() == Some(to.as_path()));
        let mut result = Ok(true);
        for group in [beside, rest] {
            if group.is_empty() || t.cancel.load(Ordering::Relaxed) {
                continue;
            }
            match fastcopy::transfer(kind, &group, &to, t.clone()) {
                Ok(true) => (),
                Ok(false) => result = Ok(false),
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        let pairs = t.results.lock().unwrap().clone();
        let mut made = tops(&pairs, &to);
        made.extend(here);
        let record = (!pairs.is_empty()).then(|| if move_ { Record::Move(pairs) } else { Record::Copy(pairs) });
        Done { result, made, record, stayed: Vec::new(), prints: HashMap::new() }
    };
    let to = door.jobs.with(&id, |j| j.to.clone()).flatten();
    launch(door, hands, &id, what, things, to, clash, false, work)
}

/// What now sits directly in the folder: the new item, or the folder a merge went into.
fn tops(pairs: &[Pair], to: &Path) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    pairs.iter().filter_map(|(_, made)| made.strip_prefix(to).ok()?.components().next().map(|first| to.join(first)))
        .filter(|p| seen.insert(p.clone())).collect()
}

fn bin(door: &Arc<Door>, hands: &Arc<dyn Hands>, things: Vec<Thing>, act: &str, by: By) -> Answer {
    named(act, by)?;
    if let Some(id) = door.jobs.same_act(act) {
        return job_of(id);
    }
    let paths: Vec<PathBuf> = seen(&things, true)?.into_iter().map(|(p, _)| p).collect();
    let title = format!("Sending {} to the Recycle Bin", names(&paths));
    let id = match door.jobs.begin(Some(act), by, What::Bin, title, None, paths.len(), 0)? {
        Begun::Same(id) => return job_of(id),
        Begun::New(id) => id,
    };
    let things = paths.clone();
    let work = move |t: &Arc<Tracker>| {
        let result = fileops::delete_tracked(&paths, false, t.clone());
        let pairs = t.results.lock().unwrap().clone();
        Done { result, made: pairs.iter().map(|(_, b)| b.clone()).collect(), record: (!pairs.is_empty()).then_some(Record::Bin(pairs)), stayed: Vec::new(), prints: HashMap::new() }
    };
    launch(door, hands, &id, What::Bin, things, None, Clash::Ask, false, work)
}

fn made_answer(door: &Arc<Door>, id: String, wait: bool) -> Answer {
    let until = if wait { Instant::now() + MADE_WAIT } else { Instant::now() };
    Ok(match door.jobs.made(&id, until) {
        Some(made) => json!({"job": id, "made": made.to_string_lossy()}),
        None => json!({"job": id}),
    })
}

fn rename(door: &Arc<Door>, hands: &Arc<dyn Hands>, thing: Thing, name: String, act: &str, by: By) -> Answer {
    named(act, by)?;
    if let Some(id) = door.jobs.same_act(act) {
        return made_answer(door, id, false);
    }
    let (path, _) = seen(std::slice::from_ref(&thing), true)?.remove(0);
    if let Some(why) = bad_name(&name) {
        return Err(fail(Code::BadName, why));
    }
    let new = path.with_file_name(&name);
    let only_capitals = path.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == name.to_lowercase());
    if !only_capitals && std::fs::symlink_metadata(&new).is_ok() {
        return Err(fail(Code::Exists, format!("There is already something called {name} in that folder")));
    }
    let title = format!("Renaming {} to {name}", names(std::slice::from_ref(&path)));
    let id = match door.jobs.begin(Some(act), by, What::Rename, title, None, 1, 0)? {
        Begun::Same(id) => return made_answer(door, id, false),
        Begun::New(id) => id,
    };
    let things = vec![path.clone()];
    let work = move |t: &Arc<Tracker>| match fileops::rename_tracked(&path, &name, t.clone()) {
        Ok(true) => Done { result: Ok(true), made: vec![new.clone()], record: Some(Record::Rename(path, new)), stayed: Vec::new(), prints: HashMap::new() },
        result => Done { result, made: Vec::new(), record: None, stayed: Vec::new(), prints: HashMap::new() },
    };
    launch(door, hands, &id, What::Rename, things, None, Clash::Ask, false, work)?;
    made_answer(door, id, true)
}

/// `new_folder` and `new_file`.
fn new_thing(door: &Arc<Door>, hands: &Arc<dyn Hands>, what: What, inside: &str, name: String, act: &str, by: By) -> Answer {
    named(act, by)?;
    if let Some(id) = door.jobs.same_act(act) {
        return made_answer(door, id, false);
    }
    let dir = folder(inside)?;
    if let Some(why) = bad_name(&name) {
        return Err(fail(Code::BadName, why));
    }
    let file = what == What::NewFile;
    let title = format!("A new {} {name} in {}", if file { "file" } else { "folder" }, dir.display());
    let id = match door.jobs.begin(Some(act), by, what, title, Some(dir.clone()), 1, 0)? {
        Begun::Same(id) => return made_answer(door, id, false),
        Begun::New(id) => id,
    };
    let things = vec![dir.clone()];
    let make = if file { rf_win::nx_flow::new_file_tracked } else { fileops::new_folder_tracked };
    let work = move |t: &Arc<Tracker>| match make(&dir, &name, t.clone()) {
        Ok(p) => Done { result: Ok(true), made: vec![p.clone()], record: Some(if file { Record::NewFile(p) } else { Record::NewFolder(p) }), stayed: Vec::new(), prints: HashMap::new() },
        Err(e) => Done { result: Err(e), made: Vec::new(), record: None, stayed: Vec::new(), prints: HashMap::new() },
    };
    launch(door, hands, &id, what, things, None, Clash::Ask, false, work)?;
    made_answer(door, id, true)
}

/// What a work leaves for the job.
pub(crate) struct Done {
    result: anyhow::Result<bool>,
    made: Vec<PathBuf>,
    record: Option<Record>,
    stayed: Vec<(PathBuf, String)>,
    /// How a thing looked the moment it was made, when that was well before the end of the job.
    prints: HashMap<PathBuf, Option<u64>>,
}

#[allow(clippy::too_many_arguments)]
fn launch(
    door: &Arc<Door>, hands: &Arc<dyn Hands>, id: &str, what: What, things: Vec<PathBuf>, to: Option<PathBuf>, clash: Clash, undoing: bool,
    work: impl FnOnce(&Arc<Tracker>) -> Done + Send + 'static,
) -> Answer {
    let keep = Arc::new(Keep::default());
    let fit = fit(door.jobs.clone(), hands.clone(), id.to_owned(), keep.clone(), clash, undoing);
    let (table, h, job) = (door.jobs.clone(), hands.clone(), id.to_owned());
    let work = Box::new(move |t: Arc<Tracker>| {
        let done = work(&t);
        finish(&table, &h, &job, &t, &keep, done)
    });
    if !hands.start(Start { what, things, to, fit, work }) {
        door.jobs.lost(id);
        return Err(fail(Code::Busy, "Nitro Explorer is closing"));
    }
    job_of(id.to_owned())
}

/// An error whose sentence is already for a person.
#[derive(Debug)]
struct Told(String);

impl std::fmt::Display for Told {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Told {}

fn why(question: Option<Question>) -> String {
    match question {
        Some(Question::ForGood) => "the Recycle Bin would not take it, and it was kept".into(),
        Some(Question::Admin) => "it needs the administrator, and the answer was no".into(),
        None => "it could not be done: it is in use, it arrived in part, or the file in its place could not be kept".into(),
    }
}

/// What an answer of no left where it was, when that is what the error says.
fn left_by(e: &anyhow::Error) -> Option<Vec<(PathBuf, String)>> {
    if let Some(s) = e.downcast_ref::<Skipped>() {
        return Some(s.left.iter().map(|p| (p.clone(), why(Some(s.question)))).collect());
    }
    e.downcast_ref::<HeldSkipped>().map(|h| h.left.iter().map(|p| (p.clone(), "another program holds it".to_string())).collect())
}

fn finish(table: &Arc<Table>, hands: &Arc<dyn Hands>, id: &str, t: &Arc<Tracker>, keep: &Arc<Keep>, done: Done) -> anyhow::Result<bool> {
    let replaced = std::mem::take(&mut *keep.replaced.lock().unwrap());
    let mut stayed: Vec<(PathBuf, String)> = keep.stayed.lock().unwrap().iter().map(|(p, q)| (p.clone(), why(*q))).collect();
    stayed.extend(done.stayed);
    let cancelled = t.cancel.load(Ordering::Relaxed);
    let mut error = None;
    let back = match done.result {
        Ok(ok) => Ok(ok),
        Err(e) => {
            if let Some(left) = left_by(&e) {
                stayed.extend(left);
                Ok(false)
            } else {
                let text = format!("{e:#}");
                let (code, sentence) = if let Some(told) = e.downcast_ref::<Told>() {
                    (Code::Denied, told.0.clone())
                } else if text.contains("destination gone") {
                    (Code::Gone, "The folder it was going to is gone".to_string())
                } else {
                    (Code::Denied, format!("Windows could not do it: {text}"))
                };
                error = Some((sentence, code));
                Err(e)
            }
        }
    };
    let state = match &back {
        _ if cancelled => State::Stopped,
        Err(_) => State::Failed,
        Ok(ok) if *ok && stayed.is_empty() => State::Done,
        Ok(_) => State::Partly,
    };
    let as_left = match &done.record {
        // (a file he worked on while the job still ran is not its source's twin any more: it is his already)
        Some(Record::Copy(pairs)) => pairs.iter().map(|(src, made)| Left { path: made.clone(), print: print(made).filter(|_| twin(src, made)), id: None }).collect(),
        Some(Record::Move(pairs)) => pairs.iter().map(|(_, made)| Left { path: made.clone(), print: print(made), id: id_of(made) }).collect(),
        // (what he did to it while the job went on is his already)
        Some(Record::Made(all)) => all.iter().map(|made| Left { path: made.clone(), print: done.prints.get(made).copied().unwrap_or_else(|| print(made)), id: None }).collect(),
        Some(Record::Rename(_, made) | Record::NewFolder(made) | Record::NewFile(made)) => vec![Left { path: made.clone(), print: None, id: id_of(made) }],
        _ => Vec::new(),
    };
    if let Some(record) = &done.record {
        hands.record(record.clone());
    }
    let left = stayed.len();
    let arrived = !done.made.is_empty();
    let mut cut = None;
    table.end(id, |j| {
        cut = j.clip.take();
        j.state = state;
        j.error = error;
        j.made = done.made;
        j.stayed = stayed;
        j.record = done.record.map(Arc::new);
        j.replaced = replaced;
        j.left = as_left;
    });
    if let Some(seq) = cut.filter(|_| arrived) {
        run::spent(hands, seq);
    }
    match state {
        State::Partly => Err(anyhow::anyhow!("{left} stayed where they were")),
        _ => back,
    }
}

/// The door's questions in the tracker of one job.
fn fit(table: Arc<Table>, hands: Arc<dyn Hands>, id: String, keep: Arc<Keep>, clash: Clash, undoing: bool) -> Fit {
    Box::new(move |op, t: &mut Tracker| {
        table.started(&id, op, t);
        t.keep = Some(keep.clone());
        let old = std::mem::replace(&mut t.on_progress, Box::new(|_, _, _| {}));
        let (progress, job) = (table.clone(), id.clone());
        t.on_progress = Box::new(move |total: u32, done: u32, now: Option<String>| {
            progress.progress(&job, total, done, now.clone());
            old(total, done, now);
        });
        let asker = Arc::new(Asker { table, hands, id, cancel: t.cancel.clone(), keep });
        let a = asker.clone();
        t.ask = Some(Box::new(move |list: &[Conflict]| a.exists(list, clash, !undoing)));
        let a = asker.clone();
        t.in_use = Some(Box::new(move |items: &[PathBuf], held: Held| a.in_use(items, held)));
        let a = asker.clone();
        t.no_room = Some(Box::new(move |folder: &Path, need: u64, free: u64| a.no_room(folder, need, free)));
        t.before_windows = Some(Arc::new(move |q: Question, paths: &[PathBuf]| asker.windows(q, paths, undoing)));
    })
}

struct Asker {
    table: Arc<Table>,
    hands: Arc<dyn Hands>,
    id: String,
    cancel: Arc<AtomicBool>,
    keep: Arc<Keep>,
}

fn texts(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().take(LISTED).map(|p| p.to_string_lossy().into_owned()).collect()
}

/// Which names a question lists, at most 200: those whose file would be lost come first.
fn named_first(kept: &[bool]) -> Vec<usize> {
    let mut all: Vec<usize> = (0..kept.len()).collect();
    if all.len() > LISTED {
        all.sort_by_key(|&n| kept[n]);
        all.truncate(LISTED);
    }
    all
}

impl Asker {
    fn ask(&self, asked: Asked) -> Option<Choice> {
        self.table.ask(&self.hands, &self.id, &self.cancel, asked)
    }

    fn exists(&self, list: &[Conflict], clash: Clash, replace: bool) -> Option<Vec<Resolve>> {
        match clash {
            Clash::KeepBoth => return Some(vec![Resolve::KeepBoth; list.len()]),
            Clash::Skip => return Some(vec![Resolve::Skip; list.len()]),
            Clash::Ask => (),
        }
        let files: Vec<PathBuf> = list.iter().filter(|c| !c.dst_dir).map(|c| c.dst.clone()).collect();
        let mut kept_files = nx_engine::can_keep_all(&files).into_iter();
        // (a folder is merged, not replaced: what inside it cannot be kept stays, and is named)
        let kept: Vec<bool> = list.iter().map(|c| c.dst_dir || kept_files.next().unwrap_or(false)).collect();
        let seen: HashMap<&Path, nx_engine::Seen> = list.iter().zip(&kept).filter(|(_, kept)| !**kept).map(|(c, _)| (&*c.dst, nx_engine::seen(&c.dst))).collect();
        let named = named_first(&kept);
        let mut in_list = vec![false; list.len()];
        named.iter().for_each(|&n| in_list[n] = true);
        let fixed: Vec<bool> = list.iter().map(Conflict::mismatched).collect();
        let side = |dir: bool, size: u64, time: Option<std::time::SystemTime>| json!({"size": (!dir).then_some(size), "modified": time.map(ms), "dir": dir});
        let shown: Vec<Value> = named.iter().map(|&n| (n, &list[n])).map(|(n, c)| {
            let mut can = if replace && !fixed[n] { vec!["replace"] } else { Vec::new() };
            can.extend(["skip", "keep_both"]);
            json!({"n": n, "name": c.dst.file_name().map(|s| s.to_string_lossy()), "from": side(c.src_dir, c.src_size, c.src_time),
                "to": side(c.dst_dir, c.dst_size, c.dst_time), "can": can, "kept": kept[n]})
        }).collect();
        let body = json!({"count": list.len(), "not_kept": kept.iter().filter(|k| !**k).count(), "list": shown});
        let rule = Rule::Exists { dsts: list.iter().map(|c| c.dst.clone()).collect(), kept, shown: in_list, fixed, replace };
        let Some(Choice::Resolve(answers, lost)) = self.ask(Asked { kind: "exists", body, rule, window: Some(WindowAsk::Exists(list.to_vec())) }) else {
            // (a dialog that was closed stops the job, not only this part of it)
            self.cancel.store(true, Ordering::Relaxed);
            return None;
        };
        let lost = lost.into_iter().filter_map(|p| seen.get(&*p).map(|s| (p.clone(), *s)));
        self.keep.without_bin.lock().unwrap().extend(lost);
        Some(answers)
    }

    fn in_use(&self, items: &[PathBuf], held: Held) -> bool {
        let mut programs: Vec<String> = rf_win::lockers::who_holds_within(items, Duration::from_secs(1)).into_iter().map(|l| l.name).collect();
        programs.sort();
        programs.dedup();
        let body = json!({"count": items.len(), "things": texts(items), "programs": programs});
        matches!(self.ask(Asked { kind: "in_use", body, rule: Rule::InUse, window: Some(WindowAsk::InUse(items.to_vec(), held)) }), Some(Choice::Yes))
    }

    fn no_room(&self, folder: &Path, need: u64, free: u64) -> NoRoom {
        let body = json!({"need": need, "free": free, "to": folder.to_string_lossy()});
        match self.ask(Asked { kind: "no_room", body, rule: Rule::NoRoom, window: Some(WindowAsk::NoRoom(folder.to_owned(), need, free)) }) {
            Some(Choice::Room(answer @ (NoRoom::Retry | NoRoom::Anyway))) => answer,
            _ => {
                self.cancel.store(true, Ordering::Relaxed);
                NoRoom::Cancel
            }
        }
    }

    fn windows(&self, q: Question, paths: &[PathBuf], undoing: bool) -> bool {
        match q {
            // (an undo sends to the bin, never deletes for good: what the bin will not take stays, and is named)
            Question::ForGood if undoing => false,
            Question::ForGood => {
                let things: Vec<Value> = paths.iter().take(LISTED).map(|p| {
                    let why = if rf_win::localized::is_network(p) { "a network folder has no Recycle Bin" } else { "the Recycle Bin will not take it: too big for it, or on a stick" };
                    json!({"path": p.to_string_lossy(), "why": why})
                }).collect();
                let asked = Asked { kind: "for_good", body: json!({"count": paths.len(), "things": things}), rule: Rule::ForGood, window: Some(WindowAsk::ForGood(paths.to_vec())) };
                matches!(self.ask(asked), Some(Choice::Yes))
            }
            Question::Admin => {
                let asked = Asked { kind: "admin", body: json!({"count": paths.len(), "things": texts(paths)}), rule: Rule::Admin, window: None };
                matches!(self.ask(asked), Some(Choice::Yes))
            }
        }
    }
}

/// A thing a job made, as the job left it.
#[derive(Clone, Debug)]
pub(crate) struct Left {
    path: PathBuf,
    print: Option<u64>,
    id: Option<String>,
}

/// Whether the thing a job left is still the one under that name.
fn still(left: &Left) -> Result<(), String> {
    if std::fs::symlink_metadata(&left.path).is_err() {
        return Err("it is no longer there".into());
    }
    match (&left.id, id_of(&left.path)) {
        (Some(was), Some(now)) if *was != now => Err("another thing has its name now".into()),
        _ => Ok(()),
    }
}

/// Whether a copy is as its source is: the same size and time (two seconds of play, for the clock of a stick), and in a folder nothing
/// that the source has not.
fn twin(src: &Path, made: &Path) -> bool {
    let (Ok(a), Ok(b)) = (std::fs::symlink_metadata(src), std::fs::symlink_metadata(made)) else { return false };
    if b.is_symlink() || a.is_symlink() {
        return a.is_symlink() == b.is_symlink();
    }
    if b.is_dir() {
        return a.is_dir() && std::fs::read_dir(made).is_ok_and(|mut l| l.all(|e| e.is_ok_and(|e| twin(&src.join(e.file_name()), &e.path()))));
    }
    let near = |x: std::time::SystemTime, y| x.duration_since(y).unwrap_or_else(|e| e.duration()) <= Duration::from_secs(2);
    a.is_file() && a.len() == b.len() && a.modified().ok().zip(b.modified().ok()).is_some_and(|(x, y)| near(x, y))
}

/// What a thing a copy or a move made looks like: a file by its size and time, a folder by all it holds. Its undo leaves what
/// changed since.
pub(crate) fn print(path: &Path) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let reparse = |m: &std::fs::Metadata| m.file_attributes() & 0x400 != 0;
    let m = std::fs::symlink_metadata(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if !m.is_dir() || reparse(&m) {
        (m.is_dir(), m.len(), m.last_write_time()).hash(&mut h);
        return Some(h.finish());
    }
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir).ok()?.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let Ok(m) = e.metadata() else { continue };
            e.path().strip_prefix(path).ok()?.hash(&mut h);
            if m.is_dir() && !reparse(&m) {
                stack.push(e.path());
            } else {
                (m.len(), m.last_write_time()).hash(&mut h);
            }
        }
    }
    Some(h.finish())
}

/// Whether a file is there with nothing written in it.
fn empty_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && m.len() == 0)
}

/// The things of a record that are not as the job left them.
fn not_as_left(record: &Record, left: &[Left]) -> Vec<PathBuf> {
    let others = || left.iter().filter(|l| still(l).is_err()).map(|l| l.path.clone()).collect::<Vec<_>>();
    let gone = |p: &Path| std::fs::symlink_metadata(p).is_err();
    match record {
        Record::Copy(_) | Record::Move(_) | Record::Made(_) => left.iter().filter(|l| l.print.is_none() || print(&l.path) != l.print).map(|l| l.path.clone()).collect(),
        Record::Bin(pairs) => pairs.iter().filter(|(_, b)| gone(b)).map(|(o, _)| o.clone()).collect(),
        Record::Rename(..) => others(),
        Record::NewFolder(p) => if std::fs::read_dir(p).map_or(true, |mut r| r.next().is_some()) { vec![p.clone()] } else { others() },
        Record::NewFile(p) => if empty_file(p) { others() } else { vec![p.clone()] },
    }
}

fn undo(door: &Arc<Door>, hands: &Arc<dyn Hands>, job: &str, act: &str, by: By) -> Answer {
    named(act, by)?;
    if let Some(id) = door.jobs.same_act(act) {
        return job_of(id);
    }
    let gone = || fail(Code::Gone, format!("Job {job} can no longer be taken back"));
    let (state, record, replaced, left, made) = door.jobs.with(job, |j| (j.state, j.record.clone(), j.replaced.clone(), j.left.clone(), j.made.clone()))
        .ok_or_else(gone)?;
    if !state.ended() {
        return Err(fail(Code::Busy, format!("Job {job} is still running")));
    }
    let record = record.ok_or_else(gone)?;
    let (alive, top) = hands.records(&[&record]);
    if !alive.first().copied().unwrap_or(false) {
        return Err(gone());
    }
    // (under a newer one, a job is taken back only when its things are as it left them: 4.5)
    if top != Some(0) {
        let differ = not_as_left(&record, &left);
        if !differ.is_empty() {
            let mut f = fail(Code::Changed, "Something newer is in the undo list, and these changed since the job");
            f.more = Some(json!({"things": texts(&differ)}));
            return Err(f);
        }
    }
    let title = format!("Taking back: {}", door.jobs.with(job, |j| j.title.clone()).unwrap_or_default());
    let id = match door.jobs.begin(Some(act), by, What::Undo, title, None, made.len(), 0)? {
        Begun::Same(id) => return job_of(id),
        Begun::New(id) => id,
    };
    if !hands.take_record(&record) {
        door.jobs.end(&id, |j| {
            j.state = State::Failed;
            j.error = Some((format!("Job {job} can no longer be taken back"), Code::Gone));
        });
        return Err(gone());
    }
    // (taken back: its record is not in the list any more, and another job may leave one just like it)
    door.jobs.with(job, |j| j.record = None);
    let work = move |t: &Arc<Tracker>| take_back(t, Arc::unwrap_or_clone(record), replaced, left);
    launch(door, hands, &id, What::Undo, made, None, Clash::Ask, true, work)
}

fn conflict(src: &Path, dst: &Path) -> Conflict {
    let m = |p: &Path| std::fs::symlink_metadata(p).ok();
    let (a, b) = (m(src), m(dst));
    Conflict {
        src: src.to_owned(), dst: dst.to_owned(),
        src_dir: a.as_ref().is_some_and(|m| m.is_dir()), dst_dir: b.as_ref().is_some_and(|m| m.is_dir()),
        src_size: a.as_ref().map_or(0, |m| m.len()), dst_size: b.as_ref().map_or(0, |m| m.len()),
        src_time: a.and_then(|m| m.modified().ok()), dst_time: b.and_then(|m| m.modified().ok()),
    }
}

/// A free name beside `place`: the one asked for, or the place's own with a number.
fn beside(place: &Path, asked: Option<&str>) -> Option<PathBuf> {
    let dir = place.parent()?;
    if let Some(name) = asked.filter(|n| bad_name(n).is_none()) && std::fs::symlink_metadata(dir.join(name)).is_err() {
        return Some(dir.join(name));
    }
    let dot = place.is_file().then(|| place.extension()).flatten();
    let stem = match dot { Some(_) => place.file_stem()?, None => place.file_name()? }.to_string_lossy().into_owned();
    let ext = dot.map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    Some(fileops::unique_name(dir, &stem, &ext))
}

/// Asks about places that are taken again, without replace (the window's dialog answer is held to that too).
fn ask_taken(t: &Tracker, list: &[Conflict]) -> Option<Vec<Resolve>> {
    t.ask.as_ref().map_or_else(|| Some(vec![Resolve::Skip; list.len()]), |ask| ask(list))
}

/// What was replaced, or sent to the bin, comes back.
fn give_back(pairs: &[Pair], t: &Tracker, made: &mut Vec<PathBuf>, stayed: &mut Vec<(PathBuf, String)>) -> bool {
    if pairs.is_empty() {
        return true;
    }
    let cancel = t.cancel.clone();
    let mut r = nx_engine::give_back(pairs, &|| cancel.load(Ordering::Relaxed));
    // (a file whose place is free and still would not go: nothing to ask, it stays in the bin)
    let (taken, stuck): (Vec<Pair>, Vec<Pair>) = r.taken.into_iter().partition(|(o, _)| std::fs::symlink_metadata(o).is_ok());
    r.taken = taken;
    stayed.extend(stuck.iter().map(|(o, _)| (o.clone(), "Windows could not put it back: it is still in the Recycle Bin".to_string())));
    made.extend(r.done.iter().map(|(o, _)| o.clone()));
    let settled: HashSet<&PathBuf> = r.done.iter().chain(&r.taken).chain(&stuck).map(|(_, b)| b).collect();
    for (o, b) in pairs {
        if !settled.contains(b) {
            let why = if std::fs::symlink_metadata(b).is_err() { "it is no longer in the Recycle Bin" } else { "it was stopped: it is still in the Recycle Bin" };
            stayed.push((o.clone(), why.into()));
        }
    }
    if r.taken.is_empty() {
        return true;
    }
    let list: Vec<Conflict> = r.taken.iter().map(|(o, b)| conflict(b, o)).collect();
    let Some(answers) = ask_taken(t, &list) else {
        stayed.extend(r.taken.iter().map(|(o, _)| (o.clone(), "it was stopped: it is still in the Recycle Bin".to_string())));
        return false;
    };
    for ((o, b), answer) in r.taken.iter().zip(answers) {
        let to = match &answer {
            Resolve::KeepBoth => beside(o, None),
            Resolve::As(name) => beside(o, Some(name)),
            _ => None,
        };
        match to.filter(|to| fileops::rename_no_replace(b, to).is_ok()) {
            Some(to) => {
                if let Some(name) = b.file_name().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix("$R")) {
                    let _ = std::fs::remove_file(b.with_file_name(format!("$I{name}")));
                }
                made.push(to);
            }
            None => stayed.push((o.clone(), "its place is taken: it is still in the Recycle Bin".into())),
        }
    }
    true
}

/// An undo goes on past what would not: that is named, and the rest is taken back.
fn go_on(r: anyhow::Result<bool>, things: &[PathBuf], stayed: &mut Vec<(PathBuf, String)>) -> bool {
    let e = match r {
        Ok(ok) => return ok,
        Err(e) => e,
    };
    stayed.extend(left_by(&e).unwrap_or_else(|| {
        let there = things.iter().filter(|p| std::fs::symlink_metadata(p).is_ok());
        there.map(|p| (p.clone(), format!("Windows could not do it: {e:#}"))).collect()
    }));
    false
}

/// The undo of one job (4.5).
fn take_back(t: &Arc<Tracker>, record: Record, replaced: Vec<Pair>, left: Vec<Left>) -> Done {
    let mut made = Vec::new();
    let mut stayed: Vec<(PathBuf, String)> = Vec::new();
    let to_bin = |paths: &[PathBuf], made: &mut Vec<PathBuf>| {
        let r = fileops::delete_tracked(paths, false, t.clone());
        made.extend(t.results.lock().unwrap().drain(..).map(|(_, b)| b));
        r
    };
    let result = match record {
        Record::Copy(_) | Record::Made(_) => {
            let (go, changed): (Vec<_>, Vec<_>) = left.into_iter().partition(|l| l.print.is_some() && print(&l.path) == l.print);
            stayed.extend(changed.into_iter().map(|Left { path: p, .. }| {
                let why = if std::fs::symlink_metadata(&p).is_err() { "it is no longer there" } else { "it changed since it was made, so it is his" };
                (p, why.to_string())
            }));
            let go: Vec<PathBuf> = go.into_iter().map(|l| l.path).collect();
            Ok(go.is_empty() || go_on(to_bin(&go, &mut made), &go, &mut stayed))
        }
        Record::Move(pairs) => {
            // back to where each thing was, under its own name
            let mut groups: BTreeMap<PathBuf, (Vec<PathBuf>, fileops::Names)> = BTreeMap::new();
            for ((was, now), left) in pairs.into_iter().zip(&left) {
                let Some(dir) = was.parent() else { continue };
                if let Err(why) = still(left) {
                    stayed.push((now, why));
                    continue;
                }
                let (items, names) = groups.entry(dir.to_owned()).or_default();
                if was.file_name() != now.file_name() && let Some(name) = was.file_name() {
                    names.insert(now.clone(), name.to_owned());
                }
                items.push(now);
            }
            let mut ok = true;
            for (dir, (items, names)) in groups {
                if t.cancel.load(Ordering::Relaxed) {
                    break;
                }
                // (a folder that was emptied into another one went with it: it is made again)
                if std::fs::create_dir_all(&dir).is_err() {
                    stayed.extend(items.into_iter().map(|p| (p, "the folder it came from is gone, and could not be made again".to_string())));
                    continue;
                }
                *t.names.lock().unwrap() = names;
                ok &= go_on(fastcopy::transfer(Transfer::Move, &items, &dir, t.clone()), &items, &mut stayed);
            }
            made.extend(t.results.lock().unwrap().iter().map(|(_, now)| now.clone()));
            Ok(ok)
        }
        Record::Bin(pairs) => Ok(give_back(&pairs, t, &mut made, &mut stayed)),
        Record::Rename(old, new) => {
            let only_capitals = lower(&old) == lower(&new);
            let name = old.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if let Some(why) = left.first().and_then(|l| still(l).err()) {
                stayed.push((new, why));
                Ok(true)
            } else if !only_capitals && std::fs::symlink_metadata(&old).is_ok() {
                match ask_taken(t, &[conflict(&new, &old)]).and_then(|v| v.into_iter().next()) {
                    None => Ok(false),
                    Some(answer @ (Resolve::KeepBoth | Resolve::As(_))) => {
                        let asked = if let Resolve::As(n) = &answer { Some(n.as_str()) } else { None };
                        match beside(&old, asked).and_then(|to| Some((to.file_name()?.to_string_lossy().into_owned(), to))) {
                            Some((name, to)) => fileops::rename_tracked(&new, &name, t.clone()).inspect(|_| made.push(to)),
                            None => Ok(false),
                        }
                    }
                    Some(_) => {
                        stayed.push((new, "its old name is taken".into()));
                        Ok(true)
                    }
                }
            } else {
                fileops::rename_tracked(&new, &name, t.clone()).inspect(|_| made.push(old))
            }
        }
        Record::NewFolder(p) => {
            let empty = std::fs::read_dir(&p).is_ok_and(|mut inside| inside.next().is_none());
            if let Some(why) = left.first().and_then(|l| still(l).err()) {
                stayed.push((p, why));
                Ok(true)
            } else if !empty {
                stayed.push((p, "something is in it now, so it stays".into()));
                Ok(true)
            } else if std::fs::remove_dir(&p).is_ok() {
                // (Windows takes only an empty folder this way: what he puts in it at this moment cannot go with it)
                Ok(true)
            } else {
                to_bin(&[p], &mut made)
            }
        }
        Record::NewFile(p) => {
            if let Some(why) = left.first().and_then(|l| still(l).err()) {
                stayed.push((p, why));
                Ok(true)
            } else if !empty_file(&p) {
                stayed.push((p, "something is written in it now, so it stays".into()));
                Ok(true)
            } else {
                // (to the bin: what he writes in it at this moment is not lost)
                to_bin(&[p], &mut made)
            }
        }
    };
    // what was replaced comes back last, once the place is free
    let result = match result {
        Ok(ok) if !t.cancel.load(Ordering::Relaxed) => Ok(give_back(&replaced, t, &mut made, &mut stayed) && ok),
        Ok(ok) => {
            stayed.extend(replaced.into_iter().map(|(o, _)| (o, "it was stopped: it is still in the Recycle Bin".to_string())));
            Ok(ok)
        }
        Err(e) => {
            stayed.extend(replaced.into_iter().map(|(o, _)| (o, "it is still in the Recycle Bin".to_string())));
            Err(e)
        }
    };
    Done { result, made, record: None, stayed, prints: HashMap::new() }
}

fn job_do(door: &Arc<Door>, hands: &Arc<dyn Hands>, job: &str, what: Do) -> Answer {
    let over = || fail(Code::BadRequest, format!("Job {job} cannot do that now"));
    if let Some(op) = job.strip_prefix('w').and_then(|n| n.parse::<u64>().ok()) {
        let w = door.jobs.window_job(op).ok_or_else(|| fail(Code::Gone, format!("There is no job {job}")))?;
        let can = match what {
            Do::Pause => matches!(w.state, State::Going | State::Asks),
            Do::Resume => w.state == State::Paused,
            Do::Stop => !w.state.ended(),
            Do::Forget => w.state.ended(),
        };
        if !can {
            return Err(over());
        }
        hands.card(op, what);
        return Ok(json!({}));
    }
    let (state, op, cut) = door.jobs.with(job, |j| (j.state, j.op, j.cut.clone())).ok_or_else(|| fail(Code::Gone, format!("There is no job {job}")))?;
    match (what, state, cut) {
        (Do::Forget, State::Cut, Some(cut)) => {
            fastcopy::discard(&cut.journal);
            door.jobs.forget(job);
        }
        (Do::Forget, s, _) if s.ended() => {
            door.jobs.forget(job);
            if let Some(op) = op {
                hands.card(op, Do::Forget);
            }
        }
        (Do::Resume, State::Cut, Some(cut)) => return resume_cut(door, hands, job, cut),
        (Do::Pause | Do::Resume, s, _) if !s.ended() && s != State::Cut => door.jobs.pause(job, what == Do::Pause),
        (Do::Stop, s, _) if !s.ended() && s != State::Cut => {
            door.jobs.stop(job);
        }
        _ => return Err(over()),
    }
    Ok(json!({}))
}

/// A copy or a move that was cut goes on with its own plan and answers; an occupant of an unfinished place goes to the bin, with its
/// pair in the job's undo.
fn resume_cut(door: &Arc<Door>, hands: &Arc<dyn Hands>, job: &str, cut: rf_win::fastcopy::Interrupted) -> Answer {
    if !fastcopy::interrupted().iter().any(|j| j.journal == cut.journal) {
        door.jobs.forget(job);
        return Err(fail(Code::Gone, "That job was resumed or forgotten in the window"));
    }
    door.jobs.end(job, |j| {
        j.state = State::Going;
        j.cut = None;
    });
    let move_ = cut.kind == Transfer::Move;
    let (what, things, to) = (if move_ { What::Move } else { What::Copy }, cut.sources.clone(), cut.dest.clone());
    let dest = to.clone();
    let work = move |t: &Arc<Tracker>| {
        let result = fastcopy::resume(&cut.journal, t.clone());
        let pairs = t.results.lock().unwrap().clone();
        let made = tops(&pairs, &dest);
        let record = (!pairs.is_empty()).then(|| if move_ { Record::Move(pairs) } else { Record::Copy(pairs) });
        Done { result, made, record, stayed: Vec::new(), prints: HashMap::new() }
    };
    launch(door, hands, job, what, things, Some(to), Clash::Ask, false, work)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn his_place(path: &Path) -> bool {
        Places::new().has(path, None)
    }

    #[test]
    fn his_places_and_what_is_inside_them() {
        let documents = rf_win::KnownFolder::Documents.path().unwrap();
        let windows = PathBuf::from(std::env::var("SystemRoot").unwrap());
        for place in [PathBuf::from(r"C:\"), PathBuf::from(r"D:\"), documents.clone(), rf_win::KnownFolder::Profile.path().unwrap(), windows.join("System32")] {
            assert!(his_place(&place), "{place:?}");
        }
        assert!(his_place(&PathBuf::from(documents.to_string_lossy().to_uppercase())), "in any capitals");
        // the same places under another path, and the folders that hold them
        let profile = rf_win::KnownFolder::Profile.path().unwrap();
        let share = |p: &Path| PathBuf::from(format!(r"\\localhost\{}", p.to_string_lossy().replacen(':', "$", 1)));
        for place in [PathBuf::from(r"C:\PROGRA~1\anything"), PathBuf::from(r"C:\Documents and Settings").join(profile.file_name().unwrap()), share(&windows)] {
            assert!(place.parent().is_none_or(|p| std::fs::metadata(p).is_err()) || his_place(&place), "{place:?}");
        }
        assert!(his_place(profile.parent().unwrap()), "Users holds his own folder");
        for free in [documents.join("notes.txt"), std::env::temp_dir().join("x"), PathBuf::from(format!("{}x", windows.display()))] {
            assert!(!his_place(&free), "{free:?}");
        }
    }

    #[test]
    fn a_question_names_first_what_would_be_lost() {
        assert_eq!(named_first(&[true, false, true]), [0, 1, 2], "a short list is in its own order");
        let kept: Vec<bool> = (0..5_000).map(|n| n < 4_990).collect();
        let named = named_first(&kept);
        assert_eq!((named.len(), &named[..10], named[10]), (LISTED, &(4_990..5_000).collect::<Vec<_>>()[..], 0));
    }

    #[test]
    fn a_copy_is_its_sources_twin_until_somebody_works_on_it() {
        let dir = std::env::temp_dir().join(format!("nx-door-twin-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        for d in [&a, &b] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(a.join("x"), b"the first words").unwrap();
        std::fs::copy(a.join("x"), b.join("x")).unwrap();
        assert!(twin(&a, &b) && twin(&a.join("x"), &b.join("x")));
        std::fs::write(b.join("his"), b"").unwrap();
        assert!(!twin(&a, &b), "a file of his in the copy");
        std::fs::write(b.join("x"), b"his own words now").unwrap();
        assert!(!twin(&a.join("x"), &b.join("x")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_windows_takes() {
        for good in ["a.txt", "Nueva carpeta", "canción ñ 🎵", ".gitignore", "CONSOLE"] {
            assert_eq!(bad_name(good), None, "{good}");
        }
        for bad in ["", "a<b", "nul", "AUX.txt", "x.", "x "] {
            assert!(bad_name(bad).is_some(), "{bad}");
        }
    }
}
