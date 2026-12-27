//! nx: `run`, `menu` and `clip` (LIVE.md 1.2, 1.4, 1.5). An address or a command is read again by `go`'s own reader, and only what that
//! answers is started. What opens a window goes through [`Hands::outside`], so that no test opens one.

use std::sync::mpsc::sync_channel;

use rf_win::ctxmenu::ShellTarget;
use rf_win::runcmd::{self, Found, Started};
use rf_win::shell;

use super::*;
use crate::go::{self, How, Read, Reader, SoFar};
use crate::kind::Kind;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum What {
    Open,
    With,
    Properties,
    Terminal,
    Show,
    Address,
    Command,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Clipboard {
    Copy,
    Cut,
    Look,
    Paste,
}

/// Something that opens a window, the Explorer's or another program's.
#[derive(Clone, Debug)]
pub enum Outside {
    Open(PathBuf),
    With(PathBuf),
    Properties(PathBuf),
    Terminal(PathBuf),
    /// In the Explorer's own window: a folder, or a file marked in its folder.
    Show { path: PathBuf, dir: bool },
    Address(String),
    /// A program, and the folder it starts in.
    Command(Found, PathBuf),
    Menu(ShellTarget, (i32, i32)),
}

/// How long an answer waits for Windows; a program that is still starting by then was taken.
const TAKEN: Duration = Duration::from_secs(2);

/// Runs `f` on a thread of its own. `None`: it goes on, and nobody waits for it any more.
fn in_time<R: Send + 'static>(limit: Duration, f: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    let (tx, rx) = sync_channel(1);
    std::thread::Builder::new().name("nx-door-run".into()).spawn(move || drop(tx.send(f()))).ok()?;
    rx.recv_timeout(limit).ok()
}

/// Opens it, as Windows does. `show` puts a folder, or a file in its folder, in the Explorer's own window.
pub fn reach(what: Outside, show: impl Fn(PathBuf, bool) + Send + 'static) -> Result<(), String> {
    let told = |r: Option<anyhow::Result<()>>| r.unwrap_or(Ok(())).map_err(|e| format!("Windows could not do it: {e:#}"));
    match what {
        Outside::Open(path) => told(in_time(TAKEN, move || shell::open(&path))),
        // (these two are windows of the shell's: on its thread, as the Explorer's own menu opens them)
        Outside::With(path) => told(rf_win::sta::call(TAKEN, move || shell::open_with(&path))),
        Outside::Properties(path) => told(rf_win::sta::call(TAKEN, move || shell::properties(&path))),
        Outside::Terminal(dir) => told(in_time(TAKEN, move || shell::open_terminal(&dir))),
        Outside::Show { path, dir } => {
            show(path, dir);
            Ok(())
        }
        Outside::Address(address) if address.starts_with("::{") || address.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("shell:")) => {
            told(rf_win::sta::call(TAKEN, move || rf_win::shellfolder::open(&address)))
        }
        Outside::Address(address) => told(in_time(TAKEN, move || shell::open(Path::new(&address)))),
        Outside::Command(found, dir) => match in_time(TAKEN, move || runcmd::start(&found, &dir)) {
            Some(Started::Failed(why)) => Err(format!("Windows could not start it: {why}")),
            _ => Ok(()),
        },
        Outside::Menu(target, at) => {
            let open = rf_win::nx_flow::menu(target, at, move |path| {
                let dir = path.is_dir();
                show(path, dir);
            });
            if open { Ok(()) } else { Err("Windows' last menu is still busy".into()) }
        }
    }
}

fn reached(hands: &Arc<dyn Hands>, what: Outside) -> Answer {
    hands.outside(what).map(|()| json!({})).map_err(|why| fail(Code::Denied, why))
}

/// What `go` says of the text now.
fn read_again(door: &Arc<Door>, text: &str, inside: Option<PathBuf>) -> Result<Read, Fail> {
    let (door, text) = (door.clone(), text.to_owned());
    in_time(TAKEN, move || {
        item::see_placeholders();
        Reader { sources: &*door.sources, inside, count: 0, until: Instant::now() + TAKEN, so_far: SoFar::default() }.read(&text)
    }).ok_or_else(|| fail(Code::Slow, "The disk did not answer in time"))
}

/// What Max may open by itself: pictures, films, sound and plain documents. Anything else may be a program, start one, or carry one in it.
fn only_shows(path: &Path) -> bool {
    const PAPERS: [&str; 12] = ["pdf", "txt", "md", "csv", "rtf", "epub", "docx", "xlsx", "pptx", "odt", "ods", "odp"];
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    // (a drawing of the web may carry a script)
    PAPERS.contains(&ext.as_str()) || (ext != "svg" && matches!(Kind::of(false, &ext), Kind::Image | Kind::Video | Kind::Audio))
}

pub(super) fn run(
    door: &Arc<Door>, hands: &Arc<dyn Hands>, what: What, path: Option<&str>, address: Option<&str>, inside: Option<&str>, by: By,
) -> Answer {
    person(by)?;
    let max = by == By::Max;
    if matches!(what, What::Address | What::Command) {
        let text = address.filter(|_| path.is_none()).ok_or_else(|| fail(Code::BadRequest, "An address or a command goes in address"))?;
        if max {
            return Err(fail(Code::Denied, "Starting a program or an address is a person's act"));
        }
        let inside = go::inside(inside)?;
        let read = read_again(door, text, inside.clone())?;
        return match (what, read) {
            (What::Address, Read { how: How::Address, address: Some(address), .. }) => reached(hands, Outside::Address(address)),
            (What::Command, Read { how: How::Command, found: Some(found), .. }) => reached(hands, Outside::Command(found, go::work_dir(inside.as_deref()))),
            _ => Err(fail(Code::BadRequest, "go does not read that text so")),
        };
    }
    let path = path.filter(|_| address.is_none() && inside.is_none()).ok_or_else(|| fail(Code::BadRequest, "This goes with a path and nothing else"))?;
    let path = item::resolve(path)?;
    let (row, volume) = item::one(&path)?;
    let now = Item::new(&path, &row, volume);
    let folder = if now.dir { path.clone() } else { path.parent().unwrap_or(&path).to_owned() };
    reached(hands, match what {
        What::Open if now.dir => Outside::Show { path, dir: true },
        // (by its own name and by its target's: a link may be called anything)
        What::Open if max && !(only_shows(Path::new(&now.name)) && only_shows(&real(&path))) => {
            return Err(fail(Code::Denied, "Max opens pictures, films, sound and documents; the rest is a person's act"));
        }
        What::Open => Outside::Open(path),
        What::With if now.dir => return Err(fail(Code::BadRequest, "A folder is not opened with a program")),
        What::With => Outside::With(path),
        What::Properties => Outside::Properties(path),
        What::Terminal => Outside::Terminal(folder),
        _ => Outside::Show { path, dir: now.dir },
    })
}

pub(super) fn menu(hands: &Arc<dyn Hands>, paths: &[String], dir: Option<&str>, at: (i32, i32)) -> Answer {
    if paths.is_empty() {
        let dir = dir.ok_or_else(|| fail(Code::BadRequest, "The menu needs paths, or a folder"))?;
        return reached(hands, Outside::Menu(ShellTarget::Background(folder(dir)?), at));
    }
    let mut items = there_now(paths)?;
    let target = if items.len() == 1 { ShellTarget::One(items.remove(0)) } else { ShellTarget::Items(items) };
    reached(hands, Outside::Menu(target, at))
}

/// The paths of a request, all of them there.
fn there_now(paths: &[String]) -> Result<Vec<PathBuf>, Fail> {
    if paths.is_empty() || paths.len() > THINGS {
        return Err(fail(Code::BadRequest, format!("paths must have 1 to {THINGS} things")));
    }
    paths.iter().map(|p| {
        let path = item::resolve(p)?;
        item::one(&path)?;
        Ok(path)
    }).collect()
}

pub(super) fn spent(hands: &Arc<dyn Hands>, seq: u32) {
    if let Err(e) = hands.clip_spent(seq) {
        log::warn!("a cut stays on the clipboard after its paste: {e:#}");
    }
}

pub(super) fn clip(
    door: &Arc<Door>, hands: &Arc<dyn Hands>, what: Clipboard, paths: &[String], to: Option<&str>, act: Option<&str>, by: By,
) -> Answer {
    person(by)?;
    let held = |e: anyhow::Error| fail(Code::Busy, format!("The clipboard could not be used: {e:#}"));
    match what {
        Clipboard::Copy | Clipboard::Cut => {
            let cut = what == Clipboard::Cut;
            let paths = there_now(paths)?;
            let mut places = cut.then(Places::new);
            if let Some(p) = paths.iter().find(|p| places.as_mut().is_some_and(|places| places.has(p, None))) {
                return Err(fail(Code::Denied, format!("{} is one of his places, or holds one: it is never moved", p.display())));
            }
            hands.clip_put(paths, cut).map_err(held)?;
            Ok(json!({}))
        }
        Clipboard::Look => {
            let clip = hands.clip_look().map_err(held)?;
            let (paths, cut) = clip.map_or((Vec::new(), false), |c| (c.paths, c.cut));
            let first: Vec<_> = paths.iter().take(3).map(|p| p.file_name().unwrap_or(p.as_os_str()).to_string_lossy()).collect();
            Ok(json!({"count": paths.len(), "cut": cut, "names": first}))
        }
        Clipboard::Paste => {
            let (Some(to), Some(act)) = (to, act) else { return Err(fail(Code::BadRequest, "A paste needs to and act")) };
            named(act, by)?;
            // (asked again after its cut was spent, it is still the same paste)
            if let Some(id) = door.jobs.same_act(act) {
                return job_of(id);
            }
            let clip = hands.clip_look().map_err(held)?.filter(|c| !c.paths.is_empty()).ok_or_else(|| fail(Code::Gone, "There are no files on the clipboard"))?;
            let things = clip.paths.iter().map(|p| {
                let path = item::resolve(&p.to_string_lossy())?;
                let now = match item::one(&path) {
                    Ok((row, volume)) => Some(Item::new(&path, &row, volume)),
                    Err(f) if f.code == Code::Gone => None,
                    Err(f) => return Err(f),
                };
                let (id, size, modified) = now.map_or((None, None, None), |i| (i.id, i.size, i.modified));
                Ok(Thing { path: path.to_string_lossy().into_owned(), id, size, modified })
            }).collect::<Result<Vec<_>, Fail>>()?;
            let kind = if clip.cut { Transfer::Move } else { Transfer::Copy };
            let answer = transfer(door, hands, kind, things, to, Clash::Ask, act, by)?;
            // (a cut is spent when something arrived, never by a paste that was stopped or failed; a small one may have ended already)
            let id = door.jobs.same_act(act).filter(|_| clip.cut);
            let over = id.and_then(|id| door.jobs.with(&id, |j| {
                if j.state.ended() { !j.made.is_empty() } else { j.clip = Some(clip.seq); false }
            }));
            if over == Some(true) {
                spent(hands, clip.seq);
            }
            Ok(answer)
        }
    }
}
