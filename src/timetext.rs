//! Times as people write them.

use std::time::Duration;

/// `0:05`, `12:04`, `1:02:03`.
pub fn time_text(time: Duration) -> String {
    let secs = time.as_secs();
    let (hours, minutes, secs) = (secs / 3600, secs / 60 % 60, secs % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

/// `90`, `1:30`, `01:02:03.5`.
pub fn parse_time(text: &str) -> Option<Duration> {
    let mut seconds = 0.0;
    for part in text.trim().split(':') {
        let part: f64 = part.trim().parse().ok().filter(|part: &f64| *part >= 0.0)?;
        seconds = seconds * 60.0 + part;
    }
    Duration::try_from_secs_f64((seconds * 1000.0).round() / 1000.0).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_read_a_time() {
        let seconds = |text| parse_time(text).map(|time| time.as_secs_f64());
        assert_eq!(seconds("90"), Some(90.0));
        assert_eq!(seconds("1:30"), Some(90.0));
        assert_eq!(seconds("1:02:03.5"), Some(3723.5));
        for wrong in ["", "a", "-5", "1:", "nan", "inf"] {
            assert_eq!(seconds(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn should_write_hours_only_when_there_are_any() {
        let text = |secs| time_text(Duration::from_secs(secs));
        assert_eq!(
            [text(0), text(5), text(724), text(3723)],
            ["0:00", "0:05", "12:04", "1:02:03"]
        );
    }
}
