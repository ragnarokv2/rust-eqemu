//! Weapon, spell and defensive procs (`attack.cpp`: GetProcChances, GetDefensiveProcChances,
//! TryDefensiveProc, TryCombatProcs, TryWeaponProc, TrySpellProc; `mob.cpp`: ExecWeaponProc,
//! TriggerDefensiveProcs; `spell_effects.cpp`: GetProcID).
//!
//! A client tries its procs every attack tick (`TryCombatProcs` before the rounds of a hand), an NPC after a
//! landed hit (`NPC::Attack`); a defender tries its defensive procs after the attacker's rounds
//! (`TriggerDefensiveProcs`). Weapon procs are the worn weapon's combat proc effect and the ones of its
//! augments; spell procs come from buffs with SE_AddMeleeProc (419), SE_WeaponProc (85), SE_RangedProc (201)
//! and SE_DefensiveProc (323), read off the buffs when the proc is tried (the C++ keeps proc lists that the
//! buffs fill and empty).
//!
//! Not ported: proc limit timers (`proc_reuse_time`), the skill limiter of procs (`PassLimitToSkill`),
//! AA procs (`aabonuses.*Proc`), NPC innate procs (`PermaProcs`), the `ProcChanceSPA` / `SpellProcChance`
//! bonuses, `NumHits` of procs, twinproc, the level override of buff procs, poison procs,
//! the quest event `EVENT_WEAPON_PROC` and the skill procs (`TrySkillProc`).

use std::sync::Arc;

use crate::Server;
use crate::item_data::ItemData;
use crate::item_instance::ItemInstance;
use crate::spell_data::SpellData;

const WEAPON_PROC: i32 = 85;
const RANGED_PROC: i32 = 201;
const DEFENSIVE_PROC: i32 = 323;
const ADD_MELEE_PROC: i32 = 419;
const DIVINE_AURA: i32 = 40;
/// ItemEffectCombatProc
const ITEM_EFFECT_COMBAT_PROC: u8 = 0;
/// PROC_TOOLOW, PROC_PETTOOLOW
const PROC_TOOLOW: u32 = 126;
const PROC_PETTOOLOW: u32 = 127;
const RED: u32 = 13;

pub(crate) const SLOT_PRIMARY: i32 = 13;
pub(crate) const SLOT_SECONDARY: i32 = 14;
pub(crate) const SLOT_RANGE: i32 = 11;

/// A spell proc off a buff: the spell it casts, its chance in percent and the buff's spell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SpellProc {
    pub spell: u16,
    pub chance: i32,
    pub base_spell: u16,
}

impl Server {
    /// `Mob::GetProcID`: the proc's spell id, off by one for a Shadow Knight only spell file entry
    /// (`Spells:SHDProcIDOffByOne`).
    fn proc_id(&self, spell: &SpellData, i: usize) -> u16 {
        let base = spell.formula.base_value[i];
        if !self.rules.b("Spells:SHDProcIDOffByOne") {
            return base as u16;
        }
        let sk = spell.formula.classes[4] < 255;
        let other = spell
            .formula
            .classes
            .iter()
            .enumerate()
            .any(|(x, &l)| x != 4 && l < 255);
        (if sk && !other { base + 1 } else { base }) as u16
    }

    /// The procs of the kind `effects` that the buffs of `id` hold, in slot order.
    pub(crate) fn buff_procs(&self, id: u16, effects: &[i32]) -> Vec<SpellProc> {
        let Some(m) = self.entity.mob_ref(id) else {
            return vec![];
        };
        let mut out = vec![];
        for b in m.buffs.slots.iter().flatten() {
            let Some(sd) = self.spells.get(b.row.spell_id) else {
                continue;
            };
            for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                if effects.contains(&e) {
                    out.push(SpellProc {
                        spell: self.proc_id(sd, i),
                        chance: 100 + sd.limit_value[i],
                        base_spell: b.row.spell_id,
                    });
                }
            }
        }
        out
    }

    /// `GetWeaponSpeedbyHand` in ms: the attack timer of the hand, at least `Combat:MinHastedDelay`.
    fn weapon_speed(&self, id: u16, hand: i32) -> u32 {
        let timers = if let Some(c) = self.entity.clients.get(&id) {
            &c.combat.timers
        } else if let Some(n) = self.entity.npcs.get(&id) {
            &n.combat.timers
        } else {
            return 0;
        };
        let speed = match hand {
            SLOT_PRIMARY => timers.primary.duration(),
            SLOT_SECONDARY => timers.secondary.duration(),
            _ => 0,
        };
        speed.max(self.rules.i("Combat:MinHastedDelay").max(0) as u32)
    }

    /// `Mob::GetProcChances`: the chance (0..1) of one proc try for the hand.
    fn proc_chances(&self, id: u16, bonus: f32, hand: i32) -> f32 {
        let dex = self.spell_mob(id).map_or(0, |m| m.dex) as f32;
        let mut bonus = bonus;
        let mut chance;
        if self.rules.b("Combat:AdjustProcPerMinute") {
            chance = self.weapon_speed(id, hand) as f32 * self.rules.r("Combat:AvgProcsPerMinute")
                / 60000.0;
            bonus += dex * self.rules.r("Combat:ProcPerMinDexContrib");
            chance += chance * bonus / 100.0;
        } else {
            chance = self.rules.r("Combat:BaseProcChance")
                + dex / self.rules.r("Combat:ProcDexDivideBy");
            chance += chance * bonus / 100.0;
        }
        chance
    }

    /// `Mob::GetDefensiveProcChances` for `defender` against the weapon speed of `attacker`'s hand.
    fn defensive_proc_chances(&self, attacker: u16, defender: u16, hand: i32) -> f32 {
        let agi = self.spell_mob(defender).map_or(0, |m| m.agi) as f32;
        let chance = self.weapon_speed(attacker, hand) as f32
            * self.rules.r("Combat:AvgDefProcsPerMinute")
            / 60000.0;
        let bonus = agi * self.rules.r("Combat:DefProcPerMinAgiContrib") / 100.0;
        chance + chance * bonus
    }

    /// `zone->random.Roll(chance)` for a fraction.
    fn proc_roll(&mut self, chance: f32) -> bool {
        self.zone
            .as_mut()
            .is_some_and(|z| z.spawns.random.real(0.0, 1.0) <= f64::from(chance))
    }

    /// `Mob::ExecWeaponProc`: a beneficial proc spell lands on the one who procs, anything else on `on`
    /// (not on a dead client).
    pub(crate) async fn exec_weapon_proc(&mut self, caster: u16, spell: u16, on: u16) {
        let Some(entry) = self.spells.get(spell).cloned() else {
            return;
        };
        if !entry.formula.valid {
            return;
        }
        // ST_TargetsTarget (13) beneficial procs are cast at the target
        if !entry.formula.detrimental && entry.formula.target_type != 13 {
            Box::pin(self.spell_finished(caster, caster, &entry)).await;
        } else if !self.entity.clients.get(&on).is_some_and(|c| c.combat.dead) {
            Box::pin(self.spell_finished(caster, on, &entry)).await;
        }
    }

    /// `Mob::TryDefensiveProc` through `TriggerDefensiveProcs(on, hand, false)`: the target `defender` of
    /// `attacker`'s rounds tries its defensive procs against the attacker.
    pub(crate) async fn trigger_defensive_procs(
        &mut self,
        attacker: u16,
        defender: u16,
        hand: i32,
    ) {
        let procs = self.buff_procs(defender, &[DEFENSIVE_PROC]);
        if procs.is_empty() {
            return;
        }
        let alive = |s: &Server, id: u16| {
            s.entity
                .clients
                .get(&id)
                .is_some_and(|c| !c.combat.dead && c.combat_hp() > 0)
                || s.entity
                    .npcs
                    .get(&id)
                    .is_some_and(|n| !n.p_depop && n.current_hp > 0)
        };
        if !alive(self, attacker) || !alive(self, defender) {
            return;
        }
        let mut chance = self.defensive_proc_chances(attacker, defender, hand);
        if hand == SLOT_SECONDARY {
            chance /= 2.0;
        }
        // 10 percent a level (the modifier) beyond the level gap the attacker is above the defender
        let level = |s: &Server, id: u16| {
            s.entity
                .clients
                .get(&id)
                .map(|c| i32::from(c.level))
                .or_else(|| s.entity.npcs.get(&id).map(|n| i32::from(n.level)))
                .unwrap_or(0)
        };
        let gap = self.rules.i("Spells:DefensiveProcPenaltyLevelGap");
        let diff = level(self, attacker) - level(self, defender);
        let mut penalty = 0.0f32;
        if gap >= 0 && diff > gap {
            penalty = ((diff - gap) as f32
                * self.rules.r("Spells:DefensiveProcPenaltyLevelGapModifier"))
                as i32 as f32;
        }
        chance -= chance * penalty / 100.0;
        if chance < 0.0 {
            return;
        }
        for p in procs {
            let c = chance * (p.chance as f32 / 100.0);
            if self.proc_roll(c) {
                Box::pin(self.exec_weapon_proc(defender, p.spell, attacker)).await;
            }
        }
    }

    /// The procs of a client's attack tick for one hand: its combat procs, then the target's defensive procs.
    pub(crate) async fn client_hand_procs(&mut self, id: u16, on: u16, hand: i32) {
        let inst = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.items.inv.get(hand as i16).cloned());
        Box::pin(self.try_combat_procs(id, on, hand, inst)).await;
        Box::pin(self.trigger_defensive_procs(id, on, hand)).await;
    }

    /// `Mob::TryCombatProcs`: the weapon in `hand` (an item instance for a client).
    pub(crate) async fn try_combat_procs(
        &mut self,
        id: u16,
        on: u16,
        hand: i32,
        inst: Option<ItemInstance>,
    ) {
        if !self.attack_allowed(id, on) {
            return;
        }
        if self.has_buff_effect(id, DIVINE_AURA) {
            return;
        }
        let Some(inst) = inst.filter(|i| !i.is_class_bag()) else {
            // no weapon: only buff procs (hand to hand)
            Box::pin(self.try_spell_proc(id, on, hand, None)).await;
            return;
        };
        let item = inst.item.clone();
        Box::pin(self.try_weapon_proc(id, on, hand, Some(&inst), &item)).await;
        Box::pin(self.try_spell_proc(id, on, hand, Some(&item))).await;
    }

    fn has_buff_effect(&self, id: u16, effect: i32) -> bool {
        self.entity.mob_ref(id).is_some_and(|m| {
            m.buffs.slots.iter().flatten().any(|b| {
                self.spells
                    .get(b.row.spell_id)
                    .is_some_and(|s| s.formula.effect_id.contains(&effect))
            })
        })
    }

    /// `Mob::TryWeaponProc`: the weapon's own combat proc, then (one per weapon with
    /// `Combat:OneProcPerWeapon`) its augments'.
    pub(crate) async fn try_weapon_proc(
        &mut self,
        id: u16,
        on: u16,
        hand: i32,
        inst: Option<&ItemInstance>,
        weapon: &Arc<ItemData>,
    ) {
        let level = self
            .entity
            .clients
            .get(&id)
            .map(|c| i32::from(c.level))
            .or_else(|| self.entity.npcs.get(&id).map(|n| i32::from(n.level)))
            .unwrap_or(0);
        let bonus = self.entity.clients.get(&id).map_or(0.0, |c| {
            crate::bonuses::ItemBonuses::calc(c, &self.rules).proc_chance as f32 / 10.0
        });
        let mut chance = self.proc_chances(id, bonus, hand);
        if hand == SLOT_SECONDARY {
            chance /= 2.0;
        }
        let pet = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.pet.as_ref())
            .map(|p| p.owner);
        let too_low = |s: &mut Server| {
            if let Some(owner) = pet {
                if let Some(c) = s.entity.clients.get_mut(&owner) {
                    c.message_string(RED, PROC_PETTOOLOW);
                }
            } else if let Some(c) = s.entity.clients.get_mut(&id) {
                c.message_string(RED, PROC_TOOLOW);
            }
        };
        let mut proced = false;
        let (effect, kind, level2, rate) = (
            { weapon.Proc.Effect },
            weapon.Proc.Type,
            i32::from(weapon.Proc.Level2),
            { weapon.ProcRate },
        );
        if kind == ITEM_EFFECT_COMBAT_PROC && effect > 1 {
            let wpc = chance * (100.0 + rate as f32) / 100.0;
            if self.proc_roll(wpc) {
                if level2 > level {
                    too_low(self);
                } else {
                    Box::pin(self.exec_weapon_proc(id, effect as u16, on)).await;
                    proced = true;
                }
            }
        }
        // the augments try regardless of the weapon's proc unless one proc per weapon
        let one = self.rules.b("Combat:OneProcPerWeapon");
        if !one {
            proced = false;
        }
        if proced {
            return;
        }
        let Some(inst) = inst else { return };
        for r in 0..6u8 {
            let Some(aug) = inst.augment(r) else { continue };
            let a = aug.item.clone();
            let (effect, kind, level2, rate) =
                ({ a.Proc.Effect }, a.Proc.Type, i32::from(a.Proc.Level2), {
                    a.ProcRate
                });
            if kind == ITEM_EFFECT_COMBAT_PROC && effect > 1 {
                let apc = chance * (100.0 + rate as f32) / 100.0;
                if self.proc_roll(apc) {
                    if level2 > level {
                        too_low(self);
                    } else {
                        Box::pin(self.exec_weapon_proc(id, effect as u16, on)).await;
                        if one {
                            break;
                        }
                    }
                }
            }
        }
    }

    /// `Mob::TrySpellProc`: the buff procs (melee, or ranged for the ranged slot).
    pub(crate) async fn try_spell_proc(
        &mut self,
        id: u16,
        on: u16,
        hand: i32,
        _weapon: Option<&Arc<ItemData>>,
    ) {
        let bonus = 0.0f32;
        let mut chance = self.proc_chances(id, bonus, hand);
        if hand == SLOT_SECONDARY {
            chance /= 2.0;
        }
        let ranged = hand == SLOT_RANGE;
        let procs = self.buff_procs(
            id,
            if ranged {
                &[RANGED_PROC]
            } else {
                &[ADD_MELEE_PROC, WEAPON_PROC]
            },
        );
        let is_pet = self.entity.npcs.get(&id).is_some_and(|n| n.pet.is_some());
        if is_pet && hand != SLOT_PRIMARY {
            // pets only proc spell procs from the primary hand
            return;
        }
        for p in procs {
            let c = chance * (p.chance as f32 / 100.0);
            if self.proc_roll(c) {
                Box::pin(self.exec_weapon_proc(id, p.spell, on)).await;
            }
        }
    }
}

impl Server {
    /// The tail of `NPC::Attack` after a landed hit: the weapon the NPC holds in `hand` procs, then its
    /// buffs' spell procs.
    pub(crate) async fn npc_hit_procs(&mut self, id: u16, on: u16, hand: i32) {
        let weapon = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.equipment.get(hand as usize).cloned().flatten());
        if let Some(w) = &weapon {
            Box::pin(self.try_weapon_proc(id, on, hand, None, w)).await;
        }
        if self.entity.clients.get(&on).is_some_and(|c| !c.combat.dead)
            || self.entity.npcs.get(&on).is_some_and(|n| n.current_hp > 0)
        {
            Box::pin(self.try_spell_proc(id, on, hand, weapon.as_ref())).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    use eq_db_repos::tables::spells_new::SpellsNew;

    use super::*;
    use crate::buffs::Buff;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_instance::Serials;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn world() -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        // every try procs
        s.rules.set("Combat:AvgProcsPerMinute", "1000000");
        s.rules.set("Combat:AvgDefProcsPerMinute", "1000000");
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.class_ = 1;
        c.level = 30;
        c.max_hp = 500;
        c.set_combat_hp(500);
        let client = s.entity.add_client(c);
        let npc = s.add_npc(Npc::new(
            Arc::new(NpcType {
                max_hp: 1000,
                current_hp: 1000,
                level: 30,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ));
        (s, client, npc)
    }

    /// A detrimental single target spell that hits for `damage`.
    fn nuke(id: u16, damage: i32) -> SpellData {
        let mut n = SpellData::from_row(SpellsNew::default(), id);
        n.formula.effect_id = [254; 12];
        // SE_CurrentHPOnce: direct damage
        n.formula.effect_id[0] = 79;
        n.formula.formula[0] = 100;
        n.formula.base_value[0] = -damage;
        n.formula.target_type = 5;
        n.formula.detrimental = true;
        n.formula.classes = [255; 16];
        n
    }

    fn proc_buff(s: &mut Server, id: u16, spell: u16, effect: i32, proc_spell: i32, limit: i32) {
        let mut b = SpellData::from_row(SpellsNew::default(), spell);
        b.formula.effect_id = [254; 12];
        b.formula.effect_id[0] = effect;
        b.formula.base_value[0] = proc_spell;
        b.formula.formula[0] = 100;
        b.limit_value[0] = limit;
        b.formula.classes = [255; 16];
        b.formula.buff_duration = 50;
        s.spells.insert_for_test(b);
        let buffs = s.buffs_mut(id).unwrap();
        buffs.slots.resize_with(4, || None);
        buffs.slots[0] = Some(Buff {
            row: CharacterBuffs {
                spell_id: spell,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
    }

    fn weapon(proc_spell: i32, level2: u8, aug_proc: i32) -> ItemInstance {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 7000;
        d.Slots = 0x7f_ffff;
        d.ItemType = 0;
        d.Proc.Effect = proc_spell;
        d.Proc.Type = ITEM_EFFECT_COMBAT_PROC;
        d.Proc.Level2 = level2;
        d.Delay = 20;
        let mut inst = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
        if aug_proc != 0 {
            let mut a: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            a.ID = 7001;
            a.Proc.Effect = aug_proc;
            a.Proc.Type = ITEM_EFFECT_COMBAT_PROC;
            inst.put_augment(
                0,
                ItemInstance::new(Arc::new(a), 0, &mut Serials::default()),
            );
        }
        inst
    }

    /// A weapon combat proc, an augment one when the weapon has none, and a proc that needs a higher level.
    #[tokio::test]
    async fn weapon_and_augment_procs_fire_and_a_low_level_is_told() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 40));
        s.spells.insert_for_test(nuke(801, 70));
        s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(800, 0, 0)))
            .await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 960, "the weapon proc hit");
        // no proc on the weapon: the augment one
        s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(0, 0, 801)))
            .await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 890);
        // a proc for level 31 and up: no hit, "Your will is not sufficient to command this weapon."
        s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(800, 31, 0)))
            .await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 890);
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(4).any(|w| w == PROC_TOOLOW.to_le_bytes()))
        );
        // chances are real: a proc rate of nothing never procs
        s.rules.set("Combat:AvgProcsPerMinute", "0");
        s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(800, 0, 0)))
            .await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 890);
    }

    /// Spell procs (SE_AddMeleeProc, SE_WeaponProc) of buffs hit the target, a buff chance is 100 plus its
    /// limit value, and a beneficial proc lands on the one who procs.
    #[tokio::test]
    async fn buff_procs_and_beneficial_procs() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 25));
        proc_buff(&mut s, client, 810, ADD_MELEE_PROC, 800, 0);
        s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 975);
        // a limit of -100 never procs
        proc_buff(&mut s, client, 811, WEAPON_PROC, 800, -100);
        s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 975);
        // beneficial: the proc heals the one who procs
        let mut heal = nuke(802, 0);
        heal.formula.detrimental = false;
        heal.formula.base_value[0] = 60;
        s.spells.insert_for_test(heal);
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .set_combat_hp(400);
        proc_buff(&mut s, client, 812, ADD_MELEE_PROC, 802, 0);
        s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 460);
    }

    /// A defender SE_DefensiveProc fires at the attacker after its rounds, not when the attacker is far
    /// above the defender (the level gap penalty), not without the buff.
    #[tokio::test]
    async fn defensive_procs_hit_the_attacker() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 33));
        proc_buff(&mut s, client, 820, DEFENSIVE_PROC, 800, 0);
        s.trigger_defensive_procs(npc, client, SLOT_PRIMARY).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 967,
            "the defender proc hit the attacker"
        );
        // an attacker far above the defender: the penalty (10 percent per level over 6) takes it all
        s.entity.npcs.get_mut(&npc).unwrap().level = 60;
        s.trigger_defensive_procs(npc, client, SLOT_PRIMARY).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 967);
        // a defender with no proc buff does nothing
        let (mut s, client, npc) = world();
        s.trigger_defensive_procs(npc, client, SLOT_PRIMARY).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000);
    }

    /// A landed NPC hit tries the weapon the NPC holds.
    #[tokio::test]
    async fn an_npc_hit_tries_its_weapon_procs() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 30));
        let w = weapon(800, 0, 0);
        s.entity.npcs.get_mut(&npc).unwrap().equipment[SLOT_PRIMARY as usize] =
            Some(w.item.clone());
        s.npc_hit_procs(npc, client, SLOT_PRIMARY).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 470);
    }
}
