use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

use axum::{
    extract::{MatchedPath, Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use prometheus::{Counter, HistogramOpts, HistogramVec, IntGauge, Opts, Registry, TextEncoder};

#[derive(Clone)]
struct ProcessMetrics {
    cpu: Counter,
    memory: IntGauge,
    last_cpu: Arc<Mutex<f64>>,
}

#[derive(Clone)]
pub struct AgentsMetrics {
    registry: Registry,
    http_duration: HistogramVec,
    process: ProcessMetrics,
}

impl AgentsMetrics {
    pub fn new() -> Result<Self, prometheus::Error> {
        let registry = Registry::new();
        let info = IntGauge::with_opts(
            Opts::new("chat_service_info", "Agents service identity")
                .const_label("otel_scope_name", "Chat.Service")
                .const_label("service", "chat-agents")
                .const_label("service_name", "chat-agents"),
        )?;
        info.set(1);
        registry.register(Box::new(info))?;
        let http_duration = HistogramVec::new(
            HistogramOpts::new(
                "http_server_request_duration_seconds",
                "Matched HTTP request duration",
            )
            .buckets(vec![
                0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
            ]),
            &[
                "http_route",
                "http_request_method",
                "http_response_status_code",
            ],
        )?;
        registry.register(Box::new(http_duration.clone()))?;
        let cpu = Counter::with_opts(Opts::new(
            "process_cpu_time_seconds_total",
            "Total user and system CPU time consumed by the Agents process",
        ))?;
        registry.register(Box::new(cpu.clone()))?;
        let memory = IntGauge::with_opts(Opts::new(
            "process_memory_usage_bytes",
            "Agents process resident working set in bytes",
        ))?;
        registry.register(Box::new(memory.clone()))?;
        Ok(Self {
            registry,
            http_duration,
            process: ProcessMetrics {
                cpu,
                memory,
                last_cpu: Arc::new(Mutex::new(0.0)),
            },
        })
    }

    pub async fn observe_http(
        State(metrics): State<Self>,
        request: Request,
        next: Next,
    ) -> Response {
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

    pub async fn scrape(State(metrics): State<Self>) -> Response {
        let (cpu, memory) = process_usage();
        let mut previous = metrics
            .process
            .last_cpu
            .lock()
            .expect("process metrics mutex");
        metrics.process.cpu.inc_by((cpu - *previous).max(0.0));
        *previous = cpu;
        metrics.process.memory.set(memory);
        drop(previous);
        match TextEncoder::new().encode_to_string(&metrics.registry.gather()) {
            Ok(body) => (
                [(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8; version=0.0.4"),
                )],
                body,
            )
                .into_response(),
            Err(error) => {
                tracing::error!(%error, "Agents metrics export failed");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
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
