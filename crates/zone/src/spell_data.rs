//! The zone's spell records, loaded from the source table for shared memory.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eq_db_repos::Entity;
use eq_db_repos::tables::spells_new::SpellsNew;
use eq_formulas::spells::Spell;

use crate::db::{Db, cell};

/// What one reader of `Spells::load_in_lanes` brings back.
#[derive(Default)]
struct Lane {
    spells: Vec<SpellData>,
    failed_reads: u32,
    query_fails: u64,
    errors: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Spells {
    pub records: u32,
    /// Reads of the load that failed for good (each is the highest id, the connection, or a block of
    /// 1024 spells): the table then lacks spells the database has.
    pub failed_reads: u32,
    /// shared: a zone-in task takes a copy of the table, and a copy of every entry cost about 90 ms
    entries: Arc<HashMap<u16, Arc<SpellData>>>,
}

/// The spell columns a script reads (`Lua_Spell`), kept boxed so `SpellData` stays small; the zone reads the
/// distance columns too (`SpellData::is_distance_modifier`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpellExtra {
    pub player_1: Arc<str>,
    pub you_cast: Arc<str>,
    pub other_casts: Arc<str>,
    pub cast_on_you: Arc<str>,
    pub cast_on_other: Arc<str>,
    pub spell_fades: Arc<str>,
    pub ints: SpellInts,
    pub deities: [i32; 17],
}

impl SpellExtra {
    /// Most spells repeat another's messages: one copy of each
    fn share(&mut self, seen: &mut HashSet<Arc<str>>) {
        for s in [
            &mut self.player_1,
            &mut self.you_cast,
            &mut self.other_casts,
            &mut self.cast_on_you,
            &mut self.cast_on_other,
            &mut self.spell_fades,
        ] {
            match seen.get(s) {
                Some(first) => *s = first.clone(),
                None => drop(seen.insert(s.clone())),
            }
        }
    }
}

/// The plain number columns of `SpellExtra`
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpellInts {
    /// `int8 short_buff_box`: -1, 0 or 1 (Lua `ShortBuffBox` and `eq.get_spell_stat` give the number)
    pub short_buff_box: i32,
    pub ae_duration: i32,
    pub activated: i32,
    pub zone_type: i32,
    pub environment_type: i32,
    pub time_of_day: i32,
    pub casting_anim: i32,
    pub recourse_link: i32,
    pub desc_num: i32,
    pub effect_desc_num: i32,
    pub endur_timer_index: i32,
    pub nimbus_effect: i32,
    pub in_combat: i32,
    pub out_of_combat: i32,
    pub max_targets: i32,
    pub pvp_resist_calc: i32,
    pub pvp_resist_cap: i32,
    pub viral_targets: i32,
    pub viral_timer: i32,
    pub allow_rest: i32,
    pub bonus_hate: i32,
    pub viral_range: i32,
    pub is_discipline: i32,
    pub min_dist: f32,
    pub min_dist_mod: f32,
    pub max_dist: f32,
    pub max_dist_mod: f32,
}

#[derive(Clone, Debug)]
pub struct SpellData {
    pub extra: Box<SpellExtra>,
    pub id: u16,
    pub name: String,
    /// spellgroup / rank (scribing keeps only the top rank of a group)
    pub spell_group: i32,
    /// spell_category (`GlobalGroup`, e.g. 46 Lich)
    pub spell_category: i32,
    /// `spell_class` / `spell_subclass` (columns 221 / 222): the categories SE 403 / 404 limit a focus to
    pub spell_class: i32,
    pub spell_subclass: i32,
    pub rank: i32,
    pub formula: Spell,
    pub range: f32,
    pub aoe_range: f32,
    pub difficulty: i32,
    pub components: [i32; 4],
    pub component_counts: [i32; 4],
    pub no_expend: [i32; 4],
    pub uninterruptible: bool,
    /// `cast_not_standing`: castable sitting, stunned or mezzed
    pub cast_not_standing: bool,
    /// `can_mgb`: a group spell a Mass Group Buff makes hit everyone in range
    pub can_mgb: bool,
    /// `cast_restriction`: the SpellRestriction the target must pass (spell_restriction.rs)
    pub cast_restriction: i32,
    /// `caster_requirement_id` (the column `field220`): the SpellRestriction the caster must pass
    pub caster_requirement: i32,
    /// `sneaking` (the C++ `sneak`): needs hiding first
    pub sneak: bool,
    /// `no_block`: a blocked-buff list cannot hold it
    pub no_block: bool,
    /// `SpellAffectIndex`
    pub affect_index: i32,
    pub short_buff: bool,
    pub dot_exempt: bool,
    pub suspendable: bool,
    pub persist_death: bool,
    pub extra_hate: i32,
    /// `pushback` / `pushup`: the knock back and up of the spell (`push_back`, `push_up`)
    pub push_back: f32,
    pub push_up: f32,
    /// aemaxtargets: the most targets an area spell hits (0 = no limit)
    pub ae_max_targets: i32,
    pub min_range: f32,
    pub npc_no_los: bool,
    /// pcnpc_only_flag: 1 = players only, 2 = NPCs only
    pub pcnpc_only: i32,
    /// ConeStartAngle / ConeStopAngle (degrees, relative to the caster's heading)
    pub cone_start: i32,
    pub cone_stop: i32,
    /// songcap: the bard song modifier cap of the spell file (tenths of percent over 100)
    pub song_cap: i32,
    /// `not_focusable` (the `not_extendable` column): focus effects do not apply to the spell
    pub not_focusable: bool,
    /// `numhits` and `numhitstype` (the CheckNumHitsRemaining type that counts them down)
    pub numhits: i32,
    pub numhits_type: i32,
    /// `no_heal_damage_item_mod`: item spell damage / heal amounts do not apply (read from column 219, the
    /// `maxtargets` column of the schema, as the C++ loader does)
    pub no_heal_damage_item_mod: bool,
    /// `override_crit_chance` (spells_new column 217): a spell's cap on the caster's critical chance
    pub override_crit_chance: i32,
    /// `limit_value` (the `effect_limit_value` columns, base2): what an effect's second value means depends on
    /// the effect (a focus limit, a rune's per-hit cap)
    pub limit_value: [i32; 12],
    /// `feedbackable`: the target's spell damage shield answers the spell
    pub feedbackable: bool,
    /// `teleport_zone`: the pets-table type of a pet spell
    pub teleport_zone: String,
    /// spells_new.new_icon (an aura's window icon)
    pub new_icon: i32,
    /// disallow_sit (a buff that fades when riding or sitting)
    pub disallow_sit: bool,
    /// `dispel_flag` (the `nodispell` column): 0 = a dispel can take the buff
    pub dispel_flag: i32,
    /// `hate_added`: when not 0 it replaces the hate the effects add up to
    pub hate_added: i32,
    /// `reflectable`: SE_Reflect can send the spell back
    pub reflectable: bool,
    /// `no_detrimental_spell_aggro`
    pub no_detrimental_spell_aggro: bool,
    /// `damage_shield_type`: the `damageshieldtypes` row of the spell (0: none)
    pub damage_shield_type: u8,
}

impl SpellData {
    /// `IsAegolismSpell`: StackingCommand_Block, TotalHP, CurrentHPOnce, ArmorClass, StackingCommand_Overwrite.
    pub fn is_aegolism(&self) -> bool {
        self.formula.effect_id[..5] == [148, 69, 79, 1, 149]
    }

    /// `AegolismStackingIsSymbolSpell`: two CHA spacers, TotalHP, CurrentHPOnce, the rest blank.
    pub fn is_aegolism_symbol(&self) -> bool {
        let e = &self.formula.effect_id;
        e[..4] == [10, 10, 69, 79] && e[4..].iter().all(|&x| x == 254)
    }

    /// `AegolismStackingIsArmorClassSpell`: three CHA spacers, ArmorClass, the rest blank.
    pub fn is_aegolism_armor_class(&self) -> bool {
        let e = &self.formula.effect_id;
        e[..4] == [10, 10, 10, 1] && e[4..].iter().all(|&x| x == 254)
    }

    /// common/spdat.cpp IsBeneficialSpell (with IsGroupSpell)
    pub fn is_beneficial(&self) -> bool {
        const ST_TARGET: i32 = 5;
        const ST_SELF: i32 = 6;
        const ST_AE_TARGET: i32 = 8;
        const ST_ANIMAL: i32 = 9;
        const ST_UNDEAD: i32 = 10;
        const ST_PET: i32 = 14;
        const GROUP_TELEPORT: i32 = 3;
        const AE_BARD: i32 = 40;
        const GROUP: i32 = 41;
        const CANCEL_MAGIC: i32 = 27;
        const DEFENSIVE_PROC: i32 = 323;
        const HARMONY: i32 = 86;
        const BIND_SIGHT: i32 = 73;
        const VOICE_GRAFT: i32 = 75;
        const SAI_CALM: i32 = 12;
        const SAI_DISPELL_SIGHT: i32 = 14;
        const SAI_MEMORY_BLUR: i32 = 27;
        const SAI_CALM_SONG: i32 = 43;
        const SKILL_DIVINATION: i32 = 18;
        const RESIST_MAGIC: i32 = 1;
        let f = &self.formula;
        let has = |e: i32| f.effect_id.contains(&e);
        let t = f.target_type;
        if f.good_effect == 1 {
            // a Cancel Magic that is not on self or pet is not beneficial
            if t != ST_SELF && t != ST_PET && has(CANCEL_MAGIC) {
                return false;
            }
            if matches!(t, ST_TARGET | ST_AE_TARGET | ST_ANIMAL | ST_UNDEAD | ST_PET) {
                let sai = self.affect_index;
                if f.resist_type == RESIST_MAGIC {
                    if f.effect_id[0] != DEFENSIVE_PROC
                        && matches!(
                            sai,
                            SAI_CALM | SAI_DISPELL_SIGHT | SAI_MEMORY_BLUR | SAI_CALM_SONG
                        )
                    {
                        return false;
                    }
                } else if (sai == SAI_CALM && has(HARMONY))
                    || (sai == SAI_CALM_SONG && has(BIND_SIGHT))
                    || (sai == SAI_DISPELL_SIGHT
                        && f.skill == SKILL_DIVINATION
                        && !has(VOICE_GRAFT))
                {
                    return false;
                }
            }
        }
        f.good_effect != 0 || matches!(t, AE_BARD | GROUP | GROUP_TELEPORT)
    }

    pub(crate) fn from_row(r: SpellsNew, id: u16) -> Self {
        let extra = Box::new(SpellExtra {
            player_1: r.player_1.as_str().into(),
            you_cast: r.you_cast.as_str().into(),
            other_casts: r.other_casts.as_str().into(),
            cast_on_you: r.cast_on_you.as_str().into(),
            cast_on_other: r.cast_on_other.as_str().into(),
            spell_fades: r.spell_fades.as_str().into(),
            ints: SpellInts {
                short_buff_box: i32::from(r.short_buff_box as i8),
                ae_duration: r.AEDuration,
                activated: r.Activated,
                zone_type: r.zonetype,
                environment_type: r.EnvironmentType,
                time_of_day: r.TimeOfDay,
                casting_anim: r.CastingAnim,
                recourse_link: r.RecourseLink,
                desc_num: r.descnum,
                effect_desc_num: r.effectdescnum,
                endur_timer_index: r.EndurTimerIndex,
                nimbus_effect: r.nimbuseffect,
                in_combat: r.InCombat,
                out_of_combat: r.OutofCombat,
                max_targets: r.maxtargets,
                pvp_resist_calc: r.pvpresistcalc,
                pvp_resist_cap: r.pvpresistcap,
                viral_targets: r.viral_targets,
                viral_timer: r.viral_timer,
                allow_rest: r.allowrest,
                bonus_hate: r.bonushate,
                viral_range: r.viral_range,
                is_discipline: r.IsDiscipline,
                min_dist: r.min_dist,
                min_dist_mod: r.min_dist_mod,
                max_dist: r.max_dist,
                max_dist_mod: r.max_dist_mod,
            },
            deities: [
                r.deities0,
                r.deities1,
                r.deities2,
                r.deities3,
                r.deities4,
                r.deities5,
                r.deities6,
                r.deities7,
                r.deities8,
                r.deities9,
                r.deities10,
                r.deities11,
                r.deities12,
                r.deities13,
                r.deities14,
                r.deities15,
                r.deities16,
            ],
        });
        let mut s = Self {
            extra,
            id,
            name: r.name.clone(),
            spell_group: r.spellgroup,
            spell_category: r.spell_category,
            spell_class: r.field221,
            spell_subclass: r.field222,
            rank: r.rank_,
            range: r.range_ as f32,
            aoe_range: r.aoerange as f32,
            difficulty: r.basediff,
            components: [r.components1, r.components2, r.components3, r.components4],
            component_counts: [
                r.component_counts1,
                r.component_counts2,
                r.component_counts3,
                r.component_counts4,
            ],
            no_expend: [
                r.NoexpendReagent1,
                r.NoexpendReagent2,
                r.NoexpendReagent3,
                r.NoexpendReagent4,
            ],
            uninterruptible: r.uninterruptable != 0,
            cast_not_standing: r.cast_not_standing != 0,
            can_mgb: r.can_mgb != 0,
            cast_restriction: r.CastRestriction,
            caster_requirement: r.field220,
            sneak: r.sneaking != 0,
            no_block: r.no_block != 0,
            affect_index: r.SpellAffectIndex,
            // int8 passed as a bool (Mob::GetFirstBuffSlot): -1 counts
            short_buff: r.short_buff_box != 0,
            dot_exempt: r.dot_stacking_exempt != 0,
            suspendable: r.suspendable != 0,
            persist_death: r.persistdeath != 0,
            extra_hate: r.bonushate,
            push_back: r.pushback as f32,
            push_up: r.pushup as f32,
            ae_max_targets: r.aemaxtargets,
            min_range: r.min_range as f32,
            npc_no_los: r.npc_no_los != 0,
            pcnpc_only: r.pcnpc_only_flag,
            cone_start: r.ConeStartAngle,
            cone_stop: r.ConeStopAngle,
            song_cap: r.songcap,
            not_focusable: r.not_extendable != 0,
            numhits: r.numhits,
            numhits_type: r.numhitstype,
            no_heal_damage_item_mod: r.maxtargets != 0,
            override_crit_chance: r.field217,
            limit_value: [
                r.effect_limit_value1,
                r.effect_limit_value2,
                r.effect_limit_value3,
                r.effect_limit_value4,
                r.effect_limit_value5,
                r.effect_limit_value6,
                r.effect_limit_value7,
                r.effect_limit_value8,
                r.effect_limit_value9,
                r.effect_limit_value10,
                r.effect_limit_value11,
                r.effect_limit_value12,
            ],
            feedbackable: r.field160 != 0,
            teleport_zone: r.teleport_zone.clone(),
            new_icon: r.new_icon,
            disallow_sit: r.disallow_sit != 0,
            dispel_flag: r.nodispell,
            hate_added: r.HateAdded,
            reflectable: r.reflectable != 0,
            no_detrimental_spell_aggro: r.field198 != 0,
            damage_shield_type: 0,
            formula: Spell {
                valid: true,
                detrimental: false,
                good_effect: r.goodEffect as i8,
                formula: [
                    r.formula1 as u32,
                    r.formula2 as u32,
                    r.formula3 as u32,
                    r.formula4 as u32,
                    r.formula5 as u32,
                    r.formula6 as u32,
                    r.formula7 as u32,
                    r.formula8 as u32,
                    r.formula9 as u32,
                    r.formula10 as u32,
                    r.formula11 as u32,
                    r.formula12 as u32,
                ],
                base_value: [
                    r.effect_base_value1,
                    r.effect_base_value2,
                    r.effect_base_value3,
                    r.effect_base_value4,
                    r.effect_base_value5,
                    r.effect_base_value6,
                    r.effect_base_value7,
                    r.effect_base_value8,
                    r.effect_base_value9,
                    r.effect_base_value10,
                    r.effect_base_value11,
                    r.effect_base_value12,
                ],
                max_value: [
                    r.max1, r.max2, r.max3, r.max4, r.max5, r.max6, r.max7, r.max8, r.max9,
                    r.max10, r.max11, r.max12,
                ],
                effect_id: [
                    r.effectid1,
                    r.effectid2,
                    r.effectid3,
                    r.effectid4,
                    r.effectid5,
                    r.effectid6,
                    r.effectid7,
                    r.effectid8,
                    r.effectid9,
                    r.effectid10,
                    r.effectid11,
                    r.effectid12,
                ],
                classes: [
                    r.classes1 as u8,
                    r.classes2 as u8,
                    r.classes3 as u8,
                    r.classes4 as u8,
                    r.classes5 as u8,
                    r.classes6 as u8,
                    r.classes7 as u8,
                    r.classes8 as u8,
                    r.classes9 as u8,
                    r.classes10 as u8,
                    r.classes11 as u8,
                    r.classes12 as u8,
                    r.classes13 as u8,
                    r.classes14 as u8,
                    r.classes15 as u8,
                    r.classes16 as u8,
                ],
                buff_duration_formula: r.buffdurationformula as u32,
                buff_duration: r.buffduration.max(0) as u32,
                skill: r.skill,
                pvp_resist_base: r.pvpresistbase,
                resist_difficulty: r.ResistDiff as i16,
                target_type: r.targettype,
                max_resist: r.MaxResist,
                min_resist: r.MinResist,
                pvp_duration: r.pvp_duration,
                pvp_duration_cap: r.pvp_duration_cap,
                resist_type: r.resisttype,
                no_resist: r.field209,
                no_partial_resist: r.no_partial_resist != 0,
                mana: r.mana,
                cast_time: r.cast_time.max(0) as u32,
                recast_time: r.recast_time.max(0) as u32,
                recovery_time: r.recovery_time.max(0) as u32,
                endurance_cost: r.EndurCost,
                endurance_upkeep: r.EndurUpkeep,
            },
        };
        // IsDetrimentalSpell is !IsBeneficialSpell, not goodEffect 0 (spdat.cpp:351-431): Mind Wipe, Calm, a
        // targeted Cancel Magic are detrimental with goodEffect 1, a group spell with goodEffect 0 is beneficial
        s.formula.detrimental = !s.is_beneficial();
        s
    }
}

impl Spells {
    /// One flag per spell id: loaded with a `player_1` name (Spells::is_valid for quest scripts).
    pub fn valid(&self) -> Vec<bool> {
        let mut v = vec![false; self.records as usize];
        for &id in self.entries.keys() {
            if let Some(f) = v.get_mut(id as usize) {
                *f = true;
            }
        }
        v
    }

    /// Tries of one read of the load before it counts as failed.
    const READ_TRIES: u32 = 3;

    /// Every `lanes`th block of `starts` from the `k`th on, on a connection of its own. May run on a
    /// thread of the blocking pool, so what failed goes back to the caller: the reads that failed for
    /// good, the thread's count of failed queries and the lines for the log (which is the caller's).
    async fn load_blocks(db: &Db, starts: &[u32], k: usize, lanes: usize) -> Lane {
        let repo = db.repo::<SpellsNew>();
        let mut conn = None;
        let mut lane = Lane::default();
        let mut seen = HashSet::new();
        for &start in starts.iter().skip(k).step_by(lanes) {
            let end = (start + 1023).min(u32::from(u16::MAX) - 1);
            let filter = format!("id BETWEEN {start} AND {end} AND player_1 <> ''");
            let sql = repo.get_where_sql(&filter);
            let mut rows = None;
            for attempt in 1..=Self::READ_TRIES {
                if conn.is_none() {
                    conn = db.conn().await.ok();
                }
                let Some(c) = conn.as_mut() else { continue };
                match eq_db_repos::repo::query_raw(c, &sql).await {
                    Ok(r) => {
                        rows = Some(r);
                        break;
                    }
                    Err(e) => {
                        crate::db::note_err(&e);
                        lane.errors.push(format!(
                            "MySQL query failed (LoadSpellData {start}-{end}, try {attempt} of {}): {e}",
                            Self::READ_TRIES
                        ));
                        // the connection may be the cause: the next try takes a new one
                        conn = None;
                    }
                }
            }
            let Some(rows) = rows else {
                lane.failed_reads += 1;
                continue;
            };
            lane.spells.extend(rows.iter().map(|r| {
                let r = SpellsNew::from_row(&eq_db_repos::Cells(r));
                let id = r.id as u16;
                let mut spell = SpellData::from_row(r, id);
                spell.extra.share(&mut seen);
                spell
            }));
        }
        lane
    }

    pub async fn load(db: &Db) -> Self {
        Self::load_in_lanes(db, 1).await
    }

    /// Fixed vs C++: a block whose read fails is read again (on a new connection) before it is given
    /// up, and the reads that failed for good are counted. A table without a block lacks up to 1024
    /// spells: they cannot be cast and the buffs of them are dropped at zone-in.
    ///
    /// The blocks of 1024 are read by `lanes` readers at once: each takes a connection and a thread,
    /// which is where the time goes (decoding the rows).
    pub async fn load_in_lanes(db: &Db, lanes: usize) -> Self {
        let mut failed_reads = 0;
        let sql = format!("SELECT MAX(id) FROM {}", db.t("spells_new"));
        let mut max = None;
        for _ in 0..Self::READ_TRIES {
            max = db.raw_ok(&sql).await;
            if max.is_some() {
                break;
            }
        }
        let max = max.unwrap_or_else(|| {
            failed_reads += 1;
            vec![]
        });
        let records = max
            .first()
            .and_then(|row| cell(row, 0))
            .map_or(0, |v| crate::strings::to_unsigned_int(&v).saturating_add(1));
        let mut entries = HashMap::new();
        let conn = db.conn().await.ok();
        // SharedDatabase::LoadDamageShieldTypes
        let mut ds_types = HashMap::new();
        if let Some(mut c) = conn {
            match db
                .repo::<eq_db_repos::tables::damageshieldtypes::Damageshieldtypes>()
                .all(&mut c)
                .await
            {
                Ok(rows) => ds_types.extend(rows.into_iter().map(|r| (r.spellid, r.r#type))),
                Err(e) => {
                    crate::db::note_err(&e);
                    crate::log!(Error, "MySQL query failed (LoadDamageShieldTypes): {e}");
                }
            }
        }
        // Limit how many full database rows are in memory at once: a block per lane.
        let starts: Arc<Vec<u32>> = Arc::new(
            (2..records.min(u32::from(u16::MAX)))
                .step_by(1024)
                .collect(),
        );
        // One reader runs where the caller is (a zone that stops during a `#reload` drops it there).
        let mut done = Vec::new();
        if lanes == 1 {
            // its failures are counted where it runs: no `query_fails` to add
            done.push(Self::load_blocks(db, &starts, 0, 1).await);
        } else {
            let readers: Vec<_> = (0..lanes)
                .map(|k| {
                    let (db, starts) = (db.clone(), starts.clone());
                    let rt = tokio::runtime::Handle::current();
                    let wait = crate::db::may_wait();
                    tokio::task::spawn_blocking(move || {
                        // the count is per thread: only `block_on`, which stays on one, can take a delta
                        let before = crate::db::query_fails();
                        let lane = Self::load_blocks(&db, &starts, k, lanes);
                        let mut lane = rt.block_on(async {
                            if wait {
                                crate::db::waiting(lane).await.0
                            } else {
                                lane.await
                            }
                        });
                        lane.query_fails = crate::db::query_fails() - before;
                        lane
                    })
                })
                .collect();
            for reader in readers {
                // a panic in a reader stays the caller's panic
                match reader.await {
                    Ok(lane) => done.push(lane),
                    Err(e) => std::panic::resume_unwind(e.into_panic()),
                }
            }
        }
        for lane in done {
            for line in &lane.errors {
                crate::log!(Error, "{line}");
            }
            crate::db::add_query_fails(lane.query_fails);
            failed_reads += lane.failed_reads;
            entries.extend(lane.spells.into_iter().map(|mut s| {
                s.damage_shield_type = ds_types.get(&u32::from(s.id)).copied().unwrap_or(0);
                (s.id, Arc::new(s))
            }));
        }
        if failed_reads == 0 {
            crate::log!(Info, "Loaded [{}] spell records", entries.len());
        } else {
            crate::log!(
                Error,
                "Loaded [{}] spell records, but {failed_reads} reads failed: spells are missing",
                entries.len()
            );
        }
        Self {
            records,
            failed_reads,
            entries: Arc::new(entries),
        }
    }

    pub fn get(&self, id: u16) -> Option<&Arc<SpellData>> {
        self.entries.get(&id)
    }

    #[cfg(test)]
    pub(crate) fn insert_for_test(&mut self, spell: SpellData) {
        Arc::make_mut(&mut self.entries).insert(spell.id, Arc::new(spell));
    }

    /// The table holds no spell at all
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn is_valid(&self, id: u32) -> bool {
        u16::try_from(id)
            .ok()
            .is_some_and(|id| self.entries.contains_key(&id))
    }
}

#[cfg(test)]
mod short_buff_tests {
    use super::*;
    use eq_db_repos::tables::spells_new::SpellsNew;

    /// spdat.h: `int8 short_buff_box; // != 0, goes to short buff box`, and `Mob::GetFirstBuffSlot(bool disc, bool song)`
    /// is called with it, so -1 (3375 rows of the PEQ table) is a short buff like 1.
    #[test]
    fn a_nonzero_short_buff_box_is_a_short_buff() {
        for (v, want) in [(0, false), (1, true), (-1, true)] {
            let row = SpellsNew {
                short_buff_box: v,
                ..Default::default()
            };
            let d = SpellData::from_row(row, 5);
            assert_eq!(d.short_buff, want, "{v}");
            // Lua ShortBuffBox / eq.get_spell_stat answer the int8 itself
            assert_eq!(d.extra.ints.short_buff_box, v, "{v}");
        }
    }

    /// `IsDetrimentalSpell` is `!IsBeneficialSpell` (spdat.cpp:351-431): Mind Wipe (192: goodEffect 1, a targeted area,
    /// a magic resist, SAI_Memory_Blur) is detrimental, so its area hits the target and not the caster's group; a group
    /// spell with goodEffect 0 is beneficial.
    #[test]
    fn detrimental_follows_is_detrimental_spell_not_good_effect() {
        let row = |good, tt, resist, sai| SpellsNew {
            goodEffect: good,
            targettype: tt,
            resisttype: resist,
            SpellAffectIndex: sai,
            ..Default::default()
        };
        assert!(
            SpellData::from_row(row(1, 8, 1, 27), 192)
                .formula
                .detrimental
        );
        assert!(!SpellData::from_row(row(1, 8, 1, 0), 1).formula.detrimental);
        assert!(!SpellData::from_row(row(0, 41, 0, 0), 2).formula.detrimental);
        assert!(SpellData::from_row(row(0, 5, 0, 0), 3).formula.detrimental);
    }
}

#[cfg(test)]
mod share_tests {
    use super::*;

    #[test]
    fn equal_messages_are_held_once() {
        let mut seen = HashSet::new();
        let [a, b] = [1, 2].map(|id| {
            let mut s = SpellData::from_row(SpellsNew::default(), id);
            s.extra.spell_fades = "It fades.".into();
            s.extra.share(&mut seen);
            s
        });
        assert!(Arc::ptr_eq(&a.extra.spell_fades, &b.extra.spell_fades));
        assert_eq!(&*b.extra.spell_fades, "It fades.");
    }
}

#[cfg(test)]
mod lane_tests {
    use super::*;

    /// Readers that run side by side load what one reader loads: every named spell of the table, with
    /// its damage shield type.
    #[tokio::test(flavor = "current_thread")]
    async fn spells_read_in_lanes_are_the_table() {
        // the real tables, read only
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        let dir = std::env::var("EQEMU_SERVER_DIR").unwrap();
        let cfg = crate::config::Config::load(std::path::Path::new(&dir)).unwrap();
        let db = Db::connect(&cfg.db);
        let (one, four) = (Spells::load(&db).await, Spells::load_in_lanes(&db, 4).await);
        assert_eq!((one.failed_reads, four.failed_reads), (0, 0));
        assert_eq!(one.records, four.records);
        let want: std::collections::BTreeSet<u16> = db
            .raw_ok(&format!(
                "SELECT id FROM {} WHERE id BETWEEN 2 AND 65534 AND player_1 <> ''",
                db.t("spells_new")
            ))
            .await
            .unwrap()
            .iter()
            .map(|r| crate::strings::to_unsigned_int(&cell(r, 0).unwrap()) as u16)
            .collect();
        assert!(want.len() > 1024, "more than one block");
        let got: std::collections::BTreeSet<u16> = four.entries.keys().copied().collect();
        assert_eq!(got, want);
        for (id, s) in one.entries.iter() {
            assert_eq!(format!("{s:?}"), format!("{:?}", four.entries[id]), "{id}");
        }
    }

    /// A reader runs on another thread: its failed reads still count on the caller's thread, which is
    /// what keeps a partial table from being shared with the other zones.
    #[tokio::test(flavor = "current_thread")]
    async fn a_failed_block_in_a_lane_counts_on_the_callers_thread() {
        crate::itest::with_scratch(&[], |db| async move {
            use mysql_async::prelude::Queryable;
            let mut c = db.conn().await.unwrap();
            let t = db.t("spells_new");
            // ids, but no column a block asks for
            for sql in [
                format!("DROP TABLE IF EXISTS {t}"),
                format!("CREATE TABLE {t} (id INT PRIMARY KEY)"),
                format!("INSERT INTO {t} VALUES (3000)"),
            ] {
                c.query_drop(sql).await.unwrap();
            }
            let before = crate::db::query_fails();
            let s = Spells::load_in_lanes(&db, 4).await;
            c.query_drop(format!("DROP TABLE {t}")).await.unwrap();
            assert_eq!(s.failed_reads, 3, "one per block");
            assert!(s.is_empty());
            assert!(
                crate::db::query_fails() >= before + 9,
                "3 tries of 3 blocks"
            );
        })
        .await;
    }

    /// Without the highest id no block is read at all, so that read is tried again too. Before, one failed
    /// read left the zone with no spells.
    #[tokio::test(flavor = "current_thread")]
    async fn the_highest_spell_id_is_read_again() {
        crate::itest::with_scratch(&[], |db| async move {
            use mysql_async::prelude::Queryable;
            let mut c = db.conn().await.unwrap();
            c.query_drop(format!("DROP TABLE IF EXISTS {}", db.t("spells_new")))
                .await
                .unwrap();
            let before = crate::db::query_fails();
            assert_eq!(Spells::load(&db).await.failed_reads, 1);
            assert!(
                crate::db::query_fails() >= before + u64::from(Spells::READ_TRIES),
                "read again"
            );
        })
        .await;
    }

    /// One lane runs on the caller's task, which a multi-thread runtime may resume on another worker, whose count of
    /// failed queries is lower than the one it started on.
    #[test]
    fn a_read_may_finish_on_another_thread() {
        use std::future::Future;
        let rt = tokio::runtime::Runtime::new().unwrap();
        // accepts nothing: the read waits for the server's greeting until the listener goes
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let _guard = rt.enter();
        let db = crate::db::Db::connect(&crate::config::DbCfg {
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
            user: "u".into(),
            pass: "p".into(),
            name: "d".into(),
            ..Default::default()
        });
        let mut read = Box::pin(Spells::load_blocks(&db, &[2], 0, 1));
        crate::db::add_query_fails(100);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(read.as_mut().poll(&mut cx).is_pending());
        drop(listener);
        std::thread::scope(|s| {
            let lane = s.spawn(|| rt.block_on(read)).join().unwrap();
            assert_eq!(lane.failed_reads, 1);
        });
    }
}
