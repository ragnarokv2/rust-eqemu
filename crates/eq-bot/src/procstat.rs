//! The memory and CPU time of server processes, read from the operating system while bots play: what a
//! comparison of two servers (crates/eq-bot/tests/compare_cpp.rs) puts next to the bots' latencies.
//! Linux reads `/proc`, Windows asks the process API; elsewhere nothing is read.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// One reading of a process.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// resident memory (Linux) or working set (Windows)
    pub rss_mb: f64,
    /// user and kernel CPU time since the process started
    pub cpu_secs: f64,
}

/// A process to watch and the name it has in the report.
#[derive(Clone, Debug)]
pub struct Watched {
    pub name: String,
    pub pid: u32,
}

/// What one process used while it was watched.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ProcUsage {
    pub name: String,
    pub pid: u32,
    pub samples: usize,
    pub peak_rss_mb: f64,
    pub mean_rss_mb: f64,
    /// CPU time between the first and the last reading
    pub cpu_secs: f64,
    /// the process ended while it was watched: a crash, as nothing stops a server during a run
    pub exited: bool,
}

/// Reads `pid`; `None` when the process has ended or cannot be read.
pub fn sample(pid: u32) -> Option<Sample> {
    imp::sample(pid)
}

/// Reads the watched processes every `every` on a thread of its own until [`Sampler::finish`].
pub struct Sampler {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<Vec<ProcUsage>>,
}

#[derive(Default)]
struct Acc {
    samples: usize,
    peak: f64,
    sum: f64,
    first_cpu: Option<f64>,
    last_cpu: f64,
    exited: bool,
}

impl Acc {
    fn add(&mut self, s: Option<Sample>) {
        if self.exited {
            return;
        }
        let Some(s) = s else {
            // never read at all: not a process this platform can read, not a crash
            self.exited = self.samples > 0;
            return;
        };
        self.samples += 1;
        self.peak = self.peak.max(s.rss_mb);
        self.sum += s.rss_mb;
        self.first_cpu.get_or_insert(s.cpu_secs);
        self.last_cpu = s.cpu_secs;
    }

    fn usage(&self, w: &Watched) -> ProcUsage {
        ProcUsage {
            name: w.name.clone(),
            pid: w.pid,
            samples: self.samples,
            peak_rss_mb: self.peak,
            mean_rss_mb: if self.samples == 0 {
                0.0
            } else {
                self.sum / self.samples as f64
            },
            cpu_secs: self.first_cpu.map_or(0.0, |f| (self.last_cpu - f).max(0.0)),
            exited: self.exited,
        }
    }
}

impl Sampler {
    pub fn start(procs: Vec<Watched>, every: Duration) -> Sampler {
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut acc: Vec<Acc> = procs.iter().map(|_| Acc::default()).collect();
            loop {
                for (w, a) in procs.iter().zip(acc.iter_mut()) {
                    a.add(sample(w.pid));
                }
                if st.load(Ordering::Relaxed) {
                    break;
                }
                // short sleeps, so that finish() does not wait for a whole interval
                let mut left = every;
                while !left.is_zero() && !st.load(Ordering::Relaxed) {
                    let d = left.min(Duration::from_millis(100));
                    eq_clock::real::thread_sleep(d);
                    left -= d;
                }
            }
            procs
                .iter()
                .zip(acc.iter())
                .map(|(w, a)| a.usage(w))
                .collect()
        });
        Sampler { stop, thread }
    }

    /// Takes a last reading and returns what every process used, in the order they were given.
    pub fn finish(self) -> Vec<ProcUsage> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.join().unwrap_or_default()
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::Sample;

    unsafe extern "C" {
        fn sysconf(name: i32) -> i64;
    }
    const SC_CLK_TCK: i32 = 2;

    pub fn sample(pid: u32) -> Option<Sample> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        // SAFETY: sysconf reads a constant of the system and touches no memory of ours.
        let ticks = unsafe { sysconf(SC_CLK_TCK) }.max(1) as f64;
        parse(&stat, &status, ticks)
    }

    /// `stat` and `status` of /proc/<pid>; `None` for a zombie (it ended, nobody has waited for it).
    pub(super) fn parse(stat: &str, status: &str, ticks: f64) -> Option<Sample> {
        // the name in parentheses may hold spaces: the fields start after its last ')'
        let f: Vec<&str> = stat[stat.rfind(')')? + 1..].split_whitespace().collect();
        if matches!(f.first(), Some(&"Z") | Some(&"X") | None) {
            return None;
        }
        // fields 14 and 15 of the man page (utime, stime) are the 12th and 13th after the name
        let utime: f64 = f.get(11)?.parse().ok()?;
        let stime: f64 = f.get(12)?.parse().ok()?;
        let rss_kb: f64 = status
            .lines()
            .find_map(|l| l.strip_prefix("VmRSS:"))
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        Some(Sample {
            rss_mb: rss_kb / 1024.0,
            cpu_secs: (utime + stime) / ticks,
        })
    }
}

#[cfg(windows)]
mod imp {
    use super::Sample;

    #[repr(C)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_ws: usize,
        ws: usize,
        quota_peak_paged: usize,
        quota_paged: usize,
        quota_peak_nonpaged: usize,
        quota_nonpaged: usize,
        pagefile: usize,
        peak_pagefile: usize,
    }
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
        fn GetExitCodeProcess(h: isize, code: *mut u32) -> i32;
        fn GetProcessTimes(h: isize, c: *mut u64, e: *mut u64, k: *mut u64, u: *mut u64) -> i32;
        fn K32GetProcessMemoryInfo(h: isize, c: *mut Counters, cb: u32) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const PROCESS_VM_READ: u32 = 0x0010;
    const STILL_ACTIVE: u32 = 259;

    pub fn sample(pid: u32) -> Option<Sample> {
        // SAFETY: the handle is checked, used only for the reads below (each writes into a value of
        // the size it is told) and closed on every path.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid);
            if h == 0 {
                return None;
            }
            let r = (|| {
                let mut code = 0u32;
                if GetExitCodeProcess(h, &mut code) == 0 || code != STILL_ACTIVE {
                    return None;
                }
                let (mut c, mut e, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
                if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) == 0 {
                    return None;
                }
                let mut m: Counters = std::mem::zeroed();
                m.cb = std::mem::size_of::<Counters>() as u32;
                if K32GetProcessMemoryInfo(h, &mut m, m.cb) == 0 {
                    return None;
                }
                Some(Sample {
                    rss_mb: m.ws as f64 / 1048576.0,
                    // FILETIME counts 100 ns
                    cpu_secs: (k + u) as f64 / 1e7,
                })
            })();
            CloseHandle(h);
            r
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    pub fn sample(_pid: u32) -> Option<super::Sample> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn this_process_reads_as_alive_with_memory_and_cpu_time() {
        // burn a little CPU so the reading is not zero
        let mut x = 0u64;
        for i in 0..20_000_000u64 {
            x = x.wrapping_mul(31).wrapping_add(i);
        }
        std::hint::black_box(x);
        let s = sample(std::process::id()).expect("this process");
        assert!(s.rss_mb > 1.0, "{s:?}");
        assert!(s.cpu_secs > 0.0, "{s:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_zombie_or_a_name_with_spaces_and_parentheses_parse_right() {
        let status = "Name:\tx\nVmRSS:\t  20480 kB\n";
        let alive = "42 (a (b) c) S 1 2 3 4 5 6 7 8 9 10 300 100 0 0";
        let s = imp::parse(alive, status, 100.0).unwrap();
        assert_eq!(
            s,
            Sample {
                rss_mb: 20.0,
                cpu_secs: 4.0
            }
        );
        let zombie = "42 (zone) Z 1 2 3 4 5 6 7 8 9 10 300 100 0 0";
        assert_eq!(imp::parse(zombie, status, 100.0), None);
    }

    #[test]
    fn a_process_that_ends_while_watched_is_marked_and_one_never_read_is_not() {
        let mut a = Acc::default();
        a.add(Some(Sample {
            rss_mb: 10.0,
            cpu_secs: 1.0,
        }));
        a.add(Some(Sample {
            rss_mb: 30.0,
            cpu_secs: 4.0,
        }));
        a.add(None);
        a.add(Some(Sample {
            rss_mb: 99.0,
            cpu_secs: 9.0,
        }));
        let u = a.usage(&Watched {
            name: "zone".into(),
            pid: 7,
        });
        assert!(u.exited);
        assert_eq!((u.samples, u.peak_rss_mb, u.mean_rss_mb), (2, 30.0, 20.0));
        assert_eq!(u.cpu_secs, 3.0);

        let mut never = Acc::default();
        never.add(None);
        assert!(
            !never
                .usage(&Watched {
                    name: "x".into(),
                    pid: 1
                })
                .exited
        );
    }

    #[test]
    fn the_sampler_stops_at_once_and_reports_each_process() {
        let me = std::process::id();
        let s = Sampler::start(
            vec![Watched {
                name: "me".into(),
                pid: me,
            }],
            Duration::from_secs(30),
        );
        eq_clock::real::thread_sleep(Duration::from_millis(50));
        let t = eq_clock::real::now();
        let u = s.finish();
        assert!(t.elapsed() < Duration::from_secs(2));
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].name, "me");
        #[cfg(any(target_os = "linux", windows))]
        assert!(u[0].samples >= 1 && !u[0].exited);
    }
}
