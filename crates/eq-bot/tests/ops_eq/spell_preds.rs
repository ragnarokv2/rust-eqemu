//! The spell predicates of `eq` that no other scenario names (`eq.is_sacrifice_spell` ... `eq.is_stackable_dot`), against
//! an oracle written from `common/spdat.cpp`: each predicate is called on a sample of 300 real spells (every spell
//! whose id is a multiple of 97, plus the family heads) and the answers, one bit per spell, are compared with the
//! C++ definition evaluated on the spell's row. `eq.is_focus_limit` and `eq.is_effect_ignored_in_stacking` are
//! compared on every effect id 0..=540. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;
use mysql_async::prelude::Queryable;

/// `IsX` of spdat.cpp that is `IsEffectInSpell` of one or more effects: (function, effect ids)
const BY_EFFECT: &[(&str, &[i64])] = &[
    ("eq.is_sacrifice_spell", &[95]),
    ("eq.is_harmony_spell", &[30, 86, 18]),
    ("eq.is_percental_heal_spell", &[147]),
    ("eq.is_invulnerability_spell", &[40]),
    ("eq.is_complete_heal_duration_spell", &[101]),
    ("eq.is_summon_skeleton_spell", &[71]),
    ("eq.is_summon_pet_spell", &[33, 106, 108, 71]),
    ("eq.is_pet_spell", &[33, 106, 108, 71]),
    ("eq.is_summon_pc_spell", &[82]),
    ("eq.is_health_spell", &[0]),
    ("eq.is_cast_time_reduction_spell", &[127]),
    ("eq.is_increase_duration_spell", &[128]),
    ("eq.is_mana_cost_reduction_spell", &[132]),
    ("eq.is_increase_range_spell", &[129]),
    ("eq.is_improved_healing_spell", &[125]),
    ("eq.is_improved_damage_spell", &[124]),
    ("eq.is_rune_spell", &[55]),
    ("eq.is_magic_rune_spell", &[78]),
    ("eq.is_alliance_spell", &[19]),
    ("eq.is_death_save_spell", &[150]),
    ("eq.is_shadow_step_spell", &[42]),
    ("eq.is_succor_spell", &[88]),
    ("eq.is_teleport_spell", &[83]),
    ("eq.is_translocate_spell", &[104]),
    ("eq.is_ldon_object_spell", &[164, 165, 166]),
];

/// `IsFocusLimit` of spdat.cpp
const FOCUS_LIMIT: &[i64] = &[
    134, 135, 136, 137, 138, 139, 140, 141, 142, 143, 144, 311, 348, 385, 391, 403, 404, 411, 412,
    414, 415, 422, 423, 460, 479, 480, 485, 486, 490, 491, 492, 493, 495, 511,
];
/// `IsEffectIgnoredInStacking` of spdat.cpp
const IGNORED_IN_STACKING: &[i64] = &[
    13, 35, 36, 39, 57, 65, 66, 79, 116, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 134,
    135, 136, 137, 138, 139, 140, 141, 142, 143, 144, 148, 149, 167, 220, 235, 254, 286, 287, 296,
    297, 302, 303, 310, 311, 335, 340, 348, 369, 374, 382, 385, 391, 392, 393, 394, 395, 396, 411,
    412, 413, 415, 418, 420, 421, 422, 423, 424, 425, 476, 479, 480, 483, 484, 485, 486, 490, 491,
    492, 493, 495, 500, 501, 511, 512, 148,
];

/// One row of `spells_new`, the columns spdat.cpp reads
struct Sp {
    id: i64,
    eff: [i64; 12],
    base: [i64; 12],
    form: [i64; 12],
    tt: i64,
    good: i64,
    bdur: i64,
    bform: i64,
    aoe_dur: i64,
    aoe_range: i64,
    mana: i64,
    ecost: i64,
    eupkeep: i64,
    disc: i64,
    class8: i64,
    susp: i64,
    persist: i64,
    rest: i64,
    nodetr: i64,
    sbb: i64,
    cns: i64,
    sneak: i64,
    unst: i64,
    mind: i64,
    maxd: i64,
    mindm: f64,
    maxdm: f64,
    recast: i64,
    max: [i64; 12],
    descnum: i64,
    nimbus: i64,
    vtargets: i64,
    vtimer: i64,
    vrange: i64,
    limit: [i64; 12],
    cast_time: i64,
    resist: i64,
    skill: i64,
    sai: i64,
    nopartial: i64,
}

impl Sp {
    fn has(&self, e: i64) -> bool {
        self.eff.contains(&e)
    }
    fn blank(&self, i: usize) -> bool {
        let e = self.eff[i];
        e == 254 || (e == 10 && self.base[i] == 0 && self.form[i] == 100) || e == 148 || e == 149
    }
    fn lifetap(&self) -> bool {
        self.tt == 13 || self.tt == 20 || self.id == 2115
    }
    fn group(&self) -> bool {
        [40, 41, 3].contains(&self.tt)
    }
    fn damage(&self) -> bool {
        !self.lifetap()
            && (0..12).any(|i| self.base[i] < 0 && (self.eff[i] == 79 || self.eff[i] == 0))
    }
    fn target_required(&self) -> bool {
        ![2, 6, 4, 45, 44].contains(&self.tt)
    }
    fn pure_nuke(&self) -> bool {
        (0..12).filter(|i| !self.blank(*i)).count() == 1
            && self.has(0)
            && self.bdur == 0
            && self.damage()
    }
    fn ae_effect_free_target(&self) -> bool {
        // IsAESpell's switch: these target types are never an area spell
        ![
            1, 3, 5, 6, 9, 10, 11, 13, 14, 15, 16, 17, 18, 34, 35, 38, 39, 41, 43, 46, 47,
        ]
        .contains(&self.tt)
    }
}

/// The C++ answer of the predicate `name` on spell `s`
fn oracle(name: &str, s: &Sp) -> bool {
    if let Some((_, effs)) = BY_EFFECT.iter().find(|(n, _)| *n == name) {
        return effs.iter().any(|e| s.has(*e));
    }
    match name {
        "eq.is_group_spell" => s.group(),
        "eq.is_group_only_spell" => s.good == 2,
        "eq.is_lifetap_spell" => s.lifetap(),
        "eq.is_targetable_ae_spell" => [8, 20, 32, 50, 24, 25].contains(&s.tt),
        "eq.is_ae_duration_spell" => s.aoe_dur >= 2500 && [8, 24, 4, 45].contains(&s.tt),
        "eq.is_bard_song" => s.class8 < 255 && s.disc == 0,
        "eq.is_pulsing_bard_song" => {
            !(s.bdur == 0xFFFF || s.recast > 0 || s.mana > 0 || s.has(152) || s.has(108))
        }
        "eq.is_discipline_buff" => s.disc != 0 && s.tt == 6,
        "eq.is_discipline" | "eq.is_combat_skill" => {
            s.mana == 0 && (s.ecost != 0 || s.eupkeep != 0)
        }
        "eq.is_mana_tap_spell" => s.has(15) && s.tt == 13,
        "eq.is_partial_death_save_spell" => (0..12).any(|i| s.eff[i] == 150 && s.base[i] == 1),
        "eq.is_full_death_save_spell" => (0..12).any(|i| s.eff[i] == 150 && s.base[i] == 2),
        "eq.is_buff_spell" => s.bdur != 0 || s.bform != 0,
        "eq.is_persist_death_spell" => s.persist != 0,
        "eq.is_suspendable_spell" => s.susp != 0,
        "eq.is_rest_allowed_spell" => s.rest != 0,
        "eq.is_no_detrimental_spell_aggro_spell" => s.nodetr != 0,
        "eq.is_short_duration_buff" => s.sbb != 0,
        "eq.is_target_required_for_spell" => s.target_required(),
        "eq.is_cast_while_invisible_spell" => s.cns != 0 || s.sneak != 0,
        "eq.is_cast_not_standing_spell" => s.cns != 0,
        "eq.is_stackable_dot" => {
            !(s.unst != 0 || s.good != 0 || s.bform == 0) && (s.has(0) || s.has(424))
        }
        "eq.is_distance_modifier_spell" => s.maxd > s.mind && (s.maxdm != 0.0 || s.mindm != 0.0),
        "eq.is_cast_on_fade_duration_spell" => s.has(85) || s.has(374) || s.has(419) && false,
        "eq.is_damage_spell" => s.damage(),
        "eq.is_pure_nuke_spell" => s.pure_nuke(),
        "eq.is_ae_nuke_spell" => s.pure_nuke() && s.aoe_range > 0,
        "eq.is_pbae_nuke_spell" => s.pure_nuke() && !s.target_required(),
        "eq.is_ae_rain_nuke_spell" => s.pure_nuke() && s.aoe_range > 0 && s.aoe_dur > 1000,
        "eq.is_haste_spell" => (0..12)
            .find(|i| s.eff[*i] == 11)
            .is_some_and(|i| s.base[i] < 100),
        "eq.is_ae_spell" => s.ae_effect_free_target() && s.aoe_range > 0,
        _ => panic!("no oracle for {name}"),
    }
}

/// The predicates compared one bit per spell
const BY_ROW: &[&str] = &[
    "eq.is_group_spell",
    "eq.is_group_only_spell",
    "eq.is_lifetap_spell",
    "eq.is_targetable_ae_spell",
    "eq.is_ae_duration_spell",
    "eq.is_bard_song",
    "eq.is_pulsing_bard_song",
    "eq.is_discipline_buff",
    "eq.is_discipline",
    "eq.is_combat_skill",
    "eq.is_mana_tap_spell",
    "eq.is_partial_death_save_spell",
    "eq.is_full_death_save_spell",
    "eq.is_buff_spell",
    "eq.is_persist_death_spell",
    "eq.is_suspendable_spell",
    "eq.is_rest_allowed_spell",
    "eq.is_no_detrimental_spell_aggro_spell",
    "eq.is_short_duration_buff",
    "eq.is_target_required_for_spell",
    "eq.is_cast_while_invisible_spell",
    "eq.is_cast_not_standing_spell",
    "eq.is_stackable_dot",
    "eq.is_distance_modifier_spell",
    "eq.is_damage_spell",
    "eq.is_pure_nuke_spell",
    "eq.is_ae_nuke_spell",
    "eq.is_pbae_nuke_spell",
    "eq.is_ae_rain_nuke_spell",
    "eq.is_haste_spell",
];

fn col(r: &mysql_async::Row, n: &str) -> i64 {
    r.get::<Option<i64>, _>(n).flatten().unwrap_or(0)
}
fn colf(r: &mysql_async::Row, n: &str) -> f64 {
    r.get::<Option<f64>, _>(n).flatten().unwrap_or(0.0)
}

fn sp_from_row(r: &mysql_async::Row) -> Sp {
    let arr =
        |pre: &str| -> [i64; 12] { std::array::from_fn(|i| col(r, &format!("{pre}{}", i + 1))) };
    Sp {
        id: col(r, "id"),
        eff: arr("effectid"),
        base: arr("effect_base_value"),
        form: arr("formula"),
        tt: col(r, "targettype"),
        good: col(r, "goodEffect"),
        bdur: col(r, "buffduration"),
        bform: col(r, "buffdurationformula"),
        aoe_dur: col(r, "AEDuration"),
        aoe_range: col(r, "aoerange"),
        mana: col(r, "mana"),
        ecost: col(r, "EndurCost"),
        eupkeep: col(r, "EndurUpkeep"),
        disc: col(r, "IsDiscipline"),
        class8: col(r, "classes8"),
        susp: col(r, "suspendable"),
        persist: col(r, "persistdeath"),
        rest: col(r, "allowrest"),
        nodetr: col(r, "field198"),
        sbb: col(r, "short_buff_box"),
        cns: col(r, "cast_not_standing"),
        sneak: col(r, "sneaking"),
        unst: col(r, "dot_stacking_exempt"),
        mind: col(r, "min_dist"),
        maxd: col(r, "max_dist"),
        mindm: colf(r, "min_dist_mod"),
        maxdm: colf(r, "max_dist_mod"),
        recast: col(r, "recast_time"),
        max: arr("max"),
        descnum: col(r, "effectdescnum"),
        nimbus: col(r, "nimbuseffect"),
        vtargets: col(r, "viral_targets"),
        vtimer: col(r, "viral_timer"),
        vrange: col(r, "viral_range"),
        limit: arr("effect_limit_value"),
        cast_time: col(r, "cast_time"),
        resist: col(r, "resisttype"),
        skill: col(r, "skill"),
        sai: col(r, "SpellAffectIndex"),
        nopartial: col(r, "no_partial_resist"),
    }
}

#[test]
fn spell_predicates_against_spdat() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id < 30000 AND id % 97 = 0 AND player_1 <> ''"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let rows: Vec<mysql_async::Row> = c
            .query(format!(
                "SELECT * FROM {p}spells_new WHERE player_1 <> '' AND id >= 2 ORDER BY id"
            ))
            .await
            .unwrap();
        let spells: Vec<Sp> = rows.iter().map(sp_from_row).collect();
        assert!(spells.len() > 200, "{} spells", spells.len());
        let ids = spells
            .iter()
            .map(|s| s.id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let prelude = format!(
            "local IDS = {{{ids}}}\nlocal function bits(f, extra)\n  local t = {{}}\n  for i, id in ipairs(IDS) do t[i] = f(id, extra) and '1' or '0' end\n  return table.concat(t)\nend\nlocal function ebits(f)\n  local t = {{}}\n  for i = 0, 540 do t[i + 1] = f(i) and '1' or '0' end\n  return table.concat(t)\nend\n"
        );
        let mut cases: Vec<(String, String)> = Vec::new();
        let names = BY_EFFECT
            .iter()
            .map(|(n, _)| *n)
            .chain(BY_ROW.iter().copied());
        for n in names {
            let want: String = spells
                .iter()
                .map(|s| if oracle(n, s) { '1' } else { '0' })
                .collect();
            cases.push((format!("bits({n})"), want));
        }
        // eq.is_blank_spell_effect(id, slot): the slot is 0-based in the C++
        for slot in [0usize, 1, 2, 5, 11] {
            let want: String = spells
                .iter()
                .map(|s| if s.blank(slot) { '1' } else { '0' })
                .collect();
            cases.push((format!("bits(eq.is_blank_spell_effect, {slot})"), want));
        }
        // the getters that read one column or the first slot of an effect, as the numbers joined by commas
        let nums = |f: &dyn Fn(&Sp) -> i64| -> String {
            spells
                .iter()
                .map(|s| f(s).to_string())
                .collect::<Vec<_>>()
                .join(",")
        };
        let slot = |s: &Sp, e: i64| (0..12).find(|i| s.eff[*i] == e);
        let list = |f: &str, a: &str| {
            format!(
                "(function() local t = {{}} for i, id in ipairs(IDS) do t[i] = tostring({f}(id{a})) end return table.concat(t, ',') end)()"
            )
        };
        cases.push((list("eq.get_spell_nimbus_effect", ""), nums(&|s| s.nimbus)));
        cases.push((
            list("eq.get_spell_effect_description_number", ""),
            nums(&|s| s.descnum),
        ));
        cases.push((
            list("eq.get_spell_viral_minimum_spread_time", ""),
            nums(&|s| s.vtargets),
        ));
        cases.push((
            list("eq.get_spell_viral_maximum_spread_time", ""),
            nums(&|s| s.vtimer),
        ));
        cases.push((
            list("eq.get_spell_viral_spread_range", ""),
            nums(&|s| s.vrange),
        ));
        // MitigateMeleeDamage 162 / MitigateSpellDamage 161: the base value is the reduction, max is the amount
        cases.push((
            list("eq.get_spell_partial_melee_rune_reduction", ""),
            nums(&|s| slot(s, 162).map_or(0, |i| s.base[i])),
        ));
        cases.push((
            list("eq.get_spell_partial_melee_rune_amount", ""),
            nums(&|s| slot(s, 162).map_or(0, |i| s.max[i])),
        ));
        cases.push((
            list("eq.get_spell_partial_magic_rune_reduction", ""),
            nums(&|s| slot(s, 161).map_or(0, |i| s.base[i])),
        ));
        cases.push((
            list("eq.get_spell_partial_magic_rune_amount", ""),
            nums(&|s| slot(s, 161).map_or(0, |i| s.max[i])),
        ));
        for e in [0i64, 11, 58, 254] {
            cases.push((
                list("eq.get_spell_effect_index", &format!(", {e}")),
                nums(&|s| slot(s, e).map_or(-1, |i| i as i64)),
            ));
        }
        let virus: String = spells
            .iter()
            .map(|s| {
                if s.vtargets != 0 && s.vtimer != 0 && s.vrange != 0 {
                    '1'
                } else {
                    '0'
                }
            })
            .collect();
        cases.push(("bits(eq.is_virus_spell)".into(), virus));
        // a spell that does not exist
        cases.push(("eq.get_spell_effect_index(1, 0)".into(), "-1".into()));
        cases.push((
            "eq.get_spell_effect_description_number(1)".into(),
            "-1".into(),
        ));
        cases.push(("eq.get_spell_nimbus_effect(1)".into(), "0".into()));
        // eq.is_effect_in_spell(id, effect)
        for e in [0i64, 11, 15, 58, 254] {
            let want: String = spells
                .iter()
                .map(|s| if s.has(e) { '1' } else { '0' })
                .collect();
            cases.push((format!("bits(eq.is_effect_in_spell, {e})"), want));
        }
        for (n, list) in [
            ("eq.is_focus_limit", FOCUS_LIMIT),
            ("eq.is_effect_ignored_in_stacking", IGNORED_IN_STACKING),
        ] {
            let want: String = (0..=540)
                .map(|i| if list.contains(&i) { '1' } else { '0' })
                .collect();
            cases.push((format!("ebits({n})"), want));
        }
        run_cases(&st, "Predtwo", &prelude, &cases).await;
    });
}

/// The spells of the table by id, for the predicates that read a second spell
struct Table(std::collections::HashMap<i64, Sp>);

impl Table {
    fn valid(&self, id: i64) -> bool {
        self.0.contains_key(&id)
    }
    fn has(&self, id: i64, e: i64) -> bool {
        self.0.get(&id).is_some_and(|s| s.has(e))
    }
    /// GetSpellTriggerSpellID
    fn trigger(&self, id: i64, effect: i64) -> i64 {
        let Some(s) = self.0.get(&id) else { return 0 };
        for i in 0..12 {
            if [339, 340, 374, 475].contains(&s.eff[i]) {
                let t = s.limit[i];
                if self.valid(t) && self.has(t, effect) {
                    return t;
                }
            }
        }
        0
    }
    fn group(&self, id: i64) -> bool {
        self.0.get(&id).is_some_and(Sp::group)
    }
    /// IsBeneficialSpell
    fn beneficial(&self, id: i64) -> bool {
        let Some(s) = self.0.get(&id) else {
            return false;
        };
        if s.good == 1 {
            let tt = s.tt;
            if tt != 6 && tt != 14 && s.has(27) {
                return false;
            }
            if [5, 8, 9, 10, 14].contains(&tt) {
                if s.resist == 1 {
                    if s.eff[0] != 323 && [12, 14, 27, 43].contains(&s.sai) {
                        return false;
                    }
                } else if (s.sai == 12 && s.has(86))
                    || (s.sai == 43 && s.has(73))
                    || (s.sai == 14 && s.skill == 18 && !s.has(75))
                {
                    return false;
                }
            }
        }
        s.good != 0 || s.group()
    }
    fn slow(&self, s: &Sp) -> bool {
        (0..12).any(|i| s.eff[i] == 371 || (s.eff[i] == 11 && s.base[i] < 100))
    }
    fn complete_heal_effects(&self, id: i64) -> bool {
        id == 13 || self.has(id, 101) || self.has(id, 147) || self.trigger(id, 101) != 0
    }
    fn hot_effects(&self, id: i64) -> bool {
        self.has(id, 100) || self.trigger(id, 100) != 0
    }
    fn complete_heal(&self, id: i64) -> bool {
        self.complete_heal_effects(id) && !self.group(id)
    }
    fn hot(&self, id: i64) -> bool {
        self.hot_effects(id) && !self.group(id)
    }
    /// the spell the heal predicates look at: itself when it has CurrentHP, else its trigger (the C++ second
    /// step asks about spell id 0 and so never finds anything)
    fn heal_target(&self, id: i64) -> i64 {
        if self.has(id, 0) {
            id
        } else {
            self.trigger(id, 0)
        }
    }
    fn heals(&self, s: &Sp, need_no_duration: bool) -> bool {
        (0..12).any(|i| {
            s.base[i] > 0 && (!need_no_duration || s.bdur == 0) && (s.eff[i] == 0 || s.eff[i] == 79)
        })
    }
    fn predicate(&self, name: &str, id: i64) -> bool {
        let valid = self.valid(id);
        let s = self.0.get(&id);
        match name {
            "eq.is_beneficial_spell" => self.beneficial(id),
            "eq.is_resistable_spell" => !self.beneficial(id),
            "eq.is_cure_spell" => {
                valid && [35, 36, 116, 369].iter().any(|e| self.has(id, *e)) && self.beneficial(id)
            }
            "eq.is_debuff_spell" => {
                let s = s;
                valid
                    && !(self.beneficial(id)
                        || self.has(id, 0)
                        || self.has(id, 21)
                        || self.has(id, 64)
                        || self.has(id, 31)
                        || self.has(id, 22)
                        || s.is_some_and(|s| self.slow(s))
                        || self.has(id, 99)
                        || self.has(id, 27)
                        || self.has(id, 3)
                        || self.has(id, 23)
                        || self.has(id, 92)
                        || self.has(id, 84))
            }
            "eq.is_resist_debuff_spell" => {
                valid
                    && !self.beneficial(id)
                    && [46, 47, 48, 49, 50, 111, 370].iter().any(|e| self.has(id, *e))
            }
            "eq.is_self_conversion_spell" => s.is_some_and(|s| {
                let at = |e: i64| (0..12).find(|i| s.eff[*i] == e);
                s.tt == 6
                    && matches!((at(15), at(0)), (Some(m), Some(h)) if s.base[m] > 0 && s.base[h] < 0)
            }),
            "eq.is_summon_spell" => valid && [33, 32, 82].iter().any(|e| self.has(id, *e)),
            "eq.is_tgb_compatible_spell" => s.is_some_and(|s| {
                !(!self.beneficial(id)) && s.bdur != 0 && !oracle("eq.is_bard_song", s) && !s.has(58)
            }),
            "eq.is_partial_resistable_spell" => s.is_some_and(|s| {
                if s.nopartial != 0 {
                    return false;
                }
                match (0..12).find(|i| !s.blank(*i)) {
                    Some(i) => s.base[i] < 0 && (s.eff[i] == 79 || s.eff[i] == 0),
                    None => false,
                }
            }),
            "eq.is_heal_over_time_spell" => self.hot(id),
            "eq.is_complete_heal_spell" => self.complete_heal(id),
            "eq.is_group_complete_heal_spell" => {
                valid && self.complete_heal_effects(id) && self.group(id)
            }
            "eq.is_group_heal_over_time_spell" => {
                valid && self.hot_effects(id) && self.group(id)
            }
            "eq.is_fast_heal_spell" | "eq.is_very_fast_heal_spell" => {
                let t = self.heal_target(id);
                self.0.get(&t).is_some_and(|x| {
                    let in_window = if name == "eq.is_fast_heal_spell" {
                        x.cast_time > 1000 && x.cast_time <= 2000
                    } else {
                        x.cast_time <= 1000
                    };
                    t != 200 && in_window && x.good != 0 && !x.group() && self.heals(x, false)
                })
            }
            "eq.is_regular_single_target_heal_spell" => {
                let t = self.heal_target(id);
                self.0.get(&t).is_some_and(|x| {
                    t == 200
                        || (x.cast_time > 2000
                            && x.tt == 5
                            && !self.complete_heal(t)
                            && !self.hot(t)
                            && !x.group()
                            && self.heals(x, true))
                })
            }
            "eq.is_regular_group_heal_spell" => {
                let t = self.heal_target(id);
                self.0.get(&t).is_some_and(|x| {
                    x.group() && !self.complete_heal(t) && !self.hot(t) && self.heals(x, true)
                })
            }
            _ => panic!("no oracle for {name}"),
        }
    }
}

const BY_TABLE: &[&str] = &[
    "eq.is_beneficial_spell",
    "eq.is_resistable_spell",
    "eq.is_cure_spell",
    "eq.is_debuff_spell",
    "eq.is_resist_debuff_spell",
    "eq.is_self_conversion_spell",
    "eq.is_summon_spell",
    "eq.is_tgb_compatible_spell",
    "eq.is_partial_resistable_spell",
    "eq.is_heal_over_time_spell",
    "eq.is_complete_heal_spell",
    "eq.is_group_complete_heal_spell",
    "eq.is_group_heal_over_time_spell",
    "eq.is_fast_heal_spell",
    "eq.is_very_fast_heal_spell",
    "eq.is_regular_single_target_heal_spell",
    "eq.is_regular_group_heal_spell",
];

#[test]
fn spell_predicates_that_read_other_spells() {
    // every spell, so that the spells a trigger names are in the zone's table
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id < 30000 AND player_1 <> ''"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let rows: Vec<mysql_async::Row> = c
            .query(format!(
                "SELECT * FROM {p}spells_new WHERE player_1 <> '' AND id >= 2 AND id < 65535 ORDER BY id"
            ))
            .await
            .unwrap();
        let table = Table(
            rows.iter()
                .map(|r| sp_from_row(r))
                .map(|s| (s.id, s))
                .collect(),
        );
        // a sample of 1 in 23 spells, plus the heals of the C++ constants (13 Complete Heal, 200 Minor Healing)
        let mut ids: Vec<i64> = table
            .0
            .keys()
            .copied()
            .filter(|i| i % 23 == 0 || *i == 13 || *i == 200)
            .collect();
        ids.sort_unstable();
        let prelude = format!(
            "local IDS = {{{}}}\nlocal function bits(f)\n  local t = {{}}\n  for i, id in ipairs(IDS) do t[i] = f(id) and '1' or '0' end\n  return table.concat(t)\nend\n",
            ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
        );
        let cases: Vec<(String, String)> = BY_TABLE
            .iter()
            .map(|n| {
                let want: String = ids
                    .iter()
                    .map(|i| if table.predicate(n, *i) { '1' } else { '0' })
                    .collect();
                (format!("bits({n})"), want)
            })
            .collect();
        run_cases(&st, "Healpredone", &prelude, &cases).await;
    });
}

#[test]
fn spell_counters_triggers_and_zone_types() {
    // every spell, so that the spells a trigger names are in the zone's table
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id < 30000 AND player_1 <> ''"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let rows: Vec<mysql_async::Row> = c
            .query(format!(
                "SELECT * FROM {p}spells_new WHERE player_1 <> '' AND id >= 2 AND id < 65535 ORDER BY id"
            ))
            .await
            .unwrap();
        let zone_types: std::collections::HashMap<i64, i64> = rows
            .iter()
            .map(|r| (col(r, "id"), col(r, "zonetype")))
            .collect();
        let table = Table(rows.iter().map(sp_from_row).map(|s| (s.id, s)).collect());
        let mut ids: Vec<i64> = table.0.keys().copied().filter(|i| i % 41 == 0).collect();
        ids.sort_unstable();
        let prelude = format!(
            "local IDS = {{{}}}\nlocal function nums(f, ...)\n  local t = {{}}\n  for i, id in ipairs(IDS) do t[i] = tostring(f(id, ...)) end\n  return table.concat(t, ',')\nend\n",
            ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
        );
        let join =
            |f: &dyn Fn(i64) -> String| ids.iter().map(|i| f(*i)).collect::<Vec<_>>().join(",");
        // CalculateXCounters: the sum of the positive base values of one effect; CalculateCounters: the first non-zero
        let counters = |id: i64, e: i64| -> i64 {
            let s = &table.0[&id];
            (0..12)
                .filter(|i| s.eff[*i] == e && s.base[*i] > 0)
                .map(|i| s.base[i])
                .sum()
        };
        let mut cases: Vec<(String, String)> = Vec::new();
        for (name, e) in [
            ("eq.calculate_poison_counters", 36),
            ("eq.calculate_disease_counters", 35),
            ("eq.calculate_curse_counters", 116),
            ("eq.calculate_corruption_counters", 369),
        ] {
            cases.push((
                format!("nums({name})"),
                join(&|id| counters(id, e).to_string()),
            ));
        }
        cases.push((
            "nums(eq.calculate_counters)".into(),
            join(&|id| {
                [36, 35, 116, 369]
                    .iter()
                    .map(|e| counters(id, *e))
                    .find(|n| *n != 0)
                    .unwrap_or(0)
                    .to_string()
            }),
        ));
        // GetSpellFuriousBash: the SpellHateMod (130) value when a LimitEffect (137) slot has the value 999
        cases.push((
            "nums(eq.get_spell_furious_bash)".into(),
            join(&|id| {
                let s = &table.0[&id];
                let mut m = 0;
                let mut found = false;
                for i in 0..12 {
                    if s.eff[i] == 130 {
                        m = s.base[i];
                    } else if s.eff[i] == 137 && s.base[i] == 999 {
                        found = true;
                    }
                }
                (if found { m } else { 0 }).to_string()
            }),
        ));
        for e in [0i64, 100, 101] {
            cases.push((
                format!("nums(eq.get_spell_trigger_spell_id, {e})"),
                join(&|id| table.trigger(id, e).to_string()),
            ));
        }
        // zonetype is an int8 in the C++ (255 is -1, every zone type)
        for zt in [0i64, 1, 4] {
            cases.push((
                format!("nums(eq.is_spell_usable_in_this_zone_type, {zt})"),
                join(&|id| {
                    let z = i64::from(zone_types[&id] as i8);
                    (z == -1 || z == zt).to_string()
                }),
            ));
        }
        cases.push((
            "eq.is_spell_usable_in_this_zone_type(1, 0)".into(),
            "false".into(),
        ));
        cases.push(("eq.calculate_counters(1)".into(), "0".into()));
        cases.push(("eq.get_spell_furious_bash(1)".into(), "0".into()));
        run_cases(&st, "Counterone", &prelude, &cases).await;
    });
}
