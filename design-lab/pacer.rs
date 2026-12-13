// Keep a per-window 120 Hz grid. A Wayland grant is permission to draw,
// not a deadline. Early grants wait on the event loop so the UI thread
// can continue handling input. Never accumulate credits during a stall.
#[derive(Default)]
struct LabPacer {
    next: Option<std::time::Instant>,
    granted: Option<std::time::Instant>,
    deferred: Option<std::time::Instant>,
}

impl LabPacer {
    const PERIOD: std::time::Duration = std::time::Duration::from_nanos(8_333_334);

    fn grant(&mut self, now: std::time::Instant) -> bool {
        if self.next.is_some_and(|due| now < due) {
            self.deferred = self.next;
            return false;
        }
        self.deferred = None;
        self.granted = Some(now);
        true
    }

    // Sample animation at the scheduled tick, not the variable time spent
    // in input dispatch. Drop the old grid completely on an overrun.
    fn sample(&self, now: std::time::Instant) -> std::time::Instant {
        self.next
            .filter(|&due| now >= due && now < due + Self::PERIOD)
            .unwrap_or(now)
    }

    fn presented(&mut self, now: std::time::Instant) {
        // Use absolute time, not a delay after each render. A compositor
        // callback may drift across the grid by a fraction of a frame.
        // Charge the frame at draw start. Including the GPU submission time
        // here would add an extra frame of idle time on a slow zoom.
        let start = self
            .granted
            .take()
            .filter(|&t| now.saturating_duration_since(t) < Self::PERIOD);
        let base = self.sample(start.unwrap_or(now));
        self.next = Some(base + Self::PERIOD);
    }
}
