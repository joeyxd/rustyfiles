//! The seven verbs through the real pipe, on a name of the test's own; and how long the big folders take.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use nx_door::{Door, Sources};
use rf_win::{Drive, KnownFolder, indexer};
use serde_json::{Value, json};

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
        true
    }
    fn scorer(&self, words: &str) -> Box<dyn Fn(&str) -> Option<i32> + Sync> {
        let words = words.to_lowercase();
        Box::new(move |name| name.to_lowercase().find(&words).map(|at| 800 - at as i32))
    }
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("nx-door-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(PathBuf::from(path.canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\")))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One test at a time: the times are of a door that does nothing else.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn ask(request: &Value) -> Value {
    // (a look that a busy PC made too slow is asked again, as the stage does)
    for _ in 0..20 {
        let reply = rf_win::nx_pipe::ask(&request.to_string(), Duration::from_secs(9)).unwrap_or_else(|| panic!("no reply to {request}"));
        let reply: Value = serde_json::from_str(&reply).unwrap();
        if !matches!(reply["code"].as_str(), Some("slow" | "busy")) {
            return reply;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("always slow: {request}");
}

#[test]
fn seven_verbs_through_the_pipe_by_eight_clients() {
    let _alone = alone();
    let (folder, index) = (Folder::new("pipe"), Folder::new("index"));
    let picture = image::RgbImage::from_fn(300, 200, |x, y| image::Rgb([x as u8, y as u8, 60]));
    picture.save(folder.0.join("vacaciones playa.png")).unwrap();
    std::fs::write(folder.0.join("notes 2.txt"), b"two").unwrap();
    std::fs::write(folder.0.join("notes 10.txt"), b"ten").unwrap();
    std::fs::create_dir(folder.0.join("sub")).unwrap();
    std::fs::write(folder.0.join("sub").join("playa de vacaciones.txt"), b"").unwrap();
    // (more names that answer better, elsewhere on the disk, than the index's own ranking keeps)
    let (many, trip) = (folder.0.join("sub").join("many"), folder.0.join("sub").join("trip"));
    std::fs::create_dir(&many).unwrap();
    std::fs::create_dir(&trip).unwrap();
    (0..700).for_each(|i| drop(std::fs::File::create(many.join(format!("img {i}.txt"))).unwrap()));
    std::fs::write(trip.join("my img.txt"), b"").unwrap();
    indexer::start(vec![folder.0.clone()], index.0.clone());
    let started = Instant::now();
    while indexer::status().iter().any(|(_, state, ..)| *state != indexer::State::Ready) {
        assert!(started.elapsed() < Duration::from_secs(60), "the index of a small folder");
        std::thread::sleep(Duration::from_millis(50));
    }

    // SAFETY: no other thread of this process reads the environment now (the other test waits, the indexer has walked its folder)
    unsafe { std::env::set_var("NITRO_EXPLORER_CONTROL_PIPE", format!(r"\\.\pipe\nx-door-test-{}", std::process::id())) };
    let door = Door::new(Explorer);
    assert!(rf_win::nx_pipe::serve_clients(move |line, client| door.answer(&line, client.deadline, &|| client.gone()).unwrap_or_else(|| "other".into())));

    let photo = folder.0.join("vacaciones playa.png");
    let token = ask(&json!({"cmd": "changes", "paths": [folder.0]}))["token"].clone();
    let requests = [
        json!({"cmd": "places"}),
        json!({"cmd": "look", "path": folder.0}),
        json!({"cmd": "inside", "path": folder.0, "from": 0, "count": 2}),
        json!({"cmd": "find", "words": "vacaciones playa", "under": folder.0}),
        json!({"cmd": "picture", "path": photo, "px": 96}),
        json!({"cmd": "details", "path": photo}),
        json!({"cmd": "changes", "paths": [folder.0], "since": token, "wait_ms": 300}),
    ];
    let check = |request: &Value, reply: &Value| {
        let names = || reply["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect::<Vec<_>>();
        assert_eq!(reply["ok"], true, "{request} {reply}");
        match request["cmd"].as_str().unwrap() {
            "places" => assert!(reply["places"].as_array().unwrap().len() > 3),
            "look" => assert_eq!((reply["total"].as_u64(), reply["shape"].as_str()), (Some(4), Some("cards"))),
            "inside" => assert_eq!((reply["total"].as_u64(), names()), (Some(4), vec!["sub", "notes 2.txt"])),
            // both have the words; the one that has them as they were written comes first
            "find" => assert_eq!((reply["index"].as_str(), names()), (Some("ready"), vec!["vacaciones playa.png", "playa de vacaciones.txt"])),
            "picture" => assert_eq!((reply["w"].as_u64(), reply["h"].as_u64(), reply["type"].as_str()), (Some(96), Some(64), Some("image/jpeg"))),
            "details" => assert_eq!((reply["width"].as_u64(), reply["height"].as_u64()), (Some(300), Some(200))),
            _ => assert_eq!(reply["changed"], json!([])),
        }
    };
    for request in &requests {
        let reply = ask(request);
        check(request, &reply);
        let mut text = reply.to_string();
        if let Some(cut) = text.char_indices().nth(if request["cmd"] == "picture" { 200 } else { 2500 }) {
            text.truncate(cut.0);
            text.push_str(" ...");
        }
        println!("> {request}\n< {text}\n");
    }
    std::thread::scope(|s| {
        for client in 0..8 {
            let (requests, check) = (&requests, &check);
            s.spawn(move || {
                for i in 0..requests.len() {
                    let request = &requests[(i + client) % requests.len()];
                    check(request, &ask(request));
                }
            });
        }
    });
    let under = ask(&json!({"cmd": "find", "words": "img", "under": trip}));
    assert_eq!((under["items"][0]["name"].as_str(), under["index"].as_str()), (Some("my img.txt"), Some("ready")), "{under}");
    let off = ask(&json!({"cmd": "find", "words": "notes", "under": index.0}));
    assert_eq!((&off["items"], &off["index"]), (&json!([]), &json!("off")), "a folder that no index holds");
    assert_eq!(rf_win::nx_pipe::ask(r#"{"cmd":"state"}"#, Duration::from_secs(5)).as_deref(), Some("other"));
    indexer::stop();
}

fn fill(dir: &Path, from: usize, to: usize) {
    std::thread::scope(|s| {
        for t in 0..8 {
            s.spawn(move || {
                for i in (from..to).skip(t).step_by(8) {
                    std::fs::File::create(dir.join(format!("photo {i}.jpg"))).unwrap();
                }
            });
        }
    });
}

#[test]
fn big_folders_in_their_time() {
    let _alone = alone();
    let folder = Folder::new("big");
    let door = Door::new(Explorer);
    let timed = |what: &str, request: Value| {
        let mut last = Value::Null;
        let times: Vec<String> = (0..5).map(|_| {
            let started = Instant::now();
            last = serde_json::from_str(&door.answer(&request.to_string(), started + Duration::from_secs(9), &|| false).unwrap()).unwrap();
            // (generous: the contract's own limits are 300 ms and 2 s, and a look that passes them answers all the same)
            assert!(started.elapsed() < Duration::from_secs(5), "{what}");
            let cut = if last["more"] == true { ", more" } else { "" };
            format!("{} ms ({}{cut})", started.elapsed().as_millis(), if last["ok"] == true { &last["total"] } else { &last["code"] })
        }).collect();
        println!("{what}: {}", times.join(", "));
    };
    fill(&folder.0, 0, 20_000);
    timed("look of 20,000", json!({"cmd": "look", "path": folder.0}));
    fill(&folder.0, 20_000, 100_000);
    timed("look of 100,000", json!({"cmd": "look", "path": folder.0}));
    timed("inside, first page of 100,000", json!({"cmd": "inside", "path": folder.0, "count": 500}));
    timed("inside, first page of 100,000 by size", json!({"cmd": "inside", "path": folder.0, "count": 500, "sort": "size"}));
    timed("inside, page at 50,000", json!({"cmd": "inside", "path": folder.0, "from": 50_000, "count": 500}));
}
