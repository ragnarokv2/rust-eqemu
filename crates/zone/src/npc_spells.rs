//! NPC spell casting (zone/mob_ai.cpp: AI_AddNPCSpells, AICastSpell, AIDoSpellCast, AI_EngagedCastCheck,
//! AI_PursueCastCheck, AI_IdleCastCheck, AI_Event_SpellCastFinished; ZoneDatabase::GetNPCSpells).
//!
//! An NPC's `npc_spells_id` list (npc_spells + npc_spells_entries, one parent list deep) is read when
//! the first NPC that has it spawns, and kept until a repop or `#reload npc_spells`; the AI then picks a spell by type every time its autocast timer fires: heals, buffs, nukes,
//! DoTs, roots, snares, slows, debuffs, lifetaps, mez and charm on the hate list, with upstream's chances,
//! recast delays, `min_hp` / `max_hp` windows and the "don't X me before" gates. A cast takes the
//! spell's cast time, then lands through `land_spell` (resists, buffs, damage).
//!
//! NPC mana, the heals and buffs for allies in range (`AICheckCloseBeneficialSpells`), the procs of the
//! spell list and `npc_spells_effects` are here too.
//!
//! Not ported: the cure and resurrect types (mercenaries and bots use them upstream).

use std::collections::HashMap;
use std::sync::Arc;

use eq_db_repos::tables::npc_spells::NpcSpells;
use eq_db_repos::tables::npc_spells_effects::NpcSpellsEffects;
use eq_db_repos::tables::npc_spells_effects_entries::NpcSpellsEffectsEntries;
use eq_db_repos::tables::npc_spells_entries::NpcSpellsEntries;

use crate::Server;
use crate::ai::spec;
use crate::db::R;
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
/// MobAISpellRange: max range of buffs
const MOB_AI_SPELL_RANGE: f32 = 100.0;
const OFFENSIVE: u32 = NUKE | LIFETAP | DOT | DISPEL | MEZ | SLOW | DEBUFF | CHARM | ROOT;
const PURSUE: u32 = ROOT | NUKE | LIFETAP | SNARE | DOT | DISPEL | MEZ | SLOW | DEBUFF;

/// `AI_AddNPCSpells`: the proc a spell list gives. The parent's comes first and the list's own replaces it
/// whenever its value is not negative (`attack_proc >= 0`), even when that value is no valid spell: a child with
/// proc 0 or 1 cancels the parent's proc. IsValidSpell: from spell 2 on. Before, a child without a valid proc
/// let the parent's stand.
fn innate_proc_pick(child: i16, chance: i32, parent: Option<(i16, i32)>) -> Option<(u16, i32)> {
    let valid = |s: i16| s > 1;
    if child >= 0 {
        valid(child).then_some((child as u16, chance))
    } else {
        parent
            .filter(|&(s, _)| valid(s))
            .map(|(s, c)| (s as u16, c))
    }
}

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
    pub time_cancast: u64,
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
    /// NPC::Process tic_timer for the mana regen
    pub mana_tic: Timer,
}

/// `Mob::m_dont_*_me_before`: the target's own gates (shared by every caster)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AiGates {
    pub heal: u64,
    pub buff: u64,
    pub dot: u64,
    pub root: u64,
    pub snare: u64,
    /// `m_dont_cure_me_before` (a merc's cure)
    pub cure: u64,
}

// The lists a test gives `load_npc_spell_list` in place of the database's (by `npc_spells` id; per thread, the tests' own).
#[cfg(test)]
thread_local! {
    pub(crate) static TEST_SPELL_LISTS: std::cell::RefCell<std::collections::HashMap<u32, (NpcSpells, Vec<NpcSpellsEntries>)>> =
        Default::default();
}

/// DBnpcspells_Struct (one list)
struct DbList {
    header: NpcSpells,
    entries: Vec<NpcSpellsEntries>,
}

/// `npc_spells_cache` and `npc_spellseffects_cache` of ZoneDatabase, for one zone. `None`: the table has no such list, not asked
/// again (`npc_spells_loadtried`). Guard: a query that failed is not remembered; the C++ gives the list up until a reload.
#[derive(Default)]
pub struct SpellListCache {
    lists: HashMap<u32, Option<Arc<DbList>>>,
    /// a list's own rows and its parent's
    effects: HashMap<u32, Option<Arc<[Vec<NpcSpellsEffectsEntries>; 2]>>>,
    /// a read of any list failed since the cache was started
    pub(crate) failed: bool,
}

impl Server {
    /// `AISpellVar` as the NPC constructor leaves it (npc.cpp:316-327): the rules' values
    fn default_ai_vars(&self) -> AiVars {
        let rule = |name: &str| self.rules.i(name).max(0) as u32;
        AiVars {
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
        }
    }

    /// ZoneDatabase::GetNPCSpells
    async fn load_npc_spell_list(&mut self, id: u32) -> Option<Arc<DbList>> {
        if id == 0 {
            return None;
        }
        #[cfg(test)]
        if let Some((header, entries)) = TEST_SPELL_LISTS.with(|m| m.borrow().get(&id).cloned()) {
            return Some(Arc::new(DbList { header, entries }));
        }
        if let Some(z) = &self.zone
            && let Some(l) = z.spawns.spell_lists.lists.get(&id)
        {
            return l.clone();
        }
        let list = match self.read_npc_spell_list(id).await {
            Ok(l) => l.map(Arc::new),
            Err(e) => {
                crate::log!(Error, "NPC spell list [{id}] could not be read: {e}");
                self.zone
                    .iter_mut()
                    .for_each(|z| z.spawns.spell_lists.failed = true);
                return None;
            }
        };
        if let Some(z) = self.zone.as_mut() {
            z.spawns.spell_lists.lists.insert(id, list.clone());
        }
        list
    }

    async fn read_npc_spell_list(&self, id: u32) -> R<Option<DbList>> {
        let mut c = self.db.conn().await?;
        let rows = self
            .db
            .repo::<NpcSpells>()
            .get_where(&mut c, &format!("id = {id}"))
            .await?;
        let Some(header) = rows.into_iter().next() else {
            return Ok(None);
        };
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
            .await?;
        Ok(Some(DbList { header, entries }))
    }

    /// NPC::AI_AddNPCSpells for a freshly spawned NPC (the list, its parent list, the casting variables).
    pub(crate) async fn npc_add_spells(&mut self, n: &mut Npc) {
        self.npc_init_mana(n);
        self.npc_add_spell_effects(n).await;
        // NPC::NPC starts a type whose list is one of the bot lists (3001 to 3016, `BotSpellIDs`) with `AI_Bot_Start`: it runs
        // `Mob::AI_Start`, the special abilities and the spell effects, but not `AI_AddNPCSpells` of the list (npc.cpp:330-336,
        // bot.cpp:1781-1801, mob_ai.cpp:494). (The extra spells of `npc_add_extra_spells` stay: stock has none to add.)
        if (3001..=3016).contains(&n.npc_type.npc_spells_id) {
            return;
        }
        self.npc_load_spell_list(n).await;
    }

    /// NPC::AI_AddNPCSpells(npc_spells_id): the list and its parent become the NPC's casting list. A reload keeps the extra
    /// lists of an NPC that got them at its spawn.
    pub(crate) async fn npc_load_spell_list(&mut self, n: &mut Npc) {
        self.npc_load_own_spell_list(n).await;
        if n.gets_extra_spells {
            self.npc_add_extra_spells(n).await;
        }
    }

    async fn npc_load_own_spell_list(&mut self, n: &mut Npc) {
        let id = n.npc_type.npc_spells_id;
        n.spell_ai = None;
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
            let pick = innate_proc_pick;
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
            mana_tic: Timer::new(6000),
        }));
    }

    /// ZoneDatabase::GetNPCSpellsEffects of the list and of its parent: header row, then entries ORDER BY minlevel
    async fn load_npc_spell_effects(
        &mut self,
        id: u32,
    ) -> Option<Arc<[Vec<NpcSpellsEffectsEntries>; 2]>> {
        if let Some(z) = &self.zone
            && let Some(l) = z.spawns.spell_lists.effects.get(&id)
        {
            return l.clone();
        }
        let list = match self.read_npc_spell_effects(id).await {
            Ok(l) => l.map(Arc::new),
            Err(e) => {
                crate::log!(
                    Error,
                    "NPC spell effects list [{id}] could not be read: {e}"
                );
                self.zone
                    .iter_mut()
                    .for_each(|z| z.spawns.spell_lists.failed = true);
                return None;
            }
        };
        if let Some(z) = self.zone.as_mut() {
            z.spawns.spell_lists.effects.insert(id, list.clone());
        }
        list
    }

    async fn read_npc_spell_effects(
        &self,
        id: u32,
    ) -> R<Option<[Vec<NpcSpellsEffectsEntries>; 2]>> {
        let mut c = self.db.conn().await?;
        let header = self
            .db
            .repo::<NpcSpellsEffects>()
            .get_where(&mut c, &format!("id = {id}"))
            .await?;
        let Some(header) = header.first() else {
            return Ok(None);
        };
        let mut out = [vec![], vec![]];
        for (rows, list) in out.iter_mut().zip([id, header.parent_list]) {
            if list != 0 {
                *rows = self
                    .db
                    .repo::<NpcSpellsEffectsEntries>()
                    .get_where(
                        &mut c,
                        &format!("npc_spells_effects_id = {list} ORDER BY minlevel"),
                    )
                    .await?;
            }
        }
        Ok(Some(out))
    }

    /// NPC::AI_AddNPCSpellsEffects: the effect rows of the NPC's `npc_spells_effects_id` list and its parent
    /// list (parent rows the child list also has are skipped), filtered by level.
    pub(crate) async fn npc_add_spell_effects(&mut self, n: &mut Npc) {
        let id = n.npc_type.npc_spells_effects_id;
        n.spell_effects.clear();
        if id == 0 {
            return;
        }
        let Some(lists) = self.load_npc_spell_effects(id).await else {
            return;
        };
        let [own, parent] = &*lists;
        let level = i32::from(n.level);
        let ok = |e: &NpcSpellsEffectsEntries| {
            (i32::from(e.minlevel)..=i32::from(e.maxlevel)).contains(&level)
                && e.spell_effect_id > 0
        };
        let row = |e: &NpcSpellsEffectsEntries| {
            (e.spell_effect_id as u16, e.se_base, e.se_limit, e.se_max)
        };
        for e in parent.iter().filter(|e| ok(e)) {
            let r = row(e);
            // IsSpellEffectInList: a parent row the child list already has is skipped
            if !own.iter().any(|o| row(o) == r) {
                n.spell_effects.push(r);
            }
        }
        n.spell_effects
            .extend(own.iter().filter(|e| ok(e)).map(row));
    }

    /// NPC::CalcMaxMana (npc.cpp:2705): the type's `mana`, or (stat / 2 + 1) * level for a caster class, plus
    /// `spellbonuses.Mana` and `itembonuses.Mana`; zero for the other classes, never below 0. shortcut: the INT / WIS
    /// are the type's (the port's `npc_mob` takes no stat buffs either).
    pub(crate) fn npc_calc_max_mana(n: &Npc) -> i64 {
        let t = &n.npc_type.combat;
        let level = i64::from(n.level);
        let bonus = n.mob.buffs.stats.mana + n.item_bonuses.as_deref().map_or(0, |b| b.mana);
        match n.class_ {
            5 | 8 | 11..=14 | 24 | 27 | 30..=33 if t.mana == 0 => {
                (i64::from(t.intelligence) / 2 + 1) * level + bonus
            }
            2..=4 | 6 | 10 | 15 | 21..=23 | 25 | 29 | 34 if t.mana == 0 => {
                (i64::from(t.wisdom) / 2 + 1) * level + bonus
            }
            5 | 8 | 11..=14 | 24 | 27 | 30..=33 | 2..=4 | 6 | 10 | 15 | 21..=23 | 25 | 29 | 34 => {
                t.mana + bonus
            }
            _ => 0,
        }
        .max(0)
    }

    /// The NPC spawns with full mana.
    pub(crate) fn npc_init_mana(&self, n: &mut Npc) {
        let max = Self::npc_calc_max_mana(n);
        n.mob.max_mana = max;
        n.mob.mana = max;
    }

    /// `Mob::CalcMaxMana` where the C++ calls it (CalcBonuses after a buff change, SetMana): the maximum follows the
    /// bonuses; the current mana is left as it is.
    pub(crate) fn npc_refresh_max_mana(&mut self, id: u16) {
        if let Some(n) = self.entity.npcs.get_mut(&id)
            // Bot::CalcMaxMana and Merc::CalcMaxMana are their own (the bot and merc code keeps their maximum)
            && n.bot.is_none()
            && n.merc.is_none()
        {
            n.mob.max_mana = Self::npc_calc_max_mana(n);
        }
    }

    /// NPC::Process `tic_timer` mana regen: `mana_regen` plus, with `NPC:UseMeditateBasedManaRegen`, 2
    /// (engaged or no meditate skill) or `((meditate / 10 + (level - level / 4)) / 4) + 4`, else the
    /// sitting bonus of 3.
    pub(crate) fn npc_mana_regen(&mut self, id: u16) {
        let meditate = self.rules.b("NPC:UseMeditateBasedManaRegen");
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let skill = i64::from(self.combat_data.cap(n.class_, n.level, 31));
        let engaged = !n.combat.hate.is_empty();
        let bonus = if !meditate {
            if n.appearance == 1 { 3 } else { 0 }
        } else if !engaged && skill > 0 {
            let level = i64::from(n.level);
            ((skill / 10 + (level - level / 4)) / 4) + 4
        } else {
            2
        };
        let n = self.entity.npcs.get_mut(&id).unwrap();
        if n.mob.mana < n.mob.max_mana {
            n.mob.mana =
                (n.mob.mana + n.npc_type.combat.mana_regen + bonus).clamp(0, n.mob.max_mana);
        }
    }

    /// The spell lists `NpcHooks::extra_spell_lists` asks for, added to the NPC's own (stock: none).
    pub(crate) async fn npc_add_extra_spells(&mut self, n: &mut Npc) {
        n.gets_extra_spells = true;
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
            let vars = self.default_ai_vars();
            n.spell_ai = Some(Box::new(NpcAi {
                spells: vec![],
                autocast: Timer::new(vars.fail_recast.max(1)),
                vars,
                mana_tic: Timer::new(6000),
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
        self.npc_hp_ratio_f(id) as i32
    }

    /// `Mob::GetHPRatio`: a float, `(float) current_hp / max_hp * 100`, 0 without a maximum. `GetIntHPRatio` truncates it.
    fn npc_hp_ratio_f(&self, id: u16) -> f32 {
        let (hp, max) = if let Some(n) = self.entity.npcs.get(&id) {
            (n.current_hp, n.max_hp)
        } else if let Some(c) = self.entity.clients.get(&id) {
            (c.combat_hp(), c.max_hp)
        } else {
            return 100.0;
        };
        if max == 0 {
            return 0.0;
        }
        hp as f32 / max as f32 * 100.0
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
        self.can_buff_stack_slot(target, spell, caster_level, fail_if_overwrite) >= 0
    }

    /// `Mob::CanBuffStack`: the slot the buff would take (the first free one, or the first it overwrites), -1 when it does
    /// not stack (or the mob has it already), -2 when it stacks but there is no room. CheckStackConflict's refusals that
    /// say why (the Screech block, the complete heal blocker) tell a client target.
    pub(crate) fn can_buff_stack_slot(
        &mut self,
        target: u16,
        spell: &SpellData,
        caster_level: u8,
        fail_if_overwrite: bool,
    ) -> i32 {
        // the zone's random source is lent out for the check (it is a field of what is read): a formula 123 effect rolls on it
        // (spell_effects.cpp:3686)
        let Some(mut random) = self
            .zone
            .as_mut()
            .map(|z| std::mem::replace(&mut z.spawns.random, Box::new(Lowest)))
        else {
            return -1;
        };
        let mut rng = crate::combat::FormulaRandom(random.as_mut());
        let (slot, told) =
            self.can_buff_stack_told(target, spell, caster_level, fail_if_overwrite, &mut rng);
        if let Some(z) = self.zone.as_mut() {
            z.spawns.random = random;
        }
        if let Some(told) = told {
            self.tell_stack_block(target, spell, told);
        }
        slot
    }

    /// What `CheckStackConflict` says to a client whose buff it refused: SCREECH_BUFF_BLOCK (spells.cpp:3172), or the
    /// complete heal blocker's text (spells.cpp:3094-3096)
    pub(crate) fn tell_stack_block(
        &mut self,
        target: u16,
        spell: &SpellData,
        told: crate::buffs::Told,
    ) {
        let Some(c) = self.entity.clients.get_mut(&target) else {
            return;
        };
        match told {
            crate::buffs::Told::Screech => {
                c.message_string_args(289, 12448, &[spell.name.as_bytes()]);
            }
            crate::buffs::Told::CompleteHeal => {
                c.message(
                    0,
                    "You must wait before you can be affected by this spell again.",
                );
            }
        }
    }

    /// [`Self::can_buff_stack_slot`] without the telling: the slot and what the refusal says
    fn can_buff_stack_told(
        &self,
        target: u16,
        spell: &SpellData,
        caster_level: u8,
        fail_if_overwrite: bool,
        rng: &mut impl eq_formulas::rng::EqRandom,
    ) -> (i32, Option<crate::buffs::Told>) {
        let Some(mob) = self.spell_mob(target) else {
            return (-1, None);
        };
        let always_stack = crate::buffs::always_stack_spells(&self.rules);
        let Some(buffs) = self
            .entity
            .clients
            .get(&target)
            .map(|c| &c.buffs)
            .or_else(|| self.entity.npcs.get(&target).map(|n| &n.buffs))
        else {
            return (-1, None);
        };
        // GetMaxTotalSlots (an NPC's slots are made lazily: the ones past the list are free)
        let total = if mob.is_npc {
            crate::buffs::NpcSlots::of(&self.rules)
                .total
                .max(buffs.slots.len())
        } else {
            // Bot::GetMaxTotalSlots (bot.h:689) and Client::GetMaxTotalSlots (client.h:688): TOTAL_BUFFS; the slots past
            // the list are free (a client's list is empty until it has had a buff)
            crate::buffs::TOTAL_SLOTS.max(buffs.slots.len())
        };
        let new = crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: spell.id,
                caster_level,
                ticsremaining: 1,
                ..Default::default()
            },
            caster: 0,
        };
        let mut first_free = -2;
        for i in 0..total {
            let Some(old) = buffs.slots.get(i).and_then(Option::as_ref) else {
                if first_free == -2 {
                    first_free = i as i32;
                }
                continue;
            };
            let Some(entry) = self.spells.get(old.row.spell_id) else {
                if first_free == -2 {
                    first_free = i as i32;
                }
                continue;
            };
            // do not recast a buff the mob has on
            if old.row.spell_id == spell.id {
                return (-1, None);
            }
            match crate::buffs::compare_res(
                self.rules.f(),
                (entry, old),
                (spell, &new),
                mob.is_npc,
                &mob,
                &always_stack,
                self.res_block_rule(old.row.spell_id),
                rng,
            ) {
                v @ (crate::buffs::Stack::Reject
                | crate::buffs::Stack::RejectScreech
                | crate::buffs::Stack::RejectCompleteHeal) => return (-1, v.told()),
                crate::buffs::Stack::Replace if fail_if_overwrite => return (-1, None),
                crate::buffs::Stack::Replace if first_free == -2 => first_free = i as i32,
                _ => {}
            }
        }
        (first_free, None)
    }

    /// NPC::AICastSpell: try the NPC's spells of `types` on `tar` (or a hate list pick). True when one was
    /// started.
    fn npc_ai_cast(&mut self, id: u16, tar: u16, chance: u32, types: u32, innates: bool) -> bool {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return false;
        };
        let busy = n.spell_ai.is_none()
            || n.casting.is_casting()
            || (n.combat.stun.active() || n.buffs.mezzed)
            || n.buffs.silenced;
        let (my_pos, level) = (n.position, n.level);
        // IsNoCast: a pet told "spell hold" (see pets.rs `PetState::nocast`)
        let no_cast = n.pet.as_ref().is_some_and(|p| p.nocast);
        if busy || no_cast {
            return false;
        }
        // a rooted NPC out of reach of its target casts whatever it can
        let cast_only_option = self.is_rooted(id)
            && self
                .combat_body(id)
                .zip(self.combat_body(tar))
                .is_some_and(|(a, b)| !self.melee_range(a, b, false));
        if !cast_only_option && !innates && chance < 100 && self.random_percent() >= chance as i32 {
            return false;
        }
        let hp_ratio = self.npc_hp_ratio(id);
        // the escape and lifetap tests read the float (`GetHPRatio() <= ...`, mob_ai.cpp:210, :305)
        let hp_ratio_f = self.npc_hp_ratio_f(id);
        let (mana, max_mana) = self
            .entity
            .npcs
            .get(&id)
            .map_or((0, 0), |n| (n.mob.mana, n.mob.max_mana));
        // GetManaRatio
        let mana_ratio = if max_mana > 0 {
            mana * 100 / max_mana
        } else {
            100
        };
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
        let now = timer::current_time64();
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
            let mana_cost = i64::from(mana_cost);
            // `ST_HateList || ST_AETargetHateList` ignore the distance; `ST_AECaster || ST_AEBard || ST_AEClientV1` use the AE range
            // (mob_ai.cpp:117-126)
            let hate_list_target = matches!(f.target_type, 32 | 33);
            let ae_self = matches!(f.target_type, 4 | 40 | 2);
            // an escape spell ignores the distance (`dist2 = 0`)
            let dist2 = if types & ESCAPE != 0 { 0.0 } else { dist2 };
            let in_range = (hate_list_target
                || (ae_self && dist2 <= entry.aoe_range * entry.aoe_range)
                || dist2 <= entry.range * entry.range)
                && (mana_cost <= mana || mana == max_mana);
            // `... && time_cancast + zone->random.Int(0, 4) * 500 <= now`: the draw is only made once the range and
            // the mana passed (a short circuit), so a spell out of reach does not consume one
            if !in_range {
                continue;
            }
            let delay = self.zone.as_mut().map_or(0, |z| z.spawns.random.int(0, 4)) as u32 * 500;
            if s.time_cancast.wrapping_add(u64::from(delay)) > now {
                continue;
            }
            let g = |s: &Self, who: u16| s.ai_gates.get(&who).copied().unwrap_or_default();
            // `tar->IsPet() && tar->GetOwner()->IsOfClientBot()`: nobody heals or buffs a player's pet
            let clients_pet = self
                .entity
                .npcs
                .get(&tar)
                .and_then(|n| n.pet.as_ref())
                .is_some_and(|p| self.entity.clients.contains_key(&p.owner));
            let target_ok = f.target_type == 5 || tar == id;
            let chosen = match s.kind {
                HEAL => {
                    let ok = target_ok && g(self, tar).heal < now && !clients_pet;
                    let ratio = self.npc_hp_ratio(tar);
                    let max = if s.max_hp != 0 {
                        s.max_hp
                    } else {
                        self.rules.i("Spells:AI_HealHPPct")
                    };
                    let hurt = (s.min_hp..=max).contains(&ratio)
                        || (self.entity.clients.contains_key(&tar) && ratio <= 99);
                    (ok && hurt).then_some(tar)
                }
                ROOT => {
                    let t = self.hate_random(id);
                    t.filter(|&t| {
                        !self.is_rooted(t)
                            && !self.is_feared(t)
                            && (innates || self.roll(50))
                            && g(self, t).root < now
                            && self.can_buff_stack(t, &entry, level, true)
                    })
                }
                BUFF => (target_ok
                    && g(self, tar).buff < now
                    && !self.is_immune_to_spell(id, tar, &entry)
                    && self.can_buff_stack(tar, &entry, level, true)
                    && !(clients_pet && tar != id))
                    .then_some(tar),
                IN_COMBAT_BUFF => ((innates || self.roll(50))
                    && self.can_buff_stack(tar, &entry, level, true))
                .then_some(tar),
                ESCAPE => {
                    let spawn = self.entity.npcs[&id].spawn_point;
                    let near_bind = !self.rules.b("NPC:NPCGateNearBind")
                        && ((my_pos[0] - spawn[0]).powi(2) + (my_pos[1] - spawn[1]).powi(2)).sqrt()
                            < self.rules.i("NPC:NPCGateDistanceBind") as f32;
                    ((s.min_hp != 0 || hp_ratio_f <= self.rules.i("NPC:NPCGatePercent") as f32)
                        && !near_bind)
                        .then_some(tar)
                }
                SLOW | DEBUFF => {
                    let t = self.hate_random(id);
                    t.filter(|&t| {
                        mana_ratio >= 10
                            && (innates || self.roll(70))
                            && self.can_buff_stack(t, &entry, level, true)
                    })
                }
                NUKE => (mana_ratio >= 10
                    && (innates
                        || (self.roll(70) && self.can_buff_stack(tar, &entry, level, false))))
                .then_some(tar),
                DISPEL => ((innates || self.roll(15)) && self.count_dispellable_buffs(tar) > 0)
                    .then_some(tar),
                MEZ | CHARM => {
                    if s.kind == MEZ || self.entity.npcs[&id].pet.is_none() {
                        // a mez goes on another hater in reach (EntityList::GetTargetForMez), a charm on a
                        // random one
                        let t = if s.kind == MEZ {
                            self.target_for_mez(id)
                        } else {
                            self.hate_random(id)
                        };
                        t.filter(|&t| {
                            (innates || self.roll(20))
                                && self.can_buff_stack(t, &entry, level, true)
                        })
                    } else {
                        None
                    }
                }
                PET => (self.entity.npcs[&id].pet.is_none()
                    && self.pet_of(id).is_none()
                    && (innates || self.roll(25)))
                .then_some(tar),
                LIFETAP => (hp_ratio_f <= 95.0
                    && (innates || self.roll(50))
                    && self.can_buff_stack(tar, &entry, level, true))
                .then_some(tar),
                SNARE => (!self.is_rooted(tar)
                    && (innates || self.roll(50))
                    && g(self, tar).snare < now
                    && self.can_buff_stack(tar, &entry, level, true))
                .then_some(tar),
                DOT => ((innates || self.roll(60))
                    && g(self, tar).dot < now
                    && self.can_buff_stack(tar, &entry, level, true))
                .then_some(tar),
                _ => None,
            };
            let Some(t) = chosen else {
                continue;
            };
            // detrimental casts need to see the target (CheckLosFN)
            // shortcut: AICastSpell makes no such check for a mez or a charm (the cast itself refuses a target it
            // cannot see); upgrade with a scenario on a map
            if (f.detrimental || s.kind == BUFF) && t != id {
                let a = self.combat_body(id);
                let b = self.combat_body(t);
                if let (Some(a), Some(b)) = (a, b)
                    && !self.melee_los(a, b)
                {
                    return false;
                }
            }
            // CastSpell: DoCastingChecksOnCaster (caster_requirement_id) and OnTarget (cast_restriction)
            // refuse the cast: the next spell of the list
            if self.caster_requirement_fails(id, &entry)
                || self.target_restriction_fails(id, t, &entry)
            {
                continue;
            }
            let cast_ms = self.npc_begin_cast(id, i, t, mana_cost);
            // the gates the C++ passes as oDontDoAgainBefore (`Mob::DoCastSpell`: the time the cast ends and 100 ms): the next
            // buff on the target may come as soon as the autocast timer, which starts when the cast ends, allows it
            let until = now.wrapping_add(u64::from(cast_ms + 100));
            let gates = self.ai_gates.entry(t).or_default();
            match s.kind {
                HEAL => gates.heal = until,
                BUFF => gates.buff = until,
                DOT => gates.dot = until,
                ROOT => gates.root = until,
                SNARE => gates.snare = until,
                _ => {}
            }
            return true;
        }
        false
    }

    /// NPC::AICheckCloseBeneficialSpells: heal (and buff) the NPCs close to `caster` that it counts as
    /// friends. `types` holds only beneficial spell types.
    fn npc_close_beneficial(&mut self, caster: u16, chance: u32, range: f32, types: u32) -> bool {
        let Some(n) = self.entity.npcs.get(&caster) else {
            return false;
        };
        if n.spell_ai.is_none() || n.ai.ability(spec::NO_BUFF_HEAL_FRIENDS) != 0 {
            return false;
        }
        if chance < 100
            && self.zone.as_mut().map_or(0, |z| z.spawns.random.int(0, 99)) >= chance as i32
        {
            return false;
        }
        // an NPC without a primary faction is indifferent to everybody
        if self.primary_faction_of(caster) == 0 {
            return false;
        }
        let Some(me) = self.combat_body(caster) else {
            return false;
        };
        // the close mob list holds the caster too (`EntityList::ScanCloseMobs` walks all of mob_list), so it gets a
        // second try on itself
        let mut close: Vec<u16> = self
            .entity
            .npcs
            .values()
            .filter(|m| !m.p_depop && m.current_hp > 0)
            .filter(|m| {
                let d = (m.position[0] - me.pos[0]).powi(2)
                    + (m.position[1] - me.pos[1]).powi(2)
                    + (m.position[2] - me.pos[2]).powi(2);
                d.sqrt() <= range
            })
            .map(|m| m.id)
            .collect();
        close.sort_unstable();
        // narrowed to heals by the first other mob, for every mob after it (`spell_types`, npc.cpp:3474)
        let mut types = types;
        for mob in close {
            let Some(body) = self.combat_body(mob) else {
                continue;
            };
            if !self.melee_los(body, me) {
                continue;
            }
            if self.reverse_faction_con(mob, caster) >= eq_formulas::faction::value::KINDLY {
                continue;
            }
            if types & BUFF != 0 && mob != caster && !self.rules.b("NPC:BuffFriends") {
                types = HEAL;
            }
            if self.npc_ai_cast(caster, mob, 100, types, false) {
                return true;
            }
        }
        false
    }

    /// `Mob::IsFeared`: under a fear spell or fleeing at low health
    pub(crate) fn is_feared(&self, id: u16) -> bool {
        self.entity.mob_ref(id).is_some_and(|m| m.buffs.feared)
            || self.entity.npcs.get(&id).is_some_and(|n| n.ai.flee_mode)
    }

    fn is_rooted(&self, id: u16) -> bool {
        self.entity
            .npcs
            .get(&id)
            .map(|n| n.is_rooted())
            .or_else(|| self.entity.clients.get(&id).map(|c| c.is_rooted()))
            .unwrap_or(false)
    }

    /// Mob::GetHateRandom
    /// `EntityList::GetTargetForMez(caster)`: the first mob the caster hates that is not its target, within
    /// 150 units and in its line of sight
    pub(crate) fn target_for_mez(&self, caster: u16) -> Option<u16> {
        let (p, target, mut hate): ([f32; 4], Option<u16>, Vec<u16>) =
            if let Some(n) = self.entity.npcs.get(&caster) {
                (n.position, n.combat.target, n.combat.hate.ids().collect())
            } else {
                let c = self.entity.clients.get(&caster)?;
                (c.position, c.combat.target, c.combat.hate.ids().collect())
            };
        hate.sort_unstable();
        hate.into_iter().find(|&d| {
            d != caster
                && Some(d) != target
                && self.mob_pos(d).is_some_and(|q| {
                    (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2) <= 22250.0
                })
                // Mob::CheckLosFN: without a map everything is in sight
                && (self.zone.as_ref().is_none_or(|z| z.spawns.map.is_none())
                    || self.quest_check_los(caster, eq_quest_lua::LosTarget::Mob(u32::from(d))))
        })
    }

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
    fn npc_begin_cast(&mut self, id: u16, index: usize, target: u16, mana_cost: i64) -> u32 {
        // Mob::CastSpell raises EVENT_CAST_BEGIN for the AI's casts too (spells.cpp:247); an NPC's script cancels nothing
        let spell_id = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.spell_ai.as_ref())
            .map(|ai| ai.spells[index].spell_id);
        if let Some(spell) = spell_id {
            self.cast_begin_cancels(id, target, spell);
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return 0;
        };
        let Some(ai) = n.spell_ai.as_mut() else {
            return 0;
        };
        let s = ai.spells[index].clone();
        let Some(entry) = self.spells.get(s.spell_id).cloned() else {
            return 0;
        };
        // AIDoSpellCast: a spell with manacost -2 is cast with time 0 (instant, no mana); every other with -1
        // (the spell's own cast time). Before, the -2 spells took their cast time too.
        let cast_ms = if s.mana_cost == -2 {
            0
        } else {
            entry.formula.cast_time
        };
        // the autocast timer waits for the cast to end
        ai.autocast.disable();
        let mut cast = crate::spells::Cast::npc(
            entry.clone(),
            target,
            cast_ms.max(1),
            index,
            s.resist_adjust,
        );
        // CastSpell: an NPC at full mana casts for free when it cannot afford the spell; never more than it has
        let (mana, max) = (n.mob.mana, n.mob.max_mana);
        cast.mana = (if mana_cost > mana && mana == max {
            0
        } else {
            mana_cost.clamp(0, mana)
        }) as u32;
        cast.origin = n.position;
        n.mob.casting.active = Some(cast);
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
        cast_ms
    }

    /// EVENT_CAST of `CastedSpellFinished` (spells.cpp:1781), after the spell landed: "spell, caster, caster level, target id" for
    /// the caster's script (a client's, a bot's, a merc's or an NPC's), with the spell target Mob as the one extra (`args =
    /// { spell_target }`, taken when the cast began; null when the id names no mob).
    pub(crate) fn cast_event(
        &mut self,
        caster: u16,
        spell: u16,
        target: u16,
        t: Option<eq_quest_lua::EntRef>,
    ) {
        // GetCasterLevel(spell_id) (spells.cpp:1786): the level and the casting level bonuses, at least 1
        let level = self
            .spell_mob(caster)
            .map_or(1, |m| m.caster_level().max(1));
        let data = format!("{spell} {caster} {level} {target}");
        // the one extra is a null Mob when the id names none, for a client's script too (lua_parser_events.cpp:956-961)
        let t = t.unwrap_or_else(eq_quest_lua::EntRef::null);
        if self.entity.clients.contains_key(&caster) {
            self.quest_event_player_ex(crate::quest::Event::Cast, caster, &data, 0, None, Some(t));
        } else if self.entity.npcs.contains_key(&caster) {
            self.quest_event_npc(crate::quest::Event::Cast, caster, None, &data, 0, &[t]);
        }
    }

    /// `Mob::StopCastSpell(spell_id, true)` of a refused script cast, for whoever casts.
    pub(crate) fn stop_cast_spell(&mut self, id: u16, spell_id: u16) {
        if self.entity.clients.contains_key(&id) {
            self.send_spell_bar_enable(id, i32::from(spell_id));
        } else {
            self.npc_stop_cast_spell(id);
        }
    }

    /// `Mob::StopCastSpell` of a refused cast: an NPC's AI is told the cast failed (`AI_Event_SpellCastFinished(false, 1)`,
    /// spells.cpp:1390), which restarts its autocast timer at the failed cast recast; a client's spell bar is enabled again
    /// (`send_spell_bar_enable`, by the caller). A bot is no NPC here.
    pub(crate) fn npc_stop_cast_spell(&mut self, id: u16) {
        let fail = self.rules.i("Spells:AI_SpellCastFinishedFailRecast").max(0) as u32;
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if n.bot.is_some() {
            return;
        }
        if let Some(m) = n.merc.as_deref_mut() {
            m.ai.autocast.start_change(fail, false);
        } else if let Some(ai) = n.spell_ai.as_mut() {
            ai.autocast.start(ai.vars.fail_recast.max(1));
        } else {
            n.ai.bare_autocast
                .get_or_insert_with(|| Timer::new(1000))
                .start(fail.max(1));
        }
    }

    /// `Mob::CastSpell(spell_id, target_id, slot, cast_time)` from a script (the Lua default slot is
    /// `CastingSlot::Item`: no gem, mana or components). A client's cast runs the item-click path (whose refusals enable the
    /// spell bar again); an NPC's starts with OP_BeginCast and lands through `npc_finish_cast` after the cast time (-1 = the
    /// spell's own), or at once for 0. Already casting, an unknown spell or a target id that names nothing: no cast.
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
            // `!IsValidSpell`: StopCastSpell with the id given (spells.cpp:169)
            if self.entity.clients.contains_key(&caster) {
                self.send_spell_bar_enable(caster, spell as i32);
            } else {
                self.npc_stop_cast_spell(caster);
            }
            return;
        };
        // CastSpell zeroes a cast of the same spell before anything else (spells.cpp:153)
        self.zero_casting_if_same(caster, entry.id);
        // CastSpell refuses for a target id that names nothing (DoCastingChecksOnTarget, :199); the other refusals of the aim
        // come later, from DetermineSpellTargets in SpellFinished, whose `StopCasting` leaves the AI alone
        if self.cast_target_unresolved(target, &entry) {
            self.stop_cast_spell(caster, entry.id);
            return;
        }
        // (the target id a script gave goes to EVENT_CAST_BEGIN as it is, spells.cpp:247; `DoCastSpell` then makes it the caster's
        // for a spell that needs no target when it is 0 (:362-374), and EVENT_CAST and the landing go by that one. A client's cast
        // takes the id the script gave, as a click does, and is refused at its finish by `DetermineSpellTargets`; the aim below is
        // an NPC's, which refuses before it begins where C++ refuses after the begin (not ported))
        let requested = target;
        let ms = if cast_time < 0 {
            entry.formula.cast_time
        } else {
            cast_time as u32
        };
        // (a client's cast goes the item click's way before any aim: its implied targeting pass comes first, spells.cpp:173-192,
        // and its refusals then enable the spell bar)
        if self.entity.clients.contains_key(&caster) {
            // (the fades and the mana tap block are the item path's, after its checks: not twice)
            if !self
                .entity
                .clients
                .get(&caster)
                .is_some_and(|c| c.casting.is_casting())
                && self.caster_state_stops(caster, &entry)
            {
                self.stop_cast_spell(caster, entry.id);
                return;
            }
            self.cast_spell_from_item_slot(caster, requested, &entry, -1, ms)
                .await;
            return;
        }
        let Some(target) = self.spell_aim(caster, requested, &entry) else {
            return;
        };
        // `CastSpell` returns first for a caster that is casting (spells.cpp:163-171); then come the checks of
        // DoCastingChecksOnCaster (state, requirement, zone) and on the target (:196-204), then the fades and the mana tap block
        // (:207-228)
        let Some(n) = self.entity.npcs.get_mut(&caster) else {
            return;
        };
        if n.mob.casting.is_casting() || n.current_hp <= 0 || n.p_depop {
            // (a dead or leaving caster is no AI to tell)
            if n.mob.casting.is_casting() {
                self.npc_stop_cast_spell(caster);
            }
            return;
        }
        if self.caster_state_stops(caster, &entry)
            || self.caster_requirement_fails(caster, &entry)
            || self.target_restriction_fails(caster, target, &entry)
        {
            self.npc_stop_cast_spell(caster);
            return;
        }
        if self.cast_start_fades_and_mana_tap_blocks(caster, &entry) {
            // InterruptSpell(TARGET_NO_MANA, 0x121, spell_id) tells those near even when nothing was being cast
            self.send_npc_interrupt_line(caster);
            return;
        }
        // EVENT_CAST_BEGIN (spells.cpp:248): an NPC's script cannot cancel the cast
        self.cast_begin_cancels(caster, requested, entry.id);
        let cast_target = if requested == 0 && crate::spells::targetless_cast_type(&entry) {
            caster
        } else {
            requested
        };
        let Some(n) = self.entity.npcs.get_mut(&caster) else {
            return;
        };
        if ms > 0 {
            let mut cast = crate::spells::Cast::npc(entry.clone(), target, ms, usize::MAX, 0);
            cast.origin = n.position;
            cast.event_target = Some(cast_target);
            n.mob.casting.active = Some(cast);
        }
        // Mob::DoCastSpell tells those near "even instant cast spells" (spells.cpp:446) and then, with no cast time,
        // finishes the cast at once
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
        if ms == 0 {
            // CastedSpellFinished: the spell target is taken first, EVENT_CAST comes once SpellFinished answered true; a direct
            // SpellFinished (a script's, a proc's, #castspell) never raises it (spells.cpp:1744-1790, :2395)
            let event_ref = self.mob_entref(cast_target);
            self.spell_finished_unchecked(caster, cast_target, &entry, false)
                .await;
            if !self.spell_finished_false {
                self.cast_event(caster, entry.id, cast_target, event_ref);
            }
        }
    }

    /// (NPC::SpellProcess: a cast whose timer ran out is finished)
    /// The NPC AI's spell pass, once per loop: finish casts that are due, then the engaged / pursue /
    /// idle cast checks of NPCs whose autocast timer fired.
    pub(crate) async fn process_npc_spells(&mut self) {
        let ids: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| {
                (n.spell_ai.is_some() || n.ai.bare_autocast.is_some() || n.mob.casting.is_casting())
                    && n.current_hp > 0
                    && !n.p_depop
                    && !n.asleep
                    // `Aura::Process` replaces `NPC::Process` and never reaches `AI_Process` (aura.cpp:738-791): an aura casts only
                    // through its own timer
                    && n.aura.is_none()
            })
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            if self
                .entity
                .npcs
                .get_mut(&id)
                .and_then(|n| n.spell_ai.as_mut())
                .is_some_and(|ai| ai.mana_tic.check())
            {
                self.npc_mana_regen(id);
            }
            // a stun or a mez breaks a cast when it lands (`Mob::Stun`, `Mob::Mesmerize`), not here: a stunned
            // NPC's uninterruptible or persistent cast runs on (`NPC::Process` calls `SpellProcess` before the stun)
            let done = {
                let Some(n) = self.entity.npcs.get_mut(&id) else {
                    continue;
                };
                n.mob
                    .casting
                    .active
                    .as_mut()
                    .is_some_and(|c| c.timer.check())
            };
            if done {
                // boxed here, where a cast ends: the pass itself stays a small future
                Box::pin(self.npc_finish_cast(id)).await;
                continue;
            }
            let (due, engaged, target, idle_vars) = {
                let Some(n) = self.entity.npcs.get_mut(&id) else {
                    continue;
                };
                // IsPetStop: the pet does nothing; IsPetRegroup: not engaged, it idles
                let (stopped, regroup) = n
                    .pet
                    .as_ref()
                    .map_or((false, false), |p| (p.stop, p.regroup));
                if stopped {
                    continue;
                }
                let engaged = n.is_engaged() && !regroup;
                let target = n.combat.target.or_else(|| n.combat.hate.target());
                // a script's cast on an NPC without a spell list ends above; what is left of it is the autocast
                // timer an engaged fight started (`AI_Event_Engaged`), which only ever re-arms itself
                let casting = n.mob.casting.is_casting();
                match n.spell_ai.as_mut() {
                    Some(ai) => (
                        !casting && ai.autocast.check(),
                        engaged,
                        target,
                        Some(ai.vars.clone()),
                    ),
                    None => (
                        !casting && n.ai.bare_autocast.as_mut().is_some_and(|t| t.check()),
                        engaged,
                        target,
                        None,
                    ),
                }
            };
            if !due {
                continue;
            }
            let idle_vars = idle_vars.unwrap_or_else(|| self.default_ai_vars());
            // AI_*CastCheck disables the timer until something is cast or the no-spell recast starts
            let recast = |s: &mut Self, min: u32, max: u32| {
                // Mob::RandomTimer: no draw (14 s) unless min < max and both are set
                let ms = s.zone.as_mut().map_or(min, |z| {
                    crate::movement::random_timer(z.spawns.random.as_mut(), min as i32, max as i32)
                });
                if let Some(n) = s.entity.npcs.get_mut(&id) {
                    match n.spell_ai.as_mut() {
                        Some(ai) => ai.autocast.start(ms.max(1)),
                        None => {
                            if let Some(t) = n.ai.bare_autocast.as_mut() {
                                t.start(ms.max(1));
                            }
                        }
                    }
                }
            };
            if let (true, Some(t)) = (engaged, target) {
                // within combat range the NPC is engaged, farther away it pursues
                let close = self
                    .combat_body(id)
                    .zip(self.combat_body(t))
                    .is_some_and(|(a, b)| self.melee_range(a, b, false));
                // Mob::AI_Process returns before the cast checks while the mob runs from its fear point
                // (the same test as in `npc_melee_tick`)
                if self.rules.b("Combat:EnableFearPathing")
                    && self.entity.npcs.get(&id).is_some_and(|n| {
                        n.ai.currently_fleeing
                            && !(n.is_rooted() || (n.mob.buffs.stats.more.is_blind && close))
                    })
                {
                    continue;
                }
                // AI_Process: `if (DivineAura()) return;` ahead of the engaged and pursue casting
                if self
                    .entity
                    .npcs
                    .get(&id)
                    .is_some_and(|n| n.buffs.divine_aura)
                {
                    continue;
                }
                if close {
                    // NPC::AI_EngagedCastCheck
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
                        || self.npc_close_beneficial(
                            id,
                            v.engaged_beneficial_other_chance,
                            MOB_AI_SPELL_RANGE,
                            HEAL,
                        )
                        || self.npc_ai_cast(id, t, v.engaged_detrimental_chance, OFFENSIVE, false);
                    if !casted {
                        recast(self, v.engaged_no_sp_recast_min, v.engaged_no_sp_recast_max);
                    }
                } else {
                    // NPC::AI_PursueCastCheck
                    // AI_PursueCastCheck
                    let v = &idle_vars;
                    let casted = self.npc_ai_cast(id, t, v.pursue_detrimental_chance, PURSUE, true)
                        || self.npc_ai_cast(id, t, v.pursue_detrimental_chance, PURSUE, false);
                    if !casted {
                        recast(self, v.pursue_no_sp_recast_min, v.pursue_no_sp_recast_max);
                    }
                }
            } else {
                // NPC::AI_IdleCastCheck
                // AI_IdleCastCheck
                let v = &idle_vars;
                if !self.npc_ai_cast(id, id, v.idle_beneficial_chance, HEAL | BUFF | PET, false)
                    && !self.npc_close_beneficial(id, 33, MOB_AI_SPELL_RANGE, HEAL | BUFF)
                {
                    recast(self, v.idle_no_sp_recast_min, v.idle_no_sp_recast_max);
                }
            }
            // a casting NPC (not a bard) stands still
            if let Some(n) = self.entity.npcs.get_mut(&id)
                && n.mob.casting.is_casting()
                && n.class_ != 8
            {
                crate::movement::stop_navigation(n);
            }
        }
    }

    /// NPC::AI_Event_SpellCastFinished: the recast delay of the spell and the autocast timer.
    pub(crate) fn npc_cast_finished(&mut self, id: u16, ok: bool) {
        let now = timer::current_time64();
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let Some(cast) = n.mob.casting.active.take() else {
            return;
        };
        // Bot::AI_Bot_Event_SpellCastFinished: only the AI's own cast (gem slot 2) keeps a recast
        if let Some(b) = n.bot.as_deref_mut() {
            if cast.slot == crate::bot::spells::cast::AI_SLOT {
                b.spell_ai.event_cast_finished(
                    ok,
                    cast.spell.formula.recovery_time,
                    cast.spell.formula.recast_time,
                    now,
                );
            }
            return;
        }
        // NPC::AI_Event_SpellCastFinished of a merc: its `AIspells` are empty, so a finished cast of the AI's slot
        // restarts the autocast timer at its `GetSetAtTrigger` (1000 ms) or the failed cast recast
        if let Some(m) = n.merc.as_deref_mut() {
            if cast.slot == crate::bot::spells::cast::AI_SLOT {
                if ok {
                    let recovery = crate::merc_ai::AUTOCAST_TRIGGER;
                    m.ai.autocast.start_change(recovery, false);
                } else {
                    let fail = self.rules.i("Spells:AI_SpellCastFinishedFailRecast") as u32;
                    if let Some(m) = self
                        .entity
                        .npcs
                        .get_mut(&id)
                        .and_then(|n| n.merc.as_deref_mut())
                    {
                        m.ai.autocast.start_change(fail, false);
                    }
                }
            }
            return;
        }
        // a cast a script started has no recast to keep, and its slot is not the AI's: `AI_Event_SpellCastFinished` does nothing for it
        // (spells.cpp:2862, `if (slot == 1)`)
        if cast.ai_index == usize::MAX {
            return;
        }
        let Some(ai) = n.spell_ai.as_mut() else {
            return;
        };
        if ok {
            let mut recovery = cast.spell.formula.recovery_time;
            if let Some(s) = ai.spells.get_mut(cast.ai_index) {
                if s.recast_delay >= 0 {
                    if s.recast_delay < 10000 {
                        s.time_cancast = now.wrapping_add(u64::from(s.recast_delay as u32 * 1000));
                    }
                } else {
                    s.time_cancast = now.wrapping_add(u64::from(cast.spell.formula.recast_time));
                }
            }
            // at least the timer's set_at_trigger: AI_Start makes it 1000 ms (the list is still empty then)
            recovery = recovery.max(1000);
            ai.autocast.start(recovery);
        } else {
            ai.autocast.start(ai.vars.fail_recast.max(1));
        }
    }

    /// `Mob::CastedSpellFinished` (spells.cpp:1498): a non bard that was hit, or moved, while casting must regain its
    /// concentration. A bot (`IsOfClientBot`) rolls on its Channeling skill and the channel bonuses, any other NPC on
    /// 85 less a point per hit; moving away from the place the cast began costs 25 per squared unit, and 5 or more
    /// units loses it. shortcut: a cast without a recorded start position (origin all 0) is not checked.
    fn npc_regain_concentration_fails(
        &mut self,
        id: u16,
        spell: &std::sync::Arc<crate::spell_data::SpellData>,
        item_slot: i16,
        origin: [f32; 4],
        attacks: u8,
    ) -> bool {
        let Some(n) = self.entity.npcs.get(&id) else {
            return false;
        };
        if n.class_ == 8 || origin == [0.0; 4] || spell.uninterruptible {
            return false;
        }
        let moved = n.position[0] != origin[0] || n.position[1] != origin[1];
        if attacks == 0 && !moved {
            return false;
        }
        let attacks = f32::from(attacks.min(15));
        let mut chance = if n.bot.is_some() {
            let skill = f32::from(self.bot_max_skill(
                eq_formulas::mob::skill::CHANNELING,
                n.class_,
                n.level,
            ));
            let bonus = self.bonus_sum_limit(id, if item_slot >= 0 { 344 } else { 235 }, None);
            let chance = 30.0 + skill / 400.0 * 100.0 - attacks * 2.0;
            chance + chance * bonus as f32 / 100.0
        } else {
            85.0 - attacks
        };
        if moved {
            let pos = self.entity.npcs[&id].position;
            let dx = (pos[0].abs() - origin[0].abs()).abs();
            let dy = (pos[1].abs() - origin[1].abs()).abs();
            if dx < 5.0 && dy < 5.0 {
                chance -= (dx * dx + dy * dy) * 25.0;
            } else {
                chance = 0.0;
            }
        }
        let roll = self
            .zone
            .as_mut()
            .map_or(0.0, |z| z.spawns.random.real(0.0, 100.0));
        let fails = roll > f64::from(chance);
        if !fails {
            // "<name> regains concentration and continues casting." to the clients near (spells.cpp:1563)
            self.tell_others_regain_cast(id);
        }
        fails
    }

    pub(crate) async fn npc_finish_cast(&mut self, id: u16) {
        let Some((spell, target, adjust, item_slot, origin, attacks, event_target)) = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.mob.casting.active.as_ref())
            .map(|c| {
                (
                    c.spell.clone(),
                    c.target.unwrap_or(0),
                    c.resist_adjust,
                    c.inv_slot(),
                    c.origin,
                    c.attacks,
                    c.event_target,
                )
            })
        else {
            return;
        };
        if self.npc_regain_concentration_fails(id, &spell, item_slot, origin, attacks) {
            self.interrupt_active_spell(id);
            return;
        }
        // a bot's item click: the item a charge is taken from is found before the spell lands
        let is_bot = self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some());
        let charge_slot = if is_bot && item_slot >= 0 {
            self.bot_item_slot_to_consume_charge(id, spell.id, item_slot)
        } else {
            -1
        };
        // (a corpse is a mob upstream: a bot's or a merc's resurrection lands on one; no other spell does)
        // EVENT_CAST's target is the Mob the cast began with: SpellFinished redirects only its own copy (spells.cpp:1468, :2407)
        let event_id = event_target.unwrap_or(target);
        let event_ref = self.mob_entref(event_id);
        // SpellFinished begins with the Cazic Touch redirect to a tanking pet's owner (spells.cpp:2407-2422), before the range checks
        let target = self.cazic_touch_target(target, spell.id);
        let target_here = self.spell_mob(target).is_some() || self.rez_target(target, &spell);
        let (Some(mob), true) = (self.spell_mob(id), target_here) else {
            self.npc_cast_finished(id, false);
            return;
        };
        // SpellFinished (spells.cpp:2489-2552): out of sight, out of range or too close, and nothing lands
        // checked at the aim DetermineSpellTargets picks: self, group and caster-centred AE types aim at the caster
        let aimed = self.spell_aim(id, target, &spell);
        let aim = aimed.unwrap_or(target);
        if target != 0 && self.aim_range_check(id, aim, &spell, &mob).is_err() {
            self.npc_cast_finished(id, false);
            return;
        }
        if crate::beacons::is_ae_duration_spell(&spell) {
            // IsAEDurationSpell: the waves come from a beacon (at the caster for a point blank spell)
            let at = (spell.formula.target_type != crate::spell_targets::st::AE_CASTER)
                .then_some(target);
            if let Some(mut pos) = at
                .and_then(|t| self.mob_pos(t))
                .or_else(|| self.mob_pos(id))
            {
                pos[3] = 0.0;
                self.add_beacon(pos, id, &spell, adjust);
            }
        } else {
            // (a grouped bot's single target spell goes through `DoFinishedSpellSingleTarget` (spells.cpp:2570-2575): it gives up before
            // anything lands for its failed "GroupBuffing" check, and otherwise leaves past the refusal of a buff that did not take hold)
            let (bot_spread, spread_failed) =
                if crate::spell_targets::cast_action(spell.formula.target_type, spell.range)
                    == crate::spell_targets::CastAction::Single
                {
                    self.bot_single_spread(id, target, &spell)
                } else {
                    (false, false)
                };
            let targets = self.spell_target_list(id, target, &spell);
            self.note_distance_mods(id, target, &spell, &targets);
            if spell.formula.target_type == crate::spell_targets::st::TARGET_OPTIONAL {
                // SpellFinished: a target optional spell is sent as a projectile that lands when it arrives; with no bolt left
                // the cast is over (spells.cpp:2582-2587)
                if !self.try_spell_projectile(id, aim, &spell, 1.5).await {
                    self.npc_cast_finished(id, false);
                    return;
                }
            } else {
                let mut landed = Vec::with_capacity(targets.len());
                for t in targets {
                    landed.push(
                        self.land_spell_with(id, t, &mob, &spell, Some(adjust))
                            .await,
                    );
                }
                // SpellFinished returns false for a single target beneficial buff that did not take hold (spells.cpp:2590): no
                // mana, no event, the cast is over (CastedSpellFinished: StopCasting)
                if if bot_spread {
                    spread_failed
                } else {
                    self.single_buff_refused(&spell, &landed)
                } {
                    self.npc_cast_finished(id, false);
                    return;
                }
            }
        }
        // SpellFinished: the mana is used up (a script's cast uses the item slot: free)
        // through GetActSpellCost (the cost foci), never more than it has, or paid in hit points (SE_HPToMana)
        let used = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.mob.casting.active.as_ref())
            .filter(|c| c.ai_index != usize::MAX)
            .map(|c| c.mana as i32);
        if let Some(used) = used {
            let cost = i64::from(self.rules.f().act_spell_cost(
                &mob,
                spell.id,
                &spell.formula,
                used,
                false,
                &mut crate::combat::FormulaRandom(
                    self.zone.as_mut().unwrap().spawns.random.as_mut(),
                ),
            ));
            let have = self.entity.npcs.get(&id).map_or(0, |n| n.mob.mana);
            let cost = cost.min(have).max(0);
            if !(cost > 0 && self.do_hp_to_mana_convert(id, cost))
                && let Some(n) = self.entity.npcs.get_mut(&id)
            {
                n.mob.mana = (n.mob.mana - cost).max(0);
            }
        }
        // `Bot::SetEndurance`: SpellFinished's endurance cost is a no-op on an NPC but not on a bot (spells.cpp:2772-2776)
        let end_cost = i64::from(spell.formula.endurance_cost);
        if is_bot
            && end_cost != 0
            && let Some(n) = self.entity.npcs.get_mut(&id)
        {
            n.mob.endurance =
                (n.mob.endurance - end_cost.min(n.mob.endurance)).clamp(0, n.mob.max_end.max(0));
            crate::client_packet::heap(|| self.try_trigger_on_cast_requirement(id)).await;
        }
        if is_bot && item_slot >= 0 {
            self.bot_item_click_finished(id, item_slot, charge_slot)
                .await;
        }
        // Mob::CastedSpellFinished: TrySympatheticProc (a merc's or a bot's; an NPC's is no client, bot or merc)
        if self
            .entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.merc.is_some() || n.bot.is_some())
        {
            self.try_sympathetic_proc(id, target, &spell).await;
        }
        // EVENT_CAST, after SpellFinished answered true (spells.cpp:1744, :1781)
        if aimed.is_some() {
            self.cast_event(id, spell.id, event_id, event_ref);
        }
        self.npc_cast_finished(id, true);
    }
}

/// The low end of every range: what stands in the zone's random source while it is lent out.
pub(crate) struct Lowest;

impl crate::random::ZoneRandom for Lowest {
    fn int(&mut self, low: i32, high: i32) -> i32 {
        low.min(high)
    }
    fn real(&mut self, low: f64, high: f64) -> f64 {
        low.min(high)
    }
}

impl Server {
    /// `Mob::CountDispellableBuffs`: the beneficial, not permanent buffs without counters
    pub(crate) fn count_dispellable_buffs(&self, id: u16) -> usize {
        let Some(m) = self.entity.mob_ref(id) else {
            return 0;
        };
        m.buffs
            .slots
            .iter()
            .flatten()
            .filter(|b| b.row.counters == 0)
            .filter_map(|b| self.spells.get(b.row.spell_id))
            // mob.cpp:5607 asks goodEffect itself, not IsDetrimentalSpell
            .filter(|sp| sp.formula.good_effect != 0 && sp.formula.buff_duration_formula != 50)
            .count()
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
        s.formula.target_type = 5; // ST_Target (type 1 is a projectile bolt)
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
            mana_tic: Timer::new(6000),
        }));
    }

    /// `NPC::AICastSpell` ignores the distance for a hate list spell (ST_HateList 33, ST_AETargetHateList 32) and uses the AE range for
    /// ST_AECaster, ST_AEBard and ST_AEClientV1 (mob_ai.cpp:117-126): such a spell with a range of 0 is cast at a target in reach; a
    /// spell of a pet or beam type is not exempt from its range (they were taken for the hate list ones).
    #[tokio::test]
    async fn a_hate_list_or_ae_spell_with_no_range_is_cast_at_a_target_in_reach() {
        // (target type, aoe range, casts)
        for (target_type, aoe_range, casts) in [
            (33, 0.0, true),
            (32, 0.0, true),
            (2, 100.0, true),
            (4, 100.0, true),
            (14, 100.0, false),
            (44, 100.0, false),
        ] {
            let (mut s, _client, nid) = fixture();
            give_spell(&mut s, nid, NUKE, 0, -1);
            let mut sp = nuke(900);
            sp.formula.target_type = target_type;
            sp.range = 0.0;
            sp.aoe_range = aoe_range;
            s.spells.insert_for_test(sp);
            s.process_npc_spells().await;
            assert_eq!(
                s.entity.npcs[&nid].casting.is_casting(),
                casts,
                "target type {target_type}"
            );
        }
    }

    /// AI_AddNPCSpells: the list's own proc replaces the parent's whenever it is 0 or more, valid or not; only a
    /// negative one leaves the parent's.
    #[test]
    fn a_child_list_proc_of_zero_cancels_the_parents_proc() {
        let parent = Some((500, 3));
        assert_eq!(innate_proc_pick(-1, 7, parent), Some((500, 3)));
        assert_eq!(innate_proc_pick(600, 7, parent), Some((600, 7)));
        assert_eq!(innate_proc_pick(0, 7, parent), None);
        assert_eq!(innate_proc_pick(1, 7, parent), None);
        assert_eq!(innate_proc_pick(-1, 7, Some((-1, 0))), None);
    }

    /// `EntityList::GetTargetForMez`: a hater in reach that is not the caster's target; none when the only
    /// hater is the target or out of 150 units.
    #[test]
    fn the_mez_target_is_another_hater_in_reach() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().position = [10.0, 0.0, 0.0, 0.0];
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.position = [0.0; 4];
        n.combat.hate.add(client, 50, 0);
        n.combat.target = None;
        assert_eq!(s.target_for_mez(npc), Some(client));
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(client);
        assert_eq!(s.target_for_mez(npc), None, "not the caster's target");
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.target = None;
        s.entity.clients.get_mut(&client).unwrap().position = [151.0, 0.0, 0.0, 0.0];
        assert_eq!(s.target_for_mez(npc), None, "out of reach");
    }

    /// `NPC::AICastSpell` casts through `Mob::CastSpell`, which raises EVENT_CAST_BEGIN (spells.cpp:247). Before,
    /// an NPC's own AI casts raised only EVENT_CAST.
    #[tokio::test]
    async fn an_npcs_ai_cast_raises_the_cast_begin_event() {
        let (mut s, client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, -1);
        let dir = std::env::temp_dir().join(format!("zz_ai_cast_begin_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "function event_cast_begin(e) e.self:SetEntityVariable('begin', e.target:GetID()) end\n",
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
        s.process_npc_spells().await;
        s.quest_flush().await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        assert_eq!(
            s.quest_prox.npc_vars.get(&(nid, "begin".to_string())),
            Some(&client.to_string())
        );
        let _ = std::fs::remove_dir_all(&dir);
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

    /// `Mob::DoCastSpell`'s `oSpellWillFinish` is `now + cast time + 100`: the gate an NPC puts on its target after a cast
    /// ends where the autocast timer (recovery time) lets the next spell come. Before, it was the cast time plus the recovery
    /// time plus a second: the next buff found the gate shut, the check cast nothing and the NPC waited 6 to 60 s.
    #[tokio::test]
    async fn the_dont_do_again_gate_ends_with_the_cast_and_100_ms() {
        let (mut s, client, nid) = fixture();
        give_spell(&mut s, nid, DOT, 0, -1);
        s.buffs_mut(client).unwrap().slots.resize_with(25, || None);
        let now = crate::timer::current_time();
        s.process_npc_spells().await;
        assert!(s.entity.npcs[&nid].casting.is_casting(), "the cast began");
        let cast_time = s.spells.get(900).unwrap().formula.cast_time;
        assert_eq!(s.ai_gates[&client].dot, u64::from(now + cast_time + 100));
    }

    /// `Mob::AI_Init`: a new mob may not be buffed for 400 ms. An idle NPC whose list was just built looks at once, finds no buff
    /// to cast and waits its idle recast (6 to 60 s), as the C++ NPCs do. Before, it cast at once.
    #[tokio::test]
    async fn a_new_npcs_first_idle_look_finds_no_buff_to_cast() {
        let (mut s, _client, nid) = fixture();
        give_spell(&mut s, nid, BUFF, 1, -1);
        let n = s.entity.npcs.get_mut(&nid).unwrap();
        n.combat.hate.clear();
        n.combat.target = None;
        let ai = n.spell_ai.as_mut().unwrap();
        ai.vars.idle_no_sp_recast_min = 6000;
        ai.vars.idle_no_sp_recast_max = 60000;
        ai.vars.idle_beneficial_chance = 100;
        s.process_npc_spells().await;
        assert!(
            !s.entity.npcs[&nid].casting.is_casting(),
            "inside the 400 ms"
        );
        let wait = s.entity.npcs[&nid]
            .spell_ai
            .as_ref()
            .unwrap()
            .autocast
            .remaining();
        assert!(
            (6000..=60000).contains(&wait),
            "waits the idle recast: {wait}"
        );
    }

    /// `Aura::Process` replaces `NPC::Process` and never reaches `AI_Process` (aura.cpp:738-791): an aura whose type has a spell list
    /// (`AI_Start` loads it all the same) does not run the NPC AI's casting; the same NPC without the aura does look for a spell.
    #[tokio::test]
    async fn an_aura_with_a_spell_list_does_not_run_the_npc_casting_ai() {
        for as_aura in [false, true] {
            let (mut s, client, nid) = fixture();
            give_spell(&mut s, nid, BUFF, 1, -1);
            crate::timer::set_for_test(crate::timer::current_time().wrapping_add(2000));
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            n.combat.hate.clear();
            n.combat.target = None;
            if as_aura {
                n.aura = Some(Box::new(crate::aura::AuraState {
                    owner: client,
                    aura_id: 1,
                    spell_id: 900,
                    distance: 100.0,
                    remove_timer: Timer::new(60_000),
                    process_timer: Timer::new(1000),
                    cast_timer: Timer::new(0),
                    movement_timer: Timer::new(1000),
                    kind: 0,
                    spawn_type: 0,
                    movement: 0,
                    trap: false,
                    icon: -1,
                    name: b"Test Aura".to_vec(),
                    seq: crate::aura::next_seq(),
                    released: false,
                    casted_on: Default::default(),
                    spawned_for: Default::default(),
                }));
            }
            let ai = n.spell_ai.as_mut().unwrap();
            ai.vars.idle_no_sp_recast_min = 6000;
            ai.vars.idle_no_sp_recast_max = 60000;
            ai.autocast.start(1);
            crate::timer::set_for_test(crate::timer::current_time().wrapping_add(50));
            s.process_npc_spells().await;
            let wait = s.entity.npcs[&nid]
                .spell_ai
                .as_ref()
                .unwrap()
                .autocast
                .remaining();
            // the NPC AI looked and restarted its timer at the idle recast; an aura's timer was left alone (still due)
            assert_eq!(wait > 1000, !as_aura, "as_aura {as_aura}: {wait}");
        }
    }

    /// The gate and the lifetap tests read `GetHPRatio()`, a float: 20.5% is not "20% or less" and 95.5% is not "95% or less"
    /// (mob_ai.cpp:210, :305), where the truncated ratio let the NPC cast.
    #[tokio::test]
    async fn the_escape_and_lifetap_spells_read_the_float_hp_ratio() {
        for (kind, priority, hp, casts) in [
            (ESCAPE, 1, 205, false),
            (ESCAPE, 1, 200, true),
            (LIFETAP, 0, 955, false),
            (LIFETAP, 0, 950, true),
        ] {
            let (mut s, _client, nid) = fixture();
            s.rules.set("NPC:NPCGateNearBind", "true");
            give_spell(&mut s, nid, kind, priority, -1);
            s.entity.npcs.get_mut(&nid).unwrap().current_hp = hp;
            s.process_npc_spells().await;
            assert_eq!(
                s.entity.npcs[&nid].casting.is_casting(),
                casts,
                "kind {kind} hp {hp}"
            );
        }
    }

    /// `NPC::AICastSpell` asks `tar->IsImmuneToSpell` before it buffs (mob_ai.cpp:176-181): a Lua mod's answer (a beneficial spell of
    /// an NPC is never immune by itself) keeps the NPC from casting the buff.
    #[tokio::test]
    async fn an_npc_does_not_cast_a_buff_its_target_is_immune_to() {
        for (immune, casts) in [(false, true), (true, false)] {
            let (mut s, _client, nid) = fixture();
            if immune {
                let dir = crate::quest::tests::mods_dir(
                    "immune",
                    "function IsImmuneToSpell(e) return { ignore_default = true, return_value = true } end",
                );
                crate::quest::tests::start_with_mods(&mut s, &dir);
            }
            give_spell(&mut s, nid, BUFF, 1, -1);
            let mut buff = nuke(901);
            buff.formula.detrimental = false;
            buff.formula.target_type = 6; // ST_Self
            buff.formula.buff_duration = 50;
            buff.formula.buff_duration_formula = 1;
            s.spells.insert_for_test(buff);
            s.buffs_mut(nid).unwrap().slots.resize_with(25, || None);
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            n.combat.hate.clear();
            n.combat.target = None;
            let ai = n.spell_ai.as_mut().unwrap();
            ai.spells[0].spell_id = 901;
            ai.vars.idle_beneficial_chance = 100;
            // the first look sets the 400 ms a new mob may not be buffed; the second one is past them
            s.process_npc_spells().await;
            crate::timer::set_for_test(20_000);
            let ai = s
                .entity
                .npcs
                .get_mut(&nid)
                .unwrap()
                .spell_ai
                .as_mut()
                .unwrap();
            ai.autocast.trigger();
            s.process_npc_spells().await;
            assert_eq!(
                s.entity.npcs[&nid].casting.is_casting(),
                casts,
                "immune {immune}"
            );
        }
    }

    /// NPC::AIDoSpellCast: an AI spell with manacost -2 is cast with time 0, instant and without mana. Before, it
    /// took the spell's cast time like the others.
    #[tokio::test]
    async fn an_ai_spell_with_manacost_minus_two_is_instant() {
        let (mut s, client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, -1);
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .spell_ai
            .as_mut()
            .unwrap()
            .spells[0]
            .mana_cost = -2;
        s.process_npc_spells().await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        crate::timer::set_for_test(10_002);
        s.process_npc_spells().await;
        assert!(
            s.entity.clients[&client].combat_hp() < 500,
            "the nuke landed at once, the cast time of the spell is 1 s"
        );
    }

    /// NPC::AICastSpell SpellType_Root: no root on a target that is feared (`!rootee->IsFeared()`), by a spell
    /// or fleeing at low health. Before, a fleeing NPC was rooted as if it was not feared.
    #[tokio::test]
    async fn an_npc_does_not_root_a_feared_target() {
        let (mut s, client, nid) = fixture();
        give_spell(&mut s, nid, ROOT, 0, -1);
        // CanBuffStack needs a free buff slot on the target
        s.buffs_mut(client).unwrap().slots.resize_with(25, || None);
        s.entity.clients.get_mut(&client).unwrap().buffs.feared = true;
        s.process_npc_spells().await;
        assert!(!s.entity.npcs[&nid].casting.is_casting(), "feared: no root");
        s.entity.clients.get_mut(&client).unwrap().buffs.feared = false;
        s.entity.npcs.get_mut(&nid).unwrap().ai.flee_mode = true;
        assert!(s.is_feared(nid), "fleeing is feared (mob.h IsFeared)");
        s.entity.npcs.get_mut(&nid).unwrap().ai.flee_mode = false;
        // the next look at the spells comes after the engaged recast pause
        for step in 1..=20 {
            crate::timer::set_for_test(10_000 + step * 700);
            s.process_npc_spells().await;
        }
        assert!(
            s.entity.npcs[&nid].casting.is_casting()
                || s.entity.npcs[&nid].spell_ai.as_ref().unwrap().spells[0].time_cancast != 0,
            "the root starts"
        );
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

    /// spells.cpp:1498: an NPC that moved 5 or more units while casting loses its concentration and the spell; one that
    /// stayed (and was not hit) casts it.
    #[tokio::test]
    async fn an_npc_that_moves_while_casting_loses_the_spell() {
        let (mut s, client, nid) = fixture();
        s.spells.insert_for_test(nuke(900));
        for moved in [false, true] {
            crate::timer::set_for_test(10000);
            s.entity.npcs.get_mut(&nid).unwrap().position = [5.0, 5.0, 0.0, 0.0];
            let hp = s.entity.clients[&client].combat_hp();
            s.quest_do(eq_quest_lua::HostAction::CastSpell {
                caster: u32::from(nid),
                target: u32::from(client),
                spell: 900,
                cast_time: -1,
            })
            .await;
            assert!(s.entity.npcs[&nid].casting.is_casting());
            if moved {
                s.entity.npcs.get_mut(&nid).unwrap().position[0] += 6.0;
            }
            crate::timer::set_for_test(11001);
            s.process_npc_spells().await;
            assert!(!s.entity.npcs[&nid].casting.is_casting());
            assert_eq!(
                s.entity.clients[&client].combat_hp() < hp,
                !moved,
                "the nuke lands only for an NPC that stayed (moved: {moved})"
            );
        }
    }

    /// Client::GetMaxTotalSlots (client.h:688): a client that has had no buff yet has room for one (its list is empty).
    #[tokio::test]
    async fn a_client_without_buffs_has_room_for_a_buff() {
        let (mut s, client, _nid) = fixture();
        let mut b = nuke(902);
        b.formula.detrimental = false;
        b.formula.good_effect = 1;
        b.formula.target_type = 5;
        b.formula.effect_id[0] = 1;
        b.formula.base_value[0] = 10;
        b.formula.buff_duration_formula = 3;
        b.formula.buff_duration = 50;
        assert!(s.entity.clients[&client].buffs.slots.is_empty());
        assert!(s.can_buff_stack(client, &b, 10, true));
    }

    /// A script's `Mob:CastSpell(buff, self, 10, 4000)` on an NPC: a good self spell with a duration lands as a buff
    /// once the cast time is up (NPC::CastSpell, SpellFinished, SpellOnTarget, AddBuff).
    #[tokio::test]
    async fn a_script_cast_of_a_self_buff_lands_a_buff() {
        let (mut s, _client, nid) = fixture();
        let mut b = nuke(901);
        b.formula.detrimental = false;
        b.formula.good_effect = 1;
        b.formula.target_type = 6; // ST_Self
        b.formula.effect_id[0] = 1;
        b.formula.base_value[0] = 10;
        b.formula.buff_duration_formula = 3;
        b.formula.buff_duration = 50;
        s.spells.insert_for_test(b);
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(nid),
            spell: 901,
            cast_time: 4000,
        })
        .await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        crate::timer::set_for_test(15001);
        s.process_npc_spells().await;
        assert!(!s.entity.npcs[&nid].casting.is_casting());
        assert!(
            s.entity.npcs[&nid]
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 901),
            "the buff landed"
        );
    }

    /// `Mob:SetBuffDuration(spell, duration, level)` (lua_mob.cpp:2615): the buff lands again at the level given and keeps
    /// the duration set.
    #[tokio::test]
    async fn set_buff_duration_with_a_level_lands_the_buff_at_that_level() {
        let (mut s, _client, nid) = fixture();
        let mut b = nuke(902);
        b.formula.detrimental = false;
        b.formula.good_effect = 1;
        b.formula.target_type = 6;
        b.formula.effect_id[0] = 1;
        b.formula.base_value[0] = 10;
        b.formula.buff_duration_formula = 3;
        b.formula.buff_duration = 50;
        s.spells.insert_for_test(b);
        assert!(s.spell_on_target(nid, nid, 902).await);
        let buff = |s: &Server| {
            s.entity.npcs[&nid]
                .buffs
                .slots
                .iter()
                .flatten()
                .find(|b| b.row.spell_id == 902)
                .map(|b| (b.row.caster_level, b.row.ticsremaining))
        };
        let (level, _) = buff(&s).expect("the buff");
        assert_ne!(level, 41);
        s.quest_act(
            nid,
            eq_quest_lua::ActOp::SetBuffDuration {
                spell: 902,
                duration: 21,
                level: 41,
            },
        )
        .await;
        assert_eq!(buff(&s), Some((41, 21)));
        // no level: the buff stays as it is, with the new duration
        s.quest_act(
            nid,
            eq_quest_lua::ActOp::SetBuffDuration {
                spell: 902,
                duration: 9,
                level: -1,
            },
        )
        .await;
        assert_eq!(buff(&s), Some((41, 9)));
    }

    /// `Mob::SpellOnTarget`: the spell's recourse_link is cast by the caster on itself; a recourse equal to the
    /// spell's own id does nothing.
    #[tokio::test]
    async fn recourse_link_casts_the_recourse_on_the_caster() {
        let (mut s, client, nid) = fixture();
        let mut buff = nuke(906);
        buff.formula.detrimental = false;
        buff.formula.good_effect = 1;
        buff.formula.target_type = 6;
        buff.formula.effect_id[0] = 1;
        buff.formula.base_value[0] = 10;
        buff.formula.buff_duration_formula = 3;
        buff.formula.buff_duration = 50;
        s.spells.insert_for_test(buff);
        let mut a = nuke(904);
        a.extra.ints.recourse_link = 906;
        s.spells.insert_for_test(a);
        let mut own = nuke(905);
        own.extra.ints.recourse_link = 905;
        s.spells.insert_for_test(own);
        let has = |s: &Server| {
            s.entity.clients[&client]
                .mob
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 906)
        };
        assert!(s.spell_on_target(client, nid, 905).await);
        assert!(!has(&s), "a recourse of its own id does nothing");
        assert!(s.spell_on_target(client, nid, 904).await);
        assert!(has(&s), "the caster got the recourse buff");
    }

    /// `Mob:BuffFadeBySlot(slot, recalc_bonuses)` (lua_mob.cpp:2183): without the recalculation the faded root still holds
    /// the mob until the next one.
    #[tokio::test]
    async fn buff_fade_by_slot_without_recalc_keeps_the_old_bonuses() {
        use eq_quest_lua::BuffFadeKind as K;
        let (mut s, _client, nid) = fixture();
        let mut b = nuke(903);
        b.formula.effect_id[0] = 99; // SE_Root
        b.formula.base_value[0] = 0;
        b.formula.buff_duration_formula = 3;
        b.formula.buff_duration = 50;
        s.spells.insert_for_test(b);
        assert!(s.spell_on_target(nid, nid, 903).await);
        let slot = s.entity.npcs[&nid]
            .buffs
            .slots
            .iter()
            .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 903))
            .expect("the root buff");
        assert!(s.entity.npcs[&nid].buffs.rooted, "rooted by the buff");
        s.quest_mob_op(
            nid,
            eq_quest_lua::MobOp::BuffFade(K::SlotNoRecalc(slot as u32)),
        );
        assert!(
            s.entity.npcs[&nid].buffs.slots[slot].is_none(),
            "the buff is gone"
        );
        assert!(
            s.entity.npcs[&nid].buffs.rooted,
            "the bonuses were not recalculated"
        );
        s.recalculate_buffs(nid);
        assert!(!s.entity.npcs[&nid].buffs.rooted);
        // and with the recalculation (the default form) the root is gone at once
        assert!(s.spell_on_target(nid, nid, 903).await);
        let slot = s.entity.npcs[&nid]
            .buffs
            .slots
            .iter()
            .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 903))
            .expect("the root buff again");
        s.quest_mob_op(nid, eq_quest_lua::MobOp::BuffFade(K::Slot(slot as u32)));
        assert!(!s.entity.npcs[&nid].buffs.rooted);
    }

    /// `Mob:SpellFinished(spell, target, slot, mana, inventory_slot, resist_adjust, proc)` (lua_mob.cpp:970): the spell
    /// lands at once and the adjust of the call does not outlive it.
    #[tokio::test]
    async fn a_script_spell_finished_lands_with_its_resist_adjust() {
        let (mut s, _client, nid) = fixture();
        let mut b = nuke(904);
        b.formula.detrimental = false;
        b.formula.good_effect = 1;
        b.formula.target_type = 6;
        b.formula.effect_id[0] = 1;
        b.formula.base_value[0] = 10;
        b.formula.buff_duration_formula = 3;
        b.formula.buff_duration = 50;
        s.spells.insert_for_test(b);
        s.quest_do(eq_quest_lua::HostAction::SpellFinished {
            caster: u32::from(nid),
            target: u32::from(nid),
            spell: 904,
            resist_adjust: 25,
            is_proc: false,
            slot: 22,
            mana_used: 0,
        })
        .await;
        assert!(
            s.entity.npcs[&nid]
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 904),
            "the buff landed"
        );
        assert_eq!(s.script_resist_adjust, None);
        assert!(!s.cast_is_proc);
    }

    /// `Mob:SpellFinished(spell, target, slot, mana_used)` of a client takes `mana_used` mana, except for an item or
    /// potion belt slot (spells.cpp:2753-2766), and never more than there is.
    #[tokio::test]
    async fn a_script_spell_finished_takes_the_mana_used_of_a_client() {
        let (mut s, client, nid) = fixture();
        s.spells.insert_for_test(nuke(905));
        let finish = |slot, mana_used| eq_quest_lua::HostAction::SpellFinished {
            caster: u32::from(client),
            target: u32::from(nid),
            spell: 905,
            resist_adjust: 0,
            is_proc: false,
            slot,
            mana_used,
        };
        s.entity.clients.get_mut(&client).unwrap().mana = 100;
        s.quest_do(finish(22, 30)).await;
        assert_eq!(
            s.entity.clients[&client].mana, 100,
            "an item click takes none"
        );
        s.quest_do(finish(21, 30)).await;
        assert_eq!(
            s.entity.clients[&client].mana, 100,
            "nor a potion belt slot"
        );
        s.quest_do(finish(20, 0)).await;
        assert_eq!(s.entity.clients[&client].mana, 100, "nor no mana");
        s.quest_do(finish(20, 30)).await;
        let left = s.entity.clients[&client].mana;
        assert!((0..100).contains(&left), "an ability slot pays: {left}");
        s.quest_do(finish(20, 5000)).await;
        assert_eq!(
            s.entity.clients[&client].mana, 0,
            "never more than there is"
        );
    }

    /// `NPC::CalcMaxMana` (npc.cpp:2705): (INT / 2 + 1) * level for an INT caster plus `spellbonuses.Mana` (SE 97) and
    /// `itembonuses.Mana`, never below 0, and 0 for a class that casts no mana; it follows a buff change and `SetMana`.
    #[tokio::test]
    async fn an_npcs_max_mana_follows_the_mana_bonuses() {
        let (mut s, _client, nid) = fixture();
        s.npc_refresh_max_mana(nid);
        assert_eq!(s.entity.npcs[&nid].mob.max_mana, 20, "(0 / 2 + 1) * 20");
        s.entity.npcs.get_mut(&nid).unwrap().mob.buffs.stats.mana = 50;
        s.npc_refresh_max_mana(nid);
        assert_eq!(s.entity.npcs[&nid].mob.max_mana, 70, "plus the spell bonus");
        s.entity.npcs.get_mut(&nid).unwrap().mob.buffs.stats.mana = -500;
        s.npc_refresh_max_mana(nid);
        assert_eq!(s.entity.npcs[&nid].mob.max_mana, 0, "never below 0");
        // SetMana(60) runs CalcMaxMana first and clamps to the new maximum
        s.entity.npcs.get_mut(&nid).unwrap().mob.buffs.stats.mana = 50;
        s.quest_mob_set(nid, "SetMana", [60.0, 0.0, 0.0, 0.0]);
        let m = &s.entity.npcs[&nid].mob;
        assert_eq!((m.max_mana, m.mana), (70, 60));
        s.quest_mob_set(nid, "SetMana", [500.0, 0.0, 0.0, 0.0]);
        assert_eq!(
            s.entity.npcs[&nid].mob.mana, 70,
            "clamped to the new maximum"
        );
    }

    /// The same for an NPC caster: it pays from its current mana (`mana_used` through the cost foci), never below 0.
    #[tokio::test]
    async fn a_script_spell_finished_takes_the_mana_used_of_an_npc() {
        let (mut s, client, nid) = fixture();
        s.spells.insert_for_test(nuke(906));
        let finish = |slot, mana_used| eq_quest_lua::HostAction::SpellFinished {
            caster: u32::from(nid),
            target: u32::from(client),
            spell: 906,
            resist_adjust: 0,
            is_proc: false,
            slot,
            mana_used,
        };
        {
            let n = &mut s.entity.npcs.get_mut(&nid).unwrap().mob;
            n.max_mana = 100;
            n.mana = 100;
        }
        s.quest_do(finish(22, 30)).await;
        assert_eq!(s.entity.npcs[&nid].mob.mana, 100, "an item slot takes none");
        s.quest_do(finish(20, 30)).await;
        let left = s.entity.npcs[&nid].mob.mana;
        assert!((0..100).contains(&left), "an ability slot pays: {left}");
        s.quest_do(finish(20, 5000)).await;
        assert_eq!(s.entity.npcs[&nid].mob.mana, 0, "never more than it has");
    }

    /// `Mob::AI_Event_Engaged` starts `AIautocastspell_timer` (300 ms) of every NPC, spells or not; each time it fires
    /// the cast check fails and re-arms it with `RandomTimer` of the engaged range, a draw of `zone->random`, and an idle
    /// NPC does the same with the idle range. A zone that skips them draws the other numbers of the seeded sequence.
    #[tokio::test]
    async fn an_npc_without_spells_draws_for_the_autocast_timer_once_it_was_engaged() {
        let (mut s, _client, nid) = fixture();
        let log = Arc::new(std::sync::Mutex::new(vec![]));
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Recorded(log.clone()));
        assert!(s.entity.npcs[&nid].spell_ai.is_none());
        process_at(&mut s, 10_000).await;
        assert!(log.lock().unwrap().is_empty(), "never engaged: no timer");
        s.ai_event_engaged(nid);
        process_at(&mut s, 10_100).await;
        assert!(log.lock().unwrap().is_empty(), "300 ms have not passed");
        process_at(&mut s, 10_400).await;
        assert_eq!(
            *log.lock().unwrap(),
            [(500, 1000)],
            "engaged, in reach: the engaged range"
        );
        // the hate list empties: the idle check re-arms it with the idle range
        s.entity.npcs.get_mut(&nid).unwrap().combat.hate.clear();
        s.entity.npcs.get_mut(&nid).unwrap().combat.target = None;
        process_at(&mut s, 11_500).await;
        process_at(&mut s, 20_000).await;
        assert_eq!(log.lock().unwrap()[1], (6000, 60000), "idle range");
    }

    async fn process_at(s: &mut Server, now: u32) {
        crate::timer::set_for_test(now);
        s.process_npc_spells().await;
    }

    /// `... && time_cancast + zone->random.Int(0, 4) * 500 <= now` (mob_ai.cpp:128) is the last term of the `&&` chain:
    /// the draw is made only for a spell in range and with the mana for it.
    #[tokio::test]
    async fn a_spell_out_of_range_does_not_draw_the_cast_delay() {
        let (mut s, client, nid) = fixture();
        let log = Arc::new(std::sync::Mutex::new(vec![]));
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Recorded(log.clone()));
        give_spell(&mut s, nid, NUKE, 1, 0);
        // far outside the nuke's range
        s.entity.npcs.get_mut(&nid).unwrap().position = [9000.0, 9000.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&nid).unwrap().mob.mana = 1000;
        s.entity.npcs.get_mut(&nid).unwrap().mob.max_mana = 1000;
        assert!(!s.npc_ai_cast(nid, client, 100, NUKE, false));
        assert!(
            log.lock()
                .unwrap()
                .iter()
                .all(|&(lo, hi)| (lo, hi) != (0, 4)),
            "no (0, 4) draw: {:?}",
            log.lock().unwrap()
        );
    }

    /// A script's cast on an NPC with a spell list leaves the autocast timer alone: only the AI's own slot restarts it
    /// (`AI_Event_SpellCastFinished(.., slot)`, mob_ai.cpp:1842).
    #[tokio::test]
    async fn a_script_cast_does_not_restart_the_autocast_timer() {
        let (mut s, client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, -1);
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .spell_ai
            .as_mut()
            .unwrap()
            .autocast
            .start(50_000);
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(client),
            spell: 900,
            cast_time: -1,
        })
        .await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        crate::timer::set_for_test(11001);
        s.process_npc_spells().await;
        assert!(!s.entity.npcs[&nid].casting.is_casting(), "it finished");
        let wait = s.entity.npcs[&nid]
            .spell_ai
            .as_ref()
            .unwrap()
            .autocast
            .remaining();
        assert!(wait > 40_000, "the timer runs on: {wait}");
    }

    /// A script's `CastSpell` goes through `DoCastingChecksOnCaster` too: a stunned, mezzed, feared, silenced or Divine Aura caster
    /// casts nothing (spells.cpp:536-570).
    #[tokio::test]
    async fn a_script_cast_of_a_stunned_or_silenced_npc_does_nothing() {
        for (state, casts) in [
            ("none", true),
            ("mez", false),
            ("fear", false),
            ("flee", false),
            ("silence", false),
            ("aura", false),
        ] {
            let (mut s, client, nid) = fixture();
            s.spells.insert_for_test(nuke(900));
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            match state {
                "mez" => n.buffs.mezzed = true,
                "fear" => n.buffs.feared = true,
                "flee" => n.ai.flee_mode = true,
                "silence" => n.buffs.silenced = true,
                "aura" => n.buffs.divine_aura = true,
                _ => {}
            }
            s.quest_do(eq_quest_lua::HostAction::CastSpell {
                caster: u32::from(nid),
                target: u32::from(client),
                spell: 900,
                cast_time: -1,
            })
            .await;
            assert_eq!(s.entity.npcs[&nid].casting.is_casting(), casts, "{state}");
        }
    }

    /// A refused script cast ends in `StopCastSpell` (spells.cpp:1390): an NPC's AI restarts its autocast timer at the failed
    /// cast recast (`AI_Event_SpellCastFinished(false, 1)`), a client's spell bar is enabled again.
    #[tokio::test]
    async fn a_refused_script_cast_restarts_the_autocast_timer_and_frees_the_spell_bar() {
        let (mut s, client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, -1);
        let fail = s.rules.i("Spells:AI_SpellCastFinishedFailRecast") as u32;
        assert!(fail > 0 && fail < 50_000, "{fail}");
        let cast = |caster: u16, target: u16, spell: u32| eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(caster),
            target: u32::from(target),
            spell,
            cast_time: -1,
        };
        for state in ["mez", "casting"] {
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            n.mob.casting.active = None;
            n.buffs.mezzed = state == "mez";
            if state == "casting" {
                n.mob.casting.active = Some(crate::spells::Cast::npc(
                    Arc::new(nuke(903)),
                    client,
                    30_000,
                    usize::MAX,
                    0,
                ));
            }
            n.spell_ai.as_mut().unwrap().autocast.start(50_000);
            s.quest_do(cast(nid, client, 900)).await;
            let wait = s.entity.npcs[&nid]
                .spell_ai
                .as_ref()
                .unwrap()
                .autocast
                .remaining();
            assert!(
                wait <= fail,
                "{state}: the timer waits the failed recast: {wait}"
            );
        }
        // a client's refused cast gives its spell bar back
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.buffs.mezzed = true;
        c.outbox.clear();
        s.quest_do(cast(client, nid, 900)).await;
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_ManaChange),
            "the spell bar is enabled again"
        );
    }

    /// `CastSpell` refuses for a target id that names nothing (spells.cpp:199: `StopCastSpell`, which restarts the autocast); a
    /// refusal of the aim that comes later, from `DetermineSpellTargets` (a pet spell of an NPC with no pet), ends in
    /// `StopCasting` with the AI left alone (mob_ai.cpp:1842 asks for slot 1).
    #[tokio::test]
    async fn only_a_target_that_names_nothing_restarts_the_autocast_of_a_script_cast() {
        let (mut s, client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, -1);
        let mut pet_spell = nuke(905);
        pet_spell.formula.target_type = 14; // ST_Pet
        pet_spell.formula.detrimental = false;
        s.spells.insert_for_test(pet_spell);
        let fail = s.rules.i("Spells:AI_SpellCastFinishedFailRecast") as u32;
        let wait = |s: &Server| {
            s.entity.npcs[&nid]
                .spell_ai
                .as_ref()
                .unwrap()
                .autocast
                .remaining()
        };
        let cast = |spell: u32, target: u16| eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(target),
            spell,
            cast_time: -1,
        };
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .spell_ai
            .as_mut()
            .unwrap()
            .autocast
            .start(50_000);
        s.quest_do(cast(905, client)).await;
        assert!(wait(&s) > 40_000, "a pet spell with no pet: {}", wait(&s));
        s.quest_do(cast(900, 9999)).await;
        assert!(wait(&s) <= fail, "a target id of nothing: {}", wait(&s));
    }

    /// `CastSpell` stops a cast whose nonzero target id names nothing in the zone (a despawned NPC): nothing begins (spells.cpp:196-200).
    #[tokio::test]
    async fn a_script_cast_at_a_despawned_target_does_not_begin() {
        let (mut s, client, nid) = fixture();
        s.spells.insert_for_test(nuke(900));
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: 9999,
            spell: 900,
            cast_time: -1,
        })
        .await;
        assert!(!s.entity.npcs[&nid].casting.is_casting(), "no cast");
        assert!(
            !s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_BeginCast),
            "no cast began"
        );
    }

    /// `DetermineSpellTargets` refuses a single target spell (ST_Target) with no target, a beneficial one too: SPELL_NEED_TAR
    /// (spells.cpp:2012-2040). Before, a beneficial one with a target id of 0 was aimed at the caster.
    #[tokio::test]
    async fn a_beneficial_single_target_spell_with_no_target_is_refused() {
        let (mut s, client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, -1);
        let mut buff = nuke(907);
        buff.formula.detrimental = false;
        s.spells.insert_for_test(buff);
        let entry = s.spells.get(907).unwrap().clone();
        assert_eq!(s.spell_aim(nid, 0, &entry), None, "no target");
        assert_eq!(s.spell_aim(nid, client, &entry), Some(client));
        // a script's cast of it takes no mana and restarts the autocast (the target id names nothing)
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: 0,
            spell: 907,
            cast_time: -1,
        })
        .await;
        assert!(!s.entity.npcs[&nid].casting.is_casting(), "no cast");
        assert!(
            !s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_BeginCast),
            "no cast began"
        );
    }

    /// `CastSpell` returns first for a caster that is casting (spells.cpp:163-171), before any check or fade: a casting NPC's second
    /// script cast leaves its Sanctuary alone; and a blocked mana tap says it was interrupted to those near (:224).
    #[tokio::test]
    async fn a_refused_script_cast_of_an_npc_fades_nothing_and_a_blocked_mana_tap_interrupts() {
        let (mut s, client, nid) = fixture();
        s.spells.insert_for_test(nuke(900));
        let mut sanct = nuke(901);
        sanct.formula.effect_id[0] = 312;
        sanct.formula.detrimental = false;
        sanct.formula.buff_duration = 50;
        sanct.formula.buff_duration_formula = 3;
        s.spells.insert_for_test(sanct);
        s.buffs_mut(nid).unwrap().slots.resize_with(25, || None);
        s.buffs_mut(nid).unwrap().slots[0] = Some(crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 901,
                caster_level: 10,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .buffs
            .stats
            .more
            .sanctuary = true;
        s.entity.npcs.get_mut(&nid).unwrap().mob.casting.active = Some(crate::spells::Cast::npc(
            Arc::new(nuke(903)),
            client,
            30_000,
            0,
            0,
        ));
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(client),
            spell: 900,
            cast_time: -1,
        })
        .await;
        assert!(
            s.buffs_mut(nid).unwrap().slots[0].is_some(),
            "already casting another spell: nothing faded"
        );
        // a mana tap at a target that may not be tapped
        s.entity.npcs.get_mut(&nid).unwrap().mob.casting.active = None;
        s.rules.set("Spells:ManaTapsOnAnyClass", "false");
        let mut tap = nuke(902);
        tap.formula.target_type = 13;
        tap.formula.effect_id[0] = 15;
        s.spells.insert_for_test(tap);
        s.entity.npcs.get_mut(&nid).unwrap().combat.target = Some(client);
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(client),
            spell: 902,
            cast_time: -1,
        })
        .await;
        assert!(!s.entity.npcs[&nid].casting.is_casting(), "blocked");
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_InterruptCast),
            "those near are told"
        );
    }

    /// A detrimental cast ends the caster's Sanctuary, whoever casts it and however (spells.cpp:207-209): a script's cast of an NPC
    /// too, before, only a gem cast did.
    #[tokio::test]
    async fn a_scripts_detrimental_cast_ends_the_casters_sanctuary() {
        let (mut s, client, nid) = fixture();
        s.spells.insert_for_test(nuke(900));
        let mut sanct = nuke(901);
        sanct.formula.effect_id[0] = 312;
        sanct.formula.detrimental = false;
        sanct.formula.buff_duration = 50;
        sanct.formula.buff_duration_formula = 3;
        s.spells.insert_for_test(sanct);
        s.buffs_mut(nid).unwrap().slots.resize_with(25, || None);
        s.buffs_mut(nid).unwrap().slots[0] = Some(crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 901,
                caster_level: 10,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .buffs
            .stats
            .more
            .sanctuary = true;
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(client),
            spell: 900,
            cast_time: -1,
        })
        .await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        assert!(
            s.buffs_mut(nid).unwrap().slots[0].is_none(),
            "Sanctuary ended"
        );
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
        // a second cast of another spell while casting does nothing (the same spell starts over, spells.cpp:153)
        s.spells.insert_for_test(nuke(901));
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(client),
            spell: 901,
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
        // ... and those near saw it begin, as for any cast (an instant one is announced as well)
        let begun = s.entity.clients[&client]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_BeginCast)
            .count();
        assert_eq!(
            begun, 2,
            "one begin for the timed cast, one for the instant one"
        );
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

    fn heal_spell(id: u16) -> SpellData {
        let mut s = nuke(id);
        s.formula.base_value[0] = 300;
        s.formula.detrimental = false;
        s.formula.target_type = 5;
        s.formula.mana = 40;
        s
    }

    fn caster_type(class: u8, mana: i64) -> NpcType {
        NpcType {
            class_: class,
            level: 20,
            max_hp: 1000,
            current_hp: 1000,
            combat: crate::combat_data::NpcCombatData {
                faction: 5,
                mana,
                mana_regen: 30,
                intelligence: 100,
                wisdom: 60,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// a healer cleric (a 40 mana heal) and a hurt ally of its faction, both without a target
    async fn healer_fixture() -> (Server, u16, u16) {
        let (mut s, _client, _) = fixture();
        std::sync::Arc::make_mut(&mut s.combat_data)
            .npc_factions
            .insert(5, 77);
        let mut healer = Npc::new(Arc::new(caster_type(2, 100)), 0, [0.0; 4], None);
        s.npc_init_mana(&mut healer);
        let hid = s.add_npc(healer);
        let mut ally = Npc::new(Arc::new(caster_type(1, 0)), 0, [10.0, 0.0, 0.0, 0.0], None);
        ally.current_hp = 100;
        let aid = s.add_npc(ally);
        give_spell(&mut s, hid, HEAL, 1, 0);
        s.spells.insert_for_test(heal_spell(900));
        (s, hid, aid)
    }

    #[test]
    fn npc_max_mana_is_the_type_mana_or_the_stat_formula_for_casters_only() {
        let (s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mana = |class: u8, mana: i64| {
            let mut n = Npc::new(Arc::new(caster_type(class, mana)), 0, [0.0; 4], None);
            s.npc_init_mana(&mut n);
            (n.mob.mana, n.mob.max_mana)
        };
        // wizard (INT 100): (100 / 2 + 1) * 20; cleric (WIS 60): (60 / 2 + 1) * 20
        assert_eq!(mana(12, 0), (1020, 1020));
        assert_eq!(mana(2, 0), (620, 620));
        // the type's own mana for a caster class, nothing for a warrior
        assert_eq!(mana(12, 250), (250, 250));
        assert_eq!(mana(1, 250), (0, 0));
    }

    #[tokio::test]
    async fn a_cast_costs_mana_and_an_npc_without_enough_does_not_cast() {
        let (mut s, client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, 0);
        {
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            n.mob.max_mana = 100;
            n.mob.mana = 30;
            n.spell_ai.as_mut().unwrap().spells[0].mana_cost = 50;
        }
        s.process_npc_spells().await;
        assert!(!s.entity.npcs[&nid].casting.is_casting(), "30 mana < 50");
        let n = s.entity.npcs.get_mut(&nid).unwrap();
        n.mob.mana = 100;
        n.spell_ai.as_mut().unwrap().autocast.trigger();
        s.process_npc_spells().await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        assert_eq!(s.entity.npcs[&nid].mob.mana, 100, "paid when it lands");
        crate::timer::set_for_test(11001);
        s.process_npc_spells().await;
        assert!(s.entity.clients[&client].combat_hp() < 500);
        assert_eq!(s.entity.npcs[&nid].mob.mana, 50);
    }

    #[tokio::test]
    async fn an_npc_at_full_mana_casts_what_it_cannot_afford_for_free_and_low_mana_stops_nukes() {
        let (mut s, _client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, 0);
        {
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            n.mob.max_mana = 10;
            n.mob.mana = 10;
            n.spell_ai.as_mut().unwrap().spells[0].mana_cost = 50;
        }
        s.process_npc_spells().await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        crate::timer::set_for_test(11001);
        s.process_npc_spells().await;
        assert_eq!(s.entity.npcs[&nid].mob.mana, 10, "a free cast");
        // under 10 percent mana no nuke is cast, whatever it costs
        let n = s.entity.npcs.get_mut(&nid).unwrap();
        n.mob.max_mana = 100;
        n.mob.mana = 9;
        let ai = n.spell_ai.as_mut().unwrap();
        ai.spells[0].mana_cost = 0;
        ai.spells[0].time_cancast = 0;
        ai.autocast.trigger();
        s.process_npc_spells().await;
        assert!(!s.entity.npcs[&nid].casting.is_casting());
    }

    #[tokio::test]
    async fn mana_regenerates_on_the_tic_up_to_the_maximum() {
        let (mut s, _client, nid) = fixture();
        let n = s.entity.npcs.get_mut(&nid).unwrap();
        n.mob.max_mana = 100;
        n.mob.mana = 50;
        n.npc_type = Arc::new(caster_type(12, 100));
        s.npc_mana_regen(nid);
        assert_eq!(s.entity.npcs[&nid].mob.mana, 80);
        s.npc_mana_regen(nid);
        s.npc_mana_regen(nid);
        assert_eq!(s.entity.npcs[&nid].mob.mana, 100, "capped at the maximum");
    }

    /// `NPC::Process` mana regen: with `NPC:UseMeditateBasedManaRegen` an NPC out of combat gains
    /// `((meditate / 10 + level - level / 4) / 4) + 4` (its Meditate skill is the cap of its class at its level) on top
    /// of `mana_regen`, an engaged one 2; without the rule a sitting NPC gets 3.
    #[tokio::test]
    async fn npc_mana_regen_follows_the_meditate_skill_and_the_sitting_bonus() {
        let (mut s, _client, nid) = fixture();
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((2, 20, 31), 200);
        {
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            n.mob.max_mana = 500;
            n.mob.level = 20;
            n.class_ = 2;
            n.npc_type = Arc::new(caster_type(2, 500));
        }
        let mana_after = |s: &mut Server| {
            s.entity.npcs.get_mut(&nid).unwrap().mob.mana = 50;
            s.npc_mana_regen(nid);
            s.entity.npcs[&nid].mob.mana
        };
        // no rule, standing: the plain regen
        assert_eq!(mana_after(&mut s), 80);
        s.entity.npcs.get_mut(&nid).unwrap().appearance = 1;
        assert_eq!(mana_after(&mut s), 83, "sitting adds 3");
        s.entity.npcs.get_mut(&nid).unwrap().appearance = 0;
        s.rules.set("NPC:UseMeditateBasedManaRegen", "true");
        // idle: ((200 / 10 + 20 - 5) / 4) + 4 = 12
        assert_eq!(s.combat_data.cap(2, 20, 31), 200, "the seeded cap");
        s.entity.npcs.get_mut(&nid).unwrap().combat.hate.clear();
        assert_eq!(mana_after(&mut s), 92);
        // engaged: 2
        let foe = s.entity.clients.keys().next().copied().unwrap();
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .combat
            .hate
            .add(foe, 1, 1);
        assert_eq!(mana_after(&mut s), 82);
    }

    #[tokio::test]
    async fn a_healer_npc_heals_a_hurt_ally_until_it_is_out_of_mana() {
        let (mut s, healer, ally) = healer_fixture().await;
        assert_eq!(s.entity.npcs[&healer].mob.max_mana, 100);
        let mut now = 10000;
        macro_rules! heal {
            () => {{
                now += 3000;
                crate::timer::set_for_test(now);
                let started = s.npc_close_beneficial(healer, 100, MOB_AI_SPELL_RANGE, HEAL);
                if started {
                    s.npc_finish_cast(healer).await;
                }
                started
            }};
        }
        assert!(heal!());
        // the heal's amount varies a little (healing modifiers), at least the base 300
        let after_one = s.entity.npcs[&ally].current_hp;
        assert!(after_one >= 400, "{after_one}");
        assert_eq!(s.entity.npcs[&healer].mob.mana, 60);
        assert!(heal!());
        let after_two = s.entity.npcs[&ally].current_hp;
        assert!(
            after_two >= after_one + 300 && after_two < 1000,
            "{after_two}"
        );
        // hurt again, but only 20 mana left and the heal costs 40
        s.entity.npcs.get_mut(&ally).unwrap().current_hp = 100;
        assert!(!heal!());
        assert_eq!(s.entity.npcs[&ally].current_hp, 100);
        // the regen tic brings it back
        s.npc_mana_regen(healer);
        assert!(heal!());
        assert!(s.entity.npcs[&ally].current_hp >= 400);
        // a healed ally is left alone
        s.entity.npcs.get_mut(&ally).unwrap().current_hp = 1000;
        s.entity.npcs.get_mut(&healer).unwrap().mob.mana = 100;
        assert!(!heal!());
    }

    /// The u32 clock wraps after 49.7 days: a gate or recast time kept from before must still pass after it.
    #[tokio::test]
    async fn a_healer_npc_heals_on_both_sides_of_the_clock_wrap() {
        let (mut s, healer, ally) = healer_fixture().await;
        let mut now = u64::from(u32::MAX) - 7_000;
        // before the wrap, across it, after it
        for n in 0..4 {
            now += 3_000;
            crate::timer::set_for_test64(now);
            s.entity.npcs.get_mut(&ally).unwrap().current_hp = 100;
            s.entity.npcs.get_mut(&healer).unwrap().mob.mana = 100;
            assert!(
                s.npc_close_beneficial(healer, 100, MOB_AI_SPELL_RANGE, HEAL),
                "heal {n}"
            );
            s.npc_finish_cast(healer).await;
            assert!(s.entity.npcs[&ally].current_hp >= 400, "heal {n}");
        }
        assert!(now > u64::from(u32::MAX));
    }

    #[tokio::test]
    async fn the_ally_heal_gates_range_faction_ability_gate_and_a_players_pet() {
        let (mut s, healer, ally) = healer_fixture().await;
        let cast = |s: &mut Server| s.npc_close_beneficial(healer, 100, MOB_AI_SPELL_RANGE, HEAL);
        // too far away
        s.entity.npcs.get_mut(&ally).unwrap().position = [500.0, 0.0, 0.0, 0.0];
        assert!(!cast(&mut s));
        s.entity.npcs.get_mut(&ally).unwrap().position = [10.0, 0.0, 0.0, 0.0];
        // a different faction is not a friend
        let mut other = caster_type(1, 0);
        other.combat.faction = 6;
        s.entity.npcs.get_mut(&ally).unwrap().npc_type = Arc::new(other);
        assert!(!cast(&mut s));
        s.entity.npcs.get_mut(&ally).unwrap().npc_type = Arc::new(caster_type(1, 0));
        // "does not heal or buff allies"
        s.entity.npcs.get_mut(&healer).unwrap().ai.special[spec::NO_BUFF_HEAL_FRIENDS] = 1;
        assert!(!cast(&mut s));
        s.entity.npcs.get_mut(&healer).unwrap().ai.special[spec::NO_BUFF_HEAL_FRIENDS] = 0;
        // a gate on the target (another healer just healed it)
        s.ai_gates.entry(ally).or_default().heal = u64::MAX;
        assert!(!cast(&mut s));
        s.ai_gates.clear();
        // a player's pet is not healed
        let client = *s.entity.clients.keys().next().unwrap();
        s.entity.npcs.get_mut(&ally).unwrap().pet =
            Some(crate::pets::PetState::new(client, vec![], 0, 0, 0));
        assert!(!cast(&mut s));
        s.entity.npcs.get_mut(&ally).unwrap().pet = None;
        assert!(cast(&mut s));
    }

    /// `Mob::AI_Init`: every mob that is made takes no buff for 400 ms, and a reused entity id starts fresh. Before, only
    /// an NPC with a spell list got the gate, at the first spell pass that saw it.
    #[tokio::test]
    async fn a_new_npc_takes_no_buff_for_400_ms() {
        let (mut s, _, _) = fixture();
        timer::set_for_test(20_000);
        let id = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        assert_eq!(s.ai_gates[&id].buff, 20_400);
        // bots and mercenaries go in by another door
        let id = s.add_bot(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        assert_eq!(s.ai_gates[&id].buff, 20_400);
    }

    /// `AICheckCloseBeneficialSpells` walks a close mob list that holds the caster: a hurt healer with nobody else near
    /// heals itself from it. Before, the caster was left out.
    #[tokio::test]
    async fn the_close_beneficial_check_tries_the_caster_too() {
        let (mut s, healer, ally) = healer_fixture().await;
        s.entity.npcs.get_mut(&ally).unwrap().position = [500.0, 0.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&healer).unwrap().current_hp = 100;
        assert!(s.npc_close_beneficial(healer, 100, MOB_AI_SPELL_RANGE, HEAL));
        assert!(s.ai_gates[&healer].heal > 0);
    }

    /// npc.cpp:3469: with `NPC:BuffFriends` false the first other mob narrows `spell_types` to heals, the caster's own
    /// try after it included; with nobody else near the caster still buffs itself.
    #[tokio::test]
    async fn with_buff_friends_off_a_neighbour_before_the_caster_leaves_it_heals_only() {
        let (mut s, _client, _) = fixture();
        std::sync::Arc::make_mut(&mut s.combat_data)
            .npc_factions
            .insert(5, 77);
        assert!(!s.rules.b("NPC:BuffFriends"));
        // the ally is added first: the lower id, so it is looked at before the caster
        let ally = s.add_npc(Npc::new(Arc::new(caster_type(1, 0)), 0, [10.0; 4], None));
        let mut healer = Npc::new(Arc::new(caster_type(2, 100)), 0, [0.0; 4], None);
        s.npc_init_mana(&mut healer);
        let healer = s.add_npc(healer);
        assert!(ally < healer);
        give_spell(&mut s, healer, BUFF, 1, 0);
        s.spells.insert_for_test(heal_spell(900));
        s.ai_gates.clear();
        let cast =
            |s: &mut Server| s.npc_close_beneficial(healer, 100, MOB_AI_SPELL_RANGE, HEAL | BUFF);
        s.entity.npcs.get_mut(&ally).unwrap().position = [500.0, 0.0, 0.0, 0.0];
        assert!(cast(&mut s), "alone, it buffs itself");
        s.entity.npcs.get_mut(&healer).unwrap().casting = Default::default();
        s.ai_gates.clear();
        // the ally near, itself past buffing (a gate): the caster gets no buff after it
        s.entity.npcs.get_mut(&ally).unwrap().position = [10.0, 0.0, 0.0, 0.0];
        s.ai_gates.entry(ally).or_default().buff = u64::MAX;
        assert!(!cast(&mut s));
    }

    /// a caster pet of the client, fighting `foe` (the fixture's hostile NPC)
    fn pet_fixture() -> (Server, u16, u16, u16) {
        let (mut s, client, foe) = fixture();
        let mut pet = Npc::new(
            Arc::new(caster_type(12, 100)),
            0,
            [3.0, 3.0, 0.0, 0.0],
            None,
        );
        pet.pet = Some(crate::pets::PetState::new(client, vec![], 0, 0, 0));
        pet.combat.hate.add(foe, 10, 0);
        pet.combat.target = Some(foe);
        s.npc_init_mana(&mut pet);
        let pid = s.add_npc(pet);
        give_spell(&mut s, pid, NUKE, 0, -1);
        (s, client, pid, foe)
    }

    /// The pass over the casting NPCs: a cast that ends kills an NPC that comes later in the same pass (a
    /// player's caster pet here). The dead NPC is out of the list at once (its corpse has the id); the pass
    /// goes on without it instead of stopping the zone.
    #[tokio::test]
    async fn a_cast_that_kills_a_later_npc_does_not_stop_the_pass() {
        let (mut s, client, nid) = fixture();
        let mut pet = Npc::new(
            Arc::new(NpcType {
                class_: 12,
                level: 5,
                max_hp: 1,
                current_hp: 1,
                ..Default::default()
            }),
            0,
            [3.0, 3.0, 0.0, 0.0],
            None,
        );
        pet.pet = Some(crate::pets::PetState::new(client, vec![], 0, 0, 0));
        let pid = s.add_npc(pet);
        assert!(pid > nid, "the pet comes later in the pass");
        give_spell(&mut s, nid, NUKE, 0, -1);
        give_spell(&mut s, pid, NUKE, 0, -1);
        {
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            n.combat.hate.add(pid, 1_000, 0);
            n.combat.target = Some(pid);
        }
        s.process_npc_spells().await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        crate::timer::set_for_test(11001);
        s.process_npc_spells().await;
        assert!(!s.entity.npcs.contains_key(&pid), "the nuke killed the pet");
        assert!(s.entity.npcs.contains_key(&nid));
    }

    #[tokio::test]
    async fn a_caster_pet_nukes_its_owners_target_and_pays_mana() {
        let (mut s, _client, pet, foe) = pet_fixture();
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .spell_ai
            .as_mut()
            .unwrap()
            .spells[0]
            .mana_cost = 30;
        s.process_npc_spells().await;
        assert!(s.entity.npcs[&pet].casting.is_casting());
        crate::timer::set_for_test(11001);
        s.process_npc_spells().await;
        assert!(
            s.entity.npcs[&foe].current_hp < 1000,
            "the nuke landed on the target"
        );
        assert_eq!(s.entity.npcs[&pet].mob.mana, 70);
    }

    #[tokio::test]
    async fn a_pet_on_spell_hold_or_stopped_does_not_cast_and_a_regrouping_pet_idles() {
        let (mut s, _client, pet, _foe) = pet_fixture();
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .pet
            .as_mut()
            .unwrap()
            .nocast = true;
        s.process_npc_spells().await;
        assert!(!s.entity.npcs[&pet].casting.is_casting(), "nocast");
        let p = s.entity.npcs.get_mut(&pet).unwrap();
        p.pet.as_mut().unwrap().nocast = false;
        p.pet.as_mut().unwrap().stop = true;
        p.spell_ai.as_mut().unwrap().autocast.trigger();
        s.process_npc_spells().await;
        assert!(!s.entity.npcs[&pet].casting.is_casting(), "pet stop");
        let p = s.entity.npcs.get_mut(&pet).unwrap();
        p.pet.as_mut().unwrap().stop = false;
        p.pet.as_mut().unwrap().regroup = true;
        p.spell_ai.as_mut().unwrap().autocast.trigger();
        s.process_npc_spells().await;
        assert!(
            !s.entity.npcs[&pet].casting.is_casting(),
            "regrouping: idle, a nuke is not an idle spell"
        );
        let p = s.entity.npcs.get_mut(&pet).unwrap();
        p.pet.as_mut().unwrap().regroup = false;
        p.spell_ai.as_mut().unwrap().autocast.trigger();
        s.process_npc_spells().await;
        assert!(s.entity.npcs[&pet].casting.is_casting());
    }

    #[tokio::test]
    async fn a_buff_on_a_clients_pet_sends_the_owner_the_pet_buff_window() {
        let (mut s, client, pet, _foe) = pet_fixture();
        let mut spell = heal_spell(901);
        spell.formula.buff_duration_formula = 1;
        spell.formula.buff_duration = 10;
        spell.formula.effect_id[0] = 1; // SE_ArmorClass
        s.spells.insert_for_test(spell.clone());
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        let m = s.spell_mob(client).unwrap();
        s.land_spell(client, pet, &m, &spell).await;
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_PetBuffWindow),
            "the pet buff window follows a buff landing on the pet"
        );
    }

    /// Mob::ApplySpellsBonuses (bonuses.cpp) leaves its loop before the switch for an `npc_spells_effects`
    /// row, so only SE_FcSpellVulnerability (296) does anything: a quirk kept. Before, every row counted as
    /// a buff bonus and the NPC took no vulnerability from it.
    #[tokio::test]
    async fn of_the_npc_effect_list_only_the_vulnerability_counts() {
        let (mut s, _client, nid) = fixture();
        s.entity.npcs.get_mut(&nid).unwrap().spell_effects = vec![
            (1, 40, 0, 0),
            (4, 25, 0, 0),
            (99, 1, 0, 0),
            (296, 30, 2, 0),
            (296, 10, 255, 0),
        ];
        s.recalculate_buffs(nid);
        let m = &s.entity.npcs[&nid].mob;
        assert_eq!(
            (m.buffs.stats.ac, m.buffs.stats.str, m.buffs.rooted),
            (0, 0, false)
        );
        assert_eq!((m.vulnerability_mod[2], m.vulnerability_mod[10]), (30, 10));
    }

    /// An NPC's AE duration spell (a rain) is cast from a beacon, not once.
    #[tokio::test]
    async fn an_npc_rain_makes_a_beacon() {
        let (mut s, _client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, -1);
        let mut rain = nuke(900);
        rain.formula.target_type = crate::spell_targets::st::AE_TARGET;
        rain.aoe_range = 100.0;
        rain.extra.ints.ae_duration = 7500;
        s.spells.insert_for_test(rain);
        s.process_npc_spells().await;
        for _ in 0..4 {
            crate::timer::set_for_test(crate::timer::current_time() + 1000);
            s.process_npc_spells().await;
        }
        assert_eq!(s.beacons.len(), 1, "one cast, one beacon");
    }

    #[tokio::test]
    async fn a_stun_or_an_interrupting_spell_breaks_an_npc_cast() {
        let (mut s, client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, -1);
        s.process_npc_spells().await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.interrupt_active_spell(nid);
        assert!(!s.entity.npcs[&nid].casting.is_casting());
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_InterruptCast)
        );
        // the autocast timer restarts at the failed-cast delay
        let ai = s.entity.npcs[&nid].spell_ai.as_ref().unwrap();
        assert!(ai.autocast.enabled());
    }

    /// `Mob::Stun` breaks an interruptible cast when it lands, `Mob::Mesmerize` any cast (spells.cpp:5777, 5833)
    #[tokio::test]
    async fn a_stun_breaks_an_interruptible_npc_cast_and_a_mez_any() {
        for mez in [false, true] {
            let (mut s, _client, nid) = fixture();
            give_spell(&mut s, nid, NUKE, 0, -1);
            let mut entry = (**s.spells.get(900).unwrap()).clone();
            entry.uninterruptible = mez;
            s.spells.insert_for_test(entry);
            s.process_npc_spells().await;
            assert!(s.entity.npcs[&nid].casting.is_casting());
            if mez {
                s.mesmerize_interrupts(nid);
            } else {
                // a roll of 0 keeps the cast
                s.zone.as_mut().unwrap().spawns.random =
                    Box::new(crate::random::Scripted::new(&[1.0]));
                s.stun_mob(nid, 60_000);
            }
            assert!(!s.entity.npcs[&nid].casting.is_casting(), "mez {mez}");
        }
    }

    /// `Mob::Stun` breaks only an interruptible spell (spells.cpp:5769-5783), and no later pass looks at the stun again
    #[tokio::test]
    async fn an_uninterruptible_npc_cast_goes_on_through_a_stun() {
        let (mut s, _client, nid) = fixture();
        give_spell(&mut s, nid, NUKE, 0, -1);
        let mut entry = (**s.spells.get(900).unwrap()).clone();
        entry.uninterruptible = true;
        s.spells.insert_for_test(entry);
        s.process_npc_spells().await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        s.stun_mob(nid, 60_000);
        s.process_npc_spells().await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
    }

    /// `CastSpell` zeroes a cast of the same spell before it returns for a caster that is casting (spells.cpp:153): a script's
    /// second cast of the spell that is being cast, an NPC's or a client's, starts over and fades the Sanctuary buff as any cast
    /// does, where a different spell is refused (the test above).
    #[tokio::test]
    async fn a_script_cast_of_the_spell_being_cast_starts_over_and_fades() {
        for by_client in [false, true] {
            let (mut s, client, nid) = fixture();
            let (caster, target) = if by_client {
                (client, nid)
            } else {
                (nid, client)
            };
            s.spells.insert_for_test(nuke(900));
            let mut sanct = nuke(901);
            sanct.formula.effect_id[0] = 312;
            sanct.formula.detrimental = false;
            sanct.formula.buff_duration = 50;
            sanct.formula.buff_duration_formula = 3;
            s.spells.insert_for_test(sanct);
            s.buffs_mut(caster).unwrap().slots.resize_with(25, || None);
            s.buffs_mut(caster).unwrap().slots[0] = Some(crate::buffs::Buff {
                row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                    spell_id: 901,
                    caster_level: 10,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            });
            let old = crate::spells::Cast::npc(Arc::new(nuke(900)), target, 30_000, 0, 0);
            if by_client {
                let c = s.entity.clients.get_mut(&caster).unwrap();
                c.buffs.stats.more.sanctuary = true;
                c.casting.active = Some(old);
            } else {
                let n = s.entity.npcs.get_mut(&caster).unwrap();
                n.buffs.stats.more.sanctuary = true;
                n.mob.casting.active = Some(old);
            }
            s.quest_do(eq_quest_lua::HostAction::CastSpell {
                caster: u32::from(caster),
                target: u32::from(target),
                spell: 900,
                cast_time: -1,
            })
            .await;
            assert!(
                s.buffs_mut(caster).unwrap().slots[0].is_none(),
                "client {by_client}: the cast started over and faded Sanctuary"
            );
        }
    }

    /// An item click of the spell that is being cast starts over too (`CastSpell`, spells.cpp:153): the old cast is dropped for the new.
    #[tokio::test]
    async fn an_item_click_of_the_spell_being_cast_replaces_the_cast() {
        let (mut s, client, nid) = fixture();
        s.spells.insert_for_test(nuke(900));
        s.entity.clients.get_mut(&client).unwrap().casting.active =
            Some(crate::spells::Cast::for_test(Arc::new(nuke(900))));
        s.cast_item_slot(client, nid, &Arc::new(nuke(900)), -1, 3000, false)
            .await;
        let active = s.entity.clients[&client].casting.active.as_ref();
        assert_eq!(active.map(|a| a.target), Some(Some(nid)), "a new cast");
    }

    /// The "X's casting is interrupted!" line says the clean name (`GetCleanName`, spells.cpp:1339-1343): no digits, spaces for
    /// the underscores.
    #[tokio::test]
    async fn the_npc_interrupt_line_carries_the_clean_name() {
        let (mut s, client, nid) = fixture();
        s.entity.npcs.get_mut(&nid).unwrap().name = b"a_rodent010".to_vec();
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.send_npc_interrupt_line(nid);
        let (_, packet) = s.entity.clients[&client]
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_InterruptCast)
            .unwrap();
        assert_eq!(packet[4..8], 12478u32.to_le_bytes());
        assert_eq!(&packet[8..], b"a rodent\0");
    }

    /// `Mob::CastSpell` (spells.cpp:153): asking for the spell that is being cast starts the cast over (`ZeroCastingVars`), where
    /// a different spell asked for in the middle of a cast is refused.
    /// Before, the second request of the same spell was refused too, and a cast time longer than the gap between two requests
    /// (a cleric's heal over time asked for every 2.6 seconds) finished every other request instead of restarting each.
    #[tokio::test]
    async fn the_same_spell_asked_for_while_it_is_cast_starts_over() {
        let (mut s, client, _foe) = fixture();
        let mut spell = heal_spell(901);
        spell.formula.cast_time = 4000;
        s.spells.insert_for_test(spell.clone());
        let mut other = heal_spell(902);
        other.formula.cast_time = 4000;
        s.spells.insert_for_test(other);
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.pp.mem_spells[0] = 901;
            c.pp.mem_spells[1] = 902;
            c.pp.mana = 500;
            c.casting.active = Some(crate::spells::Cast::for_test(Arc::new(spell)));
        }
        let ask = |spell: u32, slot: u32| {
            let mut p: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
            p.slot = slot;
            p.spell_id = spell;
            p.target_id = u32::from(client);
            eq_rof2::pod::to_vec(&p)
        };
        s.handle_cast_spell(client, &ask(902, 1)).await;
        assert!(
            s.entity.clients[&client]
                .casting
                .active
                .as_ref()
                .is_some_and(|a| a.spell.id == 901 && a.target.is_none()),
            "another spell: the cast goes on"
        );
        s.handle_cast_spell(client, &ask(901, 0)).await;
        // the old cast is over (the new request ran its own checks: nothing of the first one stays in the air)
        assert!(
            !s.entity.clients[&client]
                .casting
                .active
                .as_ref()
                .is_some_and(|a| a.target.is_none()),
            "the same spell: the cast in the air was dropped"
        );
    }
    /// `Mob::CastedSpellFinished` (spells.cpp:1563): an NPC that regains its concentration tells the clients near ("a rodent
    /// regains concentration and continues casting."), as a client does. Before, only a client caster said it.
    #[tokio::test]
    async fn the_others_are_told_that_an_npc_regains_its_concentration() {
        let (mut s, client, pet, _foe) = pet_fixture();
        s.entity.npcs.get_mut(&pet).unwrap().name = b"a_rodent010".to_vec();
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.tell_others_regain_cast(pet);
        let told = s.entity.clients[&client]
            .outbox
            .iter()
            .filter(|(op, b)| {
                *op == eq_rof2::ops::OP_FormattedMessage && b.windows(8).any(|w| w == b"a rodent")
            })
            .count();
        assert_eq!(told, 1);
    }

    /// `Mob::AddBuff` (spells.cpp:3728): the buff keeps the clean name of its caster, an NPC's too ("a rodent" for a_rodent010; an
    /// aura's none). Before, only a client caster's name was kept and a buff cast by an NPC had an empty one (saved so, and told
    /// to the client in the buff window).
    #[tokio::test]
    async fn a_buff_keeps_the_name_of_an_npc_caster() {
        let (mut s, client, pet, _foe) = pet_fixture();
        s.entity.npcs.get_mut(&pet).unwrap().name = b"a_rodent010".to_vec();
        let mut spell = heal_spell(902);
        spell.formula.buff_duration_formula = 1;
        spell.formula.buff_duration = 10;
        spell.formula.effect_id[0] = 1; // SE_ArmorClass
        s.spells.insert_for_test(spell.clone());
        let m = s.spell_mob(pet).unwrap();
        s.land_spell(pet, client, &m, &spell).await;
        let names: Vec<String> = s.entity.clients[&client]
            .buffs
            .slots
            .iter()
            .flatten()
            .map(|b| b.row.caster_name.clone())
            .collect();
        assert_eq!(names, vec!["a rodent".to_string()]);
    }

    /// A spell list read again (`#reload npc_spells`, a script's `ReloadSpells` or `ScaleNPC`, `#ai spells`) keeps what
    /// `NpcHooks::extra_spell_lists` added at the spawn. Before, a standing NPC lost the extra spells until it respawned.
    #[tokio::test]
    async fn a_reloaded_spell_list_keeps_the_extra_lists() {
        use crate::npc_hooks::{ExtraSpellList, NpcHooks};
        struct Extra;
        impl NpcHooks for Extra {
            fn extra_spell_lists(&self, _t: &NpcType) -> Vec<ExtraSpellList> {
                vec![ExtraSpellList {
                    list_id: 9002,
                    best_of_type: None,
                }]
            }
        }
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.npc_hooks = Arc::new(Extra);
        for (list, spell) in [(9001, 900), (9002, 901)] {
            s.spells.insert_for_test(nuke(spell));
            TEST_SPELL_LISTS.with(|m| {
                let header = NpcSpells {
                    id: list,
                    ..Default::default()
                };
                let entry = NpcSpellsEntries {
                    spellid: spell,
                    r#type: NUKE,
                    minlevel: 1,
                    maxlevel: 255,
                    ..Default::default()
                };
                m.borrow_mut().insert(list, (header, vec![entry]));
            });
        }
        let t = NpcType {
            npc_id: 5,
            level: 50,
            npc_spells_id: 9001,
            ..NpcType::default()
        };
        let mut pet = Npc::new(Arc::new(t.clone()), 0, [0.0; 4], None);
        pet.level = 50;
        // a pet's spawn gives it its own list only
        s.npc_add_spells(&mut pet).await;
        let pet = s.add_npc(pet);
        let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        n.level = 50;
        s.npc_add_spells(&mut n).await;
        s.npc_add_extra_spells(&mut n).await;
        let id = s.add_npc(n);
        let spells = |s: &Server, id: u16| {
            let ai = s.entity.npcs[&id].spell_ai.as_ref();
            let mut v: Vec<u16> =
                ai.map_or(vec![], |a| a.spells.iter().map(|x| x.spell_id).collect());
            v.sort_unstable();
            v
        };
        for (id, want) in [(id, &[900, 901][..]), (pet, &[900][..])] {
            assert_eq!(spells(&s, id), want);
            let said = s.reload_type_rest(18).await;
            assert!(!said[0].contains("could not be read"), "{said:?}");
            assert_eq!(spells(&s, id), want, "#reload npc_spells");
            s.quest_act_npc(id, eq_quest_lua::NpcOp::ReloadSpells).await;
            assert_eq!(spells(&s, id), want, "ReloadSpells");
            s.quest_act_npc(
                id,
                eq_quest_lua::NpcOp::ScaleNpc {
                    level: 51,
                    override_special_abilities: false,
                },
            )
            .await;
            assert_eq!(spells(&s, id), want, "ScaleNPC");
            s.ai_spells(0, id, &crate::gmcmd::Sep::new(b"#ai spells 9001"))
                .await;
            assert_eq!(spells(&s, id), want, "#ai spells");
        }
        // the extra list cannot be read (no database here): the NPC keeps its spells and the GM is told
        let before = spells(&s, id);
        TEST_SPELL_LISTS.with(|m| m.borrow_mut().remove(&9002));
        let said = s.reload_type_rest(18).await;
        assert!(said[0].contains("could not be read"), "{said:?}");
        assert_eq!(spells(&s, id), before);
        TEST_SPELL_LISTS.with(|m| m.borrow_mut().clear());
    }

    /// `ZoneDatabase::GetNPCSpells` and `GetNPCSpellsEffects` read a list once (npc_spells_cache). Before, every NPC that spawned read
    /// its lists again: two queries and more for each caster of a zone's boot, and at every respawn. A read that failed is tried
    /// again, and `#reload npc_spells` and a repop drop the lists.
    #[tokio::test]
    async fn the_spell_lists_are_read_once_until_a_reload_or_repop() {
        // no database: what is not in the cache cannot be read
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.spells.insert_for_test(nuke(900));
        let t = NpcType {
            npc_id: 5,
            level: 50,
            npc_spells_id: 77,
            npc_spells_effects_id: 78,
            ..NpcType::default()
        };
        let spawn = async |s: &mut Server| {
            let mut n = Npc::new(Arc::new(t.clone()), 0, [0.0; 4], None);
            n.level = 50;
            s.npc_add_spells(&mut n).await;
            (
                n.spell_ai.map_or(0, |a| a.spells.len()),
                n.spell_effects.len(),
            )
        };
        let fill = |s: &mut Server| {
            let list = DbList {
                header: NpcSpells {
                    id: 77,
                    ..Default::default()
                },
                entries: vec![NpcSpellsEntries {
                    spellid: 900,
                    r#type: NUKE,
                    minlevel: 1,
                    maxlevel: 255,
                    ..Default::default()
                }],
            };
            let effect = NpcSpellsEffectsEntries {
                spell_effect_id: 1,
                minlevel: 1,
                maxlevel: 255,
                ..Default::default()
            };
            let c = &mut s.zone.as_mut().unwrap().spawns.spell_lists;
            c.lists.insert(77, Some(Arc::new(list)));
            c.effects.insert(78, Some(Arc::new([vec![effect], vec![]])));
        };
        assert_eq!(spawn(&mut s).await, (0, 0));
        let c = &s.zone.as_ref().unwrap().spawns.spell_lists;
        assert!(c.lists.is_empty() && c.effects.is_empty(), "a failed read");
        fill(&mut s);
        for _ in 0..3 {
            assert_eq!(spawn(&mut s).await, (1, 1));
        }
        // the NPCs in the zone read both lists again (NPC::ReloadSpells). The read fails here: they keep what they have
        // and the GM is told; a mercenary is not in GetNPCList and is left alone
        let stand = async |s: &mut Server, merc: bool| {
            let mut n = Npc::new(Arc::new(t.clone()), 0, [0.0; 4], None);
            n.level = 50;
            s.npc_add_spells(&mut n).await;
            if merc {
                n.merc = Some(Default::default());
            }
            s.add_npc(n)
        };
        let (npc, merc) = (stand(&mut s, false).await, stand(&mut s, true).await);
        let has = |s: &Server, id: u16| {
            let n = &s.entity.npcs[&id];
            (n.spell_ai.is_some(), n.spell_effects.len())
        };
        let said = s.reload_type_rest(18).await;
        assert!(said[0].contains("could not be read"), "{said:?}");
        assert_eq!((has(&s, npc), has(&s, merc)), ((true, 1), (true, 1)));
        assert_eq!(spawn(&mut s).await, (1, 1), "the lists are kept too");
        fill(&mut s);
        s.zone_depop(false).await;
        assert_eq!(spawn(&mut s).await, (0, 0));
    }
}
