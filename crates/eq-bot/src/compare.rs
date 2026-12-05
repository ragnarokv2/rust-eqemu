//! Two servers under the same bot load, side by side: the soak's step latencies and failures with the
//! memory and CPU time of the server processes ([`crate::procstat`]). `tests/compare_cpp.rs` runs the
//! vanilla C++ servers and the Rust ones this way and writes this report (COMPARE.md says how).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::procstat::ProcUsage;
use crate::soak::SoakReport;

/// One server stack's run.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Side {
    /// "C++" or "Rust"
    pub label: String,
    /// what was run: the build and where it came from
    pub build: String,
    /// from starting the first process to world registered with the login server and every zone
    /// process registered with world
    pub ready_ms: u64,
    pub soak: SoakReport,
    pub procs: Vec<ProcUsage>,
}

impl Side {
    pub fn peak_rss_mb(&self) -> f64 {
        self.procs.iter().map(|p| p.peak_rss_mb).sum()
    }
    pub fn mean_rss_mb(&self) -> f64 {
        self.procs.iter().map(|p| p.mean_rss_mb).sum()
    }
    pub fn cpu_secs(&self) -> f64 {
        self.procs.iter().map(|p| p.cpu_secs).sum()
    }
    /// server processes that ended during the run
    pub fn crashes(&self) -> usize {
        self.procs.iter().filter(|p| p.exited).count()
    }
    pub fn step_failures(&self) -> usize {
        self.soak.step_latencies.values().map(|s| s.failures).sum()
    }
    pub fn server_errors(&self) -> usize {
        self.soak
            .findings
            .iter()
            .filter(|f| f.kind == "ServerError")
            .map(|f| f.occurrences)
            .sum()
    }
}

/// The run of every stack, in the order they ran.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Comparison {
    pub timestamp: String,
    pub bots: usize,
    pub duration_secs: u64,
    /// the soak steps each loop ran
    pub steps: Vec<String>,
    /// the machine both ran on (operating system, CPUs)
    pub machine: String,
    pub sides: Vec<Side>,
}

/// Which way a row is better.
#[derive(Clone, Copy, PartialEq)]
enum Better {
    Lower,
    Higher,
}

impl Comparison {
    /// The rows of the summary table: (metric, value per side, which way is better).
    fn rows(&self) -> Vec<(String, Vec<f64>, Better)> {
        use Better::*;
        let per = |f: &dyn Fn(&Side) -> f64| self.sides.iter().map(f).collect::<Vec<f64>>();
        let mut r = vec![
            (
                "Stack ready (ms)".into(),
                per(&|s| s.ready_ms as f64),
                Lower,
            ),
            (
                "Loops completed".into(),
                per(&|s| s.soak.total_loops as f64),
                Higher,
            ),
            (
                "Step failures".into(),
                per(&|s| s.step_failures() as f64),
                Lower,
            ),
            (
                "Disconnects".into(),
                per(&|s| s.soak.disconnects as f64),
                Lower,
            ),
            (
                "Server processes that ended (crashes)".into(),
                per(&|s| s.crashes() as f64),
                Lower,
            ),
            (
                "Server log errors".into(),
                per(&|s| s.server_errors() as f64),
                Lower,
            ),
            (
                "Memory, peak, all processes (MB)".into(),
                per(&|s| s.peak_rss_mb()),
                Lower,
            ),
            (
                "Memory, mean, all processes (MB)".into(),
                per(&|s| s.mean_rss_mb()),
                Lower,
            ),
            ("CPU time (s)".into(), per(&|s| s.cpu_secs()), Lower),
            (
                "CPU time per loop (ms)".into(),
                per(&|s| {
                    if s.soak.total_loops == 0 {
                        f64::NAN
                    } else {
                        s.cpu_secs() * 1000.0 / s.soak.total_loops as f64
                    }
                }),
                Lower,
            ),
        ];
        for step in &self.steps {
            let lat = |s: &Side| s.soak.step_latencies.get(step).cloned().unwrap_or_default();
            r.push((
                format!("{step}: median (ms)"),
                per(&|s| lat(s).median_ms),
                Lower,
            ));
            r.push((format!("{step}: p95 (ms)"), per(&|s| lat(s).p95_ms), Lower));
            if step == "zone_in" {
                r.push((
                    format!("{step}: first, zone booting (ms)"),
                    per(&|s| lat(s).first_ms),
                    Lower,
                ));
            }
            r.push((
                format!("{step}: failures"),
                per(&|s| lat(s).failures as f64),
                Lower,
            ));
        }
        r
    }

    pub fn to_markdown(&self) -> String {
        let mut o = String::new();
        o.push_str("# Server comparison under the same bot load\n\n");
        o.push_str(&format!(
            "- **When:** {}\n- **Load:** {} bots for {} s, each looping through: {}\n- **Machine:** {}\n",
            self.timestamp,
            self.bots,
            self.duration_secs,
            self.steps.join(", "),
            self.machine
        ));
        for s in &self.sides {
            o.push_str(&format!("- **{}:** {}\n", s.label, s.build));
        }
        o.push('\n');
        let two = self.sides.len() == 2;
        o.push_str("| Metric |");
        for s in &self.sides {
            o.push_str(&format!(" {} |", s.label));
        }
        if two {
            o.push_str(&format!(
                " {} / {} |",
                self.sides[1].label, self.sides[0].label
            ));
        }
        o.push_str(" Better |\n|---|");
        for _ in &self.sides {
            o.push_str("---:|");
        }
        if two {
            o.push_str("---:|");
        }
        o.push_str("---|\n");
        for (name, vals, better) in self.rows() {
            o.push_str(&format!("| {name} |"));
            for v in &vals {
                o.push_str(&format!(" {} |", num(*v)));
            }
            if two {
                o.push_str(&format!(" {} |", ratio(vals[0], vals[1])));
            }
            o.push_str(if better == Better::Lower {
                " lower |\n"
            } else {
                " higher |\n"
            });
        }
        for s in &self.sides {
            o.push_str(&format!(
                "\n## {} processes\n\n| Process | Peak MB | Mean MB | CPU s | Ended |\n|---|---:|---:|---:|---|\n",
                s.label
            ));
            for p in &s.procs {
                o.push_str(&format!(
                    "| {} | {} | {} | {} | {} |\n",
                    p.name,
                    num(p.peak_rss_mb),
                    num(p.mean_rss_mb),
                    num(p.cpu_secs),
                    if p.exited { "yes" } else { "" }
                ));
            }
        }
        if self.sides.len() > 1 {
            o.push_str(
                "\nA ratio below 1 means the second stack has less of it. The latencies are measured by the bots \
                 (send to answer), so they include the network stack of the machine; both stacks ran on the same \
                 machine and database, one after the other.\n",
            );
        } else {
            o.push_str(
                "\nOne stack only: a baseline of this machine. The latencies are measured by the bots (send to \
                 answer), so they include the network stack of the machine.\n",
            );
        }
        o
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Writes `compare_<timestamp>.md` and `.json` into `dir`.
    pub fn save_to(&self, dir: &Path) -> std::io::Result<(PathBuf, PathBuf)> {
        std::fs::create_dir_all(dir)?;
        let md = dir.join(format!("compare_{}.md", self.timestamp));
        let js = dir.join(format!("compare_{}.json", self.timestamp));
        std::fs::write(&md, self.to_markdown())?;
        std::fs::write(&js, self.to_json())?;
        Ok((md, js))
    }
}

fn num(v: f64) -> String {
    if v.is_nan() {
        "-".into()
    } else if v.fract() == 0.0 || v.abs() >= 100.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}

fn ratio(a: f64, b: f64) -> String {
    if a.is_nan() || b.is_nan() || a == 0.0 {
        if a == 0.0 && b == 0.0 {
            "same".into()
        } else {
            "-".into()
        }
    } else {
        format!("{:.2}x", b / a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soak::{Finding, StepLatency};

    fn side(label: &str, ready: u64, loops: usize, zone_in: f64, rss: f64, cpu: f64) -> Side {
        let mut soak = SoakReport {
            total_loops: loops,
            ..Default::default()
        };
        soak.step_latencies.insert(
            "zone_in".into(),
            StepLatency {
                count: loops,
                failures: 1,
                median_ms: zone_in,
                p95_ms: zone_in * 2.0,
                first_ms: zone_in * 10.0,
                ..Default::default()
            },
        );
        soak.findings.push(Finding {
            kind: "ServerError".into(),
            occurrences: 2,
            bot_indices: vec![],
            step: None,
            detail: String::new(),
            server_log_excerpt: None,
        });
        Side {
            label: label.into(),
            build: format!("{label} build"),
            ready_ms: ready,
            soak,
            procs: vec![
                ProcUsage {
                    name: "world".into(),
                    peak_rss_mb: rss,
                    mean_rss_mb: rss / 2.0,
                    cpu_secs: cpu,
                    ..Default::default()
                },
                ProcUsage {
                    name: "zone".into(),
                    peak_rss_mb: rss,
                    mean_rss_mb: rss / 2.0,
                    cpu_secs: cpu,
                    exited: label == "C++",
                    ..Default::default()
                },
            ],
        }
    }

    #[test]
    fn the_table_puts_both_stacks_and_their_ratio_on_each_row() {
        let c = Comparison {
            timestamp: "t".into(),
            bots: 10,
            duration_secs: 300,
            steps: vec!["zone_in".into()],
            machine: "linux".into(),
            sides: vec![
                side("C++", 8000, 100, 400.0, 500.0, 60.0),
                side("Rust", 2000, 120, 100.0, 200.0, 30.0),
            ],
        };
        let md = c.to_markdown();
        assert!(
            md.contains("| Metric | C++ | Rust | Rust / C++ | Better |"),
            "{md}"
        );
        assert!(
            md.contains("| Stack ready (ms) | 8000 | 2000 | 0.25x | lower |"),
            "{md}"
        );
        assert!(
            md.contains("| Loops completed | 100 | 120 | 1.20x | higher |"),
            "{md}"
        );
        assert!(
            md.contains("| Memory, peak, all processes (MB) | 1000 | 400 | 0.40x | lower |"),
            "{md}"
        );
        assert!(
            md.contains("| CPU time per loop (ms) | 1200 | 500 | 0.42x | lower |"),
            "{md}"
        );
        assert!(
            md.contains("| zone_in: first, zone booting (ms) | 4000 | 1000 | 0.25x | lower |"),
            "{md}"
        );
        assert!(
            md.contains("| zone_in: failures | 1 | 1 | 1.00x | lower |"),
            "{md}"
        );
        assert!(
            md.contains("| Server processes that ended (crashes) | 1 | 0 | 0.00x | lower |"),
            "{md}"
        );
        assert!(
            md.contains("| Server log errors | 2 | 2 | 1.00x | lower |"),
            "{md}"
        );
        assert!(md.contains("| zone | 500 | 250 | 60 | yes |"), "{md}");
        let back: Comparison = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(back.sides[1].procs, c.sides[1].procs);
    }

    #[test]
    fn a_single_stack_has_no_ratio_column_and_no_loops_reads_as_a_dash() {
        let mut one = side("Rust", 1, 0, 1.0, 1.0, 1.0);
        one.soak.total_loops = 0;
        let c = Comparison {
            steps: vec![],
            sides: vec![one],
            ..Default::default()
        };
        let md = c.to_markdown();
        assert!(md.contains("| Metric | Rust | Better |"), "{md}");
        assert!(
            md.contains("| CPU time per loop (ms) | - | lower |"),
            "{md}"
        );
        assert_eq!(ratio(0.0, 0.0), "same");
        assert_eq!(ratio(0.0, 3.0), "-");
    }
}
