//! A folder read in one pass, with every file's id and without a question per file; one thing read the same way; and what the door
//! says of each.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::time::Instant;

use rf_core::format::filetime_to_unix_ms;
use rf_core::{Entry, EntryKind, attrs};
use rf_win::ListError;
use rf_win::wide::long_path;
use serde::Serialize;
use windows::Win32::Foundation::{ERROR_NO_MORE_FILES, HANDLE, UNICODE_STRING};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_EXTD_DIR_INFO, FILE_ID_INFO, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo, FileIdInfo, GetFileInformationByHandleEx, OPEN_EXISTING,
};
use windows::core::{PCWSTR, PWSTR};

use crate::kind::Kind;
use crate::{Code, Fail, fail};

#[link(name = "ntdll")]
unsafe extern "system" {
    fn RtlSetThreadPlaceholderCompatibilityMode(mode: i8) -> i8;
    fn NtQueryDirectoryFile(
        file: HANDLE, event: HANDLE, apc: *const core::ffi::c_void, apc_context: *const core::ffi::c_void, status: *mut [usize; 2],
        out: *mut core::ffi::c_void, length: u32, class: i32, single: u8, name: *const UNICODE_STRING, restart: u8,
    ) -> i32;
}

/// Cloud files are shown to this thread as they are, with their marks (Windows hides them from a program that does not ask). For the
/// rest of the thread's life: the door's threads live for one look.
pub fn see_placeholders() {
    const PHCM_EXPOSE_PLACEHOLDERS: i8 = 2;
    // SAFETY: takes and returns a mode by value, for the calling thread only
    unsafe { RtlSetThreadPlaceholderCompatibilityMode(PHCM_EXPOSE_PLACEHOLDERS) };
}

/// The path of a request, on a disk or a server that is there.
pub fn resolve(path: &str) -> Result<PathBuf, Fail> {
    let path = absolute(path)?;
    // (a share whose server is asleep is said in two seconds, not after Windows' own twenty)
    if server(&path).is_some_and(|s| !rf_win::netprobe::answers(&s)) {
        return Err(fail(Code::Offline, format!("The server does not answer: {}", path.display())));
    }
    Ok(path)
}

/// The server that a path needs awake, if any.
pub fn server(path: &Path) -> Option<String> {
    rf_win::localized::is_network(path).then(|| rf_win::netprobe::server_of(path)).flatten()
}

/// A path as it is written: absolute, on a drive or a share, naming a thing and not a pattern, a stream or a device.
pub fn absolute(path: &str) -> Result<PathBuf, Fail> {
    let bad = |why: &str| Err(fail(Code::BadRequest, format!("{why}: {path}")));
    let mut text = path.replace('/', "\\");
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        text = format!(r"\\{rest}");
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        text = rest.to_string();
    }
    let bytes = text.as_bytes();
    let drive = bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b":\\";
    let share = text.starts_with(r"\\") && !text.starts_with(r"\\.") && !text.starts_with(r"\\?");
    if !drive && !share {
        return bad("Path must be absolute");
    }
    if text.char_indices().any(|(i, c)| c.is_control() || r#"*?"<>|"#.contains(c) || (c == ':' && !(drive && i == 1))) {
        return bad("Path must name one file or folder");
    }
    if text.split('\\').any(|part| part == "." || part == "..") || text.get(2..).is_some_and(|rest| rest.contains(r"\\")) {
        text = std::path::absolute(&text).map_err(|e| fail(Code::BadRequest, format!("Invalid path: {e}")))?.to_string_lossy().into_owned();
    }
    // (`\\server\pipe\name` is another program's door, not a folder)
    if share && text[2..].split('\\').nth(1).is_some_and(|name| ["pipe", "mailslot"].iter().any(|n| name.eq_ignore_ascii_case(n))) {
        return bad("Path must name one file or folder");
    }
    if text.len() > 3 {
        text.truncate(text.trim_end_matches('\\').len());
    }
    Ok(PathBuf::from(text))
}

/// What a Windows error means to the one who asked for `path`.
fn refusal(path: &Path, code: u32) -> Fail {
    let path = path.display();
    match code {
        2 | 3 => fail(Code::Gone, format!("There is nothing at {path}")),
        5 | 1326 => fail(Code::Denied, format!("Windows does not let this user read {path}")),
        21 | 53 | 55 | 59 | 64 | 67 | 121 | 1112 | 1167 | 1222 | 1231 => fail(Code::Offline, format!("The disk or the server is not ready: {path}")),
        n => fail(Code::Denied, format!("Windows could not read {path} (error {n})")),
    }
}

fn io_refusal(path: &Path, e: &std::io::Error) -> Fail {
    refusal(path, e.raw_os_error().unwrap_or(0) as u32)
}

/// The attributes of `path`, asked without opening its contents.
pub fn metadata(path: &Path) -> Result<std::fs::Metadata, Fail> {
    std::fs::symlink_metadata(path).map_err(|e| io_refusal(path, &e))
}

/// `path` when it is a folder (or a link to one).
pub fn folder(path: &str) -> Result<PathBuf, Fail> {
    let path = resolve(path)?;
    if metadata(&path)?.file_attributes() & attrs::DIRECTORY == 0 {
        return Err(fail(Code::BadRequest, format!("Not a folder: {}", path.display())));
    }
    Ok(path)
}

/// A thing as its folder's listing knows it.
#[derive(Clone, Debug)]
pub struct Row {
    pub entry: Entry,
    /// Windows' file id, 0 when the disk gives none.
    pub id: u128,
    pub accessed_ms: i64,
}

impl Row {
    /// Changes when the thing does; the time of its last reading does not count.
    pub fn hash(&self) -> u64 {
        let (mut h, e) = (DefaultHasher::new(), &self.entry);
        (&*e.name, e.size, e.modified_ms, e.attrs, self.id).hash(&mut h);
        h.finish()
    }
}

#[derive(Debug, Default)]
pub struct Listing {
    pub rows: Vec<Row>,
    /// The serial number of the volume, the first half of an id.
    pub volume: u64,
    /// The time ran out before the end.
    pub cut: bool,
}

impl Listing {
    /// Changes when the folder's contents do, in whatever order the disk gave them. `None` when they were not all read.
    pub fn rev(&self) -> Option<u64> {
        (!self.cut).then(|| self.rows.iter().fold(self.rows.len() as u64, |sum, row| sum.wrapping_add(row.hash())))
    }
}

pub fn rev_text(rev: u64) -> String {
    format!("{rev:016x}")
}

/// An item of the contract.
#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub path: String,
    pub name: String,
    pub kind: Kind,
    pub dir: bool,
    pub ext: String,
    pub size: Option<u64>,
    pub modified: Option<i64>,
    pub hidden: bool,
    pub link: bool,
    pub online_only: bool,
    pub id: Option<String>,
}

/// A time of the disk, `None` when it keeps none.
pub fn time(ms: i64) -> Option<i64> {
    (ms != 0).then_some(ms)
}

impl Item {
    /// `path`: the thing's own.
    pub fn new(path: &Path, row: &Row, volume: u64) -> Self {
        let e = &row.entry;
        Item {
            path: path.to_string_lossy().into_owned(),
            name: e.name.to_string(),
            kind: Kind::of(e.is_dir(), &e.ext),
            dir: e.is_dir(),
            ext: e.ext.to_string(),
            size: (!e.is_dir()).then_some(e.size),
            modified: time(e.modified_ms),
            hidden: e.is_hidden(),
            link: e.link,
            online_only: e.is_cloud_placeholder(),
            id: (row.id != 0 && row.id != u128::MAX && volume != 0).then(|| format!("{volume:x}-{:x}", row.id)),
        }
    }
}

/// The folder open for listing only, shared with everybody; and its volume's serial number (0 when it has none).
fn open(dir: &Path) -> Result<(OwnedHandle, u64), Fail> {
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let name = long_path(dir);
    // SAFETY: `name` ends in NUL and outlives the call; the handle is owned from here on
    let handle = unsafe {
        let h = CreateFileW(PCWSTR(name.as_ptr()), FILE_LIST_DIRECTORY.0, share, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None)
            .map_err(|e| refusal(dir, (e.code().0 & 0xFFFF) as u32))?;
        OwnedHandle::from_raw_handle(h.0)
    };
    let mut info = FILE_ID_INFO::default();
    // SAFETY: the buffer is the structure this class fills
    let known = unsafe {
        GetFileInformationByHandleEx(HANDLE(handle.as_raw_handle()), FileIdInfo, (&raw mut info).cast(), size_of::<FILE_ID_INFO>() as u32)
    };
    Ok((handle, if known.is_ok() { info.VolumeSerialNumber } else { 0 }))
}

/// 64 KB, in words: the records hold 8-byte fields. A bigger one is refused by some servers.
const BUFFER: usize = 8 * 1024;
const LINK_TAGS: [u32; 2] = [0xA000_0003, 0xA000_000C]; // a junction or mount point, a symbolic link

/// The records of a buffer Windows has filled.
fn records(buffer: &[u64], rows: &mut Vec<Row>) {
    let (base, bytes) = (buffer.as_ptr().cast::<u8>(), size_of_val(buffer));
    let mut at = 0;
    while at + size_of::<FILE_ID_EXTD_DIR_INFO>() <= bytes {
        // SAFETY: a whole record starts at `at` (checked above), aligned to 8 as Windows lays them; its name is held to the buffer's end
        let (info, name) = unsafe {
            let info = base.add(at).cast::<FILE_ID_EXTD_DIR_INFO>();
            let name = (&raw const (*info).FileName).cast::<u16>();
            let room = (bytes - (name.cast::<u8>().offset_from(base) as usize)) / 2;
            (&*info, std::slice::from_raw_parts(name, ((*info).FileNameLength as usize / 2).min(room)))
        };
        let name = String::from_utf16_lossy(name);
        if name != "." && name != ".." {
            let a = info.FileAttributes;
            let kind = if a & attrs::DIRECTORY != 0 { EntryKind::Dir } else { EntryKind::File };
            let ms = |ticks: i64| filetime_to_unix_ms(ticks.max(0) as u64);
            let size = if kind == EntryKind::Dir { 0 } else { info.EndOfFile.max(0) as u64 };
            let mut entry = Entry::new(&name, kind, size, ms(info.LastWriteTime), ms(info.CreationTime), a);
            entry.link = a & attrs::REPARSE_POINT != 0 && LINK_TAGS.contains(&info.ReparsePointTag);
            rows.push(Row { entry, id: u128::from_le_bytes(info.FileId.Identifier), accessed_ms: ms(info.LastAccessTime) });
        }
        if info.NextEntryOffset == 0 {
            break;
        }
        at += info.NextEntryOffset as usize;
    }
}

/// Everything in `dir`, hidden things too, or what could be read by `until`.
pub fn list(dir: &Path, until: Instant) -> Result<Listing, Fail> {
    let opened = open(dir);
    if let Ok((handle, volume)) = &opened {
        let mut out = Listing { volume: *volume, ..Default::default() };
        let mut buffer = vec![0u64; BUFFER];
        let mut class = FileIdExtdDirectoryRestartInfo;
        loop {
            // SAFETY: the buffer is as long as said, and Windows writes whole records into it
            match unsafe {
                GetFileInformationByHandleEx(HANDLE(handle.as_raw_handle()), class, buffer.as_mut_ptr().cast(), (BUFFER * 8) as u32)
            } {
                Ok(()) => (),
                // (a failure of the first call means that this disk does not know the question)
                Err(_) if class == FileIdExtdDirectoryRestartInfo => break,
                Err(e) if e.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(out),
                // (a disk pulled out midway: half a folder is not given as the folder)
                Err(e) => return Err(refusal(dir, e.code().0 as u32 & 0xFFFF)),
            }
            class = FileIdExtdDirectoryInfo;
            records(&buffer, &mut out.rows);
            if Instant::now() >= until {
                out.cut = true;
                return Ok(out);
            }
        }
    }
    // A disk without ids (FAT, some servers), or an old junction that may not be listed through itself: the Explorer's own way.
    let mut out = Listing::default();
    let read = rf_win::list_dir(dir, 512, &|| Instant::now() >= until, &mut |entries| {
        out.rows.extend(entries.into_iter().map(|entry| Row { entry, id: 0, accessed_ms: 0 }));
    });
    match read {
        Ok(_) => Ok(out),
        Err(ListError::Cancelled) => {
            out.cut = true;
            Ok(out)
        }
        Err(e) => Err(opened.err().unwrap_or_else(|| listing_refusal(dir, &e))),
    }
}

fn listing_refusal(path: &Path, e: &ListError) -> Fail {
    refusal(path, match e {
        ListError::NotFound => 3,
        ListError::AccessDenied => 5,
        ListError::NotReady | ListError::NoMedia => 21,
        ListError::NetworkPath | ListError::ServerSilent => 53,
        ListError::Os(n) => *n,
        ListError::InvalidName | ListError::Cancelled => 123,
    })
}

/// One thing, read from its folder's listing: it is not opened itself.
pub fn one(path: &Path) -> Result<(Row, u64), Fail> {
    const FILE_ID_EXTD_DIRECTORY_INFORMATION: i32 = 60;
    const NO_SUCH_FILE: i32 = 0xC000_000F_u32 as i32;
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        // a drive or a share: no folder lists it
        let m = metadata(path)?;
        let ms = |ticks| filetime_to_unix_ms(ticks);
        let entry = Entry::new(&path.to_string_lossy(), EntryKind::Dir, 0, ms(m.last_write_time()), ms(m.creation_time()), attrs::DIRECTORY);
        return Ok((Row { entry, id: 0, accessed_ms: ms(m.last_access_time()) }, 0));
    };
    let (handle, volume) = open(dir)?;
    let mut wide: Vec<u16> = name.encode_wide().collect();
    let bytes = (wide.len() * 2) as u16;
    let wanted = UNICODE_STRING { Length: bytes, MaximumLength: bytes, Buffer: PWSTR(wide.as_mut_ptr()) };
    let (mut buffer, mut status) = (vec![0u64; 256], [0usize; 2]);
    // SAFETY: the handle is synchronous (opened without FILE_FLAG_OVERLAPPED), so the buffers are done with when the call returns
    let answer = unsafe {
        NtQueryDirectoryFile(HANDLE(handle.as_raw_handle()), HANDLE::default(), std::ptr::null(), std::ptr::null(), &mut status,
            buffer.as_mut_ptr().cast(), (buffer.len() * 8) as u32, FILE_ID_EXTD_DIRECTORY_INFORMATION, 1, &wanted, 1)
    };
    let mut rows = Vec::new();
    match answer {
        0 => records(&buffer, &mut rows),
        NO_SUCH_FILE => {}
        _ => match rf_win::stat_entry(dir, &name.to_string_lossy()) {
            Ok(entry) => rows.extend(entry.map(|entry| Row { entry, id: 0, accessed_ms: 0 })),
            Err(e) => return Err(listing_refusal(path, &e)),
        },
    }
    rows.pop().map(|row| (row, volume)).ok_or_else(|| refusal(path, 2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, ask, code, door, far, set_attributes};
    use serde_json::json;

    #[test]
    fn paths_are_made_plain_before_anything_is_asked() {
        for (asked, plain) in [
            (r"C:\Users\", r"C:\Users"), (r"C:\", r"C:\"), ("C:/a/b", r"C:\a\b"), (r"\\?\C:\a", r"C:\a"), (r"C:\a\..\b\.\c", r"C:\b\c"),
            (r"C:\a\name.", r"C:\a\name."), (r"C:\\", r"C:\"), (r"C:\a\\b\\", r"C:\a\b"),
        ] {
            assert_eq!(resolve(asked).unwrap(), Path::new(plain), "{asked}");
        }
        for bad in ["", "a", r"C:a", r"\a", r"\\.\pipe\x", r"\\?\GLOBALROOT\x", "::{20D04FE0}", "http://a/b", "C:\\a\0b", r"C:\a:b"] {
            assert_eq!(resolve(bad).unwrap_err().code, Code::BadRequest, "{bad:?}");
        }
    }

    #[test]
    fn one_thing_is_told_as_its_folder_tells_it() {
        let folder = Folder::new();
        folder.file("a [1] ñ 🎬.mp4", b"123");
        folder.dir("sub");
        let all = list(&folder.path, far()).unwrap();
        assert_eq!(all.rows.len(), 2);
        for row in &all.rows {
            let path = folder.path.join(&*row.entry.name);
            let (alone, volume) = one(&path).unwrap();
            let (a, b) = (Item::new(&path, &alone, volume), Item::new(&path, row, all.volume));
            assert_eq!(serde_json::to_value(&a).unwrap(), serde_json::to_value(&b).unwrap());
            assert!(a.id.is_some(), "NTFS gives ids");
            assert_eq!(alone.hash(), row.hash());
        }
        assert_eq!(one(&folder.path.join("none")).unwrap_err().code, Code::Gone);
        assert_eq!(one(&folder.path.join("no").join("none")).unwrap_err().code, Code::Gone);
        assert!(one(Path::new(r"C:\")).unwrap().0.entry.is_dir());
    }

    #[test]
    fn a_renamed_file_keeps_its_id_and_the_folder_gets_another_rev() {
        let folder = Folder::new();
        folder.file("before.txt", b"x");
        let before = list(&folder.path, far()).unwrap();
        assert_eq!(list(&folder.path, far()).unwrap().rev(), before.rev());
        std::fs::rename(folder.path.join("before.txt"), folder.path.join("after.txt")).unwrap();
        let after = list(&folder.path, far()).unwrap();
        assert_eq!((after.rows[0].id, &*after.rows[0].entry.name), (before.rows[0].id, "after.txt"));
        assert_ne!(after.rev(), before.rev());
    }

    #[test]
    fn hidden_things_and_links_are_marked() {
        let folder = Folder::new();
        folder.file("seen.txt", b"");
        set_attributes(&folder.file("unseen.txt", b""), attrs::HIDDEN);
        let target = folder.dir("target");
        let link = folder.path.join("link");
        // (a junction: a symbolic link asks for a right that a plain user does not have)
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&target).output().unwrap();
        assert!(made.status.success());
        let door = door();
        let items = ask(&door, json!({"cmd": "inside", "path": folder.path, "hidden": true}))["items"].clone();
        let seen: Vec<_> = items.as_array().unwrap().iter().map(|i| (i["name"].as_str().unwrap(), i["hidden"] == true, i["link"] == true)).collect();
        assert_eq!(seen, [("link", false, true), ("target", false, false), ("seen.txt", false, false), ("unseen.txt", true, false)]);
        let shown = ask(&door, json!({"cmd": "inside", "path": folder.path}));
        assert_eq!((shown["total"].clone(), shown["items"].as_array().unwrap().len()), (json!(3), 3));
        std::fs::remove_dir(link).unwrap();
    }

    #[test]
    fn a_folder_that_cannot_be_listed_says_why() {
        let folder = Folder::new();
        let file = folder.file("file.txt", b"");
        let locked = folder.dir("locked");
        let user = std::env::var("USERNAME").unwrap();
        let icacls = |args: &[&str]| assert!(std::process::Command::new("icacls").arg(&locked).args(args).output().unwrap().status.success());
        icacls(&["/deny", &format!("{user}:(RD)")]);
        let door = door();
        let answers: Vec<_> = [folder.path.join("gone"), locked.clone(), file].iter().map(|path| {
            ["look", "inside"].map(|cmd| code(&ask(&door, json!({"cmd": cmd, "path": path}))).to_string())
        }).collect();
        icacls(&["/remove:d", &user]);
        assert_eq!(answers, [["gone", "gone"], ["denied", "denied"], ["bad_request", "bad_request"]]);
    }

    #[test]
    fn long_paths_accents_and_emoji() {
        let folder = Folder::new();
        let deep = (0..6).fold(folder.path.clone(), |p, i| p.join(format!("{i} carpeta con un nombre muy largo, año de canción 🎵")));
        std::fs::create_dir_all(&deep).unwrap();
        let name = "informe final ñandú 日本語 👩‍🚀.png";
        std::fs::write(deep.join(name), crate::testing::png(8, 8, 255)).unwrap();
        assert!(deep.join(name).to_string_lossy().encode_utf16().count() > 260);
        let door = door();
        let look = ask(&door, json!({"cmd": "look", "path": deep}));
        let item = &look["items"][0];
        assert_eq!((item["name"].as_str(), item["kind"].as_str()), (Some(name), Some("image")), "{look}");
        let details = ask(&door, json!({"cmd": "details", "path": item["path"]}));
        assert_eq!((&details["id"], &details["name"]), (&item["id"], &item["name"]), "{details}");
        // the picture is asked of Windows' shell: it may have none so deep, and says so
        let picture = ask(&door, json!({"cmd": "picture", "path": item["path"], "px": 96}));
        assert_eq!(picture["ok"], true, "{picture}");
        let token = ask(&door, json!({"cmd": "changes", "paths": [deep]}));
        assert_eq!(token["ok"], true, "{token}");
    }
}
