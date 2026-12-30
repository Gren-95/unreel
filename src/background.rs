//! Music without a window: no graphics are started, and the media interface is the only way to talk to it.

use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::command::Command;
use crate::events::Event;
use crate::mpris::{self, Handle, MUSIC_NAME, MprisError};
use crate::pipeline::{Pipeline, Sinks};
use crate::playlist::Playlist;
use crate::session::{Effect, Session};
use crate::start::Start;
use crate::store::{self, Mode, Store};

/// Plays the list to its end. When background music is playing already, it is left alone and this one ends.
pub fn run(playlist: Playlist, sinks: Sinks, start: Start) -> Result<(), String> {
    let (sender, commands) = unbounded_channel();
    let media = match mpris::serve(MUSIC_NAME, sender) {
        Ok(media) => Some(media),
        Err(MprisError::Taken) => {
            println!("dots-player: already playing");
            return Ok(());
        }
        Err(error) => {
            eprintln!("dots-player: {error}");
            None
        }
    };
    let (pipeline, events) = Pipeline::new(sinks).map_err(|error| error.to_string())?;
    let store = Store::open(store::default_dir());
    let session = Session::start(pipeline, playlist, store, Mode::Background, start);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .and_then(|runtime| runtime.block_on(play(session, events, commands, media)))
        .map_err(|error| error.to_string())
}

async fn play(
    mut session: Session,
    mut events: UnboundedReceiver<Event>,
    mut commands: UnboundedReceiver<Command>,
    mut media: Option<Handle>,
) -> std::io::Result<()> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    loop {
        if let Some(media) = &mut media {
            media.update(&session.status());
        }
        let effects = tokio::select! {
            Some(event) = events.recv() => session.on_event(event),
            Some(command) = commands.recv() => session.apply(command),
            _ = terminate.recv() => session.apply(Command::Quit),
            _ = interrupt.recv() => session.apply(Command::Quit),
        };
        if effects.contains(&Effect::Close) {
            return Ok(());
        }
    }
}
