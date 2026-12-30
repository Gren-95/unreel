//! What is kept between launches: where each video was left, and the volume.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use crate::library;

const RESUME_FILE: &str = "resume.json";
const VOLUME_FILE: &str = "volume.json";
const MAX_ENTRIES: usize = 500;
/// A video left this early starts from the beginning.
const TOO_EARLY: Duration = Duration::from_secs(5);
/// A video left after this part of it counts as watched.
const WATCHED: f64 = 0.95;

/// Which player's volume: a window's, or the background music's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Window,
    Background,
}

impl Mode {
    fn key(self) -> &'static str {
        match self {
            Mode::Window => "window",
            Mode::Background => "background",
        }
    }
}

/// `$XDG_STATE_HOME/dots-player`, else `~/.local/state/dots-player`.
pub fn default_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state"))
        .join("dots-player")
}

/// The state folder. Files are read again for each call, as several windows may be open.
#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn open(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Where `path` was left, if it was left in the middle.
    pub fn resume(&self, path: &Path) -> Option<Duration> {
        self.entries()
            .into_iter()
            .find(|(entry, _)| entry == path)
            .map(|(_, at)| at)
    }

    pub fn remember(&mut self, path: &Path, position: Duration, length: Duration) -> io::Result<()> {
        if !library::is_video(path) {
            return Ok(());
        }
        let is_worth_keeping = position >= TOO_EARLY && position < length.mul_f64(WATCHED);
        self.replace(path, is_worth_keeping.then_some(position))
    }

    pub fn forget(&mut self, path: &Path) -> io::Result<()> {
        self.replace(path, None)
    }

    pub fn volume(&self, mode: Mode) -> f64 {
        self.read(VOLUME_FILE)
            .get(mode.key())
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0)
    }

    pub fn set_volume(&mut self, mode: Mode, volume: f64) -> io::Result<()> {
        let _lock = self.lock()?;
        let mut value = self.read(VOLUME_FILE);
        if !value.is_object() {
            value = json!({});
        }
        value[mode.key()] = json!(volume.clamp(0.0, 1.0));
        self.write(VOLUME_FILE, &value)
    }

    /// Puts `path` last with a new position, or takes it out.
    fn replace(&mut self, path: &Path, position: Option<Duration>) -> io::Result<()> {
        let _lock = self.lock()?;
        let mut entries = self.entries();
        let count = entries.len();
        entries.retain(|(entry, _)| entry != path);
        if position.is_none() && entries.len() == count {
            return Ok(());
        }
        entries.extend(position.map(|at| (path.to_owned(), at)));
        let oldest_kept = entries.len().saturating_sub(MAX_ENTRIES);
        let list = entries[oldest_kept..]
            .iter()
            .map(|(path, at)| json!({ "path": path_value(path), "at": at.as_secs_f64() }))
            .collect();
        self.write(RESUME_FILE, &Value::Array(list))
    }

    /// Path and position of each entry, oldest first; entries that make no sense are left out.
    fn entries(&self) -> Vec<(PathBuf, Duration)> {
        let value = self.read(RESUME_FILE);
        let entry = |entry: &Value| {
            let at = Duration::try_from_secs_f64(entry.get("at")?.as_f64()?).ok()?;
            Some((value_path(entry.get("path")?)?, at))
        };
        value
            .as_array()
            .map(|list| list.iter().filter_map(entry).collect())
            .unwrap_or_default()
    }

    /// A missing or damaged file reads as nothing.
    fn read(&self, name: &str) -> Value {
        fs::read(self.dir.join(name))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(Value::Null)
    }

    /// Held while a file is read, changed and written, so two windows do not undo each other's changes.
    fn lock(&self) -> io::Result<File> {
        fs::create_dir_all(&self.dir)?;
        let file = private().open(self.dir.join("lock"))?;
        file.lock()?;
        Ok(file)
    }

    /// Written beside the file and then moved over it, so it is never half written.
    fn write(&self, name: &str, value: &Value) -> io::Result<()> {
        let temporary = self.dir.join(format!("{name}.new"));
        private()
            .truncate(true)
            .open(&temporary)?
            .write_all(value.to_string().as_bytes())?;
        fs::rename(temporary, self.dir.join(name))
    }
}

fn private() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).create(true).mode(0o600);
    options
}

/// A path as text, or as its bytes when it is not UTF-8.
fn path_value(path: &Path) -> Value {
    match path.to_str() {
        Some(text) => json!(text),
        None => json!(path.as_os_str().as_bytes()),
    }
}

fn value_path(value: &Value) -> Option<PathBuf> {
    if let Some(text) = value.as_str() {
        return Some(PathBuf::from(text));
    }
    let bytes = value
        .as_array()?
        .iter()
        .map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
        .collect::<Option<Vec<u8>>>()?;
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    const HOUR: Duration = Duration::from_secs(3600);
    const MINUTE: Duration = Duration::from_secs(60);

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("dots-player-store-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn store(&self) -> Store {
            Store::open(self.0.clone())
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn should_find_a_position_again_after_reopening() {
        let dir = Scratch::new("reopen");
        let film = Path::new("/v/film.mkv");
        dir.store().remember(film, MINUTE, HOUR).unwrap();
        assert_eq!(dir.store().resume(film), Some(MINUTE));
        assert_eq!(dir.store().resume(Path::new("/v/other.mkv")), None);
        let mode = std::fs::metadata(dir.0.join("resume.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn should_forget_a_video_that_is_nearly_over() {
        let dir = Scratch::new("over");
        let film = Path::new("/v/film.mkv");
        let mut store = dir.store();
        store.remember(film, MINUTE, HOUR).unwrap();
        store.remember(film, HOUR.mul_f64(0.95), HOUR).unwrap();
        assert_eq!(store.resume(film), None);
    }

    #[test]
    fn should_not_keep_the_first_seconds_or_music() {
        let dir = Scratch::new("short");
        let mut store = dir.store();
        store
            .remember(Path::new("/v/film.mkv"), Duration::from_secs(4), HOUR)
            .unwrap();
        store.remember(Path::new("/m/song.flac"), MINUTE, HOUR).unwrap();
        assert_eq!(store.resume(Path::new("/v/film.mkv")), None);
        assert_eq!(store.resume(Path::new("/m/song.flac")), None);
    }

    #[test]
    fn should_drop_the_oldest_past_the_limit() {
        let dir = Scratch::new("limit");
        let mut store = dir.store();
        for index in 0..=MAX_ENTRIES {
            store
                .remember(&PathBuf::from(format!("/v/{index}.mkv")), MINUTE, HOUR)
                .unwrap();
        }
        assert_eq!(store.resume(Path::new("/v/0.mkv")), None);
        assert_eq!(store.resume(Path::new("/v/1.mkv")), Some(MINUTE));
        assert_eq!(store.resume(Path::new("/v/500.mkv")), Some(MINUTE));
    }

    #[test]
    fn should_keep_the_volume_of_each_mode_but_never_above_full() {
        let dir = Scratch::new("volume");
        assert_eq!(dir.store().volume(Mode::Window), 1.0);
        dir.store().set_volume(Mode::Window, 1.3).unwrap();
        dir.store().set_volume(Mode::Background, 0.4).unwrap();
        assert_eq!(dir.store().volume(Mode::Window), 1.0);
        assert_eq!(dir.store().volume(Mode::Background), 0.4);
    }

    #[test]
    fn should_start_over_from_a_damaged_file() {
        let dir = Scratch::new("damaged");
        std::fs::create_dir_all(&dir.0).unwrap();
        for text in ["{not json", "[{\"path\":3}]", "{\"window\":\"loud\"}"] {
            std::fs::write(dir.0.join("resume.json"), text).unwrap();
            std::fs::write(dir.0.join("volume.json"), text).unwrap();
            assert_eq!(dir.store().resume(Path::new("/v/film.mkv")), None);
            assert_eq!(dir.store().volume(Mode::Window), 1.0);
            dir.store().remember(Path::new("/v/film.mkv"), MINUTE, HOUR).unwrap();
            assert_eq!(dir.store().resume(Path::new("/v/film.mkv")), Some(MINUTE));
        }
    }

    #[test]
    fn should_keep_what_another_window_wrote() {
        let dir = Scratch::new("two");
        let (mut one, mut two) = (dir.store(), dir.store());
        one.remember(Path::new("/v/a.mkv"), MINUTE, HOUR).unwrap();
        two.remember(Path::new("/v/b.mkv"), MINUTE, HOUR).unwrap();
        one.forget(Path::new("/v/none.mkv")).unwrap();
        assert_eq!(dir.store().resume(Path::new("/v/a.mkv")), Some(MINUTE));
        assert_eq!(dir.store().resume(Path::new("/v/b.mkv")), Some(MINUTE));
    }

    #[test]
    fn should_tell_names_apart_that_are_not_utf8() {
        let dir = Scratch::new("bytes");
        let odd = Path::new(OsStr::from_bytes(b"/v/\xff.mkv"));
        dir.store().remember(odd, MINUTE, HOUR).unwrap();
        assert_eq!(dir.store().resume(odd), Some(MINUTE));
        assert_eq!(dir.store().resume(Path::new(OsStr::from_bytes(b"/v/\xfe.mkv"))), None);
    }
}
