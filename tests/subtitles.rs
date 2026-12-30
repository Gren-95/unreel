//! Subtitles and tracks with real files.

mod clips;
mod player;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clips::Scratch;
use dots_player::events::Event;
use dots_player::tracks::Tracks;
use player::Player;

const TEXT_AT: Duration = Duration::from_millis(1500);
const SRT: &str = "1\n00:00:01,000 --> 00:00:02,000\nHELLO WORLD\n";

/// Whether a subtitle shows at the time of the picture.
fn has_text(player: &Player) -> bool {
    let start = Instant::now();
    // Lines that come with the video may arrive just after its picture.
    while start.elapsed() < Duration::from_millis(500) {
        if player
            .pipeline
            .subtitles()
            .overlay(player.pipeline.position(), (1280, 720))
            .is_some()
        {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn tracks(player: &mut Player) -> Tracks {
    let seen = player.until(|event| matches!(event, Event::Ready { .. }));
    seen.into_iter()
        .rev()
        .find_map(|event| match event {
            Event::Tracks(tracks) => Some(tracks),
            _ => None,
        })
        .expect("tracks before ready")
}

/// A still video at a second and a half, where the subtitle shows.
fn open(film: &Path, subtitles: &[PathBuf]) -> (Player, Tracks) {
    let mut player = Player::open_with(film, subtitles, TEXT_AT);
    player.pipeline.pause();
    let tracks = tracks(&mut player);
    (player, tracks)
}

fn still_film(dir: &Path) -> PathBuf {
    clips::make(
        "videotestsrc pattern=black num-buffers=75 ! video/x-raw,width=320,height=240,framerate=25/1 ! \
         vp8enc deadline=1 keyframe-max-dist=10 ! matroskamux ! filesink name=out",
        &dir.join("Film.mkv"),
    )
}

/// A film with two subtitle streams: English at 1 to 2 s, German at 0 to 1 s. It has one key frame, at the start: a
/// jump reads on from the key frame before it, and lines from before that are not read again.
fn film_with_streams(dir: &Path) -> PathBuf {
    let (english, german) = (dir.join("1.srt"), dir.join("2.srt"));
    std::fs::write(&english, SRT).unwrap();
    std::fs::write(&german, "1\n00:00:00,000 --> 00:00:01,000\nHALLO\n").unwrap();
    clips::make(
        &format!(
            "videotestsrc num-buffers=75 ! video/x-raw,width=320,height=240,framerate=25/1 ! \
             vp8enc deadline=1 keyframe-max-dist=100 ! queue ! matroskamux name=mux ! filesink name=out \
             filesrc location={} ! subparse ! taginject tags=language-code=de scope=stream ! queue ! mux. \
             filesrc location={} ! subparse ! taginject tags=language-code=en scope=stream ! queue ! mux.",
            german.display(),
            english.display()
        ),
        &dir.join("Streams.mkv"),
    )
}

#[test]
fn should_show_a_subtitle_file_and_hide_it_again() {
    let dir = Scratch::new("srt");
    let film = still_film(&dir.0);
    assert!(!has_text(&open(&film, &[]).0));
    let srt = dir.0.join("Film.en.srt");
    std::fs::write(&srt, SRT).unwrap();
    let (player, tracks) = open(&film, &[srt]);
    assert_eq!((tracks.subtitles.len(), tracks.subtitle), (1, Some(0)));
    assert_eq!(tracks.subtitles[0].label, "Film.en.srt");
    assert!(has_text(&player));
    player.pipeline.select_subtitle(None);
    assert!(!has_text(&player));
    player.pipeline.select_subtitle(Some(0));
    assert!(has_text(&player));
}

#[test]
fn should_switch_between_subtitle_files() {
    let dir = Scratch::new("files");
    let film = still_film(&dir.0);
    let (one, two) = (dir.0.join("Film.a.srt"), dir.0.join("Film.b.srt"));
    std::fs::write(&one, SRT).unwrap();
    std::fs::write(&two, "").unwrap();
    let (player, tracks) = open(&film, &[one, two]);
    assert_eq!((tracks.subtitles.len(), tracks.subtitle), (2, Some(0)));
    assert!(has_text(&player));
    player.pipeline.select_subtitle(Some(1));
    assert!(!has_text(&player));
    player.pipeline.select_subtitle(Some(0));
    assert!(has_text(&player));
}

#[test]
fn should_show_the_streams_of_the_file_and_switch() {
    let dir = Scratch::new("streams");
    let film = film_with_streams(&dir.0);
    let (player, tracks) = open(&film, &[]);
    let languages: Vec<_> = tracks.subtitles.iter().map(|track| track.language.as_deref()).collect();
    let find = |wanted| languages.iter().position(|language| *language == Some(wanted));
    let (english, german) = (find("en").unwrap(), find("de").unwrap());
    assert_eq!(tracks.subtitle, Some(english), "{tracks:?}");
    assert!(has_text(&player), "{tracks:?}");
    player.pipeline.select_subtitle(Some(german));
    player.settle();
    assert!(!has_text(&player));
    player.pipeline.seek(Duration::from_millis(500));
    player.settle();
    assert!(has_text(&player));
    player.pipeline.select_subtitle(Some(english));
    player.settle();
    assert!(!has_text(&player));
    player.pipeline.seek(TEXT_AT);
    player.settle();
    assert!(has_text(&player));
}

#[test]
fn should_start_with_english_sound_and_switch() {
    let dir = Scratch::new("sound-tracks");
    let sound = |language: &str| {
        format!(
            "audiotestsrc num-buffers=50 samplesperbuffer=1920 ! audio/x-raw,rate=48000 ! audioconvert ! \
             vorbisenc ! taginject tags=language-code={language} scope=stream ! queue ! mux. "
        )
    };
    let film = clips::make(
        &format!(
            "videotestsrc num-buffers=50 ! video/x-raw,width=160,height=120,framerate=25/1 ! vp8enc deadline=1 ! \
             queue ! matroskamux name=mux ! filesink name=out {} {}",
            sound("de"),
            sound("en")
        ),
        &dir.0.join("a.mkv"),
    );
    let mut player = Player::open(&film);
    player.pipeline.pause();
    let tracks = tracks(&mut player);
    let languages: Vec<_> = tracks.audio.iter().map(|track| track.language.as_deref()).collect();
    assert_eq!(languages.len(), 2);
    let english = languages.iter().position(|language| *language == Some("en")).unwrap();
    assert_eq!(tracks.sound, Some(english));
    player.pipeline.select_audio(1 - english);
    let seen = player.until(|event| matches!(event, Event::Tracks(tracks) if tracks.sound == Some(1 - english)));
    assert!(!seen.is_empty());
}

#[test]
fn should_prefer_an_english_subtitle_file() {
    let dir = Scratch::new("englishfile");
    let film = still_film(&dir.0);
    let files = ["Film.de.srt", "Film.en.forced.srt"].map(|name| {
        let file = dir.0.join(name);
        std::fs::write(&file, SRT).unwrap();
        file
    });
    let (_player, tracks) = open(&film, &files);
    let shown = &tracks.subtitles[tracks.subtitle.unwrap()];
    assert_eq!(shown.label, "Film.en.forced.srt");
}
