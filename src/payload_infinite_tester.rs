use rust_decimal::Decimal;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::sleep;

pub struct PayloadInfiniteTester<T> {
    pub receiver: mpsc::Receiver<PayloadRequest<T>>,
}

#[derive(Debug)]
pub struct PayloadRequest<T> {
    pub auth_token: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub metadata: T,
}

impl<T> PayloadInfiniteTester<T>
where
    T: Clone + Send + Sync + 'static,
{
    pub fn new(
        auth_tokens: Vec<String>,
        capacity: usize,
        url: String,
        metadata_template: T,
        spawner_rate: Option<Decimal>,
    ) -> Self {
        let (sender, receiver) = mpsc::channel(capacity);

        tokio::spawn(async move {
            let mut token_index = 0;

            match spawner_rate {
                Some(rate) => {
                    // Rate-limited spawning
                    let delay_ms = if rate > Decimal::ZERO {
                        (Decimal::from(1000) / rate)
                            .to_string()
                            .parse::<u64>()
                            .unwrap_or(100)
                    } else {
                        100
                    };

                    loop {
                        let auth_token = auth_tokens[token_index % auth_tokens.len()].clone();
                        let auth_header = format!("Bearer {}", auth_token);

                        let metadata = metadata_template.clone();

                        let request = PayloadRequest {
                            auth_token: auth_token.clone(),
                            url: format!("{}/payload", url),
                            headers: vec![("Authorization".to_string(), auth_header)],
                            metadata,
                        };

                        if sender.send(request).await.is_err() {
                            break; // Receiver dropped
                        }

                        token_index += 1;
                        sleep(Duration::from_millis(delay_ms)).await;
                    }
                }
                None => {
                    // Unlimited spawning (original behavior)
                    loop {
                        let auth_token = auth_tokens[token_index % auth_tokens.len()].clone();
                        let auth_header = format!("Bearer {}", auth_token);

                        let metadata = metadata_template.clone();

                        let request = PayloadRequest {
                            auth_token: auth_token.clone(),
                            url: format!("{}/payload", url),
                            headers: vec![("Authorization".to_string(), auth_header)],
                            metadata,
                        };

                        if sender.send(request).await.is_err() {
                            break; // Receiver dropped
                        }

                        token_index += 1;
                    }
                }
            }
        });

        Self { receiver }
    }
}
