//! Languages of tracks: `et`, `est` and `et-EE` are the same one.

/// The languages to start with, the most wanted first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Languages {
    pub sound: Vec<String>,
    pub subtitles: Vec<String>,
    /// Asked for by name, so a subtitle file that does not say its language comes after one that does.
    pub are_subtitles_asked: bool,
}

impl Default for Languages {
    fn default() -> Self {
        Self {
            sound: vec!["en".to_owned()],
            subtitles: vec!["en".to_owned()],
            are_subtitles_asked: false,
        }
    }
}

/// Two letters, and the three that files use for the same.
const CODES: &[(&str, &[&str])] = &[
    ("ar", &["ara"]),
    ("bg", &["bul"]),
    ("cs", &["ces", "cze"]),
    ("da", &["dan"]),
    ("de", &["deu", "ger"]),
    ("el", &["ell", "gre"]),
    ("en", &["eng"]),
    ("es", &["spa"]),
    ("et", &["est"]),
    ("fi", &["fin"]),
    ("fr", &["fra", "fre"]),
    ("he", &["heb"]),
    ("hi", &["hin"]),
    ("hr", &["hrv"]),
    ("hu", &["hun"]),
    ("is", &["isl", "ice"]),
    ("it", &["ita"]),
    ("ja", &["jpn"]),
    ("ko", &["kor"]),
    ("lt", &["lit"]),
    ("lv", &["lav"]),
    ("nl", &["nld", "dut"]),
    ("no", &["nor", "nob", "nb"]),
    ("pl", &["pol"]),
    ("pt", &["por"]),
    ("ro", &["ron", "rum"]),
    ("ru", &["rus"]),
    ("sk", &["slk", "slo"]),
    ("sl", &["slv"]),
    ("sr", &["srp"]),
    ("sv", &["swe"]),
    ("tr", &["tur"]),
    ("uk", &["ukr"]),
    ("vi", &["vie"]),
    ("zh", &["zho", "chi"]),
];

fn base(code: &str) -> String {
    let code = code.to_lowercase();
    let base = code.split(['-', '_']).next().unwrap_or_default();
    let known = CODES.iter().find(|(_, others)| others.contains(&base));
    known.map_or(base, |(short, _)| short).to_owned()
}

pub fn is_same(one: &str, other: &str) -> bool {
    base(one) == base(other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_know_the_same_language_by_its_other_codes() {
        for (one, other) in [("et", "est"), ("EN-us", "eng"), ("ger", "deu"), ("xx", "xx")] {
            assert!(is_same(one, other), "{one} {other}");
        }
        assert!(!is_same("et", "en"));
    }
}
