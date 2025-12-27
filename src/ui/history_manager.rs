use crate::ui::history::{AveragePoint, DurationPoint, TimeSeries};
use rust_decimal::Decimal;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub struct HistoryManager {
    rps_series: TimeSeries<DurationPoint>,
    retry_series: TimeSeries<DurationPoint>,
    error_series: TimeSeries<DurationPoint>,
    request_latency_series: TimeSeries<AveragePoint>,
    response_latency_series: TimeSeries<AveragePoint>,
    last_shift_time: Option<u64>,
}

impl HistoryManager {
    pub fn new() -> Self {
        Self {
            rps_series: TimeSeries::new(),
            retry_series: TimeSeries::new(),
            error_series: TimeSeries::new(),
            request_latency_series: TimeSeries::new(),
            response_latency_series: TimeSeries::new(),
            last_shift_time: None,
        }
    }

    pub fn spawner_hit(&mut self) {
        self.check_and_shift_timeline();
        self.rps_series.add_sample(Decimal::ONE);
    }

    pub fn retry_hit(&mut self) {
        self.check_and_shift_timeline();
        self.retry_series.add_sample(Decimal::ONE);
    }

    pub fn error_hit(&mut self) {
        self.check_and_shift_timeline();
        self.error_series.add_sample(Decimal::ONE);
    }

    pub fn request_latency(&mut self, latency_ms: Decimal) {
        self.check_and_shift_timeline();
        self.request_latency_series.add_sample(latency_ms);
    }

    pub fn response_latency(&mut self, latency_ms: Decimal) {
        self.check_and_shift_timeline();
        self.response_latency_series.add_sample(latency_ms);
    }

    pub fn spawner_get_slice(&mut self, graph_width: usize) -> Vec<Option<Decimal>> {
        self.check_and_shift_timeline();
        self.rps_series.get_last_n_seconds(graph_width)
    }

    pub fn retry_get_slice(&mut self, graph_width: usize) -> Vec<Option<Decimal>> {
        self.check_and_shift_timeline();
        self.retry_series.get_last_n_seconds(graph_width)
    }

    pub fn error_get_slice(&mut self, graph_width: usize) -> Vec<Option<Decimal>> {
        self.check_and_shift_timeline();
        self.error_series.get_last_n_seconds(graph_width)
    }

    pub fn request_latency_get_slice(&mut self, graph_width: usize) -> Vec<Option<Decimal>> {
        self.check_and_shift_timeline();
        self.request_latency_series.get_last_n_seconds(graph_width)
    }

    pub fn response_latency_get_slice(&mut self, graph_width: usize) -> Vec<Option<Decimal>> {
        self.check_and_shift_timeline();
        self.response_latency_series.get_last_n_seconds(graph_width)
    }

    fn check_and_shift_timeline(&mut self) -> bool {
        let current_second = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();

        if self.last_shift_time.is_none() {
            self.last_shift_time = Some(current_second);
            return false;
        }

        let last_shift = self.last_shift_time.unwrap();
        let seconds_elapsed = current_second.saturating_sub(last_shift);

        if seconds_elapsed > 0 {
            self.rps_series.shift(seconds_elapsed as usize);
            self.retry_series.shift(seconds_elapsed as usize);
            self.error_series.shift(seconds_elapsed as usize);
            self.request_latency_series.shift(seconds_elapsed as usize);
            self.response_latency_series.shift(seconds_elapsed as usize);
            self.last_shift_time = Some(current_second);
            return true;
        }
        false
    }

    pub fn reset(&mut self) {
        self.rps_series = TimeSeries::new();
        self.retry_series = TimeSeries::new();
        self.error_series = TimeSeries::new();
        self.request_latency_series = TimeSeries::new();
        self.response_latency_series = TimeSeries::new();
        self.last_shift_time = None;
    }

    // Stats methods for UI
    pub fn spawner_rate(&mut self) -> (Decimal, Decimal) {
        self.check_and_shift_timeline();
        self.rps_series.get_averages()
    }

    pub fn retry_rate(&mut self) -> (Decimal, Decimal) {
        self.check_and_shift_timeline();
        self.retry_series.get_averages()
    }

    pub fn error_rate(&mut self) -> (Decimal, Decimal) {
        self.check_and_shift_timeline();
        self.error_series.get_averages()
    }

    pub fn request_latency_rate(&mut self) -> (Decimal, Decimal) {
        self.check_and_shift_timeline();
        self.request_latency_series.get_averages()
    }

    pub fn response_latency_rate(&mut self) -> (Decimal, Decimal) {
        self.check_and_shift_timeline();
        self.response_latency_series.get_averages()
    }

    pub fn get_requests_total(&mut self) -> Decimal {
        self.check_and_shift_timeline();
        self.rps_series.get_total()
    }

    pub fn get_retries_total(&mut self) -> Decimal {
        self.check_and_shift_timeline();
        self.retry_series.get_total()
    }

    pub fn get_errors_total(&mut self) -> Decimal {
        self.check_and_shift_timeline();
        self.error_series.get_total()
    }

    // Legacy compatibility methods for existing UI code
    pub fn push_stats(
        &mut self,
        rps: Decimal,
        retries: Decimal,
        errors: Decimal,
        request_latency: Decimal,
        response_latency: Decimal,
    ) {
        self.check_and_shift_timeline();
        if rps > Decimal::ZERO {
            self.rps_series.add_sample(rps);
        }
        if retries > Decimal::ZERO {
            self.retry_series.add_sample(retries);
        }
        if errors > Decimal::ZERO {
            self.error_series.add_sample(errors);
        }
        if request_latency > Decimal::ZERO {
            self.request_latency_series.add_sample(request_latency);
        }
        if response_latency > Decimal::ZERO {
            self.response_latency_series.add_sample(response_latency);
        }
    }

    pub fn get_rps_data(&mut self, width: usize) -> Vec<Option<Decimal>> {
        self.spawner_get_slice(width)
    }

    pub fn get_retry_data(&mut self, width: usize) -> Vec<Option<Decimal>> {
        self.retry_get_slice(width)
    }

    pub fn get_error_data(&mut self, width: usize) -> Vec<Option<Decimal>> {
        self.error_get_slice(width)
    }
}

impl Default for HistoryManager {
    fn default() -> Self {
        Self::new()
    }
}

// Global history manager access
static GLOBAL_HISTORY_MANAGER: OnceLock<Arc<Mutex<HistoryManager>>> = OnceLock::new();

pub fn set_global_history_manager(manager: Arc<Mutex<HistoryManager>>) {
    GLOBAL_HISTORY_MANAGER.set(manager).ok();
}

pub fn history() -> Arc<Mutex<HistoryManager>> {
    GLOBAL_HISTORY_MANAGER
        .get()
        .expect("Global history manager not initialized")
        .clone()
}
