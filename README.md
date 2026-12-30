# <img src="unreel.svg" width="48" alt=""> unreel

A video and music player for Wayland, written in Rust with [iced](https://iced.rs) on GStreamer: hardware decoding,
HDR, styled subtitles, media keys, gapless music with a visualizer, background music without a window, and a command
line to steer it. It is the media player of [hyprland-dots](https://github.com/Gren-95/hyprland-dots) and wears its
shell's colours, but runs without them too.

<p>
  <img src="docs/video.jpg" height="330" alt="A film in unreel, with its controls along the bottom">
  <img src="docs/music.png" height="330" alt="The music page, with the cover, the title and bars that move with the sound">
</p>

<sub>Pictured: <a href="https://durian.blender.org">Sintel</a>, © Blender Foundation, CC BY 3.0.</sub>

## Install

It uses the GStreamer of the system, 1.28 or newer. On Fedora 44:

```bash
sudo dnf install gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugins-bad-free \
    gstreamer1-plugin-libav pipewire-gstreamer libass
curl -fsSL "https://github.com/Gren-95/unreel/releases/latest/download/unreel-$(uname -m)-linux.tar.gz" |
    tar -xz -C /tmp unreel unreel.desktop unreel.svg unreel.fish
install -Dm755 /tmp/unreel ~/.local/bin/unreel
install -Dm644 /tmp/unreel.desktop ~/.local/share/applications/unreel.desktop
install -Dm644 /tmp/unreel.svg ~/.local/share/icons/hicolor/scalable/apps/unreel.svg
install -Dm644 /tmp/unreel.fish ~/.local/share/fish/vendor_completions.d/unreel.fish
```

The releases have `SHA256SUMS` beside the builds for x86_64 and aarch64, which are made on Fedora 44. The Open files
button needs `zenity`. The `dots.sh setup` of hyprland-dots does all of this.

## Running

```bash
unreel film.mkv                    # a video, from where it was left
unreel ~/Music                     # everything in a folder
unreel --shuffle ~/Music           # in another order each time
unreel --no-window --shuffle ~/Music   # background music
unreel --start 1:30 --sub Film.et.srt --fullscreen film.mkv
unreel                             # an empty window to drop files on
unreel --help                      # all options
```

| Option | Does |
|---|---|
| `--shuffle`, `--repeat one\|all\|off` | the order of the list |
| `--start TIME`, `--no-resume`, `--paused` | where and how the first file begins; `--no-resume` counts for all |
| `--speed X`, `--volume PERCENT`, `--mute` | for this time only |
| `--fullscreen`, `--no-window` | how it is shown, or not |
| `--sub FILE`, `--no-subs` | the subtitles to begin with |
| `--sub-lang LANG`, `--audio-lang LANG` | the languages to prefer instead of English, such as `et,en` |

`unreel ctl` asks a player that already runs, for shortcuts and scripts. It is the one that plays, else the newest;
`--music` and `--window` say which kind is meant.

```bash
unreel ctl toggle                  # also play, pause, stop, next, previous, raise, quit
unreel ctl seek +30                # or -30, or a time: 1:30
unreel ctl volume -5               # or a percentage: 40
unreel ctl speed 1.5               # also repeat one|all|off, shuffle on|off, fullscreen on|off|toggle
unreel ctl open ~/Videos/film.mkv  # in the window that is open
unreel ctl status --json           # for scripts; exit status 1 when no player runs
```

Its desktop entry (`unreel.desktop`) puts it in the launcher and under "Open with". The window opens
at the size of the video or at most 90% of the screen.

To make it the default for all it can play:

```bash
entry=~/.local/share/applications/unreel.desktop
xdg-mime default unreel.desktop $(sed -n 's/^MimeType=//p' $entry | tr ';' ' ')
```

It plays files on this computer only: no web addresses, and no playlist files (`m3u`, `pls`).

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
| `S` | save the picture, with its subtitles, in `~/Pictures/Screenshots` or the dots' screenshot folder |
| `Q` | quit |
| `Tab`, `Enter` | go through the buttons, press one |

A video goes on where it was left, unless that was in its first 5 seconds or last 5%. At the end of the last file the
window closes. A file that does not play is named and skipped; when nothing in the list plays, the window stays open and
says why.

English sound and subtitles are taken first, unless `--audio-lang` and `--sub-lang` say otherwise. Subtitle files beside a video are found when their name starts with the
video's (`Film.srt`, `Film.et.ass`). HDR videos are shown in the screen's normal colours.

## Media keys

The player is on the session bus (MPRIS) as `org.mpris.MediaPlayer2.unreel.instance<PID>`, and the background
music as `org.mpris.MediaPlayer2.unreel.music`. Media keys, desktop panels and `playerctl` use that. A name can only be
taken once, so there is never a second background player.

## How it works

| File | Does |
|---|---|
| `pipeline.rs`, `playbin.rs`, `engine.rs`, `selection.rs` | One GStreamer `playbin3`: opening, jumping, speed, tracks, going on without a gap, and falling back to software decoding |
| `frames.rs`, `frame.rs`, `color.rs` | The decoded picture, its direction and size, and the maths from its numbers to the screen's colours (BT.601, BT.709, BT.2020, HDR10, HLG) |
| `video.rs`, `video.wgsl` | Draws the picture and the subtitles on the graphics chip |
| `subtitles.rs`, `ass.rs`, `captions.rs`, `textpads.rs` | Subtitles, drawn by libass at the size of the window; SRT and WebVTT are turned into ASS first |
| `session.rs`, `playlist.rs`, `store.rs` | What the player does with a command, the list, and what is kept in `~/.local/state/unreel` |
| `cli.rs`, `start.rs`, `languages.rs` | The command line, and what it asks of the start |
| `ctl.rs`, `report.rs` | `unreel ctl` |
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
cargo build --features silent && tests/ctl.test.sh
cargo clippy --locked --all-targets -- -D warnings
install -Dm755 target/release/unreel ~/.local/bin/unreel
```

Building needs `gstreamer1-devel` and `gstreamer1-plugins-base-devel` besides Rust. The icons are in `icons/`.

A release is a tag: write the version in `Cargo.toml`, commit, then push `v` and the version. The builds are made on
GitHub's runners (`.github/workflows/release.yml`).

## Licence

MIT. The icons are Lucide's (ISC, some from Feather, MIT).
