//! nx: The verbs of the control door that LOOK: places, look, inside, find, picture, details, changes, go, gathered; and those that DO (`acts`):
//! copy, move, bin, rename, new_folder, undo of a job, jobs, answer, job, run, unpack, pack, clip, menu, new_file. The contract is
//! Nitro's `product/flow/explorer/DOOR.md`, and `LIVE.md` beside it for `go` and what comes after `job`. Looking
//! never touches a file and never waits for the window: a verb runs on a thread of the door's own, beside the client's, so that a disk
//! that does not answer costs its budget and no more.
#![cfg(windows)]

mod acts;
mod changes;
mod details;
mod gate;
mod gather;
mod gathered;
mod go;
mod item;
mod jobs;
mod kind;
mod look;
mod pages;
mod picture;
mod places;
mod search;
#[cfg(test)]
mod testing;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use rf_win::{Drive, KnownFolder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use gate::Gate;
pub use acts::{Outside, reach};
pub use jobs::{Back, By, Clip, Do, Fit, Hands, LetGo, NOBODY, Pair, Record, Said, Start, State, What, WindowAsk, WindowJob, Work};

/// What only the running Explorer knows. Called on the door's threads, never on the window's.
pub trait Sources: Send + Sync + 'static {
    /// The names the Explorer shows, in the person's language.
    fn known_title(&self, folder: KnownFolder) -> String;
    fn drive_title(&self, drive: &Drive) -> String;
    /// The pinned folders, in the person's order: title and path.
    fn pinned(&self) -> Vec<(String, PathBuf)>;
    /// The last folders the person worked in, newest first.
    fn last_folders(&self, most: usize) -> Vec<PathBuf>;
    /// Whether the names index is switched on.
    fn index_on(&self) -> bool;
    /// How well a file's name answers `words` in the Explorer's own search (higher is better, `None`: it does not).
    fn scorer(&self, words: &str) -> Box<dyn Fn(&str) -> Option<i32> + Sync>;
    /// The path of a folder's alias of the Explorer's (`@work`, `@work\sub`), if there is one.
    fn alias(&self, _text: &str) -> Option<String> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    Gone,
    Denied,
    Offline,
    Slow,
    Busy,
    OnlineOnly,
    BadRequest,
    Changed,
    Exists,
    BadName,
    InsideItself,
}

/// An answer that is not one: a sentence for a person, a code for a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fail {
    pub code: Code,
    pub error: String,
    /// More fields of the answer (`changed` names the things).
    pub more: Option<Value>,
}

pub(crate) fn fail(code: Code, error: impl Into<String>) -> Fail {
    Fail { code, error: error.into(), more: None }
}

fn render(answer: Answer) -> String {
    match answer {
        Ok(mut reply) => {
            reply["ok"] = json!(true);
            reply.to_string()
        }
        Err(Fail { code, error, more }) => {
            let mut reply = json!({"ok": false, "error": error, "code": code});
            if let (Some(Value::Object(more)), Some(reply)) = (more, reply.as_object_mut()) {
                reply.extend(more);
            }
            reply.to_string()
        }
    }
}

type Answer = Result<Value, Fail>;

const VERBS: [&str; 9] = ["places", "look", "inside", "find", "picture", "details", "changes", "go", "gathered"];

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Sort {
    #[default]
    Name,
    Modified,
    Size,
    Kind,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
enum Ask {
    Places {},
    Look { path: String, most: Option<usize> },
    Inside {
        path: String,
        #[serde(default)]
        from: usize,
        count: Option<usize>,
        #[serde(default)]
        sort: Sort,
        #[serde(default)]
        desc: bool,
        #[serde(default)]
        hidden: bool,
    },
    Find { words: String, under: Option<String>, count: Option<usize> },
    Picture { path: String, px: Option<u32> },
    Details { path: String },
    Changes { paths: Vec<String>, since: Option<String>, wait_ms: Option<u64> },
    Gathered {
        kind: gathered::Which,
        #[serde(default)]
        by: gathered::By,
        #[serde(rename = "in")]
        key: Option<String>,
        #[serde(default)]
        from: usize,
        count: Option<usize>,
    },
    Go {
        text: String,
        #[serde(rename = "in")]
        inside: Option<String>,
        count: Option<usize>,
        #[serde(skip)]
        so_far: go::SoFar,
    },
}

/// How long the verbs may take. The contract's own, and longer ones for tests on a busy PC.
#[derive(Clone, Copy)]
struct Budgets {
    /// Of `look`, and the part of it that may go to reading the folder.
    look: Duration,
    look_reads: Duration,
    rest: Duration,
}

const BUDGETS: Budgets = Budgets { look: Duration::from_millis(300), look_reads: Duration::from_millis(200), rest: Duration::from_secs(2) };
const LOOKS: usize = 16;
const GOES: usize = 4;
const WAITS: usize = 8;
const DECODES: usize = 2;
/// How often a client that waits is looked for: one that left does not keep its place.
pub(crate) const LOOK_ROUND: Duration = Duration::from_millis(50);
pub(crate) const MAX_WAIT_MS: u64 = 8_000;

pub struct Door {
    sources: Box<dyn Sources>,
    pages: Arc<pages::Pages>,
    drives: Arc<places::Drives>,
    looks: Gate,
    /// The addresses' own: he types on a server that sleeps, and every letter asks about it.
    goes: Gate,
    waits: Gate,
    decodes: Gate,
    budgets: Budgets,
    gathered: Arc<gathered::Gathered>,
    jobs: Arc<jobs::Table>,
    hands: OnceLock<Arc<dyn Hands>>,
}

impl Door {
    pub fn new(sources: impl Sources) -> Arc<Self> {
        Self::with_budgets(sources, BUDGETS)
    }

    fn with_budgets(sources: impl Sources, budgets: Budgets) -> Arc<Self> {
        let (looks, goes, waits, decodes) = (Gate::new(LOOKS), Gate::new(GOES), Gate::new(WAITS), Gate::new(DECODES));
        Arc::new(Self {
            sources: Box::new(sources), pages: Arc::default(), drives: Arc::default(), looks, goes, waits, decodes, budgets, gathered: Arc::default(),
            jobs: Arc::default(),
            hands: OnceLock::new(),
        })
    }

    /// What the running Explorer does for the acts. Until it is given, an act answers `busy`.
    pub fn attach(&self, hands: Arc<dyn Hands>) {
        let _ = self.hands.set(hands);
    }

    /// The Status Center's list, each time it changes (its own operations and the door's: `jobs` reads this copy).
    pub fn window_jobs(&self, list: Vec<WindowJob>) {
        self.jobs.window_jobs(list);
    }

    /// The copies and moves an earlier run left unfinished (`fastcopy::interrupted`).
    pub fn cut(&self, list: Vec<rf_win::fastcopy::Interrupted>) {
        self.jobs.cut(list);
    }

    /// For tests: the door's clock (of "Nobody listening") goes on at once.
    #[doc(hidden)]
    pub fn skip_time(&self, by: Duration) {
        self.jobs.skip(by);
    }

    fn act(self: &Arc<Self>, line: &str, deadline: Instant, gone: &dyn Fn() -> bool) -> Answer {
        let Some(hands) = self.hands.get() else { return Err(fail(Code::Busy, "Nitro Explorer cannot act yet")) };
        let act = serde_json::from_str(line).map_err(|e| fail(Code::BadRequest, format!("Invalid control request: {e}")))?;
        // (holds in a debug build and in the tests; the release build aborts on a panic, so the acts are written not to)
        catch_unwind(AssertUnwindSafe(|| acts::run(self, hands, act, deadline, gone))).unwrap_or_else(|_| {
            log::error!("control door: an act panicked");
            Err(fail(Code::Denied, "The act failed inside the Explorer"))
        })
    }

    /// The reply to one line of the pipe, or `None` when the line asks for none of these verbs. Blocks the client's own thread, never
    /// past `deadline`, nor long after `gone` says that the client left.
    pub fn answer(self: &Arc<Self>, line: &str, deadline: Instant, gone: &dyn Fn() -> bool) -> Option<String> {
        #[derive(Deserialize)]
        struct Verb {
            cmd: String,
        }
        let verb = serde_json::from_str::<Verb>(line).ok()?.cmd;
        // (`undo` with no `job` is the old verb, for icons and windows)
        let doing = acts::VERBS.contains(&verb.as_str())
            || verb == "undo" && serde_json::from_str::<Value>(line).is_ok_and(|v| v.get("job").is_some());
        if doing {
            return Some(render(self.act(line, deadline, gone)));
        }
        if !VERBS.contains(&verb.as_str()) {
            return None;
        }
        let answer = match serde_json::from_str(line) {
            Ok(ask) => match &ask {
                // (an address is never held: what there is when its time is over, is the answer)
                Ask::Go { so_far, .. } => {
                    let so_far = so_far.clone();
                    so_far.instead_of(self.timed(ask, deadline, gone))
                }
                _ => self.timed(ask, deadline, gone),
            },
            Err(e) => Err(fail(Code::BadRequest, format!("Invalid control request: {e}"))),
        };
        Some(render(answer))
    }

    /// Runs the verb on a thread of its own and walks away from it when its time is over. Its place among the looks is free again only
    /// when it ends, so disks that hang can hold no more than those places.
    fn timed(self: &Arc<Self>, ask: Ask, deadline: Instant, gone: &dyn Fn() -> bool) -> Answer {
        let (gate, budget) = match &ask {
            Ask::Look { .. } => (&self.looks, self.budgets.look),
            Ask::Go { .. } => (&self.goes, self.budgets.look),
            Ask::Changes { since: Some(_), wait_ms, .. } => {
                (&self.waits, Duration::from_millis(wait_ms.unwrap_or(MAX_WAIT_MS).min(MAX_WAIT_MS)) + self.budgets.rest)
            }
            _ => (&self.looks, self.budgets.rest),
        };
        let started = Instant::now();
        let until = (started + budget).min(deadline);
        // (an address whose places are all held by a sleeping server is a slow one: it is answered with what is known)
        let full = if matches!(ask, Ask::Go { .. }) { Code::Slow } else { Code::Busy };
        let place = gate.enter(started).ok_or_else(|| fail(full, "Too many looks at once, ask again"))?;
        let (tx, rx) = sync_channel(1);
        let door = self.clone();
        let over = Arc::new(AtomicBool::new(false)); // nobody waits for the answer any more
        let ended = over.clone();
        let run = move || {
            item::see_placeholders();
            // (holds in a debug build and in the tests; the release build aborts on a panic, so the looks are written not to)
            let answer = catch_unwind(AssertUnwindSafe(|| door.run(ask, started, until, &ended))).unwrap_or_else(|_| {
                log::error!("control door: a look panicked");
                Err(fail(Code::Denied, "The look failed inside the Explorer"))
            });
            drop(place);
            let _ = tx.send(answer);
        };
        if std::thread::Builder::new().name("nx-door-look".into()).spawn(run).is_err() {
            return Err(fail(Code::Busy, "No thread is free for this look, ask again"));
        }
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left.min(LOOK_ROUND)) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Disconnected) => return Err(fail(Code::Denied, "The look failed inside the Explorer")),
                Err(RecvTimeoutError::Timeout) if left.is_zero() || gone() => {
                    over.store(true, Ordering::Relaxed);
                    return Err(fail(Code::Slow, "The disk did not answer in time"));
                }
                Err(RecvTimeoutError::Timeout) => (),
            }
        }
    }

    fn run(&self, ask: Ask, started: Instant, until: Instant, over: &AtomicBool) -> Answer {
        // (kept back to put the reply together, so that a look that ran out of time still says what it has)
        let reading = until - (until.saturating_duration_since(started) / 4);
        match ask {
            Ask::Places {} => places::places(&*self.sources, &self.drives, reading),
            Ask::Look { path, most } => {
                look::look(&path, at_most("most", most, 12, 500)?, until.min(started + self.budgets.look_reads))
            }
            Ask::Inside { path, from, count, sort, desc, hidden } => {
                let count = at_most("count", count, 200, 500)?;
                self.pages.inside(&path, from, count, pages::Order { sort, desc, hidden }, reading)
            }
            Ask::Find { words, under, count } => {
                search::find(&*self.sources, &words, under.as_deref(), at_most("count", count, 50, 200)?, reading)
            }
            Ask::Picture { path, px } => picture::picture(&path, px.unwrap_or(256), &self.decodes, until),
            Ask::Details { path } => details::details(&path, reading),
            Ask::Gathered { kind, by, key, from, count } => {
                let count = at_most("count", count, 200, 500)?;
                self.gathered.answer(&*self.sources, &gathered::Asked { which: kind, by, key: key.as_deref(), from, count }, reading)
            }
            Ask::Go { text, inside, count, so_far } => {
                let count = at_most("count", count, 8, 50)?;
                let until = until.min(started + self.budgets.look_reads);
                Ok(go::Reader { sources: &*self.sources, inside: go::inside(inside.as_deref())?, count, until, so_far }.read(&text).json())
            }
            Ask::Changes { paths, since, wait_ms } => {
                let wait = at_most("wait_ms", wait_ms.map(|ms| ms as usize), MAX_WAIT_MS as usize, MAX_WAIT_MS as usize)?;
                let wait = Duration::from_millis(wait as u64);
                // (half a second before the client's own deadline: the reply still has to travel)
                let end = (started + wait).min(until.checked_sub(Duration::from_millis(500)).unwrap_or(until));
                changes::changes(&paths, since.as_deref(), end, self.budgets.rest / 2, over)
            }
        }
    }
}

/// A count of the request: its default when it is left out, refused over its limit (a page cut short in silence would be read as the
/// folder's end).
fn at_most(name: &str, asked: Option<usize>, default: usize, limit: usize) -> Result<usize, Fail> {
    match asked.unwrap_or(default) {
        n if n > limit => Err(fail(Code::BadRequest, format!("{name} may be at most {limit}"))),
        n => Ok(n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, TestSources, ask, code, door};
    use std::sync::Barrier;

    #[test]
    fn other_verbs_are_not_ours_and_bad_ones_say_why() {
        let door = door();
        let soon = Instant::now() + Duration::from_secs(10);
        for line in [r#"{"cmd":"state"}"#, r#"{"cmd":"open","path":"C:\\"}"#, "null", r#"{"cmd":"look""#, r#"["state",{}]"#] {
            assert_eq!(door.answer(line, soon, &|| false), None, "{line}");
        }
        for request in [
            json!({"cmd": "look"}),
            json!({"cmd": "look", "path": "C:\\", "extra": 1}),
            json!({"cmd": "look", "path": "Downloads"}),
            json!({"cmd": "look", "path": r"\\.\PhysicalDrive0"}),
            json!({"cmd": "look", "path": r"\\localhost\pipe\x"}),
            json!({"cmd": "changes", "paths": [r"\\?\UNC\localhost\\PIPE\x"]}),
            json!({"cmd": "look", "path": r"C:\a*"}),
            json!({"cmd": "look", "path": r"C:\a.txt:hidden"}),
            json!({"cmd": "inside", "path": "C:\\", "count": 501}),
            json!({"cmd": "inside", "path": "C:\\", "sort": "colour"}),
            json!({"cmd": "find", "words": " "}),
            json!({"cmd": "find", "words": "a", "count": 201}),
            json!({"cmd": "picture", "path": "C:\\a.png", "px": 100}),
            json!({"cmd": "changes", "paths": []}),
            json!({"cmd": "changes", "paths": vec!["C:\\"; 17]}),
            json!({"cmd": "changes", "paths": ["C:\\"], "since": "nonsense"}),
            json!({"cmd": "changes", "paths": ["C:\\"], "wait_ms": 8001}),
        ] {
            assert_eq!(code(&ask(&door, request.clone())), "bad_request", "{request}");
        }
    }

    #[test]
    fn the_seventeenth_look_is_busy_at_once_and_the_waits_have_their_own_places() {
        let folder = Folder::new();
        let (inside, out) = (Arc::new(Barrier::new(LOOKS + 1)), Arc::new(Barrier::new(LOOKS + 1)));
        let (i, o) = (inside.clone(), out.clone());
        let sources = TestSources { last: Box::new(move || {
            i.wait();
            o.wait();
            Vec::new()
        }), ..Default::default() };
        let door = testing::door_with(sources);
        let token = ask(&door, json!({"cmd": "changes", "paths": [folder.path]}))["token"].clone();
        let wait = json!({"cmd": "changes", "paths": [folder.path], "since": token, "wait_ms": 3000});
        std::thread::scope(|s| {
            for _ in 0..LOOKS {
                s.spawn(|| assert_eq!(ask(&door, json!({"cmd": "places"}))["ok"], true));
            }
            inside.wait();
            let asked = Instant::now();
            assert_eq!(code(&ask(&door, json!({"cmd": "look", "path": folder.path}))), "busy");
            assert!(asked.elapsed() < Duration::from_secs(1));
            // a wait is let in beside them, and eight of them are the most
            let waits: Vec<_> = (0..WAITS).map(|_| s.spawn(|| ask(&door, wait.clone()))).collect();
            while door.waits.free() > 0 {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(code(&ask(&door, wait.clone())), "busy");
            out.wait();
            for w in waits {
                assert_eq!(w.join().unwrap()["changed"], json!([]));
            }
        });
        assert_eq!(ask(&door, json!({"cmd": "look", "path": folder.path}))["ok"], true);
        assert_eq!((door.looks.free(), door.waits.free()), (LOOKS, WAITS));
    }

    #[test]
    fn a_wait_whose_client_left_gives_its_place_back() {
        let folder = Folder::new();
        let door = door();
        let token = ask(&door, json!({"cmd": "changes", "paths": [folder.path]}))["token"].clone();
        let wait = json!({"cmd": "changes", "paths": [folder.path], "since": token, "wait_ms": 8000}).to_string();
        let asked = Instant::now();
        std::thread::scope(|s| {
            for _ in 0..WAITS {
                s.spawn(|| door.answer(&wait, testing::far(), &|| asked.elapsed() > Duration::from_millis(400)));
            }
        });
        while door.waits.free() < WAITS {
            assert!(asked.elapsed() < Duration::from_secs(4), "{} places free", door.waits.free());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_panic_answers_and_the_door_goes_on() {
        let folder = Folder::new();
        let door = testing::door_with(TestSources { last: Box::new(|| panic!("on purpose")), ..Default::default() });
        for _ in 0..LOOKS + 1 {
            let reply = ask(&door, json!({"cmd": "places"}));
            assert_eq!((reply["ok"].clone(), code(&reply)), (json!(false), "denied"));
        }
        assert_eq!(ask(&door, json!({"cmd": "look", "path": folder.path}))["ok"], true);
    }

    #[test]
    fn a_disk_that_does_not_answer_costs_the_budget() {
        let sources = TestSources { last: Box::new(|| {
            std::thread::sleep(Duration::from_millis(900));
            Vec::new()
        }), ..Default::default() };
        let door = Door::with_budgets(sources, Budgets { rest: Duration::from_millis(200), ..BUDGETS });
        let asked = Instant::now();
        assert_eq!(code(&ask(&door, json!({"cmd": "places"}))), "slow");
        assert!(asked.elapsed() < Duration::from_millis(800));
    }
}
