# dots-player

The media player of the dots, made to replace mpv. A Rust/iced window with the settings app's colours, font and lucide
icons, on GStreamer: videos and music, hardware decoding, subtitles, media keys, and background music without a window.

## Running

```bash
dots-player film.mkv                    # a video, from where it was left
dots-player ~/Music                     # everything in a folder
dots-player --shuffle ~/Music           # in another order each time
dots-player --no-window --shuffle ~/Music   # background music, what Super+Shift+M runs
dots-player                             # an empty window to drop files on
dots-player --version
```

Its desktop entry (`dots-player.desktop`) puts it in the launcher. The window floats, centred, at the size of the
video or at most 90% of the screen (`config/hypr/modules/rules.lua`).

mpv is still installed and still opens files. The desktop entry names no file types on purpose: an entry in
`~/.local/share/applications` comes before mpv's for every type `mimeapps.list` does not name, so it alone would take
those over. mpv is also still what plays web addresses: dots-player plays files on this computer only.

To switch, add this line to the entry and make it the default for the same types with `xdg-mime default`:

```
MimeType=video/mp4;video/x-matroska;video/webm;video/quicktime;video/x-msvideo;video/vnd.avi;video/x-avi;video/avi;video/mpeg;video/mp2t;video/ogg;video/x-flv;video/x-ms-wmv;video/3gpp;video/3gpp2;audio/mpeg;audio/mp3;audio/flac;audio/x-flac;audio/ogg;audio/x-vorbis+ogg;audio/opus;audio/mp4;audio/m4a;audio/x-m4a;audio/aac;audio/wav;audio/x-wav;audio/vnd.wave;audio/x-ms-wma;
```

## Using it

The controls lie over the bottom of the video, with play in the middle between 5 seconds back and on, and go, with the pointer, two seconds after the mouse stops. Click plays
or pauses, a double click is fullscreen, and the wheel changes the volume. Files dropped on the window replace the list.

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

English sound and subtitles are taken first. Subtitle files beside a video are found when their name starts with the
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
| `mpris.rs`, `art.rs` | The media interface and the covers it shows |
| `app.rs`, `controls.rs`, `audioview.rs`, `actions.rs`, `fade.rs`, `placing.rs` | The window |
| `filedrop.rs` | Files dropped on the window, which winit does not report on Wayland |
| `background.rs` | Music without a window; no graphics are started |
| `screenshot.rs` | Stills as PNG |

`examples/show.rs` plays a file without controls and prints frame times and processor use.

Subtitles that are pictures (Blu-ray, DVD) are not shown.

## Building

```bash
cargo build --release --locked
dbus-run-session -- cargo test --locked      # a bus of its own, so no real player is touched
cargo build --features silent && tests/music.test.sh
cargo clippy --locked --all-targets -- -D warnings
install -Dm755 target/release/dots-player ~/.local/bin/dots-player
```

`dots.sh setup` does the build and install and links the desktop entry. It needs `gstreamer1-devel` and
`gstreamer1-plugins-base-devel` to build, and `libass` to show subtitles. The icons are `apps/icons`, shared with the
other apps.
