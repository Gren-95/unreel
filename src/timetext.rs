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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_write_hours_only_when_there_are_any() {
        let text = |secs| time_text(Duration::from_secs(secs));
        assert_eq!(
            [text(0), text(5), text(724), text(3723)],
            ["0:00", "0:05", "12:04", "1:02:03"]
        );
    }
}
