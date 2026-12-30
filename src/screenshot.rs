//! Stills: the picture at the video's own size, with its subtitles, as a PNG in the screenshot folder.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use image::{ExtendedColorType, ImageEncoder};

use crate::frame::Frame;
use crate::subtitles::{Overlay, Subtitles};

const FOLDER_SETTING: &str = "shot-dir";
const DEFAULT_FOLDER: &str = "Pictures/Screenshots";

/// The screenshot folder of the dots' settings app in its `store`, read as lib/settings.sh's setting_dir does: `~` is the home
/// folder, and anything that is not an absolute path is the default.
pub fn folder(store: &Path, home: &Path) -> PathBuf {
    let setting = fs::read_to_string(store.join(FOLDER_SETTING)).unwrap_or_default();
    let line = setting.lines().next().unwrap_or_default();
    let dir = match line.strip_prefix('~') {
        Some(rest) => format!("{}{rest}", home.display()),
        None => line.to_owned(),
    };
    if dir.starts_with('/') {
        PathBuf::from(dir)
    } else {
        home.join(DEFAULT_FOLDER)
    }
}

/// `<video>-<HH.MM.SS>.png`, with `-<n>` from the second try on.
fn file_name(video: &Path, at: Duration, attempt: u32) -> String {
    let stem = video.file_stem().unwrap_or(video.as_os_str()).to_string_lossy();
    let secs = at.as_secs();
    let time = format!("{:02}.{:02}.{:02}", secs / 3600, secs / 60 % 60, secs % 60);
    match attempt {
        0 | 1 => format!("{stem}-{time}.png"),
        n => format!("{stem}-{time}-{n}.png"),
    }
}

/// Lays a subtitle over the picture; its colours are already multiplied with how opaque they are.
fn lay_over(pixels: &mut [u8], (width, height): (u32, u32), overlay: &Overlay) {
    for (index, dot) in overlay.pixels.as_chunks::<4>().0.iter().enumerate() {
        let index = index as u32;
        let x = overlay.x + (index % overlay.width) as i32;
        let y = overlay.y + (index / overlay.width) as i32;
        let is_inside = (0..width as i32).contains(&x) && (0..height as i32).contains(&y);
        if dot[3] == 0 || !is_inside {
            continue;
        }
        let at = (y as usize * width as usize + x as usize) * 3;
        let through = 255 - u32::from(dot[3]);
        for (channel, value) in [dot[2], dot[1], dot[0]].into_iter().enumerate() {
            let below = u32::from(pixels[at + channel]);
            pixels[at + channel] = (u32::from(value) + (below * through + 127) / 255).min(255) as u8;
        }
    }
}

pub fn png(frame: &Frame, subtitles: &Subtitles) -> Result<Vec<u8>, String> {
    let (width, height) = frame.display_size();
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 3);
    for y in 0..height {
        for x in 0..width {
            let across = (x as f32 + 0.5) / width as f32;
            let down = (y as f32 + 0.5) / height as f32;
            pixels.extend(frame.color_at(across, down).map(|value| (value * 255.0).round() as u8));
        }
    }
    if let Some(overlay) = subtitles.overlay(frame.time(), (width, height)) {
        lay_over(&mut pixels, (width, height), &overlay);
    }
    let mut file = Vec::new();
    image::codecs::png::PngEncoder::new(&mut file)
        .write_image(&pixels, width, height, ExtendedColorType::Rgb8)
        .map_err(|error| format!("Could not make the screenshot: {error}"))?;
    Ok(file)
}

/// Writes the PNG into `dir` under the first name no file has yet; the name it got.
pub fn save(png: &[u8], dir: &Path, video: &Path, at: Duration) -> Result<String, String> {
    let failed = |error: std::io::Error| format!("Could not save the screenshot: {error}.");
    fs::create_dir_all(dir).map_err(failed)?;
    let mut attempt = 1;
    loop {
        let name = file_name(video, at, attempt);
        match fs::File::create_new(dir.join(&name)) {
            Ok(mut file) => return file.write_all(png).map(|()| name).map_err(failed),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => attempt += 1,
            Err(error) => return Err(failed(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Rotation;
    use crate::frame::testing::frame;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dots-player-shot-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn decoded(frame: &Frame, subtitles: &Subtitles) -> image::RgbImage {
        let png = png(frame, subtitles).unwrap();
        image::load_from_memory(&png).unwrap().to_rgb8()
    }

    fn is_red(pixel: &image::Rgb<u8>) -> bool {
        pixel[0] > 240 && pixel[1] < 15 && pixel[2] < 15
    }

    #[test]
    fn should_name_a_still_after_the_video_and_time() {
        let dir = scratch("name");
        let save = || save(b"x", &dir, Path::new("/v/Film.mkv"), Duration::from_secs(724)).unwrap();
        assert_eq!(
            [save(), save(), save()],
            ["Film-00.12.04.png", "Film-00.12.04-2.png", "Film-00.12.04-3.png"]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn should_say_when_the_folder_cannot_be_written() {
        let error = save(b"x", Path::new("/proc/nothing"), Path::new("a.mkv"), Duration::ZERO).unwrap_err();
        assert!(error.starts_with("Could not save the screenshot"), "{error}");
    }

    #[test]
    fn should_use_the_folder_of_the_settings_app() {
        let store = scratch("store");
        fs::create_dir_all(&store).unwrap();
        let home = Path::new("/h");
        let with = |setting: &str| {
            fs::write(store.join(FOLDER_SETTING), setting).unwrap();
            folder(&store, home)
        };
        assert_eq!(with("~/Shots\n"), Path::new("/h/Shots"));
        assert_eq!(with("/data/shots"), Path::new("/data/shots"));
        assert_eq!(with("relative"), Path::new("/h/Pictures/Screenshots"));
        assert_eq!(
            folder(Path::new("/nowhere"), home),
            Path::new("/h/Pictures/Screenshots")
        );
        let _ = fs::remove_dir_all(&store);
    }

    #[test]
    fn should_save_the_picture_at_the_size_it_is_seen() {
        let frame = frame("videotestsrc pattern=red ! video/x-raw,width=160,height=90,pixel-aspect-ratio=2/1");
        let picture = decoded(&frame, &Subtitles::default());
        assert_eq!(picture.dimensions(), (320, 90));
        assert!(picture.pixels().all(is_red));
    }

    #[test]
    fn should_save_a_turned_picture_upright() {
        let frame = frame(
            "videotestsrc pattern=red ! video/x-raw,width=80,height=80 ! videobox right=-80 ! \
             video/x-raw,width=160 ! taginject tags=image-orientation=rotate-90",
        );
        assert_eq!(frame.rotation(), Rotation::Right);
        let picture = decoded(&frame, &Subtitles::default());
        assert_eq!(picture.dimensions(), (80, 160));
        assert!(is_red(picture.get_pixel(40, 20)) && !is_red(picture.get_pixel(40, 140)));
    }

    #[test]
    fn should_save_the_subtitles_too() {
        let dir = scratch("subtitles");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.srt");
        fs::write(&file, "1\n00:00:00,000 --> 00:00:09,000\nHELLO WORLD\n").unwrap();
        let subtitles = Subtitles::default();
        subtitles.show_file(&file).unwrap();
        let picture = decoded(
            &frame("videotestsrc pattern=red ! video/x-raw,width=640,height=360"),
            &subtitles,
        );
        let white = picture
            .pixels()
            .filter(|pixel| pixel.0.iter().all(|value| *value > 230))
            .count();
        assert!(white > 100, "{white} white dots");
        assert!(is_red(picture.get_pixel(10, 10)));
        let _ = fs::remove_dir_all(&dir);
    }
}
