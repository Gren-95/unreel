//! Covers as files, which is how the media interface hands them to the day panel and the lock screen.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gstreamer::glib;

const FOLDER: &str = "dots-player";
const NAMES: [&str; 2] = ["cover", "folder"];
const ENDINGS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

/// The cover of the current file. Files it wrote are removed when the next one comes and at the end.
#[derive(Debug)]
pub struct Art {
    dir: PathBuf,
    written: Option<PathBuf>,
    count: u32,
    current: Option<Current>,
}

#[derive(Debug)]
struct Current {
    media: PathBuf,
    embedded: Option<Arc<Vec<u8>>>,
    url: Option<String>,
}

/// A picture named `cover` or `folder` beside the file, in any case.
pub fn beside(media: &Path) -> Option<PathBuf> {
    let mut found: Vec<(usize, PathBuf)> = fs::read_dir(media.parent()?)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let ending = path.extension()?.to_str()?.to_lowercase();
            let stem = path.file_stem()?.to_str()?.to_lowercase();
            let rank = NAMES.iter().position(|name| *name == stem)?;
            (ENDINGS.contains(&ending.as_str()) && path.is_file()).then_some((rank, path))
        })
        .collect();
    found.sort();
    found.into_iter().next().map(|(_, path)| path)
}

fn url(path: &Path) -> Option<String> {
    let path = std::path::absolute(path).ok()?;
    glib::filename_to_uri(path, None).ok().map(Into::into)
}

fn ending(bytes: &[u8]) -> &'static str {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [b'R', b'I', b'F', b'F', ..] => "webp",
        _ => "jpg",
    }
}

impl Art {
    pub fn new(runtime_dir: &Path) -> Self {
        Self {
            dir: runtime_dir.join(FOLDER),
            written: None,
            count: 0,
            current: None,
        }
    }

    /// The address of the cover: the one in the file, else a picture beside it.
    pub fn url(&mut self, media: &Path, embedded: Option<&Arc<Vec<u8>>>) -> Option<String> {
        if let Some(current) = &self.current
            && current.media == media
            && current.embedded.as_ref() == embedded
        {
            return current.url.clone();
        }
        let old = self.written.take();
        let url = match embedded {
            Some(bytes) => self.write(bytes),
            None => beside(media).and_then(|path| url(&path)),
        };
        remove(old);
        self.current = Some(Current {
            media: media.to_owned(),
            embedded: embedded.cloned(),
            url: url.clone(),
        });
        url
    }

    fn write(&mut self, bytes: &[u8]) -> Option<String> {
        self.count += 1;
        let name = format!("{}-{}.{}", std::process::id(), self.count, ending(bytes));
        let path = self.dir.join(name);
        let written = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)
            .and_then(|()| {
                let mut options = fs::OpenOptions::new();
                options.write(true).create(true).truncate(true).mode(0o600);
                options.open(&path)?.write_all(bytes)
            });
        if let Err(error) = written {
            eprintln!("dots-player: could not write the cover: {error}");
            return None;
        }
        self.written = Some(path.clone());
        url(&path)
    }
}

fn remove(path: Option<PathBuf>) {
    if let Some(path) = path {
        let _ = fs::remove_file(path);
    }
}

impl Drop for Art {
    fn drop(&mut self) {
        remove(self.written.take());
        // Only goes when no other player has a cover in it.
        let _ = fs::remove_dir(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("dots-player-art-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("My #1 songs")).unwrap();
            Self(dir)
        }

        fn songs(&self) -> PathBuf {
            self.0.join("My #1 songs")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn path(url: &str) -> PathBuf {
        glib::filename_from_uri(url).unwrap().0
    }

    #[test]
    fn should_write_the_cover_in_the_file_and_clean_up() {
        let scratch = Scratch::new("embedded");
        let mut art = Art::new(&scratch.0);
        let song = scratch.songs().join("a.flac");
        let picture = Arc::new(b"\x89PNG data".to_vec());
        let first = art.url(&song, Some(&picture)).unwrap();
        assert!(first.starts_with("file:///") && first.ends_with(".png"), "{first}");
        assert_eq!(fs::read(path(&first)).unwrap(), *picture);
        assert_eq!(art.url(&song, Some(&picture)).unwrap(), first);
        // Another picture gets another address, or the panel would keep showing the old one.
        let second = art.url(&song, Some(&Arc::new(b"other".to_vec()))).unwrap();
        assert_ne!(second, first);
        assert!(!path(&first).exists() && path(&second).exists());
        drop(art);
        assert!(!scratch.0.join(FOLDER).exists());
    }

    #[test]
    fn should_use_a_picture_beside_the_file() {
        let scratch = Scratch::new("beside");
        let mut art = Art::new(&scratch.0);
        let songs = scratch.songs();
        assert_eq!(art.url(&songs.join("a.flac"), None), None);
        fs::write(songs.join("Folder.PNG"), "f").unwrap();
        let folder = art.url(&songs.join("b.flac"), None).unwrap();
        assert!(folder.ends_with("/My%20%231%20songs/Folder.PNG"), "{folder}");
        fs::write(songs.join("cover.jpg"), "c").unwrap();
        let cover = art.url(&songs.join("c.flac"), None).unwrap();
        assert!(cover.ends_with("cover.jpg"));
        drop(art);
        assert!(songs.join("cover.jpg").exists());
    }
}
