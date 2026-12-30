//! Reads the subtitle streams of a video file where the file is taken apart, all of them at once. So another subtitle
//! track shows at once when it is picked, and subtitles never hold up the picture.

use gstreamer as gst;
use gstreamer::prelude::*;

use crate::subtitles::{Format, Line, Subtitles};
use crate::tracks::is_picture;

/// How the MP4 and Matroska demuxers name the pads of subtitle streams.
const PAD_NAME: &str = "subtitle";

/// Follows an element that takes files apart; other elements are left alone.
pub fn watch(element: &gst::Element, subtitles: &Subtitles) {
    let is_demuxer = element
        .factory()
        .is_some_and(|factory| factory.has_type(gst::ElementFactoryType::DEMUXER));
    if !is_demuxer {
        return;
    }
    let subtitles = subtitles.clone();
    element.connect_pad_added(move |_, pad| {
        if !pad.name().starts_with(PAD_NAME) {
            return;
        }
        let subtitles = subtitles.clone();
        pad.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
            if let Some(buffer) = info.buffer() {
                // A line that makes no sense is passed over.
                let _ = take(&subtitles, pad, buffer);
            }
            gst::PadProbeReturn::Ok
        });
    });
}

fn take(subtitles: &Subtitles, pad: &gst::Pad, buffer: &gst::Buffer) -> Option<()> {
    let segment = pad.sticky_event::<gst::event::Segment>(0)?;
    let segment = segment.segment().downcast_ref::<gst::ClockTime>()?;
    // The full form: after a jump into the middle of a line, the line starts before the segment does.
    let start = segment.to_stream_time_full(buffer.pts()?)?.positive()?;
    let text = buffer.map_readable().ok()?;
    let line = Line {
        start: start.into(),
        length: buffer.duration()?.into(),
        text: text.as_slice(),
    };
    let stream = pad.stream_id()?;
    let caps = pad.current_caps()?;
    if is_picture(&caps) {
        return None;
    }
    let structure = caps.structure(0)?;
    if !structure.name().contains("x-ass") && !structure.name().contains("x-ssa") {
        subtitles.feed(&stream, Format::Plain, &line);
    } else {
        let header = structure.get::<gst::Buffer>("codec_data").ok()?;
        let header = header.map_readable().ok()?;
        subtitles.feed(&stream, Format::Styled(header.as_slice()), &line);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_not_keep_subtitles_that_are_pictures() {
        gst::init().unwrap();
        let of = |name: &str| gst::Caps::new_empty_simple(name);
        assert!(is_picture(&of("subpicture/x-pgs")) && is_picture(&of("subpicture/x-dvd")));
        assert!(!is_picture(&of("text/x-raw")) && !is_picture(&of("application/x-ass")));
    }
}
