//! More GM commands (zone/gm_commands/*.cpp), on the dispatcher of gmcmd.rs and the helpers of
//! gmcmd_cmds.rs. Each command keeps the upstream usage text and answers.
//!
//! Under #set: gm_speed, flymode, aa_points, skill_all, skill_all_max, mana, endurance, language,
//! last_name, anon. Top level: givemoney, takeplatinum, removeitem, countitem, emptyinventory, save,
//! nukebuffs, npcsay, npcshout, npcemote, stun, attack, killallnpcs, loc. Under #show: aa_points,
//! distance, hatelist, inventory, buffs, skills. Under #find: skill, language, spell, body_type.
//! Also scribespell, unscribespell, unmemspells, hp, mystats, myskills, movechar.

use eq_rof2::ops::*;

use crate::Server;
use crate::gm_names::{BODY_TYPE_NAMES, FLYMODE_NAMES, LANGUAGE_NAMES, SKILL_NAMES};
use crate::gmcmd::{Sep, commify, to_bool, to_int};
use crate::gmcmd_cmds::Tgt;

/// EQ::skills::HIGHEST_SKILL
const HIGHEST_SKILL: usize = 77;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Find {
    Skill,
    Language,
    Spell,
    BodyType,
}

/// EQ::skills::SkillDragonPunch
const SKILL_DRAGON_PUNCH: usize = 21;
/// MAX_SPECIALIZED_SKILL
const MAX_SPECIALIZED_SKILL: u32 = 50;

impl Server {
    /// The commands of this file. False = not one of them.
    pub(crate) async fn run_command_more(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_givemoney" => self.cmd_givemoney(id, sep).await,
            "command_takeplatinum" => self.cmd_takeplatinum(id, sep).await,
            "command_removeitem" => Box::pin(self.cmd_removeitem(id, sep)).await,
            "command_countitem" => Box::pin(self.cmd_countitem(id, sep)).await,
            "command_emptyinventory" => Box::pin(self.cmd_emptyinventory(id)).await,
            "command_save" => Box::pin(self.cmd_save(id)).await,
            "command_nukebuffs" => self.cmd_nukebuffs(id, sep),
            "command_fish" => Box::pin(self.go_fish(id, true, false)).await,
            "command_forage" => Box::pin(self.forage_item(id, true)).await,
            "command_nukeitem" => Box::pin(self.cmd_nukeitem(id, sep)).await,
            "command_camerashake" => self.cmd_camerashake(id, sep),
            "command_appearance" => self.cmd_appearance(id, sep),
            "command_sendzonespawns" => self.send_zone_spawns_bulk(id),
            "command_npcsay" | "command_npcshout" | "command_npcemote" => {
                self.cmd_npc_speech(id, sep, func);
            }
            "command_stun" => self.cmd_stun(id, sep),
            "command_attack" => self.cmd_attack(id, sep),
            "command_killallnpcs" => Box::pin(self.cmd_killallnpcs(id, sep)).await,
            "command_loc" => self.cmd_loc(id),
            "command_scribespell" => Box::pin(self.cmd_scribespell(id, sep)).await,
            "command_unscribespell" => Box::pin(self.cmd_unscribespell(id, sep)).await,
            "command_unmemspells" => Box::pin(self.cmd_unmemspells(id)).await,
            "command_hp" => self.cmd_hp(id),
            "command_perf" => self.cmd_perf(id),
            "command_mystats" => self.show_stats(id, false),
            "command_myskills" => self.show_skills_window(id),
            "command_movechar" => Box::pin(self.cmd_movechar(id, sep)).await,
            "command_spawnfix" => Box::pin(self.cmd_spawnfix(id)).await,
            "command_wp" => Box::pin(self.cmd_wp(id, sep)).await,
            "command_wpadd" => Box::pin(self.cmd_wpadd(id, sep)).await,
            "command_grid" => Box::pin(self.cmd_grid(id, sep)).await,
            "command_npcspawn" => Box::pin(self.cmd_npcspawn(id, sep)).await,
            "command_npcedit" => Box::pin(self.cmd_npcedit(id, sep)).await,
            _ => return Box::pin(self.run_command_rest(id, func, sep)).await,
        }
        true
    }

    /// Strings::Money(platinum, gold, silver, copper) with thousands separators
    pub(crate) fn money_text(p: u64, g: u64, s: u64, c: u64) -> String {
        let parts: Vec<String> = [
            (p, " platinum"),
            (g, " gold"),
            (s, " silver"),
            (c, " copper"),
        ]
        .iter()
        .filter(|(v, _)| *v > 0)
        .map(|(v, n)| format!("{}{n}", commify(*v as i64)))
        .collect();
        match parts.len() {
            0 => "0 copper".into(),
            1 => parts[0].clone(),
            n => {
                let mut out = String::new();
                for (i, p) in parts.iter().enumerate() {
                    out += p;
                    if i + 2 < n {
                        out += ", ";
                    } else if i + 2 == n {
                        out += if n > 2 { ", and " } else { " and " };
                    }
                }
                out
            }
        }
    }

    /// GetInventorySlots: possessions, general bags, cursor bags, bank, bank bags, shared bank and its bags
    pub(crate) fn inventory_slots() -> Vec<i16> {
        use crate::inventory_profile::{invbag, invslot};
        [
            (invslot::POSSESSIONS_BEGIN, invslot::POSSESSIONS_END),
            (invbag::GENERAL_BAGS_BEGIN, invbag::GENERAL_BAGS_END),
            (invbag::CURSOR_BAG_BEGIN, invbag::CURSOR_BAG_END),
            (invslot::BANK_BEGIN, invslot::BANK_END),
            (invbag::BANK_BAGS_BEGIN, invbag::BANK_BAGS_END),
            (invslot::SHARED_BANK_BEGIN, invslot::SHARED_BANK_END),
            (invbag::SHARED_BANK_BAGS_BEGIN, invbag::SHARED_BANK_BAGS_END),
        ]
        .into_iter()
        .flat_map(|(a, b)| a..=b)
        .collect()
    }

    /// Client::CountItem: every instance, a stack counted by its charges
    pub(crate) fn count_item(&self, t: u16, item_id: u32) -> u32 {
        let Some(c) = self.entity.clients.get(&t) else {
            return 0;
        };
        Self::inventory_slots()
            .into_iter()
            .filter_map(|s| c.items.inv.get(s))
            .filter(|i| i.id() == item_id)
            .map(|i| {
                if i.is_stackable() {
                    i.charges.max(0) as u32
                } else {
                    1
                }
            })
            .sum()
    }

    async fn cmd_givemoney(&mut self, id: u16, sep: &Sep) {
        let usage = "Usage: #givemoney [Platinum] [Gold] [Silver] [Copper]";
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg_red(id, usage);
            return;
        }
        let t = self.client_target(id);
        // Strings::ToUnsignedInt: a u32 per argument
        let amount = |i: usize| {
            if sep.is_number(i) {
                to_int(&sep.a(i)).clamp(0, i64::from(u32::MAX)) as u64
            } else {
                0
            }
        };
        let (p, g, s, c) = (amount(1), amount(2), amount(3), amount(4));
        if p == 0 && g == 0 && s == 0 && c == 0 {
            self.gm_msg_red(id, usage);
            return;
        }
        if let Some(cl) = self.entity.clients.get_mut(&t) {
            cl.add_money_to_pp(c + s * 10 + g * 100 + p * 1000, true);
            // the hand-in's note (client.cpp:2871)
            self.handin_money_noted.insert(t);
            // AddMoneyToPP's SaveCurrency
            let (cid, pp) = (cl.character_id, cl.saved_pp());
            crate::writer::save_currency(&self.writer, cid, &pp).await;
        }
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!("Added {} to {d}.", Self::money_text(p, g, s, c)),
        );
    }

    fn gm_msg_red(&mut self, id: u16, m: &str) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message(crate::worldserver::chat::RED, m);
        }
    }

    async fn cmd_takeplatinum(&mut self, id: u16, sep: &Sep) {
        let usage = "Usage: #takeplatinum [Platinum]";
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg_red(id, usage);
            return;
        }
        let t = self.client_target(id);
        let plat = to_int(&sep.a(1)).clamp(0, i64::from(u32::MAX)) as u64;
        if plat == 0 {
            self.gm_msg_red(id, usage);
            return;
        }
        // Client::TakePlatinum: the carried platinum counts the lower coins as fractions
        let ok = self.entity.clients.get_mut(&t).is_some_and(|c| {
            let carried = i64::from(c.pp.platinum)
                + i64::from(c.pp.gold) / 10
                + i64::from(c.pp.silver) / 100
                + i64::from(c.pp.copper) / 1000;
            carried as u64 >= plat && c.take_money_from_pp(plat * 1000, true)
        });
        let d = self.target_desc(id, Tgt::Client(t), false);
        let m = Self::money_text(plat, 0, 0, 0);
        if ok && let Some(c) = self.entity.clients.get(&t) {
            // TakeMoneyFromPP's SaveCurrency
            let (cid, pp) = (c.character_id, c.saved_pp());
            crate::writer::save_currency(&self.writer, cid, &pp).await;
        }
        if ok {
            self.gm_msg(id, &format!("Subtracted {m} from {d}."));
        } else {
            self.gm_msg_red(id, &format!("Unable to subtract {m} from {d}."));
        }
    }

    async fn cmd_removeitem(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #removeitem [Item ID] [Amount]");
            return;
        }
        let t = self.client_target(id);
        let item_id = to_int(&sep.a(1)) as u32;
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            self.gm_msg(id, &format!("Item ID {item_id} could not be found."));
            return;
        };
        let link = crate::inventory::item_link(Some(&item));
        let amount = if sep.is_number(2) {
            to_int(&sep.a(2)).max(0) as u32
        } else {
            1
        };
        let have = self.count_item(t, item_id);
        let d = self.target_desc(id, Tgt::Client(t), false);
        if have == 0 {
            self.gm_msg(
                id,
                &format!("Could not find any {link} ({item_id}) to delete from {d}."),
            );
        } else if have >= amount {
            self.remove_item_by_id(t, item_id, amount).await;
            self.gm_msg(
                id,
                &format!("Removed {amount} {link} ({item_id}) from {d}."),
            );
        } else {
            self.remove_item_by_id(t, item_id, have).await;
            self.gm_msg(
                id,
                &format!(
                    "Removed {have} {link} ({item_id}) from {d} because {} did not have {amount} {link} ({item_id}).",
                    if t == id { "you" } else { "they" }
                ),
            );
        }
    }

    /// Client::DecreaseByID(item_id, quantity): false when the possessions, the general bags and the bags on the cursor
    /// hold fewer than `quantity` (a stack counts by its charges). The deletion walks the same slots as the C++ does,
    /// including its way of handing the *rest* of the quantity to `DeleteItemInInventory` after a stack that was too
    /// small (it deletes that rest from the stack, not the stack: kept as it is). An empty slot is skipped (the C++
    /// reads through a null instance there).
    pub(crate) async fn decrease_by_id(&mut self, t: u16, item_id: u32, mut quantity: i16) -> bool {
        use crate::inventory_profile::{invbag, invslot};
        let slots: Vec<i16> = (invslot::POSSESSIONS_BEGIN..=invslot::POSSESSIONS_END)
            .chain(invbag::GENERAL_BAGS_BEGIN..=invbag::GENERAL_BAGS_END)
            .chain(invbag::CURSOR_BAG_BEGIN..=invbag::CURSOR_BAG_END)
            .collect();
        let charges_of = |s: &Self, slot: i16| -> Option<i32> {
            s.entity
                .clients
                .get(&t)
                .and_then(|c| c.items.inv.get(slot))
                .filter(|i| i.id() == item_id)
                .map(|i| i32::from(i.charges))
        };
        let mut num = 0i32;
        for &slot in &slots {
            if num >= i32::from(quantity) {
                break;
            }
            num += charges_of(self, slot).unwrap_or(0);
        }
        if num < i32::from(quantity) {
            return false;
        }
        for &slot in &slots {
            if quantity < 1 {
                break;
            }
            let Some(charges) = charges_of(self, slot) else {
                continue;
            };
            if charges < i32::from(quantity) {
                quantity -= charges as i16;
                self.delete_item_in_inventory(t, slot, quantity, true, true)
                    .await;
            } else {
                self.delete_item_in_inventory(t, slot, quantity, true, true)
                    .await;
                quantity = 0;
            }
        }
        true
    }

    /// Client::RemoveItem(item_id, quantity)
    pub(crate) async fn remove_item_by_id(&mut self, t: u16, item_id: u32, quantity: u32) {
        let mut removed = 0u32;
        for slot in Self::inventory_slots() {
            if removed == quantity {
                break;
            }
            let Some((stackable, charges)) = self
                .entity
                .clients
                .get(&t)
                .and_then(|c| c.items.inv.get(slot))
                .filter(|i| i.id() == item_id)
                .map(|i| (i.is_stackable(), i.charges))
            else {
                continue;
            };
            let charges = if stackable { charges.max(0) as u32 } else { 0 };
            let stack = charges.max(1);
            if removed + stack <= quantity {
                removed += stack;
                self.delete_item_in_inventory(t, slot, charges as i16, true, true)
                    .await;
            } else {
                let left = quantity - removed;
                if left > 0 && stack >= left {
                    removed += left;
                    self.delete_item_in_inventory(t, slot, left as i16, true, true)
                        .await;
                }
            }
        }
    }

    /// command_nukeitem: every one of an item from the caller or the client it targets
    async fn cmd_nukeitem(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(
                id,
                "Usage: #nukeitem [Item ID] - Removes the specified Item ID from you or your player target's inventory",
            );
            return;
        }
        let target = self.client_target(id);
        let item_id = to_int(&sep.a(1)).max(0) as u32;
        let deleted = self.nuke_item(target, item_id, 0xFF).await;
        self.load_items(vec![item_id]).await;
        let link = crate::inventory::item_link(self.get_item(item_id).as_deref());
        let d = self.target_desc(id, Tgt::Client(target), false);
        let msg = if deleted != 0 {
            format!("{deleted} {link} ({item_id}) deleted from {d}.")
        } else {
            format!("Could not find any {link} ({item_id}) to delete from {d}.")
        };
        self.gm_msg(id, &msg);
    }

    /// command_appearance: `Mob::SendAppearancePacket(type, value)` for the target (or the caller)
    fn cmd_appearance(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #appearance [Type] [Value]");
            self.gm_msg(id, "Note: Types are as follows:");
            for (n, name) in APPEARANCE_TYPES {
                self.gm_msg(id, &format!("Appearance Type {n} | {name}"));
            }
            return;
        }
        let t = self.any_target(id);
        let typ = to_int(&sep.a(1)).max(0) as u32;
        let value = to_int(&sep.a(2)).max(0) as u32;
        self.send_appearance(t.id(), typ as u16, value, true);
        let d = if t == Tgt::Client(id) {
            "Yourself".to_string()
        } else {
            self.target_desc(id, t, false)
        };
        let name = APPEARANCE_TYPES
            .iter()
            .find(|(n, _)| *n == typ)
            .map_or("", |(_, s)| *s);
        self.gm_msg(
            id,
            &format!("Appearance Sent to {d} | Type: {name} ({typ}) Value: {value}"),
        );
    }

    /// command_camerashake: ServerCameraShake_Struct {duration, intensity} to the world, which sends it to
    /// every zone
    fn cmd_camerashake(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) || !sep.is_number(2) {
            if let Some(c) = self.cl(id) {
                c.message(
                    crate::inventory::chat_color::RED,
                    "Usage: #camerashake [Duration (Milliseconds)] [Intensity (1-10)]",
                );
            }
            return;
        }
        let (duration, intensity) = (to_int(&sep.a(1)), to_int(&sep.a(2)));
        // ServerCameraShake_Struct { duration u32, intensity f32 }
        let mut p = (duration as u32).to_le_bytes().to_vec();
        p.extend((intensity as f32).to_le_bytes());
        self.world.send(crate::worldops::OP_CAMERA_SHAKE, &p);
        self.gm_msg(
            id,
            &format!(
                "Sending camera shake to world with a duration of {} ({duration}) and an intensity of {intensity}.",
                crate::worldserver::milliseconds_to_time(duration.max(0) as u32)
            ),
        );
    }

    async fn cmd_countitem(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #countitem [Item ID]");
            return;
        }
        let t = self.any_target(id);
        let item_id = to_int(&sep.a(1)).max(0) as u32;
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            self.gm_msg(id, &format!("Item ID {item_id} could not be found."));
            return;
        };
        let count = match t {
            Tgt::Client(c) => self.count_item(c, item_id),
            // NPC::CountItem: the items it carries as loot
            Tgt::Npc(n) => self.entity.npcs.get(&n).map_or(0, |n| {
                n.loot_items
                    .iter()
                    .filter(|i| i.item_id == item_id)
                    .map(|i| u32::from(i.charges.max(1)))
                    .sum()
            }),
        };
        let d = self.target_desc(id, t, true);
        self.gm_msg(
            id,
            &format!(
                "{d} {} {} {}.",
                if t == Tgt::Client(id) { "have" } else { "has" },
                if count != 0 {
                    count.to_string()
                } else {
                    "no".into()
                },
                crate::inventory::item_link(Some(&item))
            ),
        );
    }

    async fn cmd_emptyinventory(&mut self, id: u16) {
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) if self.entity.clients.get(&id).is_some_and(|c| c.pp.gm != 0) => t,
            _ => id,
        };
        let mut removed = 0u32;
        for slot in Self::inventory_slots() {
            let Some(charges) = self
                .entity
                .clients
                .get(&t)
                .and_then(|c| c.items.inv.get(slot))
                .map(|i| i.charges)
            else {
                continue;
            };
            removed += (charges.max(0) as u32).max(1);
            self.delete_item_in_inventory(t, slot, 0, true, true).await;
        }
        let d = self.target_desc(id, Tgt::Client(t), true);
        if removed == 0 {
            self.gm_msg(
                id,
                &format!(
                    "{d} {} no items to delete.",
                    if t == id { "have" } else { "has" }
                ),
            );
            return;
        }
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!(
                "Inventory cleared for {d}, {removed} item{} deleted.",
                if removed != 1 { "s" } else { "" }
            ),
        );
    }

    async fn cmd_save(&mut self, id: u16) {
        let Some(Tgt::Client(t)) = self.gm_target(id) else {
            self.gm_msg(
                id,
                "You must target a player or player corpse to use this command.",
            );
            return;
        };
        let ok = self.client_save(t, 2).await;
        let d = self.target_desc(id, Tgt::Client(t), true);
        self.gm_msg(
            id,
            &format!(
                "{d} {} been {} saved.",
                if t == id { "have" } else { "has" },
                if ok { "successfully" } else { "failed to be" }
            ),
        );
    }

    fn cmd_nukebuffs(&mut self, id: u16, sep: &Sep) {
        let t = self.any_target(id);
        let what = sep.a(1).to_lowercase();
        let (beneficial, detrimental, help) = (
            what.contains("beneficial"),
            what.contains("detrimental"),
            what.contains("help"),
        );
        if help {
            self.gm_msg(id, "Usage: #nukebuffs");
            self.gm_msg(id, "Usage: #nukebuffs beneficial");
            self.gm_msg(id, "Usage: #nukebuffs detrimental");
            return;
        }
        let slots: Vec<usize> = self
            .entity
            .mob_ref(t.id())
            .map(|m| {
                m.buffs
                    .slots
                    .iter()
                    .enumerate()
                    .filter_map(|(i, b)| {
                        let b = b.as_ref()?;
                        let bad = self
                            .spells
                            .get(b.row.spell_id)
                            .is_some_and(|s| s.formula.detrimental);
                        (!(beneficial && bad) && !(detrimental && !bad)).then_some(i)
                    })
                    .collect()
            })
            .unwrap_or_default();
        for slot in slots {
            self.fade_spell_buff(t.id(), slot);
        }
        let kind = if beneficial {
            " beneficial"
        } else if detrimental {
            " detrimental"
        } else {
            ""
        };
        let d = self.target_desc(id, t, false);
        self.gm_msg(id, &format!("Faded all{kind} buffs for {d}."));
    }

    /// #npcsay, #npcshout, #npcemote: the targeted NPC speaks (GENERIC_SAY / SHOUT / EMOTE)
    fn cmd_npc_speech(&mut self, id: u16, sep: &Sep, func: &str) {
        let Some(Tgt::Npc(n)) = self.gm_npc_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        if sep.argnum == 0 {
            self.gm_msg(
                id,
                &format!("Usage: #{} [Message]", &func["command_".len()..]),
            );
            return;
        }
        let msg = sep.plus(1);
        match func {
            "command_npcsay" => self.mob_message_close(n, 200.0, 10, 1032, &msg),
            "command_npcemote" => self.mob_message_close(n, 200.0, 10, 1036, &msg),
            _ => {
                let name = self.mob_clean_name(n);
                let args: [&[u8]; 2] = [name.as_bytes(), msg.as_bytes()];
                for c in self.entity.clients.values_mut() {
                    c.message_string_args(262, 1034, &args);
                }
            }
        }
    }

    fn cmd_stun(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #stun [Duration]");
            return;
        }
        let duration = to_int(&sep.a(1)).clamp(0, 2_000_000_000);
        let t = self.any_target(id);
        if duration > 0 {
            self.spell_stun(t.id(), duration, 0, false);
        } else if let Some(m) = self.mob_mut(t.id()) {
            // Stun(0): the stun ends
            m.combat.stun = Default::default();
        }
        let d = self.target_desc(id, t, false);
        let m = if duration != 0 {
            format!(
                "You stunned {d} for {}.",
                crate::worldserver::milliseconds_to_time(duration as u32)
            )
        } else {
            format!("You unstunned {d}.")
        };
        self.gm_msg(id, &m);
    }

    fn cmd_attack(&mut self, id: u16, sep: &Sep) {
        let Some(Tgt::Npc(n)) = self.gm_npc_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let name = sep.plus(1);
        if name.is_empty() {
            self.gm_msg(id, "Usage: #attack [Entity Name]");
            return;
        }
        let wanted = name.to_lowercase();
        let found = self
            .entity
            .clients
            .values()
            .find(|c| String::from_utf8_lossy(&c.name).to_lowercase() == wanted)
            .map(|c| Tgt::Client(c.id))
            .or_else(|| {
                self.entity
                    .npcs
                    .values()
                    .find(|x| String::from_utf8_lossy(&x.name).to_lowercase() == wanted)
                    .map(|x| Tgt::Npc(x.id))
            });
        match found {
            Some(e) => {
                self.npc_add_to_hate_list(n, e.id(), 1, false);
                let npc = self.mob_clean_name(n);
                let d = self.target_desc(id, e, false);
                // Chat::EchoChat1
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.message(315, &format!("{npc} whispers, 'Attacking {d}.'"));
                }
            }
            None => self.gm_msg(
                id,
                &format!("No entity by the name of '{name}' could be found."),
            ),
        }
    }

    async fn cmd_killallnpcs(&mut self, id: u16, sep: &Sep) {
        let search = sep.a(1).to_lowercase();
        let mut targets: Vec<u16> = self
            .entity
            .npcs
            .values()
            .filter(|n| {
                // `!entity->IsNPC()` skips a bot (killallnpcs.cpp:31)
                n.bot.is_none()
                    && (search.is_empty()
                    || String::from_utf8_lossy(&n.name)
                        .to_lowercase()
                        .contains(&search))
                    // `entity->IsAttackAllowed(c)`: the NPC is the attacker and the caller the target (not another
                    // player's pet nor the caller's own; an NPC no client may hurt, like the zone controller, is killed)
                    && self.attack_allowed(n.id, id)
            })
            .map(|n| n.id)
            .collect();
        // `GetMobList()` is an unordered_map: the C++ walks it newest entity first (what the differential saw)
        targets.sort_unstable_by(|a, b| b.cmp(a));
        let mut killed = 0;
        for n in targets {
            let hp = self.entity.npcs.get(&n).map_or(0, |n| n.current_hp);
            // Damage(caster, GetHP() + 1000, SPELL_UNKNOWN, SkillDragonPunch)
            let hit = eq_formulas::combat::DamageHitInfo {
                damage_done: hp + 1000,
                skill: SKILL_DRAGON_PUNCH,
                ..Default::default()
            };
            // Mob::Damage credits the attacker on the hate list: the corpse is made
            self.spell_hate(id, n, 0, hit.damage_done);
            self.apply_melee_damage(id, n, &hit).await;
            killed += 1;
        }
        let matched = if search.is_empty() {
            String::new()
        } else {
            format!(" that matched '{search}'")
        };
        if killed > 0 {
            self.gm_msg(
                id,
                &format!(
                    "Killed {killed} NPC{}{matched}.",
                    if killed != 1 { "s" } else { "" }
                ),
            );
        } else {
            self.gm_msg(id, &format!("There were no NPCs to kill{matched}."));
        }
    }

    fn cmd_loc(&mut self, id: u16) {
        let t = self.any_target(id);
        let p = self.gm_position(t);
        let d = if t == Tgt::Client(id) {
            "Yourself".to_string()
        } else {
            self.target_desc(id, t, false)
        };
        self.gm_msg(
            id,
            &format!(
                "Location for {d} | XYZ: {:.2}, {:.2}, {:.2} Heading: {:.2}",
                p[0], p[1], p[2], p[3]
            ),
        );
        let best = self.zone.as_ref().and_then(|z| {
            z.spawns.map.as_ref().map(|m| {
                let size = match t {
                    Tgt::Client(i) => self.entity.clients.get(&i).map_or(0.0, |c| c.size),
                    Tgt::Npc(i) => self.entity.npcs.get(&i).map_or(0.0, |n| n.size),
                };
                // HEAD_POSITION = 0.9
                let z = p[2] + (if size == 0.0 { 6.0 } else { size }) * 0.9;
                let mut at = eq_map::Vec3::new(p[0], p[1], z);
                m.find_best_z(&mut at, None)
            })
        });
        match best {
            None => self.gm_msg(id, "Map not loaded for this zone."),
            Some(b) if b != eq_map::BEST_Z_INVALID => {
                self.gm_msg(id, &format!("Best Z for {d} | {b:.2}"));
            }
            Some(_) => self.gm_msg(id, "Could not find Best Z."),
        }
    }

    /// The sub commands of #set / #show / #find in this file. False = not one of them.
    pub(crate) async fn run_sub_more(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        if self.run_find_table(id, func, sep)
            || Box::pin(self.run_find_data(id, func, sep)).await
            || Box::pin(self.run_sub_set2(id, func, sep)).await
        {
            return true;
        }
        match func {
            "SetGMSpeed" => Box::pin(self.set_gm_speed(id, sep)).await,
            "SetFlymode" => Box::pin(self.set_flymode(id, sep)).await,
            "SetAAPoints" => self.set_aa_points(id, sep),
            "SetSkillAll" => Box::pin(self.set_skill_all(id, sep)).await,
            "SetSkillAllMax" => Box::pin(self.set_skill_all_max(id)).await,
            "SetMana" => self.set_mana_cmd(id, sep, true),
            "SetEndurance" => self.set_mana_cmd(id, sep, false),
            "SetLanguage" => Box::pin(self.set_language(id, sep)).await,
            "SetLastName" => Box::pin(self.set_last_name(id, sep)).await,
            "SetAnon" => Box::pin(self.set_anon(id, sep)).await,
            "ShowAAPoints" => self.show_aa_points(id),
            "ShowDistance" => self.show_distance(id),
            "ShowHateList" => self.show_hate_list(id),
            "ShowInventory" => self.show_inventory_cmd(id, sep),
            "ShowBuffs" => self.show_buffs(id),
            "ShowSkills" => self.show_skills(id),
            "FindSkill" => self.find_by_name(id, sep, Find::Skill),
            "FindLanguage" => self.find_by_name(id, sep, Find::Language),
            "FindBodyType" => self.find_by_name(id, sep, Find::BodyType),
            "FindSpell" => self.find_by_name(id, sep, Find::Spell),
            _ => return Box::pin(self.run_sub_rest(id, func, sep)).await,
        }
        true
    }

    /// Client::SendPopupToClient(title, text): OP_OnLevelMessage with the Yes and No buttons named
    /// and no timeout. A title or text that does not fit is dropped, as upstream does.
    pub(crate) fn send_popup(&mut self, id: u16, title: &str, text: &str) {
        self.send_popup_to_client(id, title, text, 0, 0, 0);
    }

    /// Client::SendPopupToClient(title, text, popup_id, buttons, duration): a duration in seconds
    /// (0: no timeout), NegativeID 0.
    pub(crate) fn send_popup_to_client(
        &mut self,
        id: u16,
        title: &str,
        text: &str,
        popup_id: u32,
        buttons: u32,
        duration: u32,
    ) {
        if title.len() > 127 || text.len() > 4095 {
            return;
        }
        let mut p: eq_rof2::structs::emu::OnLevelMessage_Struct = eq_rof2::pod::zeroed();
        crate::pod::strcpy(&mut p.Title, title.as_bytes());
        crate::pod::strcpy(&mut p.Text, text.as_bytes());
        p.Buttons = buttons;
        // uint32 Duration * 1000 wraps as in the C++
        p.Duration = if duration > 0 {
            duration.wrapping_mul(1000)
        } else {
            0xFFFF_FFFF
        };
        p.PopupID = popup_id;
        crate::pod::strcpy(&mut p.ButtonName0, b"Yes");
        crate::pod::strcpy(&mut p.ButtonName1, b"No");
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(OP_OnLevelMessage, eq_rof2::pod::bytes(&p).to_vec());
        }
    }

    /// DialogueWindow::Table / TableRow / TableCell
    pub(crate) fn table(rows: &[Vec<String>]) -> String {
        if rows.is_empty() {
            return String::new();
        }
        let body: String = rows
            .iter()
            .map(|r| {
                let cells: String = r
                    .iter()
                    .map(|c| {
                        if c.is_empty() {
                            "<td></td>".to_string()
                        } else {
                            format!("<td>{c}</td>")
                        }
                    })
                    .collect();
                format!("<tr>{cells}</tr>")
            })
            .collect();
        format!("<table>{body}</table>")
    }

    fn show_aa_points(&mut self, id: u16) {
        let t = self.client_target(id);
        let Some(c) = self.entity.clients.get(&t) else {
            return;
        };
        let (points, spent) = (
            i64::from({ c.pp.aapoints }),
            i64::from({ c.pp.aapoints_spent }),
        );
        let total = points + spent;
        if total == 0 {
            let d = self.target_desc(id, Tgt::Client(t), true);
            self.gm_msg(
                id,
                &format!("{d} {} no AA Points.", if t == id { "have" } else { "has" }),
            );
            return;
        }
        let d = if t == id {
            "Yourself".to_string()
        } else {
            self.target_desc(id, Tgt::Client(t), false)
        };
        self.gm_msg(
            id,
            &format!(
                "AA Points for {d} | Current: {} Spent: {} Total: {}",
                commify(points),
                commify(spent),
                commify(total)
            ),
        );
    }

    fn show_distance(&mut self, id: u16) {
        let Some(t) = self.gm_target(id).filter(|t| *t != Tgt::Client(id)) else {
            self.gm_msg(id, "You must have a target to use this command.");
            return;
        };
        let (a, b) = (self.gm_position(Tgt::Client(id)), self.gm_position(t));
        let dist = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        let d = self.target_desc(id, t, false);
        self.gm_msg(id, &format!("{d} is {dist:.2} units from you."));
    }

    fn show_hate_list(&mut self, id: u16) {
        let Some(Tgt::Npc(n)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let entries: Vec<(u16, i64, i64)> = self
            .entity
            .npcs
            .get(&n)
            .map(|n| n.combat.hate.entries().collect())
            .unwrap_or_default();
        let d = self.target_desc(id, Tgt::Npc(n), false);
        if entries.is_empty() {
            self.gm_msg(id, &format!("{d} has nothing on its hatelist."));
            return;
        }
        self.gm_msg(id, &format!("Displaying hate list for {d}."));
        for (i, (e, damage, hate)) in entries.into_iter().enumerate() {
            let name = if let Some(c) = self.entity.clients.get(&e) {
                Some(String::from_utf8_lossy(&c.name).into_owned())
            } else {
                self.entity
                    .npcs
                    .get(&e)
                    .map(|n| String::from_utf8_lossy(&n.name).into_owned())
            };
            let line = match name {
                Some(name) => format!(
                    "Hate Entity {} | Name: {name} ({e}) Damage: {damage} Hate: {hate}",
                    i + 1
                ),
                None => format!("Hate Entity {} | Damage: {damage} Hate: {hate}", i + 1),
            };
            self.gm_msg(id, &line);
        }
    }

    pub(crate) fn show_inventory_usage(&mut self, id: u16) {
        for (k, v) in [
            ("equip", "Equipment"),
            ("gen", "General"),
            ("cursor", "Cursor"),
            ("poss", "Equipment, General, and Cursor"),
            ("limbo", "Limbo"),
            ("curlim", "Cursor and Limbo"),
            ("trib", "Tribute"),
            ("bank", "Bank"),
            ("shbank", "Shared Bank"),
            ("allbank", "Bank and Shared Bank"),
            ("trade", "Trade"),
            ("world", "World"),
            ("all", "all"),
        ] {
            self.gm_msg(
                id,
                &format!("Usage: #show inventory {k} - Shows items in {v} slots"),
            );
        }
    }

    fn show_buffs(&mut self, id: u16) {
        let t = self.any_target(id);
        self.show_buffs_of(id, t);
    }

    /// Mob::ShowBuffs: a popup table of `t`'s buffs for client `id`
    pub(crate) fn show_buffs_of(&mut self, id: u16, t: Tgt) {
        let mut rows = vec![
            ["Slot", "Spell", "Spell ID", "Duration", "Hits"]
                .map(String::from)
                .to_vec(),
        ];
        if let Some(m) = self.entity.mob_ref(t.id()) {
            for (i, b) in m.buffs.slots.iter().enumerate() {
                let Some(b) = b else { continue };
                let Some(sp) = self.spells.get(b.row.spell_id) else {
                    continue;
                };
                // DF_Permanent (50) and DF_Aura (51)
                let permanent = matches!(sp.formula.buff_duration_formula, 50 | 51);
                let time = crate::strings::seconds_to_time(i64::from(b.row.ticsremaining) * 6);
                rows.push(vec![
                    i.to_string(),
                    sp.name.clone(),
                    b.row.spell_id.to_string(),
                    if permanent { "Permanent".into() } else { time },
                    b.row.numhits.to_string(),
                ]);
            }
        }
        let d = if t == Tgt::Client(id) {
            "Yourself".to_string()
        } else {
            self.target_desc(id, t, false)
        };
        let table = Self::table(&rows);
        self.send_popup(id, &format!("Buffs on {d}"), &table);
    }

    /// #show skills: a popup table of the skills the target can have
    /// The stock skill names and the ones a fork adds (`ZoneHooks::extra_skills`)
    pub(crate) fn skill_names(&self) -> Vec<(u8, &'static str)> {
        SKILL_NAMES
            .iter()
            .chain(self.hooks.extra_skills())
            .copied()
            .collect()
    }

    /// The highest skill id the clients hold: `HIGHEST_SKILL` or the last skill a fork adds
    pub(crate) fn highest_skill(&self) -> usize {
        self.hooks
            .extra_skills()
            .iter()
            .map(|e| usize::from(e.0))
            .fold(HIGHEST_SKILL, usize::max)
            .min(crate::zonedb::MAX_PP_SKILL - 1)
    }

    fn show_skills(&mut self, id: u16) {
        let t = self.client_target(id);
        self.show_skills_of(id, t);
    }

    fn show_skills_of(&mut self, id: u16, t: u16) {
        let mut rows = vec![
            ["ID", "Name", "Current", "Max", "Raw"]
                .map(String::from)
                .to_vec(),
        ];
        for (skill, name) in self.skill_names() {
            let (can, max) = self.skill_caps_of(t, usize::from(skill));
            if can && max != 0 {
                let have = self
                    .entity
                    .clients
                    .get(&t)
                    .map_or(0, |c| c.pp.skills[usize::from(skill)]);
                rows.push(vec![
                    skill.to_string(),
                    name.into(),
                    have.to_string(),
                    max.to_string(),
                    have.to_string(),
                ]);
            }
        }
        let d = if t == id {
            "Yourself".to_string()
        } else {
            self.target_desc(id, Tgt::Client(t), false)
        };
        let table = Self::table(&rows);
        self.send_popup(id, &format!("Skills for {d}"), &table);
    }

    /// #myskills -> Client::ShowSkillsWindow: the "Skills" popup, a row per skill the client
    /// can have and has (the name, then current/max or a green "Max").
    fn show_skills_window(&mut self, id: u16) {
        let mut t = String::from("<table>");
        for (skill, name) in self.skill_names() {
            let (can, max) = self.skill_caps_of(id, usize::from(skill));
            let have = self
                .entity
                .clients
                .get(&id)
                .map_or(0, |c| c.pp.skills[usize::from(skill)]);
            if !can || have == 0 || max == 0 {
                continue;
            }
            let level = if have >= max {
                "<c \"#00FF00\">Max</c>".to_string()
            } else {
                format!("{have}/{max}")
            };
            t += &format!("<tr><td>{name}</td><td>{level}</td></tr>");
        }
        t += "</table>";
        self.send_popup(id, "Skills", &t);
    }

    /// #find skill / language / spell / body_type: by id or by part of the name
    fn find_by_name(&mut self, id: u16, sep: &Sep, kind: Find) {
        let (one, many) = match kind {
            Find::Skill => ("Skill", "Skills"),
            Find::Language => ("Language", "Languages"),
            Find::Spell => ("Spell", "Spells"),
            Find::BodyType => ("Body Type", "Body Types"),
        };
        let all: Vec<(u32, String)> = match kind {
            Find::Skill => SKILL_NAMES
                .iter()
                .map(|(i, n)| (u32::from(*i), (*n).to_string()))
                .collect(),
            Find::Language => LANGUAGE_NAMES
                .iter()
                .enumerate()
                .map(|(i, n)| (i as u32, (*n).to_string()))
                .collect(),
            Find::BodyType => BODY_TYPE_NAMES
                .iter()
                .map(|(i, n)| (*i, (*n).to_string()))
                .collect(),
            Find::Spell => (0..self.spells.records)
                .filter_map(|i| {
                    let e = self.spells.get(i as u16)?;
                    (i >= 2).then(|| (i, e.name.clone()))
                })
                .collect(),
        };
        if sep.is_number(2) {
            let want = to_int(&sep.a(2));
            match all.iter().find(|(i, _)| i64::from(*i) == want) {
                Some((i, n)) => self.gm_msg(id, &format!("{one} {i} | {n}")),
                None if kind == Find::BodyType => {
                    self.gm_msg(id, &format!("Body Type {want} does not exist."));
                }
                None => self.gm_msg(id, &format!("{one} ID {want} was not found.")),
            }
            return;
        }
        let needle = sep.plus(2).to_lowercase();
        let mut found = 0;
        for (i, n) in &all {
            if !n.to_lowercase().contains(&needle) {
                continue;
            }
            self.gm_msg(id, &format!("{one} {i} | {n}"));
            found += 1;
            if found == 50 && matches!(kind, Find::Skill | Find::Spell) {
                self.gm_msg(
                    id,
                    &format!(
                        "50 {many} {} matching '{}', max reached.",
                        if kind == Find::Skill {
                            "were found"
                        } else {
                            "found"
                        },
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
                one,
                if found != 1 { "s" } else { "" },
                sep.plus(2)
            ),
        );
    }

    async fn cmd_scribespell(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #scribespell [Spell ID]");
            return;
        }
        let t = self.gm_client_target(id);
        let spell = to_int(&sep.a(1)).max(0) as u32;
        let Some(sp) = u16::try_from(spell)
            .ok()
            .and_then(|s| self.spells.get(s).cloned())
        else {
            self.gm_msg(
                id,
                &format!("Spell ID {spell} is an unknown spell and cannot be scribed."),
            );
            return;
        };
        let (name, f) = (sp.name.clone(), &sp.formula);
        let t_name = self
            .entity
            .clients
            .get(&t)
            .map(|c| String::from_utf8_lossy(&c.name).into_owned())
            .unwrap_or_default();
        let class = self.entity.clients.get(&t).map_or(1, |c| c.class_);
        if let Some(c) = self.entity.clients.get_mut(&t) {
            c.message(
                crate::worldserver::chat::WHITE,
                &format!("Scribing {name} ({spell}) to spellbook."),
            );
        }
        if t != id {
            self.gm_msg(id, &format!("Scribing {name} ({spell}) for {t_name}."));
        }
        let usable = f.classes[0] != 0
            && f.skill != 52
            && f.classes[usize::from(class).saturating_sub(1).min(15)] > 0
            && !self.rules.f().is_discipline(sp.id, f);
        if !usable {
            self.gm_msg(id, "Your target cannot scribe this spell.");
            return;
        }
        let (free, has) = self
            .entity
            .clients
            .get(&t)
            .map(|c| {
                let book = c.pp.spell_book;
                (
                    book.iter().position(|&b| b == u32::MAX),
                    book.contains(&spell),
                )
            })
            .unwrap_or((None, false));
        match free {
            Some(slot) if !has => self.client_scribe_spell(t, sp.id, slot).await,
            _ => {
                if let Some(c) = self.entity.clients.get_mut(&t) {
                    c.message(
                        crate::worldserver::chat::WHITE,
                        &format!("Unable to scribe {name} ({spell}) to your spellbook."),
                    );
                }
                if t != id {
                    self.gm_msg(
                        id,
                        &format!("Unable to scribe {name} ({spell}) for {t_name}."),
                    );
                }
            }
        }
    }

    async fn cmd_unscribespell(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(
                id,
                "Usage: #unscribespell [Spell ID] - Unscribe a spell from your or your target's spell book by Spell ID",
            );
            return;
        }
        let t = self.gm_client_target(id);
        let spell = to_int(&sep.a(1)).clamp(0, 65535) as u16;
        let Some(name) = self.spells.get(spell).map(|s| s.name.clone()) else {
            self.gm_msg(id, &format!("Spell ID {spell} could not be found."));
            return;
        };
        let slot = self.entity.clients.get(&t).and_then(|c| {
            let book = c.pp.spell_book;
            book.iter().position(|&b| b == u32::from(spell))
        });
        match slot {
            Some(slot) => {
                self.client_unscribe_spell(t, slot);
                self.save_spells(t).await;
                let d = if t == id {
                    "yourself".to_string()
                } else {
                    self.target_desc(id, Tgt::Client(t), false)
                };
                self.gm_msg(id, &format!("Unscribing {name} ({spell}) from {d}."));
            }
            None => {
                let d = self.target_desc(id, Tgt::Client(t), true);
                self.gm_msg(
                    id,
                    &format!(
                        "{d} {} not have {name} ({spell}) scribed.",
                        if t == id { "do" } else { "does" }
                    ),
                );
            }
        }
    }

    async fn cmd_unmemspells(&mut self, id: u16) {
        let t = self.gm_client_target(id);
        let gems: Vec<usize> = self
            .entity
            .clients
            .get(&t)
            .map(|c| {
                let gems = c.pp.mem_spells;
                gems.iter()
                    .enumerate()
                    .filter(|(_, s)| **s != u32::MAX)
                    .map(|(i, _)| i)
                    .collect()
            })
            .unwrap_or_default();
        if gems.is_empty() {
            let d = self.target_desc(id, Tgt::Client(t), true);
            self.gm_msg(
                id,
                &format!(
                    "{d} {} no spells to unmemorize.",
                    if t == id { "have" } else { "has" }
                ),
            );
            return;
        }
        let n = gems.len();
        for gem in gems {
            self.client_unmem_spell(t, gem).await;
        }
        if t != id {
            let d = self.target_desc(id, Tgt::Client(t), false);
            self.gm_msg(id, &format!("{d} has had {n} spells unmemorized."));
        }
    }

    /// #hp: the client's health, mana and endurance are sent again
    /// #perf (Rust-only, only when `server.metrics.port` is set): the zone's own numbers.
    fn cmd_perf(&mut self, id: u16) {
        let lines = self
            .metrics
            .as_ref()
            .map(|m| m.perf_lines(self))
            .unwrap_or_default();
        for l in lines {
            self.gm_msg(id, &l);
        }
    }

    fn cmd_hp(&mut self, id: u16) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            let health = c.send_hp_update(true);
            c.check_mana_end_update();
            self.send_health_to_targeters(id, health);
        }
    }

    /// #movechar [id|name] [zone id|short name]: the saved zone of a character, position cleared
    async fn cmd_movechar(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(
                id,
                "Usage: #movechar [Character ID|Character Name] [Zone ID|Zone Short Name]",
            );
            return;
        }
        let ct = self.db.t("character_data");
        let by = if sep.is_number(1) {
            format!("`id` = {}", to_int(&sep.a(1)))
        } else {
            format!("`name` = '{}'", eq_db_repos::escape(&sep.a(1)))
        };
        let found = self
            .db
            .raw_ok(&format!(
                "SELECT `id`, `name` FROM `{ct}` WHERE {by} LIMIT 1"
            ))
            .await
            .and_then(|rows| rows.into_iter().next());
        let Some(row) = found else {
            let who = sep.a(1);
            self.gm_msg(id, &format!("Character {who} could not be found."));
            return;
        };
        let text = |v: &Option<Vec<u8>>| {
            String::from_utf8_lossy(v.as_deref().unwrap_or_default()).into_owned()
        };
        let (cid, cname) = (to_int(&text(&row[0])), text(&row[1]));
        // an online character would overwrite the move at its next save (upstream writes anyway):
        // for one in this zone, say so
        if self
            .entity
            .clients
            .values()
            .any(|c| i64::from(c.character_id) == cid)
        {
            self.gm_msg(
                id,
                &format!("{cname} ({cid}) is in this zone: use #zone, #goto or #summon instead."),
            );
            return;
        }
        let zone_id = if sep.is_number(2) {
            to_int(&sep.a(2)) as u32
        } else {
            self.store.zone_id(&sep.a(2).to_lowercase())
        };
        let short = self.store.zone_name(zone_id).map(str::to_string);
        let Some(short) = short.filter(|_| zone_id != 0) else {
            if sep.is_number(2) {
                self.gm_msg(id, &format!("Zone ID {zone_id} could not be found."));
            } else {
                self.gm_msg_red(id, "Invalid zone.");
            }
            return;
        };
        let long = self
            .store
            .zone_long_name(zone_id)
            .unwrap_or_default()
            .to_string();
        let ok = self
            .db
            .raw_ok(&format!(
                "UPDATE `{ct}` SET `zone_id` = {zone_id}, `x` = -1, `y` = -1, `z` = -1 WHERE `id` = {cid}"
            ))
            .await
            .is_some();
        let r = if ok { "Succeeded" } else { "Failed" };
        self.gm_msg(
            id,
            &format!("Character Move {r} | Character: {cname} ({cid})"),
        );
        self.gm_msg(
            id,
            &format!("Character Move {r} | Zone: {long} ({short}) ID: {zone_id}"),
        );
    }

    /// The caller's client target, else the caller (the `GetTarget()->IsClient()` of the C++).
    pub(crate) fn client_target(&self, id: u16) -> u16 {
        match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        }
    }

    /// The caller's target of any kind, else the caller.
    pub(crate) fn any_target(&self, id: u16) -> Tgt {
        self.gm_target(id).unwrap_or(Tgt::Client(id))
    }

    async fn set_gm_speed(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set gmspeed [on|off]");
            return;
        }
        let t = self.client_target(id);
        let on = to_bool(&sep.a(2));
        let account = self.entity.clients.get(&t).map_or(0, |c| c.account_id);
        // Database::SetGMSpeed
        let sql = format!(
            "UPDATE `{}` SET `gmspeed` = {} WHERE `id` = {account}",
            self.db.t("account"),
            u8::from(on)
        );
        if !self.gm_write(id, &sql).await {
            return;
        }
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!(
                "Turning GM Speed {} for {d}.",
                if on { "on" } else { "off" }
            ),
        );
        let you = self.target_desc(id, Tgt::Client(t), true);
        self.gm_msg(id, &format!("Note: {you} must zone for it to take effect."));
    }

    fn flymode_usage(&mut self, id: u16) {
        self.gm_msg(id, "Usage: #set flymode [Flymode ID]");
        for (i, n) in FLYMODE_NAMES.iter().enumerate() {
            self.gm_msg(id, &format!("Flymode {i} | {n}"));
        }
    }

    async fn set_flymode(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.flymode_usage(id);
            return;
        }
        let t = self.any_target(id);
        let mode = to_int(&sep.a(2));
        if !(0..FLYMODE_NAMES.len() as i64).contains(&mode) {
            self.flymode_usage(id);
            return;
        }
        match t {
            Tgt::Client(i) => {
                if let Some(c) = self.entity.clients.get_mut(&i) {
                    c.flymode = mode as u8;
                }
            }
            Tgt::Npc(i) => {
                if let Some(n) = self.entity.npcs.get_mut(&i) {
                    n.flymode = mode as i8;
                }
            }
        }
        // AppearanceType::FlyMode = 19
        self.send_appearance(t.id(), 19, mode as u32, true);
        // Database::SetGMFlymode: the caller's account remembers it
        let account = self.entity.clients.get(&id).map_or(0, |c| c.account_id);
        let sql = format!(
            "UPDATE `{}` SET `flymode` = {mode} WHERE `id` = {account}",
            self.db.t("account")
        );
        if !self.gm_write(id, &sql).await {
            return;
        }
        let d = self.target_desc(id, t, false);
        self.gm_msg(
            id,
            &format!(
                "Fly Mode for {d} is now {} ({mode}).",
                FLYMODE_NAMES[mode as usize]
            ),
        );
    }

    fn set_aa_points(&mut self, id: u16, sep: &Sep) {
        let usage = "Usage: #set aa_points [aa|group|raid] [Amount]";
        if sep.argnum < 3 || !sep.is_number(3) {
            self.gm_msg(id, usage);
            return;
        }
        let t = self.client_target(id);
        let kind = sep.a(2).to_lowercase();
        let points = to_int(&sep.a(3)).max(0) as u32;
        let label = match kind.as_str() {
            "aa" => "",
            "group" => "Group ",
            "raid" => "Raid ",
            _ => {
                self.gm_msg(id, usage);
                return;
            }
        };
        if let Some(c) = self.entity.clients.get_mut(&t) {
            match kind.as_str() {
                "aa" => {
                    c.pp.aapoints = points;
                    c.pp.expAA = 0;
                }
                "group" => {
                    c.pp.group_leadership_points = points;
                    c.pp.group_leadership_exp = 0;
                }
                _ => {
                    c.pp.raid_leadership_points = points;
                    c.pp.raid_leadership_exp = 0;
                }
            }
        }
        if kind == "aa" {
            self.send_aa_stats(t);
        }
        let d = self.target_desc(id, Tgt::Client(t), true);
        self.gm_msg(
            id,
            &format!(
                "{d} now {} {} {label}AA Point{}.",
                if t == id { "have" } else { "has" },
                commify(i64::from(points)),
                if points != 1 { "s" } else { "" }
            ),
        );
    }

    /// Client::CanHaveSkill and MaxSkill(skill) for the level the client is at.
    pub(crate) fn skill_caps_of(&self, t: u16, skill: usize) -> (bool, u32) {
        let Some(c) = self.entity.clients.get(&t) else {
            return (false, 0);
        };
        let max_level = self.rules.i("Character:MaxLevel") as u8;
        let can = self
            .combat_data
            .client_cap(c.class_, c.class_mask, max_level, skill)
            > 0;
        (
            can,
            u32::from(
                self.combat_data
                    .client_cap(c.class_, c.class_mask, c.level, skill),
            ),
        )
    }

    async fn set_skill_all(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set skill_all [Skill Level]");
            return;
        }
        let t = self.client_target(id);
        let level = to_int(&sep.a(2)).max(0) as u32;
        for (skill, name) in self.skill_names() {
            let skill = usize::from(skill);
            let (can, max) = self.skill_caps_of(t, skill);
            if can && max != 0 {
                let value = level.min(max);
                if t != id {
                    let d = self.target_desc(id, Tgt::Client(t), false);
                    self.gm_msg(id, &format!("Setting {name} ({skill}) to {value} for {d}."));
                }
                self.set_skill(t, skill, value as u16).await;
            }
        }
    }

    async fn set_skill_all_max(&mut self, id: u16) {
        let t = self.client_target(id);
        self.max_skills(t).await;
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(id, &format!("Maxed skills for {d}."));
    }

    pub(crate) async fn max_skills(&mut self, t: u16) {
        // Client::MaxSkills: raised, never lowered; specializations top out at 50
        for (skill, _) in self.skill_names() {
            let skill = usize::from(skill);
            let (_, cap) = self.skill_caps_of(t, skill);
            let want = if (43..=47).contains(&skill) {
                MAX_SPECIALIZED_SKILL
            } else {
                cap
            };
            let have = self
                .entity
                .clients
                .get(&t)
                .map_or(0, |c| c.pp.skills[skill]);
            if have < want && skill <= self.highest_skill() {
                self.set_skill(t, skill, want as u16).await;
            }
        }
    }

    /// #set mana / #set endurance
    fn set_mana_cmd(&mut self, id: u16, sep: &Sep, mana: bool) {
        let what = if mana { "mana" } else { "endurance" };
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(
                id,
                &if mana {
                    "Usage: #set mana [Amount]".to_string()
                } else {
                    "Usage: #set endurance [Endurance]".to_string()
                },
            );
            return;
        }
        let t = self.any_target(id);
        let value = to_int(&sep.a(2));
        if mana && let Tgt::Npc(i) = t {
            // Mob::SetMana runs CalcMaxMana first
            self.npc_refresh_max_mana(i);
        }
        let shown = match t {
            Tgt::Client(i) => self.entity.clients.get_mut(&i).map(|c| {
                let v = value.min(if mana { c.max_mana } else { c.max_end });
                if mana {
                    c.set_mana(v);
                } else {
                    c.set_endurance(v);
                }
                v
            }),
            Tgt::Npc(i) => self.entity.npcs.get_mut(&i).map(|n| {
                let v = value.min(if mana { n.max_mana } else { n.max_end });
                if mana {
                    n.mana = v;
                } else {
                    n.endurance = v;
                }
                v
            }),
        };
        let Some(v) = shown else { return };
        let d = self.target_desc(id, t, false);
        self.gm_msg(
            id,
            &format!(
                "Set {d} to {} {}.",
                commify(v),
                if mana { "Mana" } else { "Endurance" }
            ),
        );
        let _ = what;
    }

    async fn set_language(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Self| {
            s.gm_msg(id, "Usage: #set language [Language ID] [Language Skill]");
            s.gm_msg(id, "Language ID = 0 to 27");
            s.gm_msg(id, "Language Skill = 0 to 100");
        };
        if sep.argnum < 3 || !sep.is_number(2) || !sep.is_number(3) {
            usage(self);
            return;
        }
        let t = self.client_target(id);
        let (lang, skill) = (to_int(&sep.a(2)), to_int(&sep.a(3)));
        if !(0..=27).contains(&lang) || !(0..=100).contains(&skill) {
            usage(self);
            return;
        }
        // Client::SetLanguageSkill: the value, the save and OP_SkillUpdate (100 + language)
        let Some(c) = self.entity.clients.get_mut(&t) else {
            return;
        };
        c.pp.languages[lang as usize] = skill as u8;
        let cid = c.character_id;
        let mut b = (100 + lang as u32).to_le_bytes().to_vec();
        b.extend((skill as u32).to_le_bytes());
        c.queue(OP_SkillUpdate, b);
        // MessageString(Chat::Skills, LANG_SKILL_IMPROVED): "Your language skills have improved."
        c.message_string(270, 449);
        let sql = format!(
            "REPLACE INTO `{}` (id, lang_id, value) VALUES ({cid}, {lang}, {skill})",
            self.db.t("character_languages")
        );
        self.queue_sql(cid, sql).await;
        if t != id {
            let d = self.target_desc(id, Tgt::Client(t), false);
            self.gm_msg(
                id,
                &format!(
                    "Set {} ({lang}) to {skill} for {d}.",
                    LANGUAGE_NAMES[lang as usize]
                ),
            );
        }
    }

    async fn set_last_name(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set lastname [Last Name]");
            self.gm_msg(id, "Note: Use \"-1\" to remove last name.");
            return;
        }
        let t = self.client_target(id);
        let text = sep.plus(2);
        let remove = text.eq_ignore_ascii_case("-1");
        let last = if remove { String::new() } else { text };
        if last.len() > 64 {
            self.gm_msg(id, "Last name must be 64 characters or less.");
            return;
        }
        let Some(cid) = self.entity.clients.get(&t).map(|c| c.character_id) else {
            return;
        };
        // Client::ChangeLastName: the profile's last name and OP_GMLastName (200 bytes: three names and four u16 ones)
        // to everybody (the packet of this command had 196 bytes and the encoder refused it: nobody saw the name change)
        self.change_last_name(t, &last);
        // the profile's last name is saved with the character
        let sql = format!(
            "UPDATE `{}` SET `last_name` = '{}' WHERE `id` = {cid}",
            self.db.t("character_data"),
            eq_db_repos::escape(&last)
        );
        self.queue_sql(cid, sql).await;
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!(
                "Last name has been {}{} for {d}{}",
                if remove { "removed" } else { "changed" },
                if remove { "" } else { " and saved" },
                if remove {
                    ".".to_string()
                } else {
                    format!(" to '{last}'.")
                }
            ),
        );
    }

    async fn set_anon(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Self| {
            s.gm_msg(id, "Usage: #set anon [Anonymous Flag]");
            s.gm_msg(id, "Usage: #set anon [Character ID] [Anonymous Flag]");
            s.gm_msg(
                id,
                "Note: 0 = Not Anonymous, 1 = Anonymous, 2 = Roleplaying",
            );
        };
        if sep.argnum < 2 || !sep.is_number(2) {
            usage(self);
            return;
        }
        let setting = |flag: i64| match flag {
            0 => Some("no longer Anonymous or Roleplaying"),
            1 => Some("now Anonymous"),
            2 => Some("now Roleplaying"),
            _ => None,
        };
        if sep.argnum == 2 {
            let flag = to_int(&sep.a(2)) as u8;
            let t = match self.gm_target(id) {
                Some(Tgt::Client(t))
                    if self.entity.clients.get(&id).is_some_and(|c| c.pp.gm != 0) =>
                {
                    t
                }
                _ => id,
            };
            let Some(text) = setting(i64::from(flag)) else {
                usage(self);
                return;
            };
            // c->SetAnon: the caller's own flag (as upstream), and the appearance to everybody
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.pp.anon = flag;
            }
            // AppearanceType::Anonymous = 21
            self.send_appearance(id, 21, u32::from(flag), true);
            // Client::SetAnon: Save, UpdateWho
            self.client_save_character_data(id).await;
            self.client_update_who(id, 0);
            let d = self.target_desc(id, Tgt::Client(t), true);
            self.gm_msg(
                id,
                &format!("{d} {} {text}.", if t == id { "are" } else { "is" }),
            );
        } else if sep.argnum == 3 {
            let (cid, flag) = (to_int(&sep.a(2)), to_int(&sep.a(3)) as u8);
            let Some(text) = setting(i64::from(flag)) else {
                usage(self);
                return;
            };
            // CharacterDataRepository::FindOne, then UpdateOne
            let find = format!(
                "SELECT `id` FROM `{}` WHERE `id` = {cid}",
                self.db.t("character_data")
            );
            let exists = self
                .db
                .raw_ok(&find)
                .await
                .is_some_and(|rows| !rows.is_empty());
            if exists {
                let sql = format!(
                    "UPDATE `{}` SET `anon` = {flag} WHERE `id` = {cid}",
                    self.db.t("character_data")
                );
                if !self.gm_write(id, &sql).await {
                    return;
                }
            }
            if !exists {
                self.gm_msg(
                    id,
                    &format!("Character ID {cid} does not exist or is invalid."),
                );
                return;
            }
            self.gm_msg(id, &format!("Character ID {cid} is {text}."));
        }
    }
}

/// `EQ::constants::GetAppearanceTypeMap`: the appearance types #appearance lists
const APPEARANCE_TYPES: [(u32, &str); 42] = [
    (0, "Die"),
    (1, "Who Level"),
    (2, "Max Health"),
    (3, "Invisibility"),
    (4, "PVP"),
    (5, "Light"),
    (14, "Animation"),
    (15, "Sneak"),
    (16, "Spawn ID"),
    (17, "Health"),
    (18, "Linkdead"),
    (19, "Fly Mode"),
    (20, "GM"),
    (21, "Anonymous"),
    (22, "Guild ID"),
    (23, "Guild Rank"),
    (24, "AFK"),
    (25, "Pet"),
    (27, "Summoned"),
    (28, "Split"),
    (29, "Size"),
    (30, "Set Type"),
    (31, "NPCName"),
    (32, "AARank"),
    (33, "Cancel Sneak Hide"),
    (35, "Area Health Regeneration"),
    (36, "Area Mana Regeneration"),
    (37, "Area Endurance Regeneration"),
    (38, "Freeze Beneficial Buffs"),
    (39, "NPC Tint Index"),
    (40, "Group Auto Consent"),
    (41, "Raid Auto Consent"),
    (42, "Guild Auto Consent"),
    (43, "Show Helm"),
    (44, "Damage State"),
    (45, "EQ Players"),
    (46, "Find Bits"),
    (48, "Texture Type"),
    (49, "Face Pick"),
    (51, "Anti Cheat"),
    (52, "Guild Show"),
    (53, "Offline Mode"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};

    /// A server with a status 255 GM client (id returned) and a second client.
    fn gm() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mk = |s: &mut Server, name: &[u8], admin: i16| {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = name.to_vec();
            c.admin = admin;
            c.class_ = 1;
            c.level = 30;
            c.max_mana = 500;
            c.max_end = 300;
            s.entity.add_client(c)
        };
        let a = mk(&mut s, b"Admin", 255);
        let b = mk(&mut s, b"Other", 0);
        (s, a, b)
    }

    /// The text of the OP_SpecialMesg lines the client got.
    fn said(s: &mut Server, id: u16) -> Vec<String> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .drain(..)
            .filter(|(op, _)| *op == OP_SpecialMesg)
            .map(|(_, d)| {
                let text = &d[d.len().min(24)..];
                String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default())
                    .into_owned()
            })
            .collect()
    }

    async fn run(s: &mut Server, id: u16, line: &str) -> Vec<String> {
        s.command_dispatch(id, line.as_bytes(), false).await;
        said(s, id)
    }

    fn target(s: &mut Server, id: u16, t: u16) {
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(t);
    }

    #[tokio::test]
    async fn gm_speed_flymode_and_aa_points() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#set gm_speed").await,
            ["Usage: #set gmspeed [on|off]"]
        );
        let out = run(&mut s, a, "#set gm_speed on").await;
        assert_eq!(
            out,
            [
                "Turning GM Speed on for yourself.",
                "Note: You must zone for it to take effect."
            ]
        );
        let out = run(&mut s, a, "#set flymode 9").await;
        assert_eq!(out[0], "Usage: #set flymode [Flymode ID]");
        assert_eq!(out.len(), 7, "the usage and the six modes");
        s.command_dispatch(a, b"#set flymode 2", false).await;
        assert_eq!(s.entity.clients[&a].flymode, 2);
        // the appearance goes to the caller too
        assert!(
            s.entity.clients[&a]
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_SpawnAppearance)
        );
        assert_eq!(
            said(&mut s, a),
            ["Fly Mode for yourself is now Levitating (2)."]
        );
        target(&mut s, a, b);
        let out = run(&mut s, a, "#set aa_points aa 12").await;
        assert_eq!(out, ["Other (2) now has 12 AA Points."]);
        assert_eq!({ s.entity.clients[&b].pp.aapoints }, 12);
        run(&mut s, a, "#set aa_points group 3").await;
        assert_eq!({ s.entity.clients[&b].pp.group_leadership_points }, 3);
        assert_eq!(
            run(&mut s, a, "#set aa_points x 1").await,
            ["Usage: #set aa_points [aa|group|raid] [Amount]"]
        );
    }

    #[tokio::test]
    async fn skills_mana_endurance_and_language() {
        let (mut s, a, _) = gm();
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((1, 65, 33), 200);
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((1, 30, 33), 120);
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((1, 65, 8), 0);
        run(&mut s, a, "#set skill_all 150").await;
        assert_eq!(
            { s.entity.clients[&a].pp.skills[33] },
            120,
            "the cap of the level"
        );
        assert_eq!(
            { s.entity.clients[&a].pp.skills[8] },
            0,
            "a skill the class cannot have"
        );
        s.entity.clients.get_mut(&a).unwrap().pp.skills[33] = 5;
        let out = run(&mut s, a, "#set skill_all_max").await;
        assert_eq!(out, ["Maxed skills for yourself."]);
        assert_eq!({ s.entity.clients[&a].pp.skills[33] }, 120);
        let out = run(&mut s, a, "#set mana 9999").await;
        assert_eq!(out, ["Set yourself to 500 Mana."]);
        assert_eq!(s.entity.clients[&a].mana, 500);
        assert_eq!(
            run(&mut s, a, "#set endurance 40").await,
            ["Set yourself to 40 Endurance."]
        );
        assert_eq!(s.entity.clients[&a].endurance, 40);
        assert_eq!(
            run(&mut s, a, "#set mana x").await,
            ["Usage: #set mana [Amount]"]
        );
        let out = run(&mut s, a, "#set language 3 77").await;
        assert!(out.is_empty(), "no message for yourself");
        assert_eq!(s.entity.clients[&a].pp.languages[3], 77);
        // Client::SetLanguageSkill also says "Your language skills have improved." (string 449, Chat::Skills)
        s.command_dispatch(a, b"#set language 4 10", false).await;
        assert!(
            s.entity.clients[&a]
                .outbox
                .iter()
                .any(|(op, d)| *op == eq_rof2::ops::OP_SimpleMessage
                    && d[..4] == 449u32.to_le_bytes())
        );
        s.entity.clients.get_mut(&a).unwrap().outbox.clear();
        assert_eq!(
            run(&mut s, a, "#set language 30 1").await[0],
            "Usage: #set language [Language ID] [Language Skill]"
        );
    }

    #[tokio::test]
    async fn last_name_and_anon() {
        let (mut s, a, b) = gm();
        let out = run(&mut s, a, "#set last_name the Bold").await;
        assert_eq!(
            out,
            ["Last name has been changed and saved for yourself to 'the Bold'."]
        );
        assert_eq!(s.entity.clients[&a].lastname, b"the Bold".to_vec());
        // GMLastName_Struct is 200 bytes (three names, four u16): the 196 byte packet this command sent was refused by
        // the RoF2 encoder, so no client ever saw the new name
        let sent = s.entity.clients[&b]
            .outbox
            .iter()
            .find(|(op, _)| *op == OP_GMLastName)
            .map(|(_, d)| d.clone())
            .unwrap();
        assert_eq!(sent.len(), 200);
        assert_eq!(&sent[128..136], b"the Bold");
        assert_eq!(&sent[192..], [1, 0, 1, 0, 1, 0, 1, 0]);
        assert_eq!(s.entity.clients[&a].pp.last_name[0] as u8, b't');
        let out = run(&mut s, a, "#set last_name -1").await;
        assert_eq!(out, ["Last name has been removed for yourself."]);
        assert!(s.entity.clients[&a].lastname.is_empty());
        let out = run(&mut s, a, "#set anon 1").await;
        assert_eq!(out, ["You are now Anonymous."]);
        assert_eq!(s.entity.clients[&a].pp.anon, 1);
        assert_eq!(
            run(&mut s, a, "#set anon 7").await[0],
            "Usage: #set anon [Anonymous Flag]"
        );
        // a character id that is not in the database
        let out = run(&mut s, a, "#set anon 999 2").await;
        assert_eq!(out, ["Character ID 999 does not exist or is invalid."]);
    }

    fn put_item(s: &mut Server, id: u16, slot: i16, item_id: u32, charges: i16, stack: bool) {
        use eq_rof2::structs::emu::ItemData;
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = item_id;
        d.Slots = 0xfff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        d.Stackable = u8::from(stack);
        d.StackSize = 20;
        let item = std::sync::Arc::new(d);
        let inst =
            crate::item_instance::ItemInstance::create_base(item, charges, &mut s.items.serials);
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .put_item(slot, inst);
    }

    fn known_item(s: &mut Server, item_id: u32) {
        use eq_rof2::structs::emu::ItemData;
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = item_id;
        let mut src = crate::item_data::DbItems::default();
        src.insert(d);
        s.items.source = Box::new(src);
    }

    /// #givemoney and #takeplatinum change the coin and save it.
    #[tokio::test]
    async fn money_commands_add_and_take_coin() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#givemoney").await,
            ["Usage: #givemoney [Platinum] [Gold] [Silver] [Copper]"]
        );
        let cid = s.entity.clients[&a].character_id;
        let n0 = s.writer.submitted(cid);
        let out = run(&mut s, a, "#givemoney 1 2 0 5").await;
        assert_eq!(out, ["Added 1 platinum, 2 gold, and 5 copper to yourself."]);
        // AddMoneyToPP's SaveCurrency; before, the coin waited for the next save
        assert_eq!(s.writer.submitted(cid) - n0, 1);
        // a script's SendGMCommand can run this inside a hand-in: it is AddMoneyToPP
        assert!(s.handin_money_noted.contains(&a));
        let c = &s.entity.clients[&a];
        assert_eq!(
            ({ c.pp.platinum }, { c.pp.gold }, { c.pp.silver }, {
                c.pp.copper
            }),
            (1, 2, 0, 5)
        );
        target(&mut s, a, b);
        // a number past u32 does not overflow
        assert_eq!(
            run(&mut s, a, "#takeplatinum 99999999999999999999").await[0],
            "Unable to subtract 4,294,967,295 platinum from Other (2)."
        );
        let out = run(&mut s, a, "#givemoney 1200").await;
        assert_eq!(out, ["Added 1,200 platinum to Other (2)."]);
        // the carried platinum is 1 + 2/10 = 1: two cannot be taken from the caller
        s.entity.clients.get_mut(&a).unwrap().combat.target = None;
        assert_eq!(
            run(&mut s, a, "#takeplatinum 2").await,
            ["Unable to subtract 2 platinum from yourself."]
        );
        let n0 = s.writer.submitted(cid);
        assert_eq!(
            run(&mut s, a, "#takeplatinum 1").await,
            ["Subtracted 1 platinum from yourself."]
        );
        assert_eq!(
            s.writer.submitted(cid) - n0,
            1,
            "TakeMoneyFromPP's SaveCurrency"
        );
        assert_eq!({ s.entity.clients[&a].pp.platinum }, 0);
        assert_eq!(
            run(&mut s, a, "#takeplatinum").await,
            ["Usage: #takeplatinum [Platinum]"]
        );
    }

    #[tokio::test]
    async fn appearance_lists_its_types_and_sends_one() {
        let (mut s, a, _) = gm();
        let usage = run(&mut s, a, "#appearance").await;
        assert_eq!(usage[0], "Usage: #appearance [Type] [Value]");
        assert_eq!(usage.len(), 2 + 42);
        assert_eq!(usage[2], "Appearance Type 0 | Die");
        let out = run(&mut s, a, "#appearance 15 1").await;
        assert_eq!(
            out,
            ["Appearance Sent to Yourself | Type: Sneak (15) Value: 1"]
        );
        let out = run(&mut s, a, "#appearance 99 7").await;
        assert_eq!(out, ["Appearance Sent to Yourself | Type:  (99) Value: 7"]);
        assert_eq!(
            run(&mut s, a, "#appearance 15").await[0],
            "Usage: #appearance [Type] [Value]"
        );
        // #sendzonespawns runs the bulk spawn send (nothing is spawned in this fixture to send)
        s.entity.clients.get_mut(&a).unwrap().outbox.clear();
        assert!(run(&mut s, a, "#sendzonespawns").await.is_empty());
    }

    #[tokio::test]
    async fn nukeitem_and_camerashake_check_their_arguments() {
        let (mut s, a, _) = gm();
        known_item(&mut s, 500);
        put_item(&mut s, a, 23, 500, 5, true);
        put_item(&mut s, a, 24, 500, 1, false);
        let link = crate::inventory::item_link(s.get_item(500).as_deref());
        assert_eq!(
            run(&mut s, a, "#nukeitem").await,
            [
                "Usage: #nukeitem [Item ID] - Removes the specified Item ID from you or your player target's inventory"
            ]
        );
        assert_eq!(
            run(&mut s, a, "#nukeitem 500").await,
            [format!("6 {link} (500) deleted from yourself.")]
        );
        assert_eq!(s.count_item(a, 500), 0);
        assert_eq!(
            run(&mut s, a, "#nukeitem 500").await,
            [format!(
                "Could not find any {link} (500) to delete from yourself."
            )]
        );
        assert_eq!(
            run(&mut s, a, "#camerashake 100").await,
            ["Usage: #camerashake [Duration (Milliseconds)] [Intensity (1-10)]"]
        );
        let out = run(&mut s, a, "#camerashake 2000 5").await;
        assert!(
            out[0].starts_with("Sending camera shake to world with a duration of"),
            "{out:?}"
        );
    }

    #[tokio::test]
    async fn item_commands_count_remove_and_empty() {
        let (mut s, a, _) = gm();
        known_item(&mut s, 500);
        put_item(&mut s, a, 23, 500, 5, true);
        put_item(&mut s, a, 24, 500, 1, false);
        let link = crate::inventory::item_link(s.get_item(500).as_deref());
        assert_eq!(
            run(&mut s, a, "#countitem 500").await,
            [format!("You have 6 {link}.")]
        );
        assert_eq!(
            run(&mut s, a, "#countitem 77").await,
            ["Item ID 77 could not be found."]
        );
        let out = run(&mut s, a, "#removeitem 500 4").await;
        assert_eq!(out, [format!("Removed 4 {link} (500) from yourself.")]);
        assert_eq!(s.count_item(a, 500), 2);
        let out = run(&mut s, a, "#removeitem 500 9").await;
        assert_eq!(
            out,
            [format!(
                "Removed 2 {link} (500) from yourself because you did not have 9 {link} (500)."
            )]
        );
        assert_eq!(s.count_item(a, 500), 0);
        assert_eq!(
            run(&mut s, a, "#removeitem 500").await,
            [format!(
                "Could not find any {link} (500) to delete from yourself."
            )]
        );
        put_item(&mut s, a, 25, 500, 3, true);
        let out = run(&mut s, a, "#emptyinventory").await;
        assert_eq!(out, ["Inventory cleared for yourself, 3 items deleted."]);
        assert_eq!(
            run(&mut s, a, "#emptyinventory").await,
            ["You have no items to delete."]
        );
    }

    #[tokio::test]
    async fn npc_commands_speak_stun_attack_and_kill() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        let (mut s, a, b) = gm();
        let t = NpcType {
            name: "a_guard".into(),
            level: 10,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        let t = std::sync::Arc::new(t);
        let n = s.add_npc(Npc::new(t.clone(), 0, [0.0; 4], None));
        let m = s.add_npc(Npc::new(t, 0, [1.0, 0.0, 0.0, 0.0], None));
        assert_eq!(
            run(&mut s, a, "#npcsay hi").await,
            ["You must target an NPC to use this command."]
        );
        target(&mut s, a, n);
        assert_eq!(
            run(&mut s, a, "#npcsay").await,
            ["Usage: #npcsay [Message]"]
        );
        s.command_dispatch(a, b"#npcsay hello there", false).await;
        assert!(
            s.entity.clients[&a]
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_FormattedMessage)
        );
        s.entity.clients.get_mut(&a).unwrap().outbox.clear();
        // stun
        let out = run(&mut s, a, "#stun 3000").await;
        assert!(out[0].starts_with("You stunned "), "{out:?}");
        assert!(s.entity.npcs.get_mut(&n).unwrap().combat.stun.active());
        assert_eq!(
            run(&mut s, a, "#stun 0").await[0]
                .split(' ')
                .take(2)
                .collect::<Vec<_>>(),
            ["You", "unstunned"]
        );
        // attack: the guard hates the other client
        let out = run(&mut s, a, "#attack other").await;
        assert_eq!(out, ["a guard whispers, 'Attacking Other (2).'"]);
        assert!(s.entity.npcs[&n].combat.hate.contains(b));
        assert_eq!(
            run(&mut s, a, "#attack nobody").await,
            ["No entity by the name of 'nobody' could be found."]
        );
        // nukebuffs: help text, then the plain fade
        assert_eq!(
            run(&mut s, a, "#nukebuffs help").await[0],
            "Usage: #nukebuffs"
        );
        assert_eq!(
            run(&mut s, a, "#nukebuffs").await,
            [format!("Faded all buffs for a guard ({n}).")]
        );
        // killallnpcs with a search string, then without any NPC left
        let out = run(&mut s, a, "#killallnpcs zzz").await;
        assert_eq!(out, ["There were no NPCs to kill that matched 'zzz'."]);
        // another player's pet is not attackable: it is spared
        let pet = std::sync::Arc::new(NpcType {
            name: "a_guard_pet".into(),
            level: 1,
            max_hp: 10,
            current_hp: 10,
            ..Default::default()
        });
        let mut p = Npc::new(pet, 0, [2.0, 0.0, 0.0, 0.0], None);
        p.pet = Some(crate::pets::PetState::new(b, b"Other".to_vec(), 0, 0, 0));
        let pet_id = s.add_npc(p);
        let out = run(&mut s, a, "#killallnpcs guard").await;
        assert_eq!(out, ["Killed 2 NPCs that matched 'guard'."]);
        assert!(
            s.entity.npcs.contains_key(&pet_id),
            "the pet of a player lives"
        );
        let _ = m;
    }

    /// An NPC moved by #summon and killed right after leaves its corpse where it was put: the GM
    /// standing there can loot it (live test 5: "You are too far away to loot that corpse").
    #[tokio::test]
    async fn the_corpse_of_a_summoned_npc_can_be_looted_where_it_lies() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        let (mut s, a, _b) = gm();
        s.entity.clients.get_mut(&a).unwrap().position = [10.0, 20.0, 0.0, 0.0];
        let t = std::sync::Arc::new(NpcType {
            name: "a_far_bear".into(),
            level: 5,
            max_hp: 30,
            current_hp: 30,
            npc_id: 9,
            ..Default::default()
        });
        let mut n = Npc::new(t, 0, [300.0, 300.0, 0.0, 0.0], None);
        // a spawned NPC guards its spawn point
        n.guard_point = [300.0, 300.0, 0.0, 0.0001];
        n.loot_items.push(crate::loot::LootItem::new(1001));
        let id = s.add_npc(n);
        target(&mut s, a, id);
        run(&mut s, a, "#summon").await;
        assert_eq!(s.entity.npcs[&id].position[..2], [10.0, 20.0]);
        // Mob::GMMove saves the guard spot: the NPC guards where it was put
        assert_eq!(s.entity.npcs[&id].guard_point[..2], [10.0, 20.0]);
        run(&mut s, a, "#damage 99999").await;
        let corpse = s.entity.corpses.get(&id).expect("a corpse");
        assert_eq!(
            corpse.position[..2],
            [10.0, 20.0],
            "the corpse lies where the NPC was put"
        );
        s.entity.clients.get_mut(&a).unwrap().outbox.clear();
        s.handle_loot_request(a, &u32::from(id).to_le_bytes()).await;
        let first = s.entity.clients[&a]
            .outbox
            .iter()
            .find(|(op, _)| *op == OP_MoneyOnCorpse)
            .map(|(_, d)| d[0]);
        assert_eq!(
            first,
            Some(1),
            "the loot window opens (response Normal), not too far: {first:?}"
        );
    }

    /// #damage and #killallnpcs credit the GM like any attacker: the NPC leaves a corpse with its loot.
    #[tokio::test]
    async fn gm_damage_kills_leave_a_corpse_with_loot() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        let (mut s, a, _b) = gm();
        for line in ["#damage 99999", "#killallnpcs victim"] {
            let t = std::sync::Arc::new(NpcType {
                name: "a_victim".into(),
                level: 5,
                max_hp: 30,
                current_hp: 30,
                npc_id: 9,
                ..Default::default()
            });
            let mut n = Npc::new(t, 0, [1.0, 0.0, 0.0, 0.0], None);
            n.loot_items.push(crate::loot::LootItem::new(1001));
            let id = s.add_npc(n);
            target(&mut s, a, id);
            run(&mut s, a, line).await;
            assert!(!s.entity.npcs.contains_key(&id), "{line}: it died");
            let corpse = s.entity.corpses.get(&id);
            assert!(
                corpse.is_some_and(|c| c.loot.items.len() == 1),
                "{line}: corpse with its item"
            );
        }
    }

    #[tokio::test]
    async fn save_and_loc() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#save").await,
            ["You must target a player or player corpse to use this command."]
        );
        target(&mut s, a, b);
        let out = run(&mut s, a, "#save").await;
        assert_eq!(out.len(), 1);
        assert!(out[0].starts_with("Other (2) has been "), "{out:?}");
        s.entity.clients.get_mut(&a).unwrap().combat.target = None;
        s.entity.clients.get_mut(&a).unwrap().position = [1.5, 2.5, 3.5, 64.0];
        let out = run(&mut s, a, "#loc").await;
        assert_eq!(
            out[0],
            "Location for Yourself | XYZ: 1.50, 2.50, 3.50 Heading: 64.00"
        );
        assert_eq!(out[1], "Map not loaded for this zone.");
    }

    #[tokio::test]
    async fn show_aa_points_distance_and_hatelist() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#show aa_points").await,
            ["You have no AA Points."]
        );
        {
            let c = s.entity.clients.get_mut(&a).unwrap();
            c.pp.aapoints = 1200;
            c.pp.aapoints_spent = 34;
        }
        assert_eq!(
            run(&mut s, a, "#show aa_points").await,
            ["AA Points for Yourself | Current: 1,200 Spent: 34 Total: 1,234"]
        );
        assert_eq!(
            run(&mut s, a, "#show distance").await,
            ["You must have a target to use this command."]
        );
        s.entity.clients.get_mut(&b).unwrap().position = [3.0, 4.0, 0.0, 0.0];
        target(&mut s, a, b);
        assert_eq!(
            run(&mut s, a, "#show distance").await,
            ["Other (2) is 5.00 units from you."]
        );
        let t = std::sync::Arc::new(NpcType {
            name: "a_rat".into(),
            level: 1,
            ..Default::default()
        });
        let n = s.add_npc(Npc::new(t, 0, [0.0; 4], None));
        target(&mut s, a, n);
        assert_eq!(
            run(&mut s, a, "#show hatelist").await,
            [format!("a rat ({n}) has nothing on its hatelist.")]
        );
        s.entity
            .npcs
            .get_mut(&n)
            .unwrap()
            .combat
            .hate
            .add(b, 50, 20);
        let out = run(&mut s, a, "#show hatelist").await;
        assert_eq!(out[0], format!("Displaying hate list for a rat ({n})."));
        assert_eq!(
            out[1],
            format!("Hate Entity 1 | Name: Other ({b}) Damage: 20 Hate: 50")
        );
    }

    #[tokio::test]
    async fn show_inventory_lists_slots_bags_and_augments() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#show inventory").await.len(),
            13,
            "the usage lines"
        );
        assert_eq!(
            run(&mut s, a, "#show inventory limbo").await,
            ["Displaying inventory of yourself.", "No items found."]
        );
        assert_eq!(
            run(&mut s, a, "#show inventory world").await,
            [
                "Displaying inventory of yourself.",
                "No world Tradeskill object selected.",
                "No items found."
            ]
        );
        put_item(&mut s, a, 23, 700, 3, true);
        put_item(&mut s, a, 4, 701, 1, false);
        let out = run(&mut s, a, "#show inventory gen").await;
        assert_eq!(out[0], "Displaying inventory of yourself.");
        assert!(out[1].starts_with("Slot 23 | "), "{out:?}");
        assert!(
            out[1].ends_with("(700/") || out[1].contains("(700/"),
            "{out:?}"
        );
        assert!(out[1].ends_with("(Stack of 3)"), "{out:?}");
        assert_eq!(out.len(), 2, "the equipment item is out of scope");
        let out = run(&mut s, a, "#show inventory equip").await;
        assert!(out[1].starts_with("Slot 4 | "), "{out:?}");
        let out = run(&mut s, a, "#show inventory cursor").await;
        assert_eq!(
            out,
            ["Displaying inventory of yourself.", "No items found."]
        );
    }

    #[tokio::test]
    async fn show_buffs_and_skills_open_popups_and_find_lists_names() {
        let (mut s, a, _) = gm();
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((1, 65, 33), 200);
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((1, 30, 33), 120);
        s.entity.clients.get_mut(&a).unwrap().pp.skills[33] = 77;
        s.command_dispatch(a, b"#show skills", false).await;
        let popups: Vec<Vec<u8>> = s.entity.clients[&a]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_OnLevelMessage)
            .map(|(_, d)| d.clone())
            .collect();
        assert_eq!(popups.len(), 1);
        let text = String::from_utf8_lossy(&popups[0]).into_owned();
        assert!(text.contains("Skills for Yourself"), "{text}");
        assert!(
            text.contains("<td>33</td><td>Offense</td><td>77</td><td>120</td><td>77</td>"),
            "{text}"
        );
        s.entity.clients.get_mut(&a).unwrap().outbox.clear();
        s.command_dispatch(a, b"#show buffs", false).await;
        let any = s.entity.clients[&a]
            .outbox
            .iter()
            .any(|(op, _)| *op == OP_OnLevelMessage);
        assert!(any, "an empty buff table is still shown");
        // #find
        assert_eq!(
            run(&mut s, a, "#find skill 33").await,
            ["Skill 33 | Offense"]
        );
        assert_eq!(
            run(&mut s, a, "#find skill 99").await,
            ["Skill ID 99 was not found."]
        );
        let out = run(&mut s, a, "#find skill pierc").await;
        assert_eq!(out.last().unwrap(), "2 Skills found matching 'pierc'.");
        assert_eq!(
            run(&mut s, a, "#find language 3").await,
            ["Language 3 | Elvish"]
        );
        let out = run(&mut s, a, "#find language tongue").await;
        assert_eq!(
            out,
            [
                "Language 0 | Common Tongue",
                "Language 16 | Combine Tongue",
                "2 Languages found matching 'tongue'."
            ]
        );
        let out = run(&mut s, a, "#find body_type undead").await;
        assert_eq!(
            out,
            [
                "Body Type 3 | Undead",
                "Body Type 8 | Summoned Undead",
                "2 Body Types found matching 'undead'."
            ]
        );
        assert_eq!(
            run(&mut s, a, "#find body_type 99").await,
            ["Body Type 99 does not exist."]
        );
        let mut sp = crate::spell_data::SpellData::from_row(
            eq_db_repos::tables::spells_new::SpellsNew {
                name: "Minor Healing".into(),
                ..Default::default()
            },
            200,
        );
        sp.formula.effect_id = [254; 12];
        s.spells.insert_for_test(sp);
        s.spells.records = 201;
        assert_eq!(
            run(&mut s, a, "#find spell 200").await,
            ["Spell 200 | Minor Healing"]
        );
        let out = run(&mut s, a, "#find spell healing").await;
        assert_eq!(
            out,
            [
                "Spell 200 | Minor Healing",
                "1 Spell found matching 'healing'."
            ]
        );
        assert_eq!(
            run(&mut s, a, "#find spell 5").await,
            ["Spell ID 5 was not found."]
        );
    }

    #[tokio::test]
    async fn spell_book_commands_hp_mystats_and_movechar() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, a, _) = gm();
        let mut sp = crate::spell_data::SpellData::from_row(
            SpellsNew {
                name: "Test Bolt".into(),
                ..Default::default()
            },
            10,
        );
        sp.formula.classes[0] = 5;
        sp.formula.effect_id = [254; 12];
        s.spells.insert_for_test(sp);
        s.spells.records = 11;
        {
            let c = s.entity.clients.get_mut(&a).unwrap();
            c.pp.spell_book = [u32::MAX; crate::zonedb::SPELLBOOK_SIZE];
            c.pp.mem_spells = [u32::MAX; 12];
        }
        assert_eq!(
            run(&mut s, a, "#scribespell").await,
            ["Usage: #scribespell [Spell ID]"]
        );
        assert_eq!(
            run(&mut s, a, "#scribespell 999").await,
            ["Spell ID 999 is an unknown spell and cannot be scribed."]
        );
        let out = run(&mut s, a, "#scribespell 10").await;
        assert_eq!(out, ["Scribing Test Bolt (10) to spellbook."]);
        assert_eq!({ s.entity.clients[&a].pp.spell_book[0] }, 10);
        // already in the book
        let out = run(&mut s, a, "#scribespell 10").await;
        assert_eq!(
            out,
            [
                "Scribing Test Bolt (10) to spellbook.",
                "Unable to scribe Test Bolt (10) to your spellbook."
            ]
        );
        s.entity.clients.get_mut(&a).unwrap().pp.mem_spells[2] = 10;
        assert_eq!(run(&mut s, a, "#unmemspells").await, Vec::<String>::new());
        assert_eq!({ s.entity.clients[&a].pp.mem_spells[2] }, u32::MAX);
        assert_eq!(
            run(&mut s, a, "#unmemspells").await,
            ["You have no spells to unmemorize."]
        );
        let out = run(&mut s, a, "#unscribespell 10").await;
        assert_eq!(out, ["Unscribing Test Bolt (10) from yourself."]);
        assert_eq!({ s.entity.clients[&a].pp.spell_book[0] }, u32::MAX);
        assert_eq!(
            run(&mut s, a, "#unscribespell 10").await,
            ["You do not have Test Bolt (10) scribed."]
        );
        assert_eq!(
            run(&mut s, a, "#unscribespell 999").await,
            ["Spell ID 999 could not be found."]
        );
        // #hp sends the health again
        s.entity.clients.get_mut(&a).unwrap().outbox.clear();
        s.command_dispatch(a, b"#hp", false).await;
        assert!(!s.entity.clients[&a].outbox.is_empty());
        s.entity.clients.get_mut(&a).unwrap().outbox.clear();
        // #mystats and #myskills
        let out = run(&mut s, a, "#mystats").await;
        assert!(!out.is_empty(), "the stats lines");
        // Client::ShowSkillsWindow: "Skills", a skill the warrior has as current/max. Before,
        // #myskills showed the #show skills table
        s.entity.clients.get_mut(&a).unwrap().pp.skills[0] = 5;
        {
            let d = std::sync::Arc::make_mut(&mut s.combat_data);
            let max_level = s.rules.i("Character:MaxLevel") as u8;
            for level in [30, max_level] {
                d.caps.insert((1, level, 0), 150);
            }
        }
        s.command_dispatch(a, b"#myskills", false).await;
        let popup = s.entity.clients[&a]
            .outbox
            .iter()
            .find(|(op, _)| *op == OP_OnLevelMessage)
            .map(|(_, d)| String::from_utf8_lossy(d).to_string())
            .expect("a popup");
        assert!(popup.starts_with("Skills\0"), "{popup}");
        assert!(popup.contains("<td>1H Blunt</td><td>5/"), "{popup}");
        // #movechar: no such character in the (unreachable) database
        assert_eq!(
            run(&mut s, a, "#movechar Nobody qeynos2").await,
            ["Character Nobody could not be found."]
        );
        assert_eq!(
            run(&mut s, a, "#movechar").await,
            ["Usage: #movechar [Character ID|Character Name] [Zone ID|Zone Short Name]"]
        );
    }

    /// The spell book, buff list and NPC speech commands on a 1 MiB thread, half a test thread's default (debug frames of the GM dispatch).
    #[test]
    fn book_buff_and_npc_commands_run_on_a_one_mib_stack() {
        std::thread::Builder::new()
            .stack_size(1024 * 1024)
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(async {
                        let (mut s, a, _) = gm();
                        for line in [
                            "#scribespell 1",
                            "#unscribespell 1",
                            "#unmemspells",
                            "#show buffs",
                            "#nukebuffs",
                            "#npcsay hi",
                            "#npcshout hi",
                            "#npcemote hi",
                            "#killallnpcs",
                            "#stun 5",
                        ] {
                            run(&mut s, a, line).await;
                        }
                    });
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
