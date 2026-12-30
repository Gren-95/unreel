//! Plain subtitles (SRT, WebVTT) turned into the ASS format that libass draws.

use std::fmt::Write;
use std::time::Duration;

use gstreamer::glib;

/// For files that are not UTF-8: Western Europe, and the Baltic languages. Estonian is the same in both but for š and ž.
const WESTERN: &str = "WINDOWS-1252";
const BALTIC: &str = "WINDOWS-1257";
/// Š š Ž ž in the Baltic one, which every Latvian or Lithuanian film has; letters of Icelandic only in the Western one.
const BALTIC_LETTERS: [u8; 4] = [0xd0, 0xf0, 0xde, 0xfe];

/// The look of plain subtitles: near-white with a near-black outline, as mpv's here. Colours are blue, green, red.
pub const HEADER: &str = "[Script Info]
ScriptType: v4.00+
PlayResY: 720
WrapStyle: 0
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, \
StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Noto Sans,46,&H00F9FAFA,&H00F9FAFA,&H00090A0C,&H00090A0C,0,0,0,0,100,100,0,0,1,2.5,0,2,40,40,34,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    pub start: Duration,
    pub end: Duration,
    pub text: String,
}

/// The text of a subtitle file, whatever its encoding.
pub fn decode(bytes: &[u8]) -> String {
    let utf16 = |bytes: &[u8], read: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes.as_chunks().0.iter().map(|pair| read(*pair)).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => glib::convert(bytes, "UTF-8", older_encoding(bytes)).map_or_else(
                |_| String::from_utf8_lossy(bytes).into_owned(),
                |(text, _)| String::from_utf8_lossy(&text).into_owned(),
            ),
        },
    }
}

fn older_encoding(bytes: &[u8]) -> &'static str {
    let is_baltic = bytes.iter().any(|byte| BALTIC_LETTERS.contains(byte));
    if is_baltic { BALTIC } else { WESTERN }
}

/// `01:02:03,456`, `02:03.456`.
fn time(text: &str) -> Option<Duration> {
    let mut seconds = 0.0;
    for part in text.trim().replace(',', ".").split(':') {
        let part: f64 = part.trim().parse().ok().filter(|part: &f64| *part >= 0.0)?;
        seconds = seconds * 60.0 + part;
    }
    Duration::try_from_secs_f64((seconds * 1000.0).round() / 1000.0).ok()
}

/// The lines of an SRT or WebVTT file. Everything that is not a time line with text under it is passed over.
pub fn cues(text: &str) -> Vec<Cue> {
    let mut lines = text.lines().map(str::trim_end);
    let mut cues = Vec::new();
    while let Some(line) = lines.next() {
        let Some((start, rest)) = line.split_once("-->") else {
            continue;
        };
        let end = rest.split_whitespace().next().unwrap_or_default();
        let (Some(start), Some(end)) = (time(start), time(end)) else {
            continue;
        };
        let text: Vec<&str> = lines.by_ref().take_while(|line| !line.is_empty()).collect();
        if start < end && !text.is_empty() {
            cues.push(Cue {
                start,
                end,
                text: text.join("\n"),
            });
        }
    }
    cues
}

/// SRT and WebVTT markup in ASS: bold, italic, underline and strike stay, other tags go. `{\an8}` and the like, which
/// many SRT files use, is ASS already.
pub fn to_ass(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.trim();
    while let Some(next) = rest.chars().next() {
        if let Some((tag, after)) = tag(rest) {
            let (name, is_end) = match tag.strip_prefix('/') {
                Some(name) => (name, true),
                None => (tag, false),
            };
            if matches!(name, "b" | "i" | "u" | "s") {
                let _ = write!(out, "{{\\{name}{}}}", u8::from(!is_end));
            }
            rest = after;
            continue;
        }
        if let Some((character, after)) = entity(rest) {
            out.push(character);
            rest = after;
            continue;
        }
        match next {
            '\n' => out.push_str("\\N"),
            '{' if !rest.starts_with("{\\") => out.push_str("\\{"),
            '\r' => {}
            other => out.push(other),
        }
        rest = &rest[next.len_utf8()..];
    }
    out
}

/// A tag at the start of `text`, without its brackets, and what follows it. `<3` is not a tag.
fn tag(text: &str) -> Option<(&str, &str)> {
    let inner = text.strip_prefix('<')?;
    let first = inner.trim_start_matches('/').chars().next()?;
    if !first.is_ascii_alphabetic() && !first.is_ascii_digit()
        || inner.starts_with(|c: char| c.is_ascii_digit()) && !inner.contains(':')
    {
        return None;
    }
    inner.split_once('>').filter(|(tag, _)| !tag.contains('\n'))
}

fn entity(text: &str) -> Option<(char, &str)> {
    const ENTITIES: &[(&str, char)] = &[
        ("&amp;", '&'),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&apos;", '\''),
        ("&#39;", '\''),
        ("&nbsp;", '\u{a0}'),
    ];
    let (name, character) = ENTITIES.iter().find(|(name, _)| text.starts_with(name))?;
    Some((*character, &text[name.len()..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(start: u64, end: u64, text: &str) -> Cue {
        Cue {
            start: Duration::from_millis(start),
            end: Duration::from_millis(end),
            text: text.to_owned(),
        }
    }

    #[test]
    fn should_read_western_and_baltic_letters() {
        let texts: [(&[u8], &str); 5] = [
            (
                b"Tr\xe8s bien, gar\xe7on, \xeatre",
                "Tr\u{e8}s bien, gar\u{e7}on, \u{ea}tre",
            ),
            (b"\xa1Ma\xf1ana ser\xe1!", "\u{a1}Ma\u{f1}ana ser\u{e1}!"),
            (b"K\xf8b sm\xf8r", "K\u{f8}b sm\u{f8}r"),
            (b"\xd5htust, \xe4mber \xfcle", "\u{d5}htust, \u{e4}mber \u{fc}le"),
            (
                b"\xf0okolaad, a\xe8i\xfb, \xfeinoma",
                "\u{161}okolaad, a\u{10d}i\u{16b}, \u{17e}inoma",
            ),
        ];
        for (bytes, text) in texts {
            assert_eq!(decode(bytes), text);
        }
    }

    #[test]
    fn should_read_srt_with_any_line_ends() {
        let text = "1\r\n00:00:01,000 --> 00:00:02,500\r\nOne\r\ntwo\r\n\r\n2\r\n01:00:00,000 --> 01:00:01,000 X1:0\r\nThree\r\n";
        assert_eq!(
            cues(text),
            [cue(1000, 2500, "One\ntwo"), cue(3_600_000, 3_601_000, "Three")]
        );
    }

    #[test]
    fn should_read_webvtt() {
        let text = "WEBVTT\n\nNOTE --> not a time\n\nintro\n00:01.000 --> 00:02.000 align:start\nHi\n";
        assert_eq!(cues(text), [cue(1000, 2000, "Hi")]);
    }

    #[test]
    fn should_leave_out_broken_cues() {
        let text = "1\n00:00:zz --> 00:00:02,000\nBad\n\n2\n00:00:03,000 --> 00:00:02,000\nBack\n\n3\n00:00:04,000 --> 00:00:05,000\nGood";
        assert_eq!(cues(text), [cue(4000, 5000, "Good")]);
    }

    #[test]
    fn should_turn_markup_into_ass() {
        assert_eq!(to_ass("<i>so</i> <b>it</b>\nis"), r"{\i1}so{\i0} {\b1}it{\b0}\Nis");
        assert_eq!(to_ass("<font color=\"red\">a</font><v Anna>b</v>"), "ab");
        assert_eq!(to_ass("I <3 you &amp; &lt;me&gt;"), "I <3 you & <me>");
        assert_eq!(to_ass(r"{\an8}up {brace}"), r"{\an8}up \{brace}");
    }

    #[test]
    fn should_read_other_encodings() {
        assert_eq!(decode("õäöü".as_bytes()), "õäöü");
        assert_eq!(decode(b"\xef\xbb\xbfhi"), "hi");
        assert_eq!(decode(b"\xf5\xe4\xf6\xfc\xf0\xfe"), "õäöüšž");
        assert_eq!(decode(b"\xff\xfeh\0i\0"), "hi");
    }
}
