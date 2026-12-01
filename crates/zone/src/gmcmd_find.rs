//! More of #find (zone/gm_commands/find/find_*.cpp): the sub commands that list a fixed table
//! (race, class, deity, stance, object type, comparison type, bug category, LDoN theme, special
//! ability).

use crate::Server;
use crate::gm_tables::*;
use crate::gmcmd::{Sep, commify, to_int};

/// How one of the fixed-table sub commands words its answers
struct Spec {
    /// "Deity" in "Deity 201 | Bertoxxulous"
    label: &'static str,
    /// the answer for an id that is not there ({} = the id)
    missing: &'static str,
    /// "found matching" summary: `{n} {stem}{s} found matching '...'`: (stem, singular, plural)
    summary: (&'static str, &'static str, &'static str),
    /// stop at 50 matches with the "max reached" line (race)
    max50: bool,
}

impl Server {
    pub(crate) fn run_find_table(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "FindRace" => self.find_race_class(id, sep, true),
            "FindClass" => self.find_race_class(id, sep, false),
            "FindDeity" => {
                let rows: Vec<(u32, String, Option<u32>)> = DEITIES
                    .iter()
                    .map(|(i, n, b)| (*i, (*n).to_string(), Some(*b)))
                    .collect();
                self.find_in(
                    id,
                    sep,
                    &Spec {
                        label: "Deity",
                        missing: "Deity ID {} does not exist.",
                        summary: ("Deit", "y", "ies"),
                        max50: false,
                    },
                    &rows,
                );
            }
            "FindStance" => self.find_simple(
                id,
                sep,
                STANCES,
                Spec {
                    label: "Stance",
                    missing: "Stance ID {} does not exist.",
                    summary: ("Stance", "", "s"),
                    max50: false,
                },
            ),
            "FindObjectType" => self.find_simple(
                id,
                sep,
                OBJECT_TYPES,
                Spec {
                    label: "Object Type",
                    missing: "Object Type {} does not exist.",
                    summary: ("Object Type", "", "s"),
                    max50: false,
                },
            ),
            "FindComparisonType" => self.find_simple(
                id,
                sep,
                COMPARISON_TYPES,
                Spec {
                    label: "Comparison Type",
                    missing: "Comparison Type {} does not exist.",
                    summary: ("Comparison Type", "", "s"),
                    max50: false,
                },
            ),
            "FindBugCategory" => self.find_simple(
                id,
                sep,
                BUG_CATEGORIES,
                Spec {
                    label: "Bug Category",
                    missing: "Bug Category ID {} does not exist.",
                    summary: ("Bug Categor", "y", "ies"),
                    max50: false,
                },
            ),
            "FindSpecialAbility" => self.find_simple(
                id,
                sep,
                SPECIAL_ABILITIES,
                Spec {
                    label: "Ability",
                    missing: "Ability ID {} does not exist.",
                    summary: ("Abilit", "y", "ies"),
                    max50: false,
                },
            ),
            "FindLDoNTheme" => {
                let rows: Vec<(u32, String, Option<u32>)> = LDON_THEMES
                    .iter()
                    .map(|(i, n, b)| (*i, (*n).to_string(), Some(*b)))
                    .collect();
                self.find_in(
                    id,
                    sep,
                    &Spec {
                        label: "Theme",
                        missing: "Theme ID {} was not found.",
                        summary: ("Theme", "", "s"),
                        max50: false,
                    },
                    &rows,
                );
            }
            _ => return false,
        }
        true
    }

    fn find_simple(&mut self, id: u16, sep: &Sep, table: &[(u32, &str)], spec: Spec) {
        let rows: Vec<(u32, String, Option<u32>)> = table
            .iter()
            .map(|(i, n)| (*i, (*n).to_string(), None))
            .collect();
        self.find_in(id, sep, &spec, &rows);
    }

    /// The shared body: a number looks one up, anything else searches the names. An entry's third
    /// value prints in parentheses (commified).
    fn find_in(&mut self, id: u16, sep: &Sep, spec: &Spec, rows: &[(u32, String, Option<u32>)]) {
        let line = |(i, n, x): &(u32, String, Option<u32>)| match x {
            Some(x) => format!("{} {i} | {n} ({})", spec.label, commify(i64::from(*x))),
            None => format!("{} {i} | {n}", spec.label),
        };
        if sep.is_number(2) {
            let want = u64::try_from(to_int(&sep.a(2)).max(0)).unwrap_or(0) as u32;
            match rows.iter().find(|r| r.0 == want) {
                Some(r) => self.gm_msg(id, &line(r)),
                None => self.gm_msg(id, &spec.missing.replace("{}", &want.to_string())),
            }
            return;
        }
        let needle = sep.plus(2).to_lowercase();
        let mut found = 0u32;
        for r in rows.iter().filter(|r| r.1.to_lowercase().contains(&needle)) {
            self.gm_msg(id, &line(r));
            found += 1;
            if spec.max50 && found == 50 {
                self.gm_msg(
                    id,
                    &format!(
                        "50 {}{} found matching '{}', max reached.",
                        spec.summary.0,
                        spec.summary.2,
                        sep.plus(2)
                    ),
                );
                return;
            }
        }
        self.gm_msg(
            id,
            &format!(
                "{found} {}{} found matching '{}'.",
                spec.summary.0,
                if found != 1 {
                    spec.summary.2
                } else {
                    spec.summary.1
                },
                sep.plus(2)
            ),
        );
    }

    /// #find race / #find class: the player races and classes show their bit
    fn find_race_class(&mut self, id: u16, sep: &Sep, race: bool) {
        use crate::names::{class_name, race_name};
        let entry = |n: u32| -> (u32, String, Option<u32>) {
            if race {
                let r = n as u16;
                let bit = crate::npc::is_player_race(r)
                    .then(|| u32::from(crate::item_data::player_race_bit(r)));
                (n, race_name(r).to_string(), bit)
            } else {
                // GetPlayerClassBit: the bit of the class, only for the player classes
                let bit = (1..=16).contains(&n).then(|| 1u32 << (n - 1));
                (n, class_name(n as u8).to_string(), bit)
            }
        };
        let label = if race { "Race" } else { "Class" };
        let (lo, hi, id_hi) = if race { (1, 732, 732) } else { (1, 71, 16) };
        let line = |e: &(u32, String, Option<u32>)| match e.2 {
            Some(b) => format!("{label} {} | {} ({})", e.0, e.1, commify(i64::from(b))),
            None => format!("{label} {} | {}", e.0, e.1),
        };
        if sep.is_number(2) {
            let n = to_int(&sep.a(2));
            if race && (1..=732).contains(&n) || !race && (1..=id_hi).contains(&n) {
                let e = entry(n as u32);
                self.gm_msg(id, &line(&e));
            } else {
                // the id as the C++ prints it (an unsigned for a race, a signed for a class)
                let shown = if race { i64::from(n as u16) } else { n };
                self.gm_msg(id, &format!("{label} ID {shown} was not found."));
            }
            return;
        }
        let needle = sep.plus(2).to_lowercase();
        let mut found = 0u32;
        for n in lo..=hi {
            let e = entry(n);
            if !e.1.to_lowercase().contains(&needle) {
                continue;
            }
            self.gm_msg(id, &line(&e));
            found += 1;
            if race && found == 50 {
                self.gm_msg(
                    id,
                    &format!("50 Races found matching '{}', max reached.", sep.plus(2)),
                );
                return;
            }
        }
        self.gm_msg(
            id,
            &format!(
                "{found} {label}{} found matching '{}'.",
                if found != 1 {
                    if race { "s" } else { "es" }
                } else {
                    ""
                },
                sep.plus(2)
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};

    fn gm() -> (Server, u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Admin".to_vec();
        c.admin = 255;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn said(s: &mut Server, id: u16) -> Vec<String> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .drain(..)
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg)
            .map(|(_, d)| {
                let text = &d[d.len().min(24)..];
                String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default())
                    .into_owned()
            })
            .collect()
    }

    async fn run(s: &mut Server, id: u16, cmd: &str) -> Vec<String> {
        s.command_dispatch(id, cmd.as_bytes(), false).await;
        said(s, id)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_fixed_table_finds_answer_like_upstream() {
        let (mut s, id) = gm();
        assert_eq!(
            run(&mut s, id, "#find deity 207").await,
            ["Deity 207 | Karana (128)"]
        );
        assert_eq!(
            run(&mut s, id, "#find deity 5").await,
            ["Deity ID 5 does not exist."]
        );
        assert_eq!(
            run(&mut s, id, "#find deity marr").await,
            [
                "Deity 204 | Erollisi Marr (16)",
                "Deity 208 | Mithaniel Marr (256)",
                "2 Deities found matching 'marr'."
            ]
        );
        assert_eq!(
            run(&mut s, id, "#find stance 99").await,
            ["Stance ID 99 does not exist."]
        );
        assert_eq!(
            run(&mut s, id, "#find comparison_type equal")
                .await
                .last()
                .unwrap(),
            "4 Comparison Types found matching 'equal'."
        );
        assert_eq!(
            run(&mut s, id, "#find bug_category quest").await[0],
            "Bug Category 4 | Quest"
        );
        assert_eq!(
            run(&mut s, id, "#find ldon_theme guk").await[0],
            "Theme 1 | Deepest Guk (1)"
        );
        assert_eq!(
            run(&mut s, id, "#find ldon_theme 99").await,
            ["Theme ID 99 was not found."]
        );
        assert_eq!(
            run(&mut s, id, "#find special_ability rampage").await.len(),
            3
        );
        assert!(run(&mut s, id, "#find object_type 6").await[0].starts_with("Object Type 6 | "));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn race_and_class_show_the_player_bit() {
        let (mut s, id) = gm();
        assert_eq!(
            run(&mut s, id, "#find race 1").await,
            ["Race 1 | Human (1)"]
        );
        assert_eq!(
            run(&mut s, id, "#find race 128").await,
            ["Race 128 | Iksar (4,096)"]
        );
        assert_eq!(
            run(&mut s, id, "#find race 5000").await,
            ["Race ID 5000 was not found."]
        );
        assert_eq!(
            run(&mut s, id, "#find class 16").await,
            ["Class 16 | Berserker (32,768)"]
        );
        assert_eq!(
            run(&mut s, id, "#find class 71").await,
            ["Class ID 71 was not found."]
        );
        let r = run(&mut s, id, "#find class wizard").await;
        assert_eq!(r[0], "Class 12 | Wizard (2,048)");
        assert_eq!(r.last().unwrap(), "2 Classes found matching 'wizard'.");
        let r = run(&mut s, id, "#find race a").await;
        assert_eq!(r.len(), 51);
        assert!(r[50].starts_with("50 Races found matching 'a', max reached."));
    }
}
