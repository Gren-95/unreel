//! Draws a file and nothing else, to look at the colours and measure: `show FILE [SECONDS] [START]`.
//! With `SOUND=1` it is heard too, and says when the picture turns white, to compare with a beep.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dots_player::events::Event;
use dots_player::frame::Frame;
use dots_player::library;
use dots_player::pipeline::{Pipeline, Sinks};
use dots_player::video;
use iced::futures::{SinkExt, Stream};
use tokio::sync::mpsc::UnboundedReceiver;

static EVENTS: Mutex<Option<UnboundedReceiver<Event>>> = Mutex::new(None);

#[derive(Debug, Clone)]
enum Message {
    Player(Event),
    Tick,
}

struct Show {
    pipeline: Pipeline,
    frame: Option<Arc<Frame>>,
    seconds: f64,
    since: Instant,
    cpu: f64,
    shown: Vec<Instant>,
    is_white: bool,
}

fn has_sound() -> bool {
    std::env::var_os("SOUND").is_some()
}

fn say_when_white(show: &mut Show) {
    let Some(frame) = &show.frame else { return };
    let is_white = frame.color_at(0.5, 0.5)[1] > 0.8;
    if is_white && !show.is_white {
        let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs_f64();
        println!("white {now:.3} {:.3}", frame.time().as_secs_f64());
    }
    show.is_white = is_white;
}

fn cpu_seconds() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let fields: Vec<&str> = stat.rsplit(')').next().unwrap_or_default().split_whitespace().collect();
    fields[11..13]
        .iter()
        .filter_map(|field| field.parse::<f64>().ok())
        .sum::<f64>()
        / 100.0
}

fn open() -> Show {
    let args: Vec<String> = std::env::args().collect();
    let number = |index: usize| args.get(index).and_then(|text| text.parse().ok());
    let path = PathBuf::from(&args[1]);
    let (pipeline, events) = Pipeline::new(if has_sound() { Sinks::Window } else { Sinks::Test }).expect("a pipeline");
    *EVENTS.lock().unwrap() = Some(events);
    let start = Duration::from_secs_f64(number(3).unwrap_or(0.0));
    pipeline.open(Path::new(&path), &library::subtitles_for(&path), start);
    Show {
        pipeline,
        frame: None,
        seconds: number(2).unwrap_or(8.0),
        since: Instant::now(),
        cpu: cpu_seconds(),
        shown: Vec::new(),
        is_white: false,
    }
}

fn update(show: &mut Show, message: Message) {
    match message {
        Message::Player(Event::Frame) => {
            if let Some(frame) = video::next_frame(&show.pipeline.frames()) {
                show.frame = Some(frame);
                show.shown.push(Instant::now());
                if has_sound() {
                    say_when_white(show);
                }
            }
        }
        Message::Player(Event::Ready { .. }) => {
            show.since = Instant::now();
            show.cpu = cpu_seconds();
            show.shown.clear();
        }
        Message::Player(event) => println!("{event:?}"),
        Message::Tick if show.since.elapsed().as_secs_f64() > show.seconds => {
            let wall = show.since.elapsed().as_secs_f64();
            let mut gaps: Vec<f64> = show
                .shown
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).as_secs_f64() * 1e3)
                .collect();
            gaps.sort_by(f64::total_cmp);
            let at = |part: f64| {
                gaps.get((gaps.len().saturating_sub(1) as f64 * part) as usize)
                    .copied()
                    .unwrap_or(0.0)
            };
            println!(
                "{:.1} frames a second, gaps {:.0}/{:.0}/{:.0} ms (middle, 99%, longest), {:.0}% of one core",
                show.shown.len() as f64 / wall,
                at(0.5),
                at(0.99),
                at(1.0),
                (cpu_seconds() - show.cpu) / wall * 100.0
            );
            std::process::exit(0);
        }
        Message::Tick => {}
    }
}

fn view(show: &Show) -> iced::Element<'_, Message> {
    video::view(show.frame.clone(), show.pipeline.subtitles(), 0.0)
}

fn events() -> impl Stream<Item = Message> {
    iced::stream::channel(16, async |mut output: iced::futures::channel::mpsc::Sender<Message>| {
        let Some(mut events) = EVENTS.lock().unwrap().take() else {
            return;
        };
        while let Some(event) = events.recv().await {
            let _ = output.send(Message::Player(event)).await;
        }
    })
}

fn main() -> iced::Result {
    iced::application(open, update, view)
        .subscription(|_| {
            iced::Subscription::batch([
                iced::Subscription::run(events),
                iced::time::every(Duration::from_millis(200)).map(|_| Message::Tick),
            ])
        })
        .theme(|_: &Show| iced::Theme::Dark)
        .run()
}
