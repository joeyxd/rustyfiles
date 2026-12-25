//! `picture`: the file's own picture, small, as Windows makes it. Nothing is kept here.

use std::time::Instant;

use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{FilterType, resize};
use image::{DynamicImage, ImageFormat, RgbaImage};
use rf_win::thumbs::Bgra;
use serde_json::json;

use crate::gate::Gate;
use crate::item::{one, resolve, rev_text};
use crate::{Answer, Code, fail};

pub fn picture(path: &str, px: u32, decodes: &Gate, until: Instant) -> Answer {
    if ![96, 256, 512, 1024].contains(&px) {
        return Err(fail(Code::BadRequest, "px must be 96, 256, 512 or 1024"));
    }
    let path = resolve(path)?;
    let (row, _) = one(&path)?;
    let rev = rev_text(row.hash());
    // (a folder's picture is made of the files in it, and a link's or a shortcut's of another file, which may be in the cloud)
    if row.entry.is_dir() || row.entry.link || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
        return Ok(json!({"none": true, "rev": rev}));
    }
    if row.entry.is_cloud_placeholder() {
        return Err(fail(Code::OnlineOnly, format!("The file is only online: {}", path.display())));
    }
    let _place = decodes.enter(until).ok_or_else(|| fail(Code::Slow, "Too many pictures before this one, ask again"))?;
    let Some((bytes, kind, w, h)) = rf_win::thumbs::picture_for_door(&path, px).and_then(|b| encode(b, px)) else {
        return Ok(json!({"none": true, "rev": rev}));
    };
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(json!({"data": data, "type": kind, "w": w, "h": h, "rev": rev}))
}

/// A PNG when something shows through, else a JPEG; brought down to `px`, never up.
fn encode(picture: Bgra, px: u32) -> Option<(Vec<u8>, &'static str, u32, u32)> {
    let Bgra { width, height, mut data } = picture;
    data.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    let mut rgba = RgbaImage::from_raw(width, height, data).filter(|_| width > 0 && height > 0)?;
    let longest = width.max(height);
    if longest > px {
        let side = |v: u32| ((u64::from(v) * u64::from(px)) / u64::from(longest)).max(1) as u32;
        rgba = resize(&rgba, side(width), side(height), FilterType::Triangle);
    }
    let (w, h) = rgba.dimensions();
    let mut out = std::io::Cursor::new(Vec::new());
    if rgba.pixels().any(|p| p.0[3] != 255) {
        rgba.write_to(&mut out, ImageFormat::Png).ok()?;
        return Some((out.into_inner(), "image/png", w, h));
    }
    JpegEncoder::new_with_quality(&mut out, 85).encode_image(&DynamicImage::ImageRgba8(rgba).into_rgb8()).ok()?;
    Some((out.into_inner(), "image/jpeg", w, h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, ask, code, door, png, set_attributes};
    use rf_core::attrs;
    use serde_json::Value;

    fn decoded(reply: &Value) -> (ImageFormat, DynamicImage) {
        let bytes = base64::engine::general_purpose::STANDARD.decode(reply["data"].as_str().unwrap_or_else(|| panic!("{reply}"))).unwrap();
        let format = image::guess_format(&bytes).unwrap();
        (format, image::load_from_memory(&bytes).unwrap())
    }

    #[test]
    fn a_picture_is_brought_down_never_up_and_keeps_what_shows_through() {
        let folder = Folder::new();
        let door = door();
        for (name, w, h, alpha, px, want) in [
            ("big.png", 800, 400, 255, 256, (256, 128, ImageFormat::Jpeg, "image/jpeg")),
            ("small.png", 40, 30, 255, 256, (40, 30, ImageFormat::Jpeg, "image/jpeg")),
            ("glass.png", 300, 300, 120, 96, (96, 96, ImageFormat::Png, "image/png")),
        ] {
            let path = folder.file(name, &png(w, h, alpha));
            let reply = ask(&door, json!({"cmd": "picture", "path": path, "px": px}));
            let (format, image) = decoded(&reply);
            assert_eq!((image.width(), image.height(), format, reply["type"].as_str().unwrap()), want, "{name}");
            assert_eq!((&reply["w"], &reply["h"]), (&json!(image.width()), &json!(image.height())));
        }
    }

    #[test]
    fn what_has_no_picture_says_none() {
        let folder = Folder::new();
        let door = door();
        for path in [folder.file("data.nxnothing", b"x"), folder.dir("sub"), folder.file("broken.png", b"not a picture")] {
            assert_eq!(ask(&door, json!({"cmd": "picture", "path": path}))["none"], true, "{}", path.display());
        }
        assert_eq!(code(&ask(&door, json!({"cmd": "picture", "path": folder.path.join("no.png")}))), "gone");
    }

    #[test]
    fn a_file_that_is_only_online_is_never_opened() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = Folder::new();
        let path = folder.file("cloud.png", &png(40, 30, 255));
        std::fs::write(format!("{}:Zone.Identifier", path.display()), "[ZoneTransfer]\r\nHostUrl=https://example.com/\r\n").unwrap();
        set_attributes(&path, attrs::OFFLINE);
        // held by somebody who shares it with nobody: opening it to read would fail
        let _held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let door = door();
        assert_eq!(code(&ask(&door, json!({"cmd": "picture", "path": path}))), "online_only");
        let details = ask(&door, json!({"cmd": "details", "path": path}));
        assert_eq!((&details["ok"], &details["online_only"], &details["name"]), (&json!(true), &json!(true), &json!("cloud.png")));
        assert!(details["created"].is_i64() && details["id"].is_string());
        assert_eq!((&details["width"], &details["from"], &details["more"]), (&json!(null), &json!(null), &json!(null)));
        let look = ask(&door, json!({"cmd": "look", "path": folder.path}));
        assert_eq!(look["items"][0]["online_only"], true);
    }

    #[test]
    fn a_link_is_not_followed_to_a_file_that_may_be_online() {
        let folder = Folder::new();
        let path = folder.file("far.png", &png(40, 30, 255));
        let link = folder.path.join("link.png");
        if let Err(e) = std::os::windows::fs::symlink_file(&path, &link) {
            println!("not tested: this user may not make links ({e})");
            return;
        }
        let door = door();
        assert_eq!(ask(&door, json!({"cmd": "picture", "path": link}))["none"], true);
        let details = ask(&door, json!({"cmd": "details", "path": link}));
        assert_eq!((&details["link"], &details["width"], &details["from"]), (&json!(true), &json!(null), &json!(null)), "{details}");
        assert_eq!(ask(&door, json!({"cmd": "details", "path": path}))["width"], 40);
    }

    #[test]
    fn asking_for_a_picture_blocks_nobody() {
        // a program that writes the file and shares it goes on doing so, and the file can be renamed while it is asked for
        let folder = Folder::new();
        let path = folder.file("used.png", &png(400, 300, 255));
        let writer = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        let door = door();
        assert_eq!(ask(&door, json!({"cmd": "picture", "path": path}))["ok"], true);
        assert_eq!(ask(&door, json!({"cmd": "details", "path": path}))["width"], 400);
        std::fs::rename(&path, folder.path.join("moved.png")).unwrap();
        drop(writer);
    }
}
