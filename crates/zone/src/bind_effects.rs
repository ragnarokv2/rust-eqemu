//! The bind and teleport spell effects of `Mob::SpellEffect` (zone/spell_effects.cpp):
//! SE_BindAffinity (25), SE_Gate (26), SE_Teleport (83), SE_Succor (88), SE_Teleport2 (145),
//! SE_GateCastersBindpoint (309), SE_GateToHomeCity (322), and `Client::SetBindPoint`,
//! `Client::GoToBind(n)`, `Zone::IsSpecialBindLocation`. SE_Translocate is in player_skills.rs.

use eq_rof2::{
    ops::{OP_Action, OP_Damage},
    pod,
    structs::emu::{Action_Struct, CombatDamage_Struct},
};

use crate::Server;
use crate::client::ZoneMode;
use crate::combat::FormulaRandom;
use crate::spell_data::SpellData;
use eq_formulas::rng::EqRandom;

pub const SE_BIND_AFFINITY: i32 = 25;
pub const SE_GATE: i32 = 26;
pub const SE_TELEPORT: i32 = 83;
pub const SE_SUCCOR: i32 = 88;
pub const SE_ANTI_GATE: i32 = 105;
pub const SE_TELEPORT2: i32 = 145;
pub const SE_GATE_CASTERS_BINDPOINT: i32 = 309;
pub const SE_GATE_TO_HOME_CITY: i32 = 322;

const CHAT_WHITE: u32 = 0;
const CHAT_SPELLS: u32 = 264;
const CHAT_SPELL_FAILURE: u32 = 289;
const CANNOT_BIND: u32 = 105;
const GATE_FAIL: u32 = 260;
const GATES: u32 = 1031;
const SUCCOR_FAIL: u32 = 5169;

/// Zone::IsSpecialBindLocation: the boxes of the zones that allow a bind outside a city
pub(crate) fn special_bind_location(zone_id: u32, x: f32, y: f32) -> bool {
    let (c1, c2) = match zone_id {
        // Zones::NORTHKARANA, OASIS, FIELDOFBONE, FIRIONA, FRONTIERMTNS, OVERTHERE, ICECLAD
        13 => ((-234.0, -741.0), (-127.0, -525.0)),
        37 => ((90.0, 656.0), (-58.0, 471.0)),
        78 => ((265.0, -2213.0), (-506.0, -1255.0)),
        84 => ((1065.0, -2609.0), (3511.0, -4534.0)),
        92 => ((1554.0, -2106.0), (1206.0, -2333.0)),
        93 => ((3937.0, 3614.0), (2034.0, 2324.0)),
        110 => ((3937.0, 3614.0), (510.0, 5365.0)),
        _ => return false,
    };
    // IsWithinAxisAlignedBox: either corner order
    let within = |v: f32, a: f32, b: f32| v >= a.min(b) && v <= a.max(b);
    within(x, c1.0, c2.0) && within(y, c1.1, c2.1)
}

impl Server {
    /// Client::SetBindPoint(0, to_zone, to_instance, location) of a script: `to_zone` -1 is the current zone and
    /// position; else the given zone, instance and x, y, z (the heading stays the one of the client, as the C++).
    /// With `heading` it is Client::SetBindPoint2: the bind takes that heading.
    pub(crate) async fn set_bind_point_to(
        &mut self,
        id: u16,
        to_zone: i32,
        to_instance: u32,
        loc: [f32; 3],
        heading: Option<f32>,
    ) {
        if to_zone == -1 {
            return self.set_bind_point(id, 0).await;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let heading = heading.unwrap_or(c.position[3]);
        let b = &mut c.pp.binds[0];
        b.zone_id = to_zone as u32;
        b.instance_id = to_instance;
        (b.x, b.y, b.z, b.heading) = (loc[0], loc[1], loc[2], heading);
        let (cid, pp) = (c.character_id, c.pp.clone());
        self.db.save_character_binds(cid, &pp).await;
    }

    /// Client::SetBindPoint(bind_number): to the current zone and position, saved at once
    pub(crate) async fn set_bind_point(&mut self, id: u16, bind_number: i32) {
        let bind_number = if (0..4).contains(&bind_number) {
            bind_number as usize
        } else {
            0
        };
        let Some(z) = self.zone.as_ref() else { return };
        let instance = if z.instance_id != 0 && z.instance_timer.is_none() {
            z.instance_id
        } else {
            0
        };
        let zone_id = z.zone_id;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let pos = c.position;
        let b = &mut c.pp.binds[bind_number];
        b.zone_id = zone_id;
        b.instance_id = instance;
        (b.x, b.y, b.z, b.heading) = (pos[0], pos[1], pos[2], pos[3]);
        let (cid, pp) = (c.character_id, c.pp.clone());
        self.db.save_character_binds(cid, &pp).await;
    }

    /// The OP_Action and OP_Damage the bind affinity sends the target (and a client caster)
    fn bind_affinity_packets(&mut self, target: u16, caster: u16, spell_id: u16) {
        let Some(heading) = self.entity.clients.get(&target).map(|c| c.position[3]) else {
            return;
        };
        // an unknown caster is the target itself
        let source = if self.entity.mob_ref(caster).is_some() {
            caster
        } else {
            target
        };
        let mut action: Action_Struct = pod::zeroed();
        action.target = target;
        action.source = source;
        action.level = 65;
        action.instrument_mod = 10;
        action.hit_heading = heading;
        action.r#type = 231;
        action.spell = spell_id;
        action.effect_flag = 4;
        let mut cd: CombatDamage_Struct = pod::zeroed();
        cd.target = target;
        cd.source = source;
        cd.r#type = 231;
        cd.spellid = spell_id;
        cd.hit_heading = heading;
        let (action, cd) = (pod::bytes(&action).to_vec(), pod::bytes(&cd).to_vec());
        for id in [Some(target), (source != target).then_some(source)]
            .into_iter()
            .flatten()
        {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.queue_connected(OP_Action, action.clone());
                c.queue_connected(OP_Damage, cd.clone());
            }
        }
    }

    /// SpellEffect::BindAffinity for a client target (the other mobs do nothing)
    pub(crate) async fn bind_affinity_effect(
        &mut self,
        target: u16,
        caster: u16,
        entry: &SpellData,
        slot: usize,
    ) {
        let Some(c) = self.entity.clients.get(&target) else {
            return;
        };
        let gm = c.pp.gm != 0;
        let bind_number = entry.formula.base_value[slot] - 1;
        if gm && let Some(c) = self.entity.clients.get_mut(&target) {
            c.message(CHAT_WHITE, "Your GM flag allows you to bind anywhere.");
        }
        if !(gm || self.rules.b("Character:BindAnywhere")) {
            let Some(z) = self.zone.as_ref() else { return };
            let (can_bind, is_city, zone_id) = (z.can_bind, z.is_city, z.zone_id);
            if !can_bind {
                if let Some(c) = self.entity.clients.get_mut(&target) {
                    c.message_string(CHAT_SPELL_FAILURE, CANNOT_BIND);
                }
                return;
            }
            if !is_city {
                let pos = self.entity.clients[&target].position;
                if caster != target && !special_bind_location(zone_id, pos[0], pos[1]) {
                    if let Some(c) = self.entity.clients.get_mut(&target) {
                        c.message_string(CHAT_SPELL_FAILURE, CANNOT_BIND);
                    }
                    return;
                }
            }
        }
        self.bind_affinity_packets(target, caster, entry.id);
        self.set_bind_point(target, bind_number).await;
        // Save()
        self.client_save(target, 0).await;
    }

    /// Client::GoToBind(bind_number): bind 0 lets the zone pick the point (GateToBindPoint),
    /// the others name theirs
    pub(crate) fn go_to_bind_number(&mut self, id: u16, bind_number: u8) {
        let bind_number = if bind_number > 4 { 0 } else { bind_number };
        if bind_number == 0 {
            self.go_to_bind(id);
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let b = c.pp.binds[usize::from(bind_number)];
        self.move_pc(id, b.zone_id, b.instance_id, [b.x, b.y, b.z, b.heading]);
    }

    /// Mob::Gate: a client goes to the bind; an NPC says it gates, goes to its spawn point and
    /// heals when `NPC:NPCHealOnGate` says so
    pub(crate) fn gate(&mut self, id: u16, bind_number: u8) {
        if self.entity.clients.contains_key(&id) {
            self.go_to_bind_number(id, bind_number);
            return;
        }
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let (spawn, name) = (n.spawn_point, self.clean_name(id));
        if let Some(from) = self.combat_body(id) {
            let range = self.rules.i("Range:SpellMessages") as f32;
            self.message_close_string(from, range, CHAT_SPELLS, GATES, &[&name]);
        }
        self.gm_move_npc(id, spawn);
        let (on, amount) = (
            self.rules.b("NPC:NPCHealOnGate"),
            f64::from(self.rules.r("NPC:NPCHealOnGateAmount")),
        );
        if let Some(n) = self.entity.npcs.get_mut(&id)
            && on
            && n.max_hp > 0
            && (n.current_hp as f64 / n.max_hp as f64) * 100.0 <= amount
        {
            n.current_hp = (n.max_hp as f64 * (amount / 100.0)) as i64;
        }
    }

    /// SpellEffect::Gate: the target gates to the bind of the limit value unless it has a
    /// translocational anchor; the caster hears the failure
    pub(crate) fn gate_effect(
        &mut self,
        target: u16,
        caster: u16,
        entry: &SpellData,
        slot: usize,
        effect_value: i32,
    ) {
        if self.has_buff_effect(target, SE_ANTI_GATE) {
            return;
        }
        let roll =
            FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()).roll(effect_value);
        if roll {
            self.gate(target, (entry.limit_value[slot] - 1) as u8);
        } else if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string(CHAT_SPELL_FAILURE, GATE_FAIL);
        }
    }

    /// An NPC hit by a teleport that names another zone leaves (a pet of a client stays)
    fn teleport_npc_leaves(&self, target: u16) -> bool {
        self.entity.npcs.get(&target).is_some_and(|n| {
            !n.pet
                .as_ref()
                .is_some_and(|p| self.entity.clients.contains_key(&p.owner))
        })
    }

    /// SpellEffect::Teleport, Teleport2, Succor and GateCastersBindpoint
    pub(crate) async fn teleport_effect(
        &mut self,
        target: u16,
        caster: u16,
        entry: &SpellData,
        slot: usize,
        effect: i32,
    ) {
        let b = entry.formula.base_value;
        // the spell's y, x, z and heading
        let [x, y, z, heading] = [b[1] as f32, b[0] as f32, b[2] as f32, b[3] as f32];
        let same = entry.teleport_zone == "same";
        let is_client = self.entity.clients.contains_key(&target);
        let cur_zone = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let instance = self.zone.as_ref().map_or(0, |z| z.instance_id);
        if !same
            && !is_client
            && self.entity.npcs.contains_key(&target)
            && self.store.zone_id(&entry.teleport_zone) != cur_zone
        {
            // not the zone the NPC is in
            if self.teleport_npc_leaves(target) {
                self.npc_depop(target, false).await;
            }
            return;
        }
        if effect == SE_GATE_CASTERS_BINDPOINT && self.entity.clients.contains_key(&caster) {
            // Teleport Bind uses the caster's bind point
            let mut index = entry.formula.base_value[slot] - 1;
            if !(0..=4).contains(&index) {
                index = 0;
            }
            let bind = self.entity.clients[&caster].pp.binds[index as usize];
            if is_client {
                self.move_pc(
                    target,
                    bind.zone_id,
                    0,
                    [bind.x, bind.y, bind.z, bind.heading],
                );
            }
            return;
        }
        if effect == SE_SUCCOR && is_client {
            let fail = self.rules.i("Spells:SuccorFailChance");
            if FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()).roll(fail) {
                if let Some(c) = self.entity.clients.get_mut(&target) {
                    c.message_string(CHAT_SPELL_FAILURE, SUCCOR_FAIL);
                }
                return;
            }
        }
        if is_client {
            if same {
                if effect == SE_SUCCOR {
                    if self.rules.b("Spells:EvacClearCharmPet")
                        && let Some(pet) = self.pet_of(target)
                        && self
                            .entity
                            .npcs
                            .get(&pet)
                            .and_then(|n| n.pet.as_ref())
                            .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED)
                    {
                        self.buff_fade_charm(pet);
                    }
                    self.move_pc_mode(
                        target,
                        cur_zone,
                        instance,
                        [x, y, z, heading],
                        ZoneMode::EvacToSafeCoords,
                    );
                } else {
                    self.move_pc(target, cur_zone, instance, [x, y, z, heading]);
                }
            } else {
                let zone = self.store.zone_id(&entry.teleport_zone);
                self.move_pc(target, zone, 0, [x, y, z, heading]);
            }
        } else if same {
            // GMMove (an NPC; a client-owned pet is moved too)
            self.gm_move_npc(target, [x, y, z, heading]);
        }
        // spell_effects.cpp:581, inside the `if (IsClient())` of :544: not a bot or another NPC
        if is_client
            && same
            && effect == SE_SUCCOR
            && self.rules.b("Spells:EvacClearAggroInSameZone")
        {
            self.clear_aggro(target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_rof2::ops::OP_RequestClientZoneChange;

    fn spell(id: u16, effect: i32, base: i32) -> SpellData {
        let mut sp = SpellData::from_row(SpellsNew::default(), id);
        sp.formula.effect_id = [254; 12];
        sp.formula.effect_id[0] = effect;
        sp.formula.formula[0] = 100;
        sp.formula.detrimental = false;
        sp.formula.base_value[0] = base;
        sp
    }

    fn fixture() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut ids = [0u16; 2];
        for (i, id) in ids.iter_mut().enumerate() {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = format!("Bind{i}").into_bytes();
            c.position = [10.0, 20.0, 30.0, 40.0];
            *id = s.entity.add_client(c);
        }
        (s, ids[0], ids[1])
    }

    fn zone(s: &mut Server, can_bind: bool, is_city: bool) {
        let z = s.zone.as_mut().unwrap();
        (z.can_bind, z.is_city) = (can_bind, is_city);
    }

    async fn land(s: &mut Server, caster: u16, target: u16, sp: SpellData) {
        s.spells.insert_for_test(sp.clone());
        let m = s.spell_mob(caster).unwrap();
        s.land_spell(caster, target, &m, &sp).await;
    }

    fn bind(s: &mut Server, id: u16, n: usize) -> (u32, [f32; 4]) {
        let b = s.cl(id).unwrap().pp.binds[n];
        (b.zone_id, [b.x, b.y, b.z, b.heading])
    }

    fn sent(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> usize {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .count()
    }

    #[tokio::test]
    async fn bind_affinity_in_a_city_sets_the_bind_and_tells_the_client() {
        let (mut s, a, _) = fixture();
        zone(&mut s, true, true);
        land(&mut s, a, a, spell(2049, SE_BIND_AFFINITY, 1)).await;
        assert_eq!(bind(&mut s, a, 0), (2, [10.0, 20.0, 30.0, 40.0]));
        assert_eq!(sent(&mut s, a, OP_Action), 2); // the cast's own and the bind's
        assert_eq!(sent(&mut s, a, OP_Damage), 1);
        // the second slot comes from the base value
        s.cl(a).unwrap().position = [1.0, 2.0, 3.0, 4.0];
        land(&mut s, a, a, spell(2050, SE_BIND_AFFINITY, 2)).await;
        assert_eq!(bind(&mut s, a, 1), (2, [1.0, 2.0, 3.0, 4.0]));
        assert_eq!(bind(&mut s, a, 0).1, [10.0, 20.0, 30.0, 40.0]);
    }

    /// SpellOnTarget (zone/spells.cpp:4002 and 4647): the action goes out with effect_flag 0 and, when the spell
    /// succeeds, again with effect_flag 4 to the target and the caster.
    #[tokio::test]
    async fn a_landed_spell_sends_the_action_twice_the_second_with_the_success_flag() {
        let (mut s, a, _) = fixture();
        zone(&mut s, true, false);
        land(&mut s, a, a, spell(2051, 1, 5)).await;
        let flags: Vec<u8> = s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_Action)
            .map(|(_, b)| b[30]) // effect_flag of the emu struct (38 in the RoF2 one)
            .collect();
        assert_eq!(flags, [0, 4]);
    }

    /// SpellOnTarget (zone/spells.cpp:4681): "the complete sequence is 2 actions and 1 damage message": a spell that is
    /// no lifetap, bind affinity or damage spell also sends an OP_Damage of the spell with no damage to the clients
    /// near the target, unless their "PC spells" filter hides it. Before, the buffs, heals and utility spells
    /// (and every AA among them) sent the two actions only.
    #[tokio::test]
    async fn a_landed_spell_that_does_no_damage_sends_the_spell_message_packet() {
        let (mut s, a, b) = fixture();
        zone(&mut s, true, false);
        land(&mut s, a, a, spell(2051, 1, 5)).await;
        let msg: Vec<_> = s
            .cl(b)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_Damage)
            .map(|(_, p)| (p[0..2].to_vec(), p[2..4].to_vec(), p[4], p[5..7].to_vec()))
            .collect();
        // target a, source a, type 231, spell 2051
        assert_eq!(
            msg,
            [(
                a.to_le_bytes().to_vec(),
                a.to_le_bytes().to_vec(),
                0xe7,
                2051u16.to_le_bytes().to_vec()
            )]
        );
        // a damage spell reports its damage itself
        s.cl(b).unwrap().outbox.clear();
        land(&mut s, a, a, spell(2052, 0, -5)).await;
        assert!(
            !s.cl(b).unwrap().outbox.iter().any(|(o, p)| *o == OP_Damage
                && p[5..7] == 2052u16.to_le_bytes()
                && p[7..11] == [0; 4]),
            "no empty spell message for a damage spell"
        );
        // the filter
        s.cl(b).unwrap().outbox.clear();
        s.cl(b).unwrap().filters[crate::filtered_msgs::F_PC_SPELLS] = crate::live_opcodes::HIDE;
        land(&mut s, a, a, spell(2053, 1, 5)).await;
        assert_eq!(sent(&mut s, b, OP_Damage), 0);
    }

    /// SpellOnTarget (zone/spells.cpp:3957-4021): "Actual cast action - this causes the caster animation and the
    /// particles around the target. we do this first, that way we get the particles even if the spell doesn't land":
    /// a buff the target is too low a level for ("Your spell is too powerful for your intended target.") still
    /// sends the action with effect_flag 0, and no second one. Before, the action went out only for a spell that got
    /// past the level restriction.
    #[tokio::test]
    async fn a_buff_that_is_too_powerful_for_the_target_still_shows_the_cast_action() {
        let (mut s, a, b) = fixture();
        zone(&mut s, true, false);
        s.cl(a).unwrap().level = 70;
        s.cl(b).unwrap().level = 1;
        let mut sp = spell(2060, 1, 5);
        sp.formula.target_type = 5;
        sp.formula.good_effect = 1;
        sp.formula.buff_duration_formula = 1;
        sp.formula.buff_duration = 10;
        sp.formula.classes = [70; 16];
        land(&mut s, a, b, sp).await;
        let flags: Vec<u8> = s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_Action)
            .map(|(_, p)| p[30])
            .collect();
        assert_eq!(flags, [0]);
        let hit = s.cl(b).unwrap().buffs.slots.iter().flatten().count();
        assert_eq!(hit, 0, "the buff did not land");
    }

    /// SpellOnTarget, "check for AE_Undead" (zone/spells.cpp:4297): an undead area spell (target type 24) lands on
    /// undead, summoned undead and vampires only. Before, it landed on whatever stood in the area (a human NPC, a
    /// player), mesmerizing it and turning the zone's mobs on the caster.
    #[tokio::test]
    async fn an_undead_area_spell_lands_on_undead_only() {
        let (mut s, a, b) = fixture();
        zone(&mut s, true, false);
        let mut sp = spell(2061, 1, 5);
        sp.formula.target_type = 24;
        sp.formula.buff_duration_formula = 1;
        sp.formula.buff_duration = 10;
        for (body, lands) in [(1u8, false), (3, true), (8, true), (12, true)] {
            s.cl(b).unwrap().mob.bodytype = body;
            s.cl(b).unwrap().buffs.slots.clear();
            land(&mut s, a, b, sp.clone()).await;
            let got = s.cl(b).unwrap().buffs.slots.iter().flatten().count();
            assert_eq!(got == 1, lands, "body type {body}");
        }
    }

    #[tokio::test]
    async fn bind_affinity_outside_a_city_needs_the_caster_to_be_the_target() {
        let (mut s, a, b) = fixture();
        zone(&mut s, true, false);
        land(&mut s, b, a, spell(2049, SE_BIND_AFFINITY, 1)).await;
        assert_eq!(bind(&mut s, a, 0).0, 0, "another caster, no special place");
        land(&mut s, a, a, spell(2049, SE_BIND_AFFINITY, 1)).await;
        assert_eq!(bind(&mut s, a, 0).0, 2);
        // the other client is told too when it casts on a bindable target
        zone(&mut s, true, true);
        land(&mut s, b, a, spell(2051, SE_BIND_AFFINITY, 1)).await;
        assert!(sent(&mut s, b, OP_Damage) >= 1);
    }

    #[tokio::test]
    async fn bind_affinity_refused_where_binding_is_not_allowed_except_for_a_gm() {
        let (mut s, a, _) = fixture();
        zone(&mut s, false, false);
        land(&mut s, a, a, spell(2049, SE_BIND_AFFINITY, 1)).await;
        assert_eq!(bind(&mut s, a, 0).0, 0);
        assert_eq!(sent(&mut s, a, OP_Damage), 0);
        s.cl(a).unwrap().pp.gm = 1;
        land(&mut s, a, a, spell(2049, SE_BIND_AFFINITY, 1)).await;
        assert_eq!(bind(&mut s, a, 0).0, 2);
        s.cl(a).unwrap().pp.gm = 0;
        s.cl(a).unwrap().pp.binds[0].zone_id = 0;
        s.rules.set("Character:BindAnywhere", "true");
        land(&mut s, a, a, spell(2049, SE_BIND_AFFINITY, 1)).await;
        assert_eq!(bind(&mut s, a, 0).0, 2);
    }

    #[test]
    fn special_bind_boxes() {
        assert!(special_bind_location(13, -200.0, -600.0));
        assert!(!special_bind_location(13, 0.0, 0.0));
        assert!(special_bind_location(37, 0.0, 500.0)); // corners in either order
        assert!(!special_bind_location(2, -200.0, -600.0));
    }

    #[tokio::test]
    async fn gate_goes_to_the_bind_and_the_anchor_stops_it() {
        let (mut s, a, _) = fixture();
        s.cl(a).unwrap().pp.binds[0].zone_id = 9;
        let mut gate = spell(1217, SE_GATE, 100);
        gate.limit_value[0] = 1;
        land(&mut s, a, a, gate.clone()).await;
        assert_eq!(sent(&mut s, a, OP_RequestClientZoneChange), 1);
        assert_eq!(s.cl(a).unwrap().zone_mode, ZoneMode::GateToBindPoint);
        // a second bind: the point itself
        s.cl(a).unwrap().pp.binds[1].zone_id = 7;
        s.cl(a).unwrap().pp.binds[1].x = 5.0;
        gate.limit_value[0] = 2;
        land(&mut s, a, a, gate).await;
        assert_eq!(s.cl(a).unwrap().zone_summon_location[0], 5.0);
        assert_eq!(s.cl(a).unwrap().zonesummon_id, 7);
    }

    #[tokio::test]
    async fn a_gate_asks_the_client_to_zone_to_the_exact_bind_point() {
        let (mut s, a, _) = fixture();
        s.cl(a).unwrap().pp.binds[0].zone_id = 9;
        (
            s.cl(a).unwrap().pp.binds[0].x,
            s.cl(a).unwrap().pp.binds[0].y,
        ) = (7.5, 8.5);
        (
            s.cl(a).unwrap().pp.binds[0].z,
            s.cl(a).unwrap().pp.binds[0].heading,
        ) = (9.5, 64.0);
        let mut gate = spell(1217, SE_GATE, 100);
        gate.limit_value[0] = 1;
        s.cl(a).unwrap().position[3] = 17.0;
        land(&mut s, a, a, gate).await;
        let c = s.cl(a).unwrap();
        // zone, instance, y, x, z, heading
        let (_, b) = c
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_RequestClientZoneChange)
            .unwrap();
        assert_eq!(b[..2], 9u16.to_le_bytes());
        assert_eq!(b[4..8], 8.5f32.to_le_bytes());
        assert_eq!(b[8..12], 7.5f32.to_le_bytes());
        assert_eq!(b[12..16], 9.5f32.to_le_bytes());
        // ZonePC: the destination is the bind and the server's position moves there
        assert_eq!(c.zone_mode, ZoneMode::GateToBindPoint);
        assert_eq!(c.zone_summon_location, [7.5, 8.5, 9.5, 64.0]);
        // (`m_Position.x/y/z` only: the heading stays, the success action of the gate carries it)
        assert_eq!(c.position, [7.5, 8.5, 9.5, 17.0]);
    }

    #[tokio::test]
    async fn teleport_and_succor_move_in_the_zone_and_succor_may_fail() {
        let (mut s, a, _) = fixture();
        let mut tp = spell(1000, SE_TELEPORT, 11); // y
        tp.teleport_zone = "same".into();
        tp.formula.base_value[1] = 22; // x
        tp.formula.base_value[2] = 33;
        tp.formula.base_value[3] = 44;
        land(&mut s, a, a, tp.clone()).await;
        assert_eq!(
            s.cl(a).unwrap().zone_summon_location,
            [22.0, 11.0, 33.0, 44.0]
        );
        assert_eq!(s.cl(a).unwrap().zone_mode, ZoneMode::ZoneSolicited);
        let mut sc = tp.clone();
        sc.id = 1001;
        sc.formula.effect_id[0] = SE_SUCCOR;
        s.rules.set("Spells:SuccorFailChance", "100");
        land(&mut s, a, a, sc.clone()).await;
        assert_eq!(
            sent(&mut s, a, OP_RequestClientZoneChange),
            1,
            "the portal collapsed"
        );
        s.rules.set("Spells:SuccorFailChance", "0");
        land(&mut s, a, a, sc).await;
        assert_eq!(s.cl(a).unwrap().zone_mode, ZoneMode::EvacToSafeCoords);
        // another zone
        let mut far = tp;
        far.id = 1002;
        far.teleport_zone = "qeynos".into();
        land(&mut s, a, a, far).await;
        assert_eq!(s.cl(a).unwrap().zone_mode, ZoneMode::ZoneSolicited);
    }

    #[tokio::test]
    async fn teleport_bind_uses_the_casters_bind_and_home_city_the_fifth() {
        let (mut s, a, b) = fixture();
        {
            let c = s.cl(b).unwrap();
            c.pp.binds[0].zone_id = 12;
            c.pp.binds[0].x = 9.0;
        }
        land(&mut s, b, a, spell(1100, SE_GATE_CASTERS_BINDPOINT, 1)).await;
        assert_eq!(s.cl(a).unwrap().zonesummon_id, 12);
        assert_eq!(s.cl(a).unwrap().zone_summon_location[0], 9.0);
        s.cl(a).unwrap().pp.binds[4].zone_id = 3;
        land(&mut s, a, a, spell(1101, SE_GATE_TO_HOME_CITY, 0)).await;
        assert_eq!(s.cl(a).unwrap().zonesummon_id, 3);
    }
}
