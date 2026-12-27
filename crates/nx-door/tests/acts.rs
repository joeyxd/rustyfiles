//! The door's acts (DOOR.md 4) on folders of the tests' own, with bytes compared: through the real pipe on a name of the test's own,
//! and straight to the door. The Status Center here is a thread per job (`Shell`), and the undo list a list.
#![cfg(windows)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use nx_door::{Back, Clip, Do, Door, Hands, LetGo, Outside, Record, Said, Sources, Start, WindowAsk};
use rf_win::fileops::Tracker;
use rf_win::{Drive, KnownFolder};
use serde_json::{Value, json};

#[path = "acts/live.rs"]
mod live;

struct Explorer;

impl Sources for Explorer {
    fn known_title(&self, folder: KnownFolder) -> String {
        format!("{folder:?}")
    }
    fn drive_title(&self, drive: &Drive) -> String {
        drive.display_name()
    }
    fn pinned(&self) -> Vec<(String, PathBuf)> {
        Vec::new()
    }
    fn last_folders(&self, _: usize) -> Vec<PathBuf> {
        Vec::new()
    }
    fn index_on(&self) -> bool {
        false
    }
    fn scorer(&self, _: &str) -> Box<dyn Fn(&str) -> Option<i32> + Sync> {
        Box::new(|_| None)
    }
}

#[derive(Default)]
struct Shell {
    undo: Mutex<Vec<Record>>,
    asked: Mutex<Vec<&'static str>>,
    backs: Mutex<Vec<Back>>,
    let_go: Arc<AtomicUsize>,
    /// Bytes a second for the copies to come (0: as fast as the disk).
    limit: AtomicU64,
    /// Starts nothing: the jobs stay `going`.
    hold: AtomicBool,
    held: Mutex<Vec<Start>>,
    next: AtomicU64,
    /// What would have opened a window.
    outside: Mutex<Vec<Outside>>,
    /// The test's own clipboard: his is never touched.
    clip: Mutex<Option<Clip>>,
}

impl Hands for Shell {
    fn start(&self, s: Start) -> bool {
        if self.hold.load(Relaxed) {
            self.held.lock().unwrap().push(s);
            return true;
        }
        let op = self.next.fetch_add(1, Relaxed) + 1;
        let limit = self.limit.load(Relaxed);
        std::thread::spawn(move || {
            rf_win::shell::ensure_com();
            let mut t = Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false)));
            t.limit.store(limit, Relaxed);
            (s.fit)(op, &mut t);
            let _ = (s.work)(Arc::new(t));
        });
        true
    }
    fn card(&self, _: u64, _: Do) {}
    fn record(&self, record: Record) {
        self.undo.lock().unwrap().push(record);
    }
    fn records(&self, records: &[&Record]) -> (Vec<bool>, Option<usize>) {
        let list = self.undo.lock().unwrap();
        (records.iter().map(|r| list.contains(r)).collect(), list.last().and_then(|top| records.iter().position(|r| *r == top)))
    }
    fn take_record(&self, record: &Record) -> bool {
        let mut list = self.undo.lock().unwrap();
        list.iter().rposition(|r| r == record).map(|i| list.remove(i)).is_some()
    }
    fn window_ask(&self, _: u64, ask: WindowAsk, back: Back) -> LetGo {
        self.asked.lock().unwrap().push(match ask {
            WindowAsk::Exists(_) => "exists",
            WindowAsk::InUse(..) => "in_use",
            WindowAsk::NoRoom(..) => "no_room",
            WindowAsk::ForGood(_) => "for_good",
            WindowAsk::Password(..) => "password",
        });
        self.backs.lock().unwrap().push(back);
        let let_go = self.let_go.clone();
        Box::new(move || {
            let_go.fetch_add(1, Relaxed);
        })
    }
    fn outside(&self, what: Outside) -> Result<(), String> {
        self.outside.lock().unwrap().push(what);
        Ok(())
    }
    fn clip_put(&self, paths: Vec<PathBuf>, cut: bool) -> anyhow::Result<()> {
        let mut clip = self.clip.lock().unwrap();
        let seq = clip.as_ref().map_or(1, |c| c.seq + 1);
        *clip = Some(Clip { paths, cut, seq });
        Ok(())
    }
    fn clip_look(&self) -> anyhow::Result<Option<Clip>> {
        Ok(self.clip.lock().unwrap().clone())
    }
    fn clip_spent(&self, seq: u32) -> anyhow::Result<()> {
        self.clip.lock().unwrap().take_if(|c| c.seq == seq);
        Ok(())
    }
}

fn door_with(hold: bool) -> (Arc<Door>, Arc<Shell>) {
    let door = Door::new(Explorer);
    let shell = Arc::new(Shell::default());
    shell.hold.store(hold, Relaxed);
    door.attach(shell.clone());
    (door, shell)
}

/// One request and its answer, straight to the door or through the pipe.
type Ask<'a> = &'a dyn Fn(Value) -> Value;

fn direct(door: &Arc<Door>) -> impl Fn(Value) -> Value + '_ {
    move |request: Value| {
        let reply = door.answer(&request.to_string(), Instant::now() + Duration::from_secs(60), &|| false).expect("a verb of the door");
        serde_json::from_str(&reply).unwrap()
    }
}

fn pipe_name() -> String {
    format!(r"\\.\pipe\nx-door-acts-test-{}", std::process::id())
}

/// The pipe's tests one at a time (one of them slows the copies down).
fn piped() -> (MutexGuard<'static, ()>, &'static Arc<Shell>) {
    static ONE: Mutex<()> = Mutex::new(());
    static SERVED: OnceLock<Arc<Shell>> = OnceLock::new();
    let guard = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let shell = SERVED.get_or_init(|| {
        // SAFETY: set once, under the lock, before this binary's first client
        unsafe { std::env::set_var("NITRO_EXPLORER_CONTROL_PIPE", pipe_name()) };
        let (door, shell) = door_with(false);
        assert!(rf_win::nx_pipe::serve_clients(move |line, client| door.answer(&line, client.deadline, &|| client.gone()).unwrap_or_else(|| "other".into())));
        shell
    });
    (guard, shell)
}

fn through_pipe(request: Value) -> Value {
    let reply = rf_win::nx_pipe::ask(&request.to_string(), Duration::from_secs(9)).unwrap_or_else(|| panic!("no reply to {request}"));
    serde_json::from_str(&reply).unwrap()
}

fn act() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("act-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed))
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!("nx-door-acts-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed)));
        std::fs::create_dir_all(&path).unwrap();
        Self(PathBuf::from(path.canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\")))
    }

    fn file(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn dir(&self, rel: &str) -> PathBuf {
        let path = self.0.join(rel);
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every name under `dir` with its bytes (None: a folder).
fn tree(dir: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let rel = e.path().strip_prefix(dir).unwrap().to_string_lossy().into_owned();
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
                out.insert(rel, None);
            } else {
                out.insert(rel, Some(std::fs::read(e.path()).unwrap()));
            }
        }
    }
    out
}

/// Whether this PC has a real Recycle Bin for the test's folders.
fn bin_here(folder: &Folder) -> bool {
    let probe = folder.file("probe.bin", b"probe");
    let yes = rf_win::nx_engine::can_keep(&probe);
    std::fs::remove_file(probe).unwrap();
    if !yes {
        println!("needs a real bin");
    }
    yes
}

/// Takes the test's own things out of the bin, and only those: the paths a job gave.
fn out_of_bin(made: &Value) {
    for p in made.as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from) {
        let Some(name) = p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix("$R")) else { continue };
        if !p.to_string_lossy().contains("$Recycle.Bin") {
            continue;
        }
        let _ = std::fs::remove_dir_all(&p).or_else(|_| std::fs::remove_file(&p));
        let _ = std::fs::remove_file(p.with_file_name(format!("$I{name}")));
    }
}

/// A thing as the door's look gives it.
fn thing(ask: Ask, path: &Path) -> Value {
    let d = ask(json!({"cmd": "details", "path": path}));
    assert_eq!(d["ok"], true, "{d}");
    json!({"path": d["path"], "id": d["id"], "size": d["size"], "modified": d["modified"]})
}

fn ended(job: &Value) -> bool {
    ["done", "partly", "stopped", "failed"].contains(&job["state"].as_str().unwrap())
}

/// Waits through `jobs` until the job is as `until` wants it.
fn wait(ask: Ask, id: &Value, until: impl Fn(&Value) -> bool) -> Value {
    let started = Instant::now();
    let mut since = Value::Null;
    loop {
        let reply = ask(json!({"cmd": "jobs", "since": since, "wait_ms": 2000}));
        assert_eq!(reply["ok"], true, "{reply}");
        if let Some(job) = reply["jobs"].as_array().unwrap().iter().find(|j| j["id"] == *id)
            && until(job)
        {
            return job.clone();
        }
        assert!(started.elapsed() < Duration::from_secs(120), "{reply}");
        since = reply["token"].clone();
    }
}

fn done(ask: Ask, request: Value) -> Value {
    let reply = ask(request.clone());
    assert_eq!(reply["ok"], true, "{request} -> {reply}");
    wait(ask, &reply["job"], ended)
}

fn undo(ask: Ask, job: &Value) -> Value {
    let taken = done(ask, json!({"cmd": "undo", "job": job["id"], "act": act()}));
    out_of_bin(&taken["made"]);
    taken
}

#[test]
fn every_act_through_the_pipe_and_each_taken_back() {
    let (_alone, _) = piped();
    let ask: Ask = &through_pipe;
    let (root, there) = (Folder::new(), Folder::new());
    let a = root.file("a.txt", b"the first file");
    root.file("sub/b.txt", b"inside a folder");
    let start = (tree(&root.0), tree(&there.0));
    let as_at_start = || assert_eq!((tree(&root.0), tree(&there.0)), start);
    let bin = bin_here(&root);

    let copy = done(ask, json!({"cmd": "copy", "things": [thing(ask, &a), thing(ask, &root.0.join("sub"))], "to": there.0, "act": act(), "by": "max"}));
    assert_eq!((copy["state"].as_str(), copy["by"].as_str(), copy["undo"].as_bool()), (Some("done"), Some("max"), Some(true)), "{copy}");
    assert_eq!(tree(&there.0), start.0);
    if bin {
        assert_eq!(undo(ask, &copy)["state"], "done");
        as_at_start();
    }

    let moved = done(ask, json!({"cmd": "move", "things": [thing(ask, &a)], "to": there.0, "act": act()}));
    assert_eq!(moved["state"], "done", "{moved}");
    assert!(!a.exists() && there.0.join("a.txt").exists());
    assert_eq!(undo(ask, &moved)["state"], "done");
    as_at_start();

    if bin {
        let binned = done(ask, json!({"cmd": "bin", "things": [thing(ask, &a)], "act": act()}));
        assert_eq!(binned["state"], "done", "{binned}");
        assert!(!a.exists());
        let back = undo(ask, &binned);
        assert_eq!(back["state"], "done", "{back}");
        as_at_start();
    }

    let rename = ask(json!({"cmd": "rename", "thing": thing(ask, &a), "name": "c.txt", "act": act()}));
    assert_eq!(rename["made"].as_str(), Some(root.0.join("c.txt").to_str().unwrap()), "{rename}");
    let renamed = wait(ask, &rename["job"], ended);
    assert_eq!(undo(ask, &renamed)["state"], "done");
    as_at_start();

    let new = ask(json!({"cmd": "new_folder", "in": root.0, "name": "Nueva carpeta", "act": act()}));
    assert_eq!(new["made"].as_str(), Some(root.0.join("Nueva carpeta").to_str().unwrap()), "{new}");
    let again = ask(json!({"cmd": "new_folder", "in": root.0, "name": "Nueva carpeta", "act": act()}));
    assert_eq!(again["made"].as_str(), Some(root.0.join("Nueva carpeta (2)").to_str().unwrap()), "a taken name gets a number");
    if bin {
        for job in [&new, &again] {
            assert_eq!(undo(ask, &wait(ask, &job["job"], ended))["state"], "done");
        }
        as_at_start();
    }
}

/// A clash between `src` and a file in `there` of the same name, answered `answer` (with `each`).
fn clash(ask: Ask, things: Vec<Value>, to: &Path, answer: &str, each: Value) -> Value {
    let reply = ask(json!({"cmd": "copy", "things": things, "to": to, "act": act()}));
    let asks = wait(ask, &reply["job"], |j| j["state"] == "asks");
    let question = &asks["asks"];
    assert_eq!(question["kind"], "exists", "{asks}");
    let answered = ask(json!({"cmd": "answer", "job": reply["job"], "question": question["question"], "choice": answer, "each": each}));
    assert_eq!(answered["ok"], true, "{answered}");
    wait(ask, &reply["job"], ended)
}

#[test]
fn a_clash_answered_each_way() {
    let (_alone, _) = piped();
    let ask: Ask = &through_pipe;
    let (root, there) = (Folder::new(), Folder::new());
    let x = root.file("x.txt", b"the new one");
    let y = root.file("y.txt", b"the new y");
    there.file("x.txt", b"the old one");
    there.file("y.txt", b"the old y");

    let skipped = clash(ask, vec![thing(ask, &x)], &there.0, "skip", json!([]));
    assert_eq!(std::fs::read(there.0.join("x.txt")).unwrap(), b"the old one", "{skipped}");

    let both = clash(ask, vec![thing(ask, &x)], &there.0, "keep_both", json!([]));
    assert_eq!(both["state"], "done", "{both}");
    assert_eq!(std::fs::read(there.0.join("x.txt")).unwrap(), b"the old one");
    assert_eq!(tree(&there.0).values().filter(|v| v.as_deref() == Some(b"the new one".as_slice())).count(), 1, "kept beside it");

    let reply = ask(json!({"cmd": "copy", "things": [thing(ask, &x), thing(ask, &y)], "to": there.0, "act": act()}));
    let asks = wait(ask, &reply["job"], |j| j["state"] == "asks");
    let n = asks["asks"]["list"].as_array().unwrap().iter().find(|c| c["name"] == "y.txt").unwrap()["n"].clone();
    assert_eq!(asks["asks"]["count"], 2, "{asks}");
    let each = json!([{"n": n, "choice": "keep_both", "name": "y kept.txt"}]);
    let answered = ask(json!({"cmd": "answer", "job": reply["job"], "question": asks["asks"]["question"], "choice": "skip", "each": each}));
    assert_eq!(answered["ok"], true, "{answered}");
    let each = wait(ask, &reply["job"], ended);
    assert_eq!(each["state"], "done", "{each}");
    assert_eq!(std::fs::read(there.0.join("y kept.txt")).unwrap(), b"the new y");
    assert_eq!(std::fs::read(there.0.join("y.txt")).unwrap(), b"the old y");

    // no question at all when the act says so
    let quiet = done(ask, json!({"cmd": "copy", "things": [thing(ask, &y)], "to": there.0, "clash": "skip", "act": act()}));
    assert_eq!((quiet["state"].as_str(), std::fs::read(there.0.join("y.txt")).unwrap()), (Some("done"), b"the old y".to_vec()));

    if !bin_here(&root) {
        return assert_eq!(std::fs::read(there.0.join("x.txt")).unwrap(), b"the old one");
    }
    let replaced = clash(ask, vec![thing(ask, &x)], &there.0, "replace", json!([]));
    assert_eq!(replaced["state"], "done", "{replaced}");
    assert_eq!(std::fs::read(there.0.join("x.txt")).unwrap(), b"the new one");
    let back = undo(ask, &replaced);
    assert_eq!(back["state"], "done", "{back}");
    assert_eq!(std::fs::read(there.0.join("x.txt")).unwrap(), b"the old one", "what was replaced comes back");
    assert_eq!(std::fs::read(&x).unwrap(), b"the new one");
}

#[test]
fn pause_resume_and_stop_halfway_and_a_client_that_leaves() {
    let (_alone, shell) = piped();
    let ask: Ask = &through_pipe;
    let (root, there) = (Folder::new(), Folder::new());
    let big = root.file("big.bin", &vec![7u8; 24 << 20]);
    shell.limit.store(4 << 20, Relaxed);
    let reply = ask(json!({"cmd": "copy", "things": [thing(ask, &big)], "to": there.0, "act": act()}));
    shell.limit.store(0, Relaxed);
    let id = &reply["job"];
    wait(ask, id, |j| j["bytes"].as_u64() > Some(0));
    assert_eq!(ask(json!({"cmd": "job", "job": id, "do": "pause"}))["ok"], true);
    let paused = wait(ask, id, |j| j["state"] == "paused");
    std::thread::sleep(Duration::from_millis(1500));
    let still = wait(ask, id, |_| true);
    assert!(still["bytes"].as_u64().unwrap() <= paused["bytes"].as_u64().unwrap() + (8 << 20), "{paused} {still}");
    assert_eq!(ask(json!({"cmd": "job", "job": id, "do": "resume"}))["ok"], true);
    wait(ask, id, |j| j["state"] == "going" && j["bytes"].as_u64() > still["bytes"].as_u64());
    assert_eq!(ask(json!({"cmd": "job", "job": id, "do": "stop"}))["ok"], true);
    let stopped = wait(ask, id, ended);
    assert_eq!(stopped["state"], "stopped", "{stopped}");
    assert_eq!(std::fs::read(&big).unwrap().len(), 24 << 20, "the source is whole");
    assert_eq!(ask(json!({"cmd": "job", "job": id, "do": "forget"}))["ok"], true);

    // a client that leaves stops nothing: the same act asked again is the same job, and it ends
    let small = root.file("small.txt", b"left alone");
    let name = act();
    let line = json!({"cmd": "copy", "things": [thing(ask, &small)], "to": there.0, "act": name}).to_string() + "\n";
    {
        use std::io::Write;
        let mut gone = std::fs::OpenOptions::new().read(true).write(true).open(pipe_name()).unwrap();
        gone.write_all(line.as_bytes()).unwrap();
    }
    let started = Instant::now();
    let left = loop {
        let jobs = ask(json!({"cmd": "jobs"}));
        if let Some(job) = jobs["jobs"].as_array().unwrap().iter().find(|j| j["act"] == name.as_str()) {
            break job["id"].clone();
        }
        assert!(started.elapsed() < Duration::from_secs(10), "the request of the client that left was never heard");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(wait(ask, &left, ended)["state"], "done");
    let again = ask(json!({"cmd": "copy", "things": [thing(ask, &small)], "to": there.0, "act": name}));
    assert_eq!(again["job"], left, "the same act is the same job");
    assert_eq!(std::fs::read(there.0.join("small.txt")).unwrap(), b"left alone");
}

#[test]
fn a_request_may_be_4_mib() {
    let (_alone, _) = piped();
    let three = through_pipe(json!({"cmd": "jobs", "since": "x".repeat(3 << 20), "wait_ms": 0}));
    assert_eq!(three["ok"], true);
    let five = through_pipe(json!({"cmd": "jobs", "since": "x".repeat(5 << 20), "wait_ms": 0}));
    assert_eq!((five["ok"].as_bool(), five["code"].as_str()), (Some(false), Some("bad_request")), "{five}");
}

fn code(reply: &Value) -> &str {
    reply["code"].as_str().unwrap_or_else(|| panic!("no code in {reply}"))
}

#[test]
fn every_refusal_of_the_checks() {
    // (a door whose Status Center starts nothing: whatever a check let through, no file is touched)
    let (door, shell) = door_with(true);
    let ask = direct(&door);
    let ask: Ask = &ask;
    let (root, there) = (Folder::new(), Folder::new());
    let a = root.file("a.txt", b"one");
    let b = root.file("b.txt", b"two");
    let sub = root.dir("sub");
    let copy = |things: Value, to: &Path| ask(json!({"cmd": "copy", "things": things, "to": to, "act": act()}));

    // gone, and another file under the name: with an id and without
    let seen_a = thing(ask, &a);
    let missing = copy(json!([{"path": root.0.join("nothing.txt"), "id": "1-2"}]), &there.0);
    assert_eq!((code(&missing), missing["things"][0]["item"].clone()), ("changed", Value::Null), "{missing}");
    let d = ask(json!({"cmd": "details", "path": a}));
    std::fs::remove_file(&a).unwrap();
    std::fs::write(&a, b"another file").unwrap();
    let by_id = copy(json!([seen_a]), &there.0);
    assert_eq!(code(&by_id), "changed", "{by_id}");
    assert_eq!(by_id["things"][0]["item"]["size"], 12);
    let by_size = copy(json!([{"path": a, "id": null, "size": d["size"], "modified": d["modified"]}]), &there.0);
    assert_eq!(code(&by_size), "changed");
    assert_eq!(code(&copy(json!([thing(ask, &a)]), &root.0.join("gone"))), "gone");

    // his places
    for place in [PathBuf::from(r"C:\"), KnownFolder::Documents.path().unwrap(), KnownFolder::Desktop.path().unwrap(), PathBuf::from(std::env::var("SystemRoot").unwrap())] {
        let reply = ask(json!({"cmd": "bin", "things": [thing(ask, &place)], "act": act()}));
        assert_eq!(code(&reply), "denied", "{place:?}: {reply}");
        let reply = ask(json!({"cmd": "move", "things": [thing(ask, &place)], "to": there.0, "act": act()}));
        assert_eq!(code(&reply), "denied", "{place:?}: {reply}");
    }

    // names one by one, a taken name, a folder into itself
    let long = "n".repeat(256);
    for name in ["", " ", "a<b", "a>b", "a:b", "a\"b", "a/b", "a\\b", "a|b", "a?b", "a*b", "tab\there", "dot.", "space ", "CON", "com1.txt", "Lpt9", long.as_str()] {
        let reply = ask(json!({"cmd": "rename", "thing": thing(ask, &b), "name": name, "act": act()}));
        assert_eq!(code(&reply), "bad_name", "{name:?}: {reply}");
        assert!(reply["error"].as_str().unwrap().len() > 10);
        assert_eq!(code(&ask(json!({"cmd": "new_folder", "in": root.0, "name": name, "act": act()}))), "bad_name", "{name:?}");
    }
    assert_eq!(code(&ask(json!({"cmd": "rename", "thing": thing(ask, &b), "name": "a.txt", "act": act()}))), "exists");
    assert_eq!(code(&copy(json!([thing(ask, &root.0)]), &sub)), "inside_itself");
    assert_eq!(code(&ask(json!({"cmd": "move", "things": [thing(ask, &sub)], "to": sub, "act": act()}))), "inside_itself");

    // requests that are not right
    let bad = [
        json!({"cmd": "copy", "things": [thing(ask, &b)], "to": there.0, "act": act(), "extra": 1}),
        json!({"cmd": "copy", "things": [thing(ask, &b)], "to": there.0, "act": "x".repeat(65)}),
        json!({"cmd": "copy", "things": [thing(ask, &b)], "to": there.0, "act": act(), "by": "window"}),
        json!({"cmd": "copy", "things": [], "to": there.0, "act": act()}),
        json!({"cmd": "copy", "things": [thing(ask, &b)], "to": there.0, "act": act(), "clash": "replace"}),
        json!({"cmd": "job", "job": "j1", "do": "dance"}),
        json!({"cmd": "jobs", "wait_ms": 8001}),
    ];
    for request in bad {
        assert_eq!(code(&ask(request.clone())), "bad_request", "{request}");
    }
    assert_eq!(door.answer(r#"{"cmd":"undo"}"#, Instant::now() + Duration::from_secs(5), &|| false), None, "the old undo is not the door's");

    // 20,001 things, the same act twice, the 17th act
    let many = vec![thing(ask, &b); 20_001];
    assert_eq!(code(&copy(json!(many), &there.0)), "busy");
    let name = act();
    let first = ask(json!({"cmd": "copy", "things": [thing(ask, &b)], "to": there.0, "act": name}));
    let second = ask(json!({"cmd": "copy", "things": [thing(ask, &b)], "to": there.0, "act": name}));
    assert_eq!((first["ok"].clone(), first["job"].clone()), (json!(true), second["job"].clone()), "one job for one act");
    for _ in 1..16 {
        assert_eq!(copy(json!([thing(ask, &b)]), &there.0)["ok"], true);
    }
    assert_eq!(code(&copy(json!([thing(ask, &b)]), &there.0)), "busy");
    assert_eq!(shell.held.lock().unwrap().len(), 16, "only the sixteen started");
    assert!(tree(&there.0).is_empty());
}

#[test]
fn jobs_wakes_at_a_change_and_times_out_clean() {
    let (door, _) = door_with(true);
    let ask = direct(&door);
    let (root, there) = (Folder::new(), Folder::new());
    let b = root.file("b.txt", b"two");
    let token = ask(json!({"cmd": "jobs"}))["token"].clone();
    let quiet = Instant::now();
    let same = ask(json!({"cmd": "jobs", "since": token, "wait_ms": 400}));
    assert_eq!((same["ok"].clone(), same["token"].clone()), (json!(true), token.clone()));
    assert!(quiet.elapsed() >= Duration::from_millis(350) && quiet.elapsed() < Duration::from_secs(2), "{:?}", quiet.elapsed());
    std::thread::scope(|s| {
        let waiting = s.spawn(|| ask(json!({"cmd": "jobs", "since": token, "wait_ms": 8000})));
        std::thread::sleep(Duration::from_millis(300));
        let started = Instant::now();
        let job = ask(json!({"cmd": "copy", "things": [thing(&ask, &b)], "to": there.0, "act": act()}));
        let woke = waiting.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
        assert_ne!(woke["token"], token);
        assert!(woke["jobs"].as_array().unwrap().iter().any(|j| j["id"] == job["job"]), "{woke}");
    });
}

#[test]
fn a_late_answer_is_refused_and_nobody_listening_asks_the_window() {
    let (door, shell) = door_with(false);
    let ask = direct(&door);
    let ask: Ask = &ask;
    let (root, there) = (Folder::new(), Folder::new());
    let x = root.file("x.txt", b"new");
    there.file("x.txt", b"old");

    // the stage answers in time: the window is never asked; a second answer is late
    let reply = ask(json!({"cmd": "copy", "things": [thing(ask, &x)], "to": there.0, "act": act()}));
    let asks = wait(ask, &reply["job"], |j| j["state"] == "asks");
    let answer = json!({"cmd": "answer", "job": reply["job"], "question": asks["asks"]["question"], "choice": "skip", "by": "max"});
    assert_eq!(ask(answer.clone())["ok"], true);
    assert_eq!(code(&ask(answer)), "changed", "the first answer counts");
    assert_eq!(wait(ask, &reply["job"], ended)["state"], "done");

    // nobody asks `jobs` for 20 seconds: the question goes to the window's path, and is let go when the stage answers
    let reply = ask(json!({"cmd": "copy", "things": [thing(ask, &x)], "to": there.0, "act": act()}));
    let asks = wait(ask, &reply["job"], |j| j["state"] == "asks");
    std::thread::sleep(Duration::from_millis(300));
    assert!(shell.asked.lock().unwrap().is_empty());
    door.skip_time(nx_door::NOBODY + Duration::from_secs(1));
    let started = Instant::now();
    while shell.asked.lock().unwrap().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(5), "the window was never asked");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(*shell.asked.lock().unwrap(), ["exists"]);
    assert_eq!(shell.let_go.load(Relaxed), 0);
    let by_max_replace = json!({"cmd": "answer", "job": reply["job"], "question": asks["asks"]["question"], "choice": "keep_both"});
    assert_eq!(ask(by_max_replace)["ok"], true);
    assert_eq!(wait(ask, &reply["job"], ended)["state"], "done");
    let started = Instant::now();
    while shell.let_go.load(Relaxed) == 0 {
        assert!(started.elapsed() < Duration::from_secs(5), "the window kept the question");
        std::thread::sleep(Duration::from_millis(20));
    }
    // the window's answer after that is not heard
    (shell.backs.lock().unwrap().pop().unwrap())(nx_door::Said::Exists(None));
    assert_eq!(std::fs::read(there.0.join("x.txt")).unwrap(), b"old");

    // the window's dialog closed without an answer stops the job: it is not "partly" with nothing named
    let reply = ask(json!({"cmd": "move", "things": [thing(ask, &x)], "to": there.0, "act": act()}));
    wait(ask, &reply["job"], |j| j["state"] == "asks");
    door.skip_time(nx_door::NOBODY + Duration::from_secs(1));
    let started = Instant::now();
    let back = loop {
        if let Some(back) = shell.backs.lock().unwrap().pop() {
            break back;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "the window was never asked");
        std::thread::sleep(Duration::from_millis(20));
    };
    back(nx_door::Said::Exists(None));
    let stopped = wait(ask, &reply["job"], ended);
    assert_eq!((stopped["state"].as_str(), stopped["part"].as_f64()), (Some("stopped"), Some(0.0)), "{stopped}");
    assert_eq!(std::fs::read(&x).unwrap(), b"new");
}

/// Answers each question of a job as `answers` says (kind, choice) until it ends.
fn answered(ask: Ask, id: &Value, answers: &[(&str, &str)]) -> Value {
    loop {
        let job = wait(ask, id, |j| ended(j) || j["state"] == "asks");
        if ended(&job) {
            return job;
        }
        let q = &job["asks"];
        let choice = answers.iter().find(|(kind, _)| q["kind"] == *kind).unwrap_or_else(|| panic!("not expected: {job}")).1;
        ask(json!({"cmd": "answer", "job": id, "question": q["question"], "choice": choice}));
    }
}

#[test]
fn an_undo_goes_on_past_what_would_not() {
    use std::os::windows::fs::OpenOptionsExt;
    let (door, _) = door_with(false);
    let ask = direct(&door);
    let ask: Ask = &ask;
    let (root, there) = (Folder::new(), Folder::new());
    if !bin_here(&root) {
        return;
    }

    // three replaced, one of the new ones is open somewhere: the other two old ones come back all the same
    let names = ["x.txt", "y.txt", "z.txt"];
    let things: Vec<Value> = names.iter().map(|n| { there.file(n, format!("old {n}").as_bytes()); thing(ask, &root.file(n, format!("new {n}").as_bytes())) }).collect();
    let copy = ask(json!({"cmd": "copy", "things": things, "to": there.0, "act": act()}));
    let copied = answered(ask, &copy["job"], &[("exists", "replace")]);
    assert_eq!(copied["state"], "done", "{copied}");
    let open = std::fs::OpenOptions::new().read(true).share_mode(0).open(there.0.join("x.txt")).unwrap();
    let taking = ask(json!({"cmd": "undo", "job": copied["id"], "act": act()}));
    let back = answered(ask, &taking["job"], &[("in_use", "skip"), ("exists", "keep_both")]);
    drop(open);
    out_of_bin(&back["made"]);
    assert_eq!(back["state"], "partly", "{back}");
    assert!(back["stayed"].as_array().unwrap().iter().any(|s| s["path"].as_str() == Some(there.0.join("x.txt").to_str().unwrap())), "{back}");
    let read = |n: &str| String::from_utf8(std::fs::read(there.0.join(n)).unwrap()).unwrap();
    assert_eq!((read("x.txt"), read("y.txt"), read("z.txt")), ("new x.txt".into(), "old y.txt".into(), "old z.txt".into()));
    assert!(tree(&there.0).values().any(|v| v.as_deref() == Some(b"old x.txt".as_slice())), "and the third old one beside it");

    // of two moved, one is gone and another file has its name: that one is his, the other goes back
    let (a, b) = (root.file("a.txt", b"a"), root.file("b.txt", b"b"));
    let moved = done(ask, json!({"cmd": "move", "things": [thing(ask, &a), thing(ask, &b)], "to": there.0, "act": act()}));
    std::fs::remove_file(there.0.join("a.txt")).unwrap();
    std::fs::write(there.0.join("a.txt"), b"another one of his").unwrap();
    let back = undo(ask, &moved);
    assert_eq!((back["state"].as_str(), back["stayed"][0]["path"].as_str()), (Some("partly"), Some(there.0.join("a.txt").to_str().unwrap())), "{back}");
    assert_eq!((std::fs::read(&b).unwrap(), std::fs::read(there.0.join("a.txt")).unwrap()), (b"b".to_vec(), b"another one of his".to_vec()));
    assert!(!a.exists());
}

#[test]
fn a_folder_moved_into_its_namesake_comes_back_out() {
    let (door, _) = door_with(false);
    let ask = direct(&door);
    let ask: Ask = &ask;
    let (root, there) = (Folder::new(), Folder::new());
    root.file("A/one.txt", b"1");
    root.file("A/deep/two.txt", b"2");
    there.file("A/his.txt", b"3");
    let start = (tree(&root.0), tree(&there.0));
    let reply = ask(json!({"cmd": "move", "things": [thing(ask, &root.0.join("A"))], "to": there.0, "act": act()}));
    let moved = answered(ask, &reply["job"], &[("exists", "replace")]);
    assert_eq!(moved["state"], "done", "{moved}");
    assert!(!root.0.join("A").exists() && there.0.join("A").join("deep").join("two.txt").exists());
    let back = undo(ask, &moved);
    assert_eq!(back["state"], "done", "{back}");
    assert_eq!((tree(&root.0), tree(&there.0)), start);
}

#[test]
fn undo_leaves_what_he_changed_and_takes_back_a_job_under_a_newer_one() {
    let (door, _) = door_with(false);
    let ask = direct(&door);
    let ask: Ask = &ask;
    let (root, there) = (Folder::new(), Folder::new());
    let a = root.file("a.txt", b"first");
    let b = root.file("b.txt", b"second");
    if !bin_here(&root) {
        return;
    }

    // a copy he worked on since stays, and is named
    let copied = done(ask, json!({"cmd": "copy", "things": [thing(ask, &a)], "to": there.0, "act": act()}));
    std::fs::write(there.0.join("a.txt"), b"his own words now").unwrap();
    let back = undo(ask, &copied);
    assert_eq!(back["state"], "partly", "{back}");
    assert_eq!(back["stayed"][0]["path"].as_str(), Some(there.0.join("a.txt").to_str().unwrap()));
    assert_eq!(std::fs::read(there.0.join("a.txt")).unwrap(), b"his own words now");
    std::fs::remove_file(there.0.join("a.txt")).unwrap();

    // a new folder with something in it stays
    let made = ask(json!({"cmd": "new_folder", "in": root.0, "name": "kept", "act": act()}));
    let made_job = wait(ask, &made["job"], ended);
    std::fs::write(root.0.join("kept").join("note.txt"), b"mine").unwrap();
    let back = undo(ask, &made_job);
    assert_eq!((back["state"].as_str(), back["stayed"][0]["path"].as_str()), (Some("partly"), made["made"].as_str()), "{back}");
    assert!(root.0.join("kept").join("note.txt").exists());

    // an old place taken again asks, without replace
    let moved = done(ask, json!({"cmd": "move", "things": [thing(ask, &a)], "to": there.0, "act": act()}));
    std::fs::write(&a, b"a new a").unwrap();
    let reply = ask(json!({"cmd": "undo", "job": moved["id"], "act": act()}));
    let asks = wait(ask, &reply["job"], |j| j["state"] == "asks");
    assert_eq!(asks["asks"]["list"][0]["can"], json!(["skip", "keep_both"]), "{asks}");
    let q = asks["asks"]["question"].clone();
    assert_eq!(code(&ask(json!({"cmd": "answer", "job": reply["job"], "question": q, "choice": "replace"}))), "bad_request");
    assert_eq!(ask(json!({"cmd": "answer", "job": reply["job"], "question": q, "choice": "keep_both"}))["ok"], true);
    assert_eq!(wait(ask, &reply["job"], ended)["state"], "done");
    assert_eq!(std::fs::read(&a).unwrap(), b"a new a");
    let kept: Vec<_> = tree(&root.0).into_iter().filter(|(_, bytes)| bytes.as_deref() == Some(b"first".as_slice())).collect();
    assert_eq!(kept.len(), 1, "kept beside it: {kept:?}");

    // the job under a newer one is taken back alone
    let older = done(ask, json!({"cmd": "copy", "things": [thing(ask, &b)], "to": there.0, "act": act()}));
    let newer = done(ask, json!({"cmd": "copy", "things": [thing(ask, &a)], "to": there.0, "act": act()}));
    let jobs = ask(json!({"cmd": "jobs"}));
    assert_eq!(jobs["undo"], newer["id"], "Ctrl+Z would take the newer one");
    assert_eq!(undo(ask, &older)["state"], "done");
    assert!(!there.0.join("b.txt").exists());
    assert_eq!(std::fs::read(there.0.join("a.txt")).unwrap(), b"a new a");
    assert_eq!(undo(ask, &newer)["state"], "done");
    assert!(tree(&there.0).is_empty());
    assert_eq!(code(&ask(json!({"cmd": "undo", "job": older["id"], "act": act()}))), "gone", "once is all");
}

/// One real request and answer per verb and for the questions this PC can raise, for the report (`--nocapture`).
#[test]
fn one_request_and_answer_of_each() {
    use std::os::windows::fs::OpenOptionsExt;
    let (door, _) = door_with(false);
    let plain = direct(&door);
    let ask = |request: Value| {
        let reply = plain(request.clone());
        println!("> {request}\n< {reply}");
        reply
    };
    let ask: Ask = &ask;
    let (root, there) = (Folder::new(), Folder::new());
    let a = root.file("a.txt", b"one");
    there.file("a.txt", b"old");
    let copy = ask(json!({"cmd": "copy", "things": [thing(&plain, &a)], "to": there.0, "act": "report-copy", "by": "max"}));
    let asks = wait(&plain, &copy["job"], |j| j["state"] == "asks");
    println!("< jobs: {asks}");
    ask(json!({"cmd": "answer", "job": copy["job"], "question": asks["asks"]["question"], "choice": "keep_both", "by": "max"}));
    let copied = wait(&plain, &copy["job"], ended);
    let moved = ask(json!({"cmd": "move", "things": [thing(&plain, &a)], "to": there.0, "clash": "keep_both", "act": "report-move"}));
    wait(&plain, &moved["job"], ended);
    let renamed = ask(json!({"cmd": "rename", "thing": thing(&plain, &there.0.join("a.txt")), "name": "b.txt", "act": "report-rename"}));
    let made = ask(json!({"cmd": "new_folder", "in": root.0, "name": "Nueva", "act": "report-new"}));
    wait(&plain, &renamed["job"], ended);
    wait(&plain, &made["job"], ended);
    ask(json!({"cmd": "jobs", "wait_ms": 0}));
    if bin_here(&root) {
        let held = root.file("held.txt", b"held");
        let open = std::fs::OpenOptions::new().read(true).share_mode(0).open(&held).unwrap();
        let binned = ask(json!({"cmd": "bin", "things": [thing(&plain, &held)], "act": "report-bin"}));
        if let Some(q) = Some(wait(&plain, &binned["job"], |j| j["state"] == "asks" || ended(j))).filter(|j| j["state"] == "asks") {
            println!("< jobs: {q}");
            ask(json!({"cmd": "answer", "job": binned["job"], "question": q["asks"]["question"], "choice": "skip"}));
        }
        drop(open);
        println!("< jobs: {}", wait(&plain, &binned["job"], ended));
        let taken = ask(json!({"cmd": "undo", "job": copied["id"], "act": "report-undo"}));
        out_of_bin(&wait(&plain, &taken["job"], ended)["made"]);
    }
    ask(json!({"cmd": "job", "job": copied["id"], "do": "forget"}));
}
