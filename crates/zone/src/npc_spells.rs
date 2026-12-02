//! NPC spell casting (zone/mob_ai.cpp: AI_AddNPCSpells, AICastSpell, AIDoSpellCast, AI_EngagedCastCheck,
//! AI_PursueCastCheck, AI_IdleCastCheck, AI_Event_SpellCastFinished; ZoneDatabase::GetNPCSpells).
//!
//! An NPC's `npc_spells_id` list (npc_spells + npc_spells_entries, one parent list deep) is loaded when
//! it spawns; the AI then picks a spell by type every time its autocast timer fires: heals, buffs, nukes,
//! DoTs, roots, snares, slows, debuffs, lifetaps, mez and charm on the hate list, with upstream's chances,
//! recast delays, `min_hp` / `max_hp` windows and the "don't X me before" gates. A cast takes the
//! spell's cast time, then lands through `land_spell` (resists, buffs, damage).
//!
//! Not ported: NPC mana (an NPC never runs out), `AICheckCloseBeneficialSpells` (healing and buffing
//! allies: NPCs only help themselves), the cure and resurrect types, dispel and escape casts do nothing
//! more than start the spell, `SpellType_Pet` summons through the normal pet effect, procs of the spell
//! list (`attack_proc`, `range_proc`, `defensive_proc`), `npc_spells_effects`, and interrupts of an NPC
//! cast (an NPC casting is never interrupted, stuns excepted).

use eq_db_repos::tables::npc_spells::NpcSpells;
use eq_db_repos::tables::npc_spells_entries::NpcSpellsEntries;

use crate::Server;
use crate::npc::Npc;
use crate::spell_data::SpellData;
use crate::timer::{self, Timer};

pub const NUKE: u32 = 1 << 0;
pub const HEAL: u32 = 1 << 1;
pub const ROOT: u32 = 1 << 2;
pub const BUFF: u32 = 1 << 3;
pub const ESCAPE: u32 = 1 << 4;
pub const PET: u32 = 1 << 5;
pub const LIFETAP: u32 = 1 << 6;
pub const SNARE: u32 = 1 << 7;
pub const DOT: u32 = 1 << 8;
pub const DISPEL: u32 = 1 << 9;
pub const IN_COMBAT_BUFF: u32 = 1 << 10;
pub const MEZ: u32 = 1 << 11;
pub const CHARM: u32 = 1 << 12;
pub const SLOW: u32 = 1 << 13;
pub const DEBUFF: u32 = 1 << 14;
/// SPELL_TYPES_INNATE: the "spam" spells (priority 0)
pub const INNATE: u32 = NUKE | LIFETAP | DOT | DISPEL | MEZ | SLOW | DEBUFF | CHARM | ROOT;
/// the detrimental types an engaged NPC picks from
const OFFENSIVE: u32 = NUKE | LIFETAP | DOT | DISPEL | MEZ | SLOW | DEBUFF | CHARM | ROOT;
const PURSUE: u32 = ROOT | NUKE | LIFETAP | SNARE | DOT | DISPEL | MEZ | SLOW | DEBUFF;

/// AISpells_Struct
#[derive(Clone, Debug, PartialEq)]
pub struct AiSpell {
    pub spell_id: u16,
    pub kind: u32,
    /// -1: the spell's mana, -2: instant and free
    pub mana_cost: i32,
    pub recast_delay: i32,
    pub priority: i16,
    pub resist_adjust: i32,
    pub min_hp: i32,
    pub max_hp: i32,
    /// Timer::GetCurrentTime() after which it may be cast again
    pub time_cancast: u32,
}

/// AISpellVar
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AiVars {
    pub fail_recast: u32,
    pub engaged_no_sp_recast_min: u32,
    pub engaged_no_sp_recast_max: u32,
    pub engaged_beneficial_self_chance: u32,
    pub engaged_beneficial_other_chance: u32,
    pub engaged_detrimental_chance: u32,
    pub pursue_no_sp_recast_min: u32,
    pub pursue_no_sp_recast_max: u32,
    pub pursue_detrimental_chance: u32,
    pub idle_no_sp_recast_min: u32,
    pub idle_no_sp_recast_max: u32,
    pub idle_beneficial_chance: u32,
}

/// What an NPC with a spell list carries.
pub struct NpcAi {
    pub spells: Vec<AiSpell>,
    pub vars: AiVars,
    /// AIautocastspell_timer
    pub autocast: Timer,
    /// m_dont_heal_me_before and friends, by target (they are the target's in C++; kept on the caster
    /// here, per target id)
    pub dont_buff_before: u32,
    pub dont_dot: Vec<(u16, u32)>,
    pub dont_root: Vec<(u16, u32)>,
    pub dont_snare: Vec<(u16, u32)>,
    pub dont_heal: Vec<(u16, u32)>,
}

impl NpcAi {
    /// An entity left the zone: a cast aimed at it fails, its gates go.
    pub(crate) fn detach_target(&mut self, id: u16) {
        for l in [
            &mut self.dont_dot,
            &mut self.dont_root,
            &mut self.dont_snare,
            &mut self.dont_heal,
        ] {
            l.retain(|(i, _)| *i != id);
        }
    }
}

fn gate(list: &[(u16, u32)], id: u16, now: u32) -> bool {
    list.iter()
        .find(|(i, _)| *i == id)
        .is_none_or(|(_, t)| *t < now)
}

fn set_gate(list: &mut Vec<(u16, u32)>, id: u16, until: u32) {
    list.retain(|(i, _)| *i != id);
    list.push((id, until));
}

/// DBnpcspells_Struct (one list)
struct DbList {
    header: NpcSpells,
    entries: Vec<NpcSpellsEntries>,
}

impl Server {
    async fn load_npc_spell_list(&self, id: u32) -> Option<DbList> {
        if id == 0 {
            return None;
        }
        let mut c = self.db.conn().await.ok()?;
        let header = self
            .db
            .repo::<NpcSpells>()
            .get_where(&mut c, &format!("id = {id}"))
            .await
            .ok()?
            .into_iter()
            .next()?;
        let entries = self
            .db
            .repo::<NpcSpellsEntries>()
            .get_where(
                &mut c,
                &format!(
                    "npc_spells_id = {id} {} ORDER BY minlevel",
                    self.content.filter_criteria()
                ),
            )
            .await
            .unwrap_or_default();
        Some(DbList { header, entries })
    }

    /// NPC::AI_AddNPCSpells for a freshly spawned NPC (the list, its parent list, the casting variables).
    pub(crate) async fn npc_add_spells(&mut self, n: &mut Npc) {
        let id = n.npc_type.npc_spells_id;
        let Some(list) = self.load_npc_spell_list(id).await else {
            return;
        };
        let parent = self.load_npc_spell_list(list.header.parent_list).await;
        let level = i32::from(n.level);
        let mut spells: Vec<AiSpell> = vec![];
        let add = |e: &NpcSpellsEntries,
                   spells: &mut Vec<AiSpell>,
                   spells_data: &crate::spell_data::Spells| {
            if !(i32::from(e.minlevel)..=i32::from(e.maxlevel)).contains(&level) || e.spellid == 0 {
                return;
            }
            let Some(sd) = spells_data.get(e.spellid) else {
                return;
            };
            let kind = e.r#type;
            // some spell types make no sense as priority 0, so fix that (GetNPCSpells)
            let priority = if kind & INNATE == 0 && e.priority == 0 {
                1
            } else {
                e.priority
            };
            let resist_adjust = if e.resist_adjust != 0 {
                e.resist_adjust
            } else {
                i32::from(sd.formula.resist_difficulty)
            };
            spells.push(AiSpell {
                spell_id: e.spellid,
                kind,
                mana_cost: i32::from(e.manacost),
                recast_delay: e.recast_delay,
                priority,
                resist_adjust,
                min_hp: i32::from(e.min_hp),
                max_hp: i32::from(e.max_hp),
                time_cancast: 0,
            });
        };
        if let Some(p) = &parent {
            for e in &p.entries {
                // parent entries the child list also has are skipped (IsSpellInList)
                if !list.entries.iter().any(|c| c.spellid == e.spellid) {
                    add(e, &mut spells, &self.spells);
                }
            }
        }
        for e in &list.entries {
            add(e, &mut spells, &self.spells);
        }
        // std::sort by priority, highest first (unstable in C++; stable here)
        spells.sort_by_key(|s| std::cmp::Reverse(s.priority));
        // attack_proc / range_proc / defensive_proc: the list's own, the parent's when it has none
        {
            let valid = |s: i16| s > 1;
            let pick = |child: i16, chance: i32, p: Option<(i16, i32)>| {
                if valid(child) {
                    Some((child as u16, chance))
                } else {
                    p.filter(|(s, _)| valid(*s)).map(|(s, c)| (s as u16, c))
                }
            };
            let (h, ph) = (&list.header, parent.as_ref().map(|p| &p.header));
            n.innate_procs = crate::procs::InnateProcs {
                melee: pick(
                    h.attack_proc,
                    i32::from(h.proc_chance),
                    ph.map(|p| (p.attack_proc, i32::from(p.proc_chance))),
                ),
                ranged: pick(
                    h.range_proc,
                    i32::from(h.rproc_chance) + 100,
                    ph.map(|p| (p.range_proc, i32::from(p.rproc_chance) + 100)),
                ),
                defensive: pick(
                    h.defensive_proc,
                    i32::from(h.dproc_chance) + 100,
                    ph.map(|p| (p.defensive_proc, i32::from(p.dproc_chance) + 100)),
                ),
            };
        }
        let h = &list.header;
        let own = h.fail_recast != 0
            || h.engaged_no_sp_recast_min != 0
            || h.engaged_no_sp_recast_max != 0
            || h.engaged_b_self_chance != 0
            || h.engaged_b_other_chance != 0
            || h.engaged_d_chance != 0
            || h.pursue_no_sp_recast_min != 0
            || h.pursue_no_sp_recast_max != 0
            || h.pursue_d_chance != 0
            || h.idle_no_sp_recast_min != 0
            || h.idle_no_sp_recast_max != 0
            || h.idle_b_chance != 0;
        let src = if own {
            Some(h)
        } else {
            parent.as_ref().map(|p| &p.header)
        };
        let pick = |v: Option<u32>, rule: &str| match v {
            Some(v) if v != 0 => v,
            _ => self.rules.i(rule).max(0) as u32,
        };
        let vars = AiVars {
            fail_recast: pick(
                src.map(|s| s.fail_recast),
                "Spells:AI_SpellCastFinishedFailRecast",
            ),
            engaged_no_sp_recast_min: pick(
                src.map(|s| s.engaged_no_sp_recast_min),
                "Spells:AI_EngagedNoSpellMinRecast",
            ),
            engaged_no_sp_recast_max: pick(
                src.map(|s| s.engaged_no_sp_recast_max),
                "Spells:AI_EngagedNoSpellMaxRecast",
            ),
            engaged_beneficial_self_chance: pick(
                src.map(|s| u32::from(s.engaged_b_self_chance)),
                "Spells:AI_EngagedBeneficialSelfChance",
            ),
            engaged_beneficial_other_chance: pick(
                src.map(|s| u32::from(s.engaged_b_other_chance)),
                "Spells:AI_EngagedBeneficialOtherChance",
            ),
            engaged_detrimental_chance: pick(
                src.map(|s| u32::from(s.engaged_d_chance)),
                "Spells:AI_EngagedDetrimentalChance",
            ),
            pursue_no_sp_recast_min: pick(
                src.map(|s| s.pursue_no_sp_recast_min),
                "Spells:AI_PursueNoSpellMinRecast",
            ),
            pursue_no_sp_recast_max: pick(
                src.map(|s| s.pursue_no_sp_recast_max),
                "Spells:AI_PursueNoSpellMaxRecast",
            ),
            pursue_detrimental_chance: pick(
                src.map(|s| u32::from(s.pursue_d_chance)),
                "Spells:AI_PursueDetrimentalChance",
            ),
            idle_no_sp_recast_min: pick(
                src.map(|s| s.idle_no_sp_recast_min),
                "Spells:AI_IdleNoSpellMinRecast",
            ),
            idle_no_sp_recast_max: pick(
                src.map(|s| s.idle_no_sp_recast_max),
                "Spells:AI_IdleNoSpellMaxRecast",
            ),
            idle_beneficial_chance: pick(
                src.map(|s| u32::from(s.idle_b_chance)),
                "Spells:AI_IdleBeneficialChance",
            ),
        };
        if spells.is_empty() {
            return;
        }
        let mut autocast = Timer::new(vars.fail_recast.max(1));
        autocast.trigger();
        n.spell_ai = Some(Box::new(NpcAi {
            spells,
            vars,
            autocast,
            dont_buff_before: timer::current_time().wrapping_add(400),
            dont_dot: vec![],
            dont_root: vec![],
            dont_snare: vec![],
            dont_heal: vec![],
        }));
    }

    /// The spell lists `NpcHooks::extra_spell_lists` asks for, added to the NPC's own (stock: none).
    pub(crate) async fn npc_add_extra_spells(&mut self, n: &mut Npc) {
        let extra = self.npc_hooks.extra_spell_lists(&n.npc_type);
        if extra.is_empty() {
            return;
        }
        let level = i32::from(n.level);
        let mut added: Vec<AiSpell> = vec![];
        for x in extra {
            let Some(list) = self.load_npc_spell_list(x.list_id).await else {
                continue;
            };
            let parent = self.load_npc_spell_list(list.header.parent_list).await;
            let entries = parent
                .iter()
                .flat_map(|p| p.entries.iter())
                .chain(list.entries.iter())
                .filter(|e| {
                    e.spellid != 0
                        && (i32::from(e.minlevel)..=i32::from(e.maxlevel)).contains(&level)
                });
            let chosen: Vec<&NpcSpellsEntries> = match x.best_of_type {
                None => entries.collect(),
                Some((mask, _)) => {
                    let mut best: Option<&NpcSpellsEntries> = None;
                    for e in entries.filter(|e| e.r#type & mask != 0) {
                        if best.is_none_or(|b| e.minlevel > b.minlevel) {
                            best = Some(e);
                        }
                    }
                    best.into_iter().collect()
                }
            };
            for e in chosen {
                let known = |s: &AiSpell| s.spell_id == e.spellid;
                let have = n
                    .spell_ai
                    .as_ref()
                    .is_some_and(|a| a.spells.iter().any(known))
                    || added.iter().any(known);
                if have || self.spells.get(e.spellid).is_none() {
                    continue;
                }
                added.push(AiSpell {
                    spell_id: e.spellid,
                    kind: e.r#type,
                    mana_cost: i32::from(e.manacost),
                    recast_delay: e.recast_delay,
                    priority: x.best_of_type.map_or(e.priority, |(_, p)| p),
                    resist_adjust: e.resist_adjust,
                    min_hp: i32::from(e.min_hp),
                    max_hp: i32::from(e.max_hp),
                    time_cancast: 0,
                });
            }
        }
        if added.is_empty() {
            return;
        }
        if n.spell_ai.is_none() {
            let rule = |name: &str| self.rules.i(name).max(0) as u32;
            let vars = AiVars {
                fail_recast: rule("Spells:AI_SpellCastFinishedFailRecast"),
                engaged_no_sp_recast_min: rule("Spells:AI_EngagedNoSpellMinRecast"),
                engaged_no_sp_recast_max: rule("Spells:AI_EngagedNoSpellMaxRecast"),
                engaged_beneficial_self_chance: rule("Spells:AI_EngagedBeneficialSelfChance"),
                engaged_beneficial_other_chance: rule("Spells:AI_EngagedBeneficialOtherChance"),
                engaged_detrimental_chance: rule("Spells:AI_EngagedDetrimentalChance"),
                pursue_no_sp_recast_min: rule("Spells:AI_PursueNoSpellMinRecast"),
                pursue_no_sp_recast_max: rule("Spells:AI_PursueNoSpellMaxRecast"),
                pursue_detrimental_chance: rule("Spells:AI_PursueDetrimentalChance"),
                idle_no_sp_recast_min: rule("Spells:AI_IdleNoSpellMinRecast"),
                idle_no_sp_recast_max: rule("Spells:AI_IdleNoSpellMaxRecast"),
                idle_beneficial_chance: rule("Spells:AI_IdleBeneficialChance"),
            };
            n.spell_ai = Some(Box::new(NpcAi {
                spells: vec![],
                autocast: Timer::new(vars.fail_recast.max(1)),
                vars,
                dont_buff_before: timer::current_time().wrapping_add(400),
                dont_dot: vec![],
                dont_root: vec![],
                dont_snare: vec![],
                dont_heal: vec![],
            }));
        }
        if let Some(ai) = n.spell_ai.as_mut() {
            ai.spells.extend(added);
            ai.spells.sort_by_key(|s| std::cmp::Reverse(s.priority));
            // the autocast timer fires at once, as when the list is first built
            ai.autocast.trigger();
        }
    }

    fn npc_hp_ratio(&self, id: u16) -> i32 {
        if let Some(n) = self.entity.npcs.get(&id) {
            if n.max_hp > 0 {
                return (n.current_hp.max(0) * 100 / n.max_hp) as i32;
            }
            return 100;
        }
        self.entity.clients.get(&id).map_or(100, |c| {
            if c.max_hp > 0 {
                (c.combat_hp().max(0) * 100 / c.max_hp) as i32
            } else {
                100
            }
        })
    }

    fn random_percent(&mut self) -> i32 {
        self.zone
            .as_mut()
            .map_or(0, |z| z.spawns.random.int(0, 100))
    }

    /// Mob::CanBuffStack(spell, caster_level, fail_if_overwrite) >= 0
    pub(crate) fn can_buff_stack(
        &mut self,
        target: u16,
        spell: &SpellData,
        caster_level: u8,
        fail_if_overwrite: bool,
    ) -> bool {
        let Some(mob) = self.spell_mob(target) else {
            return false;
        };
        let Some(buffs) = self
            .entity
            .clients
            .get(&target)
            .map(|c| &c.buffs)
            .or_else(|| self.entity.npcs.get(&target).map(|n| &n.buffs))
        else {
            return false;
        };
        let Some(zone) = self.zone.as_mut() else {
            return false;
        };
        let mut rng = crate::combat::FormulaRandom(zone.spawns.random.as_mut());
        let new = crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: spell.id,
                caster_level,
                ticsremaining: 1,
                ..Default::default()
            },
            caster: 0,
        };
        for old in buffs.slots.iter().flatten() {
            let Some(entry) = self.spells.get(old.row.spell_id) else {
                continue;
            };
            match crate::buffs::compare(
                self.rules.f(),
                (entry, old),
                (spell, &new),
                mob.is_npc,
                &mob,
                &mut rng,
            ) {
                crate::buffs::Stack::Reject => return false,
                crate::buffs::Stack::Replace if fail_if_overwrite => return false,
                _ => {}
            }
        }
        true
    }

    /// NPC::AICastSpell: try the NPC's spells of `types` on `tar` (or a hate list pick). True when one was
    /// started.
    fn npc_ai_cast(&mut self, id: u16, tar: u16, chance: u32, types: u32, innates: bool) -> bool {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return false;
        };
        let busy = n.spell_ai.is_none() || n.casting.is_casting() || n.combat.stun.active();
        let (my_pos, level) = (n.position, n.level);
        if busy {
            return false;
        }
        if !innates && chance < 100 && self.random_percent() >= chance as i32 {
            return false;
        }
        let hp_ratio = self.npc_hp_ratio(id);
        let tpos = self
            .entity
            .npcs
            .get(&tar)
            .map(|t| t.position)
            .or_else(|| self.entity.clients.get(&tar).map(|c| c.position));
        let Some(tpos) = tpos else { return false };
        let dist2 = (my_pos[0] - tpos[0]).powi(2)
            + (my_pos[1] - tpos[1]).powi(2)
            + (my_pos[2] - tpos[2]).powi(2);
        let now = timer::current_time();
        let count = self.entity.npcs[&id]
            .spell_ai
            .as_ref()
            .map_or(0, |a| a.spells.len());
        for i in (0..count).rev() {
            let s = self.entity.npcs[&id].spell_ai.as_ref().unwrap().spells[i].clone();
            let Some(entry) = self.spells.get(s.spell_id).cloned() else {
                continue;
            };
            if (s.priority == 0 && !innates) || (s.priority != 0 && innates) {
                continue;
            }
            if s.kind != HEAL && s.min_hp != 0 && hp_ratio < s.min_hp {
                continue;
            }
            if s.kind != HEAL && s.max_hp != 0 && hp_ratio > s.max_hp {
                continue;
            }
            if types & s.kind == 0 {
                continue;
            }
            let f = &entry.formula;
            let mana_cost = match s.mana_cost {
                -1 => f.mana,
                -2 => 0,
                m => m,
            };
            let _ = mana_cost; // NPCs do not run out of mana here
            let hate_list_target = matches!(f.target_type, 14 | 44);
            let ae_self = matches!(f.target_type, 4 | 40 | 25);
            let in_range = hate_list_target
                || (ae_self && dist2 <= entry.aoe_range * entry.aoe_range)
                || dist2 <= entry.range * entry.range;
            let delay = self.zone.as_mut().map_or(0, |z| z.spawns.random.int(0, 4)) as u32 * 500;
            if !in_range || s.time_cancast.wrapping_add(delay) > now {
                continue;
            }
            let own_target = f.target_type == 5 || tar == id;
            let chosen = match s.kind {
                HEAL => {
                    let ok = own_target
                        && self.entity.npcs[&id]
                            .spell_ai
                            .as_ref()
                            .is_some_and(|a| gate(&a.dont_heal, tar, now));
                    let ratio = self.npc_hp_ratio(tar);
                    let max = if s.max_hp != 0 {
                        s.max_hp
                    } else {
                        self.rules.i("Spells:AI_HealHPPct")
                    };
                    (ok && (s.min_hp..=max).contains(&ratio)).then_some(tar)
                }
                ROOT => {
                    let t = self.hate_random(id);
                    t.filter(|&t| {
                        !self.is_rooted(t)
                            && (innates || self.roll(50))
                            && self.entity.npcs[&id]
                                .spell_ai
                                .as_ref()
                                .is_some_and(|a| gate(&a.dont_root, t, now))
                            && self.can_buff_stack(t, &entry, level, true)
                    })
                }
                BUFF => (own_target
                    && self.entity.npcs[&id]
                        .spell_ai
                        .as_ref()
                        .is_some_and(|a| a.dont_buff_before < now)
                    && self.can_buff_stack(tar, &entry, level, true))
                .then_some(tar),
                IN_COMBAT_BUFF => ((innates || self.roll(50))
                    && self.can_buff_stack(tar, &entry, level, true))
                .then_some(tar),
                ESCAPE => {
                    (s.min_hp != 0 || hp_ratio <= self.rules.i("NPC:NPCGatePercent")).then_some(tar)
                }
                SLOW | DEBUFF => {
                    let t = self.hate_random(id);
                    t.filter(|&t| {
                        (innates || self.roll(70)) && self.can_buff_stack(t, &entry, level, true)
                    })
                }
                NUKE => (innates
                    || (self.roll(70) && self.can_buff_stack(tar, &entry, level, false)))
                .then_some(tar),
                DISPEL => (innates || self.roll(15)).then_some(tar),
                MEZ | CHARM => {
                    if s.kind == MEZ || self.entity.npcs[&id].pet.is_none() {
                        let t = self.hate_random(id);
                        t.filter(|&t| {
                            (innates || self.roll(20))
                                && self.can_buff_stack(t, &entry, level, true)
                        })
                    } else {
                        None
                    }
                }
                PET => (self.entity.npcs[&id].pet.is_none() && (innates || self.roll(25)))
                    .then_some(tar),
                LIFETAP => (hp_ratio <= 95
                    && (innates || self.roll(50))
                    && self.can_buff_stack(tar, &entry, level, true))
                .then_some(tar),
                SNARE => (!self.is_rooted(tar)
                    && (innates || self.roll(50))
                    && self.entity.npcs[&id]
                        .spell_ai
                        .as_ref()
                        .is_some_and(|a| gate(&a.dont_snare, tar, now))
                    && self.can_buff_stack(tar, &entry, level, true))
                .then_some(tar),
                DOT => ((innates || self.roll(60))
                    && self.entity.npcs[&id]
                        .spell_ai
                        .as_ref()
                        .is_some_and(|a| gate(&a.dont_dot, tar, now))
                    && self.can_buff_stack(tar, &entry, level, true))
                .then_some(tar),
                _ => None,
            };
            let Some(t) = chosen else {
                continue;
            };
            // detrimental casts need to see the target (CheckLosFN)
            if f.detrimental && t != id {
                let a = self.combat_body(id);
                let b = self.combat_body(t);
                if let (Some(a), Some(b)) = (a, b)
                    && !self.melee_los(a, b)
                {
                    return false;
                }
            }
            self.npc_begin_cast(id, i, t);
            // the gates the C++ passes as oDontDoAgainBefore: the cast time plus a little
            let until = now.wrapping_add(f.cast_time + f.recovery_time + 1000);
            if let Some(ai) = self
                .entity
                .npcs
                .get_mut(&id)
                .and_then(|n| n.spell_ai.as_mut())
            {
                match s.kind {
                    HEAL => set_gate(&mut ai.dont_heal, t, until),
                    BUFF => ai.dont_buff_before = until,
                    DOT => set_gate(&mut ai.dont_dot, t, until),
                    ROOT => set_gate(&mut ai.dont_root, t, until),
                    SNARE => set_gate(&mut ai.dont_snare, t, until),
                    _ => {}
                }
            }
            return true;
        }
        false
    }

    fn is_rooted(&self, id: u16) -> bool {
        self.entity
            .npcs
            .get(&id)
            .map(|n| n.buffs.rooted)
            .or_else(|| self.entity.clients.get(&id).map(|c| c.buffs.rooted))
            .unwrap_or(false)
    }

    /// Mob::GetHateRandom
    fn hate_random(&mut self, id: u16) -> Option<u16> {
        let ids: Vec<u16> = self.entity.npcs.get(&id)?.combat.hate.ids().collect();
        if ids.is_empty() {
            return None;
        }
        let k = self
            .zone
            .as_mut()?
            .spawns
            .random
            .int(0, ids.len() as i32 - 1) as usize;
        ids.get(k).copied()
    }

    /// NPC::AIDoSpellCast: the cast starts (OP_BeginCast) and finishes after the cast time.
    fn npc_begin_cast(&mut self, id: u16, index: usize, target: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let Some(ai) = n.spell_ai.as_mut() else {
            return;
        };
        let s = ai.spells[index].clone();
        let Some(entry) = self.spells.get(s.spell_id).cloned() else {
            return;
        };
        let cast_ms = entry.formula.cast_time;
        // the autocast timer waits for the cast to end
        ai.autocast.disable();
        n.mob.casting.active = Some(crate::spells::Cast::npc(
            entry.clone(),
            target,
            cast_ms.max(1),
            index,
            s.resist_adjust,
        ));
        let begin = eq_rof2::structs::emu::BeginCast_Struct {
            caster_id: id,
            spell_id: entry.id,
            cast_time: cast_ms,
        };
        self.entity.queue_close_clients(
            id,
            false,
            self.rules.i("Range:BeginCast") as f32,
            eq_rof2::ops::OP_BeginCast,
            eq_rof2::pod::bytes(&begin),
        );
    }

    /// `Mob::CastSpell(spell_id, target_id, slot, cast_time)` from a script (the Lua default slot is
    /// `CastingSlot::Item`: no gem, mana or components). A client's cast runs the item-click path; an
    /// NPC's starts with OP_BeginCast and lands through `npc_finish_cast` after the cast time (-1 =
    /// the spell's own), or at once for 0. Already casting, an unknown spell or no valid target: no cast.
    pub(crate) async fn quest_cast_spell(
        &mut self,
        caster: u16,
        target: u16,
        spell: u32,
        cast_time: i32,
    ) {
        let Some(entry) = u16::try_from(spell)
            .ok()
            .and_then(|s| self.spells.get(s).cloned())
        else {
            return;
        };
        let Some(target) = self.spell_aim(caster, target, &entry) else {
            return;
        };
        let ms = if cast_time < 0 {
            entry.formula.cast_time
        } else {
            cast_time as u32
        };
        if self.entity.clients.contains_key(&caster) {
            self.cast_spell_from_item_slot(caster, target, &entry, -1, ms)
                .await;
            return;
        }
        let Some(n) = self.entity.npcs.get_mut(&caster) else {
            return;
        };
        if n.mob.casting.is_casting() || n.current_hp <= 0 || n.p_depop {
            return;
        }
        if ms == 0 {
            self.spell_finished(caster, target, &entry).await;
            return;
        }
        n.mob.casting.active = Some(crate::spells::Cast::npc(
            entry.clone(),
            target,
            ms,
            usize::MAX,
            0,
        ));
        let begin = eq_rof2::structs::emu::BeginCast_Struct {
            caster_id: caster,
            spell_id: entry.id,
            cast_time: ms,
        };
        self.entity.queue_close_clients(
            caster,
            false,
            self.rules.i("Range:BeginCast") as f32,
            eq_rof2::ops::OP_BeginCast,
            eq_rof2::pod::bytes(&begin),
        );
    }

    /// The NPC AI's spell pass, once per loop: finish casts that are due, then the engaged / pursue /
    /// idle cast checks of NPCs whose autocast timer fired.
    pub(crate) async fn process_npc_spells(&mut self) {
        let ids: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| {
                (n.spell_ai.is_some() || n.mob.casting.is_casting())
                    && n.current_hp > 0
                    && !n.p_depop
            })
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            // a stunned NPC loses its cast
            let (done, stunned) = {
                let n = self.entity.npcs.get_mut(&id).unwrap();
                let stunned = n.combat.stun.active();
                let casting = n.mob.casting.active.as_mut();
                (
                    casting.as_ref().is_some()
                        && n.mob
                            .casting
                            .active
                            .as_mut()
                            .is_some_and(|c| c.timer.check()),
                    stunned && n.mob.casting.is_casting(),
                )
            };
            if stunned {
                self.npc_cast_finished(id, false);
                continue;
            }
            if done {
                // boxed here, where a cast ends: the pass itself stays a small future
                Box::pin(self.npc_finish_cast(id)).await;
                continue;
            }
            let (due, engaged, target, idle_vars) = {
                let n = self.entity.npcs.get_mut(&id).unwrap();
                let engaged = n.is_engaged();
                let target = n.combat.target.or_else(|| n.combat.hate.target());
                // a script's cast on an NPC without a spell list ends above; nothing else to do
                let Some(ai) = n.spell_ai.as_mut() else {
                    continue;
                };
                (
                    !n.mob.casting.is_casting() && ai.autocast.check(),
                    engaged,
                    target,
                    ai.vars.clone(),
                )
            };
            if !due {
                continue;
            }
            // AI_*CastCheck disables the timer until something is cast or the no-spell recast starts
            let recast = |s: &mut Self, min: u32, max: u32| {
                let ms = s.zone.as_mut().map_or(min, |z| {
                    z.spawns.random.int(min as i32, max.max(min) as i32) as u32
                });
                if let Some(ai) = s.entity.npcs.get_mut(&id).and_then(|n| n.spell_ai.as_mut()) {
                    ai.autocast.start(ms.max(1));
                }
            };
            if let (true, Some(t)) = (engaged, target) {
                let close = self
                    .combat_body(id)
                    .zip(self.combat_body(t))
                    .is_some_and(|(a, b)| {
                        let d2 = (a.pos[0] - b.pos[0]).powi(2) + (a.pos[1] - b.pos[1]).powi(2);
                        d2 <= 35.0 * 35.0
                    });
                if close {
                    // AI_EngagedCastCheck
                    let v = &idle_vars;
                    let casted = self.npc_ai_cast(id, t, 0, OFFENSIVE, true)
                        || self.npc_ai_cast(id, id, 0, IN_COMBAT_BUFF, true)
                        || self.npc_ai_cast(
                            id,
                            id,
                            v.engaged_beneficial_self_chance,
                            HEAL | ESCAPE | IN_COMBAT_BUFF,
                            false,
                        )
                        || self.npc_ai_cast(id, t, v.engaged_detrimental_chance, OFFENSIVE, false);
                    if !casted {
                        recast(self, v.engaged_no_sp_recast_min, v.engaged_no_sp_recast_max);
                    }
                } else {
                    // AI_PursueCastCheck
                    let v = &idle_vars;
                    let casted = self.npc_ai_cast(id, t, v.pursue_detrimental_chance, PURSUE, true)
                        || self.npc_ai_cast(id, t, v.pursue_detrimental_chance, PURSUE, false);
                    if !casted {
                        recast(self, v.pursue_no_sp_recast_min, v.pursue_no_sp_recast_max);
                    }
                }
            } else {
                // AI_IdleCastCheck
                let v = &idle_vars;
                if !self.npc_ai_cast(id, id, v.idle_beneficial_chance, HEAL | BUFF | PET, false) {
                    recast(self, v.idle_no_sp_recast_min, v.idle_no_sp_recast_max);
                }
            }
        }
    }

    /// NPC::AI_Event_SpellCastFinished: the recast delay of the spell and the autocast timer.
    fn npc_cast_finished(&mut self, id: u16, ok: bool) {
        let now = timer::current_time();
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let Some(cast) = n.mob.casting.active.take() else {
            return;
        };
        // a cast a script started on an NPC with no spell list has no recast to keep
        let Some(ai) = n.spell_ai.as_mut() else {
            return;
        };
        if ok {
            let mut recovery = cast.spell.formula.recovery_time;
            if let Some(s) = ai.spells.get_mut(cast.ai_index) {
                if s.recast_delay >= 0 {
                    if s.recast_delay < 10000 {
                        s.time_cancast = now.wrapping_add(s.recast_delay as u32 * 1000);
                    }
                } else {
                    s.time_cancast = now.wrapping_add(cast.spell.formula.recast_time);
                }
            }
            recovery = recovery.max(ai.vars.fail_recast.min(1)).max(1);
            ai.autocast.start(recovery);
        } else {
            ai.autocast.start(ai.vars.fail_recast.max(1));
        }
    }

    async fn npc_finish_cast(&mut self, id: u16) {
        let Some((spell, target, adjust)) = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.mob.casting.active.as_ref())
            .map(|c| (c.spell.clone(), c.target.unwrap_or(0), c.resist_adjust))
        else {
            return;
        };
        let (Some(mob), true) = (self.spell_mob(id), self.spell_mob(target).is_some()) else {
            self.npc_cast_finished(id, false);
            return;
        };
        for t in self.spell_target_list(id, target, &spell) {
            self.land_spell_with(id, t, &mob, &spell, Some(adjust))
                .await;
        }
        self.npc_cast_finished(id, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_formulas::spells::se;
    use std::sync::Arc;

    fn nuke(id: u16) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.formula.effect_id = [254; 12];
        s.formula.effect_id[0] = se::CURRENT_HP;
        s.formula.formula[0] = 100;
        s.formula.base_value[0] = -50;
        s.formula.detrimental = true;
        s.formula.target_type = 1;
        s.formula.buff_duration_formula = 0;
        s.formula.buff_duration = 0;
        s.formula.cast_time = 1000;
        s.formula.recovery_time = 500;
        s.formula.recast_time = 4000;
        s.range = 300.0;
        s
    }

    fn fixture() -> (Server, u16, u16) {
        crate::timer::set_for_test(10000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 10;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.max_hp = 500;
        c.set_combat_hp(500);
        let client = s.entity.add_client(c);
        let mut npc = Npc::new(
            Arc::new(NpcType {
                class_: 12,
                level: 20,
                max_hp: 1000,
                current_hp: 1000,
                ..Default::default()
            }),
            0,
            [5.0, 5.0, 0.0, 0.0],
            None,
        );
        npc.combat.hate.add(client, 10, 0);
        npc.combat.target = Some(client);
        let nid = s.add_npc(npc);
        (s, client, nid)
    }

    fn give_spell(s: &mut Server, nid: u16, kind: u32, priority: i16, recast_delay: i32) {
        s.spells.insert_for_test(nuke(900));
        let mut timer = Timer::new(100);
        timer.trigger();
        s.entity.npcs.get_mut(&nid).unwrap().spell_ai = Some(Box::new(NpcAi {
            spells: vec![AiSpell {
                spell_id: 900,
                kind,
                mana_cost: -1,
                recast_delay,
                priority,
                resist_adjust: 0,
                min_hp: 0,
                max_hp: 0,
                time_cancast: 0,
            }],
            vars: AiVars {
                fail_recast: 800,
                engaged_no_sp_recast_min: 500,
                engaged_no_sp_recast_max: 1000,
                engaged_detrimental_chance: 100,
                engaged_beneficial_self_chance: 100,
                ..Default::default()
            },
            autocast: timer,
            dont_buff_before: 0,
            dont_dot: vec![],
            dont_root: vec![],
            dont_snare: vec![],
            dont_heal: vec![],
        }));
    }

    #[tokio::test]
    async fn an_engaged_npc_casts_its_innate_nuke_after_the_cast_time_then_waits_for_the_recast() {
        let (mut s, client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, -1);
        s.process_npc_spells().await;
        // the cast started: BeginCast went out, the spell has not landed
        assert!(s.entity.npcs[&nid].casting.is_casting());
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_BeginCast)
        );
        assert_eq!(s.entity.clients[&client].combat_hp(), 500);
        crate::timer::set_for_test(11001);
        s.process_npc_spells().await;
        assert!(
            s.entity.clients[&client].combat_hp() < 500,
            "the nuke landed"
        );
        let ai = s.entity.npcs[&nid].spell_ai.as_ref().unwrap();
        assert!(!s.entity.npcs[&nid].casting.is_casting());
        // recast_delay -1: the spell's own recast time (4 s) gates it
        assert_eq!(ai.spells[0].time_cancast, 11001 + 4000);
        let hp = s.entity.clients[&client].combat_hp();
        crate::timer::set_for_test(12600);
        s.process_npc_spells().await;
        assert!(
            !s.entity.npcs[&nid].casting.is_casting(),
            "still on cooldown"
        );
        assert_eq!(s.entity.clients[&client].combat_hp(), hp);
    }

    #[tokio::test]
    async fn a_target_that_leaves_cancels_the_cast_and_idle_npcs_do_not_nuke() {
        let (mut s, client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, -1);
        s.process_npc_spells().await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        s.remove_entity(client, Some(1));
        crate::timer::set_for_test(11001);
        s.process_npc_spells().await;
        let ai = s.entity.npcs[&nid].spell_ai.as_ref().unwrap();
        assert!(!s.entity.npcs[&nid].casting.is_casting());
        assert_eq!(
            ai.spells[0].time_cancast, 0,
            "a failed cast does not start the recast"
        );
        // nobody on the hate list now: an idle pass only looks for heals, buffs and pets
        crate::timer::set_for_test(15000);
        s.process_npc_spells().await;
        assert!(!s.entity.npcs[&nid].casting.is_casting());
    }

    #[tokio::test]
    async fn a_script_cast_runs_the_cast_time_on_an_npc_without_a_spell_list() {
        let (mut s, client, nid) = fixture();
        s.spells.insert_for_test(nuke(900));
        assert!(s.entity.npcs[&nid].spell_ai.is_none());
        // Mob:CastSpell(900, client) with the spell's own cast time (1 s)
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(client),
            spell: 900,
            cast_time: -1,
        })
        .await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_BeginCast)
        );
        assert_eq!(s.entity.clients[&client].combat_hp(), 500);
        // a second cast while casting does nothing
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(client),
            spell: 900,
            cast_time: 0,
        })
        .await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 500);
        crate::timer::set_for_test(11001);
        s.process_npc_spells().await;
        assert!(
            s.entity.clients[&client].combat_hp() < 500,
            "the nuke landed"
        );
        assert!(!s.entity.npcs[&nid].casting.is_casting());
        // an instant cast lands at once
        let hp = s.entity.clients[&client].combat_hp();
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(client),
            spell: 900,
            cast_time: 0,
        })
        .await;
        assert!(s.entity.clients[&client].combat_hp() < hp);
        // an unknown spell does nothing
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(client),
            spell: 4,
            cast_time: -1,
        })
        .await;
        assert!(!s.entity.npcs[&nid].casting.is_casting());
    }

    #[tokio::test]
    async fn an_invulnerable_npc_takes_no_damage_until_a_script_clears_it() {
        let (mut s, client, nid) = fixture();
        s.quest_mob_op(nid, eq_quest_lua::MobOp::SetInvul(true));
        let hp = s.entity.npcs[&nid].current_hp;
        s.apply_spell_damage(client, nid, 100, 900, false).await;
        assert_eq!(s.entity.npcs[&nid].current_hp, hp);
        s.quest_mob_op(nid, eq_quest_lua::MobOp::SetInvul(false));
        s.apply_spell_damage(client, nid, 100, 900, false).await;
        assert!(s.entity.npcs[&nid].current_hp < hp);
    }
}
