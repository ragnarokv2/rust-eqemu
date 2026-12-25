//! How fast game time runs: 1 in a normal build, from `EQ_CLOCK` in a `fast` build.

#[cfg(any(test, feature = "fast"))]
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// `<speed>@<anchor>`: the game date is `anchor + (wall date - anchor) * speed`. It depends on nothing
/// else, so every process of a run agrees, and a restarted server continues where the date would be.
#[cfg(any(test, feature = "fast"))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rate {
    pub speed: u32,
    pub anchor: u64,
}

#[cfg(any(test, feature = "fast"))]
impl Rate {
    pub fn parse(text: &str) -> Option<Self> {
        let (speed, anchor) = text.split_once('@')?;
        let rate = Self {
            speed: speed.parse().ok()?,
            anchor: anchor.parse().ok()?,
        };
        (1..=100).contains(&rate.speed).then_some(rate)
    }

    pub fn date(&self, wall: SystemTime) -> SystemTime {
        let anchor = UNIX_EPOCH + Duration::from_secs(self.anchor);
        match wall.duration_since(anchor) {
            Ok(since) => anchor + since.saturating_mul(self.speed),
            Err(_) => wall,
        }
    }
}

#[cfg(not(feature = "fast"))]
mod imp {
    use std::time::{Duration, SystemTime};

    #[inline]
    pub const fn speed() -> u32 {
        1
    }
    #[inline]
    pub fn game(wall: Duration) -> Duration {
        wall
    }
    #[inline]
    pub fn real(game: Duration) -> Duration {
        game
    }
    #[inline]
    pub fn date(wall: SystemTime) -> SystemTime {
        wall
    }
    /// SQL for the game date in unix seconds.
    #[inline]
    pub fn sql_unix_time() -> crate::Sql {
        "UNIX_TIMESTAMP()".into()
    }
    /// SQL for the game date as a DATETIME.
    #[inline]
    pub fn sql_now() -> crate::Sql {
        "NOW()".into()
    }
}

#[cfg(feature = "fast")]
mod imp {
    use super::{Duration, Rate, SystemTime, UNIX_EPOCH};
    use std::sync::LazyLock;

    static RATE: LazyLock<Rate> = LazyLock::new(|| match std::env::var("EQ_CLOCK") {
        Ok(text) => Rate::parse(&text)
            .unwrap_or_else(|| panic!("EQ_CLOCK is <speed 1..=100>@<unix seconds>, not {text:?}")),
        Err(_) => Rate {
            speed: 1,
            anchor: 0,
        },
    });

    pub fn speed() -> u32 {
        RATE.speed
    }
    pub fn game(wall: Duration) -> Duration {
        wall.saturating_mul(RATE.speed)
    }
    pub fn real(game: Duration) -> Duration {
        game / RATE.speed
    }
    pub fn date(wall: SystemTime) -> SystemTime {
        if RATE.speed == 1 {
            wall
        } else {
            RATE.date(wall)
        }
    }
    fn unix_time() -> u64 {
        date(crate::real::system_now())
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }
    /// SQL for the game date in unix seconds: the database's own clock does not run fast.
    pub fn sql_unix_time() -> crate::Sql {
        match RATE.speed {
            1 => "UNIX_TIMESTAMP()".into(),
            _ => unix_time().to_string().into(),
        }
    }
    /// SQL for the game date as a DATETIME.
    pub fn sql_now() -> crate::Sql {
        match RATE.speed {
            1 => "NOW()".into(),
            _ => format!("FROM_UNIXTIME({})", unix_time()).into(),
        }
    }
}

pub use imp::{date, game, real, speed, sql_now, sql_unix_time};

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn parse() {
        let rate = Rate {
            speed: 20,
            anchor: 1000,
        };
        assert_eq!(Rate::parse("20@1000"), Some(rate));
        for bad in ["20", "0@1000", "101@1000", "x@1000", "20@", ""] {
            assert_eq!(Rate::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_restart_with_the_same_setting_keeps_the_date_going() {
        let first = Rate::parse("10@1000").unwrap();
        // saved at wall 1100, the server down for 5 wall seconds, then read by a new process
        let saved = first.date(at(1100));
        let again = Rate::parse("10@1000").unwrap().date(at(1105));
        assert_eq!(saved, at(2000));
        assert_eq!(
            again.duration_since(saved).unwrap(),
            Duration::from_secs(50)
        );
        // a new anchor would put the saved date in the future: keep one anchor per database
        let moved = Rate::parse("10@1105").unwrap().date(at(1105));
        assert!(moved < saved);
    }
}
