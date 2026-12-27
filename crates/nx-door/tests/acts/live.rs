//! The acts of LIVE.md (unpack, pack, new_file, clip, run, menu): archives made here, a clipboard of the test's own, and no window opened.

use std::io::Write;

use rf_archive::{CompressOptions, Format};
use rf_win::ctxmenu::ShellTarget;

use super::*;

/// An archive of `things`, beside them.
fn archive(folder: &Folder, name: &str, things: &[PathBuf], password: Option<&str>) -> PathBuf {
    let format = if name.ends_with(".7z") { Format::SevenZ } else { Format::Zip };
    let opts = CompressOptions { password: password.map(str::to_owned), ..Default::default() };
    rf_archive::compress_with(things, &folder.0.join(name), format, 1, &opts, &mut |_| {}, &|| false).unwrap().path
}

fn unpack(ask: Ask, archives: &[&Path], to: Option<&Path>, own: bool) -> Value {
    let things: Vec<Value> = archives.iter().map(|a| thing(ask, a)).collect();
    json!({"cmd": "unpack", "things": things, "to": to, "own": own, "act": act(), "by": "hand"})
}

fn asks(ask: Ask, request: Value, kind: &str) -> (Value, Value) {
    let reply = ask(request);
    assert_eq!(reply["ok"], true, "{reply}");
    let job = wait(ask, &reply["job"], |j| j["state"] == "asks" || ended(j));
    assert_eq!(job["asks"]["kind"], kind, "{job}");
    (job["id"].clone(), job["asks"].clone())
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// No folder of the door's own is left behind.
fn clean(dir: &Path) {
    assert!(tree(dir).keys().all(|n| !n.contains(".nx-pack")), "{:?}", names_in(dir));
}

#[test]
fn a_zip_and_a_7z_open_beside_themselves_and_are_taken_back() {
    let (door, _) = door_with(false);
    let direct = direct(&door);
    let ask: Ask = &direct;
    for name in ["cosas.zip", "cosas.7z"] {
        let (from, there) = (Folder::new(), Folder::new());
        let (a, b) = (from.file("canción ñ.txt", b"the song"), from.file("Fotos/uno.jpg", b"one"));
        let arch = archive(&there, name, &[a, b.parent().unwrap().to_owned()], None);
        let loose = tree(&from.0);
        // several things inside: in a folder with its name
        let job = done(ask, unpack(ask, &[&arch], None, true));
        assert_eq!((&job["state"], &job["what"], &job["count"]), (&json!("done"), &json!("unpack"), &json!(1)), "{job}");
        assert_eq!(job["made"], json!([there.0.join("cosas")]), "{job}");
        assert_eq!(tree(&there.0.join("cosas")), loose);
        assert_eq!(job["undo"], true);
        clean(&there.0);
        if bin_here(&there) {
            assert_eq!(undo(ask, &job)["state"], "done");
            assert_eq!(names_in(&there.0), [name], "the archive stays");
        }
        // loose, into another folder
        let to = there.dir("destino");
        let job = done(ask, unpack(ask, &[&arch], Some(&to), false));
        assert_eq!(job["state"], "done", "{job}");
        assert_eq!(tree(&to), loose);
        // what he changed since is his
        if bin_here(&there) {
            std::fs::write(to.join("canción ñ.txt"), b"his own words, longer").unwrap();
            let taken = undo(ask, &job);
            assert_eq!((&taken["state"], names_in(&to)), (&json!("partly"), vec!["canción ñ.txt".to_string()]), "{taken}");
        }
        // one folder inside: no second one around it
        let one = archive(&there, &format!("una {name}"), &[from.0.join("Fotos")], None);
        let job = done(ask, unpack(ask, &[&one], Some(&to), true));
        assert_eq!(job["made"], json!([to.join("Fotos")]), "{job}");
        clean(&there.0);
    }
}

#[test]
fn a_taken_name_asks_as_a_copy_does_and_a_replaced_file_comes_back() {
    let (door, _) = door_with(false);
    let direct = direct(&door);
    let ask: Ask = &direct;
    let (from, there) = (Folder::new(), Folder::new());
    if !bin_here(&there) {
        return;
    }
    let arch = archive(&from, "x.zip", &[from.file("a.txt", b"new"), from.file("b.txt", b"b")], None);
    there.file("a.txt", b"his old one");
    for (choice, after) in [("skip", vec!["a.txt", "b.txt"]), ("keep_both", vec!["a (2).txt", "a.txt", "b.txt"]), ("replace", vec!["a.txt", "b.txt"])] {
        let (id, q) = asks(ask, unpack(ask, &[&arch], Some(&there.0), false), "exists");
        assert_eq!((&q["count"], &q["list"][0]["name"]), (&json!(1), &json!("a.txt")));
        assert_eq!(ask(json!({"cmd": "answer", "job": id, "question": q["question"], "choice": choice}))["ok"], true);
        let job = wait(ask, &id, ended);
        assert_eq!(names_in(&there.0), after, "{choice}: {job}");
        assert_eq!(std::fs::read(there.0.join("a.txt")).unwrap(), if choice == "replace" { &b"new"[..] } else { b"his old one" });
        undo(ask, &job);
        assert_eq!(tree(&there.0), BTreeMap::from([("a.txt".into(), Some(b"his old one".to_vec()))]), "{choice} taken back");
    }
    // stopped at the question: nothing was put in place
    let (id, _) = asks(ask, unpack(ask, &[&arch], Some(&there.0), false), "exists");
    ask(json!({"cmd": "job", "job": id, "do": "stop"}));
    assert_eq!(wait(ask, &id, ended)["state"], "stopped");
    assert_eq!(names_in(&there.0), ["a.txt"]);
}

#[test]
fn a_password_is_asked_for_and_told_to_nobody() {
    let (door, shell) = door_with(false);
    let direct = direct(&door);
    let ask: Ask = &direct;
    let word = "s3creto-ñ";
    for name in ["p.zip", "p.7z"] {
        let (from, there) = (Folder::new(), Folder::new());
        let arch = archive(&from, name, &[from.file("a.txt", b"hidden words")], Some(word));
        let (id, q) = asks(ask, unpack(ask, &[&arch], Some(&there.0), false), "password");
        assert_eq!((&q["count"], &q["things"], &q["wrong"]), (&json!(1), &json!([arch]), &json!(false)));
        let answer = |q: &Value, choice: &str, text: Value| ask(json!({"cmd": "answer", "job": id, "question": q["question"], "choice": choice, "text": text}));
        assert_eq!(answer(&q, "go", Value::Null)["code"], "bad_request");
        let odd = answer(&q, "go", json!(31_415_926));
        assert_eq!(odd["code"], "bad_request");
        assert!(!odd.to_string().contains("31415926"), "{odd}");
        assert_eq!(answer(&q, "go", json!("not-this-one"))["ok"], true);
        let again = wait(ask, &id, |j| ended(j) || j["asks"]["wrong"] == true);
        assert_eq!(names_in(&there.0), Vec::<String>::new());
        let reply = answer(&again["asks"], "go", json!(word));
        assert_eq!(reply, json!({"ok": true}));
        let job = wait(ask, &id, ended);
        assert_eq!((&job["state"], std::fs::read(there.0.join("a.txt")).unwrap()), (&json!("done"), b"hidden words".to_vec()), "{job}");
        let all = ask(json!({"cmd": "jobs"})).to_string();
        assert!(!all.contains(word) && !all.contains("not-this-one"), "{all}");
        // left: named, and nothing made
        let (id, q) = asks(ask, unpack(ask, &[&arch], Some(&there.dir("other")), false), "password");
        assert_eq!(ask(json!({"cmd": "answer", "job": id, "question": q["question"], "choice": "skip"}))["ok"], true);
        let job = wait(ask, &id, ended);
        assert_eq!((&job["state"], &job["stayed"][0]["path"], &job["made"]), (&json!("partly"), &json!(arch), &json!([])), "{job}");
    }
    // text goes with no other question
    let (from, there) = (Folder::new(), Folder::new());
    there.file("a.txt", b"old");
    let a = thing(ask, &from.file("a.txt", b"new"));
    let (id, q) = asks(ask, json!({"cmd": "copy", "things": [a], "to": there.0, "act": act()}), "exists");
    assert_eq!(ask(json!({"cmd": "answer", "job": id, "question": q["question"], "choice": "skip", "text": word}))["code"], "bad_request");
    ask(json!({"cmd": "job", "job": id, "do": "stop"}));
    // with nobody listening the Explorer's window asks
    let arch = archive(&from, "w.zip", &[from.0.join("a.txt")], Some(word));
    let reply = ask(unpack(ask, &[&arch], Some(&there.dir("window")), false));
    while !shell.asked.lock().unwrap().contains(&"password") {
        door.skip_time(nx_door::NOBODY);
        std::thread::sleep(Duration::from_millis(50));
    }
    let back = shell.backs.lock().unwrap().pop().unwrap();
    back(Said::Password(Some(word.into())));
    assert_eq!(wait(ask, &reply["job"], ended)["state"], "done");
}

#[test]
fn no_entry_of_an_archive_is_written_outside_its_folder() {
    let (door, _) = door_with(false);
    let direct = direct(&door);
    let ask: Ask = &direct;
    let there = Folder::new();
    let to = there.dir("in/here");
    for (n, evil) in [r"..\x", "../x", "a/../../x", "/x", r"..\..\x", "C:/x"].into_iter().enumerate() {
        let path = there.0.join(format!("evil{n}.zip"));
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for name in ["good.txt", evil] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"x").unwrap();
        }
        zip.finish().unwrap();
        let before = tree(&there.0);
        let job = done(ask, unpack(ask, &[&path], Some(&to), false));
        // (`C:/x` is a plain name to the engine: it lands inside, without its colon)
        assert!(job["state"] == "failed" && job["error"].is_string() || evil == "C:/x", "{evil}: {job}");
        let new: Vec<String> = tree(&there.0).into_keys().filter(|k| !before.contains_key(k)).collect();
        assert!(new.iter().all(|k| k.starts_with(r"in\here\")), "{evil}: {new:?}");
        assert!(job["state"] == "done" || new.is_empty(), "a refused archive leaves nothing: {new:?}");
        assert!(!Path::new(r"C:\x").exists());
        clean(&there.0);
    }
    // a link in the way: a folder of the archive with its name does not go through it
    let (from, behind, to) = (Folder::new(), there.dir("behind"), there.dir("links"));
    from.file("Fotos/uno.jpg", b"one");
    let arch = archive(&from, "l.zip", &[from.0.join("Fotos")], None);
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(to.join("Fotos")).arg(&behind).output().unwrap();
    assert!(made.status.success());
    let reply = ask(unpack(ask, &[&arch], Some(&to), false));
    let job = wait(ask, &reply["job"], |j| ended(j) || j["state"] == "asks");
    assert_eq!(names_in(&behind), Vec::<String>::new(), "nothing goes through the link: {job}");
    ask(json!({"cmd": "job", "job": job["id"], "do": "stop"}));
    wait(ask, &reply["job"], ended);
    assert_eq!(names_in(&behind), Vec::<String>::new());
    std::fs::remove_dir(to.join("Fotos")).unwrap();
}

#[test]
fn one_bad_archive_does_not_hold_the_others_and_other_files_are_refused() {
    let (door, _) = door_with(false);
    let direct = direct(&door);
    let ask: Ask = &direct;
    let there = Folder::new();
    let good = archive(&there, "good.zip", &[there.file("a.txt", b"a")], None);
    let bad = there.file("bad.zip", b"this is no zip");
    let to = there.dir("to");
    let job = done(ask, unpack(ask, &[&bad, &good], Some(&to), false));
    assert_eq!((&job["state"], &job["stayed"][0]["path"], names_in(&to)), (&json!("partly"), &json!(bad), vec!["a.txt".to_string()]), "{job}");
    let job = done(ask, unpack(ask, &[&bad], Some(&to), false));
    assert_eq!((&job["state"], &job["code"]), (&json!("failed"), &json!("denied")), "{job}");
    for no in [there.0.join("a.txt"), to.clone()] {
        assert_eq!(ask(unpack(ask, &[&no], None, true))["code"], "bad_request");
    }
    // what was seen is what is opened
    let request = unpack(ask, &[&good], Some(&to), false);
    std::fs::remove_file(&good).unwrap();
    assert_eq!(ask(request)["code"], "changed");
}

#[test]
fn a_selection_becomes_an_archive_that_opens_again_and_is_taken_back() {
    let (door, _) = door_with(false);
    let direct = direct(&door);
    let ask: Ask = &direct;
    let f = Folder::new();
    let (a, b) = (f.file("a.txt", b"first"), f.file("Fotos/uno.jpg", b"one"));
    let things = [thing(ask, &a), thing(ask, b.parent().unwrap())];
    let pack = |name: &str| json!({"cmd": "pack", "things": things, "to": f.0, "name": name, "act": act(), "by": "hand"});
    // (a file that only looks like the engine's own is his)
    f.file("todo.zip.part", b"his");
    for name in ["todo.zip", "todo.7z"] {
        let job = done(ask, pack(name));
        assert_eq!((&job["state"], &job["what"], &job["made"]), (&json!("done"), &json!("pack"), &json!([f.0.join(name)])), "{job}");
        assert_eq!(rf_archive::list(&f.0.join(name)).unwrap().iter().filter(|e| !e.is_dir).count(), 2);
        let second = done(ask, pack(name));
        assert_eq!(second["made"], json!([f.0.join(name.replace("todo", "todo (2)"))]), "a taken name gets a number");
        clean(&f.0);
        if bin_here(&f) {
            undo(ask, &second);
            undo(ask, &job);
            assert_eq!(names_in(&f.0), ["Fotos", "a.txt", "todo.zip.part"]);
        }
    }
    assert_eq!(std::fs::read(f.0.join("todo.zip.part")).unwrap(), b"his");
    for bad in ["todo.rar", "todo", "a/b.zip", "nul.zip", ".."] {
        assert_eq!(ask(pack(bad))["code"], "bad_name", "{bad}");
    }
}

#[test]
fn a_new_file_is_taken_back_only_while_it_is_empty() {
    let (door, _) = door_with(false);
    let direct = direct(&door);
    let ask: Ask = &direct;
    let f = Folder::new();
    let new = |name: &str| ask(json!({"cmd": "new_file", "in": f.0, "name": name, "act": act(), "by": "hand"}));
    let (first, second) = (new("Notas.txt"), new("Notas.txt"));
    assert_eq!((&first["made"], &second["made"]), (&json!(f.0.join("Notas.txt")), &json!(f.0.join("Notas (2).txt"))));
    let last = new(".gitignore");
    assert_eq!(last["made"], json!(f.0.join(".gitignore")));
    assert!(tree(&f.0).values().all(|b| b.as_deref() == Some(b"")));
    for bad in ["", "a/b.txt", "nul", "x."] {
        assert_eq!(new(bad)["code"], "bad_name", "{bad}");
    }
    let job = |r: &Value| wait(ask, &r["job"], ended);
    assert_eq!((&job(&first)["what"], &job(&first)["undo"]), (&json!("new_file"), &json!(true)));
    if bin_here(&f) {
        assert_eq!(undo(ask, &job(&second))["state"], "done");
        std::fs::write(f.0.join("Notas.txt"), b"his words").unwrap();
        // (under a newer one it is refused whole, 4.5; the newest is asked, and leaves what is his)
        let refused = ask(json!({"cmd": "undo", "job": first["job"], "act": act()}));
        assert_eq!((&refused["code"], &refused["things"]), (&json!("changed"), &json!([f.0.join("Notas.txt")])), "{refused}");
        std::fs::write(f.0.join(".gitignore"), b"target").unwrap();
        let taken = undo(ask, &job(&last));
        assert_eq!((&taken["state"], names_in(&f.0)), (&json!("partly"), vec![".gitignore".to_string(), "Notas.txt".into()]), "{taken}");
        assert_eq!((std::fs::read(f.0.join("Notas.txt")).unwrap(), std::fs::read(f.0.join(".gitignore")).unwrap()), (b"his words".to_vec(), b"target".to_vec()));
    }
}

#[test]
fn the_clipboard_copies_and_a_cut_is_spent_by_its_paste() {
    let (door, shell) = door_with(false);
    let direct = direct(&door);
    let ask: Ask = &direct;
    let (from, there) = (Folder::new(), Folder::new());
    let files: Vec<PathBuf> = ["a", "b", "c", "d"].iter().map(|n| from.file(n, n.as_bytes())).collect();
    assert_eq!(ask(json!({"cmd": "clip", "do": "look"})), json!({"ok": true, "count": 0, "cut": false, "names": []}));
    let paste = |act: &str| ask(json!({"cmd": "clip", "do": "paste", "to": there.0, "act": act, "by": "hand"}));
    assert_eq!(paste("nothing")["code"], "gone");
    assert_eq!(ask(json!({"cmd": "clip", "do": "copy", "paths": files})), json!({"ok": true}));
    assert_eq!(ask(json!({"cmd": "clip", "do": "look"})), json!({"ok": true, "count": 4, "cut": false, "names": ["a", "b", "c"]}));
    let job = wait(ask, &paste("copy")["job"], ended);
    assert_eq!((&job["what"], &job["state"]), (&json!("copy"), &json!("done")), "{job}");
    assert_eq!(tree(&there.0), tree(&from.0));
    assert!(shell.clip.lock().unwrap().is_some(), "a copy can be pasted again");
    // a cut, once
    let cut = there.dir("cut");
    assert_eq!(ask(json!({"cmd": "clip", "do": "cut", "paths": [files[0]]})), json!({"ok": true}));
    assert_eq!(ask(json!({"cmd": "clip", "do": "look"}))["cut"], true);
    let request = json!({"cmd": "clip", "do": "paste", "to": cut, "act": "the cut", "by": "hand"});
    let job = done(ask, request.clone());
    assert_eq!((&job["what"], &job["state"], files[0].exists(), names_in(&cut)), (&json!("move"), &json!("done"), false, vec!["a".to_string()]), "{job}");
    assert!(shell.clip.lock().unwrap().is_none(), "spent");
    assert_eq!(ask(request)["job"], job["id"], "the same act is the same paste");
    assert_eq!(undo(ask, &job)["state"], "done");
    assert!(files[0].exists());
    // what is refused
    let documents = KnownFolder::Documents.path().unwrap();
    assert_eq!(ask(json!({"cmd": "clip", "do": "cut", "paths": [documents]}))["code"], "denied");
    assert_eq!(ask(json!({"cmd": "clip", "do": "copy", "paths": [from.0.join("none")]}))["code"], "gone");
    assert_eq!(ask(json!({"cmd": "clip", "do": "copy", "paths": []}))["code"], "bad_request");
    assert_eq!(ask(json!({"cmd": "clip", "do": "paste", "to": there.0}))["code"], "bad_request");
}

#[test]
fn run_starts_only_what_go_answers_and_max_starts_no_program() {
    let (door, shell) = door_with(false);
    let direct = direct(&door);
    let ask: Ask = &direct;
    let f = Folder::new();
    let (doc, script, dir) = (f.file("a.txt", b"x"), f.file("a.BAT", b"exit"), f.dir("notepad"));
    let run = |request: Value| {
        let mut full = json!({"cmd": "run", "by": "hand"});
        full.as_object_mut().unwrap().extend(request.as_object().unwrap().clone());
        let reply = ask(full);
        (reply["code"].as_str().unwrap_or("ok").to_owned(), shell.outside.lock().unwrap().pop())
    };
    let ok = |request: Value| {
        let (code, what) = run(request);
        assert_eq!(code, "ok");
        what.unwrap()
    };
    assert!(matches!(ok(json!({"what": "open", "path": doc})), Outside::Open(p) if p == doc));
    assert!(matches!(ok(json!({"what": "open", "path": script})), Outside::Open(p) if p == script));
    assert!(matches!(ok(json!({"what": "open", "path": dir})), Outside::Show { path, dir: true } if path == dir));
    assert!(matches!(ok(json!({"what": "show", "path": doc})), Outside::Show { path, dir: false } if path == doc));
    assert!(matches!(ok(json!({"what": "with", "path": doc})), Outside::With(p) if p == doc));
    assert!(matches!(ok(json!({"what": "properties", "path": dir})), Outside::Properties(p) if p == dir));
    assert!(matches!(ok(json!({"what": "terminal", "path": doc})), Outside::Terminal(p) if p == f.0));
    assert!(matches!(ok(json!({"what": "address", "address": "ms-settings:display"})), Outside::Address(a) if a == "ms-settings:display"));
    match ok(json!({"what": "command", "address": "cmd /k dir", "in": f.0})) {
        Outside::Command(found, at) => assert!(found.exe.ends_with("cmd.exe") && found.args == "/k dir" && at == f.0, "{found:?} {at:?}"),
        other => panic!("{other:?}"),
    }
    for (request, code) in [
        // (`notepad` is a folder there: go says path, so nothing is started)
        (json!({"what": "command", "address": "notepad", "in": f.0}), "bad_request"),
        (json!({"what": "command", "address": "no such program here"}), "bad_request"),
        (json!({"what": "command", "address": "ms-settings:display"}), "bad_request"),
        (json!({"what": "address", "address": "cmd"}), "bad_request"),
        (json!({"what": "address", "address": script}), "bad_request"),
        (json!({"what": "address", "path": doc}), "bad_request"),
        (json!({"what": "open", "address": "cmd"}), "bad_request"),
        (json!({"what": "open", "path": f.0.join("none.txt")}), "gone"),
        (json!({"what": "with", "path": dir}), "bad_request"),
        (json!({"what": "open", "path": script, "by": "max"}), "denied"),
        (json!({"what": "open", "path": r"C:\Windows\System32\cmd.exe", "by": "max"}), "denied"),
        (json!({"what": "address", "address": "ms-settings:display", "by": "max"}), "denied"),
        (json!({"what": "command", "address": "cmd", "by": "max"}), "denied"),
        (json!({"what": "open", "path": f.file("b.ahk", b"x"), "by": "max"}), "denied"),
        (json!({"what": "open", "path": f.file("b.svg", b"x"), "by": "max"}), "denied"),
        (json!({"what": "open", "path": f.file("nothing", b"x"), "by": "max"}), "denied"),
        (json!({"what": "open", "path": doc, "by": "window"}), "bad_request"),
    ] {
        let (said, what) = run(request.clone());
        assert_eq!((said.as_str(), what.is_none()), (code, true), "{request}");
    }
    assert!(matches!(ok(json!({"what": "open", "path": doc, "by": "max"})), Outside::Open(_)), "a document is no program");
    assert_eq!(ask(json!({"cmd": "run", "what": "command", "address": "cmd"}))["code"], "bad_request", "nobody said whose hand it is");
    assert!(shell.outside.lock().unwrap().is_empty());
    // Windows' menu, at the pixel
    let menu = |request: Value| (ask(request)["code"].as_str().unwrap_or("ok").to_owned(), shell.outside.lock().unwrap().pop());
    assert!(matches!(menu(json!({"cmd": "menu", "paths": [doc], "folder": null, "x": 10.4, "y": -3})), (_, Some(Outside::Menu(ShellTarget::One(p), (10, -3)))) if p == doc));
    assert!(matches!(menu(json!({"cmd": "menu", "paths": [doc, script], "folder": f.0, "x": 1, "y": 2})), (_, Some(Outside::Menu(ShellTarget::Items(v), _))) if v.len() == 2));
    assert!(matches!(menu(json!({"cmd": "menu", "paths": [], "folder": f.0, "x": 1, "y": 2})), (_, Some(Outside::Menu(ShellTarget::Background(p), _))) if p == f.0));
    assert_eq!(menu(json!({"cmd": "menu", "paths": [], "folder": null, "x": 1, "y": 2})).0, "bad_request");
    assert_eq!(menu(json!({"cmd": "menu", "paths": [f.0.join("none")], "folder": null, "x": 1, "y": 2})).0, "gone");
}

#[test]
fn undo_of_an_unpack_leaves_what_he_did_while_it_waited() {
    let (door, _) = door_with(false);
    let direct = direct(&door);
    let ask: Ask = &direct;
    let (from, there) = (Folder::new(), Folder::new());
    if !bin_here(&there) {
        return;
    }
    let open = archive(&from, "open.zip", &[from.file("a.txt", b"one"), from.file("b.txt", b"two")], None);
    let locked = archive(&from, "locked.zip", &[from.file("c.txt", b"three")], Some("word"));
    let (id, q) = asks(ask, unpack(ask, &[&open, &locked], Some(&there.0), false), "password");
    assert_eq!(names_in(&there.0), vec!["a.txt".to_string(), "b.txt".into()]);
    std::fs::write(there.0.join("a.txt"), b"his own words").unwrap();
    assert_eq!(ask(json!({"cmd": "answer", "job": id, "question": q["question"], "choice": "go", "text": "word"}))["ok"], true);
    let job = wait(ask, &id, ended);
    assert_eq!((&job["state"], names_in(&there.0).len()), (&json!("done"), 3), "{job}");
    let taken = undo(ask, &job);
    assert_eq!((&taken["state"], names_in(&there.0)), (&json!("partly"), vec!["a.txt".to_string()]), "{taken}");
    assert_eq!(std::fs::read(there.0.join("a.txt")).unwrap(), b"his own words");
}

#[test]
fn a_cut_stays_on_the_clipboard_when_its_paste_brings_nothing() {
    let (door, shell) = door_with(false);
    let direct = direct(&door);
    let ask: Ask = &direct;
    let (from, there) = (Folder::new(), Folder::new());
    let file = from.file("a.txt", b"new");
    there.file("a.txt", b"old");
    assert_eq!(ask(json!({"cmd": "clip", "do": "cut", "paths": [file]})), json!({"ok": true}));
    let (id, _) = asks(ask, json!({"cmd": "clip", "do": "paste", "to": there.0, "act": act(), "by": "hand"}), "exists");
    assert!(shell.clip.lock().unwrap().is_some(), "nothing arrived yet");
    ask(json!({"cmd": "job", "job": id, "do": "stop"}));
    assert_eq!(wait(ask, &id, ended)["state"], "stopped");
    assert!(file.exists() && shell.clip.lock().unwrap().is_some(), "he can paste it somewhere else");
}

#[test]
fn a_link_left_out_of_an_archive_is_said() {
    let (door, _) = door_with(false);
    let direct = direct(&door);
    let ask: Ask = &direct;
    let (f, behind) = (Folder::new(), Folder::new());
    let dir = f.dir("Fotos");
    std::fs::write(dir.join("uno.txt"), b"uno").unwrap();
    let link = dir.join("otras");
    assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&behind.0).output().unwrap().status.success());
    let job = done(ask, json!({"cmd": "pack", "things": [thing(ask, &dir)], "to": f.0, "name": "Fotos.zip", "act": act(), "by": "hand"}));
    assert_eq!((&job["state"], &job["stayed"][0]["path"], job["stayed"].as_array().unwrap().len()), (&json!("partly"), &json!(link), 1), "{job}");
    assert!(f.0.join("Fotos.zip").exists());
    std::fs::remove_dir(&link).unwrap();
}
