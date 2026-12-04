//! Replays the vectors the C++ oracle wrote (oracle/harness.cpp running the real C++ functions, see
//! PORTING_STATUS.md, eq-formulas): same inputs, same random draws, and every output must be identical.

use eq_formulas::combat::{ArmorPen, DamageHitInfo};
use eq_formulas::exp::{ExpZone, GroupMember, RaidMember, SplitTarget};
use eq_formulas::faction::{Faction, FactionMods, FactionTarget};
use eq_formulas::spells::{EffectArgs, ResistOptions, Spell};
use eq_formulas::stats::BaseData;
use eq_formulas::{EqRandom, Field, Formulas, Mob, Rules, Vanilla};
use std::collections::HashMap;

/// Hands back the draws the C++ made, checking each call asks for the same range.
struct Replay {
    draws: Vec<(char, String, String, String)>,
    at: usize,
}

impl Replay {
    fn next(&mut self, kind: char, lo: String, hi: String) -> String {
        let d = self
            .draws
            .get(self.at)
            .unwrap_or_else(|| panic!("extra draw {kind} {lo} {hi}"));
        assert_eq!(
            (d.0, &d.1, &d.2),
            (kind, &lo, &hi),
            "draw {} differs",
            self.at
        );
        self.at += 1;
        d.3.clone()
    }
}

impl EqRandom for Replay {
    fn int_range(&mut self, low: i32, high: i32) -> i32 {
        self.next('I', low.to_string(), high.to_string())
            .parse()
            .unwrap()
    }
    fn real_range(&mut self, low: f64, high: f64) -> f64 {
        let r = self.next(
            'R',
            format!("{:x}", low.to_bits()),
            format!("{:x}", high.to_bits()),
        );
        f64::from_bits(u64::from_str_radix(&r, 16).unwrap())
    }
}

struct Case {
    a: Mob,
    o: Mob,
    /// the owners of `o` and `a` (prefixes oo. and ao.)
    oo: Mob,
    ao: Mob,
    /// `spells[spell_id]` and a second record (prefixes s. and s2.)
    s: Spell,
    s2: Spell,
    z: ExpZone,
    args: HashMap<String, String>,
}

impl Case {
    fn arg<T: Field + Default>(&self, k: &str) -> T {
        let mut v = T::default();
        if let Some(s) = self.args.get(k) {
            assert!(v.set("", s), "bad arg {k}={s}");
        }
        v
    }
    /// `faction_array[faction_id]` from the f. inputs (ids 1..=5000 exist in the harness table)
    fn faction(&self) -> Option<Faction> {
        let id: i32 = self.arg("faction_id");
        if !self.arg::<bool>("f.present") || !(1..=5000).contains(&id) {
            return None;
        }
        let mods = self
            .args
            .iter()
            .filter_map(|(k, v)| {
                k.strip_prefix("f.mod.")
                    .map(|m| (m.to_string(), v.parse().unwrap()))
            })
            .collect();
        Some(Faction {
            base: self.arg("f.base"),
            min: self.arg("f.min"),
            max: self.arg("f.max"),
            mods,
        })
    }
    fn hit(&self) -> DamageHitInfo {
        DamageHitInfo {
            base_damage: self.arg("hit.base_damage"),
            min_damage: self.arg("hit.min_damage"),
            damage_done: self.arg("hit.damage_done"),
            offense: self.arg("hit.offense"),
            tohit: self.arg("hit.tohit"),
            hand: self.arg("hit.hand"),
            skill: self.arg::<u32>("hit.skill") as usize,
            critical_type: 0,
            outgoing: 0,
            ..Default::default()
        }
    }
}

trait Out {
    fn text(&self) -> String;
}
impl Out for i32 {
    fn text(&self) -> String {
        self.to_string()
    }
}
impl Out for i64 {
    fn text(&self) -> String {
        self.to_string()
    }
}
impl Out for i16 {
    fn text(&self) -> String {
        self.to_string()
    }
}
impl Out for u64 {
    fn text(&self) -> String {
        self.to_string()
    }
}
impl Out for u32 {
    fn text(&self) -> String {
        self.to_string()
    }
}
impl Out for bool {
    fn text(&self) -> String {
        (*self as i32).to_string()
    }
}
impl Out for f32 {
    fn text(&self) -> String {
        format!("f{:x}", self.to_bits())
    }
}
impl Out for f64 {
    fn text(&self) -> String {
        format!("d{:x}", self.to_bits())
    }
}

fn hit_out(out: &mut Vec<String>, h: &DamageHitInfo) {
    out.push(format!("hit.damage_done={}", h.damage_done));
    out.push(format!("hit.min_damage={}", h.min_damage));
    out.push(format!("hit.critical_type={}", h.critical_type));
}

/// Runs one case; returns the outputs as `name=value` in the order the harness wrote them.
fn run(f: &str, r: &Rules, c: &mut Case, rng: &mut Replay) -> Vec<String> {
    let mut out = Vec::new();
    macro_rules! o {
        ($k:expr, $v:expr) => {
            out.push(format!("{}={}", $k, Out::text(&$v)))
        };
    }
    let skill = c.arg::<u32>("skill") as usize;
    match f {
        "compute_tohit" => o!("ret", Vanilla.compute_tohit(&c.a, r, skill)),
        "GetTotalToHit" => o!(
            "ret",
            Vanilla.total_to_hit(&c.a, r, skill, c.arg("chance_mod"))
        ),
        "GetTotalDefense" => {
            o!("ret", Vanilla.total_defense(&c.a, r));
            o!("defense", Vanilla.compute_defense(&c.a, r));
        }
        "CheckHitChance" => o!(
            "ret",
            Vanilla.check_hit_chance(&c.a, r, &c.o, &c.hit(), rng)
        ),
        "AvoidDamage" => {
            let mut h = c.hit();
            let ret = Vanilla.avoid_damage(&c.a, r, &mut c.o, &mut h, rng, &mut |_| {});
            o!("ret", ret);
            o!("hit.damage_done", h.damage_done);
        }
        "ACSum" => o!("ret", Vanilla.ac_sum(&c.a, r, c.arg("skip_caps"))),
        "offense" => o!("ret", Vanilla.offense(&c.a, r, skill)),
        "MeleeMitigation" => {
            let mut h = c.hit();
            let pen = ArmorPen {
                armor_pen_percent: c.arg("opts.armor_pen_percent"),
                armor_pen_flat: c.arg("opts.armor_pen_flat"),
            };
            let opts = if c.arg("opts") { Some(&pen) } else { None };
            Vanilla.melee_mitigation(&c.a, r, &c.o, &mut h, opts, rng);
            hit_out(&mut out, &h);
        }
        "ApplyDamageTable" => {
            let mut h = c.hit();
            Vanilla.apply_damage_table(&c.a, r, &mut h, rng);
            hit_out(&mut out, &h);
        }
        "TryCriticalHit" => {
            let mut h = c.hit();
            let stun = Vanilla.try_critical_hit(&c.a, r, &c.o, &mut h, rng);
            hit_out(&mut out, &h);
            o!("o.stunned_ms", stun.unwrap_or(-1));
        }
        "Client::CheckDoubleAttack" => o!("ret", Vanilla.client_check_double_attack(&c.a, r, rng)),
        "Client::CheckTripleAttack" => o!("ret", Vanilla.client_check_triple_attack(&c.a, r, rng)),
        "Mob::CheckDoubleAttack" => o!("ret", Vanilla.check_double_attack(&c.a, rng)),
        "Mob::CheckDualWield" => o!("ret", Vanilla.check_dual_wield(&c.a, rng)),
        "Client::CheckDualWield" => o!("ret", Vanilla.client_check_dual_wield(&c.a, rng)),
        "Mob::GetHaste" => {
            let ol: u8 = c.arg("owner_level");
            o!("ret", Vanilla.haste(&c.a, r, (ol != 0).then_some(ol)));
        }
        "Client::CalcHaste" => o!("ret", Vanilla.client_calc_haste(&c.a, r)),
        "CalcBuffDuration_formula" => o!(
            "ret",
            Vanilla.calc_buff_duration_formula(c.arg("level"), c.arg("formula"), c.arg("duration"))
        ),
        "CalcSpellEffectValue_formula" => {
            let v = Vanilla.calc_spell_effect_value_formula(
                &c.a,
                c.arg("formula"),
                c.arg("base_value"),
                c.arg("max_value"),
                c.arg("caster_level"),
                &c.s,
                c.arg("ticsremaining"),
                rng,
            );
            o!("ret", v.value);
            o!("degenerating", v.degenerating);
        }
        "CalcSpellEffectValue" => {
            let caster: bool = c.arg("caster");
            let a = EffectArgs {
                caster_level: c.arg("caster_level"),
                instrument_mod: c.arg("instrument_mod"),
                caster: caster.then_some(&c.o),
                buff_caster: c.arg::<bool>("buff_caster").then_some(&c.o),
                ticsremaining: c.arg("ticsremaining"),
            };
            o!(
                "ret",
                Vanilla.calc_spell_effect_value(
                    &c.a,
                    r,
                    c.arg("spell_id"),
                    &c.s,
                    c.arg("effect_id"),
                    a,
                    rng
                )
            );
        }
        "CalcBuffDuration" => o!(
            "ret",
            Vanilla.calc_buff_duration(
                r,
                c.arg("spell_id"),
                &c.s,
                &c.o,
                &c.a,
                c.arg("caster_level_override")
            )
        ),
        "ResistSpell" => {
            let opts = ResistOptions {
                use_resist_override: c.arg("use_resist_override"),
                resist_override: c.arg("resist_override"),
                charisma_check: c.arg("CharismaCheck"),
                charm_tick: c.arg("CharmTick"),
                is_root: c.arg("IsRoot"),
                level_override: c.arg("level_override"),
            };
            let no_caster: bool = c.arg("no_caster");
            let oo = c.arg::<bool>("o.has_owner").then_some(&c.oo);
            let caster = (!no_caster).then_some(&c.o);
            o!(
                "ret",
                Vanilla.resist_spell(
                    &c.a,
                    r,
                    c.arg("resist_type"),
                    c.arg("spell_id"),
                    &c.s,
                    caster,
                    oo,
                    opts,
                    rng
                )
            );
        }
        "GetActSpellCost" => o!(
            "ret",
            Vanilla.act_spell_cost(
                &c.a,
                c.arg("spell_id"),
                &c.s,
                c.arg("cost"),
                c.arg("full_focus_buff"),
                rng
            )
        ),
        "GetActSpellDuration" => o!(
            "ret",
            Vanilla.act_spell_duration(&c.a, c.arg("spell_id"), &c.s, c.arg("duration"))
        ),
        "GetActSpellCasttime" => o!(
            "ret",
            Vanilla.act_spell_casttime(&c.a, r, &c.s, c.arg("casttime"))
        ),
        "GetActSpellRange" => o!("ret", Vanilla.act_spell_range(&c.a, c.arg("range"))),
        "GetExtraSpellAmt" => o!(
            "ret",
            Vanilla.extra_spell_amt(r, &c.s, c.arg("extra_spell_amt"), c.arg("base_spell_dmg"))
        ),
        "Client::GetEXPForLevel" => o!("ret", Vanilla.exp_for_level(&c.a, r, c.arg("check_level"))),
        "Client::CalcEXP" => o!(
            "ret",
            Vanilla.calc_exp(
                &c.a,
                r,
                &c.z,
                c.arg("consider_level"),
                c.arg("ignore_modifiers")
            )
        ),
        "Client::GetExperienceForKill" => {
            let against: bool = c.arg("against");
            o!("ret", Vanilla.experience_for_kill(against.then_some(&c.o)))
        }
        "Client::CalculateNormalizedAAExp" => o!(
            "add_aaxp",
            Vanilla.calculate_normalized_aa_exp(
                &c.a,
                r,
                c.arg("add_aaxp"),
                c.arg("conlevel"),
                c.arg("resexp")
            )
        ),
        "Client::CalculateStandardAAExp" => o!(
            "add_aaxp",
            Vanilla.calculate_standard_aa_exp(
                &c.a,
                r,
                &c.z,
                c.arg("add_aaxp"),
                c.arg("conlevel"),
                c.arg("resexp")
            )
        ),
        "Client::CalculateExp" => {
            let (add, aa) = Vanilla.calculate_exp(
                &c.a,
                r,
                &c.z,
                c.arg("in_add_exp"),
                c.arg("conlevel"),
                c.arg("resexp"),
            );
            o!("add_exp", add);
            o!("add_aaxp", aa);
        }
        "ScaleAAXPBasedOnCurrentAATotal" => {
            o!(
                "ret",
                Vanilla.scale_aa_xp_based_on_current_aa_total(
                    &c.a,
                    r,
                    c.arg("earned_aa"),
                    c.arg("add_aaxp"),
                )
            )
        }
        "Mob::GetLevelCon" => {
            let (a, b): (u8, u8) = (c.arg("mylevel"), c.arg("other"));
            o!("ret", Vanilla.level_con(r, a, b));
        }
        "Group::SplitExp" | "Raid::SplitExp" => {
            let target = SplitTarget {
                level: c.o.level,
                merchant_type: c.o.merchant_type,
                owner_is_client: c.arg("owner_is_client"),
            };
            let (exp_in, count, highest) = (c.arg("exp"), c.arg("count"), c.arg("highest"));
            let shares = if f == "Group::SplitExp" {
                let members: Vec<Option<GroupMember>> = (0..6)
                    .map(|k| {
                        c.args
                            .contains_key(&format!("m{k}.level"))
                            .then(|| GroupMember {
                                level: c.arg(&format!("m{k}.level")),
                                is_client: c.arg(&format!("m{k}.is_client")),
                            })
                    })
                    .collect();
                Vanilla.group_split_exp(r, exp_in, &members, count, highest, target)
            } else {
                let members: Vec<Option<RaidMember>> = (0..72)
                    .map(|k| {
                        c.args
                            .contains_key(&format!("m{k}.level"))
                            .then(|| RaidMember {
                                level: c.arg(&format!("m{k}.level")),
                                is_bot: c.arg(&format!("m{k}.is_bot")),
                            })
                    })
                    .collect();
                Vanilla.raid_split_exp(r, exp_in, &members, count, highest, target)
            };
            for (m, e, con) in shares {
                o!(format!("add.{m}"), e);
                o!(format!("con.{m}"), con as i32);
            }
        }
        "CalculateFaction" => {
            let fm = FactionMods {
                base: c.arg("fm.base"),
                class_mod: c.arg("fm.class_mod"),
                race_mod: c.arg("fm.race_mod"),
                deity_mod: c.arg("fm.deity_mod"),
                ..Default::default()
            };
            let has: bool = c.arg("fm");
            o!(
                "ret",
                Vanilla.calculate_faction(r, has.then_some(&fm), c.arg("value"))
            );
        }
        "IsOfEqualRace" => {
            let (a, b) = (c.arg("r1"), c.arg("r2"));
            o!("equal", Vanilla.is_of_equal_race(a, b));
            o!("indiff", Vanilla.is_of_indiff_race(a, b));
        }
        "GetFactionData" => {
            let f = c.faction();
            match Vanilla.faction_data(f.as_ref(), c.arg("class"), c.arg("race"), c.arg("deity")) {
                None => o!("ret", false),
                Some(fm) => {
                    o!("ret", true);
                    o!("base", fm.base);
                    o!("min", fm.min);
                    o!("max", fm.max);
                    o!("class_mod", fm.class_mod);
                    o!("race_mod", fm.race_mod);
                    o!("deity_mod", fm.deity_mod);
                }
            }
        }
        "Mob::GetSpecialFactionCon" => {
            let other: bool = c.arg("other");
            o!(
                "ret",
                Vanilla.special_faction_con(&c.a, other.then_some(&c.o))
            );
        }
        "Client::GetFactionLevel" => {
            let f = c.faction();
            let npc: bool = c.arg("npc");
            let t = FactionTarget {
                npc: &c.o,
                owner: c.arg::<bool>("o.has_owner").then_some(&c.oo),
            };
            o!(
                "ret",
                Vanilla.faction_level(
                    &c.a,
                    r,
                    c.arg("char_id"),
                    c.arg("race"),
                    c.arg("class"),
                    c.arg("deity"),
                    c.arg("faction_id"),
                    f.as_ref(),
                    npc.then_some(t),
                    c.arg("can_do_combat"),
                )
            );
        }
        "Client::UpdatePersonalFaction" => {
            let (v, w) = Vanilla.update_personal_faction(
                &c.a,
                c.arg("npc_value"),
                c.arg("current_value"),
                c.arg("min"),
                c.arg("max"),
                rng,
            );
            o!("current_value", v);
            o!("written", w);
        }
        "Client::GetModCharacterFactionLevel" => {
            let f = c.faction();
            o!("ret", Vanilla.mod_character_faction_level(&c.a, f.as_ref()));
        }
        "Client::stats" => {
            let rows: Vec<BaseData> = (1..=16u8)
                .filter(|k| c.args.contains_key(&format!("bd{k}.level")))
                .map(|k| {
                    let g = |f: &str| c.arg::<f64>(&format!("bd{k}.{f}"));
                    BaseData {
                        level: c.arg(&format!("bd{k}.level")),
                        class: k,
                        hp: g("hp"),
                        mana: g("mana"),
                        end: g("end"),
                        hp_regen: 0.0,
                        end_regen: 0.0,
                        hp_fac: g("hp_fac"),
                        mana_fac: g("mana_fac"),
                        end_fac: g("end_fac"),
                    }
                })
                .collect();
            let a = &mut c.a;
            o!("max_stat", Vanilla.max_stat(a, r));
            o!("max_resist", Vanilla.max_resist(a));
            o!("level_factor", Vanilla.class_level_factor(a));
            let hp = Vanilla.calc_max_hp(a, r, &rows);
            o!("max_hp", hp.max);
            o!("current_hp", hp.current);
            let mana = Vanilla.calc_max_mana(a, r, &rows);
            o!("max_mana", mana.max);
            o!("current_mana", mana.current);
            let end = Vanilla.calc_max_endurance(a, r, &rows);
            o!("max_end", end.max);
            o!("current_endurance", end.current);
            // the C++ stores each stat as it goes (CalcAGI reads the new STR)
            a.str = Vanilla.calc_str(a, r);
            o!("STR", a.str);
            a.sta = Vanilla.calc_sta(a, r);
            o!("STA", a.sta);
            a.agi = Vanilla.calc_agi(a, r);
            o!("AGI", a.agi);
            a.dex = Vanilla.calc_dex(a, r);
            o!("DEX", a.dex);
            a.int = Vanilla.calc_int(a, r);
            o!("INT", a.int);
            a.wis = Vanilla.calc_wis(a, r);
            o!("WIS", a.wis);
            a.cha = Vanilla.calc_cha(a, r);
            o!("CHA", a.cha);
        }
        _ => panic!("no port for {f}"),
    }
    out
}

fn replay(file: &str) -> usize {
    let path = format!("{}/tests/vectors/{file}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut rules = Rules::default();
    let mut cases = 0;
    let mut failures = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if let Some(rest) = line.strip_prefix("R") {
            rules = Rules::default();
            for kv in rest.split_whitespace() {
                let (k, v) = kv.split_once('=').unwrap();
                assert!(rules.set(k, v), "{file}:{}: rule {k} not in Rules", n + 1);
            }
            continue;
        }
        let mut parts = line.strip_prefix("C ").unwrap().split(" ;");
        let mut inputs = parts.next().unwrap().split_whitespace();
        let f = inputs.next().unwrap();
        let expect: Vec<&str> = parts.next().unwrap().split_whitespace().collect();
        let draws: Vec<&str> = parts.next().unwrap_or("").split_whitespace().collect();
        let mut c = Case {
            a: Mob::default(),
            o: Mob::default(),
            oo: Mob::default(),
            ao: Mob::default(),
            s: Spell::default(),
            s2: Spell::default(),
            z: ExpZone::default(),
            args: HashMap::new(),
        };
        for kv in inputs {
            let (k, v) = kv.split_once('=').unwrap();
            let (p, field) = k.split_once('.').unwrap_or(("", k));
            let ok = if p.starts_with("bd")
                || p == "fm"
                || k == "fm"
                || k == "can_do_combat"
                || field == "has_owner"
                || (p.starts_with('m') && p[1..].parse::<u32>().is_ok())
            {
                c.args.insert(k.to_string(), v.to_string());
                true
            } else if p == "a" {
                c.a.set_by_name(field, v)
            } else if p == "o" {
                c.o.set_by_name(field, v)
            } else if p == "oo" {
                c.oo.set_by_name(field, v)
            } else if p == "ao" {
                c.ao.set_by_name(field, v)
            } else if p == "s" {
                c.s.set_by_name(field, v)
            } else if p == "s2" {
                c.s2.set_by_name(field, v)
            } else if p == "z" {
                c.z.set_by_name(field, v)
            } else {
                c.args.insert(k.to_string(), v.to_string());
                true
            };
            assert!(ok, "{file}:{}: unknown input {k}", n + 1);
        }
        let mut rng = Replay {
            draws: draws
                .chunks(4)
                .map(|d| {
                    (
                        d[0].chars().next().unwrap(),
                        d[1].into(),
                        d[2].into(),
                        d[3].into(),
                    )
                })
                .collect(),
            at: 0,
        };
        let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let got = run(f, &rules, &mut c, &mut rng);
            assert_eq!(rng.at, rng.draws.len(), "fewer draws than the C++");
            got
        }));
        match got {
            Ok(got) if got == expect => {}
            Ok(got) => failures.push(format!("{file}:{} {f}: C++ {expect:?} Rust {got:?}", n + 1)),
            Err(_) => failures.push(format!("{file}:{} {f}: panicked (see above)", n + 1)),
        }
        cases += 1;
    }
    assert!(
        failures.is_empty(),
        "{} of {cases} cases differ:\n{}",
        failures.len(),
        failures[..failures.len().min(20)].join("\n")
    );
    cases
}

#[test]
fn rule_defaults_match_cpp() {
    let path = format!(
        "{}/tests/vectors/rule_defaults.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(path).unwrap();
    let cpp: HashMap<&str, &str> = text.lines().filter_map(|l| l.split_once('=')).collect();
    for name in Rules::NAMES {
        let mut from_cpp = Rules::default();
        assert!(from_cpp.set(name, cpp[name]), "{name}");
        assert_eq!(
            from_cpp,
            Rules::default(),
            "default of {name} differs from ruletypes.h"
        );
    }
}

#[test]
fn stats_match_cpp() {
    println!("{} stats cases", replay("stats.txt"));
}

#[test]
fn faction_matches_cpp() {
    println!("{} faction cases", replay("faction.txt"));
}

#[test]
fn exp_matches_cpp() {
    println!("{} exp cases", replay("exp.txt"));
}

#[test]
fn spells_match_cpp() {
    println!("{} spell cases", replay("spells.txt"));
}

#[test]
fn combat_matches_cpp() {
    println!("{} combat cases", replay("combat.txt"));
}
