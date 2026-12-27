//! Shell passes for the door. This module shares fileops' private COM helpers.
use super::*;
use crate::nx_engine::{Question::*, require};
use windows::Win32::UI::Shell::FOF_NO_UI;

pub(super) fn quiet_flags(t: &Tracker) -> u32 {
    if t.before_windows.is_some() { FOF_NO_UI.0 as u32 } else { FOF_NOERRORUI.0 as u32 }
}

pub(crate) fn bin_only(paths: &[PathBuf], t: Arc<Tracker>) -> anyhow::Result<()> {
    needs_shell(Op::RecycleDelete)?;
    t.spare_unrecyclable.store(true, Ordering::Relaxed);
    let paths = paths.to_vec();
    engine(Op::RecycleDelete, move |life| {
        let op = new_op(recycle_flags() | FOF_NO_UI.0 as u32)?;
        for p in &paths {
            unsafe { op.DeleteItem(&item(p)?, None)? };
        }
        perform_tracked(&op, t, life)?;
        Ok(())
    })
}

/// The shell's part of a door's transfer: what fastcopy could not do. One pass and one question for all of it, never one per item.
pub(crate) fn transfer_pass(
    kind: Transfer, paths: &[PathBuf], dir: &Path, tracker: Arc<Tracker>,
    run: impl Fn(&[PathBuf], u32, Arc<Tracker>) -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    anyhow::ensure!(dir.is_dir(), "destination gone");
    let names = tracker.names.lock().unwrap().clone();
    let target = |p: &Path| names.get(p).map(|n| n.as_os_str()).or(p.file_name()).map(|n| dir.join(n));
    // The protected swap is fastcopy's alone: what has something in its place is not handed to IFileOperation (also on resume).
    let (taken, free): (Vec<_>, Vec<_>) = paths.iter().cloned()
        .partition(|p| target(p).is_none_or(|t| tracker.keep.is_some() && t != *p && t.symlink_metadata().is_ok()));
    let flags = FOF_RENAMEONCOLLISION.0 as u32;
    let r = if free.is_empty() {
        Ok(true)
    } else if tracker.before_windows.is_none() {
        run(&free, flags, tracker.clone())
    } else if kind == Transfer::Move {
        quietly(free.clone(), Held::Move, flags | FOFX_SHOWELEVATIONPROMPT.0, tracker.clone(), |items, extra, t| run(items, flags | extra, t))
    } else {
        copy_quietly(&free, &target, flags, &tracker, run)
    };
    let Some(keep) = &tracker.keep else { return r.map(|ok| ok && taken.is_empty()) };
    let unlisted = if tracker.cancel.load(Ordering::Relaxed) { Vec::new() } else { undone(kind, &free, &target, &tracker) };
    // An item that stays ends the item, not the job: an error here would skip fastcopy's check and a move's clean-up of the rest.
    let mut stayed: Vec<_> = taken.into_iter().map(|p| (p, None)).collect();
    let r = r.or_else(|e| e.downcast::<crate::nx_engine::Skipped>().map(|s| {
        stayed.extend(s.left.into_iter().map(|p| (p, Some(s.question))));
        false
    }));
    for p in unlisted {
        if !stayed.iter().any(|(s, _)| *s == p) {
            stayed.push((p, None));
        }
    }
    let all = stayed.is_empty();
    keep.stayed.lock().unwrap().extend(stayed);
    r.map(|ok| ok && all)
}

/// Which of `paths` are not done: a moved item is gone from its place, a copied one stands at its target (a copy beside itself has a
/// name only the shell knows, so there its result counts), and a folder with a failure inside arrived in part.
fn undone(kind: Transfer, paths: &[PathBuf], target: &impl Fn(&Path) -> Option<PathBuf>, t: &Tracker) -> Vec<PathBuf> {
    let done = t.results.lock().unwrap();
    let failures = t.failures.lock().unwrap();
    paths.iter().filter(|p| match target(p) {
        _ if kind == Transfer::Move => p.symlink_metadata().is_ok(),
        Some(to) if to == **p => !done.iter().any(|(from, _)| from == *p),
        to => to.is_none_or(|to| to.symlink_metadata().is_err()) || failures.iter().any(|(_, f)| f.as_ref().is_some_and(|f| f.starts_with(p))),
    }).cloned().collect()
}

/// A copy without windows, then once more with Windows' own for what needs the administrator, if the caller agrees. (`quietly` is for
/// deletes and moves: what is left there is told by the source, and a copied source still exists.)
fn copy_quietly(
    paths: &[PathBuf], target: &impl Fn(&Path) -> Option<PathBuf>, flags: u32, tracker: &Arc<Tracker>,
    run: impl Fn(&[PathBuf], u32, Arc<Tracker>) -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    tracker.failures.lock().unwrap().clear();
    let first = run(paths, flags | FOF_NO_UI.0 as u32, tracker.clone());
    let failures = tracker.failures.lock().unwrap().clone(); // (they stay there for `undone`)
    let rights = failures.iter().any(|(hr, _)| needs_rights(*hr))
        || first.as_ref().is_err_and(|e| e.downcast_ref::<windows::core::Error>().is_some_and(|w| needs_rights(w.code())));
    let mut left = undone(Transfer::Copy, paths, target, tracker);
    left.retain(|p| target(p).is_some_and(|to| to == *p || to.symlink_metadata().is_err())); // (a folder that arrived in part is not copied again)
    if !rights || left.is_empty() || tracker.cancel.load(Ordering::Relaxed) {
        return first.map(|ok| ok && failures.is_empty());
    }
    require(tracker, Admin, &left)?;
    tracker.failures.lock().unwrap().retain(|(_, f)| !f.as_ref().is_some_and(|f| left.iter().any(|p| f.starts_with(p))));
    run(&left, flags | FOFX_SHOWELEVATIONPROMPT.0, tracker.clone())
}

pub fn rename_tracked(path: &Path, name: &str, t: Arc<Tracker>) -> anyhow::Result<bool> {
    let dst = path.with_file_name(name);
    let same = path.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == name.to_lowercase()); // (only its capitals change)
    if !same && dst.symlink_metadata().is_ok() {
        return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into());
    }
    if guard::plan(Op::Rename, guard::shell_present()) == Plan::Own {
        rename_no_replace(path, &path.with_file_name(name))?;
        return Ok(true);
    }
    let one = &[path.to_owned()];
    let run = |flags| {
        let (p, n, tracker) = (path.to_owned(), name.to_owned(), t.clone());
        engine(Op::Rename, move |life| rename_op(&p, &n, flags, tracker, life))
    };
    t.failures.lock().unwrap().clear();
    // (FOF_NO_UI answers yes to everything: a folder that took the name just now must get a number, not be merged into)
    let first = run(FOF_NO_UI.0 as u32 | FOF_RENAMEONCOLLISION.0 as u32);
    let failed = t.failures.lock().unwrap().clone();
    if failed.iter().any(|(hr, _)| in_use(*hr)) {
        return Err(InUse.into());
    }
    if t.cancel.load(Ordering::Relaxed) || failed.is_empty() && first.is_ok() {
        return first;
    }
    require(&t, Admin, one)?;
    run(FOFX_SHOWELEVATIONPROMPT.0)
}

pub fn new_folder_tracked(dir: &Path, name: &str, t: Arc<Tracker>) -> anyhow::Result<PathBuf> {
    let p = unique_name(dir, name, "");
    match std::fs::create_dir(&p) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            require(&t, Admin, std::slice::from_ref(&p))?;
            new_item_by_shell(&p, true)?;
        }
        r => r?,
    }
    Ok(p)
}

/// An empty file; a taken name gets a number.
pub fn new_file_tracked(dir: &Path, name: &str, t: Arc<Tracker>) -> anyhow::Result<PathBuf> {
    let name = Path::new(name);
    let stem = name.file_stem().unwrap_or_default().to_string_lossy();
    let ext = name.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    loop {
        let p = unique_name(dir, &stem, &ext);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            // (somebody took the name this moment)
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && p.exists() => continue,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                require(&t, Admin, std::slice::from_ref(&p))?;
                new_item_by_shell(&p, false)?;
            }
            r => drop(r?),
        }
        return Ok(p);
    }
}

pub(crate) fn delete_tracked_worker(
    paths: &[PathBuf], permanent: bool, t: Arc<Tracker>, too_large: impl Fn(&Path) -> bool,
) -> anyhow::Result<bool> {
    let (erase, bin): (Vec<_>, Vec<_>) = paths.iter().cloned().partition(|p| {
        permanent || device_named(p) || !crate::organize::on_fixed_drive(p)
            || crate::organize::bin_settings(p).disabled || too_large(p)
    });
    // A no about one part does not hide the other: both are asked about, and the answer names all that stays.
    let mut said_no: Option<crate::nx_engine::Skipped> = None;
    let mut part = |r: anyhow::Result<bool>| match r.map_err(|e| e.downcast::<crate::nx_engine::Skipped>()) {
        Ok(ok) => Ok(ok),
        Err(Ok(s)) => {
            match &mut said_no {
                Some(all) => all.left.extend(s.left),
                None => said_no = Some(s),
            }
            Ok(true)
        }
        Err(Err(e)) => Err(e),
    };
    if !bin.is_empty() && !part(delete_through_engine(&bin, false, recycle_flags(), t.clone()))? {
        return Ok(false);
    }
    let mut ok = true;
    if !erase.is_empty() {
        ok = part(require(&t, ForGood, &erase).and_then(|()| delete_through_engine(&erase, true, FOF_NOCONFIRMATION.0 as u32, t.clone())))?;
    }
    said_no.map_or(Ok(ok), |s| Err(s.into()))
}

pub(super) fn delete_pass(
    paths: &[PathBuf], permanent: bool, t: Arc<Tracker>,
    run: impl Fn(&[PathBuf], u32, Arc<Tracker>) -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    let pass = |items: &[PathBuf], flags: u32| {
        quietly(items.to_vec(), Held::Delete, FOFX_SHOWELEVATIONPROMPT.0, t.clone(),
            |left, extra, tracker| run(left, flags | FOF_SILENT.0 as u32 | extra, tracker))
    };
    if permanent {
        return pass(paths, FOF_NOCONFIRMATION.0 as u32);
    }
    recycle_asking(paths, &t, |items, permanent| {
        if permanent {
            require(&t, ForGood, items)?;
            delete_through_engine(items, true, FOF_NOCONFIRMATION.0 as u32, t.clone())
        } else {
            pass(items, recycle_flags())
        }
    })
}
