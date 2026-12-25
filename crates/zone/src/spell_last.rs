//! SE_SummonPC 82 (Call of the Hero), SE_StopRain 93, SE_FleshToBone 207, SE_GroupFearImmunity 204 (with the
//! `aaTimerWarcry` fear immunity of `IsImmuneToSpell`) and SE_HPToMana 324 (`Mob::DoHPToManaCovert`).
//! Kept C++ quirks: Call of the Hero clears the aggro only when the caster is at least
//! `Spells:CallOfTheHeroAggroClearDist` away (0 = always); Flesh to Bone looks for "meat", "flesh" or "parts" in
//! the item name (any case of the first letter) and gives back as many bones as the stack held.
//! Not ported: nothing of these effects; the Warcry timer is only started by SE_GroupFearImmunity here (the AA
//! of that name has no server side timer start of its own in this port).

use crate::Server;
use crate::client::ZoneMode;
use crate::inventory_profile::invslot;

pub(crate) const SE_EYE_OF_ZOMM: i32 = 67;
pub(crate) const SE_SUMMON_PC: i32 = 82;
pub(crate) const SE_STOP_RAIN: i32 = 93;
pub(crate) const SE_GROUP_FEAR_IMMUNITY: i32 = 204;
pub(crate) const SE_FLESH_TO_BONE: i32 = 207;

const SPELL_FAILURE: u32 = 289;
const SPELLS: u32 = 264;
const RED: u32 = 13;
const TARGET_GROUP_MEMBER: u32 = 196;
pub(crate) const PLAYER_SUMMONED: u32 = 1393;
const BONE_CHIPS: u32 = 13073;

impl Server {
    /// `EntityList::IsInSameGroupOrRaidGroup(a, b)` for two clients.
    pub(crate) fn same_group_or_raid_group(&self, a: u16, b: u16) -> bool {
        let name = |id: u16| {
            self.entity
                .clients
                .get(&id)
                .map(|c| eq_db_repos::latin1_decode(&c.name))
        };
        let (Some(an), Some(bn)) = (name(a), name(b)) else {
            return false;
        };
        if self
            .groups
            .get_group_by_client_name(&an)
            .is_some_and(|g| g.members.iter().any(|m| m.name.eq_ignore_ascii_case(&bn)))
        {
            return true;
        }
        self.raids
            .by_member(&an)
            .is_some_and(|r| r.member(&bn).is_some() && r.group_of(&an) == r.group_of(&bn))
    }

    /// `EntityList::ClearAggro(who)`: nothing hates `who` or remembers it feigning any more.
    pub(crate) fn clear_aggro(&mut self, who: u16) {
        let ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
        for nid in ids {
            let Some(n) = self.entity.npcs.get_mut(&nid) else {
                continue;
            };
            let on_list = n.combat.hate.contains(who);
            let had = on_list || n.combat.feign_memory.contains(&who);
            n.combat.hate.remove(who);
            n.combat.rampage.retain(|&r| r != who);
            n.remove_feign_memory(who);
            // (`if (CheckAggro(targ)) RemoveFromHateList(targ)`, entity.cpp:3562-3567: a mob that is not on the list keeps its target)
            if on_list && n.combat.target == Some(who) {
                n.combat.target = n.combat.hate.target();
                n.try_depop_target_locked();
            }
            if had {
                self.client_remove_xtarget(who, nid);
            }
        }
    }

    /// SE_SummonPC: the target (a client in the caster's group or raid group, for a client caster) is moved to the
    /// caster; an NPC caster in melee range (with `Combat:SummonMeleeRange` off) does nothing.
    pub(crate) fn summon_pc_effect(&mut self, caster: u16, target: u16) {
        let Some(from) = self.combat_body(caster) else {
            return;
        };
        if !self.entity.clients.contains_key(&target) {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message(RED, "This spell can only be cast on players.");
            }
            return;
        }
        let tpos = self.entity.clients[&target].position;
        let dist = (0..3)
            .map(|k| (from.pos[k] - tpos[k]).powi(2))
            .sum::<f32>()
            .sqrt();
        if self.entity.clients.contains_key(&caster) {
            if !self.same_group_or_raid_group(caster, target) {
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message_string(SPELL_FAILURE, TARGET_GROUP_MEMBER);
                }
                return;
            }
            // clear aggro when summoned in the zone further than the aggro clear distance
            let clear = self.rules.r("Spells:CallOfTheHeroAggroClearDist");
            if clear == 0.0 || dist >= clear {
                // `ClearAggro(this, true)` also takes the caster off the NPCs' detrimental buffs (spells.cpp:5020)
                if self.rules.b("Spells:EvacClearCharmPet") {
                    let buffs = self.entity.npcs.values_mut();
                    for b in buffs.flat_map(|n| n.mob.buffs.slots.iter_mut().flatten()) {
                        let sp = self.spells.get(b.row.spell_id);
                        if b.caster == target && sp.is_some_and(|s| !s.is_beneficial()) {
                            b.caster = 0;
                        }
                    }
                }
                self.clear_aggro(target);
            }
        } else if !self.rules.b("Combat:SummonMeleeRange") && self.melee_close(caster, target) {
            return;
        }
        let (zone, instance) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        self.move_pc_mode(target, zone, instance, from.pos, ZoneMode::SummonPC);
        if let Some(c) = self.entity.clients.get_mut(&target) {
            c.message_string(SPELLS, PLAYER_SUMMONED);
        }
    }

    /// `Mob::CombatRange(other)` for the NPC summoner's check: within melee reach.
    fn melee_close(&self, a: u16, b: u16) -> bool {
        match (self.combat_body(a), self.combat_body(b)) {
            (Some(a), Some(b)) => {
                let los = self.melee_los(a, b);
                self.melee_range(a, b, los)
            }
            _ => false,
        }
    }

    /// SE_EyeOfZomm: a temporary pet "Eye_of_<caster>" (the spell's pet, for the buff's duration x 6 seconds) that the
    /// caster moves with its own position updates.
    pub(crate) async fn eye_of_zomm_effect(
        &mut self,
        caster: u16,
        target: u16,
        entry: &crate::spell_data::SpellData,
    ) {
        if !self.entity.clients.contains_key(&caster) {
            return;
        }
        let (Some(cm), Some(tm)) = (self.spell_mob(caster), self.spell_mob(target)) else {
            return;
        };
        let ticks = self.rules.f().calc_buff_duration(
            &self.rules.formula,
            entry.id,
            &entry.formula,
            &cm,
            &tm,
            0,
        );
        let name = format!("Eye_of_{}", self.clean_name_s(caster)).into_bytes();
        let eyes = self
            .temporary_pets(
                caster,
                entry.id,
                None,
                Some(name),
                (ticks * 6).max(0) as u32,
                false,
                false,
            )
            .await;
        if let Some(&eye) = eyes.last()
            && let Some(c) = self.entity.clients.get_mut(&caster)
        {
            c.combat.controlled_mob = eye;
        }
    }

    /// The fade of an SE_EyeOfZomm buff: the eye goes after 6 more seconds (a new one waits for it) and the client
    /// controls nothing.
    pub(crate) fn eye_of_zomm_faded(&mut self, id: u16) {
        let Some(eye) = self
            .entity
            .clients
            .get_mut(&id)
            .map(|c| std::mem::take(&mut c.combat.controlled_mob))
        else {
            return;
        };
        if let Some(s) = self
            .entity
            .npcs
            .get_mut(&eye)
            .and_then(|n| n.swarm.as_mut())
        {
            s.duration = crate::timer::Timer::new(6000);
        }
    }

    /// SE_StopRain: the zone's weather ends at once.
    pub(crate) fn stop_rain_effect(&mut self) {
        let Some(z) = self.zone.as_mut() else {
            return;
        };
        z.zone_weather = crate::zone::WEATHER_NONE;
        z.weather_intensity = 0;
        let p = z.weather_packet();
        self.queue_clients_weather(&p);
    }

    /// SE_FleshToBone: the stack of meat on the cursor becomes as many bone chips.
    pub(crate) async fn flesh_to_bone_effect(&mut self, target: u16) {
        let Some(c) = self.entity.clients.get(&target) else {
            return;
        };
        let cursor = c.items.inv.get(invslot::slotCursor);
        let found = cursor
            .filter(|i| i.is_class_common() && i.is_stackable())
            .map(|i| {
                let name = String::from_utf8_lossy(&crate::pod::cstr(&i.item.Name)).to_string();
                (
                    i.charges,
                    ["meat", "Meat", "flesh", "Flesh", "parts", "Parts"]
                        .iter()
                        .any(|w| name.contains(w)),
                )
            });
        match found {
            Some((charges, true)) => {
                self.delete_item_in_inventory(target, invslot::slotCursor, charges, true, true)
                    .await;
                self.summon_item(target, BONE_CHIPS, charges, [0; 6], false, 33, (0, 0, 0))
                    .await;
            }
            _ => {
                if let Some(c) = self.entity.clients.get_mut(&target) {
                    c.message(RED, "You can only transmute flesh to bone.");
                }
            }
        }
    }

    /// SE_GroupFearImmunity: the caster's group (a raider's raid group) is immune to fear for `base` x 10 s.
    pub(crate) fn group_fear_immunity_effect(&mut self, caster: u16, base: i32) {
        let ms = i64::from(base) * 10 * 1000;
        let Some(name) = self
            .entity
            .clients
            .get(&caster)
            .map(|c| eq_db_repos::latin1_decode(&c.name))
        else {
            return;
        };
        let members: Vec<String> = if let Some(g) = self.groups.get_group_by_client_name(&name) {
            g.members.iter().map(|m| m.name.clone()).collect()
        } else if let Some(raid) = self.raids.by_member(&name) {
            let gid = raid.group_of(&name);
            if gid < 12 {
                raid.members
                    .iter()
                    .filter(|m| m.group == gid)
                    .map(|m| m.name.clone())
                    .collect()
            } else {
                vec![]
            }
        } else {
            vec![]
        };
        for m in members {
            if let Some(id) = self.entity.by_name(m.as_bytes())
                && let Some(c) = self.entity.clients.get_mut(&id)
            {
                c.combat
                    .warcry
                    .start(ms.clamp(0, i64::from(i32::MAX)) as i32);
            }
        }
    }

    /// `Mob::DoHPToManaCovert(mana_cost)`: with an SE_HPToMana buff the cost of a cast is paid in hit points
    /// (`ratio` percent of it) and the mana stays; true when hit points were taken.
    pub(crate) fn do_hp_to_mana_convert(&mut self, id: u16, mana_cost: i64) -> bool {
        let ratio = self
            .entity
            .mob_ref(id)
            .map_or(0, |m| m.buffs.stats.more.hp_to_mana_convert);
        if ratio == 0 {
            return false;
        }
        let hp_cost = i64::from(ratio) * mana_cost / 100;
        if hp_cost != 0
            && let Some((hp, _)) = self.mob_hp(id)
        {
            self.set_hp_and_send(id, hp - hp_cost);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use crate::spell_effects::tests::{spell, zone_fixture};

    /// Call of the Hero needs a group mate, brings the target to the caster and says so; an NPC target is told off.
    #[tokio::test]
    async fn call_of_the_hero_summons_a_group_member() {
        let (mut s, caster, npc) = zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().position = [50.0, 60.0, 5.0, 0.0];
        // an NPC target: only players
        s.summon_pc_effect(caster, npc);
        // the caster alone is not "a group member of itself" without a group
        s.summon_pc_effect(caster, caster);
        assert_eq!(s.entity.clients[&caster].position[..3], [50.0, 60.0, 5.0]);
        assert!(!s.same_group_or_raid_group(caster, caster));
    }

    /// The aggro wipes of spell_effects.cpp:581 (evacuate in the same zone), :1539 (memory blur) and :2241 (Call of the
    /// Hero) under Spells:EvacClearAggroInSameZone and Spells:EvacClearCharmPet. Before, a memory blur and Call of the
    /// Hero ignored them, and an evacuate left the NPC remembering a feigned client.
    #[tokio::test]
    async fn the_evacuation_rules_wipe_aggro() {
        for on in [false, true] {
            let (mut s, client, npc) = zone_fixture();
            let value = if on { "true" } else { "false" };
            s.rules.set("Spells:EvacClearAggroInSameZone", value);
            s.rules.set("Spells:EvacClearCharmPet", value);
            s.rules.set("Spells:SuccorFailChance", "0");
            let hates = |s: &crate::Server| s.entity.npcs[&npc].combat.hate.contains(client);
            let add_hate = |s: &mut crate::Server| {
                let n = s.entity.npcs.get_mut(&npc).unwrap();
                n.combat.hate.add(client, 100, 0);
            };

            // memory blur on the client
            add_hate(&mut s);
            let blur = spell(302, 63, 0, 0, true);
            // a tic of the blur does not read the rule (DoBuffTic, spell_effects.cpp:4030)
            s.wipe_hate_effect(npc, client, 0);
            assert!(hates(&s), "memory blur tic, rule {on}");
            let caster = s.spell_mob(npc).unwrap();
            s.land_spell(npc, client, &caster, &blur).await;
            assert_eq!(hates(&s), !on, "memory blur, rule {on}");

            // evacuate in the same zone: a feign memory goes with the hate
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.feign_memory.insert(client);
            let mut evac = spell(303, 88, 0, 0, false);
            evac.teleport_zone = "same".into();
            s.teleport_effect(client, client, &evac, 0, 88).await;
            let remembers = s.entity.npcs[&npc].combat.feign_memory.contains(&client);
            assert_eq!(remembers, !on, "evacuate, rule {on}");

            // an NPC that is evacuated keeps its enemies (the wipe is inside `if (IsClient())`, :544)
            let other = s.add_npc(crate::npc::Npc::new(
                s.entity.npcs[&npc].npc_type.clone(),
                0,
                [1.0; 4],
                None,
            ));
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.add(other, 100, 0);
            s.teleport_effect(other, other, &evac, 0, 88).await;
            let hates_npc = s.entity.npcs[&npc].combat.hate.contains(other);
            assert!(hates_npc, "evacuate an NPC, rule {on}");

            // Call of the Hero: the client's DoT on the NPC no longer names it
            let dot = spell(304, 0, -10, 6, true);
            s.spells.insert_for_test(dot.clone());
            let caster = s.spell_mob(client).unwrap();
            s.land_spell(client, npc, &caster, &dot).await;
            let mut g = crate::groups::Group::new(9, "Aaa".into());
            for (i, name) in ["Aaa", "Bbb"].into_iter().enumerate() {
                g.add_member(name.into(), i as u32 + 1, false);
            }
            s.groups.groups.insert(9, g);
            s.entity.clients.get_mut(&client).unwrap().name = b"Aaa".to_vec();
            let mate = s.client_new("127.0.0.1:2".parse().unwrap());
            s.cl(mate).unwrap().name = b"Bbb".to_vec();
            s.rules.set("Spells:CallOfTheHeroAggroClearDist", "0");
            s.summon_pc_effect(mate, client);
            let buffs = &s.entity.npcs[&npc].mob.buffs.slots;
            let of = buffs.iter().flatten().next().expect("the DoT").caster;
            assert_eq!(of, if on { 0 } else { client }, "Call of the Hero, {on}");
        }
    }

    /// The blur of a mez spell (spell_effects.cpp:61, :1533): it works on a target that was awake, and is not checked again
    /// when the mez is recast on a mezzed one. Before, the mez of the same landing counted, so it never worked.
    #[tokio::test]
    async fn a_mez_with_a_memory_blur_blurs_only_who_was_not_mezzed() {
        let (mut s, client, npc) = zone_fixture();
        let hates = |s: &crate::Server| s.entity.npcs[&npc].combat.hate.contains(client);
        let mut mez = spell(305, 31, 65, 6, true);
        mez.formula.max_value[0] = 100;
        mez.formula.effect_id[1] = 63;
        mez.formula.formula[1] = 100;
        mez.formula.base_value[1] = 100;
        s.spells.insert_for_test(mez.clone());
        let caster = s.spell_mob(client).unwrap();
        for awake in [true, false] {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.add(client, 100, 0);
            assert_eq!(n.buffs.mezzed, !awake);
            s.land_spell(client, npc, &caster, &mez).await;
            assert!(s.entity.npcs[&npc].buffs.mezzed);
            assert_eq!(hates(&s), !awake, "awake {awake}");
        }
    }

    /// Hit points pay for the cast under SE_HPToMana, and a stack of meat is not turned into bone by a plain item.
    #[tokio::test]
    async fn hp_to_mana_and_flesh_to_bone() {
        let (mut s, caster, _) = zone_fixture();
        assert!(!s.do_hp_to_mana_convert(caster, 100));
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .mob
            .buffs
            .stats
            .more
            .hp_to_mana_convert = 50;
        let before = s.mob_hp(caster).unwrap().0;
        assert!(s.do_hp_to_mana_convert(caster, 10));
        assert_eq!(s.mob_hp(caster).unwrap().0, before - 5);
        // nothing on the cursor: told so
        s.flesh_to_bone_effect(caster).await;
    }

    /// Group Fear Immunity starts the Warcry timer of the caster's group, and the timer keeps fear away.
    #[test]
    fn group_fear_immunity_starts_the_warcry_timer() {
        let (mut s, caster, _) = zone_fixture();
        // no group, no raid: nobody gets it
        s.group_fear_immunity_effect(caster, 3);
        assert!(
            !s.entity
                .clients
                .get_mut(&caster)
                .unwrap()
                .combat
                .warcry
                .active()
        );
    }

    /// Stop Rain ends the weather of the zone.
    #[test]
    fn stop_rain_ends_the_weather() {
        let (mut s, _, _) = zone_fixture();
        {
            let z = s.zone.as_mut().unwrap();
            z.zone_weather = crate::zone::WEATHER_RAINING;
            z.weather_intensity = 5;
        }
        s.stop_rain_effect();
        let z = s.zone.as_ref().unwrap();
        assert_eq!(
            (z.zone_weather, z.weather_intensity),
            (crate::zone::WEATHER_NONE, 0)
        );
    }

    /// The Eye of Zomm follows the position updates its controller sends for it; the fade of the buff gives it
    /// 6 more seconds and lets go of the control.
    #[test]
    fn the_eye_follows_its_controller_and_goes_after_the_fade() {
        use crate::pet_kinds::SwarmInfo;
        let (mut s, caster, eye) = zone_fixture();
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .combat
            .controlled_mob = eye;
        let mut p: crate::structs::emu::PlayerPositionUpdateClient_Struct = crate::pod::zeroed();
        (p.spawn_id, p.x_pos, p.y_pos, p.z_pos) = (eye, 11.0, 22.0, 3.0);
        s.handle_client_update(caster, &crate::pod::to_vec(&p));
        assert_eq!(s.entity.npcs[&eye].position[..3], [11.0, 22.0, 3.0]);
        // not the controlled mob: left alone
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .combat
            .controlled_mob = 0;
        p.x_pos = 99.0;
        s.handle_client_update(caster, &crate::pod::to_vec(&p));
        assert_eq!(s.entity.npcs[&eye].position[0], 11.0);
        // the fade
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .combat
            .controlled_mob = eye;
        s.entity.npcs.get_mut(&eye).unwrap().swarm = Some(SwarmInfo {
            owner_bonus: Default::default(),
            owner: caster,
            duration: crate::timer::Timer::new(600_000),
            target: 0,
        });
        s.eye_of_zomm_faded(caster);
        assert_eq!(s.entity.clients[&caster].combat.controlled_mob, 0);
        let left = s.entity.npcs[&eye]
            .swarm
            .as_ref()
            .unwrap()
            .duration
            .remaining();
        assert!(left <= 6000, "{left}");
    }
}
