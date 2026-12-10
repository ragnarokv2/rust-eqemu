//! `^actionable`, `^classracelist`, `^viewcombos` and `^clickitem` (zone/bot_commands/bot_actionable.cpp,
//! bot_class_race_list.cpp, bot_view_combos.cpp, bot_click_item.cpp).
//! TODO(B4): `^clickitem` clicks the item in the bot's slot (`Bot::TryItemClick`), which needs the bot's inventory.

use super::actionable::{AbType, abm};
use super::chat;
use super::db as bdb;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_rest::CommandHelp;
use crate::names::race_name;

/// `class_substrs`, `race_substrs` and `race_values` of the create, class and race list commands
pub const CLASSES: [&str; 17] = [
    "", "WAR", "CLR", "PAL", "RNG", "SHD", "DRU", "MNK", "BRD", "ROG", "SHM", "NEC", "WIZ", "MAG",
    "ENC", "BST", "BER",
];
pub const RACES: [&str; 17] = [
    "", "HUM", "BAR", "ERU", "ELF", "HIE", "DEF", "HEF", "DWF", "TRL", "OGR", "HFL", "GNM", "IKS",
    "VAH", "FRG", "DRK",
];
pub const RACE_VALUES: [u16; 17] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 128, 130, 330, 522];

/// `IsPlayerRace`
fn is_player_race(r: u16) -> bool {
    (1..=12).contains(&r) || matches!(r, 128 | 130 | 330 | 522)
}

impl Server {
    /// `bot_command_actionable` (bot_actionable.cpp:20)
    #[allow(clippy::field_reassign_with_default)]
    pub(crate) fn bot_command_actionable(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_actionable", &sep.a(0), "actionable") {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Lists actionable command arguments and use descriptions",
            );
            return;
        }
        let mut p = CommandHelp::default();
        p.description = vec!["Lists actionable command arguments and use descriptions.".into()];
        p.notes = [
            "[target] - uses the command on the target. Some commands will default to target if no actionable is selected.",
            "[byname] [name] - selects a bot by name their name.",
            "[ownergroup] - selects all bots in the owner's group.",
            "[ownerraid] - selects all bots in the owner's raid.",
            "[targetgroup] - selects all bots in the target's group.",
            "[namesgroup] [name] - selects all bots in [name]'s group.",
            "[healrotation] [name] - selects all member and target bots of a heal rotation where [name] is a member.",
            "[healrotationmembers] [name] - selects all member bots of a heal rotation where [name] is a member.",
            "[healrotationtargets] [name] - selects all target bots of a heal rotation where [name] is a member.",
            "[mmr] - selects all bots that are currently at max melee range.",
            "[byclass] - selects all bots of the chosen class.",
            "[byrace] - selects all bots of the chosen race.",
            "[spawned] - selects all spawned bots.",
            "[all] - selects all spawned bots.",
            "<br>",
            "You may only select your own bots.",
        ]
        .map(String::from)
        .to_vec();
        let text = self.command_help_window(&p);
        self.send_popup(id, &sep.a(0), &format!("<table>{text}</table>"));
    }

    /// `bot_command_class_race_list` (bot_class_race_list.cpp:20)
    pub(crate) fn bot_command_class_race_list(&mut self, id: u16, _sep: &Sep) {
        let heading = |name: &str| {
            format!(
                "<c \"#EDDA74\">{name}<br><c \"#357EC7\"><c \"#D4A017\">--------------------------------------------------------------------<c \"#357EC7\"><br>"
            )
        };
        let list = |names: &[&str; 17], value: &dyn Fn(usize) -> u32| {
            let (mut t, mut sep, mut count) = (String::new(), " ", 0);
            for i in 0..=15 {
                t.push_str(sep);
                if count >= 4 {
                    t.push_str("<br>");
                    count = 0;
                }
                t.push_str(&format!("{} ({})", names[i + 1], value(i + 1)));
                count += 1;
                sep = ", ";
            }
            t
        };
        let mut w = heading("Classes");
        w.push_str(&list(&CLASSES, &|i| i as u32));
        w.push_str("<br><br>");
        w.push_str(&heading("Races"));
        w.push_str(&list(&RACES, &|i| u32::from(RACE_VALUES[i])));
        self.send_popup(id, "Bot Creation Options", &w);
    }

    /// `bot_command_view_combos` (bot_view_combos.cpp:20)
    pub(crate) async fn bot_command_view_combos(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_view_combos", &sep.a(0), "viewcombos") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &format!("Usage: {} [Race]", sep.a(0)));
            let mut w = String::from("<c \"#FFFF\">");
            let mut s = " ";
            for r in 0..=15 {
                w.push_str(s);
                w.push_str(&format!("{} ({})", RACES[r + 1], RACE_VALUES[r + 1]));
                s = ", ";
            }
            self.send_popup(id, "Bot Races", &w);
            return;
        }
        if sep.a(1).is_empty() || !sep.is_number(1) {
            self.bot_msg(id, chat::WHITE, "Invalid Race!");
            return;
        }
        let race = to_int(&sep.a(1)) as u16;
        let name = race_name(race);
        if !is_player_race(race) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("{name} ({race}) is not a race bots can use."),
            );
            return;
        }
        let classes = bdb::race_class_bitmask(&self.db, race).await;
        let mut w = String::from("<c \"#FFFF\">");
        let (mut s, mut count) = (" ", 0);
        // the C++ loop is class ids 0 to 15: Berserker is never listed, and id 0 has no class bit
        for (class_id, class) in CLASSES.iter().enumerate().take(16) {
            if classes & u32::from(crate::item_data::player_class_bit(class_id as u16)) != 0 {
                w.push_str(s);
                if count >= 4 {
                    w.push_str("<br>");
                    count = 0;
                }
                w.push_str(&format!("{class} ({class_id})"));
                count += 1;
                s = ", ";
            }
        }
        self.send_popup(id, &format!("Bot Classes for {name} ({race})"), &w);
    }

    /// `bot_command_click_item` (bot_click_item.cpp:20)
    pub(crate) fn bot_command_click_item(&mut self, id: u16, sep: &Sep) {
        if !self.rules.b("Bots:BotsCanClickItems") {
            self.bot_msg(
                id,
                chat::WHITE,
                "The ability for bots to click equipped items is currently disabled.",
            );
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &format!("usage: {arg0} <slot id> ([actionable: target | byname | ownergroup | ownerraid | targetgroup | namesgroup | healrotationtargets | mmr | byclass | byrace | spawned] ([actionable_name]))"));
            self.bot_msg(
                id,
                chat::WHITE,
                "This will cause the selected bots to click the item in the given slot ID.",
            );
            self.bot_msg(
                id,
                chat::WHITE,
                "Use ^invlist to see their items along with slot IDs.",
            );
            return;
        }
        if !sep.is_number(1) {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("You must specify a slot ID. Use {arg0} help for more information."),
            );
            return;
        }
        let slot = to_int(&sep.a(1)) as u32;
        if slot > 22 {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("You must specify a valid inventory slot from 0 to 22. Use {arg0} help for more information"),
            );
            return;
        }
        let a = sep.a(2);
        let class_race = a == "byclass" || a == "byrace";
        let next = sep.a(3);
        let (t, sbl) = self.bot_populate_sbl(
            id,
            &a,
            abm::TYPE1,
            (!class_race).then_some(next.as_str()),
            if class_race { to_int(&next) as u16 } else { 0 },
        );
        if t == AbType::None {
            return;
        }
        let min = self.rules.i("Bots:BotsClickItemsMinLvl");
        let tar = self.cmd_target(id);
        let mut success = false;
        for &b in &sbl {
            if !self.bot_valid_state(b, id) {
                continue;
            }
            // tar != c && tar->GetOwner() != c && !LoS
            if let Some(t) = tar
                && t != id
                && !self.do_los_checks(id, t)
            {
                continue;
            }
            let level = i32::from(self.entity.npcs[&b].level);
            if min > level {
                let name = self.bot_name_of(b);
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!("{name} must be level {min} to use clickable items."),
                );
                continue;
            }
            success = true;
            // TODO(B4): Bot::TryItemClick(slot)
        }
        if !success {
            self.bot_msg(
                id,
                chat::YELLOW,
                "None of your bots are capable of doing that currently.",
            );
        }
    }
}
