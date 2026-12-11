//! `^botdyearmor` (zone/bot_commands/bot_appearance.cpp:155) and `Bot::DyeArmor` (bot.cpp:8175).

use super::actionable::AbType;
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::Sep;
use crate::inventory_profile::{INVALID_INDEX, InventoryProfile};
use crate::strings::{is_number, to_int, to_unsigned_int};

/// `EQ::textures::LastTintableTexture`, `weaponPrimary`
const LAST_TINTABLE_TEXTURE: u8 = 6;
const WEAPON_PRIMARY: u8 = 7;

impl Server {
    fn bot_send_wear_change(&mut self, bot: u16, material: u8) {
        if let Some(p) = self.npc_wear_change_packet(bot, material, None) {
            self.entity
                .queue_clients(Some(bot), false, eq_rof2::ops::OP_WearChange, &p);
        }
    }

    /// `Bot::DyeArmor(slot_id, rgb, all_flag, save_flag)`
    pub(crate) async fn bot_dye_armor(
        &mut self,
        bot: u16,
        slot_id: i16,
        rgb: u32,
        all: bool,
        save: bool,
    ) -> bool {
        let mut materials = vec![];
        if all {
            if slot_id != INVALID_INDEX {
                return false;
            }
            materials.extend(0..WEAPON_PRIMARY);
        } else {
            let mat = InventoryProfile::calc_material_from_slot(slot_id);
            if mat == 255 || mat >= WEAPON_PRIMARY {
                return false;
            }
            if self.bot_item(bot, slot_id).is_none() {
                return false;
            }
            materials.push(mat);
        }
        for mat in materials {
            let inv_slot = InventoryProfile::calc_slot_from_material(mat);
            let Some(b) = self
                .entity
                .npcs
                .get_mut(&bot)
                .and_then(|n| n.bot.as_deref_mut())
            else {
                return false;
            };
            let Some(w) = b.worn.iter_mut().find(|w| w.slot == inv_slot) else {
                continue;
            };
            w.color = rgb;
            if let Some(inst) = w.inst.as_mut() {
                std::sync::Arc::make_mut(inst).color = rgb;
            }
            if let Some(n) = self.entity.npcs.get_mut(&bot)
                && let Some(t) = n.armor_tint.get_mut(usize::from(mat))
            {
                *t = rgb;
            }
            self.bot_send_wear_change(bot, mat);
        }
        if save {
            let bot_id = self.entity.npcs[&bot]
                .bot
                .as_deref()
                .map_or(0, |b| b.bot_id);
            let save_slot = if all { -2 } else { slot_id };
            if !crate::bot::db::save_equipment_color(&self.db, bot_id, save_slot, rgb).await {
                return false;
            }
        }
        true
    }

    /// `bot_command_dye_armor` (bot_appearance.cpp:155)
    pub(super) async fn bot_command_dye_armor(&mut self, id: u16, sep: &Sep) {
        let material_slot_message = "Material Slots: * (All), 0 (Head), 1 (Chest), 2 (Arms), 3 (Wrists), 4 (Hands), 5 (Legs), 6 (Feet)";
        if self.bot_alias_fail(id, "bot_command_dye_armor", &sep.a(0), "botdyearmor") {
            return;
        }
        let arg1 = sep.a(1);
        // upstream: `*` is no number, so the usage answers it and dyeing all is never reached
        if is_help_or_usage(&arg1) || !is_number(&arg1) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "Usage: {} [Material Slot] [Red: 0-255] [Green: 0-255] [Blue: 0-255] ([actionable: target | byname | ownergroup | ownerraid | targetgroup | namesgroup | healrotationmembers | healrotationtargets | mmr | byclass | byrace | spawned] ([actionable_name]))",
                    sep.a(0)
                ),
            );
            self.bot_msg(id, chat::WHITE, material_slot_message);
            return;
        }
        let dye_all = arg1.starts_with('*');
        let material_slot = to_int(&arg1);
        let slot_id = i16::try_from(material_slot)
            .ok()
            .and_then(|m| u8::try_from(m).ok())
            .map_or(INVALID_INDEX, InventoryProfile::calc_slot_from_material);
        if slot_id == INVALID_INDEX || material_slot > i32::from(LAST_TINTABLE_TEXTURE) {
            self.bot_msg(
                id,
                chat::WHITE,
                "Valid material slots for this command are:",
            );
            self.bot_msg(id, chat::WHITE, material_slot_message);
            return;
        }
        let mut rgb = [0u32; 3];
        for (i, (word, what)) in [(2, "Red"), (3, "Green"), (4, "Blue")]
            .into_iter()
            .enumerate()
        {
            if !sep.is_number(word) {
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!("Valid {what} values for this command are 0 to 255."),
                );
                return;
            }
            rgb[i] = to_unsigned_int(&sep.a(word)).min(255);
        }
        let rgb_value = (rgb[0] << 16) | (rgb[1] << 8) | rgb[2];
        let (ab_type, sbl) = self.bot_populate_sbl(id, &sep.a(5), u32::MAX, None, 0);
        if ab_type == AbType::None {
            return;
        }
        for &bot in &sbl {
            if !self
                .bot_dye_armor(bot, slot_id, rgb_value, dye_all, ab_type != AbType::All)
                .await
            {
                let name = self.bot_name_of(bot);
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!("Failed to change armor color for {name} due to unknown cause."),
                );
                return;
            }
        }
        if ab_type == AbType::All {
            let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
            if dye_all {
                crate::bot::db::save_all_armor_colors(&self.db, cid, rgb_value).await;
            } else {
                crate::bot::db::save_all_armor_color_by_slot(&self.db, cid, slot_id, rgb_value)
                    .await;
            }
        }
    }
}
