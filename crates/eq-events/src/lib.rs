//! A live feed of what happens on the server. Not in the C++: upstream writes its player events to
//! the database (and to Discord webhooks); here the same events are also kept in memory, the last
//! `capacity` of them, and handed to whoever asks over HTTP, as they happen.
//!
//! The game is not changed by this: the feed only reads what the zones already report.
//!
//! * `GET /events`: server-sent events, one per event, `id:` its sequence number and `data:` its
//!   JSON. A client that comes back with `Last-Event-ID` (a browser's `EventSource` does that by
//!   itself) or `?since=N` first gets what it missed, as far as the ring still has it.
//! * `GET /events/recent`: the events of the ring as a JSON array, oldest first (`?limit=N`, 100
//!   without, takes the newest N).
//! * `GET /events/info`: the next sequence number, the ring's size and fill, the listeners.
//!
//! Filters of the first two, all optional: `type=LOOT_ITEM,DEATH` (names or numbers),
//! `character=Name`, `zone=shortname`, `since=N`.
//!
//! An event:
//!
//! ```json
//! {"seq":7,"time":1764806400,"type":"LOOT_ITEM","type_id":14,"type_name":"Loot Item",
//!  "account_id":1,"account":"acct","character_id":12,"character":"Soandso",
//!  "guild_id":0,"guild":"","zone_id":45,"zone":"qcat","zone_name":"The Qeynos Aqueduct System",
//!  "instance_id":0,"x":1.0,"y":2.0,"z":3.0,"heading":0.0,"data":{"item_id":1001}}
//! ```
//!
//! `data` is the event's own body as the zone wrote it. Sequence numbers start at 1 when the
//! program starts; `stream` of `/events/info` is the time it started, so a reader can tell a restart.
//!
//! The port is bound on 127.0.0.1 only. The feed carries account names and what players say: a
//! site or a bot on the same machine reads it and decides what to show.
// a transport or an operator's tool: real time (docs/adr/0005-test-clock.md)
#![allow(clippy::disallowed_methods)]

use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use tokio::sync::broadcast;

/// What a zone reports of one event (ServerOP_PlayerEvent, decoded).
#[derive(Clone, Debug, Default)]
pub struct Record<'a> {
    /// unix seconds
    pub time: i64,
    pub type_id: i32,
    /// upstream's name of the event type ("Loot Item")
    pub type_name: &'a str,
    pub account_id: i64,
    pub account: &'a str,
    pub character_id: i64,
    pub character: &'a str,
    pub guild_id: i64,
    pub guild: &'a str,
    pub zone_id: i32,
    pub zone: &'a str,
    pub zone_name: &'a str,
    pub instance_id: i32,
    pub position: [f32; 4],
    /// the event's body: JSON text (anything else is passed on as a string)
    pub data: &'a [u8],
}

/// One event of the feed.
#[derive(Debug)]
pub struct Event {
    pub seq: u64,
    pub type_id: i32,
    /// `LOOT_ITEM` for "Loot Item"
    pub kind: String,
    /// lower case, for the filters
    character: String,
    zone: String,
    /// the whole event as one line of JSON
    pub json: String,
}

/// "Loot Item" -> `LOOT_ITEM`: upper case, anything that is not a letter or a digit an underscore.
pub fn kind_of(type_name: &str) -> String {
    let mut out = String::with_capacity(type_name.len());
    for c in type_name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_uppercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

/// Which events a reader wants. Empty: all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// type names (`LOOT_ITEM`) and numbers (`14`), upper case
    pub types: Vec<String>,
    /// lower case
    pub character: Option<String>,
    /// lower case short name
    pub zone: Option<String>,
}

impl Filter {
    pub fn matches(&self, e: &Event) -> bool {
        (self.types.is_empty()
            || self
                .types
                .iter()
                .any(|t| *t == e.kind || t.parse() == Ok(e.type_id)))
            && self.character.as_ref().is_none_or(|c| *c == e.character)
            && self.zone.as_ref().is_none_or(|z| *z == e.zone)
    }
}

struct Ring {
    next: u64,
    events: VecDeque<Arc<Event>>,
}

/// The ring of the last events and the channel to the listeners.
pub struct Hub {
    capacity: usize,
    started: i64,
    ring: Mutex<Ring>,
    live: broadcast::Sender<Arc<Event>>,
}

impl Hub {
    /// A hub that keeps the last `capacity` events (at least 1).
    pub fn new(capacity: usize) -> Arc<Hub> {
        let capacity = capacity.max(1);
        Arc::new(Hub {
            capacity,
            started: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64),
            ring: Mutex::new(Ring {
                next: 1,
                events: VecDeque::with_capacity(capacity.min(1024)),
            }),
            // a listener that falls this far behind reads what it missed from the ring
            live: broadcast::channel(1024).0,
        })
    }

    /// Takes an event in: it gets the next sequence number, goes into the ring and to the listeners.
    pub fn publish(&self, r: &Record) -> u64 {
        let kind = kind_of(r.type_name);
        // the zone's body goes through as it is, with its members in the zone's order (serde_json would
        // sort them by name); text that is not JSON, or JSON over several lines, is not passed as it is
        let whole = std::str::from_utf8(r.data).ok().filter(|t| {
            !t.bytes().any(|b| b < 0x20) && serde_json::from_str::<serde::de::IgnoredAny>(t).is_ok()
        });
        let data = match whole {
            Some(t) => t.trim().to_string(),
            None => serde_json::from_slice::<serde_json::Value>(r.data)
                .unwrap_or_else(|_| String::from_utf8_lossy(r.data).into_owned().into())
                .to_string(),
        };
        let mut ring = self.ring.lock().unwrap_or_else(|p| p.into_inner());
        let seq = ring.next;
        ring.next += 1;
        // serde_json writes a map's members in the order of their names unless told otherwise; the
        // line is put together by hand so that it reads in this order
        let s = |v: &str| serde_json::Value::from(v).to_string();
        let f = |v: f32| serde_json::Value::from(f64::from(v)).to_string();
        let json = format!(
            "{{\"seq\":{seq},\"time\":{},\"type\":{},\"type_id\":{},\"type_name\":{},\
             \"account_id\":{},\"account\":{},\"character_id\":{},\"character\":{},\
             \"guild_id\":{},\"guild\":{},\"zone_id\":{},\"zone\":{},\"zone_name\":{},\
             \"instance_id\":{},\"x\":{},\"y\":{},\"z\":{},\"heading\":{},\"data\":{data}}}",
            r.time,
            s(&kind),
            r.type_id,
            s(r.type_name),
            r.account_id,
            s(r.account),
            r.character_id,
            s(r.character),
            r.guild_id,
            s(r.guild),
            r.zone_id,
            s(r.zone),
            s(r.zone_name),
            r.instance_id,
            f(r.position[0]),
            f(r.position[1]),
            f(r.position[2]),
            f(r.position[3]),
        );
        let e = Arc::new(Event {
            seq,
            type_id: r.type_id,
            kind,
            character: r.character.to_lowercase(),
            zone: r.zone.to_lowercase(),
            json,
        });
        if ring.events.len() == self.capacity {
            ring.events.pop_front();
        }
        ring.events.push_back(e.clone());
        // sent under the lock: the listeners get the events in the order of their numbers
        let _ = self.live.send(e);
        seq
    }

    /// The events of the ring after sequence number `since` that pass the filter, oldest first.
    /// A `since` the hub has not reached yet is one of an earlier run of the program: all of them.
    pub fn after(&self, since: u64, filter: &Filter) -> Vec<Arc<Event>> {
        let ring = self.ring.lock().unwrap_or_else(|p| p.into_inner());
        let since = if since >= ring.next { 0 } else { since };
        ring.events
            .iter()
            .filter(|e| e.seq > since && filter.matches(e))
            .cloned()
            .collect()
    }

    /// (the next sequence number, events in the ring, the ring's size, listeners, start time)
    pub fn info(&self) -> (u64, usize, usize, usize, i64) {
        let ring = self.ring.lock().unwrap_or_else(|p| p.into_inner());
        (
            ring.next,
            ring.events.len(),
            self.capacity,
            self.live.receiver_count(),
            self.started,
        )
    }

    /// The events from now on, each as it is published.
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Event>> {
        self.live.subscribe()
    }
}

/// `a=1&b=x%20y` -> the value of `name`, percent-decoded.
pub fn query_value(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (k == name).then(|| {
            let b = v.as_bytes();
            let mut out = Vec::with_capacity(b.len());
            let mut i = 0;
            while i < b.len() {
                let hex = |i: usize| b.get(i).and_then(|c| (*c as char).to_digit(16));
                match (b[i], hex(i + 1), hex(i + 2)) {
                    (b'%', Some(h), Some(l)) => {
                        out.push((h * 16 + l) as u8);
                        i += 3;
                    }
                    (b'+', ..) => {
                        out.push(b' ');
                        i += 1;
                    }
                    (c, ..) => {
                        out.push(c);
                        i += 1;
                    }
                }
            }
            String::from_utf8_lossy(&out).into_owned()
        })
    })
}

/// The filter, `since` and `limit` of a query string.
pub fn parse_query(query: &str) -> (Filter, Option<u64>, Option<usize>) {
    let some = |name: &str| query_value(query, name).filter(|v| !v.is_empty());
    let filter = Filter {
        types: some("type")
            .map(|t| {
                t.split(',')
                    .map(|t| t.trim().to_uppercase())
                    .filter(|t| !t.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        character: some("character").map(|c| c.to_lowercase()),
        zone: some("zone").map(|z| z.to_lowercase()),
    };
    (
        filter,
        some("since").and_then(|v| v.parse().ok()),
        some("limit").and_then(|v| v.parse().ok()),
    )
}

type Stream = std::pin::Pin<
    Box<
        dyn futures_util::Stream<
                Item = Result<axum::response::sse::Event, std::convert::Infallible>,
            > + Send,
    >,
>;

/// The feed for one reader: first what the ring has after `since` (nothing without one), then each
/// event as it comes. A reader that falls behind the live channel is caught up from the ring.
fn feed(hub: Arc<Hub>, filter: Filter, since: Option<u64>) -> Stream {
    // listen first, then read the ring: an event published in between is in both and sent once
    let live = hub.subscribe();
    let backlog: VecDeque<Arc<Event>> = match since {
        Some(n) => hub.after(n, &filter).into(),
        None => VecDeque::new(),
    };
    // without `since` the reader starts at the present: nothing older than the next number
    let last = since.map_or_else(
        || hub.info().0 - 1,
        |n| if n >= hub.info().0 { 0 } else { n },
    );
    Box::pin(futures_util::stream::unfold(
        (hub, filter, live, backlog, last),
        |(hub, filter, mut live, mut backlog, mut last)| async move {
            loop {
                if let Some(e) = backlog.pop_front() {
                    if e.seq <= last {
                        continue;
                    }
                    last = e.seq;
                    let out = axum::response::sse::Event::default()
                        .id(e.seq.to_string())
                        .data(&e.json);
                    return Some((Ok(out), (hub, filter, live, backlog, last)));
                }
                match live.recv().await {
                    Ok(e) => {
                        if e.seq > last && filter.matches(&e) {
                            backlog.push_back(e);
                        } else if e.seq > last {
                            last = e.seq;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        backlog = hub.after(last, &filter).into();
                    }
                    Err(broadcast::error::RecvError::Closed) => return None,
                }
            }
        },
    ))
}

/// The routes over a hub.
pub fn router(hub: Arc<Hub>) -> axum::Router {
    use axum::extract::{RawQuery, State};
    use axum::http::{HeaderMap, header};
    use axum::response::sse::{KeepAlive, Sse};
    use axum::routing::get;

    const JSON: [(header::HeaderName, &str); 1] =
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")];
    axum::Router::new()
        .route(
            "/events",
            get(
                |State(hub): State<Arc<Hub>>, RawQuery(q): RawQuery, headers: HeaderMap| async move {
                    let (filter, since, _) = parse_query(q.as_deref().unwrap_or(""));
                    // the header a reader sends when it comes back wins over the address it was given
                    let resumed = headers
                        .get("last-event-id")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.trim().parse().ok());
                    Sse::new(feed(hub, filter, resumed.or(since))).keep_alive(KeepAlive::default())
                },
            ),
        )
        .route(
            "/events/recent",
            get(|State(hub): State<Arc<Hub>>, RawQuery(q): RawQuery| async move {
                let (filter, since, limit) = parse_query(q.as_deref().unwrap_or(""));
                let all = hub.after(since.unwrap_or(0), &filter);
                let skip = all.len().saturating_sub(limit.unwrap_or(100));
                let lines: Vec<&str> = all[skip..].iter().map(|e| e.json.as_str()).collect();
                (JSON, format!("[{}]", lines.join(",")))
            }),
        )
        .route(
            "/events/info",
            get(|State(hub): State<Arc<Hub>>| async move {
                let (next, held, capacity, listeners, started) = hub.info();
                (
                    JSON,
                    format!(
                        "{{\"stream\":{started},\"next_seq\":{next},\"held\":{held},\
                         \"capacity\":{capacity},\"listeners\":{listeners}}}"
                    ),
                )
            }),
        )
        .with_state(hub)
}

/// Serve the routes on 127.0.0.1:`port` (0 = any free port) until the task is dropped. Returns the
/// bound address and the server task. Never binds a public address.
pub async fn serve(
    port: u16,
    hub: Arc<Hub>,
) -> std::io::Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
    serve_router(port, router(hub)).await
}

/// Serve `app` on 127.0.0.1:`port` (0 = any free port) until the task is dropped: the event routes
/// together with others (`router(hub).merge(...)`). Never binds a public address.
pub async fn serve_router(
    port: u16,
    app: axum::Router,
) -> std::io::Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let addr = listener.local_addr()?;
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((addr, task))
}

#[cfg(test)]
mod tests;
