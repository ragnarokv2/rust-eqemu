//! `^track` (zone/bot_commands/bot_track.cpp) and `EntityList::ShowSpawnWindow` (zone/bot.cpp:7608).

use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::Sep;

/// The prefixes `ShowSpawnWindow` leaves out of a named-only list (the C++ array up to its empty string)
const COMMON_NAME_PREFIXES: &[&str] = &[
    "a_",
    "an_",
    "Innkeep_",
    "Barkeep_",
    "Guard_",
    "Merchant_",
    "Lieutenant_",
    "Banker_",
    "Centaur_",
    "Aviak_",
    "Baker_",
    "Sir_",
    "Armorer_",
    "Deathfist_",
    "Deputy_",
    "Sentry_",
    "Sentinel_",
    "Leatherfoot_",
    "Corporal_",
    "goblin_",
    "Bouncer_",
    "Captain_",
    "orc_",
    "fire_",
    "inferno_",
    "young_",
    "cinder_",
    "flame_",
    "gnomish_",
    "CWG_",
    "sonic_",
    "greater_",
    "ice_",
    "dry_",
    "Priest_",
    "dark-boned_",
    "Tentacle_",
    "Basher_",
    "Dar_",
    "Greenblood_",
    "clockwork_",
    "guide_",
    "rogue_",
    "minotaur_",
    "brownie_",
    "Teir'",
    "dark_",
    "tormented_",
    "mortuary_",
    "lesser_",
    "giant_",
    "infected_",
    "wharf_",
    "Apprentice_",
    "Scout_",
    "Recruit_",
    "Spiritist_",
    "Pit_",
    "Royal_",
    "scalebone_",
    "carrion_",
    "Crusader_",
    "Trooper_",
    "hunter_",
    "decaying_",
    "iksar_",
    "klok_",
    "templar_",
    "lord_",
    "froglok_",
    "war_",
    "large_",
    "charbone_",
    "icebone_",
    "Vicar_",
    "Cavalier_",
    "Heretic_",
    "Reaver_",
    "venomous_",
    "Sheildbearer_",
    "pond_",
    "mountain_",
    "plaguebone_",
    "Brother_",
    "great_",
    "strathbone_",
    "briarweb_",
    "strathbone_",
    "skeletal_",
    "minion_",
    "spectral_",
    "myconid_",
    "spurbone_",
    "sabretooth_",
    "Tin_",
    "Iron_",
    "Erollisi_",
    "Petrifier_",
    "Burynai_",
    "undead_",
    "decayed_",
    "You_",
    "smoldering_",
    "gyrating_",
    "lumpy_",
    "Marshal_",
    "Sheriff_",
    "Chief_",
    "Risen_",
    "lascar_",
    "tribal_",
    "fungi_",
    "Xi_",
    "Legionnaire_",
    "Centurion_",
    "Zun_",
    "Diabo_",
    "Scribe_",
    "Defender_",
    "Capt_",
    "blazing_",
    "Solusek_",
    "imp_",
    "hexbone_",
    "elementalbone_",
    "stone_",
    "lava_",
    "_",
];

impl Server {
    /// `EntityList::ShowSpawnWindow(client, distance, named_only)` (bot.cpp:7608): the mobs within `distance`
    /// (flat) that can be tracked, coloured by their con to the client, in a popup.
    pub(crate) fn show_spawn_window(&mut self, id: u16, distance: i32, named_only: bool) {
        let Some((my_pos, my_level)) = self.entity.clients.get(&id).map(|c| (c.position, c.level))
        else {
            return;
        };
        let mut ids: Vec<u16> = self
            .entity
            .clients
            .keys()
            .chain(self.entity.npcs.keys())
            .copied()
            .collect();
        ids.sort_unstable();
        let mut text = String::new();
        let mut last_con: i64 = -1;
        for mid in ids {
            let (pos, level, trackable, extras, name) =
                if let Some(c) = self.entity.clients.get(&mid) {
                    (c.position, c.level, true, true, c.name.clone())
                } else if let Some(n) = self.entity.npcs.get(&mid) {
                    (
                        n.position,
                        n.level,
                        n.npc_type.trackable,
                        n.bot.is_some() || n.pet.is_some(),
                        n.name.clone(),
                    )
                } else {
                    continue;
                };
            let (dx, dy) = (pos[0] - my_pos[0], pos[1] - my_pos[1]);
            if (dx * dx + dy * dy).sqrt() > distance as f32 || !trackable {
                continue;
            }
            if named_only {
                let lower = String::from_utf8_lossy(&name).to_lowercase();
                if extras
                    || COMMON_NAME_PREFIXES
                        .iter()
                        .any(|p| lower.starts_with(&p.to_lowercase()))
                {
                    continue;
                }
            }
            let con = self
                .rules
                .f()
                .level_con(&self.rules.formula, my_level, level);
            if i64::from(con) != last_con {
                if last_con != -1 {
                    text += "</c>";
                }
                last_con = i64::from(con);
                text += match con {
                    // ConsiderColor::Green, LightBlue, DarkBlue, Yellow, Red
                    2 => "<c \"#00FF00\">",
                    18 => "<c \"#8080FF\">",
                    4 => "<c \"#2020FF\">",
                    15 => "<c \"#FFFF00\">",
                    13 => "<c \"#FF0000\">",
                    _ => "<c \"#FFFFFF\">",
                };
            }
            text += &String::from_utf8_lossy(&self.clean_name(mid));
            text += "<br>";
            if text.len() > 4000 {
                text += "</c><br><br>List truncated... too many mobs to display";
                break;
            }
        }
        text += "</c>";
        self.send_popup(id, "Bot Tracking Window", &text);
    }

    /// `bot_command_track` (bot_track.cpp:20)
    pub(super) fn bot_command_track(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_track", &sep.a(0), "track") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "usage: {} (Ranger: [option=all: all | rare | local])",
                    sep.a(0)
                ),
            );
            self.bot_msg(
                id,
                chat::WHITE,
                "requires one of the following bot classes:",
            );
            self.bot_msg(id, chat::WHITE, "Ranger(1), Druid(20) or Bard(35)");
            return;
        }
        let scope = sep.a(1);
        // Class::Ranger 4, Druid 6, Bard 8
        let sbl: Vec<u16> = self
            .spawned_bots_of(id)
            .into_iter()
            .filter(|b| matches!(self.entity.npcs[b].class_, 4 | 6 | 8))
            .collect();
        let pick = |s: &Self, min: u8, class: u8| {
            sbl.iter().copied().find(|b| {
                let n = &s.entity.npcs[b];
                n.level >= min && n.class_ == class
            })
        };
        let mut bot = pick(self, 1, 4);
        if scope.is_empty() {
            bot = bot
                .or_else(|| pick(self, 20, 6))
                .or_else(|| pick(self, 35, 8));
        }
        let Some(bot) = bot else {
            self.bot_msg(
                id,
                chat::WHITE,
                "No bots are capable of performing this action",
            );
            return;
        };
        let (base_distance, msg) = match self.entity.npcs[&bot].class_ {
            4 => match scope.as_str() {
                "local" => (30, "Local tracking..."),
                // upstream: `bool track_named = true` declares a new variable, so rare tracking is not named only
                "rare" => (80, "Master tracking..."),
                _ => (80, "Advanced tracking..."),
            },
            6 => (30, "Local tracking..."),
            _ => (20, "Near tracking..."),
        };
        self.bot_interrupt_spell(bot);
        self.bot_raid_group_say(bot, msg);
        let level = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| i32::from(c.level));
        self.show_spawn_window(id, level * base_distance, false);
    }
}
