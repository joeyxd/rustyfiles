//! What the tests share: folders of their own, a door with patience for a busy PC, files made in memory.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};

use rf_win::{Drive, KnownFolder};
use serde_json::Value;

use crate::{Budgets, Door, Sources};

/// A folder of the test's own, gone with it.
pub struct Folder {
    pub path: PathBuf,
}

impl Folder {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("nx-door-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).unwrap();
        // (a short name such as JOI~1 in TEMP is not what the door gives back)
        Self { path: PathBuf::from(path.canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\")) }
    }

    pub fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    pub fn dir(&self, name: &str) -> PathBuf {
        let path = self.path.join(name);
        std::fs::create_dir(&path).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub struct TestSources {
    pub last: Box<dyn Fn() -> Vec<PathBuf> + Send + Sync>,
    pub alias: Box<dyn Fn(&str) -> Option<String> + Send + Sync>,
}

impl Default for TestSources {
    fn default() -> Self {
        Self { last: Box::new(Vec::new), alias: Box::new(|_| None) }
    }
}

impl Sources for TestSources {
    fn known_title(&self, folder: KnownFolder) -> String {
        format!("{folder:?}")
    }
    fn drive_title(&self, drive: &Drive) -> String {
        drive.display_name()
    }
    fn pinned(&self) -> Vec<(String, PathBuf)> {
        vec![("Pin".into(), r"C:\pin".into())]
    }
    fn last_folders(&self, _: usize) -> Vec<PathBuf> {
        (self.last)()
    }
    fn index_on(&self) -> bool {
        false
    }
    fn scorer(&self, _: &str) -> Box<dyn Fn(&str) -> Option<i32> + Sync> {
        Box::new(|_| None)
    }
    fn alias(&self, text: &str) -> Option<String> {
        (self.alias)(text)
    }
}

pub fn door() -> Arc<Door> {
    door_with(TestSources::default())
}

pub fn door_with(sources: TestSources) -> Arc<Door> {
    let long = Duration::from_secs(30);
    Door::with_budgets(sources, Budgets { look: long, look_reads: long, rest: long })
}

pub fn ask(door: &Arc<Door>, request: Value) -> Value {
    let reply = door.answer(&request.to_string(), far(), &|| false).expect("a verb of ours");
    assert!(!reply.contains('\n'));
    serde_json::from_str(&reply).unwrap()
}

pub fn code(reply: &Value) -> &str {
    reply["code"].as_str().unwrap_or_else(|| panic!("no code in {reply}"))
}

pub fn names(items: &Value) -> Vec<String> {
    items.as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap().to_string()).collect()
}

pub fn far() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

pub fn set_attributes(path: &Path, set: u32) {
    use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
    let name = rf_win::wide::long_path(path);
    // SAFETY: the name ends in NUL and outlives the call
    unsafe { SetFileAttributesW(windows::core::PCWSTR(name.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(set)) }.unwrap();
}

pub fn touch(path: &Path, seconds: u64) {
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)).unwrap();
}

pub fn png(w: u32, h: u32, alpha: u8) -> Vec<u8> {
    let image = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 90, alpha]));
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Silence: 8 kHz, one channel, 8 bits.
pub fn wav(ms: u32) -> Vec<u8> {
    let n = ms * 8;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + n).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(8000u32.to_le_bytes());
    out.extend(8000u32.to_le_bytes());
    out.extend(b"\x01\0\x08\0data");
    out.extend(n.to_le_bytes());
    out.resize(out.len() + n as usize, 128);
    out
}
