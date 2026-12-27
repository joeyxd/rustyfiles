//! nx: `unpack` and `pack` (LIVE.md 1.3). An archive is opened into a hidden folder of the door's own, beside where its things go, and
//! from there the Explorer's own move puts them in place. So a taken name asks as a copy's does, a file that is replaced goes to the
//! bin, the job knows exactly what it made, and one that is stopped or fails halfway leaves nothing behind.

use std::sync::atomic::AtomicU32;

use rf_archive::{Cancelled, CompressOptions, Format, Options, PasswordError};

use super::*;

/// The compression the Explorer's own menu uses.
const LEVEL: u32 = 5;

/// A hidden folder of the door's own, gone with it and with whatever is still in it: nothing of his is ever put there.
struct Staging(PathBuf);

fn own_name(dir: &Path, end: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    dir.join(format!(".nx-pack-{}-{}{end}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)))
}

impl Staging {
    fn new(beside: &Path) -> anyhow::Result<Self> {
        let make = |dir: &Path| loop {
            let path = own_name(dir, "");
            match std::fs::create_dir(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                r => return r.map(|()| Staging(path)),
            }
        };
        let staging = match make(beside) {
            // (a folder only administrators write in: opened elsewhere, and the move asks for Windows' yes)
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => make(&std::env::temp_dir()),
            r => r,
        }?;
        use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};
        let name = rf_win::wide::long_path(&staging.0);
        // SAFETY: the name ends in NUL and outlives the call
        let _ = unsafe { SetFileAttributesW(windows::core::PCWSTR(name.as_ptr()), FILE_ATTRIBUTE_HIDDEN) };
        Ok(staging)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The bytes of an archive's work in the job, which waits here while it is paused.
fn progress(t: &Tracker) -> impl FnMut(rf_archive::Progress) + '_ {
    move |p| {
        while t.paused.load(Ordering::Relaxed) && !t.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
        }
        t.bytes.set(p.done_bytes, p.total_bytes);
        (t.on_progress)(1000, (p.done_bytes.min(p.total_bytes) * 1000 / p.total_bytes.max(1)) as u32, Some(p.current));
    }
}

fn stopped(t: &Tracker) -> bool {
    t.cancel.load(Ordering::Relaxed)
}

/// The parts of one split archive count once, as its first part.
fn one_per_set(archives: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut taken = HashSet::new();
    archives.into_iter().filter_map(|a| {
        let set = rf_archive::volume_set(&a);
        let first = if set.len() > 1 { set[0].clone() } else { a.clone() };
        let fresh = !taken.contains(&lower(&a)) && taken.insert(lower(&first));
        taken.extend(set.iter().chain([&a]).map(|p| lower(p)));
        fresh.then_some(first)
    }).collect()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn unpack(door: &Arc<Door>, hands: &Arc<dyn Hands>, things: &[Thing], to: Option<&str>, own: bool, act: &str, by: By) -> Answer {
    named(act, by)?;
    if let Some(id) = door.jobs.same_act(act) {
        return job_of(id);
    }
    let to = to.map(folder).transpose()?;
    let seen = seen(things, false)?;
    if let Some((p, _)) = seen.iter().find(|(p, i)| i.dir || !rf_archive::is_supported(p)) {
        return Err(fail(Code::BadRequest, format!("{} is not an archive the Explorer opens", p.display())));
    }
    let brings = seen.iter().filter(|(_, i)| i.online_only).count();
    let archives = one_per_set(seen.into_iter().map(|(p, _)| p).collect());
    // (where the job goes, when that is one folder)
    let parent = |p: &PathBuf| p.parent().map(Path::to_owned);
    let one = to.clone().or_else(|| archives.first().and_then(parent).filter(|d| archives.iter().all(|a| a.parent() == Some(d))));
    let title = format!("Extracting {}", names(&archives));
    let id = match door.jobs.begin(Some(act), by, What::Unpack, title, one.clone(), archives.len(), brings)? {
        Begun::Same(id) => return job_of(id),
        Begun::New(id) => id,
    };
    let (table, h, job, all) = (door.jobs.clone(), hands.clone(), id.clone(), archives.clone());
    let work = move |t: &Arc<Tracker>| {
        let ask = |archive: &Path, wrong: bool| {
            let body = json!({"count": 1, "things": texts(&[archive.to_owned()]), "wrong": wrong});
            match table.ask(&h, &job, &t.cancel, Asked { kind: "password", body, rule: Rule::Password, window: Some(WindowAsk::Password(archive.to_owned(), wrong)) }) {
                Some(Choice::Password(text)) => Some(text),
                _ => None,
            }
        };
        unpack_all(t, &all, to.as_deref(), own, &ask)
    };
    launch(door, hands, &id, What::Unpack, archives, one, Clash::Ask, false, work)
}

/// The password that opens an archive, asked for until one does. `None`: he left the archive.
type AskPassword<'a> = &'a dyn Fn(&Path, bool) -> Option<String>;

fn unpack_all(t: &Arc<Tracker>, archives: &[PathBuf], to: Option<&Path>, own: bool, ask: AskPassword) -> Done {
    let (mut made, mut stayed, mut result) = (Vec::new(), Vec::new(), Ok(true));
    let mut password = None;
    let mut prints: HashMap<PathBuf, Option<u64>> = HashMap::new();
    for archive in archives {
        let Some(dest) = to.or_else(|| archive.parent()) else { continue };
        if stopped(t) {
            break;
        }
        let before = t.results.lock().unwrap().len();
        let went = unpack_one(t, archive, dest, own, &mut password, ask, &mut stayed);
        let new = t.results.lock().unwrap()[before..].to_vec();
        made.extend(tops(&new, dest));
        // (as each looks now: what he does with it while the next archive waits, for a password say, is his. A folder this job goes on
        // filling is looked at again.)
        let filled: HashSet<&Path> = new.iter().filter_map(|(_, now)| now.parent()).flat_map(Path::ancestors).collect();
        prints.iter_mut().filter(|(p, _)| filled.contains(p.as_path())).for_each(|(p, seen)| *seen = print(p));
        prints.extend(new.iter().map(|(_, now)| (now.clone(), print(now))));
        match went {
            Ok(ok) => result = result.map(|all| all && ok),
            Err(_) if stopped(t) => break,
            // (one bad archive does not hold the others back)
            Err(e) if archives.len() > 1 => stayed.push((archive.clone(), sentence(&e))),
            Err(e) => result = Err(if e.is::<Told>() || format!("{e:#}").contains("destination gone") { e } else { Told(sentence(&e)).into() }),
        }
    }
    let all: Vec<PathBuf> = t.results.lock().unwrap().iter().map(|(_, now)| now.clone()).collect();
    Done { result, made, record: (!all.is_empty()).then_some(Record::Made(all)), stayed, prints }
}

fn sentence(e: &anyhow::Error) -> String {
    format!("The archive could not be extracted: {e:#}")
}

/// One archive into `dest`; false when something of it was left, named in `stayed`.
fn unpack_one(
    t: &Arc<Tracker>, archive: &Path, dest: &Path, own: bool, password: &mut Option<String>, ask: AskPassword, stayed: &mut Vec<(PathBuf, String)>,
) -> anyhow::Result<bool> {
    anyhow::ensure!(dest.is_dir(), "destination gone");
    let mut opts = Options::default();
    if rf_archive::needs_password(archive)? {
        // (the password of the archive before it first: a set of them often has one)
        opts.password = password.clone();
        let mut wrong = false;
        loop {
            if opts.password.is_some() {
                match rf_archive::check_password(archive, &opts) {
                    Ok(()) => break,
                    Err(e) if e.is::<PasswordError>() => (),
                    Err(e) => return Err(e),
                }
            }
            let Some(text) = ask(archive, wrong) else {
                if !stopped(t) {
                    stayed.push((archive.to_owned(), "it was not extracted: it needs its password".into()));
                }
                return Ok(false);
            };
            (opts.password, wrong) = (Some(text), true);
        }
        password.clone_from(&opts.password);
    }
    let staging = Staging::new(dest)?;
    let inner = staging.0.join(".nx-in");
    let stats = rf_archive::extract_with(archive, &inner, &opts, &mut progress(t), &|| stopped(t))?;
    if stats.skipped > 0 {
        stayed.push((archive.to_owned(), format!("{} links inside it were not extracted", stats.skipped)));
    }
    let inside = || -> anyhow::Result<Vec<PathBuf>> { Ok(std::fs::read_dir(&inner)?.collect::<Result<Vec<_>, _>>()?.iter().map(|e| e.path()).collect()) };
    let mut items = inside()?;
    // (as the Explorer's own "smart" way: one thing inside needs no folder around it)
    if own && items.len() != 1 {
        let folder = rf_archive::named_dir(archive, &staging.0);
        std::fs::rename(&inner, &folder)?;
        items = vec![folder];
    }
    if items.is_empty() {
        return Ok(true);
    }
    let from = items[0].parent().unwrap_or(&staging.0).to_owned();
    let moved = fastcopy::transfer(Transfer::Move, &items, dest, t.clone());
    // (what stayed is named by the place it was going to, never by the door's own folder)
    let there = |p: &Path| p.strip_prefix(&from).map_or_else(|_| p.to_owned(), |rest| dest.join(rest));
    if let Some(keep) = &t.keep {
        keep.stayed.lock().unwrap().iter_mut().for_each(|(p, _)| *p = there(p));
    }
    match moved {
        Ok(ok) => Ok(ok),
        Err(e) => match left_by(&e) {
            Some(left) => {
                stayed.extend(left.into_iter().map(|(p, why)| (there(&p), why)));
                Ok(false)
            }
            None => Err(e),
        },
    }
}

pub(super) fn pack(door: &Arc<Door>, hands: &Arc<dyn Hands>, things: &[Thing], to: &str, name: String, act: &str, by: By) -> Answer {
    named(act, by)?;
    if let Some(id) = door.jobs.same_act(act) {
        return job_of(id);
    }
    let to = folder(to)?;
    let seen = seen(things, false)?;
    if let Some(why) = bad_name(&name) {
        return Err(fail(Code::BadName, why));
    }
    let end = Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase());
    let format = match end.as_deref() {
        Some("zip") => Format::Zip,
        Some("7z") => Format::SevenZ,
        _ => return Err(fail(Code::BadName, "The name must end in .zip or .7z")),
    };
    let brings = seen.iter().filter(|(_, i)| i.online_only).count();
    let paths: Vec<PathBuf> = seen.into_iter().map(|(p, _)| p).collect();
    let title = format!("Compressing {} to {name}", names(&paths));
    let id = match door.jobs.begin(Some(act), by, What::Pack, title, Some(to.clone()), paths.len(), brings)? {
        Begun::Same(id) => return job_of(id),
        Begun::New(id) => id,
    };
    let (things, dest) = (paths.clone(), to.clone());
    let work = move |t: &Arc<Tracker>| match pack_one(t, &paths, &to, &name, format) {
        // (what is not in it is said: he may delete the originals next)
        Ok(path) => Done { result: Ok(true), made: vec![path.clone()], record: Some(Record::Made(vec![path])), stayed: links(&paths), prints: HashMap::new() },
        Err(e) => {
            let result = if stopped(t) || e.is::<Cancelled>() { Ok(false) } else { Err(Told(format!("The archive could not be made: {e:#}")).into()) };
            Done { result, made: Vec::new(), record: None, stayed: Vec::new(), prints: HashMap::new() }
        }
    };
    launch(door, hands, &id, What::Pack, things, Some(dest), Clash::Ask, false, work)
}

/// The links among the things and inside them, which the engine leaves out of an archive.
fn links(things: &[PathBuf]) -> Vec<(PathBuf, String)> {
    let (mut found, mut left) = (Vec::new(), things.to_vec());
    while let Some(path) = left.pop() {
        let Ok(m) = std::fs::symlink_metadata(&path) else { continue };
        if m.file_attributes() & 0x400 != 0 {
            found.push((path, "a link: it is not in the archive".to_string()));
        } else if m.is_dir() && let Ok(inside) = std::fs::read_dir(&path) {
            left.extend(inside.flatten().map(|e| e.path()));
        }
    }
    found
}

/// Written under a name of the door's own (the engine would replace a `.part` file of his), and given its name at the end, never over
/// another file.
fn pack_one(t: &Arc<Tracker>, things: &[PathBuf], to: &Path, name: &str, format: Format) -> anyhow::Result<PathBuf> {
    let ext = format!(".{}", format.extension().trim_start_matches('.'));
    let ours = own_name(to, &ext);
    let made = rf_archive::compress_with(things, &ours, format, LEVEL, &CompressOptions::default(), &mut progress(t), &|| stopped(t))?.path;
    let stem = Path::new(name).file_stem().unwrap_or_default().to_string_lossy();
    for _ in 0..100 {
        let free = fileops::unique_name(to, &stem, &ext);
        match fileops::rename_no_replace(&made, &free) {
            Ok(()) => return Ok(free),
            // (somebody took the name this moment)
            Err(_) if std::fs::symlink_metadata(&free).is_ok() => (),
            Err(e) => {
                let _ = std::fs::remove_file(&made);
                return Err(e.into());
            }
        }
    }
    let _ = std::fs::remove_file(&made);
    anyhow::bail!("no name is free for it")
}
