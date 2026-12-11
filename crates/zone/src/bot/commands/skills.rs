//! `^picklock` (zone/bot_commands/bot_pick_lock.cpp) and the bot skill helpers it uses
//! (`Bot::GetSkill`, bot.cpp:7374; `ActionableBots::Filter_ByHighestSkill` and `Filter_ByHighestPickLock`,
//! bot_command.h:982-1019).

use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::Sep;
use crate::item_data::ItemDataExt;

/// `EQ::skills::SkillPickLock`, `SkillPickPockets`
pub const SKILL_PICK_LOCK: usize = 35;
const SKILL_PICK_POCKETS: usize = 48;
/// features.h THIEF_PICKPOCKET_OVER
const THIEF_PICKPOCKET_OVER: i32 = 5;

impl Server {
    /// `Bot::GetSkill(skill)`: a bot's skills are the class cap at its level (`Bot::Spawn`'s refresh).
    pub(crate) fn bot_skill(&self, bot: u16, skill: usize) -> u16 {
        self.entity
            .npcs
            .get(&bot)
            .map_or(0, |n| self.combat_data.cap(n.class_, n.level, skill))
    }

    /// `Filter_ByHighestSkill`: the bot of `sbl` with the best skill (worn items modifying it added), and the value
    /// (the first of equals wins).
    pub(crate) fn bot_highest_skill(&self, sbl: &[u16], skill: usize) -> (Option<u16>, f32) {
        let (mut best, mut value) = (None, 0.0f32);
        for &bot in sbl {
            let base = f32::from(self.bot_skill(bot, skill));
            if base == 0.0 {
                continue;
            }
            let mut modv = base;
            if let Some(b) = self.entity.npcs.get(&bot).and_then(|n| n.bot.as_deref()) {
                for w in &b.worn {
                    // EQUIPMENT_BEGIN..=EQUIPMENT_END
                    if (0..=22).contains(&w.slot) && w.item.SkillModType as usize == skill {
                        modv += base * (w.item.SkillModValue as f32 / 100.0);
                    }
                }
            }
            if best.is_none() || modv > value {
                value = modv;
                best = Some(bot);
            }
        }
        (best, value)
    }

    /// `bot_command_pick_lock` (bot_pick_lock.cpp:20)
    pub(super) fn bot_command_pick_lock(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_pick_lock", &sep.a(0), "picklock") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &format!("usage: {}", sep.a(0)));
            self.bot_msg(
                id,
                chat::WHITE,
                "requires one of the following bot classes:",
            );
            self.bot_msg(id, chat::WHITE, "Rogue(5) or Bard(40)");
            return;
        }
        // Filter_ByHighestPickLock: a Rogue of 5 or a Bard of 40
        let sbl: Vec<u16> = self
            .spawned_bots_of(id)
            .into_iter()
            .filter(|b| {
                let n = &self.entity.npcs[b];
                (n.class_ == 9 && n.level >= 5) || (n.class_ == 8 && n.level >= 40)
            })
            .collect();
        let (bot, pick_lock_value) = self.bot_highest_skill(&sbl, SKILL_PICK_LOCK);
        let Some(bot) = bot else {
            self.bot_msg(
                id,
                chat::WHITE,
                "No bots are capable of performing this action",
            );
            return;
        };
        self.bot_interrupt_spell(bot);
        self.bot_raid_group_say(bot, "Attempting to pick the lock.");
        let Some(my_pos) = self.entity.clients.get(&id).map(|c| c.position) else {
            return;
        };
        let door_ids: Vec<u16> = self.entity.doors.keys().copied().collect();
        let (mut door_count, mut open_count) = (0, 0);
        for did in door_ids {
            let Some(d) = self.entity.doors.get(&did) else {
                continue;
            };
            if d.open {
                continue;
            }
            let (dx, dy, dz) = (
                my_pos[0] - d.row.pos_x,
                my_pos[1] - d.row.pos_y,
                my_pos[2] - d.row.pos_z,
            );
            let curdist = dx * dx + dy * dy;
            let curelev = dz * dz;
            if curelev >= 25.0 || curdist > 130.0 {
                continue;
            }
            door_count += 1;
            if pick_lock_value >= f32::from(d.row.lockpick) {
                if let Some(d) = self.entity.doors.get_mut(&did) {
                    let p = d.force_open(false);
                    self.entity
                        .queue_clients(None, false, eq_rof2::ops::OP_MoveDoor, &p);
                }
                open_count += 1;
            } else {
                self.bot_raid_group_say(bot, "I am not skilled enough for this lock.");
            }
        }
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "{door_count} door{} attempted - {open_count} door{} successful",
                if door_count != 1 { "s" } else { "" },
                if open_count != 1 { "s" } else { "" }
            ),
        );
    }

    /// `bot_command_pickpocket` (bot_pickpocket.cpp:20): a Rogue bot of the owner steals from the owner's target.
    pub(super) async fn bot_command_pickpocket(&mut self, id: u16, sep: &Sep) {
        if !self.rules.b("Bots:AllowPickpocketCommand") {
            self.bot_msg(
                id,
                chat::YELLOW,
                "Bot command pickpocket is not enabled on this server.",
            );
            return;
        }
        if self.bot_alias_fail(id, "bot_command_pickpocket", &sep.a(0), "pickpocket") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, "usage: <enemy_target>");
            return;
        }
        // a Rogue of 7
        let bot = self.spawned_bots_of(id).into_iter().find(|b| {
            let n = &self.entity.npcs[b];
            n.class_ == 9 && n.level >= 7
        });
        let Some(bot) = bot else {
            self.bot_msg(
                id,
                chat::WHITE,
                "No bots are capable of performing this action",
            );
            return;
        };
        // ActionableTarget::AsSingle_ByAttackable
        let target = self
            .cmd_target(id)
            .filter(|&t| t != id && self.is_attack_allowed(id, t))
            .filter(|t| self.entity.npcs.contains_key(t));
        let Some(npc) = target else {
            self.bot_msg(
                id,
                chat::WHITE,
                "You must <target> an enemy to use this command",
            );
            return;
        };
        let (my_pos, my_z_off) = {
            let c = &self.entity.clients[&id];
            let size = if c.size > 0.0 {
                c.size
            } else {
                crate::npc::race_gender_default_height(i32::from(c.race), i32::from(c.gender))
            };
            (
                c.position,
                (0.2 * f64::from(size) * f64::from(crate::npc::z_offset_factor(c.race))) as f32,
            )
        };
        let (npc_pos, npc_z_off, over_level) = {
            let n = &self.entity.npcs[&npc];
            (n.position, n.z_offset(), i32::from(n.level))
        };
        let (dx, dy, dz) = (
            my_pos[0] - npc_pos[0],
            my_pos[1] - npc_pos[1],
            my_pos[2] - npc_pos[2],
        );
        let (xy, z) = (dx * dx + dy * dy, dz * dz);
        if z >= (35.0 - (npc_z_off - my_z_off)) || xy > 250.0 {
            self.bot_msg(
                id,
                chat::WHITE,
                "You must be closer to an enemy to use this command",
            );
            return;
        }
        let bot_level = i32::from(self.entity.npcs[&bot].level);
        if over_level > bot_level + THIEF_PICKPOCKET_OVER {
            self.bot_msg(
                id,
                chat::RED,
                "You are too inexperienced to pick pocket this target",
            );
            return;
        }
        // Random fail roll
        if self.roll_int(0, 99) < 5 {
            if self.zone.as_ref().is_some_and(|z| z.can_combat)
                && let Some(n) = self.entity.npcs.get_mut(&npc)
            {
                n.combat.hate.add(id, 50, 0);
            }
            self.mob_message_close(npc, 200.0, 10, 1032, "Stop thief!");
            self.bot_msg(id, chat::RED, "You are noticed trying to steal!");
            return;
        }
        let steal_skill = i32::from(self.bot_skill(bot, SKILL_PICK_POCKETS));
        let steal_chance = steal_skill * 100 / (5 * over_level + 5);
        let coin = self.entity.npcs[&npc].loot_coin;
        // platinum, gold, silver, copper: the rich coin only for a skilled thief
        let mut money = [
            if steal_skill >= 125 { coin.platinum } else { 0 },
            if steal_skill >= 60 { coin.gold } else { 0 },
            coin.silver,
            coin.copper,
        ];
        let has_coin = money.iter().any(|&m| m != 0);
        let mut steal_item =
            steal_skill >= steal_chance && (self.roll_int(0, 99) < 50 || !has_coin);
        if steal_item {
            let ids: Vec<u32> = self.entity.npcs[&npc]
                .loot_items
                .iter()
                .map(|i| i.item_id)
                .collect();
            Box::pin(self.load_items(ids)).await;
            let mut selection: Vec<(u32, u16)> = vec![];
            for li in &self.entity.npcs[&npc].loot_items {
                if li.item_id == 0 {
                    continue;
                }
                let Some(it) = self.get_item(li.item_id) else {
                    continue;
                };
                let lore = self
                    .entity
                    .clients
                    .get(&id)
                    .is_some_and(|c| crate::inventory::check_lore_conflict(&c.items.inv, &it));
                if it.Magic != 0
                    || it.NoDrop == 0
                    || it.is_class_bag()
                    || lore
                    || li.equip_slot != -1
                {
                    continue;
                }
                selection.push((li.item_id, if it.Stackable != 0 { 1 } else { li.charges }));
            }
            if selection.is_empty() {
                steal_item = false;
            } else {
                let pick = self.roll_int(0, selection.len() as i32 - 1) as usize;
                let (item_id, charges) = selection[pick];
                let item = self.get_item(item_id).unwrap();
                let slot = self.entity.clients.get(&id).map_or(
                    crate::inventory_profile::INVALID_INDEX,
                    |c| {
                        c.items
                            .inv
                            .find_free_slot(false, true, item.Size, item.ItemType == 27)
                    },
                );
                if slot == crate::inventory_profile::INVALID_INDEX {
                    steal_item = false;
                } else {
                    let mut inst = crate::item_instance::ItemInstance::create_base(
                        item.clone(),
                        charges as i16,
                        &mut self.items.serials,
                    );
                    let stacked = inst.is_stackable()
                        && self.rules.b("Character:UseStackablePickPocketing")
                        && Box::pin(self.try_stacking_buy(id, &mut inst)).await;
                    if !stacked {
                        Box::pin(self.put_item_in_inventory(id, slot, inst, true)).await;
                    }
                    if let Some(n) = self.entity.npcs.get_mut(&npc)
                        && let Some(p) = n.loot_items.iter().position(|i| i.item_id == item_id)
                    {
                        n.loot_items.remove(p);
                    }
                    self.bot_msg(id, chat::WHITE, "You stole an item.");
                    return;
                }
            }
        }
        if !steal_item && has_coin {
            let mut coin_amount = self.roll_int(1, steal_skill / 25 + 1) as u32;
            let Some(coin_type) = money.iter().position(|&m| m != 0) else {
                return;
            };
            if coin_amount > money[coin_type] {
                coin_amount = money[coin_type];
            }
            money = [0; 4];
            money[coin_type] = coin_amount;
            if self.roll_int(0, 99) < steal_chance {
                if let Some(n) = self.entity.npcs.get_mut(&npc) {
                    match coin_type {
                        0 => n.loot_coin.platinum -= coin_amount,
                        1 => n.loot_coin.gold -= coin_amount,
                        2 => n.loot_coin.silver -= coin_amount,
                        _ => n.loot_coin.copper -= coin_amount,
                    }
                }
                self.bot_msg(id, chat::WHITE, "You stole money.");
                self.add_money_to_pp_update(
                    id,
                    crate::loot::Coin {
                        platinum: money[0],
                        gold: money[1],
                        silver: money[2],
                        copper: money[3],
                    },
                    true,
                )
                .await;
                return;
            }
            self.bot_msg(id, chat::RED, "You failed to pickpocket.");
            return;
        }
        self.bot_msg(id, chat::WHITE, "This target's pockets are empty");
    }

    /// `bot_command_apply_poison` (bot_apply_poison.cpp:20): the poison on the owner's cursor goes on the weapon of
    /// the targeted Rogue bot (`Mob::AddProcToWeapon(.., POISON_PROC)`: the bot keeps `poison_proc`).
    pub(super) async fn bot_command_apply_poison(&mut self, id: u16, sep: &Sep) {
        if !self.rules.b("Bots:AllowApplyPoisonCommand") {
            self.bot_msg(
                id,
                chat::YELLOW,
                "Bot command applypoison is not enabled on this server.",
            );
            return;
        }
        if self.bot_alias_fail(id, "bot_command_apply_poison", &sep.a(0), "applypoison") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("usage: <rogue_bot_target> {}", sep.a(0)),
            );
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Applies cursor-held poison to a rogue bot's weapon",
            );
            return;
        }
        let rogue = self.cmd_target(id).filter(|&t| {
            self.is_my_bot(id, t) && self.entity.npcs.get(&t).is_some_and(|n| n.class_ == 9)
        });
        let Some(bot) = rogue else {
            self.bot_msg(
                id,
                chat::WHITE,
                "You must target a rogue bot that you own to use this command!",
            );
            return;
        };
        let (level, race, gender) = {
            let n = &self.entity.npcs[&bot];
            (n.level, n.race, n.gender)
        };
        if level < 18 {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "Your rogue bot must be level 18 before {} can apply poison!",
                    // Gender::Female
                    if gender == 1 { "she" } else { "he" }
                ),
            );
            return;
        }
        const CURSOR: i16 = 33;
        let Some(poison) = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.items.inv.get(CURSOR))
            .map(|i| i.item.clone())
        else {
            self.bot_msg(id, chat::WHITE, "No item found on cursor!");
            return;
        };
        // EQ::item::ItemTypePoison
        if poison.ItemType != 42 {
            self.bot_msg(id, chat::WHITE, "Item on cursor is not a weapon poison!");
            return;
        }
        if (!poison.Races) & u32::from(crate::item_data::player_race_bit(race)) != 0 {
            self.bot_msg(id, chat::WHITE, "Invalid race for weapon poison!");
            return;
        }
        if poison.Proc.Level2 > level {
            self.bot_msg(
                id,
                chat::WHITE,
                "This poison is too powerful for your intended target!",
            );
            return;
        }
        // generalized from the client's ApplyPoison handler: `.75 + poison_skill / 1000` is integer division
        let chance_roll = self
            .zone
            .as_mut()
            .map_or(1.0, |z| z.spawns.random.real(0.0, 1.0));
        let applied = chance_roll < 0.75 && self.spells.is_valid(poison.Proc.Effect as u32);
        if applied {
            let dex = self.spell_mob(bot).map_or(0, |m| m.dex);
            if let Some(n) = self.entity.npcs.get_mut(&bot) {
                n.poison_proc = Some(crate::bandolier::PoisonProc {
                    spell: poison.Proc.Effect as u16,
                    chance: dex / 100 + 103,
                });
            }
        }
        let name = self.bot_name_of(bot);
        let text = format!(
            "{} {} to {name}'s weapon.",
            if applied {
                "Successfully applied"
            } else {
                "Failed to apply"
            },
            poison.name()
        );
        self.bot_msg(id, chat::WHITE, &text);
        self.delete_item_in_inventory(id, CURSOR, 1, true, true)
            .await;
    }
}
