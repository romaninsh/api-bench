use super::client::VantageApiClient;
use bytes::Bytes;
use http::{Method, Request, Uri};
use std::sync::Arc;

pub struct RequestBuilder {
    client: Arc<VantageApiClient>,
    method: String,
    path: String,
    headers: Vec<(String, String)>,
}

impl RequestBuilder {
    pub fn new(client: Arc<VantageApiClient>, method: &str, path: &str) -> Self {
        Self {
            client,
            method: method.to_string(),
            path: path.to_string(),
            headers: Vec::new(),
        }
    }

    pub fn header(mut self, key: &str, value: &str) -> Self {
        self.headers.push((key.to_string(), value.to_string()));
        self
    }

    pub async fn send(self) -> anyhow::Result<http::Response<Bytes>> {
        // Build full URL
        let full_url = format!("{}{}", self.client.base_url, self.path);
        let uri = full_url.parse::<Uri>()?;

        // Parse method
        let method = Method::from_bytes(self.method.as_bytes())?;

        // Create HTTP request
        let mut request_builder = Request::builder().method(method).uri(uri);

        // Add headers
        for (key, value) in &self.headers {
            request_builder = request_builder.header(key, value);
        }

        let request = request_builder.body(Bytes::new())?;

        // Send through VantageApiClient
        self.client.execute_request(request).await
    }
}
