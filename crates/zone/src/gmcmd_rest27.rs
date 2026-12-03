//! #show network, #show network_stats and #show server_info (zone/gm_commands/show, upstream 1d9cb5c).
//! `network_stats` prints the counters `eq_stream::Connection::stats` keeps. Not ported (printed as n/a): the
//! operating system release and version, the CPU model and speed, the resident memory and the system uptime
//! where std has no source (only Linux reads `/proc`); the options `max_connection_count`, `simulated_*_packet_loss`
//! and `tic_rate_hertz` print the C++ defaults, this stream has no such options.

use crate::Server;
use crate::gmcmd::{Sep, commify};

/// Strings::SecondsToTime(ms, true)
fn ms_to_time(ms: i64) -> String {
    if ms > 0 && ms < 1000 {
        return format!("{ms} Millisecond{}", if ms != 1 { "s" } else { "" });
    }
    crate::strings::seconds_to_time((ms as f64 / 1000.0).ceil() as i64)
}

fn row(cells: &[String]) -> Vec<String> {
    cells.to_vec()
}

fn kv(k: &str, v: String) -> Vec<String> {
    row(&[k.to_string(), v])
}

fn br(n: usize) -> Vec<String> {
    vec!["<br>".repeat(n)]
}

impl Server {
    pub(crate) async fn run_sub_rest27(&mut self, id: u16, func: &str, _sep: &Sep) -> bool {
        match func {
            "ShowNetwork" => self.show_network(id),
            "ShowNetworkStats" => self.show_network_stats(id),
            "ShowServerInfo" => self.show_server_info(id),
            _ => return false,
        }
        true
    }

    fn show_network(&mut self, id: u16) {
        let Some(net) = self.net.as_ref() else { return };
        let o = net.opts;
        let port = net.sock.local_addr().map_or(0, |a| a.port());
        let rows = vec![
            kv("Option", "Value".into()),
            kv(
                "Max Packet Size",
                commify(i64::from(eq_stream::MAX_PACKET_SIZE)),
            ),
            kv("Max Connection Count", commify(0)),
            kv("Keep Alive Delay", ms_to_time(9000)),
            kv(
                "Resend Delay Factor",
                format!("{:.2}", o.resend_delay_factor),
            ),
            kv("Resend Delay", ms_to_time(o.resend_delay_ms as i64)),
            kv(
                "Resend Delay Minimum",
                ms_to_time(o.resend_delay_min as i64),
            ),
            kv(
                "Resend Delay Maximum",
                ms_to_time(o.resend_delay_max as i64),
            ),
            kv("Connect Delay", ms_to_time(500)),
            kv("Connect Stale", ms_to_time(5000)),
            kv("Stale Connection", ms_to_time(o.stale_connection_ms as i64)),
            kv("CRC Length", commify(2)),
            kv("Hold Size", commify(512)),
            kv("Hold Length", ms_to_time(50)),
            kv("Simulated In Packet Loss", "0".into()),
            kv("Simulated Out Packet Loss", "0".into()),
            kv("Tic Rate (Hz)", format!("{:.2}", 60.0)),
            kv("Resend Timeout", ms_to_time(30000)),
            kv("Connection Close Time", ms_to_time(2000)),
            kv("Encode Passes (1)", commify(i64::from(o.encode_passes[0]))),
            kv("Encode Passes (2)", commify(i64::from(o.encode_passes[1]))),
            kv("Port", commify(i64::from(port))),
        ];
        self.send_popup(id, "Network Information", &Self::table(&rows));
    }

    fn show_network_stats(&mut self, id: u16) {
        let Some(addr) = self.entity.clients.get(&id).map(|c| c.addr) else {
            return;
        };
        let Some(peer) = self.net.as_ref().and_then(|n| n.peers.get(&addr)) else {
            return;
        };
        let st = peer.conn.stats();
        let o = self.net.as_ref().map(|n| n.opts).unwrap_or_default();
        let secs = st.created.elapsed().as_secs_f64();
        let c = |v: u64| commify(v as i64);
        let per = |v: u64| format!("{} ({:.2} Per Second)", c(v), v as f64 / secs);
        let pct = |a: f64, b: f64| format!("{:.2}%%", a / b * 100.0);
        // double arithmetic as the C++: a zero divisor prints nan or inf
        let loss = |a: u64, b: u64| format!("{:.2}%%", 100.0 * (1.0 - a as f64 / b as f64));
        let mut rows = vec![
            kv("Sent Bytes", per(st.sent_bytes)),
            kv("Received Bytes", per(st.recv_bytes)),
            br(2),
            row(&[
                "Sent Bytes Before Encode".into(),
                c(st.bytes_before_encode),
                "Compression Rate".into(),
                pct(
                    st.bytes_before_encode as f64 - st.sent_bytes as f64,
                    st.bytes_before_encode as f64,
                ),
            ]),
            row(&[
                "Sent Bytes After Encode".into(),
                c(st.bytes_after_decode),
                "Compression Rate".into(),
                pct(
                    st.bytes_after_decode as f64 - st.recv_bytes as f64,
                    st.bytes_after_decode as f64,
                ),
            ]),
            br(2),
            kv("Minimum Ping", c(st.min_ping)),
            kv("Maximum Ping", c(st.max_ping)),
            kv("Last Ping", c(st.last_ping)),
            kv("Average Ping", c(st.avg_ping)),
            br(2),
            kv("Real Time Received Packets", per(st.recv_packets)),
            kv("Real Time Sent Packets", per(st.sent_packets)),
            br(2),
            kv("Sync Received Packets", c(st.sync_recv_packets)),
            kv("Sync Sent Packets", c(st.sync_sent_packets)),
            kv(
                "Sync Remote Received Packets",
                c(st.sync_remote_recv_packets),
            ),
            kv("Sync Remote Sent Packets", c(st.sync_remote_sent_packets)),
            br(2),
            kv(
                "Packet Loss In",
                loss(st.sync_recv_packets, st.sync_remote_sent_packets),
            ),
            kv(
                "Packet Loss Out",
                loss(st.sync_remote_recv_packets, st.sync_sent_packets),
            ),
            br(2),
            kv("Resent Packets", per(st.resent_packets)),
            kv("Resent Fragments", per(st.resent_fragments)),
            kv("Resent Non-Fragments", per(st.resent_full)),
            br(2),
            kv("Dropped Datarate Packets", per(st.dropped_datarate_packets)),
        ];
        if o.outgoing_data_rate > 0.0 {
            rows.push(kv(
                "Outgoing Link Saturation",
                format!(
                    "{:.2}%% ({:.2}kb Per Second)",
                    100.0
                        * (1.0
                            - (o.outgoing_data_rate - st.datarate_remaining)
                                / o.outgoing_data_rate),
                    o.outgoing_data_rate
                ),
            ));
        }
        self.send_popup(id, "Network Statistics", &render(&rows));
    }

    fn show_server_info(&mut self, id: u16) {
        let na = || "n/a".to_string();
        let sysname = {
            let os = std::env::consts::OS;
            let mut s = os.to_string();
            s[..1].make_ascii_uppercase();
            s
        };
        let (rss, uptime) = system_numbers();
        let green = |t: &str| format!("<c \"#00FF00\">{t}</c>");
        let mut text = format!("<c>{}</c>", green("Operating System Information"));
        let table = |rows: Vec<Vec<String>>| Self::table(&rows);
        text.push_str(&table(vec![
            kv("Machine", std::env::consts::ARCH.to_string()),
            kv("System", sysname),
            kv("Release", na()),
            kv(
                "Uptime",
                uptime.map_or_else(na, crate::strings::seconds_to_time),
            ),
            kv("Version", na()),
        ]));
        text.push_str("<br>");
        text.push_str(&format!("<c>{}</c>", green("CPU Information")));
        let cpus = std::thread::available_parallelism().map_or(0, usize::from);
        text.push_str(&table(
            (0..cpus)
                .map(|i| kv(&format!("CPU {i}"), "n/a (n/a GHz)".to_string()))
                .collect(),
        ));
        text.push_str("<br>");
        text.push_str(&format!("<c>{}</c>", green("CPU Information")));
        text.push_str(&table(vec![
            kv("Process ID", commify(i64::from(std::process::id()))),
            kv(
                "RSS",
                rss.map_or_else(na, |b| format!("{:.2} MB", b as f64 / 1_048_576.0)),
            ),
        ]));
        self.send_popup(id, "Server Information", &text);
    }
}

/// DialogueWindow::Table over rows and raw breaks. Kept C++ quirk: the percent signs of the answers are `%%`, the
/// popup text is not a printf format.
fn render(rows: &[Vec<String>]) -> String {
    let body: String = rows
        .iter()
        .map(|r| {
            if r.len() == 1 {
                r[0].clone()
            } else {
                let cells: String = r.iter().map(|c| format!("<td>{c}</td>")).collect();
                format!("<tr>{cells}</tr>")
            }
        })
        .collect();
    format!("<table>{body}</table>")
}

/// (resident bytes, system uptime in seconds) where `/proc` has them
fn system_numbers() -> (Option<u64>, Option<i64>) {
    let rss = std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map(|pages| pages * 4096);
    let up = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(|s| s as i64);
    (rss, up)
}

#[cfg(test)]
mod tests {
    use super::ms_to_time;

    #[test]
    fn milliseconds_read_like_strings_seconds_to_time() {
        assert_eq!(ms_to_time(500), "500 Milliseconds");
        assert_eq!(ms_to_time(1), "1 Millisecond");
        assert_eq!(ms_to_time(9000), "9 Seconds");
        assert_eq!(ms_to_time(60000), "1 Minute");
        assert_eq!(ms_to_time(1500), "2 Seconds");
    }

    #[tokio::test]
    async fn server_info_and_network_answer_without_a_stream() {
        use crate::gmcmd_rest::tests::{gm, run};
        let (mut s, a, _b) = gm();
        // popups, not chat lines; no listening socket here so the network answers nothing
        assert!(run(&mut s, a, "#show server_info").await.is_empty());
        assert!(run(&mut s, a, "#show network").await.is_empty());
        assert!(run(&mut s, a, "#show network_stats").await.is_empty());
    }
}
