//! The window: turns keys, mouse and events into commands, and draws what the session says.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::operation::{self, AbsoluteOffset};
use iced::widget::{button, column, container, image, mouse_area, opaque, stack, text};
use iced::{Element, Fill, Subscription, Task, Theme, keyboard, mouse, window};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::actions::{self, Action, Control, Menu};
use crate::audioview::{self, Scrolled};
use crate::command::Command;
use crate::controls::{self, BAR_HEIGHT, Look};
use crate::events::{Event, PlayState};
use crate::fade::Fade;
use crate::frame::Frame;
use crate::session::{Effect, Session, Status, file_name};
use crate::visualizer::Visualizer;
use crate::{art, filedrop, keys, library, mpris, placing, screenshot, style, video};

/// A second click this soon makes a double click; only then is a single one sure to be single.
const DOUBLE_CLICK: Duration = Duration::from_millis(250);
const MESSAGE_STAYS: Duration = Duration::from_millis(1500);
const TICK: Duration = Duration::from_millis(250);
const SAVE_TICK: Duration = Duration::from_secs(10);
/// The window opens when the size of the video is known, or after this long.
const LATEST_OPENING: Duration = Duration::from_millis(1500);
/// The settings store of the shell, in the home folder.
const SETTINGS: &str = ".config/quickshell/settings";
const WHEEL_STEP: f64 = 0.02;
/// Dots of touchpad scrolling that make one step of a wheel.
const DOTS_PER_STEP: f32 = 30.0;

#[derive(Debug, Clone)]
pub enum Message {
    Player(Event),
    Act(Action),
    /// From the media interface.
    Command(Command),
    ScreenshotDone(Result<String, String>),
    /// A line of the open menu was picked.
    Choose(Command),
    Key(Key, Modifiers),
    MouseMoved,
    MousePressed,
    /// The time for a second click after the numbered one is over.
    ClickIsSingle(u32),
    Wheel(mouse::ScrollDelta),
    Scrolled(Scrolled),
    Resized(iced::Size),
    /// The window can take dropped files now.
    Listening(Listening),
    Dropped(Vec<PathBuf>),
    Picked(Result<Vec<PathBuf>, String>),
    OpenWindow,
    Opened(window::Id),
    CloseAsked,
    Redraw,
    Tick,
}

/// The listener on its way from the window; taken out once.
type Listening = Arc<Mutex<Option<(filedrop::Listener, UnboundedReceiver<Vec<PathBuf>>)>>>;

/// What fills the window. It stays while the next file opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Empty,
    Video,
    Music,
}

pub struct App {
    session: Session,
    status: Status,
    page: Page,
    frame: Option<Arc<Frame>>,
    cover: Option<image::Handle>,
    /// The file and its embedded cover that `cover` was made from.
    cover_of: (Option<PathBuf>, Option<Arc<Vec<u8>>>),
    window: Option<window::Id>,
    size: iced::Size,
    fade: Fade,
    menu: Option<(Menu, usize)>,
    focus: Option<Control>,
    message: Option<(String, Instant)>,
    clicks: u32,
    last_click: Option<Instant>,
    /// Touchpad scrolling that did not make a whole step yet.
    scrolled_dots: f32,
    list: Scrolled,
    visualizer: Visualizer,
    theme: Theme,
    now: Instant,
    drops: Option<filedrop::Listener>,
    media: Option<mpris::Handle>,
    home: PathBuf,
}

fn receive<T: Send + 'static>(items: UnboundedReceiver<T>, message: fn(T) -> Message) -> Task<Message> {
    let next = async |mut items: UnboundedReceiver<T>| Some((items.recv().await?, items));
    Task::run(iced::futures::stream::unfold(items, next), message)
}

fn listen(window: &dyn window::Window) -> Listening {
    let display = window.display_handle().map(|handle| handle.as_raw());
    Arc::new(Mutex::new(display.ok().and_then(filedrop::listen)))
}

async fn after(time: Duration, message: Message) -> Message {
    tokio::time::sleep(time).await;
    message
}

/// Brings the window to the front. Wayland lets no program do that for itself, so Hyprland is asked.
async fn raise() {
    let window = format!("hl.dsp.focus({{ window = \"pid:{}\" }})", std::process::id());
    let asked = tokio::process::Command::new("hyprctl")
        .args(["dispatch", &window])
        .output()
        .await;
    if let Err(error) = asked {
        eprintln!("dots-player: could not ask Hyprland for the focus: {error}");
    }
}

/// The files picked in zenity's chooser; none when it was cancelled.
async fn pick_files() -> Result<Vec<PathBuf>, String> {
    let output = tokio::process::Command::new("zenity")
        .args(["--file-selection", "--multiple", "--separator=\n", "--title=Open files"])
        .output()
        .await
        .map_err(|_| "The file chooser (zenity) is not installed.".to_owned())?;
    Ok(library::lines(&output.stdout))
}

impl App {
    pub fn new(session: Session, events: UnboundedReceiver<Event>, home: PathBuf) -> (Self, Task<Message>) {
        let (sender, commands) = unbounded_channel();
        let media = mpris::serve(&mpris::window_name(std::process::id()), sender)
            .inspect_err(|error| eprintln!("dots-player: {error}"))
            .ok();
        let accent = style::accent_from(&home.join(SETTINGS));
        let now = Instant::now();
        let status = session.status();
        let first = if status.path.is_some() {
            Task::perform(after(LATEST_OPENING, Message::OpenWindow), |message| message)
        } else {
            Task::done(Message::OpenWindow)
        };
        let app = Self {
            session,
            status,
            page: Page::Empty,
            frame: None,
            cover: None,
            cover_of: (None, None),
            window: None,
            size: iced::Size::ZERO,
            fade: Fade::new(now),
            menu: None,
            focus: None,
            message: None,
            clicks: 0,
            last_click: None,
            scrolled_dots: 0.0,
            list: Scrolled::default(),
            visualizer: Visualizer::new(now),
            theme: style::theme(accent),
            now,
            drops: None,
            media,
            home,
        };
        (
            app,
            Task::batch([
                first,
                receive(events, Message::Player),
                receive(commands, Message::Command),
            ]),
        )
    }

    pub fn title(&self, _: window::Id) -> String {
        let file = self.status.path.as_deref().map(file_name);
        match self.status.tags.title.clone().or(file) {
            Some(name) => format!("{name} - Player"),
            None => "Player".to_owned(),
        }
    }

    pub fn theme(&self, _: window::Id) -> Theme {
        self.theme.clone()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        self.now = Instant::now();
        let song = self.session.current_index();
        let task = self.handle(message);
        self.refresh();
        if song == self.session.current_index() {
            return task;
        }
        let place = audioview::scroll_to(self.session.current_index(), self.list);
        let scroll = place.map_or_else(Task::none, |y| {
            operation::scroll_to(audioview::LIST, AbsoluteOffset { x: 0.0, y })
        });
        Task::batch([task, scroll])
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Player(Event::Frame) => return self.show_frame(),
            Message::Player(event) => return self.on_event(event),
            Message::Command(command) => return self.command(command),
            Message::ScreenshotDone(Ok(name)) => self.say(format!("Saved {name}")),
            Message::ScreenshotDone(Err(text)) => self.say(text),
            Message::Act(action) => return self.act(action),
            Message::Choose(command) => {
                self.menu = None;
                return self.command(command);
            }
            Message::Key(key, modifiers) => return self.on_key(&key, modifiers),
            Message::MouseMoved => self.fade.show(self.now),
            Message::MousePressed => return self.on_click(),
            Message::ClickIsSingle(click) if click == self.clicks => return self.command(Command::PlayPause),
            Message::ClickIsSingle(_) => {}
            Message::Wheel(delta) => return self.on_wheel(delta),
            Message::Scrolled(list) => self.list = list,
            Message::Resized(size) => self.size = size,
            Message::Listening(listening) => {
                let taken = listening.lock().unwrap_or_else(PoisonError::into_inner).take();
                if let Some((listener, drops)) = taken {
                    self.drops = Some(listener);
                    return receive(drops, Message::Dropped);
                }
            }
            Message::Dropped(paths) => return self.command(Command::Open(paths)),
            Message::Picked(Ok(paths)) if paths.is_empty() => {}
            Message::Picked(Ok(paths)) => return self.command(Command::Open(paths)),
            Message::Picked(Err(text)) => self.say(text),
            Message::OpenWindow => return self.open_window(),
            Message::Opened(id) => return window::run(id, listen).map(Message::Listening),
            Message::CloseAsked => return self.command(Command::Quit),
            Message::Redraw => {}
            Message::Tick => self.session.tick(self.now),
        }
        Task::none()
    }

    /// Brings what is drawn up to date with the session.
    fn refresh(&mut self) {
        self.status = self.session.status();
        self.refresh_cover();
        if self.message.as_ref().is_some_and(|(_, until)| self.now >= *until) {
            self.message = None;
        }
        if self.status.path.is_none() {
            self.page = Page::Empty;
        }
        if self.page == Page::Music {
            let heard = self.session.pipeline().heard();
            let width = self.size.width - 2.0 * audioview::PADDING;
            self.visualizer.update(heard.as_ref(), width, self.now);
        }
        let shown = actions::controls(&self.status, self.size.width);
        self.focus = self.focus.filter(|control| shown.contains(control));
        let is_playing = self.status.state == PlayState::Playing;
        let is_held = !is_playing || self.menu.is_some() || self.focus.is_some() || self.page != Page::Video;
        self.fade.hold(is_held, self.now);
        if let Some(media) = &mut self.media {
            media.update(&self.status);
        }
    }

    fn refresh_cover(&mut self) {
        let of = (self.status.path.clone(), self.status.tags.art.clone());
        if of == self.cover_of {
            return;
        }
        self.cover = match (&of.1, &of.0) {
            (Some(bytes), _) => Some(image::Handle::from_bytes(bytes.to_vec())),
            (None, Some(path)) => art::beside(path).map(image::Handle::from_path),
            (None, None) => None,
        };
        self.cover_of = of;
    }

    fn say(&mut self, text: String) {
        self.message = Some((text, self.now + MESSAGE_STAYS));
    }

    fn show_frame(&mut self) -> Task<Message> {
        if let Some(frame) = video::next_frame(&self.session.pipeline().frames()) {
            self.frame = Some(frame);
        }
        self.open_when_known()
    }

    fn on_event(&mut self, event: Event) -> Task<Message> {
        let is_ready = matches!(event, Event::Ready { .. });
        let effects = self.session.on_event(event);
        let status = self.session.status();
        if is_ready && !self.session.pipeline().is_opening() {
            self.page = if status.has_video { Page::Video } else { Page::Music };
        }
        let known = if status.failure.is_some() {
            self.open_window()
        } else {
            self.open_when_known()
        };
        Task::batch([known, self.carry_out(effects)])
    }

    /// Opens the window as soon as it is clear how large it should be.
    fn open_when_known(&mut self) -> Task<Message> {
        let is_known = match self.page {
            Page::Empty => false,
            Page::Video => self.frame.is_some(),
            Page::Music => true,
        };
        if is_known { self.open_window() } else { Task::none() }
    }

    fn open_window(&mut self) -> Task<Message> {
        if self.window.is_some() {
            return Task::none();
        }
        let size = match (self.page, &self.frame) {
            (Page::Video, Some(frame)) => placing::video_size(frame.display_size(), placing::screen()),
            (Page::Music, _) => placing::MUSIC_SIZE,
            _ => placing::EMPTY_SIZE,
        };
        self.size = size.into();
        let (id, opened) = window::open(window::Settings {
            size: size.into(),
            min_size: Some(placing::MIN_SIZE.into()),
            decorations: false,
            exit_on_close_request: false,
            fullscreen: self.status.is_fullscreen,
            // Wayland app id: matches dots-player.desktop and the float rule in rules.lua.
            platform_specific: window::settings::PlatformSpecific {
                application_id: "dots-player".to_owned(),
                ..Default::default()
            },
            ..Default::default()
        });
        self.window = Some(id);
        self.fade.show(self.now);
        opened.map(Message::Opened)
    }

    fn command(&mut self, command: Command) -> Task<Message> {
        let effects = self.session.apply(command);
        self.carry_out(effects)
    }

    fn carry_out(&mut self, effects: Vec<Effect>) -> Task<Message> {
        let tasks: Vec<Task<Message>> = effects.into_iter().map(|effect| self.effect(effect)).collect();
        Task::batch(tasks)
    }

    fn effect(&mut self, effect: Effect) -> Task<Message> {
        let on_window = |change: fn(window::Id) -> Task<Message>| self.window.map_or_else(Task::none, change);
        match effect {
            Effect::Close => {
                self.drops = None;
                self.media = None;
                iced::exit()
            }
            Effect::Fullscreen(true) => on_window(|id| window::set_mode(id, window::Mode::Fullscreen)),
            Effect::Fullscreen(false) => on_window(|id| window::set_mode(id, window::Mode::Windowed)),
            Effect::Raise => Task::perform(raise(), |()| Message::Redraw),
            Effect::Message(text) => {
                self.say(text);
                Task::none()
            }
            Effect::Screenshot => self.screenshot(),
        }
    }

    /// Saves the picture that is shown, on another thread as a large one takes a while.
    fn screenshot(&mut self) -> Task<Message> {
        let (Page::Video, Some(frame), Some(path)) = (self.page, self.frame.clone(), self.status.path.clone()) else {
            self.say("There is no picture to save.".to_owned());
            return Task::none();
        };
        let subtitles = self.session.pipeline().subtitles();
        let dir = screenshot::folder(&self.home.join(SETTINGS), &self.home);
        let save = move || {
            let png = screenshot::png(&frame, &subtitles)?;
            screenshot::save(&png, &dir, &path, frame.time())
        };
        Task::perform(
            async {
                tokio::task::spawn_blocking(save)
                    .await
                    .map_err(|error| error.to_string())?
            },
            Message::ScreenshotDone,
        )
    }

    fn act(&mut self, action: Action) -> Task<Message> {
        self.fade.show(self.now);
        match action {
            Action::Command(command) => return self.command(command),
            Action::OpenFiles => return Task::perform(pick_files(), Message::Picked),
            Action::Menu(menu) if self.menu.is_some_and(|(open, _)| open == menu) => self.menu = None,
            Action::Menu(menu) => {
                let choices = actions::choices(menu, &self.status);
                let current = choices.iter().position(|choice| choice.is_on);
                self.menu = Some((menu, current.unwrap_or(0)));
            }
        }
        Task::none()
    }

    fn on_click(&mut self) -> Task<Message> {
        self.focus = None;
        if self.menu.take().is_some() || self.page != Page::Video {
            return Task::none();
        }
        self.clicks = self.clicks.wrapping_add(1);
        let is_double = self.last_click.is_some_and(|last| self.now - last < DOUBLE_CLICK);
        if is_double {
            self.last_click = None;
            return self.command(Command::ToggleFullscreen);
        }
        self.last_click = Some(self.now);
        Task::perform(after(DOUBLE_CLICK, Message::ClickIsSingle(self.clicks)), |message| {
            message
        })
    }

    fn on_wheel(&mut self, delta: mouse::ScrollDelta) -> Task<Message> {
        let steps = match delta {
            mouse::ScrollDelta::Lines { y, .. } => y,
            mouse::ScrollDelta::Pixels { y, .. } => {
                self.scrolled_dots += y;
                let steps = (self.scrolled_dots / DOTS_PER_STEP).trunc();
                self.scrolled_dots -= steps * DOTS_PER_STEP;
                steps
            }
        };
        if steps == 0.0 {
            return Task::none();
        }
        self.command(Command::VolumeBy(f64::from(steps) * WHEEL_STEP))
    }

    fn on_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if let Some((menu, line)) = self.menu
            && let Key::Named(name) = key
            && let Some(task) = self.on_menu_key(*name, menu, line)
        {
            return task;
        }
        match (key, self.focus) {
            (Key::Named(Named::Tab), _) => {
                let shown = actions::controls(&self.status, self.size.width);
                self.focus = actions::step(&shown, self.focus, modifiers.shift());
                return Task::none();
            }
            (Key::Named(Named::Enter), Some(control)) => {
                return actions::press(control, &self.status).map_or_else(Task::none, |action| self.act(action));
            }
            (Key::Named(Named::Escape), Some(_)) => {
                self.focus = None;
                return Task::none();
            }
            (Key::Named(Named::ArrowLeft | Named::ArrowDown), Some(Control::Volume)) => {
                return self.command(Command::VolumeBy(-WHEEL_STEP));
            }
            (Key::Named(Named::ArrowRight | Named::ArrowUp), Some(Control::Volume)) => {
                return self.command(Command::VolumeBy(WHEEL_STEP));
            }
            _ => {}
        }
        keys::command(key, modifiers).map_or_else(Task::none, |command| self.command(command))
    }

    /// What a key does while a menu is open; `None` for keys that have nothing to do with it.
    fn on_menu_key(&mut self, key: Named, menu: Menu, line: usize) -> Option<Task<Message>> {
        let choices = actions::choices(menu, &self.status);
        let count = choices.len().max(1);
        self.menu = match key {
            Named::ArrowDown => Some((menu, (line + 1) % count)),
            Named::ArrowUp => Some((menu, (line + count - 1) % count)),
            Named::Escape | Named::Tab => None,
            Named::Enter => {
                self.menu = None;
                let choice = choices.into_iter().nth(line)?;
                return Some(self.command(choice.command));
            }
            _ => return None,
        };
        Some(Task::none())
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut all = vec![
            iced::event::listen_with(on_input),
            window::close_requests().map(|_| Message::CloseAsked),
            iced::time::every(SAVE_TICK).map(|_| Message::Tick),
        ];
        let opacity = self.fade.opacity(self.now);
        let is_playing = self.status.state == PlayState::Playing;
        let is_moving = is_playing && opacity > 0.0;
        let has_moving_bars = self.page == Page::Music && (is_playing || !self.visualizer.is_still());
        if has_moving_bars || self.fade.is_fading(self.now) {
            all.push(window::frames().map(|_| Message::Redraw));
        } else if is_moving || self.fade.is_waiting(self.now) || self.message.is_some() {
            all.push(iced::time::every(TICK).map(|_| Message::Redraw));
        }
        Subscription::batch(all)
    }

    pub fn view(&self, _: window::Id) -> Element<'_, Message> {
        let size = (self.size.width, self.size.height);
        let look = Look {
            width: size.0,
            opacity: self.fade.opacity(self.now),
            focus: self.focus,
        };
        let base: Element<'_, Message> = if let Some(failure) = &self.status.failure {
            container(self.notice(failure.clone()))
                .center(Fill)
                .style(style::page)
                .into()
        } else {
            match self.page {
                Page::Empty if self.status.path.is_some() => container("").center(Fill).style(style::screen).into(),
                Page::Empty => container(self.notice("Drop a video or music here.".to_owned()))
                    .center(Fill)
                    .style(style::page)
                    .into(),
                Page::Video => self.video(look),
                Page::Music => self.music(size, look),
            }
        };
        let mut layers = stack![base];
        if let Some((menu, line)) = self.menu {
            let menu = container(opaque(controls::menu(menu, &self.status, line)))
                .padding(iced::Padding::new(12.0).bottom(BAR_HEIGHT + 8.0))
                .align_right(Fill)
                .align_bottom(Fill);
            layers = layers.push(menu);
        }
        if let Some((words, _)) = &self.message {
            let words = container(text(words).size(15)).padding([8, 12]).style(style::card(1.0));
            layers = layers.push(container(words).padding(16));
        }
        layers.width(Fill).height(Fill).into()
    }

    fn video(&self, look: Look) -> Element<'_, Message> {
        let covered = if look.opacity > 0.0 { BAR_HEIGHT } else { 0.0 };
        let subtitles = self.session.pipeline().subtitles();
        let picture = container(video::view(self.frame.clone(), subtitles, covered)).style(style::screen);
        let interaction = if look.opacity > 0.0 {
            mouse::Interaction::default()
        } else {
            mouse::Interaction::Hidden
        };
        let picture = mouse_area(picture)
            .on_press(Message::MousePressed)
            .on_scroll(Message::Wheel)
            .interaction(interaction);
        let mut layers = stack![picture];
        if look.opacity > 0.0 {
            let bar = opaque(controls::bar(&self.status, look));
            layers = layers.push(container(bar).width(Fill).align_bottom(Fill));
        }
        layers.into()
    }

    fn music(&self, (width, height): (f32, f32), look: Look) -> Element<'_, Message> {
        let list = (self.session.items(), self.session.current_index());
        let page = audioview::view(
            &self.status,
            self.cover.as_ref(),
            list,
            self.list,
            &self.visualizer,
            (width, height - BAR_HEIGHT),
        );
        let page = mouse_area(container(page).height(Fill)).on_press(Message::MousePressed);
        container(column![page, controls::bar(&self.status, look)])
            .style(style::page)
            .into()
    }

    /// A few words in the middle, and the button to open files.
    fn notice(&self, words: String) -> Element<'_, Message> {
        let button = button(text("Open files").size(14))
            .padding([8, 16])
            .style(style::main_button(self.focus == Some(Control::Open)))
            .on_press(Message::Act(Action::OpenFiles));
        column![text(words).size(16).center(), button]
            .spacing(16)
            .padding(24)
            .align_x(iced::Alignment::Center)
            .into()
    }
}

fn on_input(event: iced::Event, _: iced::event::Status, _: window::Id) -> Option<Message> {
    match event {
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            modified_key,
            modifiers,
            ..
        }) => Some(Message::Key(modified_key, modifiers)),
        iced::Event::Mouse(mouse::Event::CursorMoved { .. }) => Some(Message::MouseMoved),
        iced::Event::Window(window::Event::Opened { size, .. } | window::Event::Resized(size)) => {
            Some(Message::Resized(size))
        }
        // Only told on X11.
        iced::Event::Window(window::Event::FileDropped(path)) => Some(Message::Dropped(vec![path])),
        _ => None,
    }
}
