//! Bound service startup and activation only. After Mihomo reports TUN active,
//! the tray immediately signals readiness. No panel or user input is required.
use std::time::{Duration, Instant};

pub(super) enum Window {
    Starting(Instant),
    Activating(Instant),
    Running,
    Expired,
}
impl Window {
    pub(super) fn new(now: Instant) -> Self {
        Self::Starting(now + Duration::from_secs(90))
    }

    pub(super) fn active(&mut self, now: Instant, armed: bool, keep: bool, closing: bool) -> bool {
        if closing || matches!(self, Self::Starting(end) | Self::Activating(end) if now >= *end) {
            *self = Self::Expired;
        }
        if armed && matches!(self, Self::Starting(_)) {
            *self = Self::Activating(now + Duration::from_secs(60));
        }
        if keep && matches!(self, Self::Activating(_)) {
            *self = Self::Running;
        }
        !matches!(self, Self::Expired)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn abandoned_start_expires_and_cannot_be_revived() {
        let now = Instant::now();
        let mut w = Window::new(now);
        assert!(w.active(now, false, true, false));
        assert!(!w.active(now + Duration::from_secs(90), false, false, false));
        assert!(!w.active(now + Duration::from_secs(91), true, true, false));
    }
    #[test]
    fn activation_timeout_cannot_be_extended_by_a_stalled_client() {
        let now = Instant::now();
        let mut w = Window::new(now);
        for s in [11, 55, 70] {
            assert!(w.active(now + Duration::from_secs(s), true, false, false));
        }
        assert!(!w.active(now + Duration::from_secs(71), true, true, false));
    }
    #[test]
    fn successful_activation_runs_until_stopped_or_owner_exits() {
        let now = Instant::now();
        let mut w = Window::new(now);
        assert!(w.active(now, true, false, false));
        assert!(w.active(now + Duration::from_secs(1), true, true, false));
        assert!(w.active(now + Duration::from_secs(9000), true, true, false));
        assert!(!w.active(now + Duration::from_secs(9001), true, true, true));
    }
    #[test]
    fn activation_signals_can_arrive_in_one_poll() {
        let now = Instant::now();
        let mut w = Window::new(now);
        assert!(w.active(now, true, true, false));
        assert!(w.active(now + Duration::from_secs(3600), false, false, false));
        assert!(!w.active(now + Duration::from_secs(3601), false, false, true));
    }
}
