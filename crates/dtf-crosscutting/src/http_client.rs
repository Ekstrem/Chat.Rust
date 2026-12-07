//! Reusable reqwest clients configured once during application startup.

use std::time::Duration;

use reqwest::{Client, IntoUrl, Method, RequestBuilder};

/// Settings applied by [`HttpClient::new`] through `reqwest::Client::builder`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpClientConfig {
    timeout: Duration,
    user_agent: String,
}

impl HttpClientConfig {
    pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

    pub fn new(user_agent: impl Into<String>) -> Self {
        Self {
            timeout: Self::DEFAULT_TIMEOUT,
            user_agent: user_agent.into(),
        }
    }

    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub const fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn user_agent(&self) -> &str {
        &self.user_agent
    }
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self::new(concat!(
            env!("CARGO_PKG_NAME"),
            "/",
            env!("CARGO_PKG_VERSION")
        ))
    }
}

/// A cheaply cloneable owner of a single configured reqwest connection pool.
///
/// Construct this once at startup and clone or share it. Request methods reuse
/// the inner client; they never construct a new `Client` or connection pool.
#[derive(Debug, Clone)]
pub struct HttpClient {
    client: Client,
}

impl HttpClient {
    /// Builds the underlying client with the configured timeout and user-agent.
    pub fn new(config: HttpClientConfig) -> Result<Self, reqwest::Error> {
        let client = Client::builder()
            .timeout(config.timeout)
            .user_agent(config.user_agent)
            .build()?;
        Ok(Self { client })
    }

    /// Accesses the shared client for reqwest APIs not covered by this wrapper.
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// Starts a request using the existing client and its connection pool.
    pub fn request(&self, method: Method, url: impl IntoUrl) -> RequestBuilder {
        self.client.request(method, url)
    }

    /// Starts a GET request using the existing client and its connection pool.
    pub fn get(&self, url: impl IntoUrl) -> RequestBuilder {
        self.client.get(url)
    }
}
