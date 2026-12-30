//! libass, the subtitle renderer mpv also uses, loaded when it is first needed. All of the unsafe code of the player's
//! subtitles is here; the types keep the library, the renderer and the tracks alive in the right order.

use std::ffi::{CStr, c_char, c_int, c_longlong, c_uchar, c_void};
use std::ptr::{self, NonNull};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const LIBRARY: &str = "libass.so.9";
const DEFAULT_FONT: &CStr = c"Noto Sans";
/// ASS_DEFAULT_FONTPROVIDER_AUTODETECT: fonts come from fontconfig.
const FONT_PROVIDER: c_int = 1;

type Handle = *mut c_void;
type LogCallback = extern "C" fn(c_int, *const c_char, *mut c_void, *mut c_void);

/// ASS_Image of ass.h: one colour of one piece of text.
#[repr(C)]
struct Image {
    width: c_int,
    height: c_int,
    stride: c_int,
    /// How much of the colour each dot gets.
    bitmap: *const c_uchar,
    /// Red, green, blue, and how see-through (0 is solid).
    color: u32,
    x: c_int,
    y: c_int,
    next: *const Image,
}

macro_rules! functions {
    ($($name:ident: fn($($arg:ty),*) $(-> $result:ty)?;)*) => {
        struct Functions {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $result)?,)*
            _library: libloading::Library,
        }

        impl Functions {
            fn load() -> Result<Self, libloading::Error> {
                // SAFETY: libass has no start-up code with conditions, and the types are those of ass.h (0.17, .so.9).
                unsafe {
                    let library = libloading::Library::new(LIBRARY)?;
                    Ok(Self {
                        $($name: *library.get(concat!(stringify!($name), "\0").as_bytes())?,)*
                        _library: library,
                    })
                }
            }
        }
    };
}

functions! {
    ass_library_init: fn() -> Handle;
    ass_library_done: fn(Handle);
    ass_set_message_cb: fn(Handle, LogCallback, *mut c_void);
    ass_set_extract_fonts: fn(Handle, c_int);
    ass_add_font: fn(Handle, *const c_char, *const c_char, c_int);
    ass_renderer_init: fn(Handle) -> Handle;
    ass_renderer_done: fn(Handle);
    ass_set_frame_size: fn(Handle, c_int, c_int);
    ass_set_fonts: fn(Handle, *const c_char, *const c_char, c_int, *const c_char, c_int);
    ass_new_track: fn(Handle) -> Handle;
    ass_free_track: fn(Handle);
    ass_process_codec_private: fn(Handle, *const c_char, c_int);
    ass_process_chunk: fn(Handle, *const c_char, c_int, c_longlong, c_longlong);
    ass_read_memory: fn(Handle, *mut c_char, usize, *const c_char) -> Handle;
    ass_render_frame: fn(Handle, Handle, c_longlong, *mut c_int) -> *const Image;
}

fn functions() -> Result<&'static Functions, String> {
    static FUNCTIONS: OnceLock<Result<Functions, String>> = OnceLock::new();
    let loaded = FUNCTIONS.get_or_init(|| Functions::load().map_err(|error| error.to_string()));
    loaded
        .as_ref()
        .map_err(|error| format!("Subtitles need libass: {error}"))
}

/// libass prints every font it picks; none of it helps the user.
extern "C" fn ignore_message(_: c_int, _: *const c_char, _: *mut c_void, _: *mut c_void) {}

fn length(bytes: &[u8]) -> c_int {
    c_int::try_from(bytes.len()).unwrap_or(c_int::MAX)
}

fn millis(time: Duration) -> c_longlong {
    c_longlong::try_from(time.as_millis()).unwrap_or(c_longlong::MAX)
}

struct LibraryHandle {
    functions: &'static Functions,
    handle: NonNull<c_void>,
}

impl Drop for LibraryHandle {
    fn drop(&mut self) {
        // SAFETY: every track and renderer holds this one, so they are gone.
        unsafe { (self.functions.ass_library_done)(self.handle.as_ptr()) }
    }
}

/// A subtitle script.
pub struct Track {
    library: Arc<LibraryHandle>,
    handle: NonNull<c_void>,
}

impl Track {
    /// Adds a line as Matroska stores it: `ReadOrder,Layer,Style,...,Text`. A line with a known number is not added again.
    pub fn add(&mut self, line: &[u8], start: Duration, length_of_time: Duration) {
        // SAFETY: the track is alive, and libass copies the line.
        unsafe {
            (self.library.functions.ass_process_chunk)(
                self.handle.as_ptr(),
                line.as_ptr().cast(),
                length(line),
                millis(start),
                millis(length_of_time),
            );
        }
    }
}

impl Drop for Track {
    fn drop(&mut self) {
        // SAFETY: made by this library, freed once.
        unsafe { (self.library.functions.ass_free_track)(self.handle.as_ptr()) }
    }
}

/// A picture in blue, green, red, alpha, with the colours already multiplied by alpha.
#[derive(Clone, PartialEq, Eq)]
pub struct Overlay {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Overlay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Overlay({}x{} at {},{})", self.width, self.height, self.x, self.y)
    }
}

pub struct Renderer {
    library: Arc<LibraryHandle>,
    handle: NonNull<c_void>,
}

// SAFETY: libass objects may move between threads; it only forbids using them at the same time. `Subtitles` keeps the
// renderer and all tracks of its library behind one lock.
unsafe impl Send for LibraryHandle {}
unsafe impl Sync for LibraryHandle {}
unsafe impl Send for Renderer {}
unsafe impl Send for Track {}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        let functions = functions()?;
        let failed = || "libass could not start".to_owned();
        // SAFETY: plain constructor calls; null results are checked, and strings outlive the calls.
        unsafe {
            let library = LibraryHandle {
                functions,
                handle: NonNull::new((functions.ass_library_init)()).ok_or_else(failed)?,
            };
            (functions.ass_set_message_cb)(library.handle.as_ptr(), ignore_message, ptr::null_mut());
            (functions.ass_set_extract_fonts)(library.handle.as_ptr(), 1);
            let handle = NonNull::new((functions.ass_renderer_init)(library.handle.as_ptr())).ok_or_else(failed)?;
            let renderer = Self {
                library: Arc::new(library),
                handle,
            };
            renderer.load_fonts();
            Ok(renderer)
        }
    }

    fn load_fonts(&self) {
        // SAFETY: the renderer is alive; a null font file and config mean "none" and "the usual one".
        unsafe {
            (self.library.functions.ass_set_fonts)(
                self.handle.as_ptr(),
                ptr::null(),
                DEFAULT_FONT.as_ptr(),
                FONT_PROVIDER,
                ptr::null(),
                1,
            );
        }
    }

    /// A font that came inside the video file.
    pub fn add_font(&mut self, name: &CStr, font: &[u8]) {
        // SAFETY: libass copies the name and the font.
        unsafe {
            (self.library.functions.ass_add_font)(
                self.library.handle.as_ptr(),
                name.as_ptr(),
                font.as_ptr().cast(),
                length(font),
            );
        }
        self.load_fonts();
    }

    fn track(&self, handle: Handle) -> Option<Track> {
        Some(Track {
            library: Arc::clone(&self.library),
            handle: NonNull::new(handle)?,
        })
    }

    /// A whole script file, in UTF-8.
    pub fn read(&self, script: &str) -> Option<Track> {
        let mut bytes = script.as_bytes().to_vec();
        // SAFETY: `bytes` lives through the call, which copies it; a null codepage means UTF-8.
        let handle = unsafe {
            (self.library.functions.ass_read_memory)(
                self.library.handle.as_ptr(),
                bytes.as_mut_ptr().cast(),
                bytes.len(),
                ptr::null(),
            )
        };
        self.track(handle)
    }

    /// A script of which only the head (styles) is known; lines are added as they come.
    pub fn begin(&self, header: &[u8]) -> Option<Track> {
        // SAFETY: the library is alive, the new track is checked, and the header is copied.
        unsafe {
            let track = self.track((self.library.functions.ass_new_track)(self.library.handle.as_ptr()))?;
            (self.library.functions.ass_process_codec_private)(
                track.handle.as_ptr(),
                header.as_ptr().cast(),
                length(header),
            );
            Some(track)
        }
    }

    /// What `track` shows at `time` on a picture of `size`.
    pub fn draw(&mut self, track: &mut Track, time: Duration, size: (u32, u32)) -> Option<Overlay> {
        let (width, height) = (c_int::try_from(size.0).ok()?, c_int::try_from(size.1).ok()?);
        if width == 0 || height == 0 || !Arc::ptr_eq(&self.library, &track.library) {
            return None;
        }
        // SAFETY: renderer and track are alive and of the same library. The images live until the next call on the
        // renderer, which `&mut self` keeps from happening while they are read; `next` is null at the end.
        let images: Vec<&Image> = unsafe {
            (self.library.functions.ass_set_frame_size)(self.handle.as_ptr(), width, height);
            let mut next = (self.library.functions.ass_render_frame)(
                self.handle.as_ptr(),
                track.handle.as_ptr(),
                millis(time),
                ptr::null_mut(),
            );
            std::iter::from_fn(|| {
                let image = next.as_ref()?;
                next = image.next;
                Some(image)
            })
            .filter(|image| image.width > 0 && image.height > 0 && !image.bitmap.is_null())
            .collect()
        };
        compose(&images)
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: made by this library, freed once, before the library.
        unsafe { (self.library.functions.ass_renderer_done)(self.handle.as_ptr()) }
    }
}

/// Lays the images over each other in one picture just large enough for them.
fn compose(images: &[&Image]) -> Option<Overlay> {
    let x = images.iter().map(|image| image.x).min()?;
    let y = images.iter().map(|image| image.y).min()?;
    let right = images.iter().map(|image| image.x + image.width).max()?;
    let bottom = images.iter().map(|image| image.y + image.height).max()?;
    let (width, height) = ((right - x) as usize, (bottom - y) as usize);
    let mut pixels = vec![0; width * height * 4];
    for image in images {
        let [red, green, blue, clear] = image.color.to_be_bytes();
        let (left, top) = ((image.x - x) as usize, (image.y - y) as usize);
        for row in 0..image.height as usize {
            // SAFETY: ass.h: the bitmap has `height` rows `stride` apart, of which the last may be only `width` long.
            let coverage = unsafe {
                std::slice::from_raw_parts(image.bitmap.add(row * image.stride as usize), image.width as usize)
            };
            let start = ((top + row) * width + left) * 4;
            let line = pixels[start..].as_chunks_mut::<4>().0.iter_mut();
            for (pixel, coverage) in line.zip(coverage).filter(|(_, coverage)| **coverage > 0) {
                let alpha = u32::from(*coverage) * u32::from(255 - clear) / 255;
                for (value, color) in pixel.iter_mut().zip([blue, green, red, 255]) {
                    *value = ((u32::from(color) * alpha + u32::from(*value) * (255 - alpha) + 127) / 255) as u8;
                }
            }
        }
    }
    Some(Overlay {
        x,
        y,
        width: width as u32,
        height: height as u32,
        pixels,
    })
}
