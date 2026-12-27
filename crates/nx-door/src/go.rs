//! nx: `go` (Nitro's `product/flow/explorer/LIVE.md` 1.1): what a text typed in the address means, read as Windows and the Explorer's own
//! address field read it (`rf_core::addrcmd`, `rf_win::runcmd`): a place, an address of Windows, a program, or only a name. It starts
//! nothing. `run` reads its text here again, so that it can start only what this file answers.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use parking_lot::Mutex;
use rf_core::addrcmd;
use rf_core::entry::fold_search;
use rf_core::sort::natural_cmp;
use rf_win::KnownFolder;
use rf_win::runcmd::{self, Found};
use serde::Serialize;
use serde_json::{Value, json};

use crate::item::{self, Item, Row};
use crate::{Answer, Code, Fail, Sources};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum How {
    Path,
    Address,
    Command,
    Name,
}

/// What a text means.
#[derive(Clone, Debug)]
pub(crate) struct Read {
    pub how: How,
    pub item: Option<Item>,
    pub address: Option<String>,
    pub title: Option<String>,
    pub ends: Vec<Item>,
    pub slow: bool,
    /// The program of a command.
    pub found: Option<Found>,
}

impl Read {
    fn new(how: How) -> Self {
        Read { how, item: None, address: None, title: None, ends: Vec::new(), slow: false, found: None }
    }

    fn address(address: String, title: String) -> Self {
        Read { address: Some(address), title: Some(title), ..Read::new(How::Address) }
    }

    pub fn json(&self) -> Value {
        json!({"how": self.how, "item": self.item, "address": self.address, "title": self.title, "ends": self.ends, "slow": self.slow})
    }
}

/// What is known so far, for the client whose disk did not answer in time.
#[derive(Clone, Debug, Default)]
pub(crate) struct SoFar(Arc<Mutex<Option<Read>>>);

impl SoFar {
    fn is(&self, read: &Read) {
        *self.0.lock() = Some(Read { slow: true, ..read.clone() });
    }

    /// The time is over: what there is, marked slow.
    pub fn instead_of(&self, answer: Answer) -> Answer {
        match answer {
            Err(Fail { code: Code::Slow, .. }) => Ok(self.0.lock().clone().unwrap_or_else(|| Read { slow: true, ..Read::new(How::Name) }).json()),
            answer => answer,
        }
    }
}

/// The folder of the request.
pub(crate) fn inside(asked: Option<&str>) -> Result<Option<PathBuf>, Fail> {
    asked.map(item::absolute).transpose()
}

pub(crate) struct Reader<'a> {
    pub sources: &'a dyn Sources,
    pub inside: Option<PathBuf>,
    pub count: usize,
    pub until: Instant,
    pub so_far: SoFar,
}

/// The longest path Windows takes.
const LONGEST: usize = 32_767;

impl Reader<'_> {
    pub fn read(&self, text: &str) -> Read {
        let typed = text.trim();
        let bare = unquoted(typed);
        if bare.is_empty() || typed.len() > LONGEST || typed.chars().any(char::is_control) {
            return Read::new(How::Name);
        }
        if let Some(path) = file_address(bare) {
            return self.place(&path, true, None);
        }
        if bare.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("shell:")) || bare.starts_with("::{") {
            return self.shell(bare);
        }
        if let Some(read) = scheme(bare) {
            return read;
        }
        if addrcmd::is_name_pattern(bare) {
            return Read::new(How::Name);
        }
        let (path, as_typed) = self.expanded(bare);
        if addrcmd::is_absolute(&path) || path.starts_with(r"\\") {
            return self.place(&path, as_typed, Some(typed));
        }
        if dotted(&path) {
            // (`..` and `.\x` say where they start from: with no folder open there is no such place)
            return match &self.inside {
                Some(dir) => self.place(&joined(dir, &path), as_typed && !path.ends_with('.'), Some(typed)),
                None => Read::new(How::Name),
            };
        }
        self.name(&path, typed)
    }

    /// `~`, `%NAME%`, an alias of the Explorer's, a rooted path and a drive alone, as the Explorer's own field reads them. And whether the
    /// last name of it is still the one he typed: only that one can be half written.
    fn expanded(&self, text: &str) -> (String, bool) {
        let var = |name: &str| std::env::var(name).ok();
        let mut s = if let Some(place) = text.starts_with('@').then(|| self.sources.alias(text)).flatten() {
            place
        } else if let Some(home) = addrcmd::expand_home(text, &var("USERPROFILE").unwrap_or_default()) {
            home
        } else {
            addrcmd::expand_vars(text, &var)
        };
        let drive = self.inside.as_deref().and_then(Path::to_str).and_then(|d| d.get(..2)).filter(|d| d.ends_with(':')).map(str::to_owned);
        s = addrcmd::root_on_home_drive(&s.replacen('/', "\\", usize::from(s.starts_with('/') && !s.starts_with("//"))), &drive.or_else(|| var("HOMEDRIVE")).unwrap_or_default());
        let b = s.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && !matches!(b.get(2), Some(b'\\' | b'/')) {
            s.insert(2, '\\');
        }
        let last = |t: &str| t.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
        let as_typed = last(&s) == last(text);
        (addrcmd::tidy_typed_path(&s), as_typed)
    }

    /// `path`, there or half written. `as_typed`: his last word is its last name, so its brothers can complete it; otherwise (`~`, `..`,
    /// `descargas`) what completes it is what is inside, as after a separator. `line`: the text, when a missing path may be a program's
    /// full path with something after it.
    fn place(&self, path: &str, as_typed: bool, line: Option<&str>) -> Read {
        let open = path.ends_with(['\\', '/']);
        let Ok(path) = item::absolute(path) else {
            return line.and_then(|l| self.command(l, true)).unwrap_or_else(|| Read::new(How::Name));
        };
        let mut read = Read::new(How::Path);
        self.so_far.is(&read);
        if item::server(&path).is_some_and(|s| !rf_win::netprobe::answers(&s)) {
            read.slow = true;
            return read;
        }
        let path = as_on_disk(path);
        read.item = item::one(&path).ok().map(|(row, volume)| Item::new(&path, &row, volume));
        if read.item.is_none()
            && let Some(command) = line.and_then(|l| self.command(l, true))
        {
            return command;
        }
        self.so_far.is(&read);
        let into = read.item.as_ref().is_some_and(|i| i.dir) && (open || !as_typed || path.parent().is_none());
        read.ends = match (into, last_name(&path)) {
            (true, _) => self.ends(&path, None, &mut read.slow),
            (false, Some((dir, last))) if !open => {
                let ends = self.ends(&dir, Some(&last), &mut read.slow);
                ends.into_iter().filter(|e| read.item.as_ref().is_none_or(|i| i.path != e.path)).collect()
            }
            _ => Vec::new(),
        };
        read.ends.truncate(self.count);
        read
    }

    /// What is in `dir`, folders first; with a `part`, only the names that begin with it and then those that hold it.
    fn ends(&self, dir: &Path, part: Option<&str>, slow: &mut bool) -> Vec<Item> {
        let Ok(item::Listing { rows, volume, cut }) = item::list(dir, self.until) else { return Vec::new() };
        *slow |= cut;
        let part = part.map(fold_search);
        let mut found: Vec<(u8, bool, bool, Row)> = rows.into_iter().filter_map(|row| {
            let hidden = row.entry.is_hidden();
            let rank = match &part {
                None => 0,
                Some(part) => {
                    let name = fold_search(&row.entry.name);
                    // (a hidden thing is told only to one who begins to write its name)
                    if name.starts_with(part.as_str()) { return Some((0, hidden, !row.entry.is_dir(), row)) }
                    if !name.contains(part.as_str()) { return None }
                    1
                }
            };
            (!hidden).then(|| (rank, false, !row.entry.is_dir(), row))
        }).collect();
        found.sort_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)).then_with(|| natural_cmp(&a.3.entry.name, &b.3.entry.name)));
        // (one more than asked: the thing itself may be among them)
        found.into_iter().take(self.count + 1).map(|(_, _, _, row)| Item::new(&dir.join(&*row.entry.name), &row, volume)).collect()
    }

    /// A name with no place before it: in the open folder, one of Windows' own folders, a program, or half a name.
    fn name(&self, text: &str, typed: &str) -> Read {
        let here = self.inside.as_ref().map(|dir| joined(dir, text));
        if let Some(path) = &here
            && let Ok(path) = item::absolute(path)
            && item::server(&path).is_none_or(|s| rf_win::netprobe::answers(&s))
            && item::one(&path).is_ok()
        {
            return self.place(here.as_deref().unwrap_or_default(), true, None);
        }
        let (first, rest) = text.split_once(['\\', '/']).map_or((text, None), |(a, b)| (a, Some(b)));
        match place_named(first) {
            Some(Place::At(dir)) => {
                let dir = dir.to_string_lossy();
                return match rest {
                    Some(rest) => self.place(&format!("{}\\{rest}", dir.trim_end_matches('\\')), true, None),
                    None => self.place(&dir, false, None),
                };
            }
            Some(Place::Address(address, title)) if rest.is_none() => return Read::address(address.into(), title.into()),
            _ => (),
        }
        if let Some(read) = web(text) {
            return read;
        }
        let mut read = self.command(typed, rest.is_some()).unwrap_or_else(|| Read::new(How::Name));
        // (what begins with the name completes it, also when it is a program's)
        if let Some(here) = here.filter(|_| !text.contains('"')) {
            let half = self.place(&here, true, None);
            read.slow |= half.slow;
            read.ends = half.ends;
        }
        if rest.is_none() {
            let begins = |e: &Item| fold_search(&e.name).starts_with(&fold_search(text));
            let at = read.ends.iter().take_while(|e| begins(e)).count();
            let more: Vec<Item> = places_beginning(text).into_iter().filter(|p| read.ends.iter().all(|e| Path::new(&e.path) != p))
                .filter_map(|p| item::one(&p).ok().map(|(row, volume)| Item::new(&p, &row, volume))).collect();
            read.ends.splice(at..at, more);
            read.ends.truncate(self.count);
        }
        if read.how == How::Name && !read.ends.is_empty() {
            read.how = How::Path;
        }
        read
    }

    /// A program the Run box would find. `more`: only with something after it (the text alone is a path, and is told as one).
    fn command(&self, line: &str, more: bool) -> Option<Read> {
        let mut readings = addrcmd::split_command(line);
        readings.retain(|r| !more || !r.args.is_empty());
        // (a folder whose server sleeps is not where a program is looked for)
        let dir = self.inside.as_deref().filter(|d| item::server(d).is_none_or(|s| rf_win::netprobe::answers(&s)));
        let found = runcmd::find(&readings, &work_dir(dir)).or_else(|| console(&readings))?;
        let title = found.exe.file_name().map(|n| n.to_string_lossy().into_owned());
        Some(Read { address: Some(line.to_owned()), title, found: Some(found), ..Read::new(How::Command) })
    }

    /// `shell:startup`, `shell:RecycleBinFolder`, `::{guid}`: a folder of the disk is a place, any other is an address.
    fn shell(&self, text: &str) -> Read {
        if let Some(path) = rf_win::shell::resolve_shell_path(text.trim_end_matches('\\')) {
            let end = if text.ends_with('\\') { "\\" } else { "" };
            return self.place(&format!("{}{end}", path.display()), false, None);
        }
        if let Some((folder, rest)) = text.split_once('\\')
            && let Some(path) = rf_win::shell::resolve_shell_path(folder)
        {
            return self.place(&format!("{}\\{rest}", path.display()), true, None);
        }
        rf_win::shellfolder::display_name(text).map_or_else(|| Read::new(How::Name), |title| Read::address(text.to_owned(), title))
    }
}

/// The folder a program starts in: the open one, or his own.
pub(crate) fn work_dir(inside: Option<&Path>) -> PathBuf {
    inside.map(Path::to_owned).or_else(|| KnownFolder::Profile.path()).unwrap_or_else(|| PathBuf::from("C:\\"))
}

/// The text without the quotes around it, or without the first one while the second is not written yet. Quotes inside belong to a command.
fn unquoted(t: &str) -> &str {
    let inner = t.strip_prefix('"').map(|i| i.strip_suffix('"').unwrap_or(i));
    inner.filter(|i| !i.contains('"')).map_or(t, str::trim)
}

fn dotted(path: &str) -> bool {
    path.split(['\\', '/']).next().is_some_and(|first| first == "." || first == "..")
}

fn joined(dir: &Path, rest: &str) -> String {
    format!("{}\\{rest}", dir.to_string_lossy().trim_end_matches('\\'))
}

/// `file:///C:/a%20b` and `file://server/share`.
fn file_address(t: &str) -> Option<String> {
    let rest = t.get(..5).filter(|s| s.eq_ignore_ascii_case("file:")).map(|_| &t[5..])?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |n: usize| bytes.get(n).and_then(|b| (*b as char).to_digit(16));
        if let (b'%', Some(a), Some(b)) = (bytes[i], hex(i + 1), hex(i + 2)) {
            out.push((a * 16 + b) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let text = String::from_utf8_lossy(&out).replace('/', "\\");
    let plain = text.trim_start_matches('\\');
    let plain = plain.strip_prefix("localhost\\").unwrap_or(plain);
    let drive = plain.as_bytes().get(1) == Some(&b':');
    Some(addrcmd::tidy_typed_path(&if drive { plain.to_owned() } else { format!(r"\\{plain}") }))
}

/// `https://…`, `mailto:…`, `ms-settings:…`: an address some program of this PC answers for.
fn scheme(t: &str) -> Option<Read> {
    let (name, rest) = t.split_once(':')?;
    if name.len() < 2 || !name.starts_with(|c: char| c.is_ascii_alphabetic()) || !name.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
        return None;
    }
    let name = name.to_ascii_lowercase();
    let title = match &*name {
        "http" | "https" => rest.strip_prefix("//").and_then(|r| r.split(['/', '?', '#']).next()).filter(|h| !h.is_empty() && !h.contains(char::is_whitespace))?.to_owned(),
        "mailto" if !rest.is_empty() => rest.to_owned(),
        _ if !rf_win::nx_flow::is_protocol(&name) => return None,
        "ms-settings" if rest.is_empty() => "Windows Settings".into(),
        "ms-settings" => format!("Windows Settings: {rest}"),
        _ => name,
    };
    Some(Read::address(t.to_owned(), title))
}

/// `www.nitro.dev`, `github.com/joi`, `localhost:3000`: a web address without its beginning. Only endings that are common on the web and are
/// not a file's: the rest is a name.
fn web(t: &str) -> Option<Read> {
    const ENDS: [&str; 10] = ["com", "org", "net", "io", "dev", "mx", "es", "edu", "gov", "app"];
    if t.contains([' ', '\\', '"', '@']) {
        return None;
    }
    let host = t.split(['/', '?', '#', ':']).next()?;
    let labels: Vec<&str> = host.split('.').collect();
    let named = labels.len() > 1 && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    let local = host.eq_ignore_ascii_case("localhost") && host.len() < t.len();
    let known = labels.last().is_some_and(|l| ENDS.contains(&&*l.to_ascii_lowercase()));
    (local || named && (labels[0].eq_ignore_ascii_case("www") || known))
        .then(|| Read::address(format!("{}://{t}", if local { "http" } else { "https" }), host.to_owned()))
}

/// `services.msc`, `ncpa.cpl`: Windows' own consoles, which the Run box opens by name.
fn console(readings: &[addrcmd::CommandLine]) -> Option<Found> {
    let r = readings.first()?;
    let name = r.program.to_ascii_lowercase();
    if addrcmd::has_dir_part(&name) || ![".msc", ".cpl"].iter().any(|e| name.ends_with(e)) {
        return None;
    }
    let exe = runcmd::search_dirs().into_iter().map(|d| d.join(&name)).find(|p| runcmd::is_program_file(p))?;
    Some(Found { exe, args: r.args.clone() })
}

/// The folder a path is in and its last name. (The shares of a server are not told: to ask for them may open Windows' sign-in window.)
fn last_name(path: &Path) -> Option<(PathBuf, String)> {
    Some((path.parent()?.to_owned(), path.file_name()?.to_string_lossy().into_owned()))
}

/// The path with each name in the capitals its disk has. A short name (`PROGRA~1`) and a link stay as they were typed.
fn as_on_disk(path: PathBuf) -> PathBuf {
    if item::server(&path).is_some() {
        return path;
    }
    let mut out = PathBuf::new();
    for part in path.components() {
        let std::path::Component::Normal(typed) = part else {
            out.push(part);
            continue;
        };
        match item::one(&out.join(typed)) {
            Ok((row, _)) if row.entry.name.to_lowercase() == typed.to_string_lossy().to_lowercase() => out.push(&*row.entry.name),
            Ok(_) => out.push(typed),
            // (nothing under a name that is not there can be asked)
            Err(_) => return out.components().chain(path.components().skip(out.components().count())).collect(),
        }
    }
    out
}

enum Place {
    At(PathBuf),
    Address(&'static str, &'static str),
}

enum Is {
    Known(KnownFolder),
    Shell(&'static str),
    /// A variable of the environment, and what comes after it.
    Var(&'static str, &'static str),
    Address(&'static str, &'static str),
}

/// Windows' own folders by the names people call them, in English and Spanish, written as `fold_search` leaves them.
const NAMES: [(&[&str], Is); 20] = [
    (&["downloads", "descargas"], Is::Known(KnownFolder::Downloads)),
    (&["desktop", "escritorio"], Is::Known(KnownFolder::Desktop)),
    (&["documents", "documentos", "my documents", "mis documentos"], Is::Known(KnownFolder::Documents)),
    (&["pictures", "imagenes", "my pictures", "mis imagenes"], Is::Known(KnownFolder::Pictures)),
    (&["videos", "my videos", "mis videos"], Is::Known(KnownFolder::Videos)),
    (&["music", "musica", "my music", "mi musica"], Is::Known(KnownFolder::Music)),
    (&["profile", "perfil"], Is::Known(KnownFolder::Profile)),
    (&["startup", "inicio automatico"], Is::Shell("shell:startup")),
    (&["screenshots", "capturas de pantalla"], Is::Shell("shell:Screenshots")),
    (&["fonts", "fuentes"], Is::Shell("shell:Fonts")),
    (&["appdata"], Is::Var("APPDATA", "")),
    (&["localappdata"], Is::Var("LOCALAPPDATA", "")),
    (&["temp"], Is::Var("TEMP", "")),
    (&["hosts"], Is::Var("SystemRoot", r"\System32\drivers\etc\hosts")),
    (&["windows"], Is::Var("SystemRoot", "")),
    (&["program files", "archivos de programa"], Is::Var("ProgramFiles", "")),
    (&["onedrive"], Is::Var("OneDrive", "")),
    (&["control", "control panel", "panel de control"], Is::Address("control", "Control Panel")),
    (&["recycle bin", "papelera", "papelera de reciclaje"], Is::Address("shell:RecycleBinFolder", "Recycle Bin")),
    (&["this pc", "este equipo"], Is::Address("shell:MyComputerFolder", "This PC")),
];

fn place_of(is: &Is) -> Option<Place> {
    Some(match is {
        Is::Known(k) => Place::At(k.path()?),
        Is::Shell(s) => Place::At(rf_win::shell::resolve_shell_path(s)?),
        // (TEMP is often written with short names)
        Is::Var(v, rest) => Place::At(PathBuf::from(format!("{}{rest}", std::env::var(v).ok()?))),
        Is::Address(address, title) => Place::Address(address, title),
    })
}

fn place_named(name: &str) -> Option<Place> {
    let name = fold_search(name.trim());
    NAMES.iter().find(|(names, _)| names.contains(&name.as_str())).and_then(|(_, is)| place_of(is))
}

/// Windows' folders whose name begins with what is written, from three letters on.
fn places_beginning(text: &str) -> Vec<PathBuf> {
    let text = fold_search(text);
    if text.chars().count() < 3 {
        return Vec::new();
    }
    let of = NAMES.iter().filter(|(names, _)| names.iter().any(|n| n.starts_with(&text)));
    of.filter_map(|(_, is)| match place_of(is)? {
        Place::At(path) => Some(path),
        Place::Address(..) => None,
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, TestSources, ask, code, door, door_with, names, set_attributes};
    use crate::{BUDGETS, Budgets, Door};
    use std::time::Duration;

    /// A folder as his are, with a folder in it that is called as a program.
    fn projects() -> Folder {
        let f = Folder::new();
        for dir in ["Facturas 2026", "facturación", "Música vieja", "notepad", "src", "descargas"] {
            f.dir(dir);
        }
        for file in ["canción.txt", "informe marzo.txt", "a facturas.txt", "Notas.md"] {
            f.file(file, b"x");
        }
        f.file(r"src\main.rs", b"x");
        f.dir(r"src\Bin");
        set_attributes(&f.file("factura oculta.txt", b""), rf_core::attrs::HIDDEN);
        f
    }

    fn var(name: &str) -> String {
        std::env::var(name).unwrap()
    }

    /// The door's answer in one line: how, and the thing or the address.
    fn told(reply: &Value) -> (String, String) {
        assert_eq!((&reply["ok"], &reply["slow"]), (&json!(true), &json!(false)), "{reply}");
        let what = reply["item"]["path"].as_str().or(reply["address"].as_str()).unwrap_or("").to_lowercase();
        (reply["how"].as_str().unwrap().into(), what)
    }

    #[test]
    fn every_way_to_write_an_address() {
        let f = projects();
        let here = f.path.to_str().unwrap().to_owned();
        let (name, up) = (f.path.file_name().unwrap().to_str().unwrap().to_owned(), f.path.parent().unwrap().to_str().unwrap().to_owned());
        let at = |rel: &str| format!(r"{here}\{rel}");
        let slashes = here.replace('\\', "/");
        let known = |k: KnownFolder| k.path().unwrap().to_str().unwrap().to_owned();
        let shell = |s: &str| rf_win::shell::resolve_shell_path(s).unwrap().to_str().unwrap().to_owned();
        let home = var("USERPROFILE");
        let win = var("SystemRoot");
        let door = door();
        // (typed, in the open folder?, how, the thing or the address)
        let table: Vec<(String, bool, &str, String)> = vec![
            // a drive and full paths, however they are written
            ("C:".into(), true, "path", r"C:\".into()),
            ("c:/".into(), false, "path", r"C:\".into()),
            (here.clone(), false, "path", here.clone()),
            (format!(r"{here}\"), false, "path", here.clone()),
            (slashes.clone(), false, "path", here.clone()),
            (format!("{slashes}/src/"), false, "path", at("src")),
            (here.to_uppercase(), false, "path", here.clone()),
            (format!("\"{here}\""), false, "path", here.clone()),
            (format!("\"{}", at("Facturas 2026")), false, "path", at("Facturas 2026")),
            (format!("  {here}\t "), false, "path", here.clone()),
            (at("canción.txt"), false, "path", at("canción.txt")),
            (at("informe marzo.txt"), false, "path", at("informe marzo.txt")),
            (format!(r"\\?\{here}"), false, "path", here.clone()),
            (at("no such thing"), false, "path", String::new()),
            (at("fact"), false, "path", String::new()),
            // his folders by their short names
            (r"%TEMP%\".to_owned() + &name, false, "path", format!(r"{}\{name}", var("TEMP"))),
            ("%userprofile%".into(), false, "path", home.clone()),
            ("%APPDATA%".into(), false, "path", var("APPDATA")),
            (r"%windir%\system32".into(), false, "path", format!(r"{win}\System32")),
            ("~".into(), true, "path", home.clone()),
            (r"~\AppData".into(), false, "path", format!(r"{home}\AppData")),
            ("~/appdata".into(), false, "path", format!(r"{home}\AppData")),
            // from the open folder
            ("..".into(), true, "path", up.clone()),
            (r".\src".into(), true, "path", at("src")),
            (format!(r"..\{name}\src"), true, "path", at("src")),
            ("src".into(), true, "path", at("src")),
            ("SRC/MAIN.RS".into(), true, "path", at(r"src\main.rs")),
            ("informe marzo.txt".into(), true, "path", at("informe marzo.txt")),
            ("facturación".into(), true, "path", at("facturación")),
            ("notepad".into(), true, "path", at("notepad")),
            ("descargas".into(), true, "path", at("descargas")),
            ("..".into(), false, "name", String::new()),
            (r".\src".into(), false, "name", String::new()),
            // file: addresses
            (format!("file:///{}", at("Facturas 2026").replace('\\', "/").replace(' ', "%20")), false, "path", at("Facturas 2026")),
            (format!("file:///{slashes}/canci%C3%B3n.txt"), false, "path", at("canción.txt")),
            // Windows' own folders
            ("shell:startup".into(), false, "path", shell("shell:startup")),
            ("shell:Downloads".into(), true, "path", shell("shell:Downloads")),
            ("descargas".into(), false, "path", known(KnownFolder::Downloads)),
            ("Downloads".into(), true, "path", known(KnownFolder::Downloads)),
            ("escritorio".into(), false, "path", known(KnownFolder::Desktop)),
            ("Documentos".into(), true, "path", known(KnownFolder::Documents)),
            ("imágenes".into(), false, "path", known(KnownFolder::Pictures)),
            ("imagenes".into(), true, "path", known(KnownFolder::Pictures)),
            ("vídeos".into(), false, "path", known(KnownFolder::Videos)),
            ("MÚSICA".into(), false, "path", known(KnownFolder::Music)),
            ("appdata".into(), false, "path", var("APPDATA")),
            ("temp".into(), true, "path", var("TEMP")),
            ("inicio automático".into(), false, "path", shell("shell:startup")),
            ("startup".into(), true, "path", shell("shell:startup")),
            ("hosts".into(), false, "path", format!(r"{win}\System32\drivers\etc\hosts")),
            // addresses of Windows and of the web
            ("ms-settings:display".into(), true, "address", "ms-settings:display".into()),
            ("shell:RecycleBinFolder".into(), false, "address", "shell:recyclebinfolder".into()),
            ("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into(), false, "address", "::{20d04fe0-3aea-1069-a2d8-08002b30309d}".into()),
            ("control".into(), true, "address", "control".into()),
            ("Panel de control".into(), false, "address", "control".into()),
            ("papelera".into(), false, "address", "shell:recyclebinfolder".into()),
            ("https://nitro.mathisix.com/minds?x=1".into(), true, "address", "https://nitro.mathisix.com/minds?x=1".into()),
            ("www.wikipedia.org".into(), false, "address", "https://www.wikipedia.org".into()),
            ("github.com/a/b".into(), true, "address", "https://github.com/a/b".into()),
            ("localhost:3000".into(), false, "address", "http://localhost:3000".into()),
            ("mailto:a@b.c".into(), false, "address", "mailto:a@b.c".into()),
            // programs
            ("cmd".into(), true, "command", "cmd".into()),
            ("powershell".into(), false, "command", "powershell".into()),
            ("regedit".into(), true, "command", "regedit".into()),
            ("notepad".into(), false, "command", "notepad".into()),
            ("notepad x.txt".into(), true, "command", "notepad x.txt".into()),
            ("cmd /k dir C:\\".into(), true, "command", "cmd /k dir c:\\".into()),
            (format!("\"{win}\\System32\\cmd.exe\" /k"), true, "command", format!("\"{win}\\system32\\cmd.exe\" /k")),
            (r"%windir%\System32\cmd.exe /k".into(), false, "command", r"%windir%\system32\cmd.exe /k".into()),
            ("services.msc".into(), false, "command", "services.msc".into()),
            // only names
            ("".into(), true, "name", String::new()),
            ("zzqqxx de marzo".into(), true, "name", String::new()),
            ("*.pdf".into(), true, "name", String::new()),
            ("nota: algo".into(), true, "name", String::new()),
            ("nowhere/at/all".into(), true, "name", String::new()),
            ("shell:nothing at all".into(), false, "name", String::new()),
        ];
        assert!(table.len() >= 40);
        for (typed, open, how, what) in table {
            let reply = ask(&door, json!({"cmd": "go", "text": typed, "in": open.then_some(&here)}));
            assert_eq!(told(&reply), (how.to_owned(), what.to_lowercase()), "{typed:?} in {open}: {reply}");
            assert_eq!(reply["title"].is_null(), !matches!(how, "address" | "command"), "{reply}");
            if how == "name" {
                assert_eq!(reply["ends"], json!([]), "{typed:?}");
            }
        }
        // the capitals of the disk, the short name as it was typed
        assert_eq!(ask(&door, json!({"cmd": "go", "text": slashes.to_lowercase() + "/facturas 2026", "in": null}))["item"]["path"], at("Facturas 2026"));
        let short = ask(&door, json!({"cmd": "go", "text": r"C:\PROGRA~1", "in": null}));
        if !short["item"].is_null() {
            assert_eq!(short["item"]["path"], r"C:\PROGRA~1");
        }
        assert_eq!(code(&ask(&door, json!({"cmd": "go", "text": "a", "in": "nowhere"}))), "bad_request");
        assert_eq!(code(&ask(&door, json!({"cmd": "go", "text": "a", "in": null, "count": 51}))), "bad_request");
    }

    #[test]
    fn what_completes_an_address_best_first() {
        let f = projects();
        let here = f.path.to_str().unwrap().to_owned();
        let door = door();
        let ends = |text: &str, open: bool| {
            let reply = ask(&door, json!({"cmd": "go", "text": text, "in": open.then_some(&here), "count": 20}));
            (reply["how"].as_str().unwrap().to_owned(), names(&reply["ends"]))
        };
        let inside = ["descargas", "Facturas 2026", "facturación", "Música vieja", "notepad", "src", "a facturas.txt", "canción.txt", "informe marzo.txt", "Notas.md"];
        let sorted = |v: &[String]| { let mut v = v.to_vec(); v.sort(); v };
        let (how, all) = ends(&format!(r"{here}\"), false);
        assert_eq!((how.as_str(), sorted(&all)), ("path", sorted(&inside.map(String::from))), "all of it but the hidden one");
        assert!(all[..6].iter().all(|n| !n.contains('.')) && all[6..].iter().all(|n| n.contains('.')), "folders first: {all:?}");
        // half a name: those that begin with it (a hidden one last), then those that hold it
        for text in [format!(r"{here}\FACTU"), "factu".into(), format!(r".\fáctu")] {
            let (how, found) = ends(&text, true);
            assert_eq!((how.as_str(), found.len()), ("path", 4), "{text}: {found:?}");
            assert_eq!(sorted(&found[..2]), ["Facturas 2026", "facturación"]);
            assert_eq!(found[2..], ["factura oculta.txt", "a facturas.txt"]);
        }
        assert_eq!(ends("musica v", true).1, ["Música vieja"]);
        assert_eq!(ends("cancion", true).1, ["canción.txt"]);
        assert_eq!(ends("marzo", true).1, ["informe marzo.txt"]);
        assert_eq!(ends(r"src\", true).1, ["Bin", "main.rs"]);
        assert_eq!(ends(r"src\ma", true).1, ["main.rs"]);
        // a thing that is there is not its own completion
        assert_eq!(ends(&format!(r"{here}\src"), false).1, Vec::<String>::new());
        assert_eq!(ends(&format!(r"{here}\nowhere\x"), false), ("path".into(), vec![]));
        // `~` and `..` are complete: what is in them follows
        assert!(ends("..", true).1.len() > 1);
        // a known folder begun, with nothing open
        let reply = ask(&door, json!({"cmd": "go", "text": "descar", "in": null}));
        assert_eq!((&reply["how"], &reply["item"]), (&json!("path"), &Value::Null));
        assert_eq!(reply["ends"][0]["path"].as_str().map(PathBuf::from), KnownFolder::Downloads.path());
        // as many as were asked for
        assert_eq!(ask(&door, json!({"cmd": "go", "text": format!(r"{here}\"), "in": null, "count": 3}))["ends"].as_array().unwrap().len(), 3);
        assert_eq!(ask(&door, json!({"cmd": "go", "text": format!(r"{here}\"), "in": null}))["ends"].as_array().unwrap().len(), 8);
    }

    #[test]
    fn an_alias_of_the_explorers_is_a_place() {
        let f = projects();
        let home = format!(r"{}\", f.path.display());
        let door = door_with(TestSources { alias: Box::new(move |t| t.starts_with("@work").then(|| home.clone())), ..Default::default() });
        assert_eq!(ask(&door, json!({"cmd": "go", "text": "@work", "in": null}))["item"]["path"], f.path.to_str().unwrap());
        assert_eq!(ask(&door, json!({"cmd": "go", "text": "@other", "in": null}))["how"], "name");
    }

    #[test]
    fn a_disk_that_does_not_answer_never_holds_the_address() {
        let sources = TestSources { alias: Box::new(|_| {
            std::thread::sleep(Duration::from_millis(1500));
            None
        }), ..Default::default() };
        let door = Door::with_budgets(sources, Budgets { look: Duration::from_millis(300), ..BUDGETS });
        let asked = Instant::now();
        let reply = ask(&door, json!({"cmd": "go", "text": "@slow", "in": null}));
        assert!(asked.elapsed() < Duration::from_millis(1200), "{:?}", asked.elapsed());
        assert_eq!((&reply["ok"], &reply["slow"], &reply["how"]), (&json!(true), &json!(true), &json!("name")), "{reply}");
        // a server that sleeps (or that this network does not know): a place, and no wait for it
        let asked = Instant::now();
        let reply = ask(&door, json!({"cmd": "go", "text": r"\\192.0.2.1\share\x", "in": null}));
        assert!(asked.elapsed() < Duration::from_millis(1200), "{:?}", asked.elapsed());
        assert_eq!((&reply["ok"], &reply["how"], &reply["item"], &reply["slow"]), (&json!(true), &json!("path"), &Value::Null, &json!(true)), "{reply}");
    }
}
