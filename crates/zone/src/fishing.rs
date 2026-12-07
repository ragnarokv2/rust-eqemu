//! Fishing and foraging: zone/forage.cpp (`Client::CanFish`, `GoFish`, `ForageItem`,
//! `ZoneDatabase::LoadFishing` / `LoadForage`) with `Handle_OP_Fishing` and `Handle_OP_Forage`
//! (client_packet.cpp) and the fishing timer of `Client::Process`.
//!
//! The player events and the quest events (EVENT_FISH_START / SUCCESS / FAILURE,
//! EVENT_FORAGE_*), `CheckItemDiscoverability` and the forage mastery bonus
//! (`ForageAdditionalItems`, SPA 313) are below. Not ported: new tradeskill titles, the skill bonus of the worn bait (the item
//! skill modifier is added only for bait outside the worn slots, as upstream) and the NPC that
//! rises from the water is a plain NPC (no water gravity behaviour).

use eq_db_repos::tables::{fishing::Fishing, forage::Forage};
use eq_map::Vec3;

use crate::db::ok;
use crate::inventory::{check_lore_conflict, packet_type};
use crate::inventory_profile::{INV_WHERE_PERSONAL, INV_WHERE_WORN, invslot};
use crate::item_data::{ItemData, ItemDataExt};
use crate::item_instance::ItemInstance;
use crate::quest::Event;
use crate::tasks::TaskActivityType;
use crate::{Server, log};

/// Chat::Skills, Chat::White, Chat::Emote
const SKILLS: u32 = 270;
const WHITE: u32 = 0;
const EMOTE: u32 = 263;
const FISHING_NO_POLE: u32 = 160;
const FISHING_EQUIP_POLE: u32 = 161;
const FISHING_NO_BAIT: u32 = 162;
const FISHING_LAND: u32 = 166;
const FISHING_LAVA: u32 = 167;
const FISHING_FAILED: u32 = 168;
const FISHING_POLE_BROKE: u32 = 169;
const FISHING_SUCCESS: u32 = 170;
const FISHING_SPILL_BEER: u32 = 171;
const FISHING_LOST_BAIT: u32 = 172;
const FISHING_SUCCESS_FISH_NAME: u32 = 421;
const FORAGE_GRUBS: u32 = 150;
const FORAGE_WATER: u32 = 151;
const FORAGE_FOOD: u32 = 152;
const FORAGE_DRINK: u32 = 153;
const FORAGE_NOEAT: u32 = 154;
const FORAGE_FAILED: u32 = 155;
const FORAGE_MASTERY: u32 = 6012;
const DUP_LORE: u32 = 290;
const NO_SKILL_WHILE_MOUNTED: u32 = 12393;
const ITEM_TYPE_FOOD: u8 = 14;
const ITEM_TYPE_DRINK: u8 = 15;
const ITEM_TYPE_FISHING_POLE: u8 = 36;
const ITEM_TYPE_FISHING_BAIT: u8 = 37;
const SKILL_FORAGE: usize = 27;
const SKILL_FISHING: usize = 55;
/// FishingReuseTime and ForagingReuseTime (seconds, the timer is started 1 s short)
const FISHING_REUSE_MS: i32 = 10_000;
const FORAGING_REUSE_SECONDS: u32 = 49;
const ITEM_LIMIT: usize = 50;
/// the junk a fishing line brings up when the zone has no table (more entries, more likely)
const COMMON_FISH: [u32; 9] = [1038, 1038, 1038, 13019, 13076, 13076, 7007, 7007, 7007];
/// the food a forage finds when the zone has no table
const COMMON_FOOD: [u32; 8] = [13046, 13045, 13419, 13048, 13047, 13044, 14905, 13106];

impl Server {
    fn rint(&mut self, low: i32, high: i32) -> i32 {
        self.zone
            .as_mut()
            .map_or(low, |z| z.spawns.random.int(low, high))
    }

    /// EQ::Random::Roll(int): Int(0, 99) < required
    fn rroll(&mut self, required: i32) -> bool {
        self.rint(0, 99) < required
    }

    /// ZoneDatabase::LoadForage: one item of the zone's (or the global) table the skill allows, by weight.
    async fn load_forage(&mut self, zone_id: u32, skill: u32) -> u32 {
        let w = format!(
            "(`zoneid` = {zone_id} || `zoneid` = 0) AND `level` <= {skill} {} LIMIT {ITEM_LIMIT}",
            self.content.filter_criteria()
        );
        let db = self.db.clone();
        let rows: Vec<Forage> = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Forage>().get_where(&mut c, &w).await
            }
            .await,
            "LoadForage",
        );
        if rows.is_empty() {
            return 0;
        }
        let mut items = vec![];
        let mut total = 0;
        for e in rows.iter().take(ITEM_LIMIT) {
            total += i32::from(e.chance);
            items.push((e.Itemid as u32, total));
        }
        if total == 0 || items.is_empty() {
            return 0;
        }
        if items.len() == 1 {
            return items[0].0;
        }
        let roll = self.rint(1, total);
        items
            .iter()
            .find(|(_, upto)| roll <= *upto)
            .map_or(0, |(i, _)| *i)
    }

    /// ZoneDatabase::LoadFishing: (item, npc id, npc chance)
    async fn load_fishing(&mut self, zone_id: u32, skill: u32) -> (u32, u32, u8) {
        let w = format!(
            "(`zoneid` = {zone_id} || `zoneid` = 0) AND `skill_level` <= {skill} {}",
            self.content.filter_criteria()
        );
        let db = self.db.clone();
        let rows: Vec<Fishing> = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Fishing>().get_where(&mut c, &w).await
            }
            .await,
            "LoadFishing",
        );
        if rows.is_empty() {
            return (0, 0, 0);
        }
        let mut entries = vec![];
        let mut total = 0;
        for e in rows.iter().take(ITEM_LIMIT) {
            total += i32::from(e.chance);
            entries.push((
                e.Itemid as u32,
                total,
                e.npc_id as u32,
                e.npc_chance as u32 as u8,
            ));
        }
        let roll = self.rint(1, total);
        entries
            .iter()
            .find(|e| roll <= e.1)
            .map_or((0, 0, 0), |e| (e.0, e.2, e.3))
    }

    fn skills_message(&mut self, id: u16, string_id: u32) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message_string(SKILLS, string_id);
        }
    }

    /// Client::CanFish: a pole in the primary hand, bait, and (with the rule) water in front.
    pub(crate) fn can_fish(&mut self, id: u16) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let inv = &c.items.inv;
        let pole_ok = inv
            .get(invslot::slotPrimary)
            .is_some_and(|p| p.is_class_common() && p.item.ItemType == ITEM_TYPE_FISHING_POLE);
        let bait_ok = {
            let b = inv.has_item_by_use(
                ITEM_TYPE_FISHING_BAIT,
                1,
                INV_WHERE_WORN | INV_WHERE_PERSONAL,
            );
            b != crate::inventory_profile::INVALID_INDEX
                && inv.get(b).is_some_and(|i| {
                    i.is_class_common() && i.item.ItemType == ITEM_TYPE_FISHING_BAIT
                })
        };
        if !pole_ok {
            let anywhere = inv.has_item_by_use(
                ITEM_TYPE_FISHING_POLE,
                1,
                INV_WHERE_WORN
                    | INV_WHERE_PERSONAL
                    | crate::inventory_profile::INV_WHERE_BANK
                    | crate::inventory_profile::INV_WHERE_SHARED_BANK
                    | crate::inventory_profile::INV_WHERE_TRADING
                    | crate::inventory_profile::INV_WHERE_CURSOR,
            ) != crate::inventory_profile::INVALID_INDEX;
            self.skills_message(
                id,
                if anywhere {
                    FISHING_EQUIP_POLE
                } else {
                    FISHING_NO_POLE
                },
            );
            return false;
        }
        if !bait_ok {
            self.skills_message(id, FISHING_NO_BAIT);
            return false;
        }
        if self.rules.b("Watermap:CheckForWaterWhenFishing") {
            let Some(z) = self.zone.as_ref() else {
                return true;
            };
            if let (Some(map), Some(water)) = (z.spawns.map.as_ref(), z.spawns.water.as_ref()) {
                let pos = self.entity.clients[&id].position;
                let rod_length = self.rules.r("Watermap:FishingRodLength");
                let line_length = self.rules.r("Watermap:FishingLineLength");
                let degrees = ((pos[3] * 360.0 / 512.0) as i32) % 360;
                let rad = f64::from(degrees) * std::f64::consts::PI / 180.0;
                let rod = Vec3::new(
                    pos[0] + rod_length * rad.sin() as f32,
                    pos[1] + rod_length * rad.cos() as f32,
                    pos[2],
                );
                let mut p = rod;
                let best = map.find_best_z(&mut p, None);
                let len = pos[2] - best;
                if len > line_length || len < 0.0 {
                    self.skills_message(id, FISHING_LAND);
                    return false;
                }
                let step = self.rules.r("Watermap:FishingLineStepSize");
                let mut i = 0.0f32;
                let mut verdict = None;
                while i < line_length {
                    let dest = Vec3::new(rod.x, rod.y, pos[2] - i);
                    if water.in_lava(&dest) {
                        verdict = Some(FISHING_LAVA);
                        break;
                    }
                    if water.in_water(&dest) || water.in_vwater(&dest) {
                        return true;
                    }
                    i += step;
                }
                self.skills_message(id, verdict.unwrap_or(FISHING_LAND));
                return false;
            }
        }
        true
    }

    /// Handle_OP_Fishing: the line is cast; GoFish runs when the fishing timer (8 s) fires.
    pub fn handle_fishing(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.combat.fishing_reuse.active() {
            c.message(13, "Ability recovery time not yet met.");
            return;
        }
        if self.can_fish(id)
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            c.combat.fishing_reuse.start(FISHING_REUSE_MS);
            c.fishing_timer.start(8000);
            // EVENT_FISH_START
            self.quest_event_player(Event::FishStart, id, "");
        }
    }

    /// Handle_OP_Forage
    pub async fn handle_forage(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        // pTimerForaging (`ForagingReuseTime - 1`), a persistent timer
        let now = crate::unix_now() as u32;
        if !c.ptimers.expired(crate::ptimer::FORAGING, false, now) {
            c.message(13, "Ability recovery time not yet met.");
            return;
        }
        // not allowed while mounted
        if self.rules.b("Character:NoSkillsOnHorse")
            && self
                .entity
                .clients
                .get(&id)
                .is_some_and(|c| c.horse_id != 0)
        {
            self.skills_message(id, NO_SKILL_WHILE_MOUNTED);
            return;
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.ptimers
                .start(crate::ptimer::FORAGING, FORAGING_REUSE_SECONDS, now);
        }
        self.forage_item(id, false).await;
    }

    /// Hands a caught or foraged item to the client: the cursor, or "duplicate lore".
    async fn give_found_item(
        &mut self,
        id: u16,
        item: std::sync::Arc<ItemData>,
        task: TaskActivityType,
    ) {
        let item_id = item.ID;
        let conflict = self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| check_lore_conflict(&c.items.inv, &item));
        if conflict {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(WHITE, DUP_LORE);
            }
            return;
        }
        let inst = ItemInstance::create_base(item, 1, &mut self.items.serials);
        self.push_item_on_cursor(id, inst.clone(), false).await;
        self.send_item_packet(id, invslot::slotCursor, &inst, packet_type::LIMBO);
        self.update_tasks_for_item(id, task, item_id, 1).await;
        // EVENT_FISH_SUCCESS / EVENT_FORAGE_SUCCESS with the item on the cursor
        let info = crate::item_scripts::item_info(&inst);
        let event = if task == TaskActivityType::Fish {
            Event::FishSuccess
        } else {
            Event::ForageSuccess
        };
        let pe = if task == TaskActivityType::Fish {
            crate::player_events::kind::FISH_SUCCESS
        } else {
            crate::player_events::kind::FORAGE_SUCCESS
        };
        self.pe_found_item(id, pe, &inst);
        self.check_item_discoverability(id, item_id).await;
        self.quest_event_player_ex(event, id, "", item_id, Some(info), None);
    }

    /// Client::GoFish
    pub async fn go_fish(&mut self, id: u16, guarantee: bool, use_bait: bool) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.fishing_timer.disable();
        }
        // between starting to fish and now the client may have moved or changed its equipment
        if !self.can_fish(id) {
            return;
        }
        let (zone_id, mut skill) = {
            let Some(c) = self.entity.clients.get(&id) else {
                return;
            };
            (
                self.zone.as_ref().map_or(0, |z| z.zone_id),
                // GetSkill: with the skill modifier of the worn items
                crate::bonuses::ItemBonuses::calc(c, &self.rules)
                    .modded_skill(SKILL_FISHING, c.pp.skills[SKILL_FISHING]),
            )
        };
        let bslot = self.entity.clients[&id].items.inv.has_item_by_use(
            ITEM_TYPE_FISHING_BAIT,
            1,
            INV_WHERE_WORN | INV_WHERE_PERSONAL,
        );
        let bait_mod = self.entity.clients[&id]
            .items
            .inv
            .get(bslot)
            .filter(|b| {
                bslot >= invslot::GENERAL_BEGIN && b.item.SkillModType == SKILL_FISHING as u32
            })
            .map_or(0, |b| b.item.SkillModValue);
        skill = skill.wrapping_add(bait_mod as u32);
        if skill > 100 {
            skill = 100 + (skill - 100) / 2;
        }
        let skill_i = skill as i32;
        if guarantee || self.rint(0, 175) < skill_i {
            let mut food_id = 0;
            // a chance of a zone item (and of something rising from the water)
            if self.rint(0, self.rules.i("Zone:FishingChance")) <= skill_i {
                let (item, npc_id, npc_chance) = self.load_fishing(zone_id, skill).await;
                food_id = item;
                if npc_chance > 0 && npc_id != 0 && self.rroll(i32::from(npc_chance)) {
                    if self.zone.as_ref().is_some_and(|z| z.can_combat) {
                        let mut pos = self.entity.clients[&id].position;
                        pos[0] += 3.0;
                        if let Some(n) = self.spawn_fished_npc(npc_id, pos).await {
                            self.npc_add_to_hate_list(n, id, 1, false);
                            if let Some(c) = self.entity.clients.get_mut(&id) {
                                c.message(
                                    EMOTE,
                                    "You fish up a little more than you bargained for...",
                                );
                            }
                        }
                    } else if let Some(c) = self.entity.clients.get_mut(&id) {
                        c.message(
                            EMOTE,
                            "You notice something lurking just below the water's surface...",
                        );
                    }
                }
            }
            if use_bait {
                self.delete_item_in_inventory(id, bslot, 1, true, true)
                    .await;
            }
            if food_id == 0 {
                let i = self.rint(0, COMMON_FISH.len() as i32 - 1) as usize;
                food_id = if self.rules.b("Character:UseNoJunkFishing") {
                    13019
                } else {
                    COMMON_FISH[i]
                };
            }
            self.load_items(vec![food_id]).await;
            if let Some(food) = self.get_item(food_id) {
                if food.ItemType != ITEM_TYPE_FOOD {
                    self.skills_message(id, FISHING_SUCCESS);
                } else if let Some(c) = self.entity.clients.get_mut(&id) {
                    let name = food.name();
                    c.message_string_args(SKILLS, FISHING_SUCCESS_FISH_NAME, &[name.as_bytes()]);
                }
                self.give_found_item(id, food, TaskActivityType::Fish).await;
            }
        } else {
            // the bait may be lost, a beer spilled, or nothing caught
            if self.rint(0, 4) == 1 {
                self.delete_item_in_inventory(id, bslot, 1, true, true)
                    .await;
                self.skills_message(id, FISHING_LOST_BAIT);
            } else if self.rint(0, 15) == 1 {
                self.skills_message(id, FISHING_SPILL_BEER);
            } else {
                self.skills_message(id, FISHING_FAILED);
            }
            self.pe_empty(id, crate::player_events::kind::FISH_FAILURE);
            self.quest_event_player(Event::FishFailure, id, "");
        }
        // the pole may break (a SubType 0 pole, one time in 50)
        let breaks = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.items.inv.get(invslot::slotPrimary))
            .is_some_and(|p| p.item.SubType == 0);
        if breaks && self.rint(0, 49) == 1 {
            self.skills_message(id, FISHING_POLE_BROKE);
            self.delete_item_in_inventory(id, invslot::slotPrimary, 0, true, true)
                .await;
        }
        if self.check_increase_skill(id, SKILL_FISHING, None, 5)
            && let Some(c) = self.entity.clients.get(&id)
        {
            let value = c.pp.skills[SKILL_FISHING] as i32;
            let u = crate::titles::TitleUnlock::Skill {
                skill: SKILL_FISHING,
                value,
            };
            self.notify_new_title(id, u).await;
        }
        self.flush_skill_saves().await;
    }

    /// The NPC a line can pull up: its loot (and the global loot) like any spawn.
    async fn spawn_fished_npc(&mut self, npc_id: u32, pos: [f32; 4]) -> Option<u16> {
        self.quest_spawn_npc(npc_id, pos).await
    }

    /// Client::ForageItem
    pub async fn forage_item(&mut self, id: u16, guarantee: bool) {
        let (zone_id, skill) = {
            let Some(c) = self.entity.clients.get(&id) else {
                return;
            };
            (
                self.zone.as_ref().map_or(0, |z| z.zone_id),
                // GetSkill: with the skill modifier of the worn items
                crate::bonuses::ItemBonuses::calc(c, &self.rules)
                    .modded_skill(SKILL_FORAGE, c.pp.skills[SKILL_FORAGE]),
            )
        };
        // these may need to be fine tuned, I am just guessing here (upstream)
        if guarantee || self.rint(0, 199) < skill as i32 {
            let mut food = 0;
            let mut string_id = FORAGE_NOEAT;
            let chance = self.rules.i("Zone:ForageChance");
            if self.rroll(chance) {
                food = self.load_forage(zone_id, skill).await;
            }
            // not an else in case there is no table food
            if food == 0 && self.rules.b("Character:UseForageCommonFood") {
                let i = self.rint(0, COMMON_FOOD.len() as i32 - 1) as usize;
                food = COMMON_FOOD[i];
            }
            self.load_items(vec![food]).await;
            let Some(item) = self.get_item(food) else {
                log!(
                    Error,
                    "nullptr returned from database.GetItem in ClientForageItem"
                );
                return;
            };
            if food == 13106 {
                string_id = FORAGE_GRUBS;
            } else if item.ItemType == ITEM_TYPE_FOOD {
                string_id = FORAGE_FOOD;
            } else if item.ItemType == ITEM_TYPE_DRINK {
                string_id = if item.name().contains("ater") {
                    FORAGE_WATER
                } else {
                    FORAGE_DRINK
                };
            }
            self.skills_message(id, string_id);
            self.give_found_item(id, item, TaskActivityType::Forage)
                .await;
            // ChanceSecondForage: SPA 313 (the forage mastery AA, buffs, worn effects)
            let second = self.bonus_sum_limit(id, 313, None);
            if !guarantee && self.roll_percent(i64::from(second)) {
                self.skills_message(id, FORAGE_MASTERY);
                Box::pin(self.forage_item(id, true)).await;
            }
        } else {
            self.skills_message(id, FORAGE_FAILED);
            self.pe_empty(id, crate::player_events::kind::FORAGE_FAILURE);
            self.quest_event_player(Event::ForageFailure, id, "");
        }
        self.check_increase_skill(id, SKILL_FORAGE, None, 5);
        self.flush_skill_saves().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use eq_rof2::ops::OP_SimpleMessage;
    use std::sync::Arc;

    fn data(id: u32, ty: u8, f: impl FnOnce(&mut ItemData)) -> ItemData {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.ItemType = ty;
        d.Slots = 0xfff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        f(&mut d);
        d
    }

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
        let mut src = crate::item_data::DbItems::default();
        src.insert(data(13019, ITEM_TYPE_FOOD, |_| {}));
        for id in COMMON_FOOD {
            src.insert(data(id, ITEM_TYPE_FOOD, |_| {}));
        }
        s.items.source = Box::new(src);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn put(s: &mut Server, id: u16, slot: i16, d: ItemData) {
        let inst = ItemInstance::create_base(Arc::new(d), 1, &mut s.items.serials);
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .put_item(slot, inst);
    }

    fn messages(s: &mut Server, id: u16, string_id: u32) -> usize {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .iter()
            .filter(|(op, b)| *op == OP_SimpleMessage && b[0..4] == string_id.to_le_bytes())
            .count()
    }

    #[tokio::test]
    async fn casting_a_line_needs_a_pole_and_bait_and_waits_for_the_reuse_time() {
        let (mut s, id) = fixture();
        s.handle_fishing(id);
        assert_eq!(messages(&mut s, id, FISHING_NO_POLE), 1);
        // a pole in a bag, not in the hand
        put(&mut s, id, 23, data(5, ITEM_TYPE_FISHING_POLE, |_| {}));
        s.handle_fishing(id);
        assert_eq!(messages(&mut s, id, FISHING_EQUIP_POLE), 1);
        put(
            &mut s,
            id,
            invslot::slotPrimary,
            data(5, ITEM_TYPE_FISHING_POLE, |_| {}),
        );
        s.handle_fishing(id);
        assert_eq!(messages(&mut s, id, FISHING_NO_BAIT), 1);
        put(&mut s, id, 24, data(6, ITEM_TYPE_FISHING_BAIT, |_| {}));
        s.handle_fishing(id);
        assert!(
            s.entity.clients[&id].fishing_timer.enabled(),
            "the line is out"
        );
        // the reuse time: a second cast at once is refused
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .fishing_timer
            .disable();
        s.handle_fishing(id);
        assert!(!s.entity.clients[&id].fishing_timer.enabled());
    }

    #[tokio::test]
    async fn a_guaranteed_catch_uses_the_bait_and_lands_on_the_cursor() {
        let (mut s, id) = fixture();
        s.rules.set("Character:UseNoJunkFishing", "true");
        put(
            &mut s,
            id,
            invslot::slotPrimary,
            data(5, ITEM_TYPE_FISHING_POLE, |d| d.SubType = 1),
        );
        put(&mut s, id, 24, data(6, ITEM_TYPE_FISHING_BAIT, |_| {}));
        s.go_fish(id, true, true).await;
        let c = &s.entity.clients[&id];
        assert_eq!(c.items.inv.cursor.len(), 1);
        assert_eq!({ c.items.inv.cursor[0].item.ID }, 13019);
        assert!(c.items.inv.get(24).is_none(), "the bait is used");
        assert!(
            c.items.inv.get(invslot::slotPrimary).is_some(),
            "this pole never breaks"
        );
        // without a pole nothing happens
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .pop_item(invslot::slotPrimary);
        s.go_fish(id, true, true).await;
        assert_eq!(s.entity.clients[&id].items.inv.cursor.len(), 1);
    }

    /// EVENT_FISH_SUCCESS / EVENT_FORAGE_FAILURE of `global/global_player.lua`: the caught item reaches
    /// the script; a forage at skill 0 finds nothing.
    #[tokio::test]
    async fn fishing_and_foraging_raise_the_player_events() {
        let (mut s, id) = fixture();
        s.rules.set("Character:UseNoJunkFishing", "true");
        let dir = std::env::temp_dir().join(format!("zz_fish_events_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_player.lua"),
            "function event_fish_success(e) e.self:Message(15, 'caught ' .. e.item:GetID()) end
             function event_forage_failure(e) e.self:Message(15, 'foraged nothing') end",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        put(
            &mut s,
            id,
            invslot::slotPrimary,
            data(5, ITEM_TYPE_FISHING_POLE, |d| d.SubType = 1),
        );
        put(&mut s, id, 24, data(6, ITEM_TYPE_FISHING_BAIT, |_| {}));
        s.go_fish(id, true, true).await;
        s.forage_item(id, false).await;
        s.quest_flush().await;
        let has = |s: &Server, text: &str| {
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(text.len()).any(|w| w == text.as_bytes()))
        };
        assert!(has(&s, "caught 13019"));
        assert!(has(&s, "foraged nothing"));
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn foraging_finds_common_food_and_respects_the_reuse_time() {
        let (mut s, id) = fixture();
        s.handle_forage(id).await;
        // skill 0: usually nothing; the guaranteed forage finds food on the cursor
        s.forage_item(id, true).await;
        let c = &s.entity.clients[&id];
        assert_eq!(c.items.inv.cursor.len(), 1);
        assert!(COMMON_FOOD.contains(&{ c.items.inv.cursor[0].item.ID }));
        // the second forage at once is refused
        let before = s.entity.clients[&id].outbox.len();
        s.handle_forage(id).await;
        assert_eq!(
            s.entity.clients[&id].outbox.len(),
            before + 1,
            "the reuse message"
        );
        // not on a horse when the rule says so
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .ptimers
            .clear(crate::ptimer::FORAGING);
        s.rules.set("Character:NoSkillsOnHorse", "true");
        s.entity.clients.get_mut(&id).unwrap().horse_id = 9;
        s.handle_forage(id).await;
        assert_eq!(messages(&mut s, id, NO_SKILL_WHILE_MOUNTED), 1);
    }
}
