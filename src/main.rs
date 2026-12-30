//! dots-player: plays videos and music, with media keys. See README.md.

use std::cell::RefCell;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use dots_player::app::App;
use dots_player::cli::{self, Cli, Options};
use dots_player::pipeline::{Pipeline, Sinks};
use dots_player::playlist::Playlist;
use dots_player::session::Session;
use dots_player::store::{self, Mode, Store};
use dots_player::{background, ctl, library, style};

fn playlist(options: &Options) -> Playlist {
    let mut files = library::expand(&options.paths);
    if options.no_window {
        files.retain(|path| library::is_audio(path));
    }
    let mut playlist = Playlist::new(files);
    if options.shuffle {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |time| time.as_nanos() as u64);
        playlist.select(seed as usize % playlist.items().len().max(1));
        playlist.set_shuffle(true, seed);
    }
    playlist
}

fn play(options: Options) -> Result<(), String> {
    let playlist = playlist(&options);
    if playlist.items().is_empty() && !options.paths.is_empty() {
        return Err("there is nothing to play in there".to_owned());
    }
    let sinks = match options.no_window {
        _ if cfg!(feature = "silent") => Sinks::Test,
        true => Sinks::AudioOnly,
        false => Sinks::Window,
    };
    if options.no_window {
        return background::run(playlist, sinks, options.start);
    }
    let (pipeline, events) = Pipeline::new(sinks).map_err(|error| error.to_string())?;
    let store = Store::open(store::default_dir());
    let session = Session::start(pipeline, playlist, store, Mode::Window, options.start);
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    // iced asks for a function it could call again, but calls it once.
    let app = RefCell::new(Some(App::new(session, events, home)));
    iced::daemon(
        move || app.borrow_mut().take().expect("only started once"),
        App::update,
        App::view,
    )
    .title(App::title)
    .theme(App::theme)
    .subscription(App::subscription)
    .default_font(style::FONT)
    .run()
    .map_err(|error| error.to_string())
}

fn main() -> ExitCode {
    let result = match cli::parse(std::env::args_os().skip(1)) {
        Ok(Cli::Version) => {
            println!("dots-player {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(Cli::Help) => {
            println!("{}\n\n{}", cli::USAGE, cli::HELP);
            return ExitCode::SUCCESS;
        }
        Ok(Cli::Control(request)) => ctl::run(&request),
        Ok(Cli::Play(options)) => play(*options),
        Err(error) => {
            eprintln!("dots-player: {error}\n{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("dots-player: {error}");
            ExitCode::FAILURE
        }
    }
}
