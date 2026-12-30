//! The media interface, asked from outside with gdbus. Runs on a bus of its own: `dbus-run-session -- cargo test`.

use std::path::PathBuf;
use std::process::{Command as Run, Stdio};
use std::time::{Duration, Instant};

use dots_player::command::Command;
use dots_player::events::{PlayState, Tags};
use dots_player::mpris::{self, Handle, MprisError};
use dots_player::playlist::Repeat;
use dots_player::session::Status;
use dots_player::tracks::Tracks;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

fn assert_private_bus() {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    assert!(
        address.contains("/tmp/dbus-"),
        "not on a bus of its own; run it with: dbus-run-session -- cargo test"
    );
}

fn status() -> Status {
    Status {
        state: PlayState::Playing,
        path: Some(PathBuf::from("/v/Film.mkv")),
        tags: Tags::default(),
        position: Duration::from_secs(10),
        length: Some(Duration::from_secs(100)),
        volume: 1.0,
        muted: false,
        speed: 1.0,
        has_video: true,
        has_next: true,
        has_previous: false,
        shuffled: false,
        repeat: Repeat::Off,
        tracks: Tracks::default(),
        is_fullscreen: false,
        failure: None,
    }
}

struct Player {
    name: String,
    handle: Handle,
    commands: UnboundedReceiver<Command>,
}

impl Player {
    fn new(name: &str) -> Self {
        assert_private_bus();
        let (sender, commands) = unbounded_channel();
        let mut handle = mpris::serve(name, sender).unwrap();
        handle.update(&status());
        let player = Self {
            name: format!("org.mpris.MediaPlayer2.{name}"),
            handle,
            commands,
        };
        player.until_property("PlaybackStatus", "Playing");
        player
    }

    fn gdbus(&self, method: &str, args: &[&str]) -> Result<String, String> {
        let output = Run::new("gdbus")
            .args(["call", "--session", "--dest", &self.name, "--object-path"])
            .args(["/org/mpris/MediaPlayer2", "--method", method, "--"])
            .args(args)
            .output()
            .unwrap();
        if output.status.success() {
            Ok(String::from_utf8(output.stdout).unwrap())
        } else {
            Err(String::from_utf8(output.stderr).unwrap())
        }
    }

    fn property(&self, name: &str) -> String {
        let interface = "org.mpris.MediaPlayer2.Player";
        self.gdbus("org.freedesktop.DBus.Properties.Get", &[interface, name])
            .unwrap()
    }

    fn until_property(&self, name: &str, expected: &str) {
        let start = Instant::now();
        while !self.property(name).contains(expected) {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{name}: {}",
                self.property(name)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Calls a method and gives the command that came of it.
    fn asks(&mut self, method: &str, args: &[&str]) -> Option<Command> {
        self.gdbus(&format!("org.mpris.MediaPlayer2.{method}"), args).unwrap();
        self.commands.try_recv().ok()
    }
}

#[test]
fn should_hand_over_what_the_media_keys_ask() {
    let mut player = Player::new("dots_player.test_keys");
    for (method, command) in [
        ("Player.PlayPause", Command::PlayPause),
        ("Player.Play", Command::Play),
        ("Player.Pause", Command::Pause),
        ("Player.Next", Command::Next),
        ("Player.Previous", Command::Previous),
        ("Player.Stop", Command::Stop),
        ("Raise", Command::Raise),
        ("Quit", Command::Quit),
    ] {
        assert_eq!(player.asks(method, &[]), Some(command), "{method}");
    }
    assert_eq!(player.asks("Player.Seek", &["-5000000"]), Some(Command::SeekBy(-5.0)));
    let volume = ["org.mpris.MediaPlayer2.Player", "Volume", "<0.5>"];
    player.gdbus("org.freedesktop.DBus.Properties.Set", &volume).unwrap();
    assert_eq!(player.commands.try_recv().ok(), Some(Command::SetVolume(0.5)));
}

#[test]
fn should_jump_only_in_the_file_that_was_meant() {
    let mut player = Player::new("dots_player.test_position");
    let metadata = player.property("Metadata");
    let track = metadata
        .split('\'')
        .find(|part| part.starts_with("/org/"))
        .unwrap()
        .to_owned();
    let twenty = Command::SeekTo(Duration::from_secs(20));
    assert_eq!(player.asks("Player.SetPosition", &[&track, "20000000"]), Some(twenty));
    // Past the end and before the start are to be ignored.
    assert_eq!(player.asks("Player.SetPosition", &[&track, "200000000"]), None);
    assert_eq!(player.asks("Player.SetPosition", &[&track, "-1"]), None);
    player.handle.update(&Status {
        path: Some(PathBuf::from("/v/Next.mkv")),
        ..status()
    });
    player.until_property("Metadata", "Next");
    assert_eq!(player.asks("Player.SetPosition", &[&track, "20000000"]), None);
}

#[test]
fn should_open_local_files_only() {
    let mut player = Player::new("dots_player.test_open");
    let open = player.asks("Player.OpenUri", &["file:///a%20b.mkv"]);
    assert_eq!(open, Some(Command::Open(vec![PathBuf::from("/a b.mkv")])));
    let refused = player.gdbus("org.mpris.MediaPlayer2.Player.OpenUri", &["https://example.org/a.mkv"]);
    assert!(refused.is_err());
    assert!(player.commands.try_recv().is_err());
}

#[test]
fn should_tell_what_plays() {
    let mut player = Player::new("dots_player.test_status");
    assert!(player.property("CanControl").contains("true"));
    assert!(player.property("CanGoNext").contains("true") && player.property("CanGoPrevious").contains("false"));
    let metadata = player.property("Metadata");
    assert!(
        metadata.contains("'Film'") && metadata.contains("int64 100000000"),
        "{metadata}"
    );
    let tags = Tags {
        title: Some("Song".to_owned()),
        artist: Some("Someone".to_owned()),
        album: Some("Record".to_owned()),
        art: Some(std::sync::Arc::new(b"\x89PNG".to_vec())),
    };
    player.handle.update(&Status {
        tags,
        volume: 1.3,
        repeat: Repeat::All,
        state: PlayState::Paused,
        ..status()
    });
    player.until_property("PlaybackStatus", "Paused");
    player.until_property("Volume", "1.3");
    player.until_property("LoopStatus", "Playlist");
    let metadata = player.property("Metadata");
    for part in ["'Song'", "['Someone']", "'Record'", "file:///"] {
        assert!(metadata.contains(part), "{part} in {metadata}");
    }
}

#[test]
fn should_count_the_position_on_while_playing() {
    let mut player = Player::new("dots_player.test_count");
    let micros = |player: &Player| {
        let text = player.property("Position");
        text.trim_matches(|c: char| !c.is_ascii_digit())
            .rsplit(' ')
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    std::thread::sleep(Duration::from_millis(300));
    let playing = micros(&player);
    assert!((10_300_000..12_000_000).contains(&playing), "{playing}");
    player.handle.update(&Status {
        state: PlayState::Paused,
        ..status()
    });
    player.until_property("PlaybackStatus", "Paused");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(micros(&player), 10_000_000);
}

#[test]
fn should_send_a_signal_only_for_changes_and_jumps() {
    let mut player = Player::new("dots_player.test_signals");
    let mut monitor = Run::new("gdbus")
        .args(["monitor", "--session", "--dest", &player.name])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let paused = Status {
        state: PlayState::Paused,
        ..status()
    };
    player.handle.update(&paused);
    player.handle.update(&paused);
    player.handle.update(&Status {
        position: Duration::from_secs(50),
        ..paused
    });
    std::thread::sleep(Duration::from_millis(300));
    monitor.kill().unwrap();
    let output = String::from_utf8(monitor.wait_with_output().unwrap().stdout).unwrap();
    assert_eq!(output.matches("PropertiesChanged").count(), 1, "{output}");
    assert_eq!(output.matches("Seeked").count(), 1, "{output}");
    assert!(output.contains("50000000"), "{output}");
}

#[test]
fn should_refuse_a_name_that_is_taken() {
    let player = Player::new("dots_player.test_taken");
    let (sender, _commands) = unbounded_channel();
    assert!(matches!(
        mpris::serve("dots_player.test_taken", sender),
        Err(MprisError::Taken)
    ));
    drop(player);
    let (sender, _commands) = unbounded_channel();
    assert!(mpris::serve("dots_player.test_taken", sender).is_ok());
}
