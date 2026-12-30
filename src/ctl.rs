//! `dots-player ctl`: asks a player that runs, over the media interface.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use gstreamer::glib;
use mpris_server::zbus::{self, Connection, Proxy, fdo, names::OwnedBusName};

use crate::cli;
use crate::mpris::MUSIC_NAME;
use crate::playlist::Repeat;
use crate::report::Report;
use crate::timetext::parse_time;

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
/// How long the player may take to answer.
const PATIENCE: Duration = Duration::from_secs(3);

/// Which player is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Any,
    Music,
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    To(f64),
    /// More, or less when negative.
    By(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// A method of the player without arguments.
    Player(&'static str),
    /// The same of the program.
    Program(&'static str),
    /// In seconds.
    Seek(Change),
    /// 1.0 is 100%.
    Volume(Change),
    Speed(f64),
    Repeat(Repeat),
    Shuffle(bool),
    /// `None` for the other way.
    Fullscreen(Option<bool>),
    Open(PathBuf),
    Status {
        is_json: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub which: Which,
    pub ask: Ask,
}

/// `+5` and `-5` change, `5` sets.
fn change(text: &str, read: impl Fn(&str) -> Option<f64>) -> Option<Change> {
    match text.as_bytes().first()? {
        b'+' => read(&text[1..]).map(Change::By),
        b'-' => read(&text[1..]).map(|value| Change::By(-value)),
        _ => read(text).map(Change::To),
    }
}

fn is_on(text: &str) -> Result<bool, String> {
    match text {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("it is on or off, not {text}")),
    }
}

fn without_value(command: &str) -> Option<Ask> {
    Some(match command {
        "play" => Ask::Player("Play"),
        "pause" => Ask::Player("Pause"),
        "toggle" => Ask::Player("PlayPause"),
        "stop" => Ask::Player("Stop"),
        "next" => Ask::Player("Next"),
        "previous" => Ask::Player("Previous"),
        "raise" => Ask::Program("Raise"),
        "quit" => Ask::Program("Quit"),
        "status" => Ask::Status { is_json: false },
        _ => return None,
    })
}

fn with_value(command: &str, value: &str) -> Result<Ask, String> {
    let wrong = || format!("{command} cannot be {value}");
    Ok(match command {
        "status" if value == "--json" => Ask::Status { is_json: true },
        "seek" => {
            let seconds = |text: &str| parse_time(text).map(|time| time.as_secs_f64());
            Ask::Seek(change(value, seconds).ok_or_else(wrong)?)
        }
        "volume" => match change(value, cli::percent).ok_or_else(wrong)? {
            Change::To(_) => Ask::Volume(Change::To(cli::volume(value)?)),
            by => Ask::Volume(by),
        },
        "speed" => Ask::Speed(cli::speed(value)?),
        "repeat" => Ask::Repeat(cli::repeat(value)?),
        "shuffle" => Ask::Shuffle(is_on(value)?),
        "fullscreen" if value == "toggle" => Ask::Fullscreen(None),
        "fullscreen" => Ask::Fullscreen(Some(is_on(value)?)),
        _ if without_value(command).is_some() => return Err(format!("{command} takes nothing after it")),
        _ => return Err(format!("unknown command {command}")),
    })
}

/// Reads what follows `ctl`.
pub fn parse(args: impl Iterator<Item = OsString>) -> Result<Request, String> {
    let mut which = Which::Any;
    let mut words = Vec::new();
    for arg in args {
        match arg.to_str() {
            Some("--music") if words.is_empty() => which = Which::Music,
            Some("--window") if words.is_empty() => which = Which::Window,
            _ => words.push(arg),
        }
    }
    let command = words
        .first()
        .ok_or("ctl needs a command")?
        .to_string_lossy()
        .into_owned();
    let ask = match words.as_slice() {
        [_] if command == "open" => return Err("open needs a file or folder".to_owned()),
        [_] => without_value(&command).ok_or_else(|| match with_value(&command, "") {
            Err(error) if error.starts_with("unknown") => error,
            _ => format!("{command} needs a value"),
        })?,
        [_, path] if command == "open" => {
            let path = std::path::absolute(path).map_err(|error| error.to_string())?;
            if !path.exists() {
                return Err(format!("there is no {}", path.display()));
            }
            Ask::Open(path)
        }
        [_, value] => with_value(&command, &value.to_string_lossy())?,
        _ => return Err(format!("too much after {command}")),
    };
    Ok(Request { which, ask })
}

/// Asks, and prints the status when that is what was asked for.
pub fn run(request: &Request) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let answer = runtime.block_on(async { tokio::time::timeout(PATIENCE, ask(request)).await });
    match answer {
        Ok(Ok(Some(text))) => println!("{text}"),
        Ok(Ok(None)) => {}
        Ok(Err(error)) => return Err(error),
        Err(_) => return Err("the player does not answer".to_owned()),
    }
    Ok(())
}

async fn proxy(bus: &Connection, name: &str, interface: &'static str) -> zbus::Result<Proxy<'static>> {
    // Read once and gone, so nothing has to be kept up to date.
    zbus::proxy::Builder::new(bus)
        .destination(name.to_owned())
        .path(PATH)
        .interface(interface)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

fn is_meant(name: &str, which: Which) -> bool {
    let is_music = name == MUSIC_NAME;
    name.starts_with("dots_player.")
        && match which {
            Which::Any => true,
            Which::Music => is_music,
            Which::Window => !is_music,
        }
}

/// The number of a window's process: a higher one is newer, near enough.
fn age(name: &str) -> u32 {
    let digits = name.trim_start_matches(|letter: char| !letter.is_ascii_digit());
    digits.parse().unwrap_or(0)
}

/// The player that plays, else the newest.
async fn find(bus: &Connection, which: Which) -> zbus::Result<Option<String>> {
    let names: Vec<OwnedBusName> = fdo::DBusProxy::new(bus).await?.list_names().await?;
    let mut found = Vec::new();
    for name in names {
        let Some(short) = name
            .as_str()
            .strip_prefix(PREFIX)
            .filter(|short| is_meant(short, which))
        else {
            continue;
        };
        let status: zbus::Result<String> = proxy(bus, &name, PLAYER).await?.get_property("PlaybackStatus").await;
        // One that has just closed is passed over.
        if let Ok(status) = status {
            found.push((status == "Playing", age(short), name.to_string()));
        }
    }
    Ok(found.into_iter().max().map(|(_, _, name)| name))
}

async fn ask(request: &Request) -> Result<Option<String>, String> {
    let failed = |error: zbus::Error| format!("could not ask the player: {error}");
    let bus = Connection::session().await.map_err(failed)?;
    let name = find(&bus, request.which).await.map_err(failed)?;
    let name = name.ok_or("no player is running")?;
    let player = proxy(&bus, &name, PLAYER).await.map_err(failed)?;
    let program = proxy(&bus, &name, ROOT).await.map_err(failed)?;
    tell(&player, &program, &request.ask).await.map_err(failed)
}

async fn tell(player: &Proxy<'_>, program: &Proxy<'_>, ask: &Ask) -> zbus::Result<Option<String>> {
    match ask {
        Ask::Player(method) => drop(player.call_method(*method, &()).await?),
        Ask::Program(method) => drop(program.call_method(*method, &()).await?),
        Ask::Seek(Change::By(seconds)) => drop(player.call_method("Seek", &((seconds * 1e6) as i64,)).await?),
        Ask::Seek(Change::To(seconds)) => {
            let report = Report::read(player, program).await?;
            let track = zbus::ObjectPath::try_from(report.track)?;
            let position = (seconds.min(report.length.unwrap_or(f64::MAX)) * 1e6) as i64;
            player.call_method("SetPosition", &(track, position)).await?;
        }
        Ask::Volume(change) => {
            let volume = match change {
                Change::To(volume) => *volume,
                Change::By(volume) => player.get_property::<f64>("Volume").await? + volume,
            };
            player.set_property("Volume", volume.max(0.0)).await?;
        }
        Ask::Speed(speed) => player.set_property("Rate", *speed).await?,
        Ask::Shuffle(is_on) => player.set_property("Shuffle", *is_on).await?,
        Ask::Repeat(repeat) => {
            let name = match repeat {
                Repeat::Off => "None",
                Repeat::One => "Track",
                Repeat::All => "Playlist",
            };
            player.set_property("LoopStatus", name).await?;
        }
        Ask::Fullscreen(is_on) => {
            let is_on = match is_on {
                Some(is_on) => *is_on,
                None => !program.get_property::<bool>("Fullscreen").await?,
            };
            program.set_property("Fullscreen", is_on).await?;
        }
        Ask::Open(path) => {
            let uri = glib::filename_to_uri(path, None).map_err(|error| zbus::Error::Failure(error.to_string()))?;
            player.call_method("OpenUri", &(uri.as_str(),)).await?;
        }
        Ask::Status { is_json } => {
            let report = Report::read(player, program).await?;
            return Ok(Some(if *is_json { report.json() } else { report.text() }));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &str) -> Result<Request, String> {
        parse(words.split_whitespace().map(OsString::from))
    }

    fn ask(words: &str) -> Ask {
        read(words).unwrap().ask
    }

    #[test]
    fn should_read_commands() {
        assert_eq!(ask("toggle"), Ask::Player("PlayPause"));
        assert_eq!(ask("seek 1:30"), Ask::Seek(Change::To(90.0)));
        assert_eq!(ask("seek -30"), Ask::Seek(Change::By(-30.0)));
        assert_eq!(ask("volume 40"), Ask::Volume(Change::To(0.4)));
        assert_eq!(ask("volume +5%"), Ask::Volume(Change::By(0.05)));
        assert_eq!(ask("fullscreen toggle"), Ask::Fullscreen(None));
        assert_eq!(ask("shuffle off"), Ask::Shuffle(false));
        assert_eq!(ask("status --json"), Ask::Status { is_json: true });
        assert_eq!(read("--music next").unwrap().which, Which::Music);
        assert_eq!(ask("open /tmp"), Ask::Open(PathBuf::from("/tmp")));
    }

    #[test]
    fn should_say_what_is_wrong() {
        for (words, expected) in [
            ("", "needs a command"),
            ("dance", "unknown command dance"),
            ("dance now", "unknown command dance"),
            ("seek", "seek needs a value"),
            ("open", "open needs a file or folder"),
            ("open /nowhere/a.mkv", "there is no /nowhere/a.mkv"),
            ("seek soon", "seek cannot be soon"),
            ("volume 200", "0 to 130"),
            ("next 3", "next takes nothing after it"),
            ("seek 1 2", "too much after seek"),
        ] {
            let error = read(words).unwrap_err();
            assert!(error.contains(expected), "{words}: {error}");
        }
    }

    #[test]
    fn should_tell_music_and_windows_apart() {
        let window = crate::mpris::window_name(4321);
        assert!(is_meant(&window, Which::Any) && is_meant(&window, Which::Window) && !is_meant(&window, Which::Music));
        assert!(is_meant(MUSIC_NAME, Which::Music) && !is_meant(MUSIC_NAME, Which::Window));
        assert!(!is_meant("firefox.instance1", Which::Any));
        assert_eq!((age(&window), age(MUSIC_NAME)), (4321, 0));
    }
}
