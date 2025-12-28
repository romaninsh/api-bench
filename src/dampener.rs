use rust_decimal::Decimal;

/// Calculate adjusted rate based on target rate, actual rate, and time since last error
///
/// When dampener hits a rate limit error, it fixes the rate at the actual achieved rate.
/// Over time, it gradually increases back toward the target rate.
/// After `target_rate` seconds, it returns to the full target rate.
///
/// # Arguments
/// * `target_rate` - The desired request rate (R)
/// * `actual_rate` - The actually achieved rate (A)
/// * `seconds_since_error` - Time elapsed since last rate limit error
///
/// # Returns
/// Adjusted rate that should be used for next requests
pub fn apply_rate(
    target_rate: Decimal,
    actual_rate: Decimal,
    seconds_since_error: Decimal,
) -> Decimal {
    if seconds_since_error <= Decimal::ZERO {
        return actual_rate;
    }

    // Linear interpolation from actual_rate to target_rate over target_rate seconds
    let progress = seconds_since_error / target_rate;
    let clamped_progress = progress.min(Decimal::ONE);

    actual_rate + (target_rate - actual_rate) * clamped_progress
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_apply_rate_examples() {
        // (100, 90, 1) should return 90.1
        assert_eq!(
            apply_rate(Decimal::from(100), Decimal::from(90), Decimal::from(1)),
            Decimal::new(901, 1)
        );

        // (100, 90, 100) should return 100
        assert_eq!(
            apply_rate(Decimal::from(100), Decimal::from(90), Decimal::from(100)),
            Decimal::from(100)
        );

        // (100, 90, 50) should return 95 (halfway point)
        assert_eq!(
            apply_rate(Decimal::from(100), Decimal::from(90), Decimal::from(50)),
            Decimal::from(95)
        );

        // Zero seconds should return actual rate
        assert_eq!(
            apply_rate(Decimal::from(100), Decimal::from(90), Decimal::from(0)),
            Decimal::from(90)
        );

        // Negative seconds should return actual rate
        assert_eq!(
            apply_rate(Decimal::from(100), Decimal::from(90), Decimal::from(-1)),
            Decimal::from(90)
        );
    }
}
