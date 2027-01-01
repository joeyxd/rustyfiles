//! nx: the Explorer and VITAL, Nitro's watcher of this PC (Nitro's `product/vital/CORE.md`, sections 7 and 8).
//!
//! - What he did and how long he waited for it ([`acted`]): that is how the watcher learns that a disk keeps him waiting.
//! - Work of ours that can wait ([`Work`], [`rest`]) stops at its safe points while the watcher says so.
//! - Which drives are one physical disk ([`disk_number`]), and how many pictures a spinning one makes at once ([`Places`]).
//!
//! The watcher is optional: without it, or with anything doubtful in what it says, nothing waits. It is told disk numbers and milliseconds,
//! never a path or a name.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering, fence};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender};
use parking_lot::Mutex;
use serde_json::{Value, json};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::core::PCWSTR;

use crate::drives::DriveKind;
use crate::wide::wide;

/// How often what the watcher says is read again, however many folders are listed meanwhile.
const LOOK_EVERY_MS: u64 = 250;
const STEP: Duration = Duration::from_millis(250);
/// The longest one walk waits in all. After that it goes on, slowly or not: an index that never comes is worse.
const MOST_HELD: Duration = Duration::from_secs(30 * 60);
/// The longest one round of [`rest`] waits: a drive's journal forgets old changes, and a whole walk costs far more than the round.
const ROUND_HELD: Duration = Duration::from_secs(30);

// ---- What the watcher says: 128 bytes of shared memory (CORE.md section 7) ----

const SIZE: usize = 128;
const WORDS: usize = SIZE / 4;
const MAGIC: u32 = 0x4C54_564E;

/// What has to wait now. The default is nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Waits {
    /// Bit n: work that can wait on physical disk n.
    disks: u64,
    /// All work that can wait, wherever it is.
    all: bool,
}

impl Waits {
    fn on(self, disk: Option<u8>) -> bool {
        self.all || disk.is_some_and(|n| n < 64 && self.disks >> n & 1 == 1)
    }
}

fn decode(b: &[u8; SIZE], now: u64) -> Waits {
    let w32 = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let w64 = |at: usize| u64::from(w32(at)) | u64::from(w32(at + 4)) << 32;
    // (an odd count is a write that never ended; past its lease the watcher is gone; 0 run, 1 fewer at once, 2 wait)
    if w32(0) != MAGIC || w32(4) != 1 || w32(8) % 2 == 1 || now > w64(16) || w32(32) > 2 {
        return Waits::default();
    }
    Waits { disks: w64(24), all: w32(32) == 2 }
}

struct Map {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

// SAFETY: the view is plain memory of this process with no thread of its own, read only through atomics
unsafe impl Send for Map {}

impl Map {
    fn open(name: &[u16]) -> Option<Map> {
        // SAFETY: the name ends in NUL and outlives the call; the view is checked before use and both are closed in `drop`
        unsafe {
            let handle = OpenFileMappingW(FILE_MAP_READ.0, false, PCWSTR(name.as_ptr())).ok()?;
            let view = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, SIZE);
            if view.Value.is_null() {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Map { handle, view })
        }
    }

    /// One whole copy, or `None` when the watcher was writing at every try.
    fn read(&self) -> Option<[u8; SIZE]> {
        // SAFETY: the view starts on a page, holds at least SIZE bytes and lives as long as `self`
        let words = unsafe { &*(self.view.Value as *const [AtomicU32; WORDS]) };
        for _ in 0..3 {
            let before = words[2].load(Ordering::Acquire);
            let mut copy = [0u8; SIZE];
            for (i, w) in words.iter().enumerate() {
                copy[i * 4..i * 4 + 4].copy_from_slice(&w.load(Ordering::Relaxed).to_le_bytes());
            }
            fence(Ordering::Acquire);
            if before % 2 == 0 && words[2].load(Ordering::Relaxed) == before {
                return Some(copy);
            }
            std::hint::spin_loop();
        }
        None
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: both are ours, and nothing borrows the view once `self` goes
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}

// ---- What the watcher is told: one line and its answer on a local pipe (CORE.md section 8) ----

enum Tell {
    Start { id: String, disk: Option<u8> },
    End { id: String },
    Acted { kind: &'static str, path: PathBuf, ms: u32 },
}

fn start_line(id: &str, disk: Option<u8>) -> Value {
    json!({"op": "job_start", "job": {
        "id": id, "owner": "explorer", "disk": disk, "class": "flexible", "resume_ms": 0, "safe_point_ms": 500,
        "can": {"pause": true, "slow": false, "cancel": false}, "started": 0,
    }})
}

fn end_line(id: &str) -> Value {
    json!({"op": "job_end", "id": id})
}

fn acted_line(kind: &str, disk: u8, ms: u32) -> Value {
    json!({"op": "signal", "kind": kind, "disk": disk, "ms": ms})
}

/// Blocks at most as long as the watcher lets a caller wait (2 s to read, 2 s to answer): only for a thread nobody waits for.
fn call(door: &str, line: &Value) -> Option<Value> {
    const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
    const PIPE_BUSY: i32 = 231;
    let mut tries = 0;
    let mut pipe = loop {
        // (the other side may learn who we are, never act as us)
        match std::fs::OpenOptions::new().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(door) {
            Ok(pipe) => break pipe,
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) && tries < 4 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return None,
        }
    };
    pipe.write_all(format!("{line}\n").as_bytes()).ok()?;
    let (mut answer, mut chunk) = (Vec::new(), [0u8; 4096]);
    while !answer.contains(&b'\n') && answer.len() < 1 << 20 {
        match pipe.read(&mut chunk) {
            Ok(n) if n > 0 => answer.extend_from_slice(&chunk[..n]),
            _ => break,
        }
    }
    serde_json::from_slice(&answer).ok()
}

/// Work that starts and ends in its order, and of what he did in the meantime only the slowest of each kind on each disk: arrow keys
/// through a folder of pictures are one answer a second, not fifty.
fn tell(door: String, number: fn(&Path) -> Option<u8>, told: Receiver<Tell>) {
    while let Ok(first) = told.recv() {
        let mut slowest: Vec<(&'static str, u8, u32)> = Vec::new();
        for t in std::iter::once(first).chain(told.try_iter()) {
            match t {
                Tell::Start { id, disk } => drop(call(&door, &start_line(&id, disk))),
                Tell::End { id } => drop(call(&door, &end_line(&id))),
                Tell::Acted { kind, path, ms } => {
                    // (a share or a phone is no disk of this PC)
                    let Some(disk) = number(&path) else { continue };
                    match slowest.iter_mut().find(|s| s.0 == kind && s.1 == disk) {
                        Some(s) => s.2 = s.2.max(ms),
                        None => slowest.push((kind, disk, ms)),
                    }
                }
            }
        }
        for (kind, disk, ms) in &slowest {
            call(&door, &acted_line(kind, *disk, *ms));
        }
        if !slowest.is_empty() {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

struct Vital {
    baton: Mutex<(Vec<u16>, Option<Map>)>,
    /// When the shared memory is read next, by Windows' own count of milliseconds.
    next: AtomicU64,
    disks: AtomicU64,
    all: AtomicBool,
    tell: Sender<Tell>,
}

impl Vital {
    fn new(baton: &str, door: &str) -> Arc<Vital> {
        Self::with(baton, door, disk_number)
    }

    fn with(baton: &str, door: &str, number: fn(&Path) -> Option<u8>) -> Arc<Vital> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let door = door.to_owned();
        let _ = std::thread::Builder::new().name("nx-vital".into()).spawn(move || tell(door, number, rx));
        Arc::new(Vital { baton: Mutex::new((wide(baton), None)), next: AtomicU64::new(0), disks: AtomicU64::new(0), all: AtomicBool::new(false), tell: tx })
    }

    fn waits(&self) -> Waits {
        // SAFETY: no arguments, no failure
        let now = unsafe { GetTickCount64() };
        let due = self.next.load(Ordering::Acquire);
        // (one of the threads that find it due reads it; the others go by the last answer)
        if now >= due && self.next.compare_exchange(due, now + LOOK_EVERY_MS, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
            let waits = self.look();
            self.disks.store(waits.disks, Ordering::Relaxed);
            self.all.store(waits.all, Ordering::Relaxed);
        }
        Waits { disks: self.disks.load(Ordering::Relaxed), all: self.all.load(Ordering::Relaxed) }
    }

    fn look(&self) -> Waits {
        let mut baton = self.baton.lock();
        if baton.1.is_none() {
            baton.1 = Map::open(&baton.0);
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        baton.1.as_ref().and_then(Map::read).map_or_else(Waits::default, |b| decode(&b, now))
    }
}

/// His watcher, for his Explorer only: a program of the tests or a test copy never speaks to it, unless it is given the name of another one.
fn vital() -> Option<&'static Arc<Vital>> {
    static VITAL: OnceLock<Option<Arc<Vital>>> = OnceLock::new();
    VITAL
        .get_or_init(|| {
            if let Ok(name) = std::env::var("NITRO_EXPLORER_VITAL") {
                return Some(Vital::new(&format!(r"Local\{name}"), &format!(r"\\.\pipe\{name}")));
            }
            let his = std::env::current_exe().is_ok_and(|exe| exe.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("nitro-explorer")));
            (his && std::env::var_os("NITRO_EXPLORER_CONFIG_DIR").is_none() && crate::portable::data_dir().is_none())
                .then(|| Vital::new(r"Local\NitroVitalBaton.v1", &format!(r"\\.\pipe\nitro-vital-{}", crate::single_instance::session_id())))
        })
        .as_ref()
}

/// He did `kind` at `path` and waited `took` for it. Costs nothing where it is called: for the drawing thread too.
pub fn acted(kind: &'static str, path: &Path, took: Duration) {
    let Some(vital) = vital() else { return };
    // (the watcher is away or held up: what he did a while ago says nothing any more)
    if vital.tell.len() < 64 {
        let _ = vital.tell.send(Tell::Acted { kind, path: path.to_path_buf(), ms: took.as_millis().min(u128::from(u32::MAX)) as u32 });
    }
}

/// Work that can wait, declared to the watcher from here until it is dropped.
pub struct Work {
    vital: Option<Arc<Vital>>,
    id: String,
    disk: Option<u8>,
    /// How long it waited in all, and until when that was counted.
    held: Mutex<(Duration, Instant)>,
    said: AtomicBool,
}

/// Threads that wait at a safe point now.
static WAITING: AtomicUsize = AtomicUsize::new(0);

/// Whether some work is held back now: nobody should wait for its turn behind it.
pub fn holds_work_back() -> bool {
    WAITING.load(Ordering::Relaxed) > 0
}

impl Work {
    pub fn start(kind: &str, root: &Path) -> Work {
        Self::on(vital().cloned(), kind, disk_number(root))
    }

    /// Work that waits for nobody.
    pub fn free() -> Work {
        Self::on(None, "", None)
    }

    fn on(vital: Option<Arc<Vital>>, kind: &str, disk: Option<u8>) -> Work {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let id = format!("{kind}-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        if let Some(v) = &vital {
            let _ = v.tell.send(Tell::Start { id: id.clone(), disk });
        }
        Work { vital, id, disk, held: Mutex::new((Duration::ZERO, Instant::now())), said: AtomicBool::new(false) }
    }

    /// A safe point: nothing is half done here. Returns at once unless the watcher asks this disk's work to wait.
    pub fn breathe(&self, cancel: &AtomicBool) {
        let Some(vital) = &self.vital else { return };
        while vital.waits().on(self.disk) && !cancel.load(Ordering::Relaxed) && self.may_wait() {
            if !self.said.swap(true, Ordering::Relaxed) {
                log::info!("vital: {} waits for what he is doing", self.id);
            }
            WAITING.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(STEP);
            WAITING.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// Counts the time once, however many threads of this work wait together.
    fn may_wait(&self) -> bool {
        let (mut held, now) = (self.held.lock(), Instant::now());
        let (sum, until) = *held;
        *held = (sum + now.duration_since(until).min(STEP * 2), now);
        held.0 < MOST_HELD
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        if let Some(v) = &self.vital {
            let _ = v.tell.send(Tell::End { id: std::mem::take(&mut self.id) });
        }
    }
}

/// Between two rounds of work without an end, such as the index following a drive's changes: a second as always, more after a round that
/// cost more (at most a thirtieth of the time is spent in rounds, and many changes to one folder become one), and while the watcher asks
/// that disk's work to wait.
pub fn rest(took: Duration, root: &Path, cancel: &AtomicBool) {
    rest_on(vital(), between(took), ROUND_HELD, disk_number(root), cancel);
}

fn between(took: Duration) -> Duration {
    (took * 30).clamp(Duration::from_secs(1), Duration::from_secs(5))
}

fn rest_on(vital: Option<&Arc<Vital>>, rest: Duration, most: Duration, disk: Option<u8>, cancel: &AtomicBool) {
    let started = Instant::now();
    while !cancel.load(Ordering::Relaxed) {
        let left = rest.saturating_sub(started.elapsed());
        if left.is_zero() && (started.elapsed() >= rest + most || !vital.is_some_and(|v| v.waits().on(disk))) {
            return;
        }
        std::thread::sleep(if left.is_zero() { STEP } else { left.min(STEP) });
    }
}

// ---- Which disk, and how much at once ----

fn letter_of(path: &Path) -> Option<u8> {
    let s = path.to_str()?;
    match s.strip_prefix(r"\\?\").unwrap_or(s).as_bytes() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => Some(letter.to_ascii_uppercase()),
        _ => None,
    }
}

/// The number of the physical disk `path` is on, as the watcher counts them: two drives on one disk have one number. `None` for a share and
/// for what Windows does not say. Asked once per letter, and again when a drive comes or goes. Not for the drawing thread.
pub fn disk_number(path: &Path) -> Option<u8> {
    static KNOWN: Mutex<(u32, [Option<Option<u8>>; 26])> = Mutex::new((0, [None; 26]));
    let letter = letter_of(path)?;
    let (at, mask) = (usize::from(letter - b'A'), crate::drives::drive_mask());
    {
        let mut known = KNOWN.lock();
        if known.0 != mask {
            *known = (mask, [None; 26]);
        }
        if let Some(number) = known.1[at] {
            return number;
        }
    }
    let number = ask_number(letter as char);
    let mut known = KNOWN.lock();
    if known.0 == mask {
        known.1[at] = Some(number);
    }
    number
}

fn ask_number(letter: char) -> Option<u8> {
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;
    // (a share that does not answer would hold this thread)
    if !matches!(crate::drives::kind_of(letter), DriveKind::Fixed | DriveKind::Removable) {
        return None;
    }
    let dev = wide(format!(r"\\.\{letter}:"));
    let (mut out, mut got) = ([0u8; 1024], 0u32);
    // SAFETY: the name ends in NUL; the buffer and its length go together and outlive the call; no access rights are asked for
    unsafe {
        let h = CreateFileW(PCWSTR(dev.as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
        // (a volume over many disks answers "more data" and still fills in the first)
        let _ = DeviceIoControl(h, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, None, 0, Some(out.as_mut_ptr().cast()), out.len() as u32, Some(&mut got), None);
        let _ = CloseHandle(h);
    }
    // VOLUME_DISK_EXTENTS: how many, four bytes of nothing, then the extents, each with its disk's number first
    let u32_at = |at: usize| u32::from_le_bytes([out[at], out[at + 1], out[at + 2], out[at + 3]]);
    if u32_at(0) == 0 { None } else { u8::try_from(u32_at(8)).ok() }
}

/// One name for the disk under `path`, also when Windows does not number it: its letter then.
pub fn disk_key(path: &Path) -> Option<u16> {
    let letter = letter_of(path)?;
    Some(disk_number(path).map_or(0x100 | u16::from(letter), u16::from))
}

fn spinning(path: &Path) -> Option<u16> {
    let letter = letter_of(path)?;
    if !matches!(crate::drives::kind_of(letter as char), DriveKind::Fixed | DriveKind::Removable) {
        return None;
    }
    (crate::drives::seek_penalty(path) == Some(true)).then(|| disk_key(path)).flatten()
}

/// The pictures of files on a spinning disk: two at once, one read while the other is decoded (as [`crate::foldersize`] lists two folders).
/// With a worker more per four cores its head went from file to file and everything on that disk waited, the next folder too.
pub static PICTURES: Places = Places::new(2, spinning);

#[derive(Default)]
struct Seats {
    mask: u32,
    /// What is known of a letter: the disk it counts for, or `None` where there is no limit.
    disks: HashMap<u8, Option<u16>>,
    busy: HashMap<u16, usize>,
}

/// How many at once on each spinning disk.
pub struct Places {
    most: usize,
    ask: fn(&Path) -> Option<u16>,
    seats: Mutex<Option<Seats>>,
}

/// A place at a disk, given back when it is dropped.
pub struct Place(Option<(&'static Places, u16)>);

impl Drop for Place {
    fn drop(&mut self) {
        if let Some((places, disk)) = self.0.take()
            && let Some(busy) = places.seats.lock().get_or_insert_default().busy.get_mut(&disk)
        {
            *busy = busy.saturating_sub(1);
        }
    }
}

impl Places {
    const fn new(most: usize, ask: fn(&Path) -> Option<u16>) -> Places {
        Places { most, ask, seats: Mutex::new(None) }
    }

    /// Whether one more may start there. Only by what is known: a drive nobody asked about yet has room, so this never waits for a disk.
    pub fn has_room(&self, path: &Path) -> bool {
        let seats = self.seats.lock();
        let Some(s) = seats.as_ref() else { return true };
        let Some(disk) = letter_of(path).and_then(|l| s.disks.get(&l).copied().flatten()) else { return true };
        s.busy.get(&disk).copied().unwrap_or(0) < self.most
    }

    pub fn enter(&'static self, path: &Path) -> Place {
        let mut seats = self.seats.lock();
        let s = seats.get_or_insert_default();
        let Some(disk) = letter_of(path).and_then(|l| s.disks.get(&l).copied().flatten()) else { return Place(None) };
        *s.busy.entry(disk).or_insert(0) += 1;
        Place(Some((self, disk)))
    }

    /// A letter the tests say is on spinning disk `disk`.
    #[cfg(test)]
    pub fn pretend(&self, letter: u8, disk: u16) {
        let mut seats = self.seats.lock();
        let s = seats.get_or_insert_default();
        s.mask = crate::drives::drive_mask();
        s.disks.insert(letter, Some(disk));
    }

    /// Asks Windows what kind of disk it is, once per letter and again when a drive comes or goes. Off every lock: it may take a moment.
    pub fn learn(&self, path: &Path) {
        let Some(letter) = letter_of(path) else { return };
        let mask = crate::drives::drive_mask();
        {
            let mut seats = self.seats.lock();
            let s = seats.get_or_insert_default();
            if s.mask != mask {
                s.mask = mask;
                s.disks.clear();
            }
            if s.disks.contains_key(&letter) {
                return;
            }
        }
        let disk = (self.ask)(path);
        let mut seats = self.seats.lock();
        let s = seats.get_or_insert_default();
        if s.mask == mask {
            s.disks.insert(letter, disk);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use windows::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_WRITE, PAGE_READWRITE};

    const NOW: u64 = 1_800_000_000_000;

    /// The table of CORE.md section 7, by its offsets.
    fn table(lease: u64, disks: u64, flexible: u32) -> [u8; SIZE] {
        let mut b = [0u8; SIZE];
        b[0..4].copy_from_slice(b"NVTL");
        b[4..8].copy_from_slice(&1u32.to_le_bytes());
        b[8..12].copy_from_slice(&6u32.to_le_bytes());
        b[16..24].copy_from_slice(&lease.to_le_bytes());
        b[24..32].copy_from_slice(&disks.to_le_bytes());
        b[32..36].copy_from_slice(&flexible.to_le_bytes());
        b
    }

    fn name(what: &str) -> String {
        static N: AtomicU32 = AtomicU32::new(0);
        format!("nx-vital-test-{what}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
    }

    fn unix_now() -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
    }

    /// A watcher's shared memory of the test's own.
    struct Baton(Map);

    impl Baton {
        fn new(name: &str) -> Baton {
            let name = wide(name);
            unsafe {
                let handle = CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, SIZE as u32, PCWSTR(name.as_ptr())).unwrap();
                let view = MapViewOfFile(handle, FILE_MAP_WRITE | FILE_MAP_READ, 0, 0, SIZE);
                assert!(!view.Value.is_null());
                Baton(Map { handle, view })
            }
        }

        fn say(&self, b: [u8; SIZE]) {
            let words = unsafe { &*(self.0.view.Value as *const [AtomicU32; WORDS]) };
            for (i, w) in words.iter().enumerate() {
                w.store(u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()), Ordering::SeqCst);
            }
        }
    }

    /// A watcher's pipe of the test's own, and the lines it was sent.
    fn door() -> (String, mpsc::Receiver<Value>) {
        let door = format!(r"\\.\pipe\{}", name("door"));
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        assert!(crate::nx_pipe::serve_at(&door, Duration::from_secs(10), move |line, _| {
            let _ = tx.lock().send(serde_json::from_str(&line).unwrap());
            r#"{"ok":true,"data":{}}"#.into()
        }));
        (door, rx)
    }

    #[test]
    fn the_watchers_table_is_read_by_its_offsets_and_any_doubt_is_nothing_waits() {
        let good = table(NOW + 5_000, 0b10, 0);
        assert_eq!(decode(&good, NOW), Waits { disks: 0b10, all: false });
        assert!(decode(&good, NOW).on(Some(1)) && !decode(&good, NOW).on(Some(0)) && !decode(&good, NOW).on(None));
        assert!(decode(&table(NOW, 0, 2), NOW).on(None), "everything waits, also what has no disk");
        assert!(!decode(&table(NOW, 0, 1), NOW).on(Some(1)), "fewer at once is not waiting");
        assert!(!Waits { disks: u64::MAX, all: false }.on(Some(64)));
        let spoiled = |at: usize, v: u8| {
            let mut b = table(NOW + 5_000, u64::MAX, 2);
            b[at] = v;
            decode(&b, NOW)
        };
        for (at, v) in [(0, 0), (4, 2), (8, 7), (32, 3)] {
            assert_eq!(spoiled(at, v), Waits::default(), "byte {at}");
        }
        assert_eq!(decode(&table(NOW - 1, u64::MAX, 2), NOW), Waits::default(), "the watcher is gone");
        assert_eq!(decode(&[0; SIZE], NOW), Waits::default());
    }

    #[test]
    fn work_waits_while_its_disk_is_asked_to_and_goes_on_by_itself() {
        let n = name("baton");
        let baton = Baton::new(&n);
        let vital = Vital::new(&n, r"\\.\pipe\nx-vital-nobody");
        let run = |disk: Option<u8>, cancel: bool| {
            vital.next.store(0, Ordering::SeqCst);
            let (work, cancel) = (Work::on(Some(vital.clone()), "index", disk), AtomicBool::new(cancel));
            let started = Instant::now();
            std::thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| work.breathe(&cancel));
                }
            });
            (started.elapsed(), work.held.lock().0)
        };
        baton.say(table(unix_now() + 60_000, 0b10, 0));
        assert!(run(Some(0), false).0 < STEP, "another disk");
        assert!(run(Some(1), true).0 < STEP, "stopped");
        let clear = std::thread::scope(|s| {
            let waiting = s.spawn(|| run(Some(1), false));
            std::thread::sleep(Duration::from_millis(900));
            baton.say(table(unix_now() + 60_000, 0, 0));
            waiting.join().unwrap()
        });
        assert!(clear.0 >= Duration::from_millis(800) && clear.0 < Duration::from_secs(5), "{clear:?}");
        assert!(clear.1 <= clear.0, "four threads that wait together are counted once: {clear:?}");
        // The watcher dies while it asks: its word ends by itself.
        baton.say(table(unix_now() + 600, 0b10, 0));
        let gone = run(Some(1), false).0;
        assert!(gone >= Duration::from_millis(400) && gone < Duration::from_secs(5), "{gone:?}");
    }

    #[test]
    fn no_work_waits_for_ever() {
        let n = name("baton");
        let baton = Baton::new(&n);
        baton.say(table(unix_now() + 60_000, 0, 2));
        let vital = Vital::new(&n, r"\\.\pipe\nx-vital-nobody");
        let work = Work::on(Some(vital.clone()), "index", None);
        work.held.lock().0 = MOST_HELD - STEP;
        let started = Instant::now();
        work.breathe(&AtomicBool::new(false));
        assert!(started.elapsed() >= STEP && started.elapsed() < Duration::from_secs(5));
        let started = Instant::now();
        work.breathe(&AtomicBool::new(false));
        assert!(started.elapsed() < STEP, "its time is spent: it does not wait again");
        // A round without an end: its own rest, then at most so much more.
        let started = Instant::now();
        rest_on(Some(&vital), Duration::from_millis(100), Duration::from_millis(500), None, &AtomicBool::new(false));
        assert!(started.elapsed() >= Duration::from_millis(600) && started.elapsed() < Duration::from_secs(5));
        let started = Instant::now();
        rest_on(Some(&vital), Duration::from_secs(60), Duration::from_secs(60), None, &AtomicBool::new(true));
        assert!(started.elapsed() < STEP);
    }

    #[test]
    fn a_round_that_cost_more_rests_longer_within_a_second_and_five() {
        let ms = Duration::from_millis;
        assert_eq!([0, 10, 33, 100, 4_000].map(|took| between(ms(took))), [1_000, 1_000, 1_000, 3_000, 5_000].map(ms));
    }

    #[test]
    fn the_watcher_hears_of_work_in_order_and_of_the_slowest_of_each_kind_without_a_name() {
        let (door, heard) = door();
        let vital = Vital::with(&name("none"), &door, |p| letter_of(p).map(|l| l - b'C'));
        let next = || heard.recv_timeout(Duration::from_secs(10)).unwrap();
        drop(Work::on(Some(vital.clone()), "index", Some(3)));
        let (start, end) = (next(), next());
        assert_eq!(start, start_line(start["job"]["id"].as_str().unwrap(), Some(3)));
        assert_eq!(end, end_line(start["job"]["id"].as_str().unwrap()));
        // (the first goes at once; the rest while the thread rests, and comes as one)
        for (kind, path, ms) in [("first_row", r"C:\secret", 5), ("picture", r"C:\secret\a", 20), ("picture", r"C:\b", 900), ("picture", r"D:\c", 30), ("picture", r"C:\d", 40), ("picture", r"\\nas\e", 9_999)] {
            vital.tell.send(Tell::Acted { kind, path: path.into(), ms }).unwrap();
        }
        let mut lines = Vec::new();
        while let Ok(line) = heard.recv_timeout(Duration::from_secs(3)) {
            lines.push(line);
        }
        assert!(lines.contains(&acted_line("first_row", 0, 5)) && lines.contains(&acted_line("picture", 0, 900)) && lines.contains(&acted_line("picture", 1, 30)));
        assert!(lines.iter().all(|l| l["ms"] != 9_999), "no disk of this PC, nothing to say");
        assert!(lines.iter().all(|l| !l.to_string().contains("secret")));
    }

    /// The same text is read by the watcher's own test, `the_explorers_lines_are_understood` (Nitro's desktop/vital/src/door/tests.rs).
    #[test]
    fn the_lines_are_the_ones_the_watcher_tests() {
        // (the order of the fields is serde's and changes with what else is built; the watcher does not read it)
        let same = |line: serde_json::Value, text: &str| assert_eq!(line, serde_json::from_str::<serde_json::Value>(text).unwrap());
        same(acted_line("first_row", 1, 840), r#"{"disk":1,"kind":"first_row","ms":840,"op":"signal"}"#);
        same(end_line("index-1"), r#"{"id":"index-1","op":"job_end"}"#);
        same(
            start_line("index-1", Some(1)),
            r#"{"job":{"can":{"cancel":false,"pause":true,"slow":false},"class":"flexible","disk":1,"id":"index-1","owner":"explorer","resume_ms":0,"safe_point_ms":500,"started":0},"op":"job_start"}"#,
        );
    }

    #[test]
    fn a_test_never_speaks_to_his_watcher() {
        assert!(vital().is_none());
    }

    #[test]
    fn the_system_drive_has_a_number_and_a_share_has_none() {
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let n = disk_number(Path::new(&format!(r"{sys}\Windows")));
        assert!(n.is_some());
        assert_eq!(disk_number(Path::new(&format!(r"\\?\{}\x", sys.to_lowercase()))), n);
        assert_eq!(disk_key(Path::new(&sys)), n.map(u16::from));
        assert_eq!(disk_number(Path::new(r"\\server\share\x")), None);
        assert_eq!(disk_key(Path::new(r"\\server\share\x")), None);
    }

    #[test]
    fn a_spinning_disk_has_two_places_for_all_its_drives_and_the_others_have_no_limit() {
        // D and E are one spinning disk, F another, C an SSD.
        static AT: Places = Places::new(2, |p| match letter_of(p) {
            Some(b'D' | b'E') => Some(1),
            Some(b'F') => Some(2),
            _ => None,
        });
        let p = Path::new;
        assert!(AT.has_room(p(r"D:\a.jpg")) && AT.enter(p(r"D:\a.jpg")).0.is_none(), "nobody asked yet: no limit, and no waiting for the disk");
        for letter in ["C:", "D:", "E:", "F:"] {
            AT.learn(p(letter));
        }
        let (one, two) = (AT.enter(p(r"D:\a.jpg")), AT.enter(p(r"e:\b.jpg")));
        assert!(one.0.is_some() && two.0.is_some());
        assert!(!AT.has_room(p(r"D:\c.jpg")) && !AT.has_room(p(r"\\?\E:\c.jpg")));
        assert!(AT.has_room(p(r"F:\c.jpg")) && AT.has_room(p(r"C:\c.jpg")) && AT.has_room(p(r"\\nas\c.jpg")));
        drop(one);
        assert!(AT.has_room(p(r"E:\c.jpg")));
        drop(two);
    }

    /// By hand, with `NITRO_EXPLORER_VITAL` naming a watcher of the test's own and `NX_WALK` a folder: a real walk, told and held.
    #[test]
    #[ignore = "needs a watcher of its own, by name"]
    fn a_real_walk_asks_another_watcher() {
        let root = std::env::var("NX_WALK").unwrap();
        assert!(vital().is_some());
        let started = Instant::now();
        let index = crate::nameindex::Index::build_counting(Path::new(&root), &AtomicBool::new(false), &Default::default());
        println!("{} names in {} ms", index.len(), started.elapsed().as_millis());
        acted("first_row", Path::new(&root), Duration::from_millis(840));
        std::thread::sleep(Duration::from_secs(2));
    }

    /// By hand, on a PC where Nitro runs: `cargo test -p rf-win --lib his_watcher_answers -- --ignored --nocapture`. Only looks.
    #[test]
    #[ignore = "needs Nitro's watcher running; only reads its state"]
    fn his_watcher_answers() {
        let state = call(&format!(r"\\.\pipe\nitro-vital-{}", crate::single_instance::session_id()), &json!({"op": "state"})).unwrap();
        assert_eq!(state["ok"], true);
        let map = Map::open(&wide(r"Local\NitroVitalBaton.v1")).unwrap();
        let b = map.read().unwrap();
        println!("stance {}, waits {:?}, lease left {} ms", state["data"]["stance"], decode(&b, unix_now()), u64::from_le_bytes(b[16..24].try_into().unwrap()) as i64 - unix_now() as i64);
        assert_eq!(&b[0..4], b"NVTL");
    }
}
