//! #show waypoints and #show special_abilities (zone/gm_commands/show/ and NPC::DisplayWaypointInfo,
//! NPC::DescribeSpecialAbilities).

use crate::Server;
use crate::gm_tables::SPECIAL_ABILITIES;
use crate::gmcmd_cmds::Tgt;

/// the abilities that are plain on/off flags
const TOGGLE: &[usize] = &[
    6, 7, 8, 9, 10, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 30, 31, 34,
    35, 36, 38, 39, 41, 42, 45, 46, 47, 48, 49, 50, 52, 53, 54, 55, 56, 57,
];

/// the abilities with parameters, by id: the name of each parameter
const PARAMS: &[(usize, &[&str])] = &[
    (1, &["Cooldown in Milliseconds", "Health Percentage"]),
    (
        2,
        &[
            "Health Percentage",
            "Duration in Milliseconds",
            "Cooldown in Milliseconds",
        ],
    ),
    (
        3,
        &[
            "Chance",
            "Targets",
            "Flat Damage Bonus",
            "Ignore Armor Percentage",
            "Ignore Flat Armor Amount",
            "Critical Chance",
            "Flat Critical Chance Bonus",
        ],
    ),
    (
        4,
        &[
            "Targets",
            "Normal Attack Damage Percentage",
            "Flat Damage Bonus",
            "Ignore Armor Percentage",
            "Ignore Flat Armor Amount",
            "Critical Chance",
            "Flat Critical Chance Bonus",
        ],
    ),
    (
        5,
        &[
            "Attacks",
            "Normal Attack Damage Percentage",
            "Flat Damage Bonus",
            "Ignore Armor Percentage",
            "Ignore Flat Armor Amount",
            "Critical Chance",
            "Flat Critical Chance Bonus",
        ],
    ),
    (
        11,
        &[
            "Attacks",
            "Maximum Range",
            "Chance",
            "Damage Percentage",
            "Minimum Range",
        ],
    ),
    (29, &["Aggro Modifier on Non-Tanks"]),
    (32, &["Range"]),
    (33, &["Range"]),
    (37, &["Health Percentage", "Chance"]),
    (
        40,
        &[
            "Maximum Distance",
            "Minimum Distance",
            "Ignore Line of Sight",
        ],
    ),
    (43, &["Resist Difficulty Value"]),
    (
        44,
        &[
            "Reduction Percentage for Block, Dodge, Parry, and Riposte",
            "Reduction Percentage for Riposte",
            "Reduction Percentage for Block",
            "Reduction Percentage for Parry",
            "Reduction Percentage for Dodge",
        ],
    ),
    (
        51,
        &[
            "Addition Percentage for Block, Dodge, Parry, and Riposte",
            "Addition Percentage for Riposte",
            "Addition Percentage for Block",
            "Addition Percentage for Parry",
            "Addition Percentage for Dodge",
        ],
    ),
];

fn ability_name(id: usize) -> &'static str {
    SPECIAL_ABILITIES
        .iter()
        .find(|(i, _)| *i as usize == id)
        .map_or("UNKNOWN SPECIAL ABILITY", |(_, n)| *n)
}

impl Server {
    pub(crate) fn run_show2(&mut self, id: u16, func: &str) -> bool {
        match func {
            "ShowWaypoints" => self.show_waypoints(id),
            "ShowSpecialAbilities" => self.show_special_abilities(id),
            _ => return false,
        }
        true
    }

    fn show_waypoints(&mut self, id: u16) {
        let Some(Tgt::Npc(nid)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let d = self.target_desc(id, Tgt::Npc(nid), false);
        if self.entity.npcs[&nid].wp.grid == 0 {
            self.gm_msg(id, &format!("{d} is not a part of any grid."));
            return;
        }
        self.display_waypoint_info(nid, id);
    }

    /// `NPC::DisplayWaypointInfo(client)`: the grid, spawn and each waypoint of the NPC to the client.
    pub(crate) fn display_waypoint_info(&mut self, nid: u16, id: u16) {
        let Some(n) = self.entity.npcs.get(&nid) else {
            return;
        };
        let clean = crate::quest::clean_mob_name(&String::from_utf8_lossy(&n.name));
        let mut lines = vec![
            format!(
                "Waypoint Info for {clean} ({nid}) | Grid: {} Waypoint: {} of {}",
                n.wp.grid, n.wp.cur_wp, n.wp.max_wp
            ),
            format!(
                "Waypoint Info for {clean} ({nid}) | Spawn Group: {} Spawn Point: {}",
                n.spawn_group_id, n.spawn2_id
            ),
        ];
        for w in &n.wp.list {
            let pause = if w.pause != 0 {
                format!(
                    " {} ({})",
                    crate::strings::seconds_to_time(i64::from(w.pause)),
                    w.pause
                )
            } else {
                String::new()
            };
            lines.push(format!(
                "Waypoint {}{} | XYZ: {:.2}, {:.2}, {:.2} Heading: {:.2}{pause}",
                w.index,
                if w.centerpoint { " (Center)" } else { "" },
                w.x,
                w.y,
                w.z,
                w.heading
            ));
        }
        for l in lines {
            self.gm_msg(id, &l);
        }
    }

    fn show_special_abilities(&mut self, id: u16) {
        let Some(Tgt::Npc(nid)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        self.describe_special_abilities(nid, id);
    }

    /// `NPC::DescribeSpecialAbilities(client)`: the NPC's special abilities and their parameters to the client.
    pub(crate) fn describe_special_abilities(&mut self, nid: u16, id: u16) {
        if !self.entity.npcs.contains_key(&nid) || !self.entity.clients.contains_key(&id) {
            return;
        }
        let d = self.target_desc(id, Tgt::Npc(nid), false);
        let n = &self.entity.npcs[&nid];
        let mut messages: Vec<String> = vec![];
        for &e in TOGGLE {
            if n.ai.special.get(e).copied().unwrap_or(0) != 0 {
                messages.push(format!("{} ({e})", ability_name(e)));
            }
        }
        for (e, names) in PARAMS {
            if n.ai.special.get(*e).copied().unwrap_or(0) != 0 {
                for (slot, p) in names.iter().enumerate() {
                    messages.push(format!(
                        "{} ({e}) | {p}: {}",
                        ability_name(*e),
                        n.ai.special_param[*e][slot]
                    ));
                }
            }
        }
        if messages.is_empty() {
            self.gm_msg(id, &format!("{d} has no special abilities."));
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "{d} has the following special abilit{}:",
                if messages.len() != 1 { "ies" } else { "y" }
            ),
        );
        messages.sort();
        for m in messages {
            self.gm_msg(id, &m);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};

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

    #[tokio::test(flavor = "current_thread")]
    async fn special_abilities_and_waypoints_of_the_target() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Admin".to_vec();
        c.admin = 255;
        let id = s.entity.add_client(c);
        s.command_dispatch(id, b"#show special_abilities", false)
            .await;
        assert_eq!(
            said(&mut s, id),
            ["You must target an NPC to use this command."]
        );
        let t = crate::npc_types::NpcType {
            special_abilities: "6,1^37,1,20,50".into(),
            ..Default::default()
        };
        let nid = s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(t),
            0,
            [0.0; 4],
            None,
        ));
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(nid);
        s.command_dispatch(id, b"#show special_abilities", false)
            .await;
        let m = said(&mut s, id);
        assert!(
            m[0].ends_with("has the following special abilities:"),
            "{m:?}"
        );
        assert_eq!(m.len(), 4);
        assert!(
            m.iter()
                .any(|l| l == "Flee Percent (37) | Health Percentage: 20"
                    || l.contains("(37) | Health Percentage: 20")),
            "{m:?}"
        );
        s.command_dispatch(id, b"#show waypoints", false).await;
        assert!(said(&mut s, id)[0].ends_with("is not a part of any grid."));
        // the NPC methods of a script: no grid check for the waypoint info
        s.quest_mob_set(
            nid,
            "DescribeSpecialAbilities",
            [f64::from(id), 0.0, 0.0, 0.0],
        );
        assert_eq!(said(&mut s, id).len(), 4);
        s.quest_mob_set(nid, "DisplayWaypointInfo", [f64::from(id), 0.0, 0.0, 0.0]);
        let m = said(&mut s, id);
        assert_eq!(m.len(), 2);
        assert!(m[0].contains("| Grid: 0 Waypoint:"), "{m:?}");
    }
}
