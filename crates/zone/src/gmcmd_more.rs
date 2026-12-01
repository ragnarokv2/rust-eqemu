//! More GM commands (zone/gm_commands/*.cpp), on the dispatcher of gmcmd.rs and the helpers of
//! gmcmd_cmds.rs. Each command keeps the upstream usage text and answers.
//!
//! Under #set: gm_speed, flymode, aa_points, skill_all, skill_all_max, mana, endurance, language,
//! last_name, anon. Top level: givemoney, takeplatinum, removeitem, countitem, emptyinventory, save,
//! nukebuffs, npcsay, npcshout, npcemote, stun, attack, killallnpcs, loc.

use eq_rof2::ops::*;

use crate::Server;
use crate::gm_names::{FLYMODE_NAMES, LANGUAGE_NAMES, SKILL_NAMES};
use crate::gmcmd::{Sep, commify, to_bool, to_int};
use crate::gmcmd_cmds::Tgt;

/// EQ::skills::HIGHEST_SKILL
const HIGHEST_SKILL: usize = 77;
/// SPELL_UNKNOWN
const SPELL_UNKNOWN_U16: u16 = 0xFFFF;
/// MAX_SPECIALIZED_SKILL
const MAX_SPECIALIZED_SKILL: u32 = 50;

impl Server {
    /// The commands of this file. False = not one of them.
    pub(crate) async fn run_command_more(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_givemoney" => self.cmd_givemoney(id, sep),
            "command_takeplatinum" => self.cmd_takeplatinum(id, sep),
            "command_removeitem" => self.cmd_removeitem(id, sep).await,
            "command_countitem" => self.cmd_countitem(id, sep).await,
            "command_emptyinventory" => self.cmd_emptyinventory(id).await,
            "command_save" => self.cmd_save(id).await,
            "command_nukebuffs" => self.cmd_nukebuffs(id, sep),
            "command_npcsay" | "command_npcshout" | "command_npcemote" => {
                self.cmd_npc_speech(id, sep, func);
            }
            "command_stun" => self.cmd_stun(id, sep),
            "command_attack" => self.cmd_attack(id, sep),
            "command_killallnpcs" => self.cmd_killallnpcs(id, sep).await,
            "command_loc" => self.cmd_loc(id),
            _ => return false,
        }
        true
    }

    /// Strings::Money(platinum, gold, silver, copper) with thousands separators
    fn money_text(p: u64, g: u64, s: u64, c: u64) -> String {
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
    fn inventory_slots() -> Vec<i16> {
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
    fn count_item(&self, t: u16, item_id: u32) -> u32 {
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

    fn cmd_givemoney(&mut self, id: u16, sep: &Sep) {
        let usage = "Usage: #givemoney [Platinum] [Gold] [Silver] [Copper]";
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg_red(id, usage);
            return;
        }
        let t = self.client_target(id);
        let amount = |i: usize| {
            if sep.is_number(i) {
                to_int(&sep.a(i)).max(0) as u64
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

    fn cmd_takeplatinum(&mut self, id: u16, sep: &Sep) {
        let usage = "Usage: #takeplatinum [Platinum]";
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg_red(id, usage);
            return;
        }
        let t = self.client_target(id);
        let plat = to_int(&sep.a(1)).max(0) as u64;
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

    /// Client::RemoveItem(item_id, quantity)
    async fn remove_item_by_id(&mut self, t: u16, item_id: u32, quantity: u32) {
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
                    .map(|i| u32::from(i.charges.max(1) as u16))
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
        let Some(Tgt::Npc(n)) = self.gm_target(id) else {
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
        let Some(Tgt::Npc(n)) = self.gm_target(id) else {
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
        let targets: Vec<u16> = self
            .entity
            .npcs
            .values()
            .filter(|n| {
                (search.is_empty()
                    || String::from_utf8_lossy(&n.name)
                        .to_lowercase()
                        .contains(&search))
                    // IsAttackAllowed(caster): not the caller's own pets
                    && n.pet.as_ref().is_none_or(|p| p.owner != id)
            })
            .map(|n| n.id)
            .collect();
        let mut killed = 0;
        for n in targets {
            let hp = self.entity.npcs.get(&n).map_or(0, |n| n.current_hp);
            self.apply_spell_damage(id, n, hp + 1000, SPELL_UNKNOWN_U16, true)
                .await;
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
        match func {
            "SetGMSpeed" => self.set_gm_speed(id, sep).await,
            "SetFlymode" => self.set_flymode(id, sep).await,
            "SetAAPoints" => self.set_aa_points(id, sep),
            "SetSkillAll" => self.set_skill_all(id, sep).await,
            "SetSkillAllMax" => self.set_skill_all_max(id).await,
            "SetMana" => self.set_mana_cmd(id, sep, true),
            "SetEndurance" => self.set_mana_cmd(id, sep, false),
            "SetLanguage" => self.set_language(id, sep).await,
            "SetLastName" => self.set_last_name(id, sep).await,
            "SetAnon" => self.set_anon(id, sep).await,
            _ => return false,
        }
        true
    }

    /// The caller's client target, else the caller (the `GetTarget()->IsClient()` of the C++).
    fn client_target(&self, id: u16) -> u16 {
        match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        }
    }

    /// The caller's target of any kind, else the caller.
    fn any_target(&self, id: u16) -> Tgt {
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
        self.db.raw(&sql).await;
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
        self.db.raw(&sql).await;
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
    fn skill_caps_of(&self, t: u16, skill: usize) -> (bool, u32) {
        let Some(c) = self.entity.clients.get(&t) else {
            return (false, 0);
        };
        let max_level = self.rules.i("Character:MaxLevel") as u8;
        let can = self.combat_data.cap(c.class_, max_level, skill) > 0;
        (
            can,
            u32::from(self.combat_data.cap(c.class_, c.level, skill)),
        )
    }

    async fn set_skill_all(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set skill_all [Skill Level]");
            return;
        }
        let t = self.client_target(id);
        let level = to_int(&sep.a(2)).max(0) as u32;
        for (skill, name) in SKILL_NAMES {
            let skill = usize::from(*skill);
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
        // Client::MaxSkills: raised, never lowered; specializations top out at 50
        for (skill, _) in SKILL_NAMES {
            let skill = usize::from(*skill);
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
            if have < want && skill <= HIGHEST_SKILL {
                self.set_skill(t, skill, want as u16).await;
            }
        }
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(id, &format!("Maxed skills for {d}."));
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
        let Some(c) = self.entity.clients.get_mut(&t) else {
            return;
        };
        // Client::ChangeLastName: OP_GMLastName {name[64], gmname[64], lastname[64], unknown[4]} to all
        let (name, cid) = (c.name.clone(), c.character_id);
        c.lastname = last.clone().into_bytes();
        let mut b = Vec::new();
        for field in [name.as_slice(), name.as_slice(), last.as_bytes()] {
            let mut f = [0u8; 64];
            let n = field.len().min(63);
            f[..n].copy_from_slice(&field[..n]);
            b.extend(f);
        }
        b.extend([1, 1, 1, 1]);
        self.entity.queue_clients(None, false, OP_GMLastName, &b);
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
            // AppearanceType::Anonymous = 1
            self.send_appearance(id, 1, u32::from(flag), true);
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
                self.db.raw(&sql).await;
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
        s.combat_data.caps.insert((1, 65, 33), 200);
        s.combat_data.caps.insert((1, 30, 33), 120);
        s.combat_data.caps.insert((1, 65, 8), 0);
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
        assert!(
            s.entity.clients[&b]
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_GMLastName)
        );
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

    #[tokio::test]
    async fn money_commands_add_and_take_coin() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#givemoney").await,
            ["Usage: #givemoney [Platinum] [Gold] [Silver] [Copper]"]
        );
        let out = run(&mut s, a, "#givemoney 1 2 0 5").await;
        assert_eq!(out, ["Added 1 platinum, 2 gold, and 5 copper to yourself."]);
        let c = &s.entity.clients[&a];
        assert_eq!(
            ({ c.pp.platinum }, { c.pp.gold }, { c.pp.silver }, {
                c.pp.copper
            }),
            (1, 2, 0, 5)
        );
        target(&mut s, a, b);
        let out = run(&mut s, a, "#givemoney 1200").await;
        assert_eq!(out, ["Added 1,200 platinum to Other (2)."]);
        // the carried platinum is 1 + 2/10 = 1: two cannot be taken from the caller
        s.entity.clients.get_mut(&a).unwrap().combat.target = None;
        assert_eq!(
            run(&mut s, a, "#takeplatinum 2").await,
            ["Unable to subtract 2 platinum from yourself."]
        );
        assert_eq!(
            run(&mut s, a, "#takeplatinum 1").await,
            ["Subtracted 1 platinum from yourself."]
        );
        assert_eq!({ s.entity.clients[&a].pp.platinum }, 0);
        assert_eq!(
            run(&mut s, a, "#takeplatinum").await,
            ["Usage: #takeplatinum [Platinum]"]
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
        let out = run(&mut s, a, "#killallnpcs guard").await;
        assert_eq!(out, ["Killed 2 NPCs that matched 'guard'."]);
        let _ = m;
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
}
