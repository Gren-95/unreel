//! The command line.

use std::ffi::OsString;
use std::path::PathBuf;

pub const USAGE: &str = "usage: dots-player [--shuffle] [--no-window] [FILE|FOLDER]... | --version";

#[derive(Debug)]
pub enum Cli {
    Version,
    Play(Options),
}

#[derive(Debug, Default)]
pub struct Options {
    pub paths: Vec<PathBuf>,
    pub shuffle: bool,
    pub no_window: bool,
}

/// Reads the arguments (without the program name).
pub fn parse(args: impl Iterator<Item = OsString>) -> Result<Cli, String> {
    let mut options = Options::default();
    let mut only_paths = false;
    for arg in args {
        match arg.to_str() {
            _ if only_paths => options.paths.push(arg.into()),
            Some("--") => only_paths = true,
            Some("--version") => return Ok(Cli::Version),
            Some("--shuffle") => options.shuffle = true,
            Some("--no-window") => options.no_window = true,
            Some(flag) if flag.starts_with('-') => return Err(format!("unknown option {flag}")),
            _ => options.paths.push(arg.into()),
        }
    }
    if options.no_window && options.paths.is_empty() {
        return Err("--no-window needs a file or folder to play".to_owned());
    }
    Ok(Cli::Play(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Result<Cli, String> {
        parse(args.iter().map(OsString::from))
    }

    fn options(args: &[&str]) -> Options {
        match parsed(args) {
            Ok(Cli::Play(options)) => options,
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
}
