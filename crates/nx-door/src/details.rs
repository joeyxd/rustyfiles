//! `details`: all that is known of one thing.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use rf_core::propcols::{PropCell, PropValue};
use rf_win::propcols::{PropSource, SystemSource};
use serde_json::{Value, json};

use crate::Answer;
use crate::item::{Item, one, resolve, time};
use crate::kind::Kind;

const PROPERTIES: [&str; 6] = [
    "System.Image.HorizontalSize", "System.Image.VerticalSize", "System.Video.FrameWidth", "System.Video.FrameHeight", "System.Media.Duration",
    "System.Keywords",
];

pub fn details(path: &str, until: Instant) -> Answer {
    let path = resolve(path)?;
    let (row, volume) = one(&path)?;
    let item = Item::new(&path, &row, volume);
    let kind = item.kind;
    let mut out = serde_json::to_value(item).unwrap_or_default();
    out["created"] = json!(time(row.entry.created_ms));
    out["accessed"] = json!(time(row.accessed_ms));
    // (from the extension: the file is not looked into)
    out["type_name"] = json!(if row.entry.is_dir() { None } else { rf_win::fileinfo::type_name(&path) });
    for unknown in ["width", "height", "duration_ms", "from"] {
        out[unknown] = Value::Null;
    }
    out["tags"] = json!([]);
    // (a link's file is another one, which may be only online: it is not read through the link)
    if row.entry.is_dir() || row.entry.is_cloud_placeholder() || row.entry.link {
        return Ok(out);
    }
    out["from"] = from(&path);
    // (Windows' property readers have no time limit of their own on a share, and they hold the Explorer's shell thread)
    if !matches!(kind, Kind::Image | Kind::Video | Kind::Audio | Kind::Document) || rf_win::localized::is_network(&path) {
        return Ok(out);
    }
    let Some(cells) = properties(&path, until) else {
        out["more"] = json!(true);
        return Ok(out);
    };
    let number = |i: usize| match cells.get(i).map(|c| &c.value) {
        Some(PropValue::Int(n)) if *n > 0 => Some(*n),
        _ => None,
    };
    out["width"] = json!(number(0).or(number(2)));
    out["height"] = json!(number(1).or(number(3)));
    let ticks = number(4).or_else(|| {
        matches!(kind, Kind::Video | Kind::Audio).then(|| rf_core::media_duration::duration_100ns(&path)).flatten().map(|t| t as i64)
    });
    out["duration_ms"] = json!(ticks.map(|t| t / 10_000));
    let tags = cells.get(5).map(|c| c.text.to_string()).unwrap_or_default();
    out["tags"] = json!(tags.split(';').map(str::trim).filter(|t| !t.is_empty()).collect::<Vec<_>>());
    Ok(out)
}

/// The file's properties as Windows reads them, on the shell's thread. `None`: that thread was busy past `until`. No cells: the file has
/// none that Windows can read.
fn properties(path: &Path, until: Instant) -> Option<Vec<PropCell>> {
    static SOURCE: LazyLock<SystemSource> = LazyLock::new(|| SystemSource::new(Duration::from_millis(1200)));
    let names: Vec<Arc<str>> = PROPERTIES.iter().map(|&n| n.into()).collect();
    let (tx, rx) = sync_channel(1);
    let file: PathBuf = path.into();
    std::thread::Builder::new().name("nx-door-props".into()).spawn(move || {
        let _ = tx.send(SOURCE.read(&file, &names));
    }).ok()?;
    rx.recv_timeout(until.saturating_duration_since(Instant::now())).ok().map(Result::unwrap_or_default)
}

/// Windows' mark on a downloaded file: where it came from.
fn from(path: &Path) -> Value {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let mut bytes = Vec::new();
    if std::fs::File::open(stream).and_then(|f| f.take(64 * 1024).read_to_end(&mut bytes)).is_err() {
        return Value::Null;
    }
    mark(&bytes)
}

fn mark(bytes: &[u8]) -> Value {
    // usually plain, sometimes UTF-16 (written by other tools)
    let text = match bytes.strip_prefix(&[0xFF, 0xFE]) {
        Some(wide) => String::from_utf16_lossy(&wide.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        None => String::from_utf8_lossy(bytes).into_owned(),
    };
    let value = |key: &str| {
        text.lines().filter_map(|l| l.trim().split_once('=')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim()).filter(|v| !v.is_empty())
    };
    match (value("HostUrl"), value("ReferrerUrl")) {
        (None, None) => Value::Null,
        (url, referrer) => json!({"url": url, "referrer": referrer}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, ask, door, png, wav};

    #[test]
    fn details_of_a_downloaded_picture() {
        let folder = Folder::new();
        let path = folder.file("photo.png", &png(320, 200, 255));
        let zone = "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.com/page?a=b\r\nHostUrl=https://cdn.example.com/photo.png\r\n";
        std::fs::write(format!("{}:Zone.Identifier", path.display()), zone).unwrap();
        let d = ask(&door(), json!({"cmd": "details", "path": path}));
        assert_eq!((&d["name"], &d["kind"], &d["width"], &d["height"]), (&json!("photo.png"), &json!("image"), &json!(320), &json!(200)), "{d}");
        assert_eq!(d["from"], json!({"url": "https://cdn.example.com/photo.png", "referrer": "https://example.com/page?a=b"}));
        assert!(d["created"].is_i64() && d["accessed"].is_i64() && d["type_name"].is_string(), "{d}");
        assert_eq!((&d["tags"], &d["duration_ms"]), (&json!([]), &json!(null)));
    }

    #[test]
    fn a_sound_has_its_length_and_a_folder_only_what_it_is() {
        let folder = Folder::new();
        let path = folder.file("beep.wav", &wav(1500));
        let door = door();
        let d = ask(&door, json!({"cmd": "details", "path": path}));
        assert_eq!((&d["duration_ms"], &d["from"]), (&json!(1500), &json!(null)), "{d}");
        let d = ask(&door, json!({"cmd": "details", "path": folder.path}));
        assert_eq!((&d["dir"], &d["type_name"], &d["size"]), (&json!(true), &json!(null), &json!(null)));
        assert_eq!(ask(&door, json!({"cmd": "details", "path": r"C:\"}))["kind"], "folder");
    }

    #[test]
    fn the_mark_in_either_writing() {
        let text = "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://a.b/ñ\r\n";
        let wide: Vec<u8> = [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        for bytes in [text.as_bytes().to_vec(), wide] {
            assert_eq!(mark(&bytes), json!({"url": "https://a.b/ñ", "referrer": null}));
        }
        assert_eq!(mark(b"[ZoneTransfer]\r\nZoneId=3\r\n"), Value::Null);
    }
}
