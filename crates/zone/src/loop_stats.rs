//! Optional timing of the zone's main loop (`serve`), for the eq-bot soak report. Off unless a
//! test sets `Server::loop_stats`; nothing in the C++ corresponds to it.
//!
//! The loop is one task per zone: a handler that awaits MySQL, or a per-tick scan that grows
//! with the number of mobs, delays every other client. Each arm of the loop is timed in wall
//! time and in CPU time of the zone thread; wall minus CPU is the time spent waiting (database,
//! locks, being descheduled by a busy host), CPU is the time spent working.

use std::time::Duration;

/// Samples are kept up to this many per series (a 10 minute soak ticks about 19000 times).
const CAP: usize = 200_000;

#[derive(Default)]
pub struct Series(Vec<u32>);

impl Series {
    pub fn push(&mut self, v: u32) {
        if self.0.len() < CAP {
            self.0.push(v);
        }
    }

    /// (samples, p50, p95, max)
    pub fn summary(&self) -> (usize, u32, u32, u32) {
        let mut v = self.0.clone();
        v.sort_unstable();
        let at = |p: f64| v.get(((v.len() as f64 * p) as usize).min(v.len().saturating_sub(1)));
        (
            v.len(),
            at(0.5).copied().unwrap_or(0),
            at(0.95).copied().unwrap_or(0),
            v.last().copied().unwrap_or(0),
        )
    }
}

#[derive(Default)]
pub struct LoopStats {
    /// `Server::process` per 32 ms tick: wall and thread CPU, microseconds
    pub tick_wall_us: Series,
    pub tick_cpu_us: Series,
    /// how late the tick started against its schedule, microseconds
    pub tick_lag_us: Series,
    /// datagrams received since the previous tick
    pub udp_per_tick: Series,
    /// datagrams waiting in the socket reader's queue when a tick starts
    pub udp_queue: Series,
    /// the largest per-client backlog at a tick (unacknowledged packets + buffered + unread)
    pub client_backlog_max: Series,
    pub clients: Series,
    /// one datagram through `Net::on_udp` (wall)
    pub udp_wall_us: Series,
    /// a world or queryserv message through `on_link_event` and the deferred work
    pub link_wall_us: Series,
    pub link_cpu_us: Series,
    /// the stream tick (resends, flush)
    pub stream_wall_us: Series,
    pub udp_since_tick: u32,
    /// wall time of each phase of `Server::process`, by name
    pub phases: std::collections::BTreeMap<&'static str, Series>,
    /// wall time of `handle_packet` per client opcode (emu opcode number), microseconds
    pub handlers: std::collections::BTreeMap<u16, Series>,
    /// the same handlers' thread CPU time: wall - cpu is time spent waiting (database, locks, the
    /// operating system running something else)
    pub handlers_cpu: std::collections::BTreeMap<u16, Series>,
    /// entity ids taken, NPCs and corpses per tick, and their last values (a leak shows as a last
    /// value that stays high after every client left)
    pub ids_in_use: Series,
    pub npcs: Series,
    pub corpses: Series,
    pub last_counts: [u32; 3],
}

/// One row of the report: name, unit, (samples, p50, p95, max).
pub type Row = (&'static str, &'static str, (usize, u32, u32, u32));

impl LoopStats {
    pub fn rows(&self) -> Vec<Row> {
        let mut wait = Series::default();
        // wait = wall - cpu per tick, from the two series (same length)
        for (w, c) in self.tick_wall_us.0.iter().zip(&self.tick_cpu_us.0) {
            wait.push(w.saturating_sub(*c));
        }
        let mut rows = vec![
            ("tick wall", "us", self.tick_wall_us.summary()),
            ("tick cpu", "us", self.tick_cpu_us.summary()),
            ("tick waiting (wall - cpu)", "us", wait.summary()),
            ("tick start lag", "us", self.tick_lag_us.summary()),
            ("datagrams per tick", "n", self.udp_per_tick.summary()),
            ("udp reader queue at tick", "n", self.udp_queue.summary()),
            (
                "largest client backlog",
                "n",
                self.client_backlog_max.summary(),
            ),
            ("clients", "n", self.clients.summary()),
            ("entity ids in use", "n", self.ids_in_use.summary()),
            ("npcs", "n", self.npcs.summary()),
            ("corpses", "n", self.corpses.summary()),
            (
                "ids in use at the last tick",
                "n",
                (
                    1,
                    self.last_counts[0],
                    self.last_counts[0],
                    self.last_counts[0],
                ),
            ),
            (
                "npcs at the last tick",
                "n",
                (
                    1,
                    self.last_counts[1],
                    self.last_counts[1],
                    self.last_counts[1],
                ),
            ),
            (
                "corpses at the last tick",
                "n",
                (
                    1,
                    self.last_counts[2],
                    self.last_counts[2],
                    self.last_counts[2],
                ),
            ),
            ("one datagram (on_udp)", "us", self.udp_wall_us.summary()),
            ("link message wall", "us", self.link_wall_us.summary()),
            ("link message cpu", "us", self.link_cpu_us.summary()),
            ("stream tick wall", "us", self.stream_wall_us.summary()),
        ];
        for (name, s) in &self.phases {
            rows.push((*name, "us", s.summary()));
        }
        // the handlers that cost the most in total (sum of the samples), at most 8
        let mut hs: Vec<_> = self.handlers.iter().collect();
        hs.sort_by_key(|(_, s)| std::cmp::Reverse(s.0.iter().map(|v| u64::from(*v)).sum::<u64>()));
        for (op, s) in hs.into_iter().take(8) {
            rows.push((
                Box::leak(format!("handler: {}", eq_rof2::EmuOp(*op).name()).into_boxed_str()),
                "us",
                s.summary(),
            ));
            if let Some(c) = self.handlers_cpu.get(op) {
                rows.push((
                    Box::leak(
                        format!("handler cpu: {}", eq_rof2::EmuOp(*op).name()).into_boxed_str(),
                    ),
                    "us",
                    c.summary(),
                ));
            }
        }
        rows
    }
}

/// CPU time (kernel + user) of the calling thread. shortcut: Windows and Linux;
/// elsewhere 0, so wall - cpu reads as all waiting.
#[cfg(windows)]
pub fn thread_cpu() -> Duration {
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn GetThreadTimes(
            t: isize,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }
    let (mut c, mut e, mut k, mut u) = (
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
    );
    // SAFETY: the four out parameters are valid FILETIMEs for the duration of the call.
    unsafe {
        if GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) == 0 {
            return Duration::ZERO;
        }
    }
    let ticks = |f: &FileTime| (u64::from(f.high) << 32) | u64::from(f.low);
    Duration::from_nanos((ticks(&k) + ticks(&u)) * 100)
}

/// Linux: the first field of `/proc/thread-self/schedstat` is the thread's on-CPU time in nanoseconds.
#[cfg(target_os = "linux")]
pub fn thread_cpu() -> Duration {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok())
        .map_or(Duration::ZERO, Duration::from_nanos)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn thread_cpu() -> Duration {
    Duration::ZERO
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles() {
        let mut s = Series::default();
        for i in 1..=100 {
            s.push(i);
        }
        assert_eq!(s.summary(), (100, 51, 96, 100));
        assert_eq!(Series::default().summary(), (0, 0, 0, 0));
    }
}
