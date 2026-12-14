//! A rolling window of physical SDL reports that were actually mapped in Test.
//! Sampling stops when the controller goes idle. Never time synthetic clicks.
use padrelay::relay::Observation;

const MAX_AGE_MS: u64 = 3_000;
const CAPACITY: usize = 64;

pub(super) struct Timing {
    last: u64,
    samples: [(u64, u64); CAPACITY],
    next: usize,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            last: 0,
            samples: [(0, 0); CAPACITY],
            next: 0,
        }
    }
}

impl Timing {
    pub(super) fn mapped(&mut self, report: Option<Observation>, slot: usize, now: u64) {
        if let Some(report) = report
            && report.slot == slot
            && report.stamp > self.last
            && let Some(delay) = report.elapsed_ns()
        {
            self.add(report.stamp, now, delay);
        }
    }

    fn add(&mut self, stamp: u64, now: u64, delay_ns: u64) {
        if stamp <= self.last {
            return;
        }
        self.last = stamp;
        // A held input from before Test was opened is a seed, not a new report.
        if delay_ns / 1_000_000 > now.min(MAX_AGE_MS) {
            return;
        }
        self.samples[self.next] = (now, delay_ns);
        self.next = (self.next + 1) % CAPACITY;
    }

    fn read(&self, now: u64) -> Option<(usize, u64, u64)> {
        let mut sum = 0;
        let mut count = 0;
        let mut peak = 0;
        for &(at, elapsed) in &self.samples {
            if elapsed != 0 && now.saturating_sub(at) < MAX_AGE_MS {
                sum += elapsed;
                peak = peak.max(elapsed);
                count += 1;
            }
        }
        (count != 0).then(|| (count, sum / count as u64, peak))
    }

    pub(super) fn status(&self, now: u64) -> String {
        match self.read(now) {
            Some((n, avg, peak)) => format!(
                "{:.2} ms average  ·  {:.2} ms peak\n{n} {} in the last 3 seconds",
                avg as f64 / 1e6,
                peak as f64 / 1e6,
                if n == 1 { "report" } else { "reports" }
            ),
            None => "Move a stick on your controller to measure.".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_only_fresh_physical_reports() {
        let mut t = Timing::default();
        t.mapped(None, 0, 1);
        t.add(14, 2, 80_000_000);
        t.add(14, 4, 500);
        assert!(t.read(55).is_none());
        t.add(100, 10, 2_000_000);
        t.add(100, 20, 8_000_000);
        t.add(110, 30, 4_000_000);
        assert_eq!(t.read(40), Some((2, 3_000_000, 4_000_000)));
        assert_eq!(t.read(3010), Some((1, 4_000_000, 4_000_000)));
        assert!(t.read(3030).is_none());
        for n in 0..240 {
            t.add(500 + n, 5000 + n, 10_000);
        }
        assert_eq!(t.read(5240), Some((64, 10_000, 10_000)));
    }
}
