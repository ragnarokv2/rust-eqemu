//! States a buff puts its target in, and the summons (spell_effects.cpp `Mob::SpellEffect` and
//! `Mob::BuffFadeBySlot`, spells.cpp `Mob::CastSpell` and `Mob::SpellOnTarget`, attack.cpp
//! `Mob::CommonDamage`):
//!
//! - Divine Aura (40): no damage (but Cazic Touch and the spells that can be cast sitting), no
//!   spell of another lands, none of one's own but those that can be cast sitting; no attack, no
//!   combat ability, no cast; an NPC turns to those it can hurt first.
//! - Silence (96) and Amnesia (191): no spell, no discipline.
//! - Levitate (57): everybody sees it; a zone may forbid it.
//! - Blind (20): the flag, and the "cure blind" of an instant beneficial spell.
//! - Shadow Step (42) sends an NPC home, Call of the Hero (82), Summon Corpse (91).
//!
//! Not ported: a blind NPC's wandering (`CalculateNewFearpoint`'s blind branch and its checks in
//! the AI), a pulsing song under Divine Aura, the Touch of the Divine duration reset (spell 4789),
//! raids (the group checks see groups only), levitation stripped when entering a zone that
//! forbids it. A GM's invulnerability keeps what it did before (detrimental spells do not land).

use crate::Server;
use crate::client::ZoneMode;
use crate::spell_data::SpellData;

pub(crate) const SE_BLIND: i32 = 20;
pub(crate) const SE_DIVINE_AURA: i32 = 40;
const SE_SHADOW_STEP: i32 = 42;
pub(crate) const SE_LEVITATE: i32 = 57;
const SE_SUMMON_PC: i32 = 82;
const SE_SUMMON_CORPSE: i32 = 91;
pub(crate) const SE_SILENCE: i32 = 96;
pub(crate) const SE_AMNESIA: i32 = 191;

const SPELL_CAZIC_TOUCH: u16 = 982;
/// AppearanceType::FlyMode and its GravityBehavior values
const APPEARANCE_FLY_MODE: u16 = 19;
const GROUND: u32 = 0;
const LEVITATING: u32 = 2;
const LEVITATE_WHILE_RUNNING: u32 = 5;

const CHAT_WHITE: u32 = 0;
const CHAT_LIGHT_BLUE: u32 = 4;
const CHAT_RED: u32 = 13;
const CHAT_SPELLS: u32 = 264;
const CHAT_DEFAULT_TEXT: u32 = 273;
const CHAT_SPELL_FAILURE: u32 = 289;

const TARGET_GROUP_MEMBER: u32 = 196;
const SILENCED_STRING: u32 = 207;
const CORPSE_CANT_SENSE: u32 = 262;
const SUMMONING_CORPSE: u32 = 429;
const SUMMONING_CORPSE_OTHER: u32 = 430;
const SPELL_LEVEL_REQ: u32 = 1226;
const PLAYER_SUMMONED: u32 = 1393;
const MELEE_SILENCE: u32 = 5806;
const DIVINE_AURA_NO_ATK: u32 = 12695;

/// The effects `state_effect` acts on as a spell lands.
pub(crate) fn is_state_effect(effect: i32) -> bool {
    matches!(
        effect,
        SE_BLIND | SE_SHADOW_STEP | SE_LEVITATE | SE_SUMMON_PC | SE_SUMMON_CORPSE
    )
}

impl Server {
    /// `Mob::DivineAura`
    pub(crate) fn has_divine_aura(&self, id: u16) -> bool {
        self.entity.mob_ref(id).is_some_and(|m| m.buffs.divine_aura)
    }

    /// `GetInvul() || DivineAura()`: a GM's flag or the buff.
    pub(crate) fn is_invulnerable(&self, id: u16) -> bool {
        self.entity.clients.get(&id).is_some_and(|c| c.gminvul) || self.has_divine_aura(id)
    }

    /// `CommonDamage`'s `ignore_invul`: Cazic Touch and the spells that can be cast sitting hurt
    /// even through Divine Aura.
    pub(crate) fn damage_ignores_invulnerability(&self, spell: Option<u16>) -> bool {
        spell.is_some_and(|id| {
            id == SPELL_CAZIC_TOUCH || self.spells.get(id).is_some_and(|s| s.cast_not_standing)
        })
    }

    /// `Client::Attack`: "You can't attack while invulnerable!" (a GM can).
    pub(crate) fn attack_refused_by_divine_aura(&mut self, id: u16) -> bool {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return false;
        };
        if !c.buffs.divine_aura || c.pp.gm != 0 {
            return false;
        }
        c.message_string(CHAT_DEFAULT_TEXT, DIVINE_AURA_NO_ATK);
        true
    }

    /// `Mob::CastSpell`: the silenced cast no spell, those with amnesia use no discipline, and
    /// under Divine Aura only a spell that can be cast sitting starts. The caster is told why
    /// (nothing is said for Divine Aura).
    pub(crate) fn cast_refused_by_state(&mut self, id: u16, spell: &SpellData) -> bool {
        let Some(b) = self.entity.mob_ref(id).map(|m| &m.buffs) else {
            return false;
        };
        let (silenced, amnesia, aura) = (b.silenced, b.amnesia, b.divine_aura);
        let discipline = self.rules.f().is_discipline(spell.id, &spell.formula);
        let message = if silenced && !discipline {
            Some(SILENCED_STRING)
        } else if amnesia && discipline {
            Some(MELEE_SILENCE)
        } else if aura && !spell.cast_not_standing {
            None
        } else {
            return false;
        };
        if let Some(message) = message
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            c.message_string(CHAT_RED, message);
        }
        true
    }

    /// `Mob::SpellOnTarget`: nothing of another lands on one under Divine Aura, and of their own
    /// only what can be cast sitting. A client caster is told.
    pub(crate) fn spell_blocked_by_divine_aura(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
    ) -> bool {
        if !self.has_divine_aura(target) || (caster == target && spell.cast_not_standing) {
            return false;
        }
        let (who, they) = if caster == target {
            ("yourself".to_string(), "you")
        } else {
            (self.mob_clean_name(target), "they")
        };
        if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message(
                CHAT_WHITE,
                &format!(
                    "Your spell {} has failed to land on {who} because {they} are invulnerable.",
                    spell.name
                ),
            );
        }
        true
    }

    /// One state effect (`i`) of a spell that landed on `target`.
    pub(crate) async fn state_effect(
        &mut self,
        caster: u16,
        target: u16,
        entry: &SpellData,
        i: usize,
        value: i64,
    ) {
        let s = &entry.formula;
        match s.effect_id[i] {
            // 'cure blind'
            SE_BLIND if !s.detrimental && s.buff_duration == 0 => self.cure_blind(caster, target),
            // "see Song of Highsun - sends mob home"; a client's own shadow step is the client's
            SE_SHADOW_STEP if self.entity.npcs.contains_key(&target) => self.gate(target, 0),
            // those who do not get the buff packet see it this way
            SE_LEVITATE => {
                let mode = if entry.limit_value[i] == 1 {
                    LEVITATE_WHILE_RUNNING
                } else {
                    LEVITATING
                };
                self.send_appearance(target, APPEARANCE_FLY_MODE, mode, false);
            }
            SE_SUMMON_PC => self.summon_pc_effect(caster, target),
            SE_SUMMON_CORPSE => self.summon_corpse_effect(caster, target, value).await,
            _ => {}
        }
    }

    /// `BuffFadeBySlot` for Levitate: back on the ground unless another buff still lifts.
    pub(crate) fn state_effects_faded(&mut self, id: u16, spell: &SpellData) {
        if spell.formula.effect_id.contains(&SE_LEVITATE)
            && self.entity.mob_ref(id).is_some()
            && !self.has_buff_effect(id, SE_LEVITATE)
        {
            self.send_appearance(id, APPEARANCE_FLY_MODE, GROUND, true);
        }
    }

    /// The first blinding buff the caster can dispel (`TryDispel` with a level modifier of 1) goes.
    fn cure_blind(&mut self, caster: u16, target: u16) {
        let Some(level) = self.entity.mob_ref(caster).map(|m| m.level) else {
            return;
        };
        let blinding: Vec<(usize, u8)> = self.entity.mob_ref(target).map_or(vec![], |m| {
            m.buffs
                .slots
                .iter()
                .enumerate()
                .filter_map(|(slot, b)| b.as_ref().map(|b| (slot, b)))
                .filter(|(_, b)| {
                    self.spells
                        .get(b.row.spell_id)
                        .is_some_and(|s| s.formula.effect_id.contains(&SE_BLIND))
                })
                .map(|(slot, b)| (slot, b.row.caster_level))
                .collect()
        });
        for (slot, buff_level) in blinding {
            if self.roll(crate::dispels::dispel_chance(level, buff_level, 1)) {
                self.fade_spell_buff(target, slot);
                break;
            }
        }
    }

    /// `IsInSameGroupOrRaidGroup` (groups only)
    pub(crate) fn in_same_group(&self, a: u16, b: u16) -> bool {
        let name = |id| {
            self.entity
                .clients
                .get(&id)
                .map(|c| String::from_utf8_lossy(&c.name).into_owned())
        };
        let (Some(a), Some(b)) = (name(a), name(b)) else {
            return false;
        };
        self.groups
            .get_group_by_client_name(&a)
            .is_some_and(|g| g.members.iter().any(|m| m.name.eq_ignore_ascii_case(&b)))
    }

    /// SE_SummonPC (Call of the Hero): a player of the caster's group comes to the caster, and from
    /// far enough away (`Spells:CallOfTheHeroAggroClearDist`) leaves its aggro behind. An NPC's
    /// summon of a player in its melee range does nothing without `Combat:SummonMeleeRange`.
    fn summon_pc_effect(&mut self, caster: u16, target: u16) {
        let Some(from) = self.combat_body(caster) else {
            return;
        };
        let Some(to) = self.combat_body(target) else {
            return;
        };
        if !self.entity.clients.contains_key(&target) {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message(CHAT_RED, "This spell can only be cast on players.");
            }
            return;
        }
        if self.entity.clients.contains_key(&caster) {
            if !self.in_same_group(caster, target) {
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message_string(CHAT_SPELL_FAILURE, TARGET_GROUP_MEMBER);
                }
                return;
            }
            let clear = self.rules.r("Spells:CallOfTheHeroAggroClearDist");
            let distance = from
                .pos
                .iter()
                .zip(&to.pos)
                .take(3)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f32>()
                .sqrt();
            if clear == 0.0 || distance >= clear {
                if self.rules.b("Spells:EvacClearCharmPet")
                    && let Some(pet) = self.pet_of(target)
                    && self.is_charmed(pet)
                {
                    self.fade_charm(pet);
                }
                self.remove_from_hate_lists(target);
            }
        } else if !self.rules.b("Combat:SummonMeleeRange")
            && self.melee_range(from, to, self.melee_los(from, to))
        {
            return;
        }
        let (zone, instance) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        self.move_pc_mode(target, zone, instance, from.pos, ZoneMode::SummonPC);
        if let Some(c) = self.entity.clients.get_mut(&target) {
            c.message_string(CHAT_SPELLS, PLAYER_SUMMONED);
        }
    }

    /// SE_SummonCorpse: the spell lands on the one who asks, and the corpse is that of the player
    /// they target (their own without one). The owner must be in a group or be the one asking, and
    /// no higher in level than the spell allows.
    async fn summon_corpse_effect(&mut self, caster: u16, target: u16, max_level: i64) {
        let Some(me) = self.entity.clients.get(&target) else {
            return;
        };
        let owner = me
            .combat
            .target
            .filter(|t| self.entity.clients.contains_key(t))
            .unwrap_or(target);
        let Some(o) = self.entity.clients.get(&owner) else {
            return;
        };
        let (name, level) = (o.name.clone(), o.level);
        let text = String::from_utf8_lossy(&name).into_owned();
        // the C++ asks whether the owner is a member of the owner's own group: any group will do
        if self.groups.get_group_by_client_name(&text).is_none() && owner != target {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message(
                    CHAT_RED,
                    "Your target must be a group member for this spell.",
                );
            }
            return;
        }
        if i64::from(level) > max_level {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string_args(
                    CHAT_SPELL_FAILURE,
                    SPELL_LEVEL_REQ,
                    &[max_level.to_string().as_bytes()],
                );
            }
            return;
        }
        // EntityList::GetCorpseByOwner: the first player corpse that bears the name
        let mut corpses: Vec<u16> = self
            .entity
            .corpses
            .iter()
            .filter(|(_, c)| {
                c.player
                    .as_ref()
                    .is_some_and(|p| p.owner.eq_ignore_ascii_case(&name))
            })
            .map(|(&id, _)| id)
            .collect();
        corpses.sort_unstable();
        let Some(&corpse) = corpses.first() else {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message_string(CHAT_LIGHT_BLUE, CORPSE_CANT_SENSE);
            }
            return;
        };
        let Some(c) = self.entity.clients.get_mut(&target) else {
            return;
        };
        let pos = c.position;
        let clean = crate::quest::clean_mob_name(&text);
        if owner == target {
            c.message_string_args(CHAT_LIGHT_BLUE, SUMMONING_CORPSE, &[clean.as_bytes()]);
        } else {
            c.message_string_args(CHAT_LIGHT_BLUE, SUMMONING_CORPSE_OTHER, &[clean.as_bytes()]);
        }
        // Corpse::Summon(client, spell = true): no consent and no distance asked
        if let Some(p) = self
            .entity
            .corpses
            .get_mut(&corpse)
            .and_then(|c| c.player.as_mut())
        {
            p.changed = true;
        }
        self.gm_move_corpse(corpse, [pos[0], pos[1], pos[2]]);
        self.save_player_corpse(corpse).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_rof2::ops::*;
    use std::sync::Arc;

    /// a made-up spell with no resist check: (effect, base value) pairs, a duration in ticks
    fn spell(id: u16, effects: &[(i32, i32)], duration: u32, detrimental: bool) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.name = format!("Spell {id}");
        s.formula.effect_id = [254; 12];
        for (i, &(effect, value)) in effects.iter().enumerate() {
            s.formula.effect_id[i] = effect;
            s.formula.formula[i] = 100;
            s.formula.base_value[i] = value;
        }
        s.formula.buff_duration_formula = if duration > 0 { 3 } else { 0 };
        s.formula.buff_duration = duration;
        s.formula.detrimental = detrimental;
        s.formula.resist_type = 0;
        s.formula.target_type = 5;
        s.formula.mana = 10;
        s
    }

    fn client(s: &mut Server, name: &[u8], at: [f32; 4]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 6;
        c.level = 50;
        c.name = name.to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 100;
        c.max_hp = 1000;
        c.position = at;
        s.entity.add_client(c)
    }

    fn npc(s: &mut Server, at: [f32; 4]) -> u16 {
        s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 30,
                max_hp: 3000,
                current_hp: 3000,
                ..Default::default()
            }),
            0,
            at,
            None,
        ))
    }

    /// a druid "Aaa" at the origin and an NPC next to it
    fn fixture() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut zone = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        zone.can_combat = true;
        zone.spawns.random = Box::new(crate::random::Scripted::new(&[]));
        s.zone = Some(zone);
        s.rules.set("Spells:BaseCritChance", "0");
        let me = client(&mut s, b"Aaa", [0.0; 4]);
        let foe = npc(&mut s, [1.0, 1.0, 0.0, 0.0]);
        (s, me, foe)
    }

    async fn land(s: &mut Server, caster: u16, target: u16, spell: SpellData) {
        let id = spell.id;
        s.spells.insert_for_test(spell);
        let spell = s.spells.get(id).unwrap().clone();
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, target, &mob, &spell).await;
    }

    fn has_buff(s: &Server, id: u16, spell: u16) -> bool {
        s.entity.mob_ref(id).is_some_and(|m| {
            m.buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == spell)
        })
    }

    /// the eqstr ids the client was sent
    fn lines(s: &mut Server, id: u16) -> Vec<u32> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let out = c
            .outbox
            .iter()
            .filter_map(|(op, b)| {
                let at = if *op == OP_SimpleMessage {
                    0
                } else if *op == OP_FormattedMessage {
                    4
                } else {
                    return None;
                };
                Some(u32::from_le_bytes(b[at..at + 4].try_into().unwrap()))
            })
            .collect();
        c.outbox.clear();
        out
    }

    fn said(s: &mut Server, id: u16, text: &str) -> bool {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let found = c
            .outbox
            .iter()
            .any(|(_, b)| b.windows(text.len()).any(|w| w == text.as_bytes()));
        c.outbox.clear();
        found
    }

    /// the fly modes (SpawnAppearance type 19) the client was told of for `who`
    fn fly_modes(s: &mut Server, id: u16, who: u16) -> Vec<u32> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let out = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_SpawnAppearance)
            .filter_map(|(_, b)| {
                let sa =
                    eq_rof2::pod::read::<eq_rof2::structs::emu::SpawnAppearance_Struct>(b).ok()?;
                (sa.spawn_id == who && sa.r#type == APPEARANCE_FLY_MODE).then_some(sa.parameter)
            })
            .collect();
        c.outbox.clear();
        out
    }

    /// where the client was asked to go (x, y, z)
    fn asked(s: &mut Server, id: u16) -> Option<[f32; 3]> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let found = c
            .outbox
            .iter()
            .find(|(op, _)| *op == OP_RequestClientZoneChange)
            .map(|(_, b)| {
                let f = |at: usize| f32::from_le_bytes(b[at..at + 4].try_into().unwrap());
                [f(8), f(4), f(12)]
            });
        c.outbox.clear();
        found
    }

    #[tokio::test]
    async fn divine_aura_keeps_damage_and_spells_away() {
        let (mut s, me, foe) = fixture();
        let mut sitting = spell(5001, &[(0, 30)], 0, false);
        sitting.cast_not_standing = true;
        land(
            &mut s,
            me,
            me,
            spell(5000, &[(SE_DIVINE_AURA, 1)], 3, false),
        )
        .await;
        assert!(s.has_divine_aura(me) && s.is_invulnerable(me));
        let hp = |s: &Server| s.entity.clients[&me].current_hp;
        // a nuke does not land, nor a debuff, and the NPC's own caster hears nothing
        land(&mut s, foe, me, spell(5002, &[(0, -40)], 0, true)).await;
        land(&mut s, foe, me, spell(5003, &[(4, -10)], 20, true)).await;
        assert_eq!(hp(&s), 100);
        assert!(!has_buff(&s, me, 5003));
        // damage that reaches it some other way (a tick of an older spell) does nothing
        s.spell_hit_points(foe, me, -40, 5002, true).await;
        assert_eq!(hp(&s), 100);
        // Cazic Touch goes through
        s.spells
            .insert_for_test(spell(SPELL_CAZIC_TOUCH, &[(0, -40)], 0, true));
        s.spell_hit_points(foe, me, -40, SPELL_CAZIC_TOUCH, false)
            .await;
        assert_eq!(hp(&s), 60);
        // their own heal does not land ("... because you are invulnerable"), one that can be cast
        // sitting does
        s.entity.clients.get_mut(&me).unwrap().outbox.clear();
        land(&mut s, me, me, spell(5004, &[(0, 30)], 0, false)).await;
        assert_eq!(hp(&s), 60);
        assert!(said(&mut s, me, "because you are invulnerable"));
        land(&mut s, me, me, sitting).await;
        assert_eq!(hp(&s), 90);
        // a friend's heal neither
        let friend = client(&mut s, b"Bbb", [2.0, 2.0, 0.0, 0.0]);
        land(&mut s, friend, me, spell(5004, &[(0, 30)], 0, false)).await;
        assert_eq!(hp(&s), 90);
        assert!(said(&mut s, friend, "because they are invulnerable"));
        // no attack and no cast, but for a GM and for what can be cast sitting
        s.entity.clients.get_mut(&me).unwrap().outbox.clear();
        assert!(s.attack_refused_by_divine_aura(me));
        assert_eq!(lines(&mut s, me), [DIVINE_AURA_NO_ATK]);
        let nuke = s.spells.get(5002).unwrap().clone();
        let sitting = s.spells.get(5001).unwrap().clone();
        assert!(s.cast_refused_by_state(me, &nuke));
        assert!(!s.cast_refused_by_state(me, &sitting));
        s.entity.clients.get_mut(&me).unwrap().pp.gm = 1;
        assert!(!s.attack_refused_by_divine_aura(me));
        // when it fades all is as before
        s.fade_buffs_with_effect(me, SE_DIVINE_AURA);
        assert!(!s.has_divine_aura(me) && !s.is_invulnerable(me));
        land(&mut s, foe, me, spell(5002, &[(0, -40)], 0, true)).await;
        assert_eq!(hp(&s), 50);
        assert!(!s.cast_refused_by_state(me, &nuke));
    }

    #[tokio::test]
    async fn an_npc_under_divine_aura_takes_no_melee_and_gives_none() {
        let (mut s, me, foe) = fixture();
        land(
            &mut s,
            foe,
            foe,
            spell(5010, &[(SE_DIVINE_AURA, 1)], 3, false),
        )
        .await;
        assert!(s.is_invulnerable(foe));
        // a spell's damage does nothing
        land(&mut s, me, foe, spell(5011, &[(0, -40)], 0, true)).await;
        assert_eq!(s.entity.npcs[&foe].current_hp, 3000);
        // it does not swing
        s.entity
            .npcs
            .get_mut(&foe)
            .unwrap()
            .combat
            .hate
            .add(me, 100, 0);
        s.entity.npcs.get_mut(&foe).unwrap().combat.target = Some(me);
        for step in 1..20 {
            crate::timer::set_for_test(step * 3000);
            s.npc_melee_tick(foe).await;
        }
        assert_eq!(s.entity.clients[&me].current_hp, 100);
    }

    #[tokio::test]
    async fn the_silenced_cast_nothing_and_amnesia_stops_disciplines() {
        let (mut s, me, foe) = fixture();
        s.spells.insert_for_test(spell(5020, &[(0, -40)], 0, true));
        let mut disc = spell(5021, &[(2, 50)], 3, false);
        disc.formula.mana = 0;
        disc.formula.endurance_cost = 50;
        s.spells.insert_for_test(disc);
        let nuke = s.spells.get(5020).unwrap().clone();
        let disc = s.spells.get(5021).unwrap().clone();
        assert!(!s.cast_refused_by_state(me, &nuke) && !s.cast_refused_by_state(me, &disc));
        // silence: no spell, a discipline still
        land(&mut s, foe, me, spell(5022, &[(SE_SILENCE, 1)], 3, true)).await;
        assert!(s.entity.clients[&me].buffs.silenced);
        s.entity.clients.get_mut(&me).unwrap().outbox.clear();
        assert!(s.cast_refused_by_state(me, &nuke));
        assert_eq!(lines(&mut s, me), [SILENCED_STRING]);
        assert!(!s.cast_refused_by_state(me, &disc));
        s.fade_buffs_with_effect(me, SE_SILENCE);
        assert!(!s.cast_refused_by_state(me, &nuke));
        // amnesia: the other way around
        land(&mut s, foe, me, spell(5023, &[(SE_AMNESIA, 1)], 3, true)).await;
        assert!(s.entity.clients[&me].buffs.amnesia);
        s.entity.clients.get_mut(&me).unwrap().outbox.clear();
        assert!(s.cast_refused_by_state(me, &disc));
        assert_eq!(lines(&mut s, me), [MELEE_SILENCE]);
        assert!(!s.cast_refused_by_state(me, &nuke));
        // a silenced NPC has the flag its cast check reads
        land(&mut s, me, foe, spell(5022, &[(SE_SILENCE, 1)], 3, true)).await;
        assert!(s.entity.npcs[&foe].buffs.silenced);
    }

    #[tokio::test]
    async fn levitation_is_shown_to_the_others_and_ends_with_the_last_buff() {
        let (mut s, me, _) = fixture();
        let other = client(&mut s, b"Bbb", [2.0, 2.0, 0.0, 0.0]);
        land(&mut s, me, me, spell(5030, &[(SE_LEVITATE, 1)], 20, false)).await;
        assert_eq!(fly_modes(&mut s, other, me), [LEVITATING]);
        assert_eq!(fly_modes(&mut s, me, me), [] as [u32; 0]);
        // one that lets its wearer run takes the place of the first (which fades: down, then up)
        let mut running = spell(5031, &[(SE_LEVITATE, 1)], 20, false);
        running.limit_value[0] = 1;
        land(&mut s, me, me, running).await;
        assert!(!has_buff(&s, me, 5030) && has_buff(&s, me, 5031));
        assert_eq!(
            fly_modes(&mut s, other, me),
            [GROUND, LEVITATE_WHILE_RUNNING]
        );
        // it fades: down, and the wearer is told too
        s.entity.clients.get_mut(&me).unwrap().outbox.clear();
        s.fade_buffs_with_effect(me, SE_LEVITATE);
        assert_eq!(fly_modes(&mut s, other, me), [GROUND]);
        assert_eq!(fly_modes(&mut s, me, me), [GROUND]);
    }

    #[tokio::test]
    async fn call_of_the_hero_brings_a_group_member() {
        let (mut s, me, foe) = fixture();
        let far = client(&mut s, b"Bbb", [900.0, 0.0, 0.0, 0.0]);
        let near = client(&mut s, b"Ccc", [50.0, 0.0, 0.0, 0.0]);
        for who in [far, near] {
            s.entity
                .npcs
                .get_mut(&foe)
                .unwrap()
                .combat
                .hate
                .add(who, 100, 0);
        }
        let coth = spell(5040, &[(SE_SUMMON_PC, 1)], 0, false);
        // not in the caster's group
        land(&mut s, me, far, coth.clone()).await;
        assert_eq!(asked(&mut s, far), None);
        assert!(lines(&mut s, me).contains(&TARGET_GROUP_MEMBER));
        // in it: summoned, and from that far away its aggro is left behind
        let mut group = crate::groups::Group::new(1, "Aaa".into());
        for (i, name) in ["Aaa", "Bbb", "Ccc"].into_iter().enumerate() {
            group.add_member(name.into(), i as u32 + 1, false);
        }
        s.groups.groups.insert(1, group);
        s.entity.clients.get_mut(&far).unwrap().outbox.clear();
        land(&mut s, me, far, coth.clone()).await;
        let c = s.entity.clients.get_mut(&far).unwrap();
        assert!(matches!(c.zone_mode, ZoneMode::SummonPC));
        assert!(
            c.outbox
                .iter()
                .any(|(op, b)| *op == OP_SimpleMessage && b[..4] == PLAYER_SUMMONED.to_le_bytes())
        );
        assert_eq!(asked(&mut s, far), Some([0.0, 0.0, 0.0]));
        assert!(!s.entity.npcs[&foe].combat.hate.contains(far));
        // from nearby the hate stays
        land(&mut s, me, near, coth.clone()).await;
        assert_eq!(asked(&mut s, near), Some([0.0, 0.0, 0.0]));
        assert!(s.entity.npcs[&foe].combat.hate.contains(near));
        // it is for players
        s.entity.clients.get_mut(&me).unwrap().outbox.clear();
        land(&mut s, me, foe, coth).await;
        assert!(said(&mut s, me, "This spell can only be cast on players."));
    }

    #[tokio::test]
    async fn summon_corpse_brings_the_corpse_of_the_targeted_player() {
        use crate::death::Corpse;
        use crate::player_corpse::PlayerCorpseData;
        let (mut s, me, _) = fixture();
        let friend = client(&mut s, b"Bbb", [3.0, 3.0, 0.0, 0.0]);
        let corpse_of = |s: &mut Server, owner: &[u8], cid: u32| {
            let corpse = Corpse {
                position: [500.0, 400.0, 30.0, 0.0],
                spawn: crate::pod::zeroed(),
                decay: crate::timer::Timer::new(600_000),
                loot: crate::corpse::CorpseLoot::empty(20, 0),
                player: Some(PlayerCorpseData::for_test(cid, owner)),
            };
            s.add_player_corpse(corpse, None)
        };
        let summon = spell(5050, &[(SE_SUMMON_CORPSE, 60)], 0, false);
        // no corpse of mine here
        land(&mut s, me, me, summon.clone()).await;
        assert_eq!(lines(&mut s, me), [CORPSE_CANT_SENSE]);
        // my own
        let mine = corpse_of(&mut s, b"Aaa", 1);
        land(&mut s, me, me, summon.clone()).await;
        assert_eq!(lines(&mut s, me), [SUMMONING_CORPSE]);
        assert_eq!(s.entity.corpses[&mine].position[..3], [0.0, 0.0, 0.0]);
        // a targeted player who is in no group: refused
        let theirs = corpse_of(&mut s, b"Bbb", 2);
        s.entity.clients.get_mut(&me).unwrap().combat.target = Some(friend);
        land(&mut s, me, me, summon.clone()).await;
        assert!(said(&mut s, me, "Your target must be a group member"));
        assert_eq!(s.entity.corpses[&theirs].position[0], 500.0);
        // in a group: their corpse comes to me
        let mut group = crate::groups::Group::new(1, "Aaa".into());
        group.add_member("Aaa".into(), 1, false);
        group.add_member("Bbb".into(), 2, false);
        s.groups.groups.insert(1, group);
        land(&mut s, me, me, summon).await;
        assert_eq!(lines(&mut s, me), [SUMMONING_CORPSE_OTHER]);
        assert_eq!(s.entity.corpses[&theirs].position[..3], [0.0, 0.0, 0.0]);
        // a spell too weak for the owner's level says so
        s.entity.clients.get_mut(&me).unwrap().combat.target = None;
        land(
            &mut s,
            me,
            me,
            spell(5051, &[(SE_SUMMON_CORPSE, 20)], 0, false),
        )
        .await;
        assert_eq!(lines(&mut s, me), [SPELL_LEVEL_REQ]);
    }

    #[tokio::test]
    async fn blindness_is_a_flag_a_cure_can_lift_and_shadow_step_sends_an_npc_home() {
        let (mut s, me, foe) = fixture();
        land(&mut s, foe, me, spell(5060, &[(SE_BLIND, 1)], 20, true)).await;
        assert!(s.entity.clients[&me].buffs.blind);
        // an instant beneficial spell with the effect is the cure (the roll passes on a low draw)
        land(&mut s, me, me, spell(5061, &[(SE_BLIND, 1)], 0, false)).await;
        assert!(!has_buff(&s, me, 5060));
        assert!(!s.entity.clients[&me].buffs.blind);
        // an NPC that is shadow stepped goes back to where it spawned
        s.entity.npcs.get_mut(&foe).unwrap().position = [300.0, 300.0, 0.0, 0.0];
        land(
            &mut s,
            me,
            foe,
            spell(5062, &[(SE_SHADOW_STEP, 1)], 0, true),
        )
        .await;
        assert_eq!(s.entity.npcs[&foe].position, [1.0, 1.0, 0.0, 0.0]);
    }

    #[tokio::test]
    async fn an_npc_turns_to_those_it_can_hurt() {
        let (mut s, me, foe) = fixture();
        let other = client(&mut s, b"Bbb", [2.0, 2.0, 0.0, 0.0]);
        {
            let n = s.entity.npcs.get_mut(&foe).unwrap();
            n.combat.hate.add(me, 900, 0);
            n.combat.hate.add(other, 50, 0);
        }
        s.scan_npc_aggro();
        assert_eq!(s.entity.npcs[&foe].combat.target, Some(me));
        land(
            &mut s,
            me,
            me,
            spell(5070, &[(SE_DIVINE_AURA, 1)], 3, false),
        )
        .await;
        s.scan_npc_aggro();
        assert_eq!(s.entity.npcs[&foe].combat.target, Some(other));
        // alone on the list it is still the target
        s.entity
            .npcs
            .get_mut(&foe)
            .unwrap()
            .combat
            .hate
            .remove(other);
        s.scan_npc_aggro();
        assert_eq!(s.entity.npcs[&foe].combat.target, Some(me));
    }
}
