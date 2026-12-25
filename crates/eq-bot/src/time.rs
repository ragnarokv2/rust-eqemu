//! The bots' waits (docs/adr/0005-test-clock.md). A sleep is game time, but never shorter than the real work
//! behind it (a packet's round trip, a database write) can take. A limit on a wait is not scaled: reaching it
//! is the failure, so it uses `eq_clock::real`.

use std::time::Duration;

/// A sleep this short or shorter is kept as it is at every speed.
const SETTLE: Duration = Duration::from_millis(20);

fn length(game: Duration, speed: u32) -> Duration {
    (game / speed).max(game.min(SETTLE))
}

pub async fn sleep(game: Duration) {
    eq_clock::real::sleep(length(game, eq_clock::speed())).await;
}

/// Fails a fast run in which a zone of this process fell behind: its results prove nothing.
pub fn assert_kept_up() {
    assert!(
        !eq_clock::take_lagged(),
        "a zone could not keep up with EQ_CLOCK: use a lower speed (one flag per process: with tests in \
         parallel the slow zone may be another test's)"
    );
}

/// Scenarios that must run at 1x, as `(file in tests/, module in it or "" for all of it, why)`. A night run on a fast
/// clock runs these without `EQ_CLOCK`. A listed module of a bundle does nothing when the clock is fast.
pub const REAL_TIME_ONLY: &[(&str, &str, &str)] = &[
    (
        "bundle_misc",
        "zone_sleep",
        "acts just around a zone's shutdown delay; a fast clock stretches the client's round trip past it, so the \
         scenario passes without running the race",
    ),
    ("diff_cpp", "", "the C++ server only keeps real time"),
    ("compare_cpp", "", "the C++ server only keeps real time"),
    (
        "soak",
        "",
        "its report is figures per real hour and latencies",
    ),
];

/// Why the test `name` (`module::test`) may not run on a fast clock.
pub fn real_time_only(name: &str) -> Option<&'static str> {
    let (module, _) = name.split_once("::")?;
    REAL_TIME_ONLY.iter().find(|e| e.1 == module).map(|e| e.2)
}

/// What `cargo build` of a server the bots start takes, so that it reads `EQ_CLOCK` like the bots do. The fast
/// build has its own target folder: `target/debug` never holds a fast server.
pub fn cargo_args() -> &'static [&'static str] {
    if eq_clock::speed() > 1 {
        &[
            "--features",
            "eq-clock/fast",
            "--target-dir",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/fast"),
        ]
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sleep_scales_down_to_the_settle_floor() {
        let ms = Duration::from_millis;
        assert_eq!(length(ms(6000), 1), ms(6000));
        assert_eq!(length(ms(5), 1), ms(5));
        assert_eq!(length(ms(6000), 10), ms(600));
        assert_eq!(length(ms(100), 10), ms(20));
        assert_eq!(length(ms(5), 10), ms(5));
    }

    #[test]
    fn the_real_time_only_list_names_scenarios_that_exist() {
        for (file, module, _) in REAL_TIME_ONLY {
            let path = format!("{}/tests/{file}.rs", env!("CARGO_MANIFEST_DIR"));
            let source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
            assert!(
                module.is_empty() || source.contains(&format!("mod {module};")),
                "{path}: no {module}"
            );
        }
        assert!(real_time_only("zone_sleep::zone_sleep_sweep").is_some());
        assert_eq!(real_time_only("zone_sleeper::x"), None);
    }
}
