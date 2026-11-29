//! Replays the vectors the C++ oracle wrote (oracle/harness.cpp running the real C++ functions, see
//! PORTING_STATUS.md, eq-formulas): same inputs, same random draws, and every output must be identical.

use eq_formulas::combat::{self, ArmorPen, DamageHitInfo};
use eq_formulas::exp::{self, ExpZone, GroupMember, RaidMember, SplitTarget};
use eq_formulas::faction::{self, Faction, FactionMods, FactionTarget};
use eq_formulas::spells::{self, EffectArgs, ResistOptions, Spell};
use eq_formulas::stats::BaseData;
use eq_formulas::{EqRandom, Field, Mob, Rules};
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
    /// repeated `veteran_aa=` inputs
    veteran_aa: Vec<u32>,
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
        "compute_tohit" => o!("ret", c.a.compute_tohit(r, skill)),
        "GetTotalToHit" => o!("ret", c.a.total_to_hit(r, skill, c.arg("chance_mod"))),
        "GetTotalDefense" => {
            o!("ret", c.a.total_defense(r));
            o!("defense", c.a.compute_defense(r));
        }
        "CheckHitChance" => o!("ret", c.a.check_hit_chance(r, &c.o, &c.hit(), rng)),
        "AvoidDamage" => {
            let mut h = c.hit();
            let ret = c.a.avoid_damage(r, &mut c.o, &mut h, rng, |_| {});
            o!("ret", ret);
            o!("hit.damage_done", h.damage_done);
            o!("o.m_has_riposted", c.o.has_riposted);
        }
        "ACSum" => o!("ret", c.a.ac_sum(r, c.arg("skip_caps"))),
        "offense" => o!("ret", c.a.offense(r, skill)),
        "MeleeMitigation" => {
            let mut h = c.hit();
            let pen = ArmorPen {
                armor_pen_percent: c.arg("opts.armor_pen_percent"),
                armor_pen_flat: c.arg("opts.armor_pen_flat"),
            };
            let opts = if c.arg("opts") { Some(&pen) } else { None };
            c.a.melee_mitigation(r, &c.o, &mut h, opts, rng);
            hit_out(&mut out, &h);
        }
        "ApplyDamageTable" => {
            let mut h = c.hit();
            c.a.apply_damage_table(r, &mut h, rng);
            hit_out(&mut out, &h);
        }
        "TryCriticalHit" => {
            let mut h = c.hit();
            o!("base_chance", c.a.base_critical_hit_chance(r, h.skill));
            let stun = c.a.try_critical_hit(r, &c.o, &mut h, rng);
            hit_out(&mut out, &h);
            o!("o.stunned_ms", stun.unwrap_or(-1));
        }
        "Client::CheckDoubleAttack" => o!(
            "ret",
            c.a.client_check_double_attack(r, c.arg("sotk_rank"), rng)
        ),
        "Client::CheckTripleAttack" => o!("ret", c.a.client_check_triple_attack(r, rng)),
        "Mob::CheckDoubleAttack" => o!("ret", c.a.check_double_attack(rng)),
        "Mob::CheckDualWield" => o!("ret", c.a.check_dual_wield(rng)),
        "Client::CheckDualWield" => o!("ret", c.a.client_check_dual_wield(rng)),
        "Mob::GetHaste" => {
            let ol: u8 = c.arg("owner_level");
            o!("ret", c.a.haste(r, (ol != 0).then_some(ol)));
        }
        "Client::CalcHaste" => o!("ret", c.a.client_calc_haste(r)),
        "HeroicScale" => {
            let v: f32 = c.arg("v");
            o!("str", combat::heroic_str_scale(r, v));
            o!("dex", combat::heroic_dex_scale(r, v));
        }
        "CalcBuffDuration_formula" => o!(
            "ret",
            spells::calc_buff_duration_formula(c.arg("level"), c.arg("formula"), c.arg("duration"))
        ),
        "CalcSpellEffectValue_formula" => {
            let v = c.a.calc_spell_effect_value_formula(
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
                ticsremaining: c.arg("ticsremaining"),
            };
            o!(
                "ret",
                c.a.calc_spell_effect_value(r, c.arg("spell_id"), &c.s, c.arg("effect_id"), a, rng)
            );
        }
        "CalcBuffDuration" => o!(
            "ret",
            spells::calc_buff_duration(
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
            let ao = c.arg::<bool>("a.has_owner").then_some(&c.ao);
            let caster = (!no_caster).then_some(&c.o);
            o!(
                "ret",
                c.a.resist_spell(
                    r,
                    c.arg("resist_type"),
                    c.arg("spell_id"),
                    &c.s,
                    caster,
                    oo,
                    ao,
                    opts,
                    rng
                )
            );
        }
        "GetActSpellCost" => o!(
            "ret",
            c.a.act_spell_cost(
                c.arg("spell_id"),
                &c.s,
                c.arg("cost"),
                c.arg("full_focus_buff"),
                rng
            )
        ),
        "GetActSpellDuration" => o!(
            "ret",
            c.a.act_spell_duration(c.arg("spell_id"), &c.s, c.arg("duration"))
        ),
        "GetActSpellCasttime" => o!("ret", c.a.act_spell_casttime(r, &c.s, c.arg("casttime"))),
        "GetActSpellRange" => o!("ret", c.a.act_spell_range(c.arg("range"))),
        "GetExtraSpellAmt" => o!(
            "ret",
            spells::extra_spell_amt(r, &c.s, c.arg("extra_spell_amt"), c.arg("base_spell_dmg"))
        ),
        "Client::GetEXPForLevel" => o!("ret", c.a.exp_for_level(r, c.arg("check_level"))),
        "Client::CalcEXP" => o!(
            "ret",
            c.a.calc_exp(r, &c.z, c.arg("consider_level"), c.arg("ignore_modifiers"))
        ),
        "Client::GetExperienceForKill" => {
            let against: bool = c.arg("against");
            o!("ret", exp::experience_for_kill(against.then_some(&c.o)))
        }
        "Client::CalculateNormalizedAAExp" => o!(
            "add_aaxp",
            c.a.calculate_normalized_aa_exp(
                r,
                c.arg("add_aaxp"),
                c.arg("conlevel"),
                c.arg("resexp")
            )
        ),
        "Client::CalculateStandardAAExp" => o!(
            "add_aaxp",
            c.a.calculate_standard_aa_exp(
                r,
                &c.z,
                c.arg("add_aaxp"),
                c.arg("conlevel"),
                c.arg("resexp")
            )
        ),
        "Client::CalculateExp" => {
            let (add, aa) = c.a.calculate_exp(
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
            let vets: Vec<u32> = c.veteran_aa.clone();
            o!(
                "ret",
                exp::scale_aa_xp_based_on_current_aa_total(
                    r,
                    c.arg("earned_aa"),
                    c.arg("add_aaxp"),
                    &vets
                )
            )
        }
        "Mob::GetLevelCon" => {
            let (a, b): (u8, u8) = (c.arg("mylevel"), c.arg("other"));
            o!("ret", exp::level_con(r, a, b));
            o!(
                "in_range",
                exp::is_within_reward_level_range(b as i32, a as i32)
            );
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
                exp::group_split_exp(r, exp_in, &members, count, highest, target)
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
                exp::raid_split_exp(r, exp_in, &members, count, highest, target)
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
                faction::calculate_faction(r, has.then_some(&fm), c.arg("value"))
            );
        }
        "IsOfEqualRace" => {
            let (a, b) = (c.arg("r1"), c.arg("r2"));
            o!("equal", faction::is_of_equal_race(a, b));
            o!("indiff", faction::is_of_indiff_race(a, b));
        }
        "GetFactionData" => {
            let f = c.faction();
            match faction::faction_data(f.as_ref(), c.arg("class"), c.arg("race"), c.arg("deity")) {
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
                faction::special_faction_con(&c.a, other.then_some(&c.o))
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
                c.a.faction_level(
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
            let (v, w) = c.a.update_personal_faction(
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
            o!("ret", c.a.mod_character_faction_level(f.as_ref()));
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
                        hp_fac: g("hp_fac"),
                        mana_fac: g("mana_fac"),
                        end_fac: g("end_fac"),
                    }
                })
                .collect();
            let a = &mut c.a;
            o!("max_stat", a.max_stat(r));
            o!("max_resist", a.max_resist());
            o!("level_factor", a.class_level_factor());
            let hp = a.calc_max_hp(r, &rows);
            o!("max_hp", hp.max);
            o!("current_hp", hp.current);
            let mana = a.calc_max_mana(r, &rows);
            o!("max_mana", mana.max);
            o!("current_mana", mana.current);
            let end = a.calc_max_endurance(r, &rows);
            o!("max_end", end.max);
            o!("current_endurance", end.current);
            // the C++ stores each stat as it goes (CalcAGI reads the new STR)
            a.str = a.calc_str(r);
            o!("STR", a.str);
            a.sta = a.calc_sta(r);
            o!("STA", a.sta);
            a.agi = a.calc_agi(r);
            o!("AGI", a.agi);
            a.dex = a.calc_dex(r);
            o!("DEX", a.dex);
            a.int = a.calc_int(r);
            o!("INT", a.int);
            a.wis = a.calc_wis(r);
            o!("WIS", a.wis);
            a.cha = a.calc_cha(r);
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
            veteran_aa: Vec::new(),
            args: HashMap::new(),
        };
        for kv in inputs {
            let (k, v) = kv.split_once('=').unwrap();
            let (p, field) = k.split_once('.').unwrap_or(("", k));
            let ok = if p.starts_with("bd") || p == "fm" || k == "fm" || k == "can_do_combat" {
                c.args.insert(k.to_string(), v.to_string());
                true
            } else if k == "veteran_aa" {
                c.veteran_aa.push(v.parse().unwrap());
                true
            } else if field == "has_owner" || (p.starts_with('m') && p[1..].parse::<u32>().is_ok())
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
