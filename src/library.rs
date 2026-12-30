//! Which files are media, and what a folder on the command line stands for.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const VIDEO: &[&str] = &[
    "3gp", "avi", "flv", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "mts", "ogv", "ts", "vob", "webm", "wmv",
];
const AUDIO: &[&str] = &["aac", "flac", "m4a", "mp3", "oga", "ogg", "opus", "wav", "wma"];
const SUBTITLE: &[&str] = &["ass", "srt", "ssa", "vtt"];

fn has_extension(path: &Path, known: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| known.iter().any(|name| extension.eq_ignore_ascii_case(name)))
}

pub fn is_video(path: &Path) -> bool {
    has_extension(path, VIDEO)
}

pub fn is_audio(path: &Path) -> bool {
    has_extension(path, AUDIO)
}

/// The files to play for the paths on the command line: a folder is every media file under it, anything else is kept
/// as named, so a missing file is reported when it is opened.
pub fn expand(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for path in paths {
        // In full, as a video's place is kept under its path.
        let path = std::path::absolute(path).unwrap_or_else(|_| path.clone());
        if path.is_dir() {
            let mut found = Vec::new();
            collect(&path, &mut found);
            found.sort_by(|a, b| natural(&a.to_string_lossy(), &b.to_string_lossy()));
            files.append(&mut found);
        } else {
            files.push(path);
        }
    }
    files
}

/// The paths in a program's output, one on each line.
pub fn lines(output: &[u8]) -> Vec<PathBuf> {
    let lines = output.split(|byte| *byte == b'\n').filter(|line| !line.is_empty());
    lines.map(|line| PathBuf::from(OsStr::from_bytes(line))).collect()
}

/// The subtitle files beside a video: named as it is, with anything after a dot (`Film.srt`, `Film.en.ass`).
pub fn subtitles_for(video: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (video.parent(), video.file_stem()) else {
        return Vec::new();
    };
    let start = format!("{}.", stem.to_string_lossy().to_lowercase());
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().to_lowercase().starts_with(&start))
        .map(|entry| entry.path())
        .filter(|path| has_extension(path, SUBTITLE) && path.is_file())
        .collect();
    found.sort();
    found
}

/// Media files under `dir`. Links inside are not followed, so a loop of links cannot trap it.
fn collect(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        eprintln!("dots-player: cannot read {}", dir.display());
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() {
            collect(&path, found);
        } else if kind.is_file() && (is_video(&path) || is_audio(&path)) {
            found.push(path);
        }
    }
}

/// Order as a person sorts it: letters without case, and numbers by value (`e2` before `e10`).
fn natural(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a, b);
    loop {
        let (Some(x), Some(y)) = (left.chars().next(), right.chars().next()) else {
            return left.len().cmp(&right.len()).then_with(|| a.cmp(b));
        };
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            let (number_a, number_b) = (take_number(&mut left), take_number(&mut right));
            number_a.len().cmp(&number_b.len()).then_with(|| number_a.cmp(number_b))
        } else {
            left = &left[x.len_utf8()..];
            right = &right[y.len_utf8()..];
            x.to_lowercase().cmp(y.to_lowercase())
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// Cuts the digits off the front of `text`; returned without leading zeros.
fn take_number<'a>(text: &mut &'a str) -> &'a str {
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (number, rest) = text.split_at(end);
    *text = rest;
    number.trim_start_matches('0')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A folder of its own under the temp folder, removed at the end.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("dots-player-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "").unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn should_know_media_by_extension() {
        for name in "A.MKV a.mp4 a.webm a.mov a.avi a.m4v a.ts a.mpg a.wmv a.flv a.ogv a.3gp".split(' ') {
            assert!(is_video(Path::new(name)) && !is_audio(Path::new(name)), "{name}");
        }
        for name in "a.mp3 a.FLAC a.ogg a.opus a.m4a a.wav a.aac".split(' ') {
            assert!(is_audio(Path::new(name)) && !is_video(Path::new(name)), "{name}");
        }
        for name in ["notes.txt", "mkv"] {
            assert!(!is_audio(Path::new(name)) && !is_video(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn should_list_a_folder_in_natural_order() {
        let dir = Scratch::new("order");
        let ten = dir.file("e10.mkv");
        let two = dir.file("e2.mkv");
        let odd = dir.file("sub/50% #1?.mp4");
        dir.file("notes.txt");
        assert_eq!(expand(std::slice::from_ref(&dir.0)), [two, ten, odd]);
    }

    #[test]
    fn should_follow_a_linked_folder_but_not_links_inside() {
        let dir = Scratch::new("links");
        dir.file("real/a.mp3");
        dir.file("other/b.mp3");
        std::os::unix::fs::symlink(dir.0.join("real"), dir.0.join("top")).unwrap();
        std::os::unix::fs::symlink(dir.0.join("other"), dir.0.join("real/inside")).unwrap();
        let top = dir.0.join("top");
        assert_eq!(expand(std::slice::from_ref(&top)), [top.join("a.mp3")]);
    }

    #[test]
    fn should_name_a_file_in_full() {
        let expected = std::env::current_dir().unwrap().join("film.mkv");
        assert_eq!(expand(&[PathBuf::from("film.mkv")]), [expected]);
    }

    #[test]
    fn should_keep_named_files_whatever_they_are() {
        let named = [PathBuf::from("/nowhere/gone.mkv"), PathBuf::from("/nowhere/odd.xyz")];
        assert_eq!(expand(&named), named);
    }

    #[test]
    fn should_find_the_subtitles_beside_a_video() {
        let dir = Scratch::new("subtitles");
        let film = dir.file("Film.mkv");
        let expected = [dir.file("Film.en.ass"), dir.file("Film.srt"), dir.file("film.vtt")];
        for other in ["Filmography.srt", "Film.txt", "Other.srt", "sub/Film.srt"] {
            dir.file(other);
        }
        assert_eq!(subtitles_for(&film), expected);
        assert!(subtitles_for(Path::new("/nowhere/Film.mkv")).is_empty());
    }

    #[test]
    fn should_read_paths_from_lines() {
        assert_eq!(
            lines("/a b.mkv\n/õ.mp3\n".as_bytes()),
            [PathBuf::from("/a b.mkv"), PathBuf::from("/õ.mp3")]
        );
        assert!(lines(b"\n").is_empty());
    }
}
