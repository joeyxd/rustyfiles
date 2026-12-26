use super::*;
use crate::fastcopy::{Resolve, transfer};
use crate::fileops::{Transfer::*, probe};
use std::fs;
use windows::core::HRESULT;

// A headless service account may never have had a bin. Use real same-volume
// renames and Windows records under the test root for that account.
pub(super) fn recycle_to(dir: &Path, dst: &Path, t: &Tracker) -> Result<std::time::Instant> {
    let bin = dir;
    fs::create_dir_all(bin)?;
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (r, i) = crate::fastrecycle::bin_names(dst, &format!("{id:06}"));
    let saved = bin.join(r);
    fs::write(bin.join(i), crate::fastrecycle::info_bytes(dst.metadata()?.len(), 1, &dst.to_string_lossy()))?;
    crate::fileops::rename_no_replace(dst, &saved)?;
    let left = std::time::Instant::now();
    t.results.lock().unwrap().push((dst.to_owned(), saved));
    Ok(left)
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!("rf-door-{}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap();
        for dir in ["a", "b", "out"] {
            fs::create_dir(root.join(dir)).unwrap();
        }
        Self(root)
    }

    fn files(&self) -> (PathBuf, PathBuf) {
        let src = self.0.join("a").join("x");
        let dst = self.0.join("out").join("x");
        fs::write(&src, b"new content").unwrap();
        fs::write(&dst, b"original").unwrap();
        (src, dst)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let dst = self.0.join("out").join("x");
        if let Ok(m) = dst.metadata() && m.permissions().readonly() {
            let mut attrs = m.permissions();
            attrs.set_readonly(false);
            let _ = fs::set_permissions(dst, attrs);
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn worker(temp: &Temp) -> Tracker {
    let mut t = Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false)));
    let sample = temp.0.join("probe");
    fs::write(&sample, b"bin check").unwrap();
    let fixture = (!can_keep(&sample)).then(|| temp.0.join("fixture"));
    fs::remove_file(sample).unwrap();
    t.keep = Some(Arc::new(Keep { bin_dir: fixture, ..Default::default() }));
    t.ask = Some(Box::new(|list| Some(vec![Resolve::Replace; list.len()])));
    t.before_windows = Some(Arc::new(|_, _| false));
    t
}

fn pairs(t: &Tracker) -> Vec<Pair> {
    t.keep.as_ref().unwrap().replaced.lock().unwrap().clone()
}

fn restore(t: &Tracker) {
    let entries = pairs(t);
    for (dst, _) in &entries {
        if dst.exists() {
            fs::remove_file(dst).unwrap();
        }
    }
    let restored = crate::recycle::restore_moved(&entries, &|| false);
    assert_eq!(restored.done.len(), entries.len());
    for (_, saved) in &entries {
        assert!(!saved.exists());
        let name = saved.file_name().unwrap().to_string_lossy();
        assert!(!saved.with_file_name(name.replacen("$R", "$I", 1)).exists());
    }
}

#[test]
fn copy_and_move_restore_including_read_only() {
    for kind in [Copy, Move] {
        for readonly in [false, true] {
            let temp = Temp::new();
            let (src, dst) = temp.files();
            if readonly {
                let mut attrs = dst.metadata().unwrap().permissions();
                attrs.set_readonly(true);
                fs::set_permissions(&dst, attrs).unwrap();
            }
            assert!(!crate::fastcopy::is_reparse(&dst.metadata().unwrap()));
            let t = Arc::new(worker(&temp));
            let result = transfer(kind, &[src.clone()], dst.parent().unwrap(), t.clone());
            let new = fs::read(&dst);
            let saved = pairs(&t);
            let bytes = saved.iter().map(|(_, p)| fs::read(p).unwrap()).collect::<Vec<_>>();
            restore(&t);
            assert!(result.unwrap());
            assert_eq!(new.unwrap(), b"new content");
            assert_eq!(src.exists(), kind == Copy);
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].0, dst);
            assert_eq!(bytes[0], b"original");
            assert_eq!(fs::read(&dst).unwrap(), b"original");
            assert_eq!(dst.metadata().unwrap().permissions().readonly(), readonly);
            assert_eq!(t.results.lock().unwrap().len(), 1);
        }
    }
}

#[test]
fn cancel_during_copy() {
    let temp = Temp::new();
    let (src, dst) = temp.files();
    fs::write(&src, vec![42; 32 << 20]).unwrap();
    let mut t = worker(&temp);
    t.limit.store(4 << 20, Ordering::Relaxed);
    let stop = t.cancel.clone();
    t.on_progress = Box::new(move |_, count, name| {
        if name.is_some() && count > 0 && count < 1000 {
            stop.store(true, Ordering::Relaxed);
        }
    });
    let t = Arc::new(t);
    assert!(!transfer(Copy, &[src], dst.parent().unwrap(), t.clone()).unwrap());
    assert!(t.cancel.load(Ordering::Relaxed));
    assert_eq!(fs::read(dst).unwrap(), b"original");
    assert!(pairs(&t).is_empty());
}

#[test]
fn failed_install_rolls_back_and_a_racing_writer_keeps_its_name() {
    let temp = Temp::new();
    let (_, dst) = temp.files();
    let t = worker(&temp);
    for race in [false, true] {
        let r = swap(&t, &dst, |replace| {
            assert!(!replace && !dst.exists());
            if race {
                fs::write(&dst, b"other writer").unwrap();
            }
            Err(refused())
        });
        assert!(r.is_err());
        let there = fs::read(&dst).unwrap();
        if race {
            restore(&t);
            assert_eq!(there, b"other writer");
        }
        assert_eq!(fs::read(&dst).unwrap(), b"original");
    }
}

#[test]
fn actual_bin_or_fail_closed() {
    let temp = Temp::new();
    let (src, dst) = temp.files();
    let mut tracker = worker(&temp);
    tracker.keep = Some(Arc::default());
    let t = Arc::new(tracker);
    let predicted = can_keep(&dst);
    let result = transfer(Copy, &[src], dst.parent().unwrap(), t.clone());
    let saved = pairs(&t);
    if saved.is_empty() {
        assert!(!matches!(result, Ok(true)));
        assert_eq!(fs::read(dst).unwrap(), b"original");
        eprintln!("real bin unavailable, refused safely (preflight={predicted})");
        return;
    }
    let bytes = fs::read(&saved[0].1);
    let installed = fs::read(&dst);
    restore(&t);
    assert!(result.unwrap() && predicted && crate::recycle::in_bin(&saved[0].1));
    assert_eq!(bytes.unwrap(), b"original");
    assert_eq!(installed.unwrap(), b"new content");
    assert_eq!(fs::read(dst).unwrap(), b"original");
}

#[test]
fn vanished_drop_and_locked_source() {
    use std::os::windows::fs::OpenOptionsExt;
    let temp = Temp::new();
    let (src, dst) = temp.files();
    let t = Arc::new(worker(&temp));
    let gone = temp.0.join("gone");
    assert!(transfer(Copy, std::slice::from_ref(&src), &gone, t.clone()).is_err());
    assert!(!gone.exists());
    let _lock = fs::OpenOptions::new().read(true).share_mode(0).open(&src).unwrap();
    let r = transfer(Copy, std::slice::from_ref(&src), dst.parent().unwrap(), t.clone());
    assert!(!matches!(r, Ok(true)));
    assert_eq!(fs::read(dst).unwrap(), b"original");
    assert!(pairs(&t).is_empty());
}

#[test]
fn two_sources_with_the_same_name() {
    let temp = Temp::new();
    let (src, dst) = temp.files();
    let b = temp.0.join("b").join("x");
    fs::write(&b, b"second").unwrap();
    let t = Arc::new(worker(&temp));
    let dir = dst.parent().unwrap();
    let r = transfer(Move, &[src, b], dir, t.clone());
    let mut contents: Vec<_> = fs::read_dir(dir).unwrap().map(|e| fs::read(e.unwrap().path()).unwrap()).collect();
    restore(&t);
    contents.sort();
    assert!(r.unwrap());
    assert_eq!(contents, [b"new content".to_vec(), b"second".to_vec()]);
    assert_eq!(pairs(&t).len(), 1);
    assert_eq!(fs::read(dst).unwrap(), b"original");
}

#[test]
fn no_bin_requires_an_explicit_path_and_cancel_in_the_gap_rolls_back() {
    let temp = Temp::new();
    let (src, dst) = temp.files();
    let mut t = worker(&temp);
    let cancel = t.cancel.clone();
    if t.keep.as_ref().unwrap().bin_dir.is_some() {
        // The headless user has no bin. Exercise the real refusal, then
        // the single path the caller explicitly approved for replacement.
        let mut plain = worker(&temp);
        let keep = Keep::default();
        plain.keep = Some(Arc::new(keep));
        assert!(swap(&plain, &dst, |_| panic!("unapproved")).is_err());
        assert_eq!(fs::read(&dst).unwrap(), b"original");
        plain.keep.as_ref().unwrap().without_bin.lock().unwrap().insert(dst.clone(), seen(&dst));
        swap(&plain, &dst, |replace| {
            assert!(replace);
            fs::write(&dst, b"approved")?;
            Ok(())
        }).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"approved");
        fs::write(&dst, b"original").unwrap();
    }
    t.before_windows = None;
    let r = swap(&t, &dst, |_| {
        cancel.store(true, Ordering::Relaxed);
        Err(refused())
    });
    assert!(r.is_err() && pairs(&t).is_empty());
    assert_eq!(fs::read(dst).unwrap(), b"original");
    assert_eq!(fs::read(src).unwrap(), b"new content");
}

#[test]
fn two_thousand_in_one_move() {
    let temp = Temp::new();
    let (src, dst) = (temp.0.join("a"), temp.0.join("out").join("a"));
    fs::create_dir(&dst).unwrap();
    for i in 0..2000u32 {
        fs::write(src.join(i.to_string()), i.to_le_bytes()).unwrap();
        fs::write(dst.join(i.to_string()), (!i).to_le_bytes()).unwrap();
    }
    let t = Arc::new(worker(&temp));
    let began = Instant::now();
    let r = transfer(Move, &[src], dst.parent().unwrap(), t.clone());
    let took = began.elapsed();
    let installed = (0..2000u32).all(|i| fs::read(dst.join(i.to_string())).is_ok_and(|b| b == i.to_le_bytes()));
    restore(&t);
    let mut gaps = t.keep.as_ref().unwrap().gaps.lock().unwrap();
    gaps.sort();
    eprintln!("2,000 replaced in {took:?}, swap gaps n={} median={:?} p99={:?} max={:?}", gaps.len(), gaps.get(1000), gaps.get(1980), gaps.last());
    assert!(r.unwrap() && installed);
    assert_eq!(pairs(&t).len(), 2000);
    for i in 0..2000u32 {
        assert_eq!(fs::read(dst.join(i.to_string())).unwrap(), (!i).to_le_bytes());
    }
}

#[test]
fn refusals_open_no_dialog() {
    use crate::fileops::{delete_tracked, nx_shell, Held, quietly};
    use crate::organize::BinSettings;
    let temp = Temp::new();
    let (file, _) = temp.files();
    let settings = BinSettings { max_bytes: Some(1), ..Default::default() };
    assert!(crate::fastrecycle::bin_refuses(settings, true, file.metadata().unwrap().len()));
    let calls = Arc::new(Mutex::new(vec![]));
    let mut t = worker(&temp);
    let got = calls.clone();
    t.before_windows = Some(Arc::new(move |q, paths| {
        got.lock().unwrap().push((q, paths.to_vec()));
        false
    }));
    let t = Arc::new(t);
    let paths = vec![file.clone()];
    let target = paths.clone();
    let ((), seen) = probe::engine_windows_during(move || {
        let refusal = nx_shell::delete_tracked_worker(&target, false, t.clone(),
            |p| crate::fastrecycle::bin_refuses(settings, true, p.metadata().unwrap().len()));
        assert_eq!(refusal.unwrap_err().downcast_ref::<Skipped>().unwrap().left, target);
        let passes = std::cell::Cell::new(0);
        let r = quietly(target.clone(), Held::Delete, 0, t.clone(), |p, _, tr| {
            passes.set(passes.get() + 1);
            tr.failures.lock().unwrap().push((HRESULT(0x80070005u32 as i32), Some(p[0].clone())));
            Ok(false)
        });
        assert_eq!(passes.get(), 1);
        assert_eq!(r.unwrap_err().downcast_ref::<Skipped>().unwrap().left, target);
        assert!(delete_tracked(&target, true, t).is_err());
    });
    for class in ["#32770", "OperationStatusWindow", "ProgressDialog"] {
        assert!(!probe::opened(&seen, class));
    }
    assert_eq!(*calls.lock().unwrap(), [(Question::ForGood, paths.clone()), (Question::Admin, paths.clone()), (Question::ForGood, paths)]);
    assert_eq!(fs::read(file).unwrap(), b"new content");
}

#[test]
fn resume_replaces_only_through_the_bin() {
    let temp = Temp::new();
    let (src, dst) = temp.files();
    let journal = temp.0.join("cut.jrn");
    let mut w = crate::journal::Writer::create(&journal).unwrap();
    let dir = dst.parent().unwrap().to_str().unwrap();
    w.record(&["B", "c", "0", "0", dir, src.to_str().unwrap()]).unwrap();
    w.record(&["J", "c", "1", "11", src.to_str().unwrap(), dst.to_str().unwrap()]).unwrap();
    w.record(&["P"]).unwrap();
    w.sync().unwrap();
    drop(w);
    let t = Arc::new(worker(&temp));
    let r = crate::fastcopy::resume(&journal, t.clone());
    let new = fs::read(&dst);
    restore(&t);
    let stayed = t.keep.as_ref().unwrap().stayed.lock().unwrap().clone();
    assert!(matches!(r, Ok(true)), "{r:?}, stayed {stayed:?}, there {new:?}, failures {:?}", t.failures.lock().unwrap());
    assert_eq!(new.unwrap(), b"new content");
    assert_eq!(pairs(&t).len(), 1);
    assert_eq!(fs::read(dst).unwrap(), b"original");
}

#[test]
fn the_shells_part_is_asked_about_once_and_the_rest_goes_on() {
    use crate::fileops::nx_shell::transfer_pass;
    for (kind, yes) in [(Copy, false), (Move, false), (Copy, true), (Move, true)] {
        let temp = Temp::new();
        let (taken, dst) = temp.files(); // out/x is there already
        let free: Vec<_> = (0..3).map(|i| temp.0.join("a").join(format!("free-{i}"))).collect();
        for p in &free {
            fs::write(p, b"free").unwrap();
        }
        let asked = Arc::new(Mutex::new(vec![]));
        let mut t = worker(&temp);
        let got = asked.clone();
        t.before_windows = Some(Arc::new(move |q, paths| {
            got.lock().unwrap().push((q, paths.to_vec()));
            yes
        }));
        let t = Arc::new(t);
        let passes = Mutex::new(vec![]);
        let all: Vec<_> = std::iter::once(taken.clone()).chain(free.iter().cloned()).collect();
        let r = transfer_pass(kind, &all, dst.parent().unwrap(), t.clone(), |items, _, tr| {
            passes.lock().unwrap().push(items.to_vec());
            if passes.lock().unwrap().len() == 1 {
                tr.failures.lock().unwrap().push((HRESULT(0x80070005u32 as i32), Some(items[0].clone())));
                return Ok(true);
            }
            for p in items {
                let to = dst.with_file_name(p.file_name().unwrap());
                if kind == Move { fs::rename(p, &to).unwrap() } else { fs::copy(p, &to).map(|_| ()).unwrap() }
            }
            Ok(true)
        });
        assert_eq!(*asked.lock().unwrap(), [(Question::Admin, free.clone())], "one question, about all of them");
        let mut stayed = vec![(taken, None)];
        if !yes {
            stayed.extend(free.iter().map(|p| (p.clone(), Some(Question::Admin))));
        }
        assert_eq!(*t.keep.as_ref().unwrap().stayed.lock().unwrap(), stayed);
        assert!(!r.unwrap(), "something stayed: not all done, and no error either");
        assert_eq!(passes.into_inner().unwrap(), vec![free; if yes { 2 } else { 1 }]);
        assert_eq!(fs::read(dst).unwrap(), b"original");
    }
}

#[test]
fn the_bin_is_counted_once_for_a_run_of_swaps() {
    let temp = Temp::new();
    let t = worker(&temp);
    let (bin, counts) = (Path::new(r"Z:\$Recycle.Bin\me"), std::cell::Cell::new(0));
    let count = || { counts.set(counts.get() + 1); Some(7) };
    for _ in 0..100 {
        assert_eq!(held(&t, bin, count), Some(7));
    }
    assert_eq!(counts.get(), 1);
    t.keep.as_ref().unwrap().held.lock().unwrap().get_mut(bin).unwrap().1 = Instant::now();
    assert_eq!((held(&t, bin, count), counts.get()), (Some(7), 2), "and again when the count is old");
    let plain = Tracker::new(Box::new(|_, _, _| {}), Arc::default());
    held(&plain, bin, count);
    assert_eq!((held(&plain, bin, count), counts.get()), (Some(7), 4), "the window counts each time, as before");
    assert!(tell_bin(&plain) && tell_bin(&plain) && tell_bin(&t) && !tell_bin(&t));
}

#[test]
fn a_job_never_pushes_its_own_files_out_of_the_bin() {
    let temp = Temp::new();
    let mut t = worker(&temp);
    Arc::get_mut(t.keep.as_mut().unwrap()).unwrap().bin_max = Some(10); // room for one of the two
    let t = Arc::new(t);
    let (dir, out) = (temp.0.join("a"), temp.0.join("out"));
    for name in ["one", "two"] {
        fs::write(dir.join(name), b"new").unwrap();
        fs::write(out.join(name), b"8 bytes!").unwrap();
    }
    let r = transfer(Copy, &[dir.join("one"), dir.join("two")], &out, t.clone());
    let mut now: Vec<_> = ["one", "two"].map(|n| fs::read(out.join(n)).unwrap()).to_vec();
    now.sort();
    let (saved, stayed) = (pairs(&t), t.keep.as_ref().unwrap().stayed.lock().unwrap().clone());
    restore(&t);
    assert!(!r.unwrap());
    assert_eq!(now, [b"8 bytes!".to_vec(), b"new".to_vec()], "one is replaced, the other stays as it was");
    assert_eq!((saved.len(), stayed.len(), stayed[0].1), (1, 1, None));
    assert_ne!(saved[0].0.file_name(), stayed[0].0.file_name());
}

#[test]
fn one_yes_without_the_bin_is_one_replace() {
    let temp = Temp::new();
    let (_, dst) = temp.files();
    let mut t = worker(&temp);
    Arc::get_mut(t.keep.as_mut().unwrap()).unwrap().bin_max = Some(1);
    let yes = || t.keep.as_ref().unwrap().without_bin.lock().unwrap().insert(dst.clone(), seen(&dst));
    yes();
    let put = |bytes: &'static [u8]| { let dst = dst.clone(); move |replace: bool| { assert!(replace); fs::write(&dst, bytes).unwrap(); Ok(()) } };
    swap(&t, &dst, put(b"first")).unwrap();
    assert!(swap(&t, &dst, |_| panic!("the second must not take the place of the first")).is_err());
    assert_eq!(fs::read(&dst).unwrap(), b"first");
    yes();
    fs::write(&dst, b"saved after the yes").unwrap();
    assert!(swap(&t, &dst, |_| panic!("the yes was for the file he saw")).is_err());
    assert!(pairs(&t).is_empty());
}

#[test]
fn a_locked_source_is_named_and_a_new_capital_is_a_rename() {
    use std::os::windows::fs::OpenOptionsExt;
    let temp = Temp::new();
    let src = temp.0.join("a").join("held");
    fs::write(&src, b"in use").unwrap();
    let t = Arc::new(worker(&temp));
    let lock = fs::OpenOptions::new().read(true).share_mode(0).open(&src).unwrap();
    let r = transfer(Copy, std::slice::from_ref(&src), &temp.0.join("out"), t.clone());
    drop(lock);
    if crate::engine_guard::shell_present() {
        assert!(!r.unwrap());
        assert_eq!(*t.keep.as_ref().unwrap().stayed.lock().unwrap(), [(src.clone(), None)]);
    }
    assert!(crate::fileops::rename_tracked(&src, "Held", t.clone()).unwrap());
    assert_eq!(fs::read_dir(temp.0.join("a")).unwrap().next().unwrap().unwrap().file_name(), "Held");
    fs::write(temp.0.join("a").join("other"), b"").unwrap();
    assert!(crate::fileops::rename_tracked(&temp.0.join("a").join("Held"), "OTHER", t).is_err(), "a name that is taken, in any capitals");
}

#[test]
fn a_cut_copy_asks_once_where_the_bin_will_not_take_the_half_file() {
    let temp = Temp::new();
    let far = PathBuf::from(r"Q:\no such drive\half"); // can_keep says no there
    let asked = Arc::new(Mutex::new(vec![]));
    let mut t = worker(&temp);
    let got = asked.clone();
    t.before_windows = Some(Arc::new(move |q, paths| { got.lock().unwrap().push((q, paths.to_vec())); true }));
    resume_over(&t, std::slice::from_ref(&far));
    resume_over(&t, &[]);
    assert_eq!(*asked.lock().unwrap(), [(Question::ForGood, vec![far.clone()])]);
    assert!(t.keep.as_ref().unwrap().without_bin.lock().unwrap().contains_key(&far));
}
