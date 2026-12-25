//! What a thing is, from its name alone, and the shape a folder proposes.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Folder,
    Image,
    Video,
    Audio,
    Document,
    Code,
    Archive,
    App,
    Other,
}

impl Kind {
    pub const ALL: [(Kind, &str); 9] = [
        (Kind::Folder, "folder"), (Kind::Image, "image"), (Kind::Video, "video"), (Kind::Audio, "audio"), (Kind::Document, "document"),
        (Kind::Code, "code"), (Kind::Archive, "archive"), (Kind::App, "app"), (Kind::Other, "other"),
    ];

    /// `ext`: lower case, no dot.
    pub fn of(dir: bool, ext: &str) -> Kind {
        if dir {
            return Kind::Folder;
        }
        match ext {
            "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "heif" | "avif" | "jxl" | "ico"
            | "svg" | "psd" | "psb" | "ai" | "eps" | "kra" | "xcf" | "exr" | "hdr" | "tga" | "dds" | "qoi" | "raw" | "dng" | "cr2" | "cr3"
            | "nef" | "arw" | "orf" | "rw2" | "raf" => Kind::Image,
            "mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "wmv" | "flv" | "mpg" | "mpeg" | "m2ts" | "mts" | "3gp" | "ogv" | "mxf" => Kind::Video,
            "mp3" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "oga" | "opus" | "wma" | "aif" | "aiff" | "alac" | "mid" | "midi" => Kind::Audio,
            "pdf" | "doc" | "docx" | "docm" | "dot" | "dotx" | "odt" | "rtf" | "txt" | "md" | "xls" | "xlsx" | "xlsm" | "ods" | "csv" | "tsv"
            | "ppt" | "pptx" | "pptm" | "odp" | "epub" | "mobi" | "djvu" | "tex" | "pages" | "numbers" | "key" | "xps" | "eml" | "msg" => Kind::Document,
            "rs" | "py" | "ipynb" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "html" | "htm" | "css" | "scss" | "less" | "json" | "jsonc" | "toml"
            | "yaml" | "yml" | "xml" | "c" | "h" | "cc" | "cpp" | "hpp" | "cs" | "java" | "kt" | "go" | "rb" | "php" | "swift" | "lua" | "sql"
            | "sh" | "bash" | "ps1" | "psm1" | "bat" | "cmd" | "vue" | "svelte" | "dart" | "r" | "ini" | "cfg" | "conf" | "lock" | "gradle"
            | "wgsl" | "glsl" | "hlsl" => Kind::Code,
            "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "iso" | "cab" | "jar" => Kind::Archive,
            "exe" | "msi" | "msix" | "msixbundle" | "appx" | "appxbundle" | "apk" => Kind::App,
            _ => Kind::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Time,
    Table,
    Player,
    Cards,
    Grid,
    List,
}

/// What a folder's shape is told from. `things` counts files and folders.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    pub downloads: bool,
    pub git: bool,
    pub things: usize,
    pub files: usize,
    pub pictures: usize,
    pub audio: usize,
}

/// The first row of the contract's table that is true.
pub fn shape(f: Facts) -> Shape {
    let most = |some: usize| f.things >= 6 && some > 0 && some * 10 >= f.files * 7;
    match f {
        _ if f.downloads => Shape::Time,
        _ if f.git => Shape::Table,
        _ if most(f.pictures) || most(f.audio) => Shape::Player,
        _ if f.things <= 12 => Shape::Cards,
        _ if f.things <= 60 => Shape::Grid,
        _ => Shape::List,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shape_table_and_its_edges() {
        let f = |things, files, pictures, audio| Facts { things, files, pictures, audio, ..Default::default() };
        for (facts, want) in [
            // the first row that is true wins, whatever the ones under it say
            (Facts { downloads: true, git: true, ..f(100, 100, 100, 0) }, Shape::Time),
            (Facts { git: true, ..f(100, 100, 100, 0) }, Shape::Table),
            (f(0, 0, 0, 0), Shape::Cards),
            (f(12, 12, 0, 0), Shape::Cards),
            (f(13, 13, 0, 0), Shape::Grid),
            (f(60, 60, 0, 0), Shape::Grid),
            (f(61, 61, 0, 0), Shape::List),
            // 5 and 6 things
            (f(5, 5, 5, 0), Shape::Cards),
            (f(6, 6, 6, 0), Shape::Player),
            (f(6, 6, 0, 6), Shape::Player),
            (f(5, 5, 0, 5), Shape::Cards),
            // 69 and 70 of each 100 files
            (f(100, 100, 69, 0), Shape::List),
            (f(100, 100, 70, 0), Shape::Player),
            (f(100, 100, 0, 69), Shape::List),
            (f(100, 100, 0, 70), Shape::Player),
            (f(10, 10, 6, 0), Shape::Cards),
            (f(10, 10, 7, 0), Shape::Player),
            // pictures and songs do not add up to one player
            (f(100, 100, 40, 40), Shape::List),
            // the share is of the files, the six are things
            (f(6, 1, 1, 0), Shape::Player),
            (f(20, 0, 0, 0), Shape::Grid),
        ] {
            assert_eq!(shape(facts), want, "{facts:?}");
        }
    }

    #[test]
    fn kinds_come_from_the_name() {
        for (ext, want) in [
            ("jpg", Kind::Image), ("heic", Kind::Image), ("mkv", Kind::Video), ("flac", Kind::Audio), ("pdf", Kind::Document), ("xlsx", Kind::Document),
            ("rs", Kind::Code), ("ts", Kind::Code), ("7z", Kind::Archive), ("exe", Kind::App), ("lnk", Kind::Other), ("", Kind::Other),
        ] {
            assert_eq!(Kind::of(false, ext), want, "{ext}");
        }
        assert_eq!(Kind::of(true, "jpg"), Kind::Folder);
        for (kind, name) in Kind::ALL {
            assert_eq!(serde_json::to_value(kind).unwrap(), name);
        }
    }
}
