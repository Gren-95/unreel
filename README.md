# dots-player

The media player of the dots, made to replace mpv. A Rust/iced window with the settings app's colours, font and lucide
icons, on GStreamer: videos and music, hardware decoding, subtitles, media keys, and background music without a window.

## Running

```bash
dots-player film.mkv                    # a video, from where it was left
dots-player ~/Music                     # everything in a folder
dots-player --shuffle ~/Music           # in another order each time
dots-player --no-window --shuffle ~/Music   # background music, what Super+Shift+M runs
dots-player --start 1:30 --sub Film.et.srt --fullscreen film.mkv
dots-player                             # an empty window to drop files on
dots-player --help                      # all options
```

| Option | Does |
|---|---|
| `--shuffle`, `--repeat one\|all\|off` | the order of the list |
| `--start TIME`, `--no-resume`, `--paused` | where and how the first file begins; `--no-resume` counts for all |
| `--speed X`, `--volume PERCENT`, `--mute` | for this time only |
| `--fullscreen`, `--no-window` | how it is shown, or not |
| `--sub FILE`, `--no-subs` | the subtitles to begin with |
| `--sub-lang LANG`, `--audio-lang LANG` | the languages to prefer instead of English, such as `et,en` |

`dots-player ctl` asks a player that already runs, for shortcuts and scripts. It is the one that plays, else the newest;
`--music` and `--window` say which kind is meant.

```bash
dots-player ctl toggle                  # also play, pause, stop, next, previous, raise, quit
dots-player ctl seek +30                # or -30, or a time: 1:30
dots-player ctl volume -5               # or a percentage: 40
dots-player ctl speed 1.5               # also repeat one|all|off, shuffle on|off, fullscreen on|off|toggle
dots-player ctl open ~/Videos/film.mkv  # in the window that is open
dots-player ctl status --json           # for scripts; exit status 1 when no player runs
```

Its desktop entry (`dots-player.desktop`) puts it in the launcher. The window floats, centred, at the size of the
video or at most 90% of the screen (`config/hypr/modules/rules.lua`).

It is not made the default by `dots.sh setup`. The settings app's Default apps panel does that for the common types
(Video and Music). For all it can play:

```bash
entry=~/.local/share/applications/dots-player.desktop
xdg-mime default dots-player.desktop $(sed -n 's/^MimeType=//p' $entry | tr ';' ' ')
```

mpv is still installed, and still what plays web addresses and playlist files (`m3u`, `pls`): dots-player plays files on
this computer only.

## Using it

The controls lie over the bottom of the video, with play in the middle between 5 seconds back and on, and go, with the pointer, two seconds after the mouse stops. Click plays
or pauses, a double click is fullscreen, and the wheel changes the volume. Files dropped on the window replace the list.

While music plays, bars move with it: bass on the left, treble on the right, as high as the music is loud.

| Key | Does |
|---|---|
| `Space`, `P` | play or pause |
| `Left` `Right` / `Down` `Up` | 5 seconds / 1 minute back or on |
| `9` `0`, `M` | volume, sound off |
| `[` `]`, `Backspace` | slower, faster, normal speed |
| `,` `.` | one frame back or on |
| `J`, `V` | next subtitle track, subtitles off and on |
| `Z` `Shift+Z` | subtitles earlier, later |
| `#` | next sound track |
| `<` `>` | previous, next file |
| `F`, `Esc` | fullscreen, leave it |
| `S` | save the picture, with its subtitles, in the screenshot folder of the settings app |
| `Q` | quit |
| `Tab`, `Enter` | go through the buttons, press one |

A video goes on where it was left, unless that was in its first 5 seconds or last 5%. At the end of the last file the
window closes. A file that does not play is named and skipped; when nothing in the list plays, the window stays open and
says why.

English sound and subtitles are taken first, unless `--audio-lang` and `--sub-lang` say otherwise. Subtitle files beside a video are found when their name starts with the
video's (`Film.srt`, `Film.et.ass`). HDR videos are shown in the screen's normal colours.

## Media keys

The player is on the session bus (MPRIS) as `org.mpris.MediaPlayer2.dots_player.instance<PID>`, and the background
music as `org.mpris.MediaPlayer2.dots_player.music`. The media keys (`dots-sessiond media`), the day panel, the lock
screen and the idle hold all use that. A name can only be taken once, which is what keeps `music.sh start` from
playing twice.

## How it works

| File | Does |
|---|---|
| `pipeline.rs`, `engine.rs`, `selection.rs` | One GStreamer `playbin3`: opening, jumping, speed, tracks, going on without a gap, and falling back to software decoding |
| `frames.rs`, `frame.rs`, `color.rs` | The decoded picture, its direction and size, and the maths from its numbers to the screen's colours (BT.601, BT.709, BT.2020, HDR10, HLG) |
| `video.rs`, `video.wgsl` | Draws the picture and the subtitles on the graphics chip |
| `subtitles.rs`, `ass.rs`, `captions.rs`, `textpads.rs` | Subtitles, drawn by libass at the size of the window; SRT and WebVTT are turned into ASS first |
| `session.rs`, `playlist.rs`, `store.rs` | What the player does with a command, the list, and what is kept in `~/.local/state/dots-player` |
| `cli.rs`, `start.rs`, `languages.rs` | The command line, and what it asks of the start |
| `ctl.rs`, `report.rs` | `dots-player ctl` |
| `mpris.rs`, `art.rs` | The media interface and the covers it shows |
| `app.rs`, `controls.rs`, `audioview.rs`, `actions.rs`, `fade.rs`, `placing.rs` | The window |
| `filedrop.rs` | Files dropped on the window, which winit does not report on Wayland |
| `spectrum.rs`, `visualizer.rs` | The bars that move with the music, from GStreamer's `spectrum` at the time it is heard |
| `background.rs` | Music without a window; no graphics are started |
| `screenshot.rs` | Stills as PNG |

`examples/show.rs` plays a file without controls and prints frame times and processor use.

Subtitles that are pictures (Blu-ray, DVD) are not shown.

## Building

```bash
cargo build --release --locked
dbus-run-session -- cargo test --locked      # a bus of its own, so no real player is touched
cargo build --features silent && tests/music.test.sh && tests/ctl.test.sh
cargo clippy --locked --all-targets -- -D warnings
install -Dm755 target/release/dots-player ~/.local/bin/dots-player
```

`dots.sh setup` does the build and install and links the desktop entry. It needs `gstreamer1-devel` and
`gstreamer1-plugins-base-devel` to build, and `libass` to show subtitles. The icons are `apps/icons`, shared with the
other apps.
