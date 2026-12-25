//! Using items: client_packet.cpp `Handle_OP_ItemVerifyRequest` (right-click: clicky spells),
//! `Handle_OP_Consume` with `Client::Consume` (food and drink), `Handle_OP_ConfirmDelete`,
//! `Handle_OP_ReadBook` with `Client::ReadBook`, and the alcohol part of `Handle_OP_DeleteItem`.
//!
//! Always answered: OP_ItemVerifyReply goes out before any check, as upstream does, so the client
//! never waits for a reply. Spell scrolls and tomes are item_scroll.rs. Not ported: the player event logs. Charm (scaling) items are item_scripts.rs, the player quest events
//! (EVENT_ITEM_CLICK*_CLIENT) `quest_item_click`, EVENT_READ_ITEM `read_book`, and the cheat manager is told
//! of each request. A click casts through the same path as `#castspell`: the cast runs for the
//! spell's cast time, no mana, and a charge is used when it lands.

use eq_db_repos::tables::books::Books;
use eq_db_repos::tables::tradeskill_recipe::TradeskillRecipe;

use crate::db::ok;
use crate::inventory::chat_color;
use crate::inventory_profile::{invbag, invslot};
use crate::item_data::{ItemDataExt, item};
use eq_rof2::ops::*;

use crate::{Server, log};

const ITEM_TYPE_FOOD: u8 = 14;
const ITEM_TYPE_DRINK: u8 = 15;
const ITEM_TYPE_SPELL: u8 = 20;
const SKILL_ALCOHOL_TOLERANCE: usize = 66;
/// ItemEffectClick, ItemEffectExpendable, ItemEffectEquipClick, ItemEffectClick2
const CLICK_TYPES: [u8; 4] = [1, 3, 4, 5];
const ITEMS_INSUFFICIENT_LEVEL: u32 = 136;
const ITEM_OUT_OF_CHARGES: u32 = 182;
const SPELL_RECAST: u32 = 236;
/// "Your song ends."
const SONG_ENDS: u32 = 12687;
/// ST_Ring: a spell aimed with the targeting ring
const ST_RING: i32 = 45;
/// ST_Pet, ST_SummonedPet
const ST_PET: i32 = 14;
const ST_SUMMONED_PET: i32 = 38;
/// CastingSlot::MaxGems: the slots under it are the spell gems
const MAX_GEMS: u32 = 12;
const EATING_MESSAGE: u32 = 1091;
const DRINKING_MESSAGE: u32 = 1093;
/// the highest hunger or thirst value the client shows
const STAMINA_SHOWN: i32 = 6000;
const MAX_LANGUAGE: u8 = 100;
/// EQ::constants::SAY_LINK_BODY_SIZE for RoF2
const SAY_LINK_BODY_SIZE: usize = 56;

impl Server {
    /// `EntityList::MessageCloseString(sender, true, 50, 0, string_id, sender name, item name)`:
    /// everyone within 50 units except the sender.
    fn message_close_string_skip_sender(&mut self, id: u16, string_id: u32, item_name: &str) {
        let Some(from) = self.entity.clients.get(&id) else {
            return;
        };
        let (pos, name) = (from.position, from.name.clone());
        let args: [&[u8]; 2] = [&name, item_name.as_bytes()];
        for (cid, c) in self.entity.clients.iter_mut() {
            let (dx, dy, dz) = (
                c.position[0] - pos[0],
                c.position[1] - pos[1],
                c.position[2] - pos[2],
            );
            if *cid != id && dx * dx + dy * dy + dz * dz <= 50.0 * 50.0 {
                c.message_string_args(0, string_id, &args);
            }
        }
    }

    /// (Mob::SendSpellBarEnable)
    /// Client::SendSpellBarEnable
    ///
    /// The packet names the gem the spell is memorised in (`FindMemmedSpellBySpellID`, -1 for none): the
    /// client frees that gem's cast lock with it.
    pub(crate) fn send_spell_bar_enable(&mut self, id: u16, spell_id: i32) {
        let mem = self.entity.clients.get(&id).map(|c| c.pp.mem_spells);
        let gem = mem
            .and_then(|m| m.iter().position(|&g| i64::from(g) == i64::from(spell_id)))
            .map_or(-1, |g| g as i32);
        self.send_spell_mana(id, u16::try_from(spell_id).unwrap_or(0), gem, false);
    }

    /// The part of the click that casts: the item's (or an augment's) click effect.
    #[allow(clippy::too_many_arguments)]
    async fn item_click_cast(
        &mut self,
        id: u16,
        slot: i16,
        click: eq_rof2::structs::emu::ItemEffect_Struct,
        charges: i16,
        target: u16,
        cast_time: u32,
        (from_augment, song_swap): (bool, bool),
    ) {
        let (effect, level2) = ({ click.Effect }, click.Level2);
        if charges == 0 {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(chat_color::RED, ITEM_OUT_OF_CHARGES);
            }
            return;
        }
        let level = self.entity.clients.get(&id).map_or(0, |c| c.level);
        if level < level2 {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(chat_color::RED, ITEMS_INSUFFICIENT_LEVEL);
            }
            return;
        }
        let Some(entry) = u16::try_from(effect)
            .ok()
            .and_then(|e| self.spells.get(e).cloned())
        else {
            return;
        };
        // the recast timer of the item (or the augment) must have run out
        if let Some((recast_type, _, item_id, _)) = self.item_recast_info(id, slot, entry.id)
            && self.item_recast_active(id, recast_type, item_id)
        {
            if from_augment {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.message_string(chat_color::RED, SPELL_RECAST);
                }
            } else {
                // SetItemCooldown(item, use_saved_timer): the saved ready time goes into every copy of the item, which
                // is resent (a charm update), then the client greys the item out for the time left
                let now = crate::unix_now() as u32;
                let left = self.entity.clients.get(&id).map_or(0, |c| {
                    match c
                        .ptimers
                        .remaining(crate::ptimer::item_timer_id(recast_type, item_id), now)
                    {
                        u32::MAX => 0,
                        n => n,
                    }
                });
                self.rewrite_item_recast_stamps_of(
                    id,
                    item_id,
                    recast_type,
                    now.wrapping_add(left),
                );
                self.send_item_recast_timer(id, recast_type, item_id, 0, true);
            }
            self.send_spell_bar_enable(id, effect);
            return;
        }
        // EVENT_ITEM_CLICK_CAST: a script that returns non-zero stops the cast
        let inst = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.items.inv.get(slot))
            .cloned();
        if let Some(inst) = inst
            && self.quest_item_click(id, &inst, crate::quest::Event::ItemClickCast, slot)
        {
            self.send_spell_bar_enable(id, effect);
            return;
        }
        // the click breaks invisibility, unless the spell can be cast while invisible
        if !(entry.cast_not_standing || entry.sneak) {
            self.common_break_invisible(id);
        }
        // Mob::DoBardCastingFromItemClick: an item with a cast time ends the song that is being cast
        // ("Your song ends.", the cast and the pulsing song are dropped); an instant one leaves it
        if song_swap
            && cast_time != 0
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            let mut p = u32::from(id).to_le_bytes().to_vec();
            p.extend(SONG_ENDS.to_le_bytes());
            p.push(0);
            c.queue(eq_rof2::ops::OP_InterruptCast, p);
            c.casting.active = None;
            c.casting.song = None;
        }
        // the instant click lands beside the song's cast, which goes on after it (with the pulse it
        // starts: the C++ sets bardsong only when that cast finishes)
        let song_cast = if song_swap && cast_time == 0 {
            self.entity
                .clients
                .get_mut(&id)
                .map(|c| (c.casting.active.take(), c.casting.song.take()))
        } else {
            None
        };
        // client_packet.cpp:9653: only a bard goes through DoBardCastingFromItemClick, the rest call CastSpell
        let bard_path = self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.class_ == crate::bard::BARD);
        self.cast_item_slot(id, target, &entry, slot, cast_time, bard_path)
            .await;
        if let Some((Some(cast), pulse)) = song_cast
            && let Some(c) = self.entity.clients.get_mut(&id)
            && c.casting.active.is_none()
        {
            c.casting.active = Some(cast);
            c.casting.song = pulse;
        }
    }

    /// (recast type, delay in seconds, item id, from an augment) of what a click on the item in
    /// `slot` uses: the item's own recast, else the augment whose click effect is `spell_id`.
    fn item_recast_info(&self, id: u16, slot: i16, spell_id: u16) -> Option<(i32, u32, u32, bool)> {
        let inst = self.entity.clients.get(&id)?.items.inv.get(slot)?;
        if inst.item.RecastDelay > 0 {
            return Some((
                inst.item.RecastType,
                inst.item.RecastDelay,
                inst.item.ID,
                false,
            ));
        }
        (0..6u8)
            .filter_map(|r| inst.augment(r))
            .find(|a| a.item.Click.Effect == i32::from(spell_id))
            .filter(|a| a.item.RecastDelay > 0)
            .map(|a| (a.item.RecastType, a.item.RecastDelay, a.item.ID, true))
    }

    /// Client::HasItemRecastTimer
    /// HasItemRecastTimer's timer test
    fn item_recast_active(&mut self, id: u16, recast_type: i32, item_id: u32) -> bool {
        let now = crate::unix_now() as u32;
        let ty = crate::ptimer::item_timer_id(recast_type, item_id);
        self.entity
            .clients
            .get_mut(&id)
            .is_some_and(|c| !c.ptimers.expired(ty, false, now))
    }

    /// Client::SendItemRecastTimer: OP_ItemRecastDelay {seconds, type, ignore_casting_requirement}
    /// (nothing for an unlinked item); `delay` 0 sends the time left on the timer.
    pub(crate) fn send_item_recast_timer(
        &mut self,
        id: u16,
        recast_type: i32,
        item_id: u32,
        delay: u32,
        ignore_casting_requirement: bool,
    ) {
        if recast_type == -1 {
            return;
        }
        let now = crate::unix_now() as u32;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let delay = if delay == 0 {
            let left = c
                .ptimers
                .remaining(crate::ptimer::item_timer_id(recast_type, item_id), now);
            if left == u32::MAX { 0 } else { left }
        } else {
            delay
        };
        if delay == 0 {
            return;
        }
        let mut p = delay.to_le_bytes().to_vec();
        p.extend((recast_type as u32).to_le_bytes());
        // ItemRecastDelay_Struct is packed: 9 bytes
        p.push(u8::from(ignore_casting_requirement));
        c.queue(OP_ItemRecastDelay, p);
    }

    /// Client::SetItemRecastTimer(spell_id, inventory_slot): a click that landed starts the item's
    /// (or its augment's) recast timer, saves its ready time and tells the client.
    pub(crate) async fn set_item_recast_timer(&mut self, id: u16, spell_id: u16, slot: i16) {
        let Some((recast_type, delay, item_id, from_augment)) =
            self.item_recast_info(id, slot, spell_id)
        else {
            return;
        };
        let now = crate::unix_now() as u32;
        let ty = crate::ptimer::item_timer_id(recast_type, item_id);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.ptimers.start(ty, delay, now);
        let cid = c.character_id;
        // Database::UpdateItemRecast(character, recast type (or the item id), ready time)
        let key = if recast_type == -1 {
            item_id
        } else {
            recast_type as u32
        };
        let sql = format!(
            "REPLACE INTO `{}` (`id`, `recast_type`, `timestamp`) VALUES ({cid}, {key}, {})",
            self.db.t("character_item_recast"),
            now + delay
        );
        self.queue_sql(cid, sql).await;
        if !from_augment {
            self.send_item_recast_timer(id, recast_type, item_id, delay, false);
        }
    }

    /// Handle_OP_ItemVerifyRequest
    pub async fn handle_item_verify_request(&mut self, id: u16, d: &[u8]) {
        if d.len() == 8 {
            let slot = i32::from_le_bytes([d[0], d[1], d[2], d[3]]);
            let target = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
            if let Some(c) = self.cl(id) {
                c.cheat.process_item_verify_request(slot, target);
            }
        }
        if self.client_ai_controlled(id) {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(13, crate::client_fear::NOT_IN_CONTROL);
            }
            return;
        }
        if d.len() != 8 {
            log!(
                Error,
                "OP size error: OP_ItemVerifyRequest expected:[8] got:[{}]",
                d.len()
            );
            return;
        }
        let slot_id = i32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let target = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        // ItemVerifyReply_Struct {slot, spell, target}: the spell stays 0
        let mut reply = slot_id.to_le_bytes().to_vec();
        reply.extend(0u32.to_le_bytes());
        reply.extend(target.to_le_bytes());
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.queue(OP_ItemVerifyReply, reply);
        if slot_id < 0 {
            log!(
                Debug,
                "Unknown slot being used by [{}] slot being used is [{slot_id}]",
                String::from_utf8_lossy(&c.name)
            );
            return;
        }
        let Some(slot) = i16::try_from(slot_id).ok() else {
            return;
        };
        let Some(inst) = c.items.inv.get(slot).cloned() else {
            c.message(
                chat_color::RED,
                &format!("Error: item not found in inventory slot #{slot_id}"),
            );
            self.delete_item_in_inventory(id, slot, 0, true, true).await;
            return;
        };
        let spell_id = inst.item.Click.Effect;
        // a bard clicks an item while a song from a gem is being cast: the click takes the song's place
        let mut song_swap = false;
        if spell_id > 0 {
            let entry = u16::try_from(spell_id)
                .ok()
                .and_then(|s| self.spells.get(s).cloned());
            let can_combat = self.zone.as_ref().is_some_and(|z| z.can_combat);
            let discipline = entry
                .as_ref()
                .is_some_and(|e| self.rules.f().is_discipline(e.id, &e.formula));
            let c = self.entity.clients.get_mut(&id).unwrap();
            // the invalid spell; stunned, feared, mezzed or under a divine aura; a targeting ring;
            // silenced (a spell) or with amnesia (a discipline); a scaling item (a charm) without a value
            if entry.as_ref().is_none_or(|e| {
                e.formula.target_type == ST_RING || (e.formula.detrimental && !can_combat)
            }) || c.combat.stun.active()
                || c.buffs.feared
                || c.buffs.mezzed
                || c.buffs.divine_aura
                || (c.buffs.silenced && !discipline)
                || (c.buffs.amnesiac && discipline)
                || (inst.scaling && inst.exp == 0)
            {
                self.send_spell_bar_enable(id, spell_id);
                return;
            }
            if c.casting.is_casting() {
                song_swap = c.class_ == crate::bard::BARD
                    && c.casting.active.as_ref().is_some_and(|a| a.slot < MAX_GEMS);
                if !song_swap {
                    self.send_spell_bar_enable(id, spell_id);
                    return;
                }
            }
        }
        let c = &self.entity.clients[&id];
        // EQ::InventoryProfile::SupportsClickCasting, EQ::InventoryProfile::SupportsPotionBeltCasting
        let supported = (invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END).contains(&slot)
            || (invslot::GENERAL_BEGIN..=invslot::GENERAL_END).contains(&slot)
            || (invbag::GENERAL_BAGS_BEGIN..=invbag::GENERAL_BAGS_END).contains(&slot);
        if !supported {
            let name = String::from_utf8_lossy(&c.name).into_owned();
            log!(
                Debug,
                "invalid slot [{slot_id}] for an item click by [{name}]"
            );
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(
                    chat_color::RED,
                    &format!("Error: Invalid inventory slot for using effects (inventory slot #{slot_id})"),
                );
            }
            return;
        }
        // an augment with a click effect takes the item's place
        let aug = (0..6u8).find_map(|r| {
            inst.augment(r).filter(|a| {
                let t = a.item.Click.Type;
                CLICK_TYPES.contains(&t)
            })
        });
        let spell_id = aug.map_or(spell_id, |a| a.item.Click.Effect);
        // EVENT_ITEM_CLICK (the item's script; its return value is not used)
        self.quest_item_click(id, &inst, crate::quest::Event::ItemClick, slot);
        let item_type = inst.item.ItemType;
        if spell_id <= 0
            && !matches!(
                item_type,
                ITEM_TYPE_FOOD | ITEM_TYPE_DRINK | item::ITEM_TYPE_ALCOHOL | ITEM_TYPE_SPELL
            )
        {
            log!(Debug, "Item with no effect right clicked");
            return;
        }
        if !inst.is_class_common() {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(
                    chat_color::RED,
                    &format!("Error: item not found in inventory slot #{slot_id}"),
                );
            }
            return;
        }
        let mut target = u16::try_from(target).unwrap_or(0);
        // modern clients need no pet targeted for an item whose spell is ST_Pet or ST_SummonedPet: it goes to
        // the clicker's pet (the item's own click effect, as the C++ reads it)
        if u16::try_from(inst.item.Click.Effect)
            .ok()
            .and_then(|s| self.spells.get(s))
            .is_some_and(|e| matches!(e.formula.target_type, ST_PET | ST_SUMMONED_PET))
        {
            target = self.pet_of(id).unwrap_or(0);
        }
        // CastSpell's check of an item click (the item's or one of its augments'): Mob::CheckItemRaceClassDietyRestrictionsOnCast
        if item_type != ITEM_TYPE_SPELL && !self.item_cast_allowed(id, slot, &inst.item) {
            return;
        }
        if item_type == ITEM_TYPE_SPELL {
            // tomes and skill books (TrainDiscipline) and scribing a scroll from a click (MemorizeSpellFromItem)
            self.click_spell_item(id, slot, inst.item.ID).await;
        } else if inst.item.Click.Effect > 0 && CLICK_TYPES.contains(&inst.item.Click.Type) {
            self.item_click_cast(
                id,
                slot,
                inst.item.Click,
                inst.charges,
                target,
                inst.item.CastTime,
                (false, song_swap),
            )
            .await;
        } else if let Some(a) = aug {
            self.item_click_cast(
                id,
                slot,
                a.item.Click,
                a.charges,
                target,
                a.item.CastTime,
                (true, song_swap),
            )
            .await;
        } else {
            log!(
                Debug,
                "Error: unknown item->Click.Type ([{}])",
                inst.item.Click.Type
            );
        }
    }

    /// `Mob::CheckItemRaceClassDietyRestrictionsOnCast`: an equip-click or Click2 effect of an item the class cannot
    /// use, or an equip-click effect of an item that is not worn, does not go off (RoF2 messages)
    fn item_cast_allowed(&mut self, id: u16, slot: i16, item: &crate::item_data::ItemData) -> bool {
        const EQUIP_CLICK: u8 = 4;
        const CLICK2: u8 = 5;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return false;
        };
        let bit = crate::item_scroll::class_bit(c.class_.max(1));
        let click_type = item.Click.Type;
        if item.Classes != 65535 && item.Classes & bit == 0 {
            if click_type == EQUIP_CLICK {
                // Chat::Red, MUST_EQUIP_ITEM
                c.message_string(13, 179);
                return false;
            }
            if click_type == CLICK2 {
                // Chat::Yellow (line 181 of eqstr_us.txt changed in RoF and later)
                c.message(15, "Your race, class, or deity cannot use this item.");
                return false;
            }
        }
        if click_type == EQUIP_CLICK && slot > crate::inventory_profile::invslot::EQUIPMENT_END {
            c.message_string(13, 179);
            return false;
        }
        true
    }

    /// Handle_OP_ConfirmDelete: nothing.
    pub fn handle_confirm_delete(&mut self, _id: u16, _d: &[u8]) {}

    fn send_stamina(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let shown = |v: i32| (if v > STAMINA_SHOWN { STAMINA_SHOWN } else { v }) as u32;
        let mut p = shown(c.pp.hunger_level).to_le_bytes().to_vec();
        p.extend(shown(c.pp.thirst_level).to_le_bytes());
        c.queue(OP_Stamina, p);
    }

    /// Handle_OP_Consume (Consume_Struct {slot, auto_consumed, unknown, type, unknown})
    pub async fn handle_consume(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            log!(
                Error,
                "OP size error: OP_Consume expected:[16] got:[{}]",
                d.len()
            );
            return;
        }
        let Ok(slot) = i16::try_from(u32::from_le_bytes([d[0], d[1], d[2], d[3]])) else {
            log!(Error, "Consuming from a slot out of range");
            return;
        };
        let auto = u32::from_le_bytes([d[4], d[5], d[6], d[7]]) == 0xFFFF_FFFF;
        let ty = d[12];
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let full = match ty {
            1 => c.pp.hunger_level > STAMINA_SHOWN,
            2 => c.pp.thirst_level > STAMINA_SHOWN,
            _ => false,
        };
        if full {
            self.send_stamina(id);
            return;
        }
        let Some(inst) = c.items.inv.get(slot) else {
            log!(Error, "Consuming from empty slot [{slot}]");
            return;
        };
        // food for the hunger, drink for the thirst (upstream trusts the packet: a sword is eaten too)
        if (ty == 1 && inst.item.ItemType != ITEM_TYPE_FOOD)
            || (ty == 2 && inst.item.ItemType != ITEM_TYPE_DRINK)
        {
            log!(
                Error,
                "OP_Consume of a slot whose item is not food or drink"
            );
            return;
        }
        let (name, cast_time) = (inst.item.name(), { inst.item.CastTime_ });
        match ty {
            1 | 2 => {
                self.consume(id, &name, cast_time, ty == 1, slot, auto)
                    .await
            }
            _ => {
                log!(Error, "OP_Consume: unknown type, type:[{ty}]");
                return;
            }
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.pp.hunger_level = c.pp.hunger_level.min(50000);
            c.pp.thirst_level = c.pp.thirst_level.min(50000);
        }
        self.send_stamina(id);
    }

    /// Client::Consume (food or drink)
    async fn consume(
        &mut self,
        id: u16,
        name: &str,
        cast_time: i32,
        food: bool,
        slot: i16,
        auto: bool,
    ) {
        let mut increase = cast_time.wrapping_mul(100);
        if !auto {
            // force feeding is half as effective
            increase /= 2;
        }
        if increase < 0 {
            return;
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            if food {
                c.pp.hunger_level = c.pp.hunger_level.wrapping_add(increase);
            } else {
                c.pp.thirst_level = c.pp.thirst_level.wrapping_add(increase);
            }
        }
        self.delete_item_in_inventory(id, slot, 1, false, true)
            .await;
        if !auto {
            // no message if the client consumed for us
            let msg = if food {
                EATING_MESSAGE
            } else {
                DRINKING_MESSAGE
            };
            self.message_close_string_skip_sender(id, msg, name);
        }
    }

    /// The alcohol part of Handle_OP_DeleteItem: the drinking message, the alcohol tolerance
    /// skill-up and the intoxication it adds (RoF2 is past SoD).
    pub fn drink_alcohol(&mut self, id: u16, name: &str) {
        self.message_close_string_skip_sender(id, DRINKING_MESSAGE, name);
        self.check_increase_skill(id, SKILL_ALCOHOL_TOLERANCE, None, 25);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let tolerance = i32::from(c.skill_value(SKILL_ALCOHOL_TOLERANCE, &self.rules) as i16);
        // int16 IntoxicationIncrease = (270 - tol) * 0.111111108 + 10: the sum is truncated once
        let mut increase = (((270 - tolerance) as f64 * 0.111_111_108) + 10.0) as i16;
        if increase < 0 {
            increase = 1;
        }
        // SetIntoxication clamps to 0..200
        c.pp.intoxication = (c.pp.intoxication as i32 + i32::from(increase)).clamp(0, 200) as u32;
    }

    /// Handle_OP_ReadBook
    pub async fn handle_read_book(&mut self, id: u16, d: &[u8]) {
        if d.len() != 28 {
            log!(
                Error,
                "Wrong size: OP_ReadBook, size=[{}], expected [28]",
                d.len()
            );
            return;
        }
        let (window, mut ty) = (d[0], d[1]);
        let invslot = i16::from_le_bytes([d[2], d[3]]);
        let target_id = i32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        let file: String = d[8..28]
            .iter()
            .take_while(|b| **b != 0)
            .map(|b| *b as char)
            .collect();
        self.read_book(id, window, &mut ty, invslot, target_id, &file)
            .await;
        // SoF and later: the end of the book window
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(OP_FinishWindow, vec![]);
        }
    }

    /// Client::ReadBook
    async fn read_book(
        &mut self,
        id: u16,
        window: u8,
        ty: &mut u8,
        invslot: i16,
        target_id: i32,
        file: &str,
    ) {
        if file.is_empty() {
            return;
        }
        let db = self.db.clone();
        let w = format!("`name` = '{}'", eq_db_repos::escape(file));
        let books: Vec<Books> = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Books>().get_where(&mut c, &w).await
            }
            .await,
            "GetBook",
        );
        let Some(book) = books.into_iter().next() else {
            return;
        };
        let mut text = eq_db_repos::latin1_encode(&book.txtfile);
        if text.is_empty() {
            return;
        }
        let mut can_scribe = 0u8;
        let item_id = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.items.inv.get(invslot))
            .map(|i| (i.item.ID, i.item.Book));
        if invslot <= invbag::GENERAL_BAGS_END
            && let Some((item_id, book_type)) = item_id
        {
            let w = format!("learned_by_item_id = {item_id} LIMIT 1");
            let recipes: Vec<TradeskillRecipe> = ok(
                async {
                    let mut c = db.conn().await?;
                    db.repo::<TradeskillRecipe>().get_where(&mut c, &w).await
                }
                .await,
                "ReadBook recipe",
            );
            *ty = book_type;
            can_scribe = u8::from(!recipes.is_empty());
        }
        // a language the character does not know well garbles the text
        if (0..28).contains(&book.language) {
            let known = self
                .entity
                .clients
                .get(&id)
                .map_or(MAX_LANGUAGE, |c| c.pp.languages[book.language as usize]);
            if known < MAX_LANGUAGE {
                self.garble_message(&mut text, MAX_LANGUAGE - known);
            }
        }
        // EVENT_READ_ITEM for books and scrolls (not the item info window)
        if *ty != 2
            && self
                .quests
                .as_ref()
                .is_some_and(|q| q.event_mentioned("read_item"))
        {
            let inst = self
                .entity
                .clients
                .get(&id)
                .and_then(|c| c.items.inv.get(invslot))
                .map(crate::item_scripts::item_info);
            let data = format!(
                "{}\u{1}0 {can_scribe} {invslot} {target_id} {}\u{1}{}",
                book.txtfile,
                *ty,
                String::from_utf8_lossy(&text)
            );
            let item_id = inst.as_ref().map_or(0, |i| i.id);
            self.quest_event_player_ex(
                crate::quest::Event::ReadItem,
                id,
                &data,
                item_id,
                inst,
                None,
            );
        }
        // BookText_Struct {window, type, invslot, target_id, can_cast, can_scribe, booktext[1]}
        let mut p = vec![window, *ty];
        p.extend(invslot.to_le_bytes());
        p.extend(target_id.to_le_bytes());
        p.extend([0, can_scribe]);
        p.extend(text);
        p.push(0);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(OP_ReadBook, p);
        }
    }

    /// Client::GarbleMessage: letters change with `variance` percent chance (text links are kept).
    pub(crate) fn garble_message(&mut self, message: &mut [u8], variance: u8) {
        const ALPHA: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
        const DELIMITER: u8 = 0x12;
        if matches!(
            message.first(),
            Some(&(b'#' | crate::bot::commands::BOT_COMMAND_CHAR))
        ) {
            return;
        }
        let Some(z) = self.zone.as_mut() else { return };
        let mut delimiters = 0;
        let mut i = 0;
        while i < message.len() && message[i] != 0 {
            if message[i] == DELIMITER {
                if delimiters & 1 == 0 {
                    i += SAY_LINK_BODY_SIZE;
                }
                delimiters += 1;
                i += 1;
                continue;
            }
            let chance = z.spawns.random.int(0, 115) as u8;
            if message[i].is_ascii_alphabetic() && chance <= variance {
                message[i] = ALPHA[z.spawns.random.int(0, 51) as usize];
            }
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item_instance::ItemInstance;
    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_rof2::structs::emu::ItemData;
    use std::sync::Arc;

    fn fixture() -> (Server, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        // a combat zone (the zone restrictions of a cast)
        s.zone.as_mut().unwrap().can_combat = true;
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        c.level = 10;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn put(s: &mut Server, id: u16, slot: i16, f: impl FnOnce(&mut ItemData), charges: i16) {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = 77;
        d.Slots = 0xfff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        d.MaxCharges = charges;
        f(&mut d);
        let mut inst = ItemInstance::create_base(Arc::new(d), charges, &mut s.items.serials);
        inst.charges = charges;
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .put_item(slot, inst);
    }

    fn out(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let (hit, rest): (Vec<_>, Vec<_>) = c.outbox.drain(..).partition(|(o, _)| *o == op);
        c.outbox.extend(rest);
        hit.into_iter().map(|(_, b)| b).collect()
    }

    fn request(slot: i32, target: u32) -> Vec<u8> {
        let mut b = slot.to_le_bytes().to_vec();
        b.extend(target.to_le_bytes());
        b
    }

    fn reply(slot: i32, target: u32) -> Vec<u8> {
        let mut b = slot.to_le_bytes().to_vec();
        b.extend(0u32.to_le_bytes());
        b.extend(target.to_le_bytes());
        b
    }

    fn spell(id: u16) -> crate::spell_data::SpellData {
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), id);
        sp.formula.effect_id = [254; 12];
        sp.formula.cast_time = 1000;
        sp.formula.detrimental = false;
        sp
    }

    #[tokio::test]
    async fn an_item_verify_request_is_always_answered() {
        let (mut s, id) = fixture();
        // an empty slot, a bad slot, an item without an effect, a bad size
        s.handle_item_verify_request(id, &request(25, 9)).await;
        s.handle_item_verify_request(id, &request(-1, 3)).await;
        put(&mut s, id, 24, |_| {}, 0);
        s.handle_item_verify_request(id, &request(24, 5)).await;
        assert_eq!(
            out(&mut s, id, OP_ItemVerifyReply),
            vec![reply(25, 9), reply(-1, 3), reply(24, 5)]
        );
        s.handle_item_verify_request(id, &[0; 3]).await;
        assert!(out(&mut s, id, OP_ItemVerifyReply).is_empty());
    }

    /// `Mob::CheckItemRaceClassDietyRestrictionsOnCast`: an equip-click effect of an item in a bag slot, or a
    /// Click2 effect of an item the class cannot use, does not cast; a worn equip-click item does. Before, any
    /// click cast.
    #[tokio::test]
    async fn an_equip_click_needs_the_item_worn_and_a_click2_the_class() {
        let (mut s, id) = fixture();
        s.spells.insert_for_test(spell(900));
        s.spells.records = 901;
        let clicky = |kind: u8, classes: u32| {
            move |d: &mut ItemData| {
                d.Click.Effect = 900;
                d.Click.Type = kind;
                d.CastTime = 1000;
                d.Classes = classes;
            }
        };
        let casting = |s: &Server| s.entity.clients[&id].casting.is_casting();
        put(&mut s, id, 24, clicky(4, 65535), 3);
        s.handle_item_verify_request(id, &request(24, u32::from(id)))
            .await;
        assert!(!casting(&s));
        put(&mut s, id, 24, clicky(5, 0), 3);
        s.handle_item_verify_request(id, &request(24, u32::from(id)))
            .await;
        assert!(!casting(&s));
        put(&mut s, id, 2, clicky(4, 65535), 3);
        s.handle_item_verify_request(id, &request(2, u32::from(id)))
            .await;
        assert!(casting(&s));
    }

    #[tokio::test]
    async fn clicking_an_item_casts_its_spell_and_refuses_when_it_cannot() {
        let (mut s, id) = fixture();
        s.spells.insert_for_test(spell(900));
        s.spells.records = 901;
        let clicky = |d: &mut ItemData| {
            d.Click.Effect = 900;
            d.Click.Type = 1;
            d.Click.Level2 = 5;
            d.CastTime = 1000;
        };
        // out of charges: no cast
        put(&mut s, id, 24, clicky, 0);
        s.handle_item_verify_request(id, &request(24, 0)).await;
        assert_eq!(out(&mut s, id, OP_ItemVerifyReply).len(), 1);
        assert!(!s.entity.clients[&id].casting.is_casting());
        // too low a level
        put(
            &mut s,
            id,
            24,
            |d| {
                clicky(d);
                d.Click.Level2 = 60;
            },
            3,
        );
        s.handle_item_verify_request(id, &request(24, 0)).await;
        assert!(!s.entity.clients[&id].casting.is_casting());
        // a click effect with no spell: the spell bar is enabled again
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        put(
            &mut s,
            id,
            24,
            |d| {
                clicky(d);
                d.Click.Effect = 5000;
            },
            3,
        );
        s.handle_item_verify_request(id, &request(24, 0)).await;
        assert_eq!(out(&mut s, id, OP_ManaChange).len(), 1);
        // a good click starts the cast
        put(&mut s, id, 24, clicky, 3);
        s.handle_item_verify_request(id, &request(24, u32::from(id)))
            .await;
        assert!(s.entity.clients[&id].casting.is_casting());
        assert_eq!(out(&mut s, id, OP_BeginCast).len(), 1);
        // a click while casting is refused (and answered)
        s.handle_item_verify_request(id, &request(24, 0)).await;
        assert_eq!(
            out(&mut s, id, OP_ItemVerifyReply).last(),
            Some(&reply(24, 0))
        );
        assert_eq!(out(&mut s, id, OP_ManaChange).len(), 1);
    }

    /// A bard who is casting a song from a gem clicks an item: one with a cast time ends the song
    /// ("Your song ends.") and is cast in its place, an instant one lands beside the song. Another class
    /// is refused while it casts (Handle_OP_ItemVerifyRequest, Mob::DoBardCastingFromItemClick).
    #[tokio::test]
    async fn a_bard_clicks_an_item_while_a_song_is_being_cast() {
        let song_cast = |s: &mut Server, id: u16| {
            let song = Arc::new(spell(950));
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.casting.active = Some(crate::spells::Cast::npc(song.clone(), id, 3000, 0, 0));
            c.casting.song = Some(pulse(song, id));
        };
        let casting = |s: &Server, id: u16| {
            s.entity.clients[&id]
                .casting
                .active
                .as_ref()
                .map(|a| a.spell.id)
        };
        for (class, cast_time, expect, song_ends) in [
            (crate::bard::BARD, 1000, Some(900), 1),
            (crate::bard::BARD, 0, Some(950), 0),
            (1, 1000, Some(950), 0),
        ] {
            let (mut s, id) = fixture();
            s.spells.insert_for_test(spell(900));
            s.spells.records = 951;
            s.entity.clients.get_mut(&id).unwrap().class_ = class;
            put(
                &mut s,
                id,
                24,
                |d| {
                    d.Click.Effect = 900;
                    d.Click.Type = 1;
                    d.CastTime = cast_time;
                },
                3,
            );
            song_cast(&mut s, id);
            s.handle_item_verify_request(id, &request(24, u32::from(id)))
                .await;
            assert_eq!(casting(&s, id), expect, "class {class}, {cast_time} ms");
            let ends = out(&mut s, id, OP_InterruptCast)
                .iter()
                .filter(|p| p[4..8] == SONG_ENDS.to_le_bytes())
                .count();
            assert_eq!(ends, song_ends, "class {class}, {cast_time} ms");
            // the pulse of the song being cast goes on unless the click took the song's place
            assert_eq!(
                s.entity.clients[&id].casting.song.is_some(),
                song_ends == 0,
                "class {class}, {cast_time} ms"
            );
            // the bard's click was cast (OP_BeginCast), the other class's was not; a bard's instant click calls SpellFinished
            // directly (spells.cpp:7305-7308) and begins nothing
            let begun = out(&mut s, id, OP_BeginCast).len();
            assert_eq!(
                begun,
                usize::from(class == crate::bard::BARD && cast_time != 0)
            );
        }
    }

    fn pulse(spell: Arc<crate::spell_data::SpellData>, target: u16) -> crate::bard::Song {
        crate::bard::Song {
            spell,
            slot: 0,
            target,
            timer: crate::timer::Timer::new(6000),
        }
    }

    /// A bard whose song pulses clicks an item: the song stops pulsing (Mob::CastSpell's
    /// ZeroBardPulseVars for `CastingSlot::Item`). Before, the song went on pulsing.
    #[tokio::test]
    async fn an_item_click_stops_the_pulsing_song() {
        let (mut s, id) = fixture();
        s.spells.insert_for_test(spell(900));
        s.spells.records = 951;
        s.entity.clients.get_mut(&id).unwrap().class_ = crate::bard::BARD;
        put(
            &mut s,
            id,
            24,
            |d| {
                d.Click.Effect = 900;
                d.Click.Type = 1;
                d.CastTime = 0;
            },
            3,
        );
        s.entity.clients.get_mut(&id).unwrap().casting.song = Some(pulse(Arc::new(spell(950)), id));
        s.handle_item_verify_request(id, &request(24, u32::from(id)))
            .await;
        assert!(s.entity.clients[&id].casting.song.is_none());
    }

    /// A click of an item whose spell targets a pet casts it on the clicker's pet, whatever the client
    /// targeted (Handle_OP_ItemVerifyRequest). Before, it went to the clicked target.
    #[tokio::test]
    async fn a_pet_spell_click_goes_to_the_pet() {
        let (mut s, id) = fixture();
        let mut sp = spell(900);
        sp.formula.target_type = ST_PET;
        s.spells.insert_for_test(sp);
        s.spells.records = 901;
        let mut n = crate::npc::Npc::new(
            Arc::new(crate::npc_types::NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [1.0; 4],
            None,
        );
        n.pet = Some(crate::pets::PetState::new(id, b"Owner".to_vec(), 0, 0, 0));
        let pet = s.add_npc(n);
        put(
            &mut s,
            id,
            24,
            |d| {
                d.Click.Effect = 900;
                d.Click.Type = 1;
                d.CastTime = 1000;
            },
            3,
        );
        s.handle_item_verify_request(id, &request(24, u32::from(id)))
            .await;
        let c = &s.entity.clients[&id];
        assert_eq!(c.casting.active.as_ref().and_then(|a| a.target), Some(pet));
    }

    /// A click is refused while the player is feared, silenced (a spell) or under a divine aura.
    #[tokio::test]
    async fn a_feared_silenced_or_invulnerable_player_cannot_click() {
        for state in 0..4 {
            let (mut s, id) = fixture();
            s.spells.insert_for_test(spell(900));
            s.spells.records = 901;
            put(
                &mut s,
                id,
                24,
                |d| {
                    d.Click.Effect = 900;
                    d.Click.Type = 1;
                    d.CastTime = 1000;
                },
                3,
            );
            let c = s.entity.clients.get_mut(&id).unwrap();
            match state {
                0 => c.buffs.feared = true,
                1 => c.buffs.silenced = true,
                2 => c.buffs.divine_aura = true,
                _ => {}
            }
            s.handle_item_verify_request(id, &request(24, u32::from(id)))
                .await;
            assert_eq!(
                s.entity.clients[&id].casting.is_casting(),
                state == 3,
                "state {state}"
            );
        }
    }

    /// An instant click lands at once, hides come out of hiding, and the item's recast timer
    /// refuses the next click until it runs out.
    #[tokio::test]
    async fn an_item_click_starts_its_recast_timer_and_breaks_hiding() {
        let (mut s, id) = fixture();
        s.spells.insert_for_test(spell(900));
        s.spells.records = 901;
        put(
            &mut s,
            id,
            24,
            |d| {
                d.Click.Effect = 900;
                d.Click.Type = 1;
                d.Click.Level2 = 1;
                d.CastTime = 0;
                d.RecastDelay = 60;
                d.RecastType = 5;
            },
            -1,
        );
        s.entity.clients.get_mut(&id).unwrap().combat.hidden = true;
        s.handle_item_verify_request(id, &request(24, u32::from(id)))
            .await;
        assert!(
            !s.entity.clients[&id].combat.hidden,
            "the click breaks hiding"
        );
        assert!(
            !s.entity.clients[&id].casting.is_casting(),
            "an instant click is done"
        );
        let now = crate::unix_now() as u32;
        assert!(
            !s.entity
                .clients
                .get_mut(&id)
                .unwrap()
                .ptimers
                .expired(105, false, now)
        );
        let sent = out(&mut s, id, OP_ItemRecastDelay);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].len(), 9, "ItemRecastDelay_Struct is packed");
        assert_eq!(&sent[0][0..4], &60u32.to_le_bytes());
        assert_eq!(&sent[0][4..8], &5u32.to_le_bytes());
        // the second click is refused: no cast, the spell bar is enabled, the client is told the time left
        out(&mut s, id, OP_BeginCast);
        out(&mut s, id, OP_ManaChange);
        s.handle_item_verify_request(id, &request(24, u32::from(id)))
            .await;
        assert!(out(&mut s, id, OP_BeginCast).is_empty());
        assert_eq!(out(&mut s, id, OP_ManaChange).len(), 1);
        // SetItemCooldown: the item is sent again (a charm update, 0x6E) and the time left is 9 bytes (packed struct)
        let packets = out(&mut s, id, eq_rof2::ops::OP_ItemPacket);
        assert!(
            packets.iter().any(|b| b[..4] == 0x6Eu32.to_le_bytes()),
            "the item is resent"
        );
        let delays = out(&mut s, id, OP_ItemRecastDelay);
        assert_eq!(delays.len(), 1);
        assert_eq!(delays[0].len(), 9);
        // the timer id of an item without a shared recast type is per item
        assert_eq!(crate::ptimer::item_timer_id(-1, 77), 65536 - 77);
        assert_eq!(crate::ptimer::item_timer_id(5, 77), 105);
    }

    /// A click on an item without a shared recast type: the save writes its timer with the
    /// character's others (one transaction) and the next zone-in has all of them.
    #[tokio::test]
    async fn an_unlinked_item_recast_is_saved_with_the_other_timers() {
        let (mut s, id) = fixture();
        s.spells.insert_for_test(spell(900));
        s.spells.records = 901;
        put(
            &mut s,
            id,
            24,
            |d| {
                d.Click.Effect = 900;
                d.Click.Type = 1;
                d.CastTime = 0;
                d.RecastDelay = 600;
                d.RecastType = -1;
            },
            -1,
        );
        s.handle_item_verify_request(id, &request(24, u32::from(id)))
            .await;
        let mut p = s.entity.clients[&id].ptimers.clone();
        let ty = crate::ptimer::item_timer_id(-1, 77);
        assert!(p.has(ty), "the click started the item's timer");
        let now = crate::unix_now() as u32;
        // a discipline and an AA
        let all = [ty, 14, crate::ptimer::AA_START];
        for other in &all[1..] {
            p.start(*other, 600, now);
        }
        crate::itest::with_scratch(&[("timers", "")], |db| async move {
            p.store(&db, 1, now).await;
            let back = crate::ptimer::PTimers::load(&db, 1, now).await;
            assert_eq!(all.map(|t| back.has(t)), [true; 3], "{all:?}");
        })
        .await;
    }

    #[tokio::test]
    async fn eating_and_drinking_fill_the_stomach_and_the_client_is_told() {
        let (mut s, id) = fixture();
        let food = |d: &mut ItemData| {
            d.ItemType = ITEM_TYPE_FOOD;
            d.CastTime_ = 20;
            d.Stackable = 1;
            d.StackSize = 20;
        };
        put(&mut s, id, 24, food, 1);
        let mut c = vec![0u8; 16];
        c[0] = 24;
        c[4..8].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        c[12] = 1;
        s.entity.clients.get_mut(&id).unwrap().pp.hunger_level = 100;
        s.handle_consume(id, &c).await;
        let cl = &s.entity.clients[&id];
        assert_eq!({ cl.pp.hunger_level }, 2100, "20 * 100 points added");
        assert!(cl.items.inv.get(24).is_none(), "the food is eaten");
        let mut stamina = 2100u32.to_le_bytes().to_vec();
        stamina.extend(0u32.to_le_bytes());
        assert_eq!(out(&mut s, id, OP_Stamina), vec![stamina]);
        // full: the item stays and the stamina is sent again
        put(&mut s, id, 24, |d| d.ItemType = ITEM_TYPE_DRINK, 1);
        s.entity.clients.get_mut(&id).unwrap().pp.thirst_level = 7000;
        c[12] = 2;
        s.handle_consume(id, &c).await;
        assert!(s.entity.clients[&id].items.inv.get(24).is_some());
        assert_eq!(out(&mut s, id, OP_Stamina).len(), 1);
        // a bad size is ignored
        s.handle_consume(id, &c[..8]).await;
    }

    /// `Client::DrinkAlcohol` reads `GetSkill`: a worn Alcohol Tolerance modifier keeps the drinker soberer.
    /// Before, only the trained value counted.
    #[test]
    fn an_alcohol_tolerance_modifier_lowers_the_intoxication() {
        let (mut s, id) = fixture();
        s.entity.clients.get_mut(&id).unwrap().pp.skills[SKILL_ALCOHOL_TOLERANCE] = 100;
        crate::bonuses::wear_skill_mod(&mut s, id, SKILL_ALCOHOL_TOLERANCE, 100);
        s.drink_alcohol(id, "Ale");
        // (270 - 200) / 9 + 10, against 28 untouched
        assert!(s.entity.clients[&id].pp.intoxication <= 18);
    }

    #[tokio::test]
    async fn drinking_alcohol_adds_intoxication_up_to_200() {
        let (mut s, id) = fixture();
        put(
            &mut s,
            id,
            24,
            |d| {
                d.ItemType = item::ITEM_TYPE_ALCOHOL;
                d.Stackable = 1;
                d.StackSize = 20;
            },
            1,
        );
        s.entity.clients.get_mut(&id).unwrap().pp.skills[SKILL_ALCOHOL_TOLERANCE] = 70;
        let mut d = 24u32.to_le_bytes().to_vec();
        d.extend(0xFFFF_FFFFu32.to_le_bytes());
        d.extend(1u32.to_le_bytes());
        s.handle_delete_item(id, &d).await;
        // client_packet.cpp:5725: DeleteItemInInventory(from_slot, 1) with client_update false: the client already
        // took the item out of its window and is told nothing (found by the item differential)
        assert!(
            out(&mut s, id, eq_rof2::ops::OP_DeleteItem).is_empty()
                && out(&mut s, id, eq_rof2::ops::OP_MoveItem).is_empty(),
            "nothing back to the client when the last charge goes"
        );
        let c = &s.entity.clients[&id];
        // (270 - 70) * 0.111111108 + 10, truncated
        assert_eq!({ c.pp.intoxication }, 32);
        assert!(c.items.inv.get(24).is_none());
        s.entity.clients.get_mut(&id).unwrap().pp.intoxication = 199;
        s.drink_alcohol(id, "Ale");
        assert_eq!({ s.entity.clients[&id].pp.intoxication }, 200);
        // a stack that keeps charges was told with an OP_DeleteItem before (client_update true)
        put(
            &mut s,
            id,
            25,
            |d| {
                d.ItemType = item::ITEM_TYPE_ALCOHOL;
                d.Stackable = 1;
                d.StackSize = 20;
            },
            5,
        );
        let mut d = 25u32.to_le_bytes().to_vec();
        d.extend(0xFFFF_FFFFu32.to_le_bytes());
        d.extend(1u32.to_le_bytes());
        s.handle_delete_item(id, &d).await;
        assert!(
            out(&mut s, id, eq_rof2::ops::OP_DeleteItem).is_empty(),
            "no OP_DeleteItem for a stack that keeps charges"
        );
        assert_eq!(s.entity.clients[&id].items.inv.get(25).unwrap().charges, 4);
    }

    #[tokio::test]
    async fn reading_a_book_always_closes_the_window_and_confirm_delete_is_quiet() {
        let (mut s, id) = fixture();
        let mut b = vec![0u8; 28];
        b[8..13].copy_from_slice(b"bk123");
        s.handle_read_book(id, &b).await;
        assert_eq!(
            out(&mut s, id, OP_FinishWindow).len(),
            1,
            "even without the book"
        );
        s.handle_read_book(id, &b[..5]).await;
        assert!(out(&mut s, id, OP_FinishWindow).is_empty());
        s.handle_confirm_delete(id, &[0; 4]);
        // a command is never garbled
        let mut cmd = b"#abc".to_vec();
        s.garble_message(&mut cmd, 100);
        assert_eq!(cmd, b"#abc");
        let mut cmd = b"^abc".to_vec();
        s.garble_message(&mut cmd, 100);
        assert_eq!(cmd, b"^abc");
    }
}
