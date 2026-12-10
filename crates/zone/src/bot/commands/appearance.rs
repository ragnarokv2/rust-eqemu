//! `^botappearance` and its subcommands (zone/bot_commands/bot_appearance.cpp): beard, details, eyes, face, hair,
//! heritage, tattoo, woad. `^botdyearmor` is not here yet (TODO: `Bot::DyeArmor`, needs the bot's worn items).

use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::illusion::Appearance;
use crate::race_appearance as ra;

#[derive(Clone, Copy)]
pub(crate) enum Look {
    BeardColor,
    BeardStyle,
    Details,
    Eyes,
    Face,
    HairColor,
    HairStyle,
    Heritage,
    Tattoo,
    Woad,
}

/// `AFT_*` of bot_command.h
enum Fail {
    Value,
    GenderRace,
    Race,
}

const DWARF: u16 = 8;
const BARBARIAN: u16 = 2;
const DRAKKIN: u16 = 522;

impl Server {
    /// `bot_command_appearance` (bot_appearance.cpp:20)
    pub(crate) async fn bot_command_appearance(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_appearance", &sep.a(0), "botappearance") {
            return;
        }
        self.bot_send_subcommands(
            id,
            "bot appearance",
            &[
                "botbeardcolor",
                "botbeardstyle",
                "botdetails",
                "botdyearmor",
                "boteyes",
                "botface",
                "bothaircolor",
                "bothairstyle",
                "botheritage",
                "bottattoo",
                "botwoad",
            ],
        )
        .await;
    }

    /// The commands that set one look value of the targeted bot.
    pub(crate) async fn bot_command_look(&mut self, id: u16, sep: &Sep, look: Look) {
        let (handler, command, what, limit) = match look {
            Look::BeardColor => (
                "bot_command_beard_color",
                "botbeardcolor",
                "beard color",
                " (Dwarves or male bots only)",
            ),
            Look::BeardStyle => (
                "bot_command_beard_style",
                "botbeardstyle",
                "beard style",
                " (Dwarves or male bots only)",
            ),
            Look::Details => (
                "bot_command_details",
                "botdetails",
                "details",
                " (Drakkin bots only)",
            ),
            Look::Eyes => ("bot_command_eyes", "boteyes", "eyes", ""),
            Look::Face => ("bot_command_face", "botface", "face", ""),
            Look::HairColor => ("bot_command_hair_color", "bothaircolor", "hair color", ""),
            Look::HairStyle => ("bot_command_hairstyle", "bothairstyle", "hair style", ""),
            Look::Heritage => (
                "bot_command_heritage",
                "botheritage",
                "heritage",
                " (Drakkin bots only)",
            ),
            Look::Tattoo => (
                "bot_command_tattoo",
                "bottattoo",
                "tattoo",
                " (Drakkin bots only)",
            ),
            Look::Woad => (
                "bot_command_woad",
                "botwoad",
                "woad",
                " (Barbarian bots only)",
            ),
        };
        if self.bot_alias_fail(id, handler, &sep.a(0), command) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("usage: <target_bot> {} [value: 0-n]{limit}", sep.a(0)),
            );
            self.bot_msg(id, chat::WHITE, "note: Actual limit is filter-based");
            return;
        }
        let Some(bot) = self.bot_as_target(id) else {
            self.bot_msg(
                id,
                chat::WHITE,
                "You must <target> a bot that you own to use this command",
            );
            return;
        };
        if !sep.is_number(1) {
            self.bot_msg(
                id,
                chat::WHITE,
                "A numeric [value] is required to use this command",
            );
            return;
        }
        let v = to_int(&sep.a(1));
        let (u8v, u32v) = (v as u8, v as u32);
        let (race, gender, face) = {
            let n = &self.entity.npcs[&bot];
            (n.race, n.gender, n.npc_type.luclinface)
        };
        let mut fail = None;
        // the new value to store, by field
        enum Set {
            BeardColor(u8),
            Beard(u8),
            Details(u32),
            Eyes(u8),
            Face(u8),
            HairColor(u8),
            Hair(u8),
            Heritage(u32),
            Tattoo(u32),
        }
        let mut set = None;
        match look {
            Look::BeardColor => {
                if gender != 0 && race != DWARF {
                    fail = Some(Fail::GenderRace);
                } else if !ra::is_valid_beard_color(race, gender, u8v) {
                    fail = Some(Fail::Value);
                } else {
                    set = Some(Set::BeardColor(u8v));
                }
            }
            Look::BeardStyle => {
                if gender != 0 && race != DWARF {
                    fail = Some(Fail::GenderRace);
                } else if !ra::is_valid_beard(race, gender, u8v) {
                    fail = Some(Fail::Value);
                } else {
                    set = Some(Set::Beard(u8v));
                }
            }
            Look::Details => {
                if race != DRAKKIN {
                    fail = Some(Fail::Race);
                } else if !ra::is_valid_detail(race, gender, u32v) {
                    fail = Some(Fail::Value);
                } else {
                    set = Some(Set::Details(u32v));
                }
            }
            Look::Eyes => {
                if !ra::is_valid_eye_color(race, gender, u8v) {
                    fail = Some(Fail::Value);
                } else {
                    set = Some(Set::Eyes(u8v));
                }
            }
            Look::Face => {
                if !ra::is_valid_face(race, gender, u8v) {
                    fail = Some(Fail::Value);
                } else {
                    let old_woad = if race == BARBARIAN {
                        (face / 10).wrapping_mul(10)
                    } else {
                        0
                    };
                    set = Some(Set::Face(old_woad.wrapping_add(u8v)));
                }
            }
            Look::HairColor => {
                if !ra::is_valid_hair_color(race, gender, u8v) {
                    fail = Some(Fail::Value);
                } else {
                    set = Some(Set::HairColor(u8v));
                }
            }
            Look::HairStyle => {
                if !ra::is_valid_hair(race, gender, u8v) {
                    fail = Some(Fail::Value);
                } else {
                    set = Some(Set::Hair(u8v));
                }
            }
            Look::Heritage => {
                if race != DRAKKIN {
                    fail = Some(Fail::Race);
                } else if !ra::is_valid_heritage(race, gender, u32v) {
                    fail = Some(Fail::Value);
                } else {
                    set = Some(Set::Heritage(u32v));
                }
            }
            Look::Tattoo => {
                if race != DRAKKIN {
                    fail = Some(Fail::Race);
                } else if !ra::is_valid_tattoo(race, gender, u32v) {
                    fail = Some(Fail::Value);
                } else {
                    set = Some(Set::Tattoo(u32v));
                }
            }
            Look::Woad => {
                if race != BARBARIAN {
                    fail = Some(Fail::Race);
                } else if !ra::is_valid_woad(race, gender, u8v) {
                    fail = Some(Fail::Value);
                } else {
                    set = Some(Set::Face(u8v.wrapping_mul(10).wrapping_add(face % 10)));
                }
            }
        }
        if let Some(f) = &fail {
            // helper_bot_appearance_fail
            let name = self.bot_name_of(bot);
            let why = match f {
                Fail::Value => "invalid value for this command",
                Fail::GenderRace => "invalid bot gender and/or race for this command",
                Fail::Race => "invalid bot race for this command",
            };
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("Failed to change '{what}' for {name} due to {why}"),
            );
            return;
        }
        if let Some(n) = self.entity.npcs.get_mut(&bot) {
            let t = std::sync::Arc::make_mut(&mut n.npc_type);
            match set {
                Some(Set::BeardColor(x)) => t.beardcolor = x,
                Some(Set::Beard(x)) => t.beard = x,
                Some(Set::Details(x)) => t.drakkin_details = x,
                Some(Set::Eyes(x)) => {
                    t.eyecolor1 = x;
                    t.eyecolor2 = x;
                }
                Some(Set::Face(x)) => t.luclinface = x,
                Some(Set::HairColor(x)) => t.haircolor = x,
                Some(Set::Hair(x)) => t.hairstyle = x,
                Some(Set::Heritage(x)) => t.drakkin_heritage = x,
                Some(Set::Tattoo(x)) => t.drakkin_tattoo = x,
                None => {}
            }
        }
        if matches!(look, Look::Eyes) {
            self.bot_msg(
                id,
                chat::WHITE,
                "This feature will update the next time your bot is spawned",
            );
            return;
        }
        // helper_bot_appearance_form_final
        let name = self.bot_name_of(bot);
        if !self.bot_save(bot).await {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("Failed to save appearance change for {name} due to unknown cause..."),
            );
            return;
        }
        // helper_bot_appearance_form_update: SendIllusionPacket(the bot's own values)
        if let Some(cur) = self.illusion_cur(bot) {
            let n = &self.entity.npcs[&bot];
            let a = Appearance {
                gender_id: n.gender,
                race_id: n.race,
                size: n.size,
                texture: n.texture,
                helmet_texture: n.helmtexture,
                hair: cur.hair,
                hair_color: cur.hair_color,
                beard: cur.beard,
                beard_color: cur.beard_color,
                eye_color_one: cur.eye1,
                eye_color_two: cur.eye2,
                face: cur.face,
                drakkin_details: cur.details,
                drakkin_heritage: cur.heritage,
                drakkin_tattoo: cur.tattoo,
                target: None,
            };
            self.send_illusion(bot, &a);
        }
        self.bot_msg(
            id,
            chat::WHITE,
            &format!("Successfully changed appearance for {name}!"),
        );
    }
}
