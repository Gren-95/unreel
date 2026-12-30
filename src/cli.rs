//! The command line.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use crate::ctl::{self, Request};
use crate::pipeline::{MAX_SPEED, MIN_SPEED};
use crate::playlist::Repeat;
use crate::session::MAX_VOLUME;
use crate::start::Start;
use crate::timetext::parse_time;

pub const USAGE: &str = "usage: dots-player [OPTION]... [FILE|FOLDER]...
       dots-player ctl COMMAND
       dots-player --help | --version";

pub const HELP: &str = "Plays videos and music.

Playing:
  --shuffle              in another order each time
  --repeat one|all|off   the file, or the list
  --no-window            background music: sound files only, no window
  --start TIME           begin the first file there: 90, 1:30 or 1:02:03
  --no-resume            begin videos at the start, not where they were left
  --paused               begin paused
  --speed X              0.25 to 4; the pitch stays
  --volume PERCENT       0 to 130, for this time only
  --mute                 begin with the sound off
  --fullscreen           begin fullscreen

Tracks:
  --sub FILE             show this subtitle file with the first file
  --no-subs              begin without subtitles
  --sub-lang LANG[,..]   subtitles to prefer, such as et,en
  --audio-lang LANG[,..] sound to prefer

  --                     what follows are files, whatever they are called

Asking a player that runs:
  dots-player ctl [--music|--window] COMMAND
  play, pause, toggle, stop, next, previous, raise, quit
  seek TIME|+SECONDS|-SECONDS
  volume PERCENT|+PERCENT|-PERCENT
  speed X
  repeat one|all|off
  shuffle on|off
  fullscreen on|off|toggle
  open FILE|FOLDER
  status [--json]
Without --music or --window it is the player that plays, else the newest.";

#[derive(Debug)]
pub enum Cli {
    Version,
    Help,
    Play(Box<Options>),
    Control(Request),
}

#[derive(Debug, Default)]
pub struct Options {
    pub paths: Vec<PathBuf>,
    pub shuffle: bool,
    pub no_window: bool,
    pub start: Start,
}

/// `50` or `50%`, as 0.5.
pub fn percent(text: &str) -> Option<f64> {
    let percent: f64 = text.strip_suffix('%').unwrap_or(text).parse().ok()?;
    Some(percent / 100.0).filter(|volume| volume.is_finite())
}

pub fn volume(text: &str) -> Result<f64, String> {
    percent(text)
        .filter(|volume| (0.0..=MAX_VOLUME).contains(volume))
        .ok_or_else(|| format!("the volume is 0 to 130, not {text}"))
}

pub fn speed(text: &str) -> Result<f64, String> {
    let speed = text.strip_suffix('x').unwrap_or(text).parse().ok();
    speed
        .filter(|speed| (MIN_SPEED..=MAX_SPEED).contains(speed))
        .ok_or_else(|| format!("the speed is {MIN_SPEED} to {MAX_SPEED}, not {text}"))
}

pub fn repeat(text: &str) -> Result<Repeat, String> {
    match text {
        "one" => Ok(Repeat::One),
        "all" => Ok(Repeat::All),
        "off" => Ok(Repeat::Off),
        _ => Err(format!("repeat is one, all or off, not {text}")),
    }
}

fn languages(text: &str) -> Result<Vec<String>, String> {
    let all: Vec<String> = text.split(',').map(|code| code.trim().to_owned()).collect();
    let is_code = |code: &String| code.len() >= 2 && code.chars().all(|c| c.is_ascii_alphabetic() || c == '-');
    if all.iter().all(is_code) {
        Ok(all)
    } else {
        Err(format!("languages are codes such as et,en, not {text}"))
    }
}

/// `--name=value` as its two parts.
fn split_value(arg: &OsStr) -> (&OsStr, Option<&OsStr>) {
    let bytes = arg.as_bytes();
    match bytes.iter().position(|byte| *byte == b'=') {
        Some(at) if bytes.starts_with(b"--") => (
            OsStr::from_bytes(&bytes[..at]),
            Some(OsStr::from_bytes(&bytes[at + 1..])),
        ),
        _ => (arg, None),
    }
}

/// Takes an option without a value; false when there is none of that name.
fn take_switch(options: &mut Options, name: &str) -> bool {
    match name {
        "--shuffle" => options.shuffle = true,
        "--no-window" => options.no_window = true,
        "--no-resume" => options.start.is_fresh = true,
        "--paused" => options.start.is_paused = true,
        "--mute" => options.start.is_muted = true,
        "--fullscreen" => options.start.is_fullscreen = true,
        "--no-subs" => options.start.has_no_subtitles = true,
        _ => return false,
    }
    true
}

fn takes_value(name: &str) -> bool {
    matches!(
        name,
        "--start" | "--speed" | "--volume" | "--repeat" | "--sub" | "--sub-lang" | "--audio-lang"
    )
}

fn take_value(start: &mut Start, name: &str, value: &OsStr) -> Result<(), String> {
    if name == "--sub" {
        start.subtitles = Some(value.into());
        return Ok(());
    }
    let text = value
        .to_str()
        .ok_or_else(|| format!("{name} got something that is not text"))?;
    match name {
        "--start" => {
            let time = parse_time(text).ok_or_else(|| format!("a time is 90, 1:30 or 1:02:03, not {text}"))?;
            start.position = Some(time);
        }
        "--speed" => start.speed = Some(speed(text)?),
        "--volume" => start.volume = Some(volume(text)?),
        "--repeat" => start.repeat = repeat(text)?,
        "--audio-lang" => start.languages.sound = languages(text)?,
        _ => {
            start.languages.subtitles = languages(text)?;
            start.languages.are_subtitles_asked = true;
        }
    }
    Ok(())
}

/// What cannot go together, or is not there.
fn check(options: &Options) -> Result<(), String> {
    let start = &options.start;
    if options.no_window && options.paths.is_empty() {
        return Err("--no-window needs a file or folder to play".to_owned());
    }
    let is_for_window = start.is_fullscreen
        || start.has_no_subtitles
        || start.subtitles.is_some()
        || start.languages.are_subtitles_asked;
    if options.no_window && is_for_window {
        return Err("--no-window has no picture: leave out --fullscreen and what is about subtitles".to_owned());
    }
    if start.has_no_subtitles && start.subtitles.is_some() {
        return Err("--sub and --no-subs do not go together".to_owned());
    }
    match &start.subtitles {
        Some(file) if !file.is_file() => Err(format!("there is no subtitle file {}", file.display())),
        _ => Ok(()),
    }
}

/// Reads the arguments (without the program name).
pub fn parse(args: impl Iterator<Item = OsString>) -> Result<Cli, String> {
    let mut args = args.peekable();
    if args.next_if(|arg| arg == "ctl").is_some() {
        return ctl::parse(args).map(Cli::Control);
    }
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        if !arg.as_bytes().starts_with(b"-") {
            options.paths.push(arg.into());
            continue;
        }
        let (name, value) = split_value(&arg);
        let name = name.to_string_lossy();
        match (&*name, value) {
            ("--", None) => options.paths.extend(args.by_ref().map(PathBuf::from)),
            ("--version", None) => return Ok(Cli::Version),
            ("--help" | "-h", None) => return Ok(Cli::Help),
            (name, value) if takes_value(name) => {
                let value = value.map(OsStr::to_owned).or_else(|| args.next());
                let value = value.ok_or_else(|| format!("{name} needs a value"))?;
                take_value(&mut options.start, name, &value)?;
            }
            (name, None) if take_switch(&mut options, name) => {}
            _ => return Err(format!("unknown option {}", arg.to_string_lossy())),
        }
    }
    check(&options)?;
    Ok(Cli::Play(Box::new(options)))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn parsed(args: &[&str]) -> Result<Cli, String> {
        parse(args.iter().map(OsString::from))
    }

    fn options(args: &[&str]) -> Options {
        match parsed(args) {
            Ok(Cli::Play(options)) => *options,
            other => panic!("not options: {other:?}"),
        }
    }

    #[test]
    fn should_read_flags_and_paths() {
        let options = options(&["--shuffle", "--no-window", "/m"]);
        assert!(options.shuffle && options.no_window);
        assert_eq!(options.paths, [PathBuf::from("/m")]);
    }

    #[test]
    fn should_open_an_empty_window_without_arguments() {
        let options = options(&[]);
        assert!(options.paths.is_empty() && !options.shuffle && !options.no_window);
    }

    #[test]
    fn should_take_everything_after_two_dashes_as_a_path() {
        assert_eq!(options(&["--", "-x.mp4"]).paths, [PathBuf::from("-x.mp4")]);
    }

    #[test]
    fn should_name_an_unknown_option() {
        assert!(parsed(&["--bogus"]).unwrap_err().contains("--bogus"));
    }

    #[test]
    fn should_refuse_no_window_with_nothing_to_play() {
        assert!(parsed(&["--no-window"]).is_err());
    }

    #[test]
    fn should_know_the_version_flag() {
        assert!(matches!(parsed(&["--version"]), Ok(Cli::Version)));
    }

    #[test]
    fn should_read_how_to_start() {
        let start = options(&[
            "--start",
            "1:30",
            "--volume=50",
            "--speed",
            "1.5x",
            "--mute",
            "--paused",
            "a.mkv",
        ])
        .start;
        assert_eq!(start.position, Some(Duration::from_secs(90)));
        assert_eq!((start.volume, start.speed), (Some(0.5), Some(1.5)));
        assert!(start.is_muted && start.is_paused && !start.is_fullscreen);
        let start = options(&["--repeat=all", "--fullscreen", "--no-resume", "--sub-lang", "et,en"]).start;
        assert!(start.repeat == Repeat::All && start.is_fullscreen && start.is_fresh);
        assert_eq!(start.languages.subtitles, ["et", "en"]);
        assert_eq!(start.languages.sound, ["en"]);
    }

    #[test]
    fn should_say_what_is_wrong() {
        for (args, words) in [
            (vec!["--start", "soon"], "not soon"),
            (vec!["--start"], "needs a value"),
            (vec!["--volume", "200"], "0 to 130"),
            (vec!["--volume", "NaN"], "0 to 130"),
            (vec!["--speed", "9"], "0.25 to 4"),
            (vec!["--repeat", "twice"], "one, all or off"),
            (vec!["--sub-lang", "et,"], "et,en"),
            (vec!["--sub", "/nowhere/a.srt"], "/nowhere/a.srt"),
            (vec!["--mute=1"], "--mute=1"),
            (vec!["--no-window", "--fullscreen", "/m"], "no picture"),
        ] {
            let error = parsed(&args).unwrap_err();
            assert!(error.contains(words), "{args:?}: {error}");
        }
    }

    #[test]
    fn should_keep_names_with_an_equals_sign() {
        assert_eq!(options(&["a=b.mkv"]).paths, [PathBuf::from("a=b.mkv")]);
    }

    #[test]
    fn should_name_every_option_in_the_help() {
        for name in [
            "--shuffle",
            "--no-window",
            "--no-resume",
            "--paused",
            "--mute",
            "--fullscreen",
            "--no-subs",
        ] {
            assert!(
                HELP.contains(name) && take_switch(&mut Options::default(), name),
                "{name}"
            );
        }
        let named = HELP.split_whitespace().filter(|word| takes_value(word)).count();
        assert_eq!(named, 7);
    }
}
