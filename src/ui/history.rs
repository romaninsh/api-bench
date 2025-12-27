use rust_decimal::Decimal;
use std::collections::VecDeque;

pub trait DataPoint: Clone + std::fmt::Debug {
    fn new_sample(&mut self, value: Decimal);
    fn get_value(&self) -> Decimal;
    fn reset(&mut self);
}

#[derive(Debug, Clone, Default)]
pub struct DurationPoint {
    value: Decimal,
}

impl DurationPoint {
    pub fn new() -> Self {
        Self {
            value: Decimal::ZERO,
        }
    }
}

impl DataPoint for DurationPoint {
    fn new_sample(&mut self, value: Decimal) {
        self.value += value;
    }

    fn get_value(&self) -> Decimal {
        self.value
    }

    fn reset(&mut self) {
        self.value = Decimal::ZERO;
    }
}

#[derive(Debug, Clone, Default)]
pub struct AveragePoint {
    total: Decimal,
    count: Decimal,
}

impl AveragePoint {
    pub fn new() -> Self {
        Self {
            total: Decimal::ZERO,
            count: Decimal::ZERO,
        }
    }
}

impl DataPoint for AveragePoint {
    fn new_sample(&mut self, value: Decimal) {
        self.total += value;
        self.count += Decimal::ONE;
    }

    fn get_value(&self) -> Decimal {
        if self.count > Decimal::ZERO {
            self.total / self.count
        } else {
            Decimal::ZERO
        }
    }

    fn reset(&mut self) {
        self.total = Decimal::ZERO;
        self.count = Decimal::ZERO;
    }
}

#[derive(Debug, Clone)]
pub struct TimeSeriesPoint<T: DataPoint> {
    pub data: T,
}

#[derive(Debug)]
pub struct TimeSeries<T: DataPoint> {
    points: VecDeque<T>,
    max_points: usize,
    total: Decimal,
    total60: Decimal,
}

impl<T: DataPoint> TimeSeries<T>
where
    T: DataPoint + Default,
{
    pub fn new() -> Self {
        Self {
            points: VecDeque::new(),
            max_points: 300, // 5 minutes at 1 second per point
            total: Decimal::ZERO,
            total60: Decimal::ZERO,
        }
    }

    pub fn with_capacity(max_points: usize) -> Self {
        Self {
            points: VecDeque::with_capacity(max_points),
            max_points,
            total: Decimal::ZERO,
            total60: Decimal::ZERO,
        }
    }

    pub fn add_sample(&mut self, value: Decimal) {
        // Update totals
        self.total += value;
        self.total60 += value;

        if let Some(last_data) = self.points.back_mut() {
            // Add to current second bucket
            last_data.new_sample(value);
        } else {
            // Create first bucket
            let mut data = T::default();
            data.new_sample(value);
            self.points.push_back(data);
        }
    }

    pub fn shift(&mut self, seconds: usize) {
        if seconds == 0 {
            return;
        }

        // Add empty buckets for elapsed seconds
        for _ in 0..seconds {
            let data = T::default();
            self.points.push_back(data);
        }

        // Remove old points that exceed max_points
        while self.points.len() > self.max_points {
            self.points.pop_front();
        }

        // Recalculate total60 to include only the last 60 points
        if self.points.len() > 60 {
            self.total60 = Decimal::ZERO;
            for point in self.points.iter().rev().take(60) {
                self.total60 += point.get_value();
            }
        }
    }

    pub fn get_last_n_seconds(&self, width: usize) -> Vec<Option<Decimal>> {
        let mut result = vec![None; width];
        let len = self.points.len();

        for i in 0..width {
            if i < len {
                let index = len - 1 - i;
                result[width - 1 - i] = Some(self.points[index].get_value());
            }
        }

        result
    }

    pub fn latest(&self) -> Option<Decimal> {
        self.points.back().map(|p| p.get_value())
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn get_total(&self) -> Decimal {
        self.total
    }

    pub fn get_total60(&self) -> Decimal {
        self.total60
    }

    pub fn get_averages(&self) -> (Decimal, Decimal) {
        let total_time = self.points.len() as u64;
        let total60_time = std::cmp::min(60, self.points.len()) as u64;

        let avg_1m = if total60_time > 0 {
            self.total60 / Decimal::from(total60_time)
        } else {
            Decimal::ZERO
        };

        let avg_total = if total_time > 0 {
            self.total / Decimal::from(total_time)
        } else {
            Decimal::ZERO
        };

        (avg_1m, avg_total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_duration_point_accumulation() {
        let mut series: TimeSeries<DurationPoint> = TimeSeries::new();

        // Add samples to current bucket
        series.add_sample(Decimal::from(5));
        series.add_sample(Decimal::from(3));
        series.add_sample(Decimal::from(2));

        assert_eq!(series.len(), 1);
        assert_eq!(series.latest(), Some(Decimal::from(10)));

        // Shift to new second
        series.shift(1);
        series.add_sample(Decimal::from(7));
        assert_eq!(series.len(), 2);
        assert_eq!(series.latest(), Some(Decimal::from(7)));
    }

    #[test]
    fn test_average_point_calculation() {
        let mut series: TimeSeries<AveragePoint> = TimeSeries::new();

        // Add samples to current bucket
        series.add_sample(Decimal::from(10));
        series.add_sample(Decimal::from(20));
        series.add_sample(Decimal::from(30));

        assert_eq!(series.len(), 1);
        assert_eq!(series.latest(), Some(Decimal::from(20))); // (10+20+30)/3 = 20

        // Shift to new second
        series.shift(1);
        series.add_sample(Decimal::from(50));
        assert_eq!(series.len(), 2);
        assert_eq!(series.latest(), Some(Decimal::from(50))); // 50/1 = 50
    }

    #[test]
    fn test_shift_functionality() {
        let mut series: TimeSeries<DurationPoint> = TimeSeries::new();

        // Add some data
        series.add_sample(Decimal::from(10));
        assert_eq!(series.len(), 1);

        // Shift by 2 seconds
        series.shift(2);
        assert_eq!(series.len(), 3); // Original + 2 empty buckets
        assert_eq!(series.latest(), Some(Decimal::ZERO)); // Latest is empty
    }

    #[test]
    fn test_total_and_total60_tracking() {
        let mut series: TimeSeries<DurationPoint> = TimeSeries::new();

        // Add 5 points with shift between each
        series.add_sample(Decimal::from(10));
        series.shift(1);
        series.add_sample(Decimal::from(20));
        series.shift(1);
        series.add_sample(Decimal::from(30));

        assert_eq!(series.get_total(), Decimal::from(60)); // 10 + 20 + 30
        assert_eq!(series.get_total60(), Decimal::from(60)); // Same since < 60 points

        let (avg_1m, avg_total) = series.get_averages();
        assert_eq!(avg_1m, Decimal::from(20)); // 60/3 = 20
        assert_eq!(avg_total, Decimal::from(20)); // Same
    }
}
