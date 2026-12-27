//! nx: The jobs of the door's acts (DOOR.md 4.3 and 4.4): one table that `jobs` reads, renewed by the workers and by the Status
//! Center's own list, the questions a job asks, and the first answer that counts, from the stage or from the window.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::{Condvar, Mutex, MutexGuard};
use rf_win::fastcopy::{Conflict, Interrupted, Resolve};
use rf_win::fileops::{ByteProgress, Held, NoRoom, Tracker};
pub use rf_win::nx_flow::Clip;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Code, Fail, fail};

pub type Pair = (PathBuf, PathBuf);
/// The work of an operation of the Status Center, on its own thread.
pub type Work = Box<dyn FnOnce(Arc<Tracker>) -> anyhow::Result<bool> + Send>;
/// Called with the operation's id and its tracker right before the work starts: the door puts its own questions there.
pub type Fit = Box<dyn FnOnce(u64, &mut Tracker) + Send>;
/// Where the window's answer goes.
pub type Back = Box<dyn FnOnce(Said) + Send>;
/// Takes a question away from the window, when the stage answered it first.
pub type LetGo = Box<dyn FnOnce() + Send>;

/// "Nobody listening": with no `jobs` asked for this long, the question opens in the Explorer's own window too.
pub const NOBODY: Duration = Duration::from_secs(20);
pub(crate) const RUNNING: usize = 16;
pub(crate) const THINGS: usize = 20_000;
const KEPT_FOR: Duration = Duration::from_secs(600);
const KEPT_MOST: usize = 30;
const ACT_FOR: Duration = Duration::from_secs(600);
const SHOWN: usize = 100;
const ROUND: Duration = Duration::from_millis(100);
/// Progress alone wakes the waiting `jobs` at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    #[default]
    Hand,
    Max,
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Copy,
    Move,
    Bin,
    Rename,
    NewFolder,
    NewFile,
    Unpack,
    Pack,
    Undo,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Going,
    Paused,
    Asks,
    Done,
    Partly,
    Stopped,
    Failed,
    Cut,
}

impl State {
    pub fn ended(self) -> bool {
        matches!(self, State::Done | State::Partly | State::Stopped | State::Failed)
    }
}

/// What a job of the door leaves in the Explorer's one undo list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    Copy(Vec<Pair>),
    Move(Vec<Pair>),
    /// (where it was, where it is in the bin)
    Bin(Vec<Pair>),
    /// (old path, new path)
    Rename(PathBuf, PathBuf),
    NewFolder(PathBuf),
    NewFile(PathBuf),
    /// What unpack or pack made.
    Made(Vec<PathBuf>),
}

/// An act to run as an ordinary operation of the Status Center, owned by no window.
pub struct Start {
    pub what: What,
    pub things: Vec<PathBuf>,
    pub to: Option<PathBuf>,
    pub fit: Fit,
    pub work: Work,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Do {
    Pause,
    Resume,
    Stop,
    Forget,
}

/// A question as the Explorer's window asks it, for "Nobody listening".
pub enum WindowAsk {
    Exists(Vec<Conflict>),
    InUse(Vec<PathBuf>, Held),
    NoRoom(PathBuf, u64, u64),
    ForGood(Vec<PathBuf>),
    /// The password of an archive; whether one was tried already and was wrong.
    Password(PathBuf, bool),
}

/// The window's answer.
pub enum Said {
    Exists(Option<Vec<Resolve>>),
    Yes(bool),
    Room(NoRoom),
    /// (never shown, logged or kept: `None`, he left it)
    Password(Option<String>),
}

/// An operation of the Status Center as its list knows it.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowJob {
    pub op: u64,
    pub title: String,
    pub state: State,
    pub done: u32,
    pub total: u32,
    pub bytes: (u64, u64),
    pub error: Option<String>,
}

/// What only the running Explorer can do for an act. Never called while the door holds its table.
pub trait Hands: Send + Sync + 'static {
    /// Starts the work as an operation of the Status Center. Crosses to the drawing loop and does not wait for it.
    fn start(&self, start: Start) -> bool;
    /// Pause, resume, stop or take away the card of an operation.
    fn card(&self, op: u64, what: Do);
    /// Into the Explorer's undo list (Ctrl+Z takes it back too).
    fn record(&self, record: Record);
    /// Which of these are still in the undo list, and which one is on top.
    fn records(&self, records: &[&Record]) -> (Vec<bool>, Option<usize>);
    /// Takes the record out of the list wherever it is; false when it is not there any more.
    fn take_record(&self, record: &Record) -> bool;
    /// Opens the question in the Explorer's window; the answer goes to `back`.
    fn window_ask(&self, op: u64, ask: WindowAsk, back: Back) -> LetGo;
    /// Opens or runs something outside the door (`run`, `menu`); the words of a refusal. See [`crate::reach`].
    fn outside(&self, what: crate::Outside) -> Result<(), String>;

    /// The clipboard's files. (Here so that the tests have a clipboard of their own, and never touch his.)
    fn clip_put(&self, paths: Vec<PathBuf>, cut: bool) -> anyhow::Result<()> {
        rf_win::nx_flow::clip_put(paths, cut)
    }
    fn clip_look(&self) -> anyhow::Result<Option<Clip>> {
        rf_win::nx_flow::clip_look()
    }
    fn clip_spent(&self, seq: u32) -> anyhow::Result<()> {
        rf_win::nx_flow::clip_spent(seq)
    }
}

#[derive(Clone)]
pub(crate) struct Ctl {
    pub cancel: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    pub bytes: Arc<ByteProgress>,
}

pub(crate) enum Rule {
    /// `shown`: which of them the question named; a yes never loses a file it did not name.
    Exists { dsts: Vec<PathBuf>, kept: Vec<bool>, shown: Vec<bool>, fixed: Vec<bool>, replace: bool },
    InUse,
    NoRoom,
    ForGood,
    Admin,
    Password,
}

pub(crate) enum Choice {
    /// The answer for each name, and the places he chose to replace knowing their file cannot be kept.
    Resolve(Vec<Resolve>, Vec<PathBuf>),
    Yes,
    No,
    Room(NoRoom),
    Password(String),
    Stop,
}

pub(crate) struct Asked {
    pub kind: &'static str,
    pub body: Value,
    pub rule: Rule,
    pub window: Option<WindowAsk>,
}

struct Asking {
    id: u64,
    kind: &'static str,
    body: Value,
    rule: Rule,
    answer: Option<Choice>,
    window: Option<WindowAsk>,
    let_go: Option<LetGo>,
}

pub(crate) struct Job {
    pub id: String,
    pub act: Option<String>,
    pub by: By,
    pub what: What,
    pub title: String,
    pub op: Option<u64>,
    pub state: State,
    pub count: usize,
    pub now: Option<String>,
    pub to: Option<PathBuf>,
    pub made: Vec<PathBuf>,
    pub stayed: Vec<(PathBuf, String)>,
    pub brings: usize,
    asking: Option<Asking>,
    pub error: Option<(String, Code)>,
    started: i64,
    ended: Option<i64>,
    ended_at: Option<Instant>,
    begun: Instant,
    pub ctl: Option<Ctl>,
    stop_early: bool,
    items: (u32, u32),
    pub record: Option<Arc<Record>>,
    pub replaced: Vec<Pair>,
    /// What the job made, as it was when the job ended.
    pub left: Vec<crate::acts::Left>,
    pub cut: Option<Interrupted>,
    /// The clipboard's number, when this job pastes a cut: spent once something arrived.
    pub clip: Option<u32>,
}

pub(crate) fn ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn now_ms() -> i64 {
    ms(SystemTime::now())
}

impl Job {
    pub fn new(id: String, act: Option<String>, by: By, what: What, title: String, to: Option<PathBuf>, count: usize) -> Self {
        Job {
            id, act, by, what, title, op: None, state: State::Going, count, now: None, to, made: Vec::new(), stayed: Vec::new(), brings: 0,
            asking: None, error: None, started: now_ms(), ended: None, ended_at: None, begun: Instant::now(), ctl: None, stop_early: false,
            items: (0, 0), record: None, replaced: Vec::new(), left: Vec::new(), cut: None, clip: None,
        }
    }

    fn state_now(&self) -> State {
        match self.state {
            State::Going if self.asking.as_ref().is_some_and(|a| a.answer.is_none()) => State::Asks,
            State::Going if self.ctl.as_ref().is_some_and(|c| c.paused.load(Ordering::Relaxed)) => State::Paused,
            s => s,
        }
    }

    fn view(&self, undo: bool) -> Value {
        let (bytes, of_bytes) = self.ctl.as_ref().map_or((0, 0), |c| c.bytes.get());
        let state = self.state_now();
        let part = if state.ended() && state != State::Stopped && state != State::Failed {
            1.0
        } else if of_bytes > 0 {
            bytes as f64 / of_bytes as f64
        } else if self.items.1 > 0 {
            f64::from(self.items.0) / f64::from(self.items.1)
        } else {
            0.0
        };
        let elapsed = self.begun.elapsed().as_millis() as u64;
        let left_ms = (!state.ended() && of_bytes > 0 && bytes > 0).then(|| elapsed * (of_bytes - bytes) / bytes);
        let paths = |v: &[PathBuf]| v.iter().take(SHOWN).map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let asks = self.asking.as_ref().filter(|a| a.answer.is_none()).map(|a| {
            let mut body = a.body.clone();
            body["question"] = json!(a.id.to_string());
            body["kind"] = json!(a.kind);
            body
        });
        json!({
            "id": self.id, "act": self.act, "by": self.by, "what": self.what, "title": self.title, "state": state,
            "part": (part.clamp(0.0, 1.0) * 1000.0).round() / 1000.0, "bytes": bytes, "of_bytes": of_bytes, "left_ms": left_ms,
            "count": self.count, "now": self.now, "to": self.to.as_ref().map(|p| p.to_string_lossy()), "made": paths(&self.made),
            "stayed": self.stayed.iter().take(SHOWN).map(|(p, why)| json!({"path": p.to_string_lossy(), "why": why})).collect::<Vec<_>>(),
            "brings": self.brings, "asks": asks, "undo": undo,
            "error": self.error.as_ref().map(|e| &e.0), "code": self.error.as_ref().map(|e| e.1),
            "started": self.started, "ended": self.ended,
        })
    }
}

#[derive(Default)]
struct Inner {
    rev: u64,
    bumped: Option<Instant>,
    jobs: Vec<Job>,
    acts: HashMap<String, (String, Instant)>,
    window: Vec<WindowJob>,
    window_ended: HashMap<u64, i64>,
    next: u64,
    questions: u64,
    heard: Option<Instant>,
    skew: Duration,
}

impl Inner {
    fn now(&self) -> Instant {
        Instant::now() + self.skew
    }

    fn job(&mut self, id: &str) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }

    fn prune(&mut self) {
        self.jobs.retain(|j| j.ended_at.is_none_or(|at| at.elapsed() < KEPT_FOR));
        // (a copy can run for longer than that: its act is not free while the job is in the list)
        let jobs = &self.jobs;
        self.acts.retain(|_, (id, at)| at.elapsed() < ACT_FOR || jobs.iter().any(|j| j.id == *id));
        while self.jobs.iter().filter(|j| j.ended_at.is_some()).count() > KEPT_MOST {
            let Some(i) = self.jobs.iter().position(|j| j.ended_at.is_some()) else { break };
            self.jobs.remove(i);
        }
    }
}

pub(crate) enum Begun {
    New(String),
    Same(String),
}

pub(crate) struct Table {
    inner: Mutex<Inner>,
    moved: Condvar,
    epoch: u64,
}

impl Default for Table {
    fn default() -> Self {
        Table { inner: Mutex::default(), moved: Condvar::new(), epoch: now_ms() as u64 }
    }
}

impl Table {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock()
    }

    fn bump(&self, inner: &mut Inner) {
        inner.rev += 1;
        inner.bumped = Some(Instant::now());
        self.moved.notify_all();
    }

    fn token(&self, rev: u64) -> String {
        format!("{:x}-{rev}", self.epoch)
    }

    /// For tests: the door's clock goes on by `by` at once.
    pub fn skip(&self, by: Duration) {
        let mut inner = self.lock();
        inner.skew += by;
        self.moved.notify_all();
    }

    /// The job an act already has, within ten minutes.
    pub fn same_act(&self, act: &str) -> Option<String> {
        let mut inner = self.lock();
        inner.prune();
        inner.acts.get(act).map(|(id, _)| id.clone())
    }

    /// A new job for the act, or the one it already has; `busy` when 16 run.
    pub fn begin(&self, act: Option<&str>, by: By, what: What, title: String, to: Option<PathBuf>, count: usize, brings: usize) -> Result<Begun, Fail> {
        let mut inner = self.lock();
        inner.prune();
        if let Some(act) = act && let Some((id, _)) = inner.acts.get(act) {
            return Ok(Begun::Same(id.clone()));
        }
        if inner.jobs.iter().filter(|j| !j.state.ended() && j.state != State::Cut).count() >= RUNNING {
            return Err(fail(Code::Busy, format!("{RUNNING} acts are running already, ask again when one ends")));
        }
        inner.next += 1;
        let id = format!("j{}", inner.next);
        let mut job = Job::new(id.clone(), act.map(str::to_owned), by, what, title, to, count);
        job.brings = brings;
        inner.jobs.push(job);
        if let Some(act) = act {
            inner.acts.insert(act.to_owned(), (id.clone(), Instant::now()));
        }
        self.bump(&mut inner);
        Ok(Begun::New(id))
    }

    /// A job that could not start: the Explorer is closing.
    pub fn lost(&self, id: &str) {
        self.end(id, |job| {
            job.state = State::Failed;
            job.error = Some(("Nitro Explorer is closing".into(), Code::Busy));
        });
    }

    pub fn end(&self, id: &str, change: impl FnOnce(&mut Job)) {
        let mut inner = self.lock();
        if let Some(job) = inner.job(id) {
            change(job);
            if job.state.ended() {
                job.ended = Some(now_ms());
                job.ended_at = Some(Instant::now());
                job.asking = None;
            }
        }
        self.bump(&mut inner);
    }

    /// The worker began: its operation, and what stops, pauses and counts it.
    pub fn started(&self, id: &str, op: u64, t: &Tracker) {
        let mut inner = self.lock();
        if let Some(job) = inner.job(id) {
            job.op = Some(op);
            job.ctl = Some(Ctl { cancel: t.cancel.clone(), paused: t.paused.clone(), bytes: t.bytes.clone() });
            if job.stop_early {
                t.cancel.store(true, Ordering::Relaxed);
            }
        }
        self.bump(&mut inner);
    }

    pub fn progress(&self, id: &str, total: u32, done: u32, now: Option<String>) {
        let mut inner = self.lock();
        let due = inner.bumped.is_none_or(|at| at.elapsed() >= PROGRESS_EVERY);
        if let Some(job) = inner.job(id) {
            if total > 0 {
                job.items = (done, total);
            }
            if now.is_some() {
                job.now = now;
            }
        }
        if due {
            self.bump(&mut inner);
        }
    }

    /// Waits until the job has made something or ended, at most until `until`.
    pub fn made(&self, id: &str, until: Instant) -> Option<PathBuf> {
        let mut inner = self.lock();
        loop {
            let job = inner.job(id)?;
            if let Some(made) = job.made.first() {
                return Some(made.clone());
            }
            if job.state.ended() || Instant::now() >= until {
                return None;
            }
            self.moved.wait_until(&mut inner, until);
        }
    }

    pub fn with<R>(&self, id: &str, f: impl FnOnce(&mut Job) -> R) -> Option<R> {
        self.lock().job(id).map(f)
    }

    /// A job asks and waits for the first answer, from the stage or (after [`NOBODY`]) from the window; `None`: it was stopped.
    pub fn ask(self: &Arc<Self>, hands: &Arc<dyn Hands>, id: &str, cancel: &AtomicBool, asked: Asked) -> Option<Choice> {
        let mut inner = self.lock();
        inner.questions += 1;
        let q = inner.questions;
        let at = inner.now();
        let op = {
            let job = inner.job(id)?;
            job.asking = Some(Asking { id: q, kind: asked.kind, body: asked.body, rule: asked.rule, answer: None, window: asked.window, let_go: None });
            job.op.unwrap_or(0)
        };
        self.bump(&mut inner);
        let choice = loop {
            let now = inner.now();
            let heard = inner.heard.map_or(at, |h| h.max(at));
            let job = inner.job(id)?;
            let asking = job.asking.as_mut().filter(|a| a.id == q)?;
            if let Some(choice) = asking.answer.take() {
                break Some(choice);
            }
            if cancel.load(Ordering::Relaxed) {
                break None;
            }
            if now >= heard + NOBODY {
                if matches!(asking.rule, Rule::Admin) {
                    // (Windows' own yes for the administrator is the window that asks)
                    break Some(Choice::Yes);
                }
                if let Some(window) = asking.window.take() {
                    let back = self.back(id, q);
                    drop(inner);
                    let let_go = hands.window_ask(op, window, back);
                    inner = self.lock();
                    match inner.job(id).and_then(|j| j.asking.as_mut()).filter(|a| a.id == q) {
                        Some(asking) => asking.let_go = Some(let_go),
                        None => let_go(),
                    }
                    continue;
                }
            }
            self.moved.wait_for(&mut inner, ROUND);
        };
        let let_go = inner.job(id).and_then(|j| j.asking.take()).and_then(|a| a.let_go);
        self.bump(&mut inner);
        drop(inner);
        if let Some(let_go) = let_go {
            let_go();
        }
        choice
    }

    fn back(self: &Arc<Self>, id: &str, q: u64) -> Back {
        // (the window may answer after the job is gone, or the door: it is not heard then)
        let (id, table) = (id.to_owned(), Arc::downgrade(self));
        Box::new(move |said| {
            let Some(table) = table.upgrade() else { return };
            let mut inner = table.lock();
            let Some(asking) = inner.job(&id).and_then(|j| j.asking.as_mut()).filter(|a| a.id == q && a.answer.is_none()) else { return };
            let replace_ok = matches!(asking.rule, Rule::Exists { replace: true, .. });
            asking.answer = Some(match said {
                Said::Exists(None) => Choice::Stop,
                // (no replace where the question has none: what the window's dialog offers is more than this one)
                Said::Exists(Some(v)) => Choice::Resolve(v.into_iter().map(|r| if r == Resolve::Replace && !replace_ok { Resolve::Skip } else { r }).collect(), Vec::new()),
                Said::Yes(true) => Choice::Yes,
                Said::Yes(false) => Choice::No,
                Said::Room(r) => Choice::Room(r),
                Said::Password(p) => p.filter(|p| !p.is_empty()).map_or(Choice::No, Choice::Password),
            });
            table.moved.notify_all();
        })
    }

    /// The stage's answer. The first answer counts: a question that is no longer the one asked is `changed`.
    pub fn answer(&self, id: &str, question: &str, choice: &str, each: &[Each], text: Option<String>, by: By) -> Result<(), Fail> {
        let mut inner = self.lock();
        let job = inner.job(id).ok_or_else(|| fail(Code::Gone, format!("There is no job {id}")))?;
        let asking = job.asking.as_mut().filter(|a| a.id.to_string() == question && a.answer.is_none())
            .ok_or_else(|| fail(Code::Changed, "That question is no longer the one asked"))?;
        let bad = |why: String| Err(fail(Code::BadRequest, why));
        let yes_no = |yes: &str, no: &str| match choice {
            c if c == yes => Ok(Choice::Yes),
            c if c == no => Ok(Choice::No),
            _ => Err(fail(Code::BadRequest, format!("The choice is {yes} or {no}"))),
        };
        if !each.is_empty() && !matches!(asking.rule, Rule::Exists { .. }) {
            return bad("Only a question about names takes each".into());
        }
        if text.is_some() && !matches!(asking.rule, Rule::Password) {
            return bad("Only a question about a password takes text".into());
        }
        let answer = match &asking.rule {
            Rule::Exists { dsts, kept, shown, fixed, replace } => {
                let pick = |c: &str, n: usize| -> Result<Resolve, Fail> {
                    match c {
                        "replace" if *replace && !fixed[n] => Ok(Resolve::Replace),
                        "replace" => Err(fail(Code::BadRequest, format!("Thing {n} cannot be replaced"))),
                        "skip" => Ok(Resolve::Skip),
                        "keep_both" => Ok(Resolve::KeepBoth),
                        _ => Err(fail(Code::BadRequest, "The choice is replace, skip or keep_both")),
                    }
                };
                let mut all = Vec::with_capacity(dsts.len());
                for n in 0..dsts.len() {
                    // (a general replace leaves alone what cannot be replaced: a file against a folder)
                    all.push(match pick(choice, n) {
                        Err(_) if choice == "replace" && *replace => Resolve::Skip,
                        r => r?,
                    });
                }
                for e in each {
                    if e.n >= dsts.len() {
                        return bad(format!("There is no thing {}", e.n));
                    }
                    all[e.n] = match (pick(&e.choice, e.n)?, &e.name) {
                        (Resolve::KeepBoth, Some(name)) => Resolve::As(name.clone()),
                        (_, Some(_)) => return bad("A name goes only with keep_both".into()),
                        (r, None) => r,
                    };
                }
                // (one that cannot be kept and was not named: the engine leaves it, and names it)
                let lost: Vec<PathBuf> = (0..dsts.len()).filter(|&n| all[n] == Resolve::Replace && !kept[n] && shown[n]).map(|n| dsts[n].clone()).collect();
                if !lost.is_empty() && by == By::Max {
                    return Err(fail(Code::Denied, "Replacing a file that cannot be kept is a person's answer"));
                }
                Choice::Resolve(all, lost)
            }
            Rule::InUse => yes_no("again", "skip")?,
            Rule::Admin => yes_no("go", "skip")?,
            Rule::Password => match (yes_no("go", "skip")?, text.filter(|t| !t.is_empty())) {
                (Choice::Yes, Some(text)) => Choice::Password(text),
                (Choice::Yes, None) => return bad("go needs the password in text".into()),
                (no, _) => no,
            },
            Rule::ForGood => match yes_no("delete", "keep")? {
                Choice::Yes if by == By::Max => return Err(fail(Code::Denied, "Deleting for good is a person's answer")),
                c => c,
            },
            Rule::NoRoom => match choice {
                "again" => Choice::Room(NoRoom::Retry),
                "anyway" => Choice::Room(NoRoom::Anyway),
                "stop" => Choice::Room(NoRoom::Cancel),
                _ => return bad("The choice is again, anyway or stop".into()),
            },
        };
        asking.answer = Some(answer);
        self.moved.notify_all();
        Ok(())
    }

    /// `jobs`: waits for a change after `since`, until `end` or until the client leaves.
    pub fn jobs(&self, hands: &Arc<dyn Hands>, since: Option<&str>, end: Instant, gone: &dyn Fn() -> bool) -> Value {
        let mut inner = self.lock();
        loop {
            let now = inner.now();
            inner.heard = Some(now);
            if since != Some(self.token(inner.rev).as_str()) || Instant::now() >= end || gone() {
                break;
            }
            let until = end.min(Instant::now() + crate::LOOK_ROUND);
            self.moved.wait_until(&mut inner, until);
        }
        inner.prune();
        let token = self.token(inner.rev);
        let records: Vec<Arc<Record>> = inner.jobs.iter().filter_map(|j| j.record.clone()).collect();
        drop(inner);
        // (records can be long lists: they are compared here, with the table free)
        let (alive, top) = hands.records(&records.iter().map(|r| &**r).collect::<Vec<_>>());
        // (two jobs can leave the same record, a copy made again after its undo: the newer one is the one in the list)
        let top = top.and_then(|i| records.iter().rposition(|r| r == &records[i]));
        let inner = self.lock();
        let undo_of = |r: &Option<Arc<Record>>| r.as_ref().and_then(|r| records.iter().position(|x| Arc::ptr_eq(x, r)));
        let mut list: Vec<Value> = inner.jobs.iter().map(|j| j.view(undo_of(&j.record).is_some_and(|i| alive[i]))).collect();
        let top = top.and_then(|i| inner.jobs.iter().find(|j| undo_of(&j.record) == Some(i)).map(|j| j.id.clone()));
        let ours: Vec<u64> = inner.jobs.iter().filter_map(|j| j.op).collect();
        list.extend(inner.window.iter().filter(|w| !ours.contains(&w.op)).map(|w| {
            let part = if w.bytes.1 > 0 { w.bytes.0 as f64 / w.bytes.1 as f64 } else if w.total > 0 { f64::from(w.done) / f64::from(w.total) } else { 0.0 };
            json!({
                "id": format!("w{}", w.op), "act": null, "by": By::Window, "what": What::Other, "title": w.title, "state": w.state,
                "part": (part.clamp(0.0, 1.0) * 1000.0).round() / 1000.0, "bytes": w.bytes.0, "of_bytes": w.bytes.1, "left_ms": null,
                "count": w.total, "now": null, "to": null, "made": [], "stayed": [], "brings": 0, "asks": null, "undo": false,
                "error": w.error, "code": w.error.as_ref().map(|_| Code::Denied), "started": null, "ended": inner.window_ended.get(&w.op),
            })
        }));
        json!({"token": token, "jobs": list, "undo": top})
    }

    /// The Status Center's list changed.
    pub fn window_jobs(&self, list: Vec<WindowJob>) {
        let mut inner = self.lock();
        if inner.window == list {
            return;
        }
        let states_moved = list.len() != inner.window.len() || list.iter().zip(&inner.window).any(|(a, b)| a.op != b.op || a.state != b.state);
        for w in &list {
            if w.state.ended() && !inner.window_ended.contains_key(&w.op) {
                inner.window_ended.insert(w.op, now_ms());
            }
        }
        let ops: Vec<u64> = list.iter().map(|w| w.op).collect();
        inner.window_ended.retain(|op, _| ops.contains(op));
        inner.window = list;
        if states_moved || inner.bumped.is_none_or(|at| at.elapsed() >= PROGRESS_EVERY) {
            self.bump(&mut inner);
        }
    }

    pub fn window_job(&self, op: u64) -> Option<WindowJob> {
        self.lock().window.iter().find(|w| w.op == op).cloned()
    }

    /// Copies and moves an earlier run left unfinished.
    pub fn cut(&self, list: Vec<Interrupted>) {
        let mut inner = self.lock();
        for cut in list {
            inner.next += 1;
            let id = format!("c{}", inner.next);
            let what = if cut.kind == rf_win::fileops::Transfer::Move { What::Move } else { What::Copy };
            let title = format!("{} things to {}, cut in the middle", cut.sources.len(), cut.dest.display());
            let mut job = Job::new(id, None, By::Window, what, title, Some(cut.dest.clone()), cut.sources.len());
            job.state = State::Cut;
            job.items = (cut.done as u32, cut.files as u32);
            job.started = 0;
            job.cut = Some(cut);
            inner.jobs.push(job);
        }
        self.bump(&mut inner);
    }

    /// Takes a job off the list.
    pub fn forget(&self, id: &str) {
        let mut inner = self.lock();
        inner.jobs.retain(|j| j.id != id);
        self.bump(&mut inner);
    }

    /// Stops a job, also one whose worker has not begun yet.
    pub fn stop(&self, id: &str) -> bool {
        let mut inner = self.lock();
        let Some(job) = inner.job(id) else { return false };
        job.stop_early = true;
        if let Some(ctl) = &job.ctl {
            ctl.cancel.store(true, Ordering::Relaxed);
        }
        self.bump(&mut inner);
        true
    }

    pub fn pause(&self, id: &str, paused: bool) {
        let mut inner = self.lock();
        if let Some(ctl) = inner.job(id).and_then(|j| j.ctl.clone()) {
            ctl.paused.store(paused, Ordering::Relaxed);
        }
        self.bump(&mut inner);
    }
}

/// One of `each` in an answer about names.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Each {
    pub n: usize,
    pub choice: String,
    pub name: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_never_loses_a_file_the_question_did_not_name() {
        let table = Table::default();
        let Ok(Begun::New(id)) = table.begin(None, By::Hand, What::Copy, String::new(), None, 3, 0) else { panic!() };
        let dsts: Vec<PathBuf> = ["kept", "named", "not named"].map(PathBuf::from).to_vec();
        let ask = |table: &Table| table.with(&id, |j| {
            let rule = Rule::Exists { dsts: dsts.clone(), kept: vec![true, false, false], shown: vec![true, true, false], fixed: vec![false; 3], replace: true };
            j.asking = Some(Asking { id: 1, kind: "exists", body: json!({}), rule, answer: None, window: None, let_go: None });
        });
        ask(&table);
        table.answer(&id, "1", "replace", &[], None, By::Hand).unwrap();
        let Some(Some(Choice::Resolve(all, lost))) = table.with(&id, |j| j.asking.take().unwrap().answer) else { panic!() };
        assert_eq!((all, lost), (vec![Resolve::Replace; 3], vec![dsts[1].clone()]), "the third is left to the engine, which keeps it or leaves it");
        ask(&table);
        assert_eq!(table.answer(&id, "1", "replace", &[], None, By::Max).unwrap_err().code, Code::Denied);
    }

    #[test]
    fn an_act_keeps_its_name_while_its_job_is_in_the_list() {
        let table = Table::default();
        let Ok(Begun::New(id)) = table.begin(Some("long"), By::Hand, What::Copy, String::new(), None, 1, 0) else { panic!() };
        let Some(long_ago) = Instant::now().checked_sub(ACT_FOR * 2) else { return };
        table.lock().acts.get_mut("long").unwrap().1 = long_ago;
        assert_eq!(table.same_act("long"), Some(id.clone()), "it still runs");
        table.forget(&id);
        assert_eq!(table.same_act("long"), None);
    }
}
