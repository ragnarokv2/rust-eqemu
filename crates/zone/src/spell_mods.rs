//! Spell modifiers that ride on buffs and worn items: runes (Mob::RuneAbsorb), damage shields
//! (Mob::DamageShield) and the item focus effects (Mob::GetFocusEffect / CalcFocusEffect).
//!
//! Runes: a buff with SE_Rune (55) absorbs melee damage and one with SE_AbsorbMagicAtt (78) absorbs spell
//! damage, in slot order, until its value is used up; the emptied buff fades. Damage shields: SE_DamageShield
//! (59, a negative base value) and the worn items' damage shield hurt whoever hits the wearer in melee.
//! Focus effects: the worn items' focus spells (`Focus.Effect`) improve a cast: SE_ImprovedDamage (124, 461),
//! SE_ImprovedHeal (125), SE_IncreaseSpellHaste (127, cast time), SE_IncreaseSpellDuration (128),
//! SE_IncreaseRange (129) and SE_ReduceManaCost (132), restricted by the limit effects 134-144; the best item
//! wins (the most negative for a reduction).
//!
//! Not ported: spell and AA focus effects, the focus effects of augments, `SpellCritChance` /
//! `CriticalSpellChance` critical spells (nothing computes them: eq-formulas has only the melee critical
//! hit), rune messages, damage shield messages and their packet, the `DOT` rune (`dot_rune`), the hit
//! counters (`numhits`), damage shield `SE_DamageShield` from AA, reflected damage shields of NPC spells.

use eq_formulas::Mob;
use eq_formulas::spells::focus;

use crate::Server;
use crate::buffs::Buff;
use crate::combat::FormulaRandom;
use crate::spell_data::SpellData;

const RUNE: i32 = 55;
const DAMAGE_SHIELD: i32 = 59;
const ABSORB_MAGIC: i32 = 78;

const IMPROVED_DAMAGE: i32 = 124;
const IMPROVED_HEAL: i32 = 125;
const INCREASE_SPELL_HASTE: i32 = 127;
const INCREASE_SPELL_DURATION: i32 = 128;
const INCREASE_RANGE: i32 = 129;
const REDUCE_MANA_COST: i32 = 132;
const IMPROVED_DAMAGE2: i32 = 461;

/// The kinds of focus a cast asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusKind {
    Damage,
    Heal,
    Haste,
    Duration,
    Range,
    ManaCost,
}

impl FocusKind {
    fn effects(self) -> &'static [i32] {
        match self {
            FocusKind::Damage => &[IMPROVED_DAMAGE, IMPROVED_DAMAGE2],
            FocusKind::Heal => &[IMPROVED_HEAL],
            FocusKind::Haste => &[INCREASE_SPELL_HASTE],
            FocusKind::Duration => &[INCREASE_SPELL_DURATION],
            FocusKind::Range => &[INCREASE_RANGE],
            FocusKind::ManaCost => &[REDUCE_MANA_COST],
        }
    }
}

/// Do the limit effects (134-144) of a focus spell allow `target` (CalcFocusEffect's limit switch)? `level` is
/// the caster's level of the target spell.
pub fn focus_allows(focus: &SpellData, target: &SpellData, level: i32) -> bool {
    let f = &focus.formula;
    let t = &target.formula;
    // include limits of one kind pass when any of them matches; exclude limits fail on a match
    let (mut resist_inc, mut resist_ok) = (false, false);
    let (mut target_inc, mut target_ok) = (false, false);
    let (mut effect_inc, mut effect_ok) = (false, false);
    let (mut spell_inc, mut spell_ok) = (false, false);
    let instant = t.buff_duration == 0;
    for i in 0..f.effect_id.len() {
        let base = f.base_value[i];
        match f.effect_id[i] {
            134 if level > base => return false,
            135 => {
                if base > 0 {
                    resist_inc = true;
                    resist_ok |= t.resist_type == base;
                } else if t.resist_type == -base {
                    return false;
                }
            }
            136 => {
                if base > 0 {
                    target_inc = true;
                    target_ok |= t.target_type == base;
                } else if t.target_type == -base {
                    return false;
                }
            }
            137 => {
                let has = |e: i32| t.effect_id.contains(&e);
                if base > 0 {
                    effect_inc = true;
                    effect_ok |= has(base);
                } else if has(-base) {
                    return false;
                }
            }
            138 => {
                // 0 = detrimental only, 1 = beneficial only
                if (base == 0) != t.detrimental {
                    return false;
                }
            }
            139 => {
                if base > 0 {
                    spell_inc = true;
                    spell_ok |= i32::from(target.id) == base;
                } else if i32::from(target.id) == -base {
                    return false;
                }
            }
            140 if i64::from(t.buff_duration) < i64::from(base) => return false,
            141 => {
                // 0 = not on instant spells, 1 = only on instant spells
                if (base == 1) != instant {
                    return false;
                }
            }
            142 if level < base => return false,
            143 if i64::from(t.cast_time) < i64::from(base) => return false,
            144 if i64::from(t.cast_time) > i64::from(base) => return false,
            _ => {}
        }
    }
    (!resist_inc || resist_ok)
        && (!target_inc || target_ok)
        && (!effect_inc || effect_ok)
        && (!spell_inc || spell_ok)
}

impl Server {
    /// Mob::GetFocusEffect for the worn items of a client: the best value of `kind` for casting `spell`.
    pub(crate) fn focus_effect(&mut self, caster: u16, kind: FocusKind, spell: &SpellData) -> i32 {
        if self.rules.b("Items:DisableSpellFocusEffects") {
            return 0;
        }
        let Some(c) = self.entity.clients.get(&caster) else {
            return 0;
        };
        let class = usize::from(c.class_);
        let level = class
            .checked_sub(1)
            .and_then(|i| spell.formula.classes.get(i))
            .map_or(255, |&l| i32::from(l));
        let mut focus_ids = vec![];
        for inst in c.items.inv.worn.values() {
            let id = { inst.item.Focus.Effect };
            if id > 0 {
                focus_ids.push(id as u16);
            }
        }
        let mut best = 0i32;
        for id in focus_ids {
            let Some(fs) = self.spells.get(id).cloned() else {
                continue;
            };
            if !focus_allows(&fs, spell, level) {
                continue;
            }
            for (i, &e) in fs.formula.effect_id.iter().enumerate() {
                if !kind.effects().contains(&e) {
                    continue;
                }
                let base = fs.formula.base_value[i];
                let limit = fs.formula.max_value[i];
                // a base and a limit give a random value in between (SE_ImprovedDamage, ReduceManaCost)
                let v = if limit > base
                    && matches!(e, IMPROVED_DAMAGE | IMPROVED_DAMAGE2 | REDUCE_MANA_COST)
                {
                    self.zone
                        .as_mut()
                        .map_or(base, |z| z.spawns.random.int(base, limit))
                } else {
                    base
                };
                if v.abs() > best.abs() {
                    best = v;
                }
            }
        }
        best
    }

    /// The caster's `Mob` for casting `spell`: the focus inputs the formulas read (cast time, duration, range, mana cost).
    pub(crate) fn spell_mob_for(&mut self, id: u16, spell: &SpellData) -> Option<Mob> {
        let mut m = self.spell_mob(id)?;
        if m.is_client {
            m.focus[focus::SPELL_HASTE] = i64::from(self.focus_effect(id, FocusKind::Haste, spell));
            m.focus[focus::SPELL_DURATION] =
                i64::from(self.focus_effect(id, FocusKind::Duration, spell));
            m.focus[focus::RANGE] = i64::from(self.focus_effect(id, FocusKind::Range, spell));
            m.focus[focus::MANA_COST] =
                i64::from(self.focus_effect(id, FocusKind::ManaCost, spell));
        }
        Some(m)
    }

    /// The SE_Rune / SE_AbsorbMagicAtt amounts of a new buff (`melee_rune`, `magic_rune`).
    pub(crate) fn init_buff_runes(&mut self, buff: &mut Buff, spell: &SpellData, target: &Mob) {
        let Some(z) = self.zone.as_mut() else { return };
        let mut rng = FormulaRandom(z.spawns.random.as_mut());
        for (i, &e) in spell.formula.effect_id.iter().enumerate() {
            if e == RUNE || e == ABSORB_MAGIC {
                let v =
                    crate::buffs::value(target, &spell.formula, i, buff, &mut rng).max(0) as u32;
                if e == RUNE {
                    buff.row.melee_rune = v;
                } else {
                    buff.row.magic_rune = v;
                }
            }
        }
    }

    /// Mob::RuneAbsorb: the damage left after the runes took their share. `magic` = a spell hit.
    pub(crate) fn rune_absorb(&mut self, target: u16, damage: i64, magic: bool) -> i64 {
        if damage <= 0 {
            return damage;
        }
        let Some(buffs) = self.buffs_mut(target) else {
            return damage;
        };
        let mut left = damage;
        let mut faded = vec![];
        for (slot, b) in buffs.slots.iter_mut().enumerate() {
            let Some(b) = b else { continue };
            let rune = if magic {
                &mut b.row.magic_rune
            } else {
                &mut b.row.melee_rune
            };
            if *rune == 0 || left <= 0 {
                continue;
            }
            let take = left.min(i64::from(*rune));
            *rune -= take as u32;
            left -= take;
            if *rune == 0 && b.row.melee_rune == 0 && b.row.magic_rune == 0 {
                faded.push(slot);
            }
        }
        for slot in faded {
            self.fade_spell_buff(target, slot);
        }
        left
    }

    /// Mob::DamageShield: what the defender's buffs and items hurt an attacker with, and the spell it is
    /// credited to.
    pub(crate) fn damage_shield_amount(&mut self, defender: u16) -> Option<(i64, u16)> {
        let mob = self.spell_mob(defender)?;
        let mut total = 0i64;
        let mut credit = 0xFFFFu16;
        if let Some(z) = self.zone.as_mut() {
            let buffs = self
                .entity
                .clients
                .get(&defender)
                .map(|c| &c.buffs)
                .or_else(|| self.entity.npcs.get(&defender).map(|n| &n.buffs))?;
            let mut rng = FormulaRandom(z.spawns.random.as_mut());
            for b in buffs.slots.iter().flatten() {
                let Some(sd) = self.spells.get(b.row.spell_id) else {
                    continue;
                };
                for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                    if e == DAMAGE_SHIELD {
                        let v = crate::buffs::value(&mob, &sd.formula, i, b, &mut rng);
                        // the base value is negative: it is damage
                        if v < 0 {
                            total += -v;
                            credit = b.row.spell_id;
                        }
                    }
                }
            }
        }
        if let Some(c) = self.entity.clients.get(&defender) {
            total += i64::from(
                crate::bonuses::ItemBonuses::calc(c, &self.rules)
                    .damage_shield
                    .max(0),
            );
        }
        (total > 0).then_some((total, credit))
    }

    /// A melee hit landed on `defender`: whoever hit takes the damage shield (Mob::DamageShield).
    pub(crate) async fn damage_shield(&mut self, defender: u16, attacker: u16) {
        if defender == attacker {
            return;
        }
        let Some((amount, spell)) = self.damage_shield_amount(defender) else {
            return;
        };
        self.apply_spell_damage(defender, attacker, amount, spell, true)
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_db_repos::tables::spells_new::SpellsNew;

    fn sp(id: u16) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.formula.effect_id = [254; 12];
        s
    }

    fn focus_spell(limits: &[(i32, i32)]) -> SpellData {
        let mut f = sp(500);
        for (i, (e, b)) in limits.iter().enumerate() {
            f.formula.effect_id[i] = *e;
            f.formula.base_value[i] = *b;
        }
        f
    }

    #[test]
    fn focus_limits_follow_calc_focus_effect() {
        let mut nuke = sp(10);
        nuke.formula.detrimental = true;
        nuke.formula.resist_type = 2; // fire
        nuke.formula.target_type = 5;
        nuke.formula.effect_id[0] = 0;
        nuke.formula.cast_time = 3000;
        nuke.formula.buff_duration = 0;
        // max level 60: a level 61 spell is out; 2 (fire) included: cold is out; detrimental only
        assert!(focus_allows(
            &focus_spell(&[(134, 60), (135, 2), (138, 0)]),
            &nuke,
            60
        ));
        assert!(!focus_allows(&focus_spell(&[(134, 60)]), &nuke, 61));
        assert!(!focus_allows(&focus_spell(&[(135, 3)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(135, -2)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(138, 1)]), &nuke, 10));
        // target types: one of the included ones must match
        assert!(focus_allows(&focus_spell(&[(136, 4), (136, 5)]), &nuke, 10));
        assert!(!focus_allows(
            &focus_spell(&[(136, 4), (136, 6)]),
            &nuke,
            10
        ));
        // instant (no duration): 141 = 1 allows only instants, 0 excludes them
        assert!(focus_allows(&focus_spell(&[(141, 1)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(141, 0)]), &nuke, 10));
        // cast time window and effects
        assert!(focus_allows(
            &focus_spell(&[(143, 2000), (144, 4000)]),
            &nuke,
            10
        ));
        assert!(!focus_allows(&focus_spell(&[(143, 3500)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(137, 15)]), &nuke, 10));
        assert!(focus_allows(&focus_spell(&[(137, -15)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(139, 11)]), &nuke, 10));
        assert!(focus_allows(&focus_spell(&[(139, 10)]), &nuke, 10));
    }

    use std::sync::Arc;

    use crate::buffs::Buff;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_instance::{ItemInstance, Serials};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    use eq_formulas::combat::DamageHitInfo;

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
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.class_ = 5;
        c.level = 30;
        c.vitals.max_hp = 500;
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

    fn put_buff(s: &mut Server, id: u16, spell: u16, f: impl FnOnce(&mut CharacterBuffs)) {
        let mut row = CharacterBuffs {
            spell_id: spell,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        f(&mut row);
        let b = s.buffs_mut(id).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(Buff { row, caster: 0 });
    }

    fn hit(damage: i64) -> DamageHitInfo {
        DamageHitInfo {
            damage_done: damage,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn runes_soak_melee_then_fade() {
        let (mut s, client, npc) = world();
        put_buff(&mut s, client, 900, |r| r.melee_rune = 30);
        s.apply_melee_damage(npc, client, &hit(20)).await;
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            500,
            "the rune took it all"
        );
        assert_eq!(
            s.entity.clients[&client].buffs.slots[0]
                .as_ref()
                .unwrap()
                .row
                .melee_rune,
            10
        );
        s.apply_melee_damage(npc, client, &hit(25)).await;
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            485,
            "10 absorbed, 15 through"
        );
        assert!(
            s.entity.clients[&client].buffs.slots[0].is_none(),
            "an empty rune fades"
        );
        // a magic rune does not stop melee, and the melee rune does not stop spells
        put_buff(&mut s, client, 901, |r| r.magic_rune = 100);
        s.apply_melee_damage(npc, client, &hit(5)).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 480);
        s.apply_spell_damage(npc, client, 40, 777, true).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 480);
        assert_eq!(
            s.entity.clients[&client].buffs.slots[0]
                .as_ref()
                .unwrap()
                .row
                .magic_rune,
            60
        );
    }

    #[tokio::test]
    async fn a_damage_shield_hurts_the_melee_attacker() {
        let (mut s, client, npc) = world();
        let mut ds = sp(902);
        ds.formula.effect_id[0] = DAMAGE_SHIELD;
        ds.formula.formula[0] = 100;
        ds.formula.base_value[0] = -7;
        ds.formula.buff_duration = 50;
        s.spells.insert_for_test(ds);
        put_buff(&mut s, client, 902, |_| {});
        s.apply_melee_damage(npc, client, &hit(10)).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 490);
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 993,
            "the attacker took the shield"
        );
        // a spell does not trigger the shield
        s.apply_spell_damage(npc, client, 10, 777, true).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 993);
    }

    #[test]
    fn worn_focus_items_improve_the_matching_casts_only() {
        let (mut s, client, _npc) = world();
        let mut focus = sp(600);
        focus.formula.effect_id[0] = IMPROVED_DAMAGE;
        focus.formula.base_value[0] = 20;
        focus.formula.effect_id[1] = 138; // detrimental spells only
        focus.formula.base_value[1] = 0;
        s.spells.insert_for_test(focus);
        let mut cost = sp(601);
        cost.formula.effect_id[0] = REDUCE_MANA_COST;
        cost.formula.base_value[0] = 10;
        s.spells.insert_for_test(cost);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9001;
        d.Slots = 0x7f_ffff;
        d.Focus.Effect = 600;
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.items.inv.put_item(
            2,
            ItemInstance::new(Arc::new(d), 0, &mut Serials::default()),
        );
        let mut d2: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d2.ID = 9002;
        d2.Slots = 0x7f_ffff;
        d2.Focus.Effect = 601;
        c.items.inv.put_item(
            3,
            ItemInstance::new(Arc::new(d2), 0, &mut Serials::default()),
        );
        let mut nuke = sp(10);
        nuke.formula.detrimental = true;
        nuke.formula.classes = [10; 16];
        let mut heal = sp(11);
        heal.formula.classes = [10; 16];
        heal.formula.detrimental = false;
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke), 20);
        assert_eq!(
            s.focus_effect(client, FocusKind::Damage, &heal),
            0,
            "limited to detrimental"
        );
        assert_eq!(s.focus_effect(client, FocusKind::ManaCost, &nuke), 10);
        assert_eq!(s.focus_effect(client, FocusKind::Haste, &nuke), 0);
        // the formulas read them from the caster's Mob
        let m = s.spell_mob_for(client, &nuke).unwrap();
        assert_eq!(m.focus[focus::MANA_COST], 10);
    }
}
