//! nx: What the door's acts (crate nx-door, Nitro's `product/flow/explorer/DOOR.md` section 4) need of the running Explorer: each
//! act is an ordinary operation of the Status Center, owned by no window; its undo goes into the Explorer's one undo list; and with
//! nobody listening, its question opens in the Explorer's own window, as the window's own questions do.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{AnyWindowHandle, App, EntityId, SharedString};
use nx_door::{Back, Do, Door, Fit, Hands, LetGo, Outside, Record, Said, Start, What, WindowAsk};
use rf_win::fileops::{Held, NoRoom, Tracker, Transfer};

use crate::status_center::OpsGlobal;
use crate::t;
use crate::undo::UndoOp;

thread_local! {
    /// The door's questions for the operation the drawing loop is starting now.
    static FIT: RefCell<Option<Fit>> = const { RefCell::new(None) };
}

/// Called by the Status Center right before an operation's worker starts: a job of the door puts its own questions in the tracker.
pub(crate) fn fit(id: u64, tracker: &mut Tracker) {
    if let Some(fit) = FIT.with(|f| f.borrow_mut().take()) {
        fit(id, tracker);
    }
}

enum ToLoop {
    Start(Start),
    Card(u64, Do),
    Ask(u64, WindowAsk, Back),
    /// A question that found no window, a moment later.
    Again(u64, WindowAsk, Back),
    LetGo(u64),
    /// A folder, or a file in its folder (false), in the Explorer's own window.
    Show(PathBuf, bool),
}

struct Explorer {
    tx: UnboundedSender<ToLoop>,
    next: AtomicU64,
}

fn undo_op(record: Record) -> UndoOp {
    match record {
        Record::Copy(pairs) => UndoOp::Transferred { kind: Transfer::Copy, pairs },
        Record::Move(pairs) => UndoOp::Transferred { kind: Transfer::Move, pairs },
        Record::Bin(pairs) => UndoOp::Recycled { pairs },
        Record::Rename(from, to) => UndoOp::Renamed { from, to },
        Record::NewFolder(path) | Record::NewFile(path) => UndoOp::Created { path },
        Record::Made(paths) => UndoOp::CreatedAll { paths },
    }
}

fn same(op: &UndoOp, record: &Record) -> bool {
    match (op, record) {
        (UndoOp::Transferred { kind: Transfer::Copy, pairs }, Record::Copy(p))
        | (UndoOp::Transferred { kind: Transfer::Move, pairs }, Record::Move(p))
        | (UndoOp::Recycled { pairs }, Record::Bin(p)) => pairs == p,
        (UndoOp::Renamed { from, to }, Record::Rename(f, t)) => from == f && to == t,
        (UndoOp::Created { path }, Record::NewFolder(p) | Record::NewFile(p)) => path == p,
        (UndoOp::CreatedAll { paths }, Record::Made(p)) => paths == p,
        _ => false,
    }
}

impl Hands for Explorer {
    fn start(&self, start: Start) -> bool {
        self.tx.unbounded_send(ToLoop::Start(start)).is_ok()
    }

    fn card(&self, op: u64, what: Do) {
        let _ = self.tx.unbounded_send(ToLoop::Card(op, what));
    }

    fn record(&self, record: Record) {
        crate::undo::push(undo_op(record));
    }

    fn records(&self, records: &[&Record]) -> (Vec<bool>, Option<usize>) {
        crate::undo::nx_records(|list| {
            let alive = records.iter().map(|r| list.iter().any(|op| same(op, r))).collect();
            (alive, list.last().and_then(|top| records.iter().position(|r| same(top, r))))
        })
    }

    fn take_record(&self, record: &Record) -> bool {
        crate::undo::nx_take(|op| same(op, record))
    }

    fn window_ask(&self, _op: u64, ask: WindowAsk, back: Back) -> LetGo {
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.unbounded_send(ToLoop::Ask(n, ask, back));
        let tx = self.tx.clone();
        Box::new(move || {
            let _ = tx.unbounded_send(ToLoop::LetGo(n));
        })
    }

    fn outside(&self, what: Outside) -> Result<(), String> {
        // (the terminal he chose may be one of the Explorer's own)
        if let Outside::Terminal(dir) = what {
            if !crate::ctx_menu::can_open_terminal(&dir) {
                return Err("No terminal can start in that folder".into());
            }
            crate::ctx_menu::open_terminal(dir);
            return Ok(());
        }
        let tx = self.tx.clone();
        nx_door::reach(what, move |path, dir| drop(tx.unbounded_send(ToLoop::Show(path, dir))))
    }
}

/// A question of the door open in the window.
enum Shown {
    Dialog(Rc<RefCell<Option<crate::conflict_dialog::Reply>>>),
    Prompt(AnyWindowHandle, EntityId),
}

/// Gives the door its hands, feeds it the Status Center's list, and the copies and moves an earlier run left unfinished.
pub(crate) fn attach(door: &Arc<Door>, cx: &mut App) {
    let (tx, mut rx) = unbounded::<ToLoop>();
    door.attach(Arc::new(Explorer { tx: tx.clone(), next: AtomicU64::new(1) }));
    if let Some(ops) = cx.try_global::<OpsGlobal>().map(|g| g.0.clone()) {
        door.window_jobs(ops.read(cx).nx_jobs());
        let door = door.clone();
        cx.observe(&ops, move |ops, cx| door.window_jobs(ops.read(cx).nx_jobs())).detach();
    }
    let later = door.clone();
    let _ = std::thread::Builder::new().name("nx-door-cut".into()).spawn(move || {
        // (as the window's own offer: after the window settled; a journal still open belongs to a running copy and is not listed)
        std::thread::sleep(std::time::Duration::from_secs(1));
        later.cut(rf_win::fastcopy::interrupted());
    });
    cx.spawn(async move |cx| {
        let mut shown: HashMap<u64, Shown> = HashMap::new();
        // (questions with no window to ask them in: they wait for one)
        let mut waiting: HashSet<u64> = HashSet::new();
        while let Some(m) = rx.next().await {
            cx.update(|cx| match m {
                ToLoop::Start(s) => start(s, cx),
                ToLoop::Card(op, what) => card(op, what, cx),
                ToLoop::Show(path, dir) => {
                    // (the way of a request from another program that is not Win+E: nothing asks Nitro's stage again)
                    let path = path.to_string_lossy();
                    let msg = if dir { path.into_owned() } else { format!("{}{path}", crate::workspace::SELECT_PREFIX) };
                    crate::workspace::route_ipc_shown(msg, cx);
                }
                ToLoop::Again(n, ..) if !waiting.remove(&n) => (),
                ToLoop::Ask(n, ask, back) | ToLoop::Again(n, ask, back) => match window(cx) {
                    Some(w) => {
                        if let Some(s) = ask_window(w, ask, back, cx) {
                            shown.insert(n, s);
                        }
                    }
                    None => {
                        waiting.insert(n);
                        let tx = tx.clone();
                        cx.spawn(async move |cx| {
                            cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                            let _ = tx.unbounded_send(ToLoop::Again(n, ask, back));
                        })
                        .detach();
                    }
                },
                ToLoop::LetGo(n) => {
                    waiting.remove(&n);
                    if let Some(s) = shown.remove(&n) {
                        let_go(s, cx);
                    }
                }
            });
        }
    })
    .detach();
}

fn title(s: &Start) -> String {
    let first = s.things.first().map(|p| rf_core::history::display_name(p)).unwrap_or_default();
    let items = if s.things.len() > 1 { format!("{first} +{}", s.things.len() - 1) } else { first };
    let to = s.to.as_deref().map(rf_core::history::display_name).unwrap_or_default();
    match s.what {
        What::Copy => format!("{}: {items} → {to}", t!("Kopyalanıyor")),
        What::Move => format!("{}: {items} → {to}", t!("Taşınıyor")),
        What::Bin => format!("{} {items}", t!("Geri dönüşüm kutusuna taşınıyor:")),
        What::Rename => format!("{}: {items}", t!("Yeniden adlandırma")),
        What::NewFolder | What::NewFile => format!("{}: {items}", t!("Oluşturma")),
        What::Unpack => format!("{} {items}", t!("Çıkarılıyor:")),
        What::Pack => format!("{} {items}", t!("Sıkıştırılıyor:")),
        What::Undo | What::Other => format!("{}: {items}", t!("Geri al")),
    }
}

/// Starts the act as an operation of the Status Center. Nothing here touches a disk: the work is on the operation's own thread.
fn start(s: Start, cx: &mut App) {
    let title = title(&s);
    let Start { things, fit, work, .. } = s;
    if cx.try_global::<OpsGlobal>().is_none() {
        // (no Status Center: the work still runs, on a thread of its own)
        let _ = std::thread::Builder::new().name("rf-op".into()).spawn(move || {
            rf_win::shell::ensure_com();
            let mut tracker = Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false)));
            fit(0, &mut tracker);
            let _ = work(Arc::new(tracker));
        });
        return;
    }
    FIT.with(|f| *f.borrow_mut() = Some(fit));
    let id = crate::status_center::start_with_id(cx, title, work, None);
    FIT.with(|f| f.borrow_mut().take());
    crate::status_center::set_names(cx, id, &things);
}

fn card(op: u64, what: Do, cx: &mut App) {
    if what == Do::Forget {
        crate::status_center::remove(cx, op);
        return;
    }
    let Some(ops) = cx.try_global::<OpsGlobal>().map(|g| g.0.clone()) else { return };
    ops.update(cx, |ops, cx| match what {
        Do::Stop => ops.cancel_op(op, cx),
        _ => ops.toggle_pause(op, cx),
    });
}

fn names(paths: &[PathBuf]) -> String {
    let mut shown: Vec<String> = paths.iter().take(5).map(|p| rf_core::history::display_name(p)).collect();
    if paths.len() > 5 {
        shown.push(format!("+{}", paths.len() - 5));
    }
    shown.join(", ")
}

/// Where a question can be asked. None: it stays at the door, where the stage finds it, until a window opens.
fn window(cx: &App) -> Option<AnyWindowHandle> {
    crate::workspace::browser_windows(cx).into_iter().next().or_else(|| cx.windows().first().copied())
}

/// "Nobody listening": the question in the Explorer's own window, as its own questions are asked there.
fn ask_window(window: AnyWindowHandle, ask: WindowAsk, back: Back, cx: &mut App) -> Option<Shown> {
    let (title, message, labels) = match &ask {
        WindowAsk::Exists(list) => {
            let (tx, rx) = std::sync::mpsc::channel();
            let reply = Rc::new(RefCell::new(Some(tx)));
            crate::conflict_dialog::show_shared(list.clone(), reply.clone(), Some(window), cx);
            let _ = std::thread::Builder::new().name("nx-door-ask".into()).spawn(move || back(Said::Exists(rx.recv().ok().flatten())));
            return Some(Shown::Dialog(reply));
        }
        WindowAsk::InUse(items, held) => {
            let why = match held {
                Held::Delete => t!("Başka bir programda açık olduğu için silinemiyor."),
                Held::Move => t!("Başka bir programda açık olduğu için taşınamıyor."),
            };
            (t!("Kullanımda"), format!("{why}\n{}", names(items)), vec![t!("Yeniden dene"), t!("İptal")])
        }
        WindowAsk::NoRoom(folder, need, free) => {
            let message = format!("{}: {} / {}", rf_core::history::display_name(folder), rf_core::format::size(*need), rf_core::format::size(*free));
            (t!("Yeterli yer yok"), message, vec![t!("Yeniden dene"), t!("Yine de devam et"), t!("İptal")])
        }
        WindowAsk::ForGood(paths) => {
            (t!("Kalıcı olarak sil"), format!("{} {}", t!("Geri dönüşüm kutusu bunu almıyor:"), names(paths)), vec![t!("Kalıcı olarak sil"), t!("İptal")])
        }
        WindowAsk::Password(archive, wrong) => return ask_password(window, archive, *wrong, back, cx),
    };
    let last = labels.len() - 1;
    let labels: Vec<(SharedString, crate::prompt::Kind)> = labels.into_iter().map(|l| (SharedString::from(l), crate::prompt::Kind::Normal)).collect();
    // (the safe answer is the one Enter presses)
    let rx = window.update(cx, |_, w, cx| crate::prompt::pick_rich_with_default(title, message, None, labels, last, w, cx)).ok()?;
    let shown = crate::prompt::active_id(cx).map(|id| Shown::Prompt(window, id));
    cx.spawn(async move |_| {
        let pick = rx.await.ok();
        back(match ask {
            WindowAsk::NoRoom(..) => Said::Room(match pick {
                Some(0) => NoRoom::Retry,
                Some(1) => NoRoom::Anyway,
                _ => NoRoom::Cancel,
            }),
            _ => Said::Yes(pick == Some(0)),
        });
    })
    .detach();
    shown
}

/// The password of an archive, in the Explorer's own box for one: covered, and kept nowhere. A box that is closed leaves the archive.
fn ask_password(window: AnyWindowHandle, archive: &std::path::Path, wrong: bool, back: Back, cx: &mut App) -> Option<Shown> {
    use crate::prompt::{Button, Kind};
    /// Answers once; the box gone with no answer is a no.
    struct Once(RefCell<Option<Back>>);
    impl Once {
        fn say(&self, text: Option<String>) {
            if let Some(back) = self.0.borrow_mut().take() {
                back(Said::Password(text));
            }
        }
    }
    impl Drop for Once {
        fn drop(&mut self) {
            self.say(None);
        }
    }
    let once = Rc::new(Once(RefCell::new(Some(back))));
    let name = rf_core::history::display_name(archive);
    let title = format!("{} — {name}", t!("Parola"));
    let message = wrong.then(|| t!("Parola yanlış").to_string());
    let ok = Button::new(t!("Tamam"), Kind::Primary, move |text, _, _| {
        let text = text.filter(|t| !t.is_empty()).ok_or_else(|| t!("Parola boş olamaz").to_string())?;
        once.say(Some(text));
        Ok(())
    });
    window.update(cx, |_, w, cx| crate::prompt::show_secret(title, message, t!("Parola").to_string(), vec![ok, Button::cancel()], w, cx)).ok()?;
    crate::prompt::active_id(cx).map(|id| Shown::Prompt(window, id))
}

/// The stage answered first: the window lets go of the question.
fn let_go(shown: Shown, cx: &mut App) {
    match shown {
        Shown::Dialog(reply) => {
            drop(reply.borrow_mut().take());
            crate::conflict_dialog::dismiss_if(&reply, cx);
        }
        Shown::Prompt(window, id) => {
            if crate::prompt::active_id(cx) == Some(id) {
                let _ = window.update(cx, |_, w, cx| crate::prompt::close(w, cx));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    // (not `use super::*`: the toolkit's glob brings an attribute named `test` that shadows the real one)
    use super::{Record, same, undo_op};
    use std::path::PathBuf;

    #[test]
    fn each_record_of_the_door_is_found_in_the_undo_list_as_itself_only() {
        let p = |s: &str| PathBuf::from(s);
        let pair = vec![(p(r"C:\nx-test\a.txt"), p(r"C:\nx-test\b\a.txt"))];
        let records = [
            Record::Copy(pair.clone()),
            Record::Move(pair.clone()),
            Record::Bin(pair.clone()),
            Record::Rename(p(r"C:\nx-test\a.txt"), p(r"C:\nx-test\c.txt")),
            Record::NewFolder(p(r"C:\nx-test\New")),
            Record::NewFile(p(r"C:\nx-test\New.txt")),
            Record::Made(vec![p(r"C:\nx-test\New")]),
        ];
        for (i, record) in records.iter().enumerate() {
            let op = undo_op(record.clone());
            for (j, other) in records.iter().enumerate() {
                assert_eq!(same(&op, other), i == j, "{record:?} against {other:?}");
            }
        }
        assert!(!same(&undo_op(Record::Copy(pair)), &Record::Copy(Vec::new())), "another job's copy");
    }
}
