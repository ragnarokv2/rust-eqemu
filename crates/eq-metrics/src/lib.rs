//! Optional metrics (nothing in the C++ corresponds to this). Counters, gauges and fixed-bucket
//! histograms are plain atomics; a `Registry` renders them as Prometheus text and `serve` shows
//! that on `http://127.0.0.1:<port>/metrics`. A server that is not given a port never creates a
//! registry, so nothing listens and nothing is recorded.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// Upper bounds of the histogram buckets, in microseconds (100 us .. 1 s); `+Inf` is implicit.
pub const BUCKETS_US: [u64; 8] = [100, 500, 1_000, 5_000, 10_000, 32_000, 100_000, 1_000_000];

#[derive(Default)]
pub struct Counter(AtomicU64);

impl Counter {
    pub fn inc(&self) {
        self.0.fetch_add(1, Relaxed);
    }
    pub fn add(&self, n: u64) {
        self.0.fetch_add(n, Relaxed);
    }
    pub fn get(&self) -> u64 {
        self.0.load(Relaxed)
    }
}

/// Zone threads of this process's host (`rust-server`) that ended in a panic, and that it had to start again.
/// Every zone's endpoint shows them; a zone that is its own process leaves them at 0.
pub static HOST_ZONE_PANICS: Counter = Counter(AtomicU64::new(0));
pub static HOST_ZONE_RESTARTS: Counter = Counter(AtomicU64::new(0));

#[derive(Default)]
pub struct Gauge(AtomicI64);

impl Gauge {
    pub fn set(&self, v: i64) {
        self.0.store(v, Relaxed);
    }
    pub fn get(&self) -> i64 {
        self.0.load(Relaxed)
    }
}

/// Fixed buckets (`BUCKETS_US`), a sum and a count. `observe_us` is three relaxed atomic adds.
#[derive(Default)]
pub struct Histogram {
    /// per-bucket (not cumulative) counts; the last slot is `+Inf`
    buckets: [AtomicU64; BUCKETS_US.len() + 1],
    sum_us: AtomicU64,
    count: AtomicU64,
}

impl Histogram {
    pub fn observe_us(&self, us: u64) {
        let i = BUCKETS_US
            .iter()
            .position(|&b| us <= b)
            .unwrap_or(BUCKETS_US.len());
        self.buckets[i].fetch_add(1, Relaxed);
        self.sum_us.fetch_add(us, Relaxed);
        self.count.fetch_add(1, Relaxed);
    }
    pub fn observe(&self, d: std::time::Duration) {
        self.observe_us(d.as_micros() as u64);
    }
    pub fn count(&self) -> u64 {
        self.count.load(Relaxed)
    }
    pub fn sum_us(&self) -> u64 {
        self.sum_us.load(Relaxed)
    }
    /// Per-bucket counts (not cumulative), `BUCKETS_US.len() + 1` of them.
    pub fn bucket_counts(&self) -> Vec<u64> {
        self.buckets.iter().map(|b| b.load(Relaxed)).collect()
    }
}

#[derive(Clone)]
enum Kind {
    Counter(Arc<Counter>),
    Gauge(Arc<Gauge>),
    Histogram(Arc<Histogram>),
}

impl Kind {
    fn type_name(&self) -> &'static str {
        match self {
            Kind::Counter(_) => "counter",
            Kind::Gauge(_) => "gauge",
            Kind::Histogram(_) => "histogram",
        }
    }
}

struct Series {
    labels: Vec<(String, String)>,
    kind: Kind,
}

struct Family {
    help: String,
    series: Vec<Series>,
}

/// Metric handles by name and label set. Asking twice for the same name and labels gives the same
/// handle. Create handles once and keep them; the lock is only taken here and when rendering.
#[derive(Default)]
pub struct Registry {
    families: Mutex<BTreeMap<String, Family>>,
}

type Labels<'a> = &'a [(&'a str, &'a str)];

impl Registry {
    pub fn new() -> Arc<Registry> {
        Arc::new(Registry::default())
    }

    fn get(&self, name: &str, help: &str, labels: Labels, make: impl FnOnce() -> Kind) -> Kind {
        let want: Vec<(String, String)> = labels
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let mut fams = self.families.lock().unwrap();
        let fam = fams.entry(name.to_string()).or_insert_with(|| Family {
            help: help.to_string(),
            series: Vec::new(),
        });
        if let Some(s) = fam.series.iter().find(|s| s.labels == want) {
            return s.kind.clone();
        }
        let kind = make();
        fam.series.push(Series {
            labels: want,
            kind: kind.clone(),
        });
        kind
    }

    /// Panics when `name` was already registered as another kind (a programming error).
    pub fn counter(&self, name: &str, help: &str, labels: Labels) -> Arc<Counter> {
        match self.get(name, help, labels, || Kind::Counter(Default::default())) {
            Kind::Counter(c) => c,
            _ => panic!("metric {name} is not a counter"),
        }
    }

    pub fn gauge(&self, name: &str, help: &str, labels: Labels) -> Arc<Gauge> {
        match self.get(name, help, labels, || Kind::Gauge(Default::default())) {
            Kind::Gauge(g) => g,
            _ => panic!("metric {name} is not a gauge"),
        }
    }

    /// Observed in microseconds; rendered in seconds (`le` and `_sum`), the Prometheus unit.
    pub fn histogram(&self, name: &str, help: &str, labels: Labels) -> Arc<Histogram> {
        match self.get(name, help, labels, || Kind::Histogram(Default::default())) {
            Kind::Histogram(h) => h,
            _ => panic!("metric {name} is not a histogram"),
        }
    }

    /// Shows a counter that somebody else counts in (the first handle of a name and label set stays).
    pub fn add_counter(&self, name: &str, help: &str, labels: Labels, c: Arc<Counter>) {
        self.get(name, help, labels, || Kind::Counter(c));
    }

    /// `add_counter` for a histogram.
    pub fn add_histogram(&self, name: &str, help: &str, labels: Labels, h: Arc<Histogram>) {
        self.get(name, help, labels, || Kind::Histogram(h));
    }

    /// Takes a series out again (a label value that no longer applies).
    pub fn remove(&self, name: &str, labels: Labels) {
        if let Some(f) = self.families.lock().unwrap().get_mut(name) {
            f.series.retain(|s| {
                let have = s.labels.iter().map(|(k, v)| (k.as_str(), v.as_str()));
                !have.eq(labels.iter().copied())
            });
        }
    }

    /// Prometheus text exposition format 0.0.4.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let fams = self.families.lock().unwrap();
        for (name, fam) in fams.iter() {
            let Some(first) = fam.series.first() else {
                continue;
            };
            let _ = writeln!(out, "# HELP {name} {}", escape_help(&fam.help));
            let _ = writeln!(out, "# TYPE {name} {}", first.kind.type_name());
            for s in &fam.series {
                match &s.kind {
                    Kind::Counter(c) => {
                        let _ = writeln!(out, "{name}{} {}", label_str(&s.labels, None), c.get());
                    }
                    Kind::Gauge(g) => {
                        let _ = writeln!(out, "{name}{} {}", label_str(&s.labels, None), g.get());
                    }
                    Kind::Histogram(h) => render_histogram(&mut out, name, &s.labels, h),
                }
            }
        }
        out
    }
}

fn render_histogram(out: &mut String, name: &str, labels: &[(String, String)], h: &Histogram) {
    let mut cum = 0;
    for (i, n) in h.bucket_counts().into_iter().enumerate() {
        cum += n;
        let le = match BUCKETS_US.get(i) {
            Some(us) => format!("{}", *us as f64 / 1e6),
            None => "+Inf".to_string(),
        };
        let _ = writeln!(out, "{name}_bucket{} {cum}", label_str(labels, Some(&le)));
    }
    let _ = writeln!(
        out,
        "{name}_sum{} {}",
        label_str(labels, None),
        h.sum_us() as f64 / 1e6
    );
    let _ = writeln!(out, "{name}_count{} {}", label_str(labels, None), h.count());
}

fn label_str(labels: &[(String, String)], le: Option<&str>) -> String {
    if labels.is_empty() && le.is_none() {
        return String::new();
    }
    let mut parts: Vec<String> = labels
        .iter()
        .map(|(k, v)| format!("{k}=\"{}\"", escape_label(v)))
        .collect();
    if let Some(le) = le {
        parts.push(format!("le=\"{le}\""));
    }
    format!("{{{}}}", parts.join(","))
}

/// Label values: backslash, double quote and newline are escaped.
fn escape_label(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// HELP text: backslash and newline are escaped.
fn escape_help(v: &str) -> String {
    v.replace('\\', "\\\\").replace('\n', "\\n")
}

/// Serve `GET /metrics` on 127.0.0.1:`port` (0 = any free port) until the task is dropped.
/// Returns the bound address and the server task. Never binds a public address.
pub async fn serve(
    port: u16,
    registry: Arc<Registry>,
) -> std::io::Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let addr = listener.local_addr()?;
    let app = axum::Router::new().route(
        "/metrics",
        axum::routing::get(move || {
            let r = registry.clone();
            async move {
                (
                    [(
                        axum::http::header::CONTENT_TYPE,
                        "text/plain; version=0.0.4; charset=utf-8",
                    )],
                    r.render(),
                )
            }
        }),
    );
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((addr, task))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_buckets() {
        let h = Histogram::default();
        for us in [0, 100, 101, 500, 999_999, 1_000_000, 1_000_001] {
            h.observe_us(us);
        }
        // <=100: 0,100; <=500: 101,500; <=1s: 999_999, 1_000_000; +Inf: 1_000_001
        assert_eq!(h.bucket_counts(), vec![2, 2, 0, 0, 0, 0, 0, 2, 1]);
        assert_eq!(h.count(), 7);
        assert_eq!(
            h.sum_us(),
            100 + 101 + 500 + 999_999 + 1_000_000 + 1_000_001
        );
    }

    #[test]
    fn render_format() {
        let r = Registry::new();
        r.counter("t_total", "things", &[]).add(3);
        r.gauge("t_clients", "clients", &[("zone", "a")]).set(-2);
        let h = r.histogram("t_seconds", "time", &[("phase", "x")]);
        h.observe_us(50);
        h.observe_us(2_000_000);
        let text = r.render();
        assert!(
            text.contains("# TYPE t_total counter\nt_total 3\n"),
            "{text}"
        );
        assert!(text.contains("t_clients{zone=\"a\"} -2\n"), "{text}");
        assert!(
            text.contains("t_seconds_bucket{phase=\"x\",le=\"0.0001\"} 1\n"),
            "{text}"
        );
        assert!(
            text.contains("t_seconds_bucket{phase=\"x\",le=\"1\"} 1\n"),
            "{text}"
        );
        assert!(
            text.contains("t_seconds_bucket{phase=\"x\",le=\"+Inf\"} 2\n"),
            "{text}"
        );
        assert!(
            text.contains("t_seconds_sum{phase=\"x\"} 2.00005\n"),
            "{text}"
        );
        assert!(text.contains("t_seconds_count{phase=\"x\"} 2\n"), "{text}");
    }

    #[test]
    fn same_name_and_labels_share_a_handle() {
        let r = Registry::new();
        r.counter("c", "h", &[("a", "1")]).inc();
        r.counter("c", "h", &[("a", "1")]).inc();
        r.counter("c", "h", &[("a", "2")]).inc();
        let t = r.render();
        assert!(
            t.contains("c{a=\"1\"} 2\n") && t.contains("c{a=\"2\"} 1\n"),
            "{t}"
        );
    }

    #[test]
    fn label_escaping() {
        let r = Registry::new();
        r.counter("e", "line1\nline2", &[("p", "a\"b\\c\nd")]).inc();
        let t = r.render();
        assert!(t.contains("# HELP e line1\\nline2\n"), "{t}");
        assert!(t.contains("e{p=\"a\\\"b\\\\c\\nd\"} 1\n"), "{t}");
    }

    #[tokio::test]
    async fn serves_on_localhost_only() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let r = Registry::new();
        r.counter("up_total", "x", &[]).inc();
        let (addr, task) = serve(0, r).await.unwrap();
        assert!(addr.ip().is_loopback());
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /metrics HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut body = String::new();
        s.read_to_string(&mut body).await.unwrap();
        assert!(body.starts_with("HTTP/1.1 200"), "{body}");
        assert!(body.contains("up_total 1"), "{body}");
        task.abort();
    }
}
