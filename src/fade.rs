//! When the controls and the pointer are seen.

use std::time::{Duration, Instant};

const STAYS: Duration = Duration::from_secs(2);
const FADES: Duration = Duration::from_millis(200);

/// Shown when the mouse or a key moves, gone two seconds later unless something holds it.
#[derive(Debug, Clone, Copy)]
pub struct Fade {
    last_use: Instant,
    is_held: bool,
}

impl Fade {
    pub fn new(now: Instant) -> Self {
        Self {
            last_use: now,
            is_held: false,
        }
    }

    pub fn show(&mut self, now: Instant) {
        self.last_use = now;
    }

    /// While held it stays; let go, the two seconds start again.
    pub fn hold(&mut self, is_held: bool, now: Instant) {
        if self.is_held && !is_held {
            self.last_use = now;
        }
        self.is_held = is_held;
    }

    /// 1.0 is seen, 0.0 is gone.
    pub fn opacity(&self, now: Instant) -> f32 {
        let idle = now.saturating_duration_since(self.last_use);
        if self.is_held || idle <= STAYS {
            return 1.0;
        }
        (1.0 - (idle - STAYS).as_secs_f32() / FADES.as_secs_f32()).max(0.0)
    }

    pub fn is_fading(&self, now: Instant) -> bool {
        let opacity = self.opacity(now);
        opacity > 0.0 && opacity < 1.0
    }

    /// Whether time alone will change it.
    pub fn is_waiting(&self, now: Instant) -> bool {
        !self.is_held && self.opacity(now) > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_go_two_seconds_after_the_last_move() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut fade = Fade::new(start);
        assert_eq!((fade.opacity(at(1990)), fade.is_fading(at(1990))), (1.0, false));
        assert!(fade.is_fading(at(2100)) && fade.is_waiting(at(2100)));
        assert_eq!((fade.opacity(at(2300)), fade.is_waiting(at(2300))), (0.0, false));
        fade.show(at(5000));
        assert_eq!(fade.opacity(at(6000)), 1.0);
    }

    #[test]
    fn should_stay_while_held_and_then_wait_again() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut fade = Fade::new(start);
        fade.hold(true, at(1));
        assert_eq!((fade.opacity(at(60)), fade.is_waiting(at(60))), (1.0, false));
        fade.hold(false, at(60));
        assert_eq!((fade.opacity(at(61)), fade.opacity(at(63))), (1.0, 0.0));
    }
}
