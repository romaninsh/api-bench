use super::stats_average::Average;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum StatPeriod {
    Global(Instant),
    Interval(Instant, Instant),
}

#[derive(Debug, Clone)]
pub struct Stats {
    pub rps: Average,
    pub total_requests: usize,
    pub error_count: usize,
    pub retry_count: usize,
    pub average_latency: Average,
    pub period: StatPeriod,
}

impl Default for Stats {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            rps: Average::new(),
            total_requests: 0,
            error_count: 0,
            retry_count: 0,
            average_latency: Average::new(),
            period: StatPeriod::Global(now),
        }
    }
}

impl Stats {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(stats_mutex: &Arc<Mutex<Stats>>) -> Stats {
        let stats = stats_mutex.lock().unwrap();
        let now = Instant::now();
        let mut snapshot = stats.clone();
        if let StatPeriod::Global(start) = stats.period {
            snapshot.period = StatPeriod::Interval(start, now);
        }
        snapshot
    }

    pub fn add_rps(&mut self, rps: Decimal) {
        self.rps.add_sample(rps);
    }

    pub fn add_latency(&mut self, duration: Duration) {
        self.average_latency
            .add_sample(Decimal::from(duration.as_millis() as u64));
    }

    pub fn get_average_rps(&self) -> Decimal {
        self.rps.get_value()
    }

    pub fn get_average_latency_ms(&self) -> u128 {
        self.average_latency
            .get_value()
            .to_string()
            .parse()
            .unwrap_or(0)
    }
}

impl std::ops::Add for Stats {
    type Output = Stats;

    fn add(self, other: Stats) -> Stats {
        let now = Instant::now();
        Stats {
            rps: self.rps + other.rps,
            total_requests: self.total_requests + other.total_requests,
            error_count: self.error_count + other.error_count,
            retry_count: self.retry_count + other.retry_count,
            average_latency: self.average_latency + other.average_latency,
            period: StatPeriod::Interval(
                match self.period {
                    StatPeriod::Global(start) => start,
                    StatPeriod::Interval(start, _) => start,
                },
                now,
            ),
        }
    }
}

impl std::ops::Sub for Stats {
    type Output = Stats;

    fn sub(self, other: Stats) -> Stats {
        let now = Instant::now();
        Stats {
            rps: self.rps - other.rps,
            total_requests: self.total_requests.saturating_sub(other.total_requests),
            error_count: self.error_count.saturating_sub(other.error_count),
            retry_count: self.retry_count.saturating_sub(other.retry_count),
            average_latency: self.average_latency - other.average_latency,
            period: StatPeriod::Interval(
                match other.period {
                    StatPeriod::Global(start) => start,
                    StatPeriod::Interval(start, _) => start,
                },
                now,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn test_stats_rps_operations() {
        // First second: 10 RPS
        let mut first_second = Stats::new();
        first_second.add_rps(dec!(10));
        assert_eq!(first_second.get_average_rps(), dec!(10));

        // Second second: 9 RPS
        let mut second_second = Stats::new();
        second_second.add_rps(dec!(9));
        assert_eq!(second_second.get_average_rps(), dec!(9));

        // Average RPS after 2 seconds: (10+9)/2 = 9.5
        let two_seconds = first_second.clone() + second_second.clone();
        assert_eq!(two_seconds.get_average_rps(), dec!(9.5));

        // Third second: 8 RPS
        let mut third_second = Stats::new();
        third_second.add_rps(dec!(8));
        assert_eq!(third_second.get_average_rps(), dec!(8));

        // Average RPS after 3 seconds: (10+9+8)/3 = 9
        let three_seconds = two_seconds + third_second;
        assert_eq!(three_seconds.get_average_rps(), dec!(9));

        // Subtract first second: (9+8)/2 = 8.5
        let without_first = three_seconds - first_second;
        assert_eq!(without_first.get_average_rps(), dec!(8.5));
    }

    #[test]
    fn test_stats_snapshot_and_subtraction() {
        let stats = Arc::new(Mutex::new(Stats::new()));

        // Initial snapshot
        let stats_before = Stats::snapshot(&stats);
        assert_eq!(stats_before.total_requests, 0);

        // Simulate some activity
        {
            let mut stats_guard = stats.lock().unwrap();
            stats_guard.total_requests = 100;
            stats_guard.error_count = 5;
            stats_guard.retry_count = 10;
            stats_guard.add_rps(dec!(15));
            stats_guard.add_latency(Duration::from_millis(150));
        }

        // Wait a bit to simulate time passing
        thread::sleep(Duration::from_millis(10));

        // Take another snapshot
        let stats_after = Stats::snapshot(&stats);
        assert_eq!(stats_after.total_requests, 100);

        // Calculate difference
        let stats_1s = stats_after - stats_before;
        assert_eq!(stats_1s.total_requests, 100);
        assert_eq!(stats_1s.error_count, 5);
        assert_eq!(stats_1s.retry_count, 10);
        assert_eq!(stats_1s.get_average_rps(), dec!(15));

        // Check period type
        match stats_1s.period {
            StatPeriod::Interval(start, end) => {
                assert!(end > start);
            }
            _ => panic!("Expected Interval period"),
        }
    }

    #[test]
    fn test_duration_compatibility() {
        let mut stats = Stats::new();
        stats.add_latency(Duration::from_millis(100));
        stats.add_latency(Duration::from_millis(200));
        assert_eq!(stats.get_average_latency_ms(), 150); // (100+200)/2
    }
}
