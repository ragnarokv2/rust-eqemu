//! #dzkickplayers, #serverrules, #show emotes / currencies / spawn_status and #set alternate_currency /
//! adventure_points (zone/gm_commands/*.cpp, upstream 1d9cb5c).

use crate::Server;
use crate::gmcmd::{Sep, commify};
use crate::gmcmd_cmds::Tgt;
use crate::item_data::ItemDataExt as _;

/// `ldon_theme_names` without the Unused entry: (theme id, name, bit)
const LDON_THEMES: [(u32, &str, u32); 5] = [
    (1, "Deepest Guk", 1),
    (2, "Miragul's Menagerie", 2),
    (3, "Mistmoore Catacombs", 4),
    (4, "Rujarkian Hills", 8),
    (5, "Takish-Hiz", 16),
];

/// `EQ::constants::GetEmoteEventTypeName` / `GetEmoteTypeName`: empty outside their ranges
fn emote_event_name(e: u32) -> &'static str {
    [
        "Leave Combat",
        "Enter Combat",
        "On Death",
        "After Death",
        "Hailed",
        "Killed PC",
        "Killed NPC",
        "On Spawn",
        "On Despawn",
    ]
    .get((e as usize).wrapping_sub(1))
    .copied()
    .unwrap_or("")
}

fn emote_type_name(t: u32) -> &'static str {
    ["Say", "Emote", "Shout", "Proximity"]
        .get((t as usize).wrapping_sub(1))
        .copied()
        .unwrap_or("")
}

impl Server {
    pub(crate) async fn run_command_rest20(&mut self, id: u16, func: &str, _sep: &Sep) -> bool {
        match func {
            "command_dzkickplayers" => self.dz_kick_players(id).await,
            "command_serverrules" => self.send_rules(id),
            _ => return false,
        }
        true
    }

    pub(crate) async fn run_sub_rest20(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "ShowEmotes" => self.show_emotes(id).await,
            "ShowCurrencies" => self.show_currencies(id).await,
            "ShowSpawnStatus" => self.show_spawn_status(id, sep),
            "SetAlternateCurrency" => self.set_alternate_currency(id, sep).await,
            "SetAdventurePoints" => self.set_adventure_points(id, sep),
            "SetPVPPoints" => self.set_pvp_points(id, sep).await,
            _ => return false,
        }
        true
    }

    /// #task show: ClientTaskState::ShowClientTasks (the saylinks are plain text, as in the other GM commands)
    pub(crate) fn task_show(&mut self, id: u16, t: u16) {
        use crate::tasks::{TASKSLOTEMPTY, TaskType};
        let Some(c) = self.entity.clients.get(&t) else {
            return;
        };
        let st = &c.tasks;
        let mut shown = vec![&st.active_task, &st.active_shared_task];
        shown.extend(st.active_quests.iter());
        let mut lines = vec![];
        for task in shown.into_iter().filter(|k| k.task_id != TASKSLOTEMPTY) {
            let Some(data) = self.tasks.get_task(task.task_id) else {
                continue;
            };
            let kind = match data.type_ {
                TaskType::Task => "Task",
                TaskType::Shared => "Shared",
                TaskType::Quest => "Quest",
                TaskType::E => "E",
            };
            lines.push("------------------------------------------------".to_string());
            lines.push(format!(
                "Task {} | Title: {} ID: {} Type: {kind} | Complete",
                task.slot, data.title, task.task_id
            ));
            lines.push("------------------------------------------------".to_string());
            lines.push(format!("Description | {}", data.description));
            for a in task.activity.iter().take(data.activity_count) {
                let state = ["Hidden", "Active", "Completed"]
                    .get(a.activity_state as usize)
                    .copied()
                    .unwrap_or("Hidden");
                lines.push(format!(
                    "Activity {} | Count: {} State: {} ({state}) [1 | 5 | 10 | 20 | 50]",
                    a.activity_id, a.done_count, a.activity_state as i32
                ));
            }
        }
        let who = if t == id {
            "Yourself".to_string()
        } else {
            self.target_desc(id, Tgt::Client(t), false)
        };
        let bar = "------------------------------------------------";
        self.gm_msg(id, bar);
        self.gm_msg(id, &format!("Task Information for {who}"));
        for l in lines {
            self.gm_msg(id, &l);
        }
        self.gm_msg(id, bar);
    }

    /// Client::SendRules: the World:Rules rule, else the Rules variable, one numbered line per `|` part
    fn send_rules(&mut self, id: u16) {
        let mut rules = self.rules.s("World:Rules").to_string();
        if rules.is_empty() {
            rules = self.variable("Rules").unwrap_or("").to_string();
        }
        if rules.is_empty() {
            return;
        }
        // Strings::Split drops empty parts
        for (i, line) in rules.split('|').filter(|l| !l.is_empty()).enumerate() {
            self.gm_msg(id, &format!("{}. {line}", i + 1));
        }
    }

    async fn show_emotes(&mut self, id: u16) {
        let Some(Tgt::Npc(t)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to view their emotes.");
            return;
        };
        let emote_id = self.entity.npcs.get(&t).map_or(0, |n| n.npc_type.emoteid);
        let rows = self
            .db
            .raw(&format!(
                "SELECT event_, type, `text` FROM {} WHERE emoteid = {emote_id} ORDER BY id",
                self.db.t("npc_emotes")
            ))
            .await;
        let num = |r: &[Option<Vec<u8>>], i| {
            crate::db::cell(r, i)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0u32)
        };
        let count = rows.len();
        for r in &rows {
            let (event, typ) = (num(r, 0), num(r, 1));
            let text = crate::db::cell(r, 2).unwrap_or_default();
            self.gm_msg(
                id,
                &format!(
                    "Emote {emote_id} | Event: {} ({event}) Type: {} ({typ})",
                    emote_event_name(event),
                    emote_type_name(typ)
                ),
            );
            self.gm_msg(id, &format!("Emote {emote_id} | Text: {text}"));
        }
        let d = self.target_desc(id, Tgt::Npc(t), false);
        self.gm_msg(
            id,
            &format!(
                "{d} has {count} emote{} on Emote ID {emote_id}.",
                if count != 1 { "s" } else { "" }
            ),
        );
    }

    async fn show_currencies(&mut self, id: u16) {
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let Some(c) = self.entity.clients.get(&t) else {
            return;
        };
        let p = &c.pp;
        let sum = |v: &[i32]| v.iter().map(|x| *x as u32 as u64).sum::<u64>();
        let plat = sum(&[
            p.platinum,
            p.platinum_bank,
            p.platinum_cursor,
            p.platinum_shared,
        ]);
        let gold = sum(&[p.gold, p.gold_bank, p.gold_cursor]);
        let silver = sum(&[p.silver, p.silver_bank, p.silver_cursor]);
        let copper = sum(&[p.copper, p.copper_bank, p.copper_cursor]);
        let (ebon, rad) = (p.currentEbonCrystals, p.currentRadCrystals);
        let ldon = [
            p.ldon_points_guk,
            p.ldon_points_mir,
            p.ldon_points_mmc,
            p.ldon_points_ruj,
            p.ldon_points_tak,
        ];
        let pvp = p.PVPCurrentPoints;
        let mut rows = vec![vec!["Currency".to_string(), "Amount".to_string()]];
        if plat != 0 || gold != 0 || silver != 0 || copper != 0 {
            rows.push(vec![
                "Money".into(),
                Self::money_text(plat, gold, silver, copper),
            ]);
        }
        if ebon != 0 {
            rows.push(vec!["Ebon Crystals".into(), commify(i64::from(ebon))]);
        }
        if rad != 0 {
            rows.push(vec!["Radiant Crystals".into(), commify(i64::from(rad))]);
        }
        for (currency_id, item_id) in self.alt_currencies().await {
            let v = self.alt_currency_value(t, currency_id).await;
            if v != 0 {
                let name = self.get_item(item_id).map_or(String::new(), |i| i.name());
                rows.push(vec![name, commify(i64::from(v))]);
            }
        }
        for (i, (_, name, _)) in LDON_THEMES.iter().enumerate() {
            // GetLDoNPointsTheme returns a uint32 of the profile's int32
            if ldon[i] != 0 {
                rows.push(vec![(*name).into(), commify(i64::from(ldon[i] as u32))]);
            }
        }
        if pvp != 0 {
            rows.push(vec!["PVP Points".into(), commify(i64::from(pvp))]);
        }
        let d = self.target_desc(id, Tgt::Client(t), true);
        if rows.len() == 1 {
            self.gm_msg(
                id,
                &format!(
                    "{d} {} not have any currencies.",
                    if t == id { "do" } else { "does" }
                ),
            );
            return;
        }
        let who = self.target_desc(id, Tgt::Client(t), true);
        let who = if t == id { "Yourself".to_string() } else { who };
        self.send_popup(id, &format!("Currency for {who}"), &Self::table(&rows));
    }

    fn show_spawn_status(&mut self, id: u16, sep: &Sep) {
        let usage = [
            "Usage: #show spawn_status all - Show all spawn statuses for your current zone",
            "Usage: #show spawn_status disabled - Show all disabled spawn statuses for your current zone",
            "Usage: #show spawn_status enabled - Show all enabled spawn statuses for your current zone",
            "Usage: #show spawn_status [Spawn ID] - Show spawn status by ID for your current zone",
        ];
        let arg = sep.a(2).to_lowercase();
        let (is_all, is_disabled, is_enabled, is_search) = (
            arg == "all",
            arg == "disabled",
            arg == "enabled",
            sep.is_number(2),
        );
        if sep.argnum < 2 || !(is_all || is_disabled || is_enabled || is_search) {
            for u in usage {
                self.gm_msg(id, u);
            }
            return;
        }
        let spawn_id = if is_search {
            crate::gmcmd::to_int(&sep.a(2)) as u32
        } else {
            0
        };
        let list: Vec<(u32, [f32; 4], u32)> = self.zone.as_ref().map_or(vec![], |z| {
            z.spawns
                .spawn2_list
                .iter()
                .map(|s| (s.spawn2_id, [s.x, s.y, s.z, s.heading], s.timer.remaining()))
                .collect()
        });
        let (mut filtered, mut number) = (0u32, 1u32);
        for (sid, p, remaining) in &list {
            if is_all
                || (is_disabled && *remaining == u32::MAX)
                || (is_enabled && *remaining != u32::MAX)
                || (is_search && *sid == spawn_id)
            {
                self.gm_msg(
                    id,
                    &format!(
                        "Spawn {number} | ID: {sid} Coordinates: {:.2}, {:.2}, {:.2}, {:.2}",
                        p[0], p[1], p[2], p[3]
                    ),
                );
                if *remaining != u32::MAX {
                    let t = crate::strings::seconds_to_time(i64::from(remaining / 1000));
                    self.gm_msg(id, &format!("Spawn {number} | Respawn: {t}"));
                }
                filtered += 1;
                number += 1;
            }
        }
        let n = list.len();
        let s = if n != 1 { "s" } else { "" };
        if n == 0 {
            self.gm_msg(id, "No spawns were found.");
        } else if (is_disabled || is_enabled) && filtered == 0 {
            let f = if is_disabled { "Disabled" } else { "Enabled" };
            self.gm_msg(id, &format!("No {f} spawns were found."));
        } else if is_all {
            self.gm_msg(id, &format!("{n} Spawn{s} found."));
        } else {
            self.gm_msg(id, &format!("{filtered} of {n} spawn{s} found."));
        }
    }

    async fn set_alternate_currency(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 3 || !sep.is_number(2) || !sep.is_number(3) {
            self.gm_msg(id, "Usage: #set alternate_currency [Currency ID] [Amount]");
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let currency_id = crate::gmcmd::to_int(&sep.a(2)) as u32;
        let amount = crate::gmcmd::to_int(&sep.a(3)) as u32;
        let item_id = self.currency_item_id(currency_id).await;
        if item_id == 0 {
            self.gm_msg(
                id,
                &format!("Currency ID {currency_id} could not be found."),
            );
            return;
        }
        self.set_alt_currency(t, currency_id, amount).await;
        let d = self.target_desc(id, Tgt::Client(t), true);
        let link = crate::inventory::item_link(self.get_item(item_id).as_deref());
        self.gm_msg(
            id,
            &format!(
                "{d} now {} {} {link}.",
                if t == id { "have" } else { "has" },
                commify(i64::from(amount))
            ),
        );
    }

    /// Client::SendPVPStats: OP_PVPStats (4612 bytes, only the first seven counters are filled)
    pub(crate) fn send_pvp_stats(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        let mut p = vec![0u8; 4612];
        for (i, v) in [
            c.pp.PVPKills,
            c.pp.PVPDeaths,
            c.pp.PVPCurrentPoints,
            c.pp.PVPCareerPoints,
            c.pp.PVPBestKillStreak,
            c.pp.PVPWorstDeathStreak,
            c.pp.PVPCurrentKillStreak,
        ]
        .into_iter()
        .enumerate()
        {
            p[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        c.queue(eq_rof2::ops::OP_PVPStats, p);
    }

    async fn set_pvp_points(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set pvp_points [Amount]");
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let points = crate::gmcmd::to_int(&sep.a(2)) as u32;
        if let Some(c) = self.cl(t) {
            c.pp.PVPCurrentPoints = points;
        }
        self.client_save(t, 0).await;
        self.send_pvp_stats(t);
        let d = self.target_desc(id, Tgt::Client(t), true);
        self.gm_msg(
            id,
            &format!(
                "{d} now {} {} PVP Point{}.",
                if t == id { "have" } else { "has" },
                commify(i64::from(points)),
                if points != 1 { "s" } else { "" }
            ),
        );
    }

    fn set_adventure_points(&mut self, id: u16, sep: &Sep) {
        let themes = |s: &mut Self| {
            for (i, n, b) in LDON_THEMES {
                s.gm_msg(id, &format!("Theme {i} | {n} ({b})"));
            }
        };
        if sep.argnum < 3 || !sep.is_number(2) || !sep.is_number(3) {
            self.gm_msg(id, "Usage: #set adventure_points [Theme] [Points]");
            self.gm_msg(id, "Valid themes are as follows:");
            themes(self);
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let theme = crate::gmcmd::to_int(&sep.a(2)) as u32;
        let points = crate::gmcmd::to_int(&sep.a(3)) as u32;
        // LDoNTheme::IsValid: Unused (0) is in the map too
        if theme > 5 {
            self.gm_msg(id, "Valid themes are as follows:");
            themes(self);
            return;
        }
        let name = if theme == 0 {
            "Unused"
        } else {
            LDON_THEMES[theme as usize - 1].1
        };
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!(
                "Set {name} Points to {} for {d}.",
                commify(i64::from(points))
            ),
        );
        self.set_ldon_points(t, theme, points);
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn adventure_points_and_spawn_status() {
        let (mut s, a, _b) = gm();
        let r = run(&mut s, a, "#set adventure_points").await;
        assert_eq!(r.len(), 7);
        assert_eq!(r[6], "Theme 5 | Takish-Hiz (16)");
        assert_eq!(
            run(&mut s, a, "#set adventure_points 3 1234").await,
            ["Set Mistmoore Catacombs Points to 1,234 for yourself."]
        );
        let (mmc, avail) = (
            s.entity.clients[&a].pp.ldon_points_mmc,
            s.entity.clients[&a].pp.ldon_points_available,
        );
        assert_eq!((mmc, avail), (1234, 1234));
        assert_eq!(run(&mut s, a, "#set adventure_points 9 5").await.len(), 6);
        assert_eq!(
            run(&mut s, a, "#set pvp_points 5").await,
            ["You now have 5 PVP Points."]
        );
        let pts = s.entity.clients[&a].pp.PVPCurrentPoints;
        assert_eq!(pts, 5);
        assert_eq!(run(&mut s, a, "#show spawn_status").await.len(), 4);
        assert_eq!(
            run(&mut s, a, "#show spawn_status all").await,
            ["No spawns were found."]
        );
    }

    #[tokio::test]
    async fn task_show_lists_a_header_and_footer() {
        let (mut s, a, _b) = gm();
        s.rules.set("TaskSystem:EnableTaskSystem", "true");
        let r = run(&mut s, a, "#task show").await;
        assert_eq!(r.len(), 3);
        assert_eq!(r[1], "Task Information for Yourself");
    }

    #[tokio::test]
    async fn currencies_and_rules() {
        let (mut s, a, _b) = gm();
        assert_eq!(
            run(&mut s, a, "#show currencies").await,
            ["You do not have any currencies."]
        );
        assert!(run(&mut s, a, "#serverrules").await.is_empty());
        assert_eq!(
            run(&mut s, a, "#show emotes").await,
            ["You must target an NPC to view their emotes."]
        );
    }
}
