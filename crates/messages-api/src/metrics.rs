//! Stable application metrics shared with the .NET Messages scrape contract.
//! Only the .NET runtime and Kestrel families are platform-specific exclusions.

use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

use async_trait::async_trait;
use axum::{
    extract::{MatchedPath, Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use messages_application::{AccessVerdict, AccessVerdictClient};
use messages_storage::AddressedIntegrationEvent;
use prometheus::{
    Counter, Histogram, HistogramOpts, HistogramVec, IntCounter, IntCounterVec, IntGauge,
    IntGaugeVec, Opts, Registry, TextEncoder,
};
use sqlx::PgPool;

use crate::QueryState;

#[derive(Clone)]
struct ProcessMetrics {
    cpu: Counter,
    memory: IntGauge,
    last_cpu: Arc<Mutex<f64>>,
}

#[derive(Clone)]
pub(crate) struct MessagesMetrics {
    registry: Registry,
    sse_events_sent: IntCounter,
    http_duration: HistogramVec,
    process: ProcessMetrics,
    pools: Vec<(&'static str, PgPool)>,
    db_connections_usage: IntGaugeVec,
    db_connections_max: IntGaugeVec,
    eventbus_published: IntCounterVec,
    eventbus_consumed: IntCounterVec,
    eventbus_dead_letter: IntCounterVec,
    eventbus_lag: IntGaugeVec,
    eventbus_handler_duration: HistogramVec,
    http_client_duration: HistogramVec,
    http_client_active: IntGaugeVec,
}

impl MessagesMetrics {
    pub(crate) fn new() -> Result<Self, prometheus::Error> {
        let registry = Registry::new();
        let info = IntGauge::with_opts(
            Opts::new(
                "messages_service_info",
                "Идентификатор сервиса для Grafana (label service)",
            )
            .const_label("otel_scope_name", "Chat.Service")
            .const_label("service", "messages")
            .const_label("service_name", "messages"),
        )?;
        info.set(1);
        registry.register(Box::new(info))?;

        let sse_events_sent = IntCounter::with_opts(
            Opts::new(
                "messages_sse_events_sent_total",
                "Отправленные SSE-события по типу (event_type)",
            )
            .const_label("otel_scope_name", "Chat.Sse")
            .const_label("event_type", AddressedIntegrationEvent::TYPE),
        )?;
        registry.register(Box::new(sse_events_sent.clone()))?;
        // Existing Grafana panels select the OTel metric and use le=0.1/0.5.
        let http_duration = HistogramVec::new(
            HistogramOpts::new(
                "http_server_request_duration_seconds",
                "Duration of matched HTTP requests until response headers in seconds",
            )
            .buckets(duration_buckets()),
            &[
                "http_route",
                "http_request_method",
                "http_response_status_code",
            ],
        )?;
        registry.register(Box::new(http_duration.clone()))?;

        let cpu = Counter::with_opts(Opts::new(
            "messages_process_cpu_time_seconds_total",
            "Total user and system CPU time consumed by the Messages process",
        ))?;
        registry.register(Box::new(cpu.clone()))?;
        let memory = IntGauge::with_opts(Opts::new(
            "messages_process_memory_working_set_bytes",
            "Messages process resident working set in bytes",
        ))?;
        registry.register(Box::new(memory.clone()))?;

        let db_connections_usage = IntGaugeVec::new(
            Opts::new(
                "db_client_connections_usage",
                "Currently established connections in each Messages PostgreSQL pool",
            ),
            &["pool"],
        )?;
        registry.register(Box::new(db_connections_usage.clone()))?;
        let db_connections_max = IntGaugeVec::new(
            Opts::new(
                "db_client_connections_max",
                "Configured maximum connections in each Messages PostgreSQL pool",
            ),
            &["pool"],
        )?;
        registry.register(Box::new(db_connections_max.clone()))?;

        let eventbus_published = IntCounterVec::new(
            Opts::new(
                "eventbus_published_total",
                "Domain events successfully published by Messages",
            ),
            &["event_type"],
        )?;
        registry.register(Box::new(eventbus_published.clone()))?;
        let eventbus_consumed = IntCounterVec::new(
            Opts::new(
                "eventbus_consumed_total",
                "Domain events successfully handled by each Messages subscriber",
            ),
            &["event_type", "consumer"],
        )?;
        registry.register(Box::new(eventbus_consumed.clone()))?;
        let eventbus_dead_letter = IntCounterVec::new(
            Opts::new(
                "eventbus_dead_letter_total",
                "Failed Messages subscriber invocations; no transport redelivery is implied",
            ),
            &["event_type", "consumer"],
        )?;
        registry.register(Box::new(eventbus_dead_letter.clone()))?;
        let eventbus_lag = IntGaugeVec::new(
            Opts::new(
                "eventbus_consumer_lag",
                "Currently executing Messages subscriber invocations",
            ),
            &["consumer"],
        )?;
        registry.register(Box::new(eventbus_lag.clone()))?;
        let eventbus_handler_duration = HistogramVec::new(
            HistogramOpts::new(
                "eventbus_handler_duration_seconds",
                "Messages subscriber execution duration in seconds",
            )
            .buckets(duration_buckets()),
            &["event_type", "consumer"],
        )?;
        registry.register(Box::new(eventbus_handler_duration.clone()))?;

        let http_client_duration = HistogramVec::new(
            HistogramOpts::new(
                "http_client_request_duration_seconds",
                "AccessControl verdict client operation duration in seconds",
            )
            .buckets(duration_buckets()),
            &["operation"],
        )?;
        registry.register(Box::new(http_client_duration.clone()))?;
        let http_client_active = IntGaugeVec::new(
            Opts::new(
                "http_client_active_requests",
                "Currently executing AccessControl verdict client operations",
            ),
            &["operation"],
        )?;
        registry.register(Box::new(http_client_active.clone()))?;

        Ok(Self {
            registry,
            sse_events_sent,
            http_duration,
            process: ProcessMetrics {
                cpu,
                memory,
                last_cpu: Arc::new(Mutex::new(0.0)),
            },
            pools: Vec::new(),
            db_connections_usage,
            db_connections_max,
            eventbus_published,
            eventbus_consumed,
            eventbus_dead_letter,
            eventbus_lag,
            eventbus_handler_duration,
            http_client_duration,
            http_client_active,
        })
    }

    pub(crate) fn with_pools(mut self, command: PgPool, read: PgPool) -> Self {
        self.pools = vec![("command", command), ("read", read)];
        self
    }

    pub(crate) fn event_sent(&self) {
        self.sse_events_sent.inc();
    }

    pub(crate) fn event_published(&self, event_type: &str) {
        self.eventbus_published
            .with_label_values(&[event_type])
            .inc();
    }

    pub(crate) fn start_consumer(&self, event_type: &str, consumer: &str) -> ConsumerMeasurement {
        let lag = self.eventbus_lag.with_label_values(&[consumer]);
        lag.inc();
        ConsumerMeasurement {
            consumed: self
                .eventbus_consumed
                .with_label_values(&[event_type, consumer]),
            dead_letter: self
                .eventbus_dead_letter
                .with_label_values(&[event_type, consumer]),
            duration: self
                .eventbus_handler_duration
                .with_label_values(&[event_type, consumer]),
            lag,
            started: Instant::now(),
            succeeded: false,
        }
    }

    fn start_http_client(&self, operation: &'static str) -> HttpClientMeasurement {
        let active = self.http_client_active.with_label_values(&[operation]);
        active.inc();
        HttpClientMeasurement {
            active,
            duration: self.http_client_duration.with_label_values(&[operation]),
            started: Instant::now(),
        }
    }

    fn sample_process_and_pools(&self) {
        let (cpu, memory) = process_usage();
        let mut previous = self.process.last_cpu.lock().expect("process metrics mutex");
        self.process.cpu.inc_by((cpu - *previous).max(0.0));
        *previous = cpu;
        self.process.memory.set(memory);
        drop(previous);

        for (name, pool) in &self.pools {
            self.db_connections_usage
                .with_label_values(&[*name])
                .set(i64::from(pool.size()));
            self.db_connections_max
                .with_label_values(&[*name])
                .set(i64::from(pool.options().get_max_connections()));
        }
    }

    fn encode(&self) -> Result<String, prometheus::Error> {
        self.sample_process_and_pools();
        TextEncoder::new().encode_to_string(&self.registry.gather())
    }
}

pub(crate) struct ConsumerMeasurement {
    consumed: IntCounter,
    dead_letter: IntCounter,
    duration: Histogram,
    lag: IntGauge,
    started: Instant,
    succeeded: bool,
}

impl ConsumerMeasurement {
    pub(crate) fn success(&mut self) {
        if !self.succeeded {
            self.succeeded = true;
            self.consumed.inc();
        }
    }
}

impl Drop for ConsumerMeasurement {
    fn drop(&mut self) {
        if !self.succeeded {
            self.dead_letter.inc();
        }
        self.lag.dec();
        self.duration.observe(self.started.elapsed().as_secs_f64());
    }
}

struct HttpClientMeasurement {
    active: IntGauge,
    duration: Histogram,
    started: Instant,
}

impl Drop for HttpClientMeasurement {
    fn drop(&mut self) {
        self.active.dec();
        self.duration.observe(self.started.elapsed().as_secs_f64());
    }
}

/// Instruments the outbound port without changing its fail-closed verdict contract.
pub(crate) struct MeteredAccessVerdictClient {
    inner: Arc<dyn AccessVerdictClient>,
    metrics: MessagesMetrics,
}

impl MeteredAccessVerdictClient {
    pub(crate) fn new(inner: Arc<dyn AccessVerdictClient>, metrics: MessagesMetrics) -> Self {
        Self { inner, metrics }
    }
}

#[async_trait]
impl AccessVerdictClient for MeteredAccessVerdictClient {
    async fn can_read(&self, product: &str, role: &str, target: &str) -> AccessVerdict {
        let _measurement = self.metrics.start_http_client("can_read");
        self.inner.can_read(product, role, target).await
    }

    async fn can_write(&self, product: &str, role: &str, target: &str) -> AccessVerdict {
        let _measurement = self.metrics.start_http_client("can_write");
        self.inner.can_write(product, role, target).await
    }
}

fn duration_buckets() -> Vec<f64> {
    vec![
        0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
    ]
}

pub(crate) async fn observe_http(
    State(metrics): State<MessagesMetrics>,
    request: Request,
    next: Next,
) -> Response {
    // Axum supplies a registered template; never fall back to a raw URI.
    let route = request.extensions().get::<MatchedPath>().cloned();
    let method = match *request.method() {
        Method::GET => "GET",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::DELETE => "DELETE",
        Method::HEAD => "HEAD",
        Method::OPTIONS => "OPTIONS",
        Method::PATCH => "PATCH",
        Method::CONNECT => "CONNECT",
        Method::TRACE => "TRACE",
        _ => "_OTHER",
    };
    let start = Instant::now();
    let response = next.run(request).await;
    if let Some(route) = route {
        metrics
            .http_duration
            .with_label_values(&[
                route.as_str().trim_start_matches('/'),
                method,
                response.status().as_str(),
            ])
            .observe(start.elapsed().as_secs_f64());
    }
    response
}

pub(crate) async fn scrape(State(state): State<QueryState>) -> Response {
    let Some(notifications) = state.notifications else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match notifications.metrics().encode() {
        Ok(body) => (
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8; version=0.0.4"),
            )],
            body,
        )
            .into_response(),
        Err(error) => {
            tracing::error!(%error, "Messages metrics export failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(target_os = "linux")]
fn process_usage() -> (f64, i64) {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let fields = stat
        .rsplit_once(") ")
        .map(|(_, tail)| tail)
        .unwrap_or_default();
    let fields = fields.split_whitespace().collect::<Vec<_>>();
    let ticks = fields
        .get(11)
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.0)
        + fields
            .get(12)
            .and_then(|value| value.parse::<f64>().ok())
            .unwrap_or(0.0);
    let ticks_per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    let resident_pages = statm
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(0);
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as i64;
    (
        if ticks_per_second > 0.0 {
            ticks / ticks_per_second
        } else {
            0.0
        },
        resident_pages.saturating_mul(page_size),
    )
}

#[cfg(windows)]
fn process_usage() -> (f64, i64) {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{GetCurrentProcess, GetProcessTimes},
        },
    };

    fn seconds(value: FILETIME) -> f64 {
        let ticks = ((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64;
        ticks as f64 / 10_000_000.0
    }

    unsafe {
        let process = GetCurrentProcess();
        let mut creation: FILETIME = std::mem::zeroed();
        let mut exit: FILETIME = std::mem::zeroed();
        let mut kernel: FILETIME = std::mem::zeroed();
        let mut user: FILETIME = std::mem::zeroed();
        let cpu = if GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) != 0
        {
            seconds(kernel) + seconds(user)
        } else {
            0.0
        };
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let memory = if GetProcessMemoryInfo(process, &mut counters, counters.cb) != 0 {
            counters.WorkingSetSize as i64
        } else {
            0
        };
        (cpu, memory)
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn process_usage() -> (f64, i64) {
    (0.0, 0)
}

#[cfg(test)]
mod tests {
    use tokio::sync::{mpsc, Notify};

    use super::*;

    struct FixedAccess {
        read: AccessVerdict,
        write: AccessVerdict,
    }

    #[async_trait]
    impl AccessVerdictClient for FixedAccess {
        async fn can_read(&self, _product: &str, _role: &str, _target: &str) -> AccessVerdict {
            self.read.clone()
        }

        async fn can_write(&self, _product: &str, _role: &str, _target: &str) -> AccessVerdict {
            self.write.clone()
        }
    }

    #[tokio::test]
    async fn outbound_verdicts_remain_identical_and_create_real_observations() {
        let read = AccessVerdict {
            allowed: false,
            reason: "точная причина отказа".into(),
            escalation_role: Some("@LM".into()),
        };
        let write = AccessVerdict {
            allowed: true,
            reason: "разрешено без изменений".into(),
            escalation_role: Some("@AR".into()),
        };
        let metrics = MessagesMetrics::new().unwrap();
        let initial = metrics.encode().unwrap();
        assert!(!initial.contains("http_client_request_duration_seconds"));
        assert!(!initial.contains("http_client_active_requests"));
        let client = MeteredAccessVerdictClient::new(
            Arc::new(FixedAccess {
                read: read.clone(),
                write: write.clone(),
            }),
            metrics.clone(),
        );

        assert_eq!(client.can_read("Chat", "@BE", "Chat").await, read);
        assert_eq!(client.can_write("Chat", "@BE", "@DO").await, write);

        let body = metrics.encode().unwrap();
        assert_metric(&body, "http_client_active_requests", "can_read", 0);
        assert_metric(&body, "http_client_active_requests", "can_write", 0);
        assert_metric(
            &body,
            "http_client_request_duration_seconds_count",
            "can_read",
            1,
        );
        assert_metric(
            &body,
            "http_client_request_duration_seconds_count",
            "can_write",
            1,
        );
    }

    struct BlockingAccess {
        entered: mpsc::UnboundedSender<()>,
        release: Arc<Notify>,
    }

    #[async_trait]
    impl AccessVerdictClient for BlockingAccess {
        async fn can_read(&self, _product: &str, _role: &str, _target: &str) -> AccessVerdict {
            self.entered.send(()).unwrap();
            self.release.notified().await;
            AccessVerdict {
                allowed: true,
                reason: "released".into(),
                escalation_role: None,
            }
        }

        async fn can_write(&self, _product: &str, _role: &str, _target: &str) -> AccessVerdict {
            self.entered.send(()).unwrap();
            self.release.notified().await;
            AccessVerdict {
                allowed: false,
                reason: "cancelled or released".into(),
                escalation_role: None,
            }
        }
    }

    #[tokio::test]
    async fn outbound_active_requests_drop_after_completion_and_cancellation() {
        let metrics = MessagesMetrics::new().unwrap();
        let (entered, mut entered_rx) = mpsc::unbounded_channel();
        let release = Arc::new(Notify::new());
        let client = Arc::new(MeteredAccessVerdictClient::new(
            Arc::new(BlockingAccess {
                entered,
                release: release.clone(),
            }),
            metrics.clone(),
        ));

        let read = tokio::spawn({
            let client = client.clone();
            async move { client.can_read("Chat", "@BE", "Chat").await }
        });
        entered_rx.recv().await.unwrap();
        let body = metrics.encode().unwrap();
        assert_metric(&body, "http_client_active_requests", "can_read", 1);
        assert_metric(
            &body,
            "http_client_request_duration_seconds_count",
            "can_read",
            0,
        );
        release.notify_one();
        assert!(read.await.unwrap().allowed);

        let write = tokio::spawn(async move { client.can_write("Chat", "@BE", "@DO").await });
        entered_rx.recv().await.unwrap();
        let body = metrics.encode().unwrap();
        assert_metric(&body, "http_client_active_requests", "can_read", 0);
        assert_metric(&body, "http_client_active_requests", "can_write", 1);
        write.abort();
        assert!(write.await.unwrap_err().is_cancelled());

        let body = metrics.encode().unwrap();
        assert_metric(&body, "http_client_active_requests", "can_read", 0);
        assert_metric(&body, "http_client_active_requests", "can_write", 0);
        assert_metric(
            &body,
            "http_client_request_duration_seconds_count",
            "can_read",
            1,
        );
        assert_metric(
            &body,
            "http_client_request_duration_seconds_count",
            "can_write",
            1,
        );
    }

    fn assert_metric(body: &str, name: &str, operation: &str, value: i64) {
        let expected = format!("{name}{{operation=\"{operation}\"}} {value}");
        assert!(
            body.lines().any(|line| line == expected),
            "missing `{expected}` in scrape:\n{body}"
        );
    }
}
