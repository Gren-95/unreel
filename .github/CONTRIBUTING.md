# Working on unreel

Bugs and ideas are welcome as [issues](https://github.com/Gren-95/unreel/issues), changes as pull requests against `main`.

## How it works

The files are in `src/`.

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
