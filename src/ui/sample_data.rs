use crate::ui::history;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const VARIATIONS: [u32; 26] = [
    5, 6, 5, 7, 8, 8, 9, 12, 14, 15, 16, 19, 23, 27, 30, 32, 35, 32, 30, 31, 30, 30, 29, 30, 32, 30,
];

pub fn spawn_sample_data_threads(changed: Arc<Mutex<bool>>) {
    // Spawner rate thread
    {
        let changed_clone = Arc::clone(&changed);
        thread::spawn(move || {
            let mut index = 0;

            loop {
                let rps = VARIATIONS[index % VARIATIONS.len()];
                let sleep_per_event = Duration::from_millis(1000 / rps as u64);
                let second_start = Instant::now();
                let deadline = second_start + Duration::from_secs(1);

                let mut _events_sent = 0;
                for i in 0..rps {
                    if Instant::now() >= deadline {
                        // Push remaining events instantly
                        for _ in i..rps {
                            history().lock().unwrap().spawner_hit();
                            *changed_clone.lock().unwrap() = true;
                            _events_sent += 1;
                        }
                        break;
                    }

                    {
                        history().lock().unwrap().spawner_hit();
                        *changed_clone.lock().unwrap() = true;
                        _events_sent += 1;
                    }

                    if i < rps - 1 {
                        thread::sleep(sleep_per_event);
                    }
                }

                // Sleep until the end of the second
                let remaining_time = deadline.saturating_duration_since(Instant::now());
                if !remaining_time.is_zero() {
                    thread::sleep(remaining_time);
                }

                index += 1;
            }
        });
    }

    // Retry rate thread
    {
        let changed_clone = Arc::clone(&changed);
        thread::spawn(move || {
            let mut index = 0;
            let mut prev_value = VARIATIONS[0];

            loop {
                index += 1;
                let current_value = VARIATIONS[index % VARIATIONS.len()];
                let retry_count = if current_value > prev_value {
                    current_value - prev_value
                } else {
                    0
                };

                if retry_count > 0 {
                    for _ in 0..retry_count {
                        history().lock().unwrap().retry_hit();
                        *changed_clone.lock().unwrap() = true;
                    }
                }

                prev_value = current_value;
                thread::sleep(Duration::from_secs(1));
            }
        });
    }

    // Error rate thread
    {
        let changed_clone = Arc::clone(&changed);
        thread::spawn(move || {
            let mut index = 0;

            loop {
                let current_value = VARIATIONS[index % VARIATIONS.len()];
                let error_count = if current_value > 30 {
                    current_value - 30
                } else {
                    0
                };

                if error_count > 0 {
                    for _ in 0..error_count {
                        history().lock().unwrap().error_hit();
                        *changed_clone.lock().unwrap() = true;
                    }
                }

                index += 1;
                thread::sleep(Duration::from_secs(1));
            }
        });
    }
}
