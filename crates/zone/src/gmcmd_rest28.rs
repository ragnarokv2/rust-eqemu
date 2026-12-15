//! #tune (zone/gm_commands/tune.cpp and zone/tune.cpp, upstream 1d9cb5c): the Monte Carlo of the melee code with
//! AC and accuracy overrides, over the formulas crate. The attacker is the GM and the defender is the target, or the
//! other way around ("A" / "D").
//! Kept C++ quirks: `Tuneoffense` computes `tune_atk` and never uses it, and `Tunecompute_defense` never reads its
//! avoidance override or addition, so `FindATK` and `FindAvoidance` change nothing in the sums and run to their loop
//! limit; the `SET NPC 'ATK'` line of `FindATK` reads the defender cast to a NPC (a client: undefined) where this
//! prints the attacker's ATK (Fixed vs C++); `TuneNPCAttack` has no pet-versus-client halving here (needs the pet owner).
//! Not ported: the Tune versions of the heroic stat additions of a client (`heroic_*`), a client's weapon proc and
//! the strike-through roll (read from the bonuses as 0), the shield equip damage mod.

use eq_formulas::combat::{
    DMG_BLOCKED, DMG_DODGED, DMG_PARRIED, DMG_RIPOSTED, DamageHitInfo, SLOT_PRIMARY,
};
use eq_formulas::mob::{ALL_SKILLS, Mob, skill};

use crate::Server;
use crate::combat::{FormulaRandom, client_mob, npc_mob};
use crate::gmcmd::{Sep, to_int};

const HELP: &[&str] = &[
    "Syntax: #tune [subcommand].",
    "-- Tune System Commands --",
    "-- Usage: Returns recommended combat statistical values based on a desired outcome through simulated combat.",
    "-- This commmand can answer the following difficult questions whening tunings NPCs and Players.",
    "-- Question: What is the average damage mitigation my AC provides against a specific targets attacks?",
    "-- Question: What is amount of AC would I need to add to acheive a specific average damage mitigation agianst specific targets attacks?",
    "-- Question: What is amount of AC would I need to add to my target to acheive a specific average damage mitigation from my attacks?",
    "-- Question: What is my targets average AC damage mitigation based on my ATK stat?",
    "-- Question: What is amount of ATK would I need to add to myself to acheive a specific average damage mitigation on my target?",
    "-- Question: What is amount of ATK would I need to add to my target to acheive a specific average AC damage mitigation on myself?",
    "-- Question: What is my hit chance against a target?",
    "-- Question: What is the amount of avoidance I need to add to my target to achieve a specific hit chance?",
    "-- Question: What is the amount of accuracy I need to add to my target to achieve a specific chance of hitting me?",
    "-- Question: ... and many more...",
    " ",
    "...#tune stats [A/D]",
    "...#tune FindATK [A/D] [pct mitigation] [interval] [loop_max] [AC override] [Info Level]",
    "...#tune FindAC  [A/D] [pct mitigation] [interval] [loop_max] [ATK override] [Info Level] ",
    "...#tune FindAccuracy  [A/D] [hit chance] [interval] [loop_max] [Avoidance override] [Info Level]",
    "...#tune FindAvoidance [A/D] [hit chance] [interval] [loop_max] [Accuracy override] [Info Level] ",
    " ",
    "-- DETAILS AND EXAMPLES ON USAGE",
    " ",
    "...Returns combat statistics, including AC mitigation pct, hit chance, and avoid melee chance for attacker and defender.",
    "...#tune stats [A/D]",
    "...",
    "...Returns recommended ATK adjustment (+/-) on ATTACKER that will result in a specific average AC mitigation pct on DEFENDER. ",
    "...#tune FindATK [A/D] [pct mitigation] [interval][loop_max][AC override][Info Level]",
    "...Example: Find the amount of ATK stat I need to add to the targeted NPC so that it hits me for 50 pct damage on average.",
    "...Example: #tune FindATK D 50",
    "...",
    "...Returns recommended AC adjustment(+/-) on DEFENDER for a specific average AC mitigation pct from ATTACKER. ",
    "...#tune FindAC  [A/D] [pct mitigation] [interval][loop_max][ATK override][Info Level] ",
    "...Example: Find the amount of AC stat I need to add to the targeted NPC so that I hit it for 70 pct damage on average.",
    "...Example: #tune FindAC D 70",
    "...",
    "...Returns recommended Accuracy adjustment (+/-) on ATTACKER that will result in a specific hit chance pct on DEFENDER. ",
    "...#tune FindAccuracy  [A/D] [hit chance] [interval][loop_max][Avoidance override][Info Level]",
    "...Example: Find the amount of Accuracy stat I need to add to the targeted NPC so that it has a 60 pct hit chance against me.",
    "...Example: #tune FindAccuracy D 60",
    "...",
    "...Returns recommended Avoidance adjustment (+/-) on DEFENDER for in a specific hit chance pct from ATTACKER. ",
    "...#tune FindAvoidance [A/D] [hit chance] [interval][loop_max][Accuracy override][Info Level] ",
    "...Example: Find the amount of Avoidance stat I need to add to the targeted NPC so that I have a 30 pct hit chance against it.",
    "...Example: #tune FindAvoidance D 30",
    "... ",
    "...Usage: [A/D] You must input either A or D.",
    "...Category [A] : YOU are the ATTACKER. YOUR TARGET is the DEFENDER.",
    "...Category [D] : YOU are the DEFENDER. YOUR TARGET is the ATTACKER.",
    "...If TARGET is in combat, DEFENDER is the TARGETs TARGET.",
    " ",
    "-- Warning: The calculations done in this process are intense and can potentially cause zone crashes depending on parameters set, use with caution!",
    "-- Below are OPTIONAL parameters.",
    "-- Note: [interval] Determines how much the stat being checked increases/decreases till it finds the best result. Lower is more accurate. Default=10",
    "-- Note: [loop_max] Determines how many iterations are done to increases/decreases the stat till it finds the best result. Higher is more accurate. Default=1000",
    "-- Note: [Stat Override] Will override that stat on mob being checked with the specified value. Default=0",
    "-- Example: If as the attacker you want to find the ATK value you would need to have agianst a target with 1000 AC to achieve an average AC mitigation of 50 pct.",
    "-- Example: #tune FindATK A 50 0 0 1000",
    "-- Note: [Info Level] How much parsing detail is displayed[0 - 1]. Default: [0] ",
    " ",
];

/// one fighter of a simulated swing
#[derive(Clone)]
struct Side {
    m: Mob,
    id: u16,
    name: String,
    is_npc: bool,
    /// the NPC's raw AC, ATK, accuracy and avoidance stats
    raw: [i32; 4],
    base: i64,
    min: i64,
    skill: usize,
}

/// the stat overrides and additions of one swing
#[derive(Clone, Copy, Default)]
struct Over {
    ac_override: i32,
    add_ac: i32,
    accuracy_override: i32,
    add_accuracy: i32,
}

#[derive(Clone, Copy, Default)]
struct Swing {
    no_avoid: bool,
    no_hit_chance: bool,
    chance_mod: i32,
    over: Over,
    get_offense: bool,
    get_accuracy: bool,
}

fn rnd(x: f32) -> String {
    format!("{:.0}", x.round())
}

impl Server {
    /// the Mob and the base damage a swing of this client or NPC uses (the same numbers `single_swing` takes)
    fn tune_side(&self, id: u16) -> Option<Side> {
        if let Some(n) = self.entity.npcs.get(&id) {
            let (base, min, _) = crate::combat::npc_damage_values(n);
            let t = &n.npc_type.combat;
            let texture = n.d_melee_texture1;
            let s = if texture == 0 || t.skill > eq_formulas::mob::HIGHEST_SKILL {
                skill::HAND_TO_HAND
            } else {
                t.skill
            };
            return Some(Side {
                m: npc_mob(n, &self.combat_data, &self.rules),
                id,
                name: eq_db_repos::latin1_decode(&crate::chat::clean_mob_name(&n.name)),
                is_npc: true,
                raw: [t.ac, t.atk, t.accuracy, t.avoidance],
                base,
                min,
                skill: s,
            });
        }
        let c = self.entity.clients.get(&id)?;
        let w = crate::combat::weapon(c, SLOT_PRIMARY);
        let raw = w.map_or_else(
            || crate::combat::fist_damage(c, &self.rules),
            |w| i64::from(w.item.Damage),
        );
        let s = w.map_or(skill::HAND_TO_HAND, |w| {
            crate::combat::weapon_skill(w.item.ItemType)
        });
        let m = client_mob(c, &self.combat_data, &self.rules);
        let min = if c.level >= 28 && self.rules.f().is_warrior_class(&m, &self.rules.formula) {
            crate::combat::weapon_damage_bonus(c.level, w)
        } else {
            0
        };
        Some(Side {
            m,
            id,
            name: eq_db_repos::latin1_decode(&crate::chat::clean_mob_name(&c.name)),
            is_npc: false,
            raw: [0; 4],
            base: raw,
            min,
            skill: s,
        })
    }

    /// Mob::TuneACSum
    fn tune_ac_sum(&self, d: &Side, o: Over) -> i64 {
        let mut m = d.m.clone();
        if d.is_npc {
            if o.ac_override != 0 {
                m.ac = o.ac_override;
            }
            m.ac += o.add_ac;
        } else {
            if o.ac_override != 0 {
                m.itembonuses.ac = o.ac_override;
            }
            m.itembonuses.ac += o.add_ac;
        }
        i64::from(self.rules.f().ac_sum(&m, &self.rules.formula, false))
    }

    /// Mob::TuneGetTotalToHit (-1: always hits)
    fn tune_total_to_hit(&self, a: &Side, skill_: usize, chance_mod: i32, o: Over) -> i64 {
        let (f, r) = (self.rules.f(), &self.rules.formula);
        let mut m = a.m.clone();
        if a.is_npc {
            if o.accuracy_override != 0 {
                m.accuracy_rating = o.accuracy_override;
            }
            m.accuracy_rating += o.add_accuracy;
            return i64::from(f.total_to_hit(&m, r, skill_, chance_mod));
        }
        if o.accuracy_override == 0 && o.add_accuracy == 0 {
            return i64::from(f.total_to_hit(&m, r, skill_, chance_mod));
        }
        // a client with an accuracy override: the override replaces the sum before the percent bonus
        if chance_mod >= 10000 {
            return -1;
        }
        let sum = |g: &dyn Fn(&eq_formulas::mob::StatBonuses) -> i32| {
            g(&m.itembonuses) + g(&m.aabonuses) + g(&m.spellbonuses)
        };
        let mut accuracy = f.compute_tohit(&m, r, skill_) + 10;
        if chance_mod > 0 {
            accuracy *= chance_mod;
        }
        accuracy = accuracy * 121 / 100;
        accuracy += m.itembonuses.hit_chance;
        let atkhit = sum(&|b| b.attack_accuracy_max_percent);
        if atkhit != 0 {
            accuracy = (f64::from(accuracy)
                + (f64::from(accuracy) * f64::from(atkhit) * 0.0001).round())
                as i32;
        }
        accuracy += sum(&|b| b.accuracy[ALL_SKILLS]) + sum(&|b| b.accuracy[skill_]);
        if o.accuracy_override != 0 {
            accuracy = o.accuracy_override;
        }
        accuracy += o.add_accuracy;
        if m.spellbonuses.hit_chance_effect[skill_] >= 10000
            || m.aabonuses.hit_chance_effect[skill_] >= 10000
            || m.spellbonuses.hit_chance_effect[ALL_SKILLS] >= 10000
        {
            return -1;
        }
        let hit_bonus =
            sum(&|b| b.hit_chance_effect[ALL_SKILLS]) + sum(&|b| b.hit_chance_effect[skill_]);
        i64::from(accuracy * (100 + hit_bonus) / 100)
    }

    /// Mob::TuneNPCAttack / TuneClientAttack + TuneDoAttack: one simulated swing of `a` at `d`.
    /// The result is the damage, a `DMG_*` code, the offense (`get_offense`) or the to-hit (`get_accuracy`).
    fn tune_swing(&mut self, a: &Side, d: &Side, sw: Swing) -> i64 {
        let (f, r) = (self.rules.f(), &self.rules.formula);
        let mut att = a.m.clone();
        let mut hit = DamageHitInfo {
            base_damage: a.base,
            min_damage: a.min,
            skill: a.skill,
            hand: SLOT_PRIMARY,
            damage_done: 1,
            ..Default::default()
        };
        if !a.is_npc && a.base <= 0 {
            return eq_formulas::combat::DMG_INVULNERABLE;
        }
        // Tuneoffense: the ATK override and addition are computed and unused upstream
        hit.offense = f.offense(&att, r, hit.skill);
        if sw.get_offense {
            return i64::from(hit.offense);
        }
        hit.tohit = self.tune_total_to_hit(a, hit.skill, sw.chance_mod, sw.over) as i32;
        if sw.get_accuracy {
            return i64::from(hit.tohit);
        }
        let mut def = d.m.clone();
        // TuneMeleeMitigation: the defender's AC sum with the overrides
        def.mitigation_ac = self.tune_ac_sum(d, sw.over) as i32;
        let Some(z) = self.zone.as_mut() else {
            return 0;
        };
        let mut rng = FormulaRandom(z.spawns.random.as_mut());
        if !sw.no_avoid
            && f.avoid_damage(&def, r, &mut att, &mut hit, &mut rng, &mut |_| {})
            && hit.damage_done == DMG_RIPOSTED
        {
            return hit.damage_done;
        }
        if hit.damage_done < 0 {
            return hit.damage_done;
        }
        // TuneCheckHitChance: the defender's avoidance is the plain one (the override is never read)
        if !sw.no_hit_chance && !f.check_hit_chance(&def, r, &att, &hit, &mut rng) {
            return 0;
        }
        f.melee_mitigation(&def, r, &att, &mut hit, None, &mut rng);
        if hit.damage_done > 0 {
            f.apply_damage_table(&att, r, &mut hit, &mut rng);
            // TuneCommonOutgoingHitSuccess (no critical hits)
            let sk = hit.skill;
            if sk == skill::ARCHERY || (sk == skill::THROWING && att.class != 16) {
                hit.damage_done /= 2;
            }
            hit.damage_done = hit.damage_done.max(1);
            let min_mod = hit.base_damage * i64::from(f.melee_min_damage_mod_se(&att, sk)) / 100;
            hit.min_damage += i64::from(f.skill_dmg_amt(&att, sk));
            f.apply_melee_damage_mods(&att, &def, sk, &mut hit.damage_done);
            if min_mod != 0 && hit.damage_done < min_mod {
                hit.damage_done = min_mod;
            }
            hit.damage_done += hit.min_damage;
            let taken = i64::from(f.skill_dmg_taken_se(&def, sk));
            hit.damage_done += hit.damage_done * taken / 100;
        }
        hit.damage_done
    }

    /// Mob::TuneClientGetMeanDamage
    fn tune_mean(&mut self, a: &Side, d: &Side, o: Over) -> i64 {
        let mut total = 0u64;
        for _ in 0..1000 {
            let sw = Swing {
                no_avoid: true,
                no_hit_chance: true,
                chance_mod: 10000,
                over: o,
                ..Default::default()
            };
            total += self.tune_swing(a, d, sw).max(0) as u64;
        }
        (total / 1000) as i64
    }

    /// Mob::TuneClientGetMaxDamage (AC 1) and TuneClientGetMinDamage (AC 10000): the hit extremes
    fn tune_max_min(&mut self, a: &Side, d: &Side) -> (i64, i64) {
        let mut max = 0;
        for _ in 0..1000 {
            let sw = Swing {
                no_avoid: true,
                no_hit_chance: true,
                chance_mod: 10000,
                over: Over {
                    ac_override: 1,
                    ..Default::default()
                },
                ..Default::default()
            };
            max = max.max(self.tune_swing(a, d, sw).max(0));
        }
        let mut min = max;
        for _ in 0..1000 {
            let sw = Swing {
                no_avoid: true,
                no_hit_chance: true,
                chance_mod: 10000,
                over: Over {
                    ac_override: 10000,
                    ..Default::default()
                },
                ..Default::default()
            };
            min = min.min(self.tune_swing(a, d, sw).max(0));
        }
        (max, min)
    }

    /// Mob::TuneGetHitChance (2000 swings)
    fn tune_hit_chance(&mut self, a: &Side, d: &Side, o: Over) -> f32 {
        let mut hits = 0;
        for _ in 0..2000 {
            let sw = Swing {
                no_avoid: true,
                no_hit_chance: false,
                over: o,
                ..Default::default()
            };
            if self.tune_swing(a, d, sw) > 0 {
                hits += 1;
            }
        }
        hits as f32 / 2000.0 * 100.0
    }

    /// Mob::TuneGetAvoidMeleeChance (3000 swings that may be avoided)
    fn tune_avoid_chance(&mut self, a: &Side, d: &Side, kind: i64) -> f32 {
        let mut n = 0;
        for _ in 0..3000 {
            let sw = Swing {
                no_avoid: false,
                no_hit_chance: true,
                ..Default::default()
            };
            if self.tune_swing(a, d, sw) == kind {
                n += 1;
            }
        }
        n as f32 / 3000.0 * 100.0
    }

    fn tune_offense(&mut self, a: &Side, d: &Side) -> i64 {
        let sw = Swing {
            no_avoid: true,
            no_hit_chance: true,
            get_offense: true,
            ..Default::default()
        };
        self.tune_swing(a, d, sw)
    }

    fn tune_accuracy(&mut self, a: &Side, d: &Side, o: Over) -> i64 {
        let sw = Swing {
            no_avoid: true,
            no_hit_chance: true,
            get_accuracy: true,
            over: o,
            ..Default::default()
        };
        self.tune_swing(a, d, sw)
    }

    fn tune_avoidance(&self, d: &Side) -> i64 {
        i64::from(self.rules.f().total_defense(&d.m, &self.rules.formula))
    }

    fn tm(&mut self, id: u16, m: &str) {
        self.gm_msg(id, m);
    }

    fn tune_category_usage(&mut self, id: u16, lines: &[&str]) {
        for l in lines {
            self.tm(id, l);
        }
        for l in [
            "...Usage: [A/D] You must input either A or D.",
            "...Category [A] : YOU are the ATTACKER. YOUR TARGET is the DEFENDER.",
            "...Category [D] : YOU are the DEFENDER. YOUR TARGET is the ATTACKER.",
            "...If TARGET is in combat, DEFENDER is the TARGETs TARGET.",
            "... ",
        ] {
            self.tm(id, l);
        }
    }

    /// #tune
    pub(crate) fn cmd_tune(&mut self, id: u16, sep: &Sep) {
        let sub = sep.a(1);
        if sub.is_empty() || sub.eq_ignore_ascii_case("help") {
            for l in HELP {
                self.tm(id, l);
            }
            return;
        }
        let Some(target) = self.gm_target(id) else {
            self.tm(id, "[#Tune] - Error no target selected. [#Tune help]");
            return;
        };
        // the C++ reads the GM's target twice ("use if checking on engaged targets"): the defender is that target
        let other = target.id();
        let (Some(me), Some(them)) = (self.tune_side(id), self.tune_side(other)) else {
            self.tm(
                id,
                "#Tune - Processing... Abort! Can not find attacker or defender",
            );
            return;
        };
        let cat = sep.a(2).to_ascii_uppercase();
        let (att, def) = match cat.as_str() {
            "D" => (them.clone(), me.clone()),
            _ => (me.clone(), them.clone()),
        };
        let lower = sub.to_lowercase();
        if lower == "stats" {
            // #tune stats D swaps the roles; anything else keeps A
            self.tune_stats(id, &def, &att);
            return;
        }
        let pct = sep.a(3).parse::<f32>().unwrap_or(0.0);
        let mut interval = to_int(&sep.a(4)) as i32;
        let mut max_loop = to_int(&sep.a(5)) as i32;
        let over = to_int(&sep.a(6)) as i32;
        let info = to_int(&sep.a(7)) as i32;
        if interval == 0 {
            interval = 10;
        }
        if max_loop == 0 {
            max_loop = 1000;
        }
        let (what, ask) = match lower.as_str() {
            "findatk" => ("FindATK", "pct mitigation"),
            "findac" => ("FindAC", "pct mitigation"),
            "findaccuracy" => ("FindAccuracy", "hit chance"),
            "findavoidance" => ("FindAvoidance", "hit chance"),
            _ => {
                self.tm(id, "#Tune - Error no command [#Tune help]");
                return;
            }
        };
        if pct == 0.0 {
            let (head, examples): (&str, &[&str]) = match what {
                "FindATK" => (
                    "[#Tune] - Error must enter the desired percent mitigation on defender.",
                    &[
                        "...Returns recommended ATK adjustment (+/-) on ATTACKER that will result in a specific average AC mitigation pct on DEFENDER. ",
                        "...#tune FindATK [A/D] [pct mitigation] [interval][loop_max][AC override][Info Level]",
                        "...Example: Find the amount of ATK stat I need to add to the targeted NPC so that it hits me for 50 pct damage on average.",
                        "...Example: #tune FindATK D 50",
                    ],
                ),
                "FindAC" => (
                    "#Tune - Error must enter the desired percent mitigation on defender.",
                    &[
                        "...Returns recommended AC adjustment(+/-) on DEFENDER for a specific average AC mitigation pct from ATTACKER. ",
                        "...#tune FindAC  [A/D] [pct mitigation] [interval][loop_max][ATK override][Info Level] ",
                        "...Example: Find the amount of AC stat I need to add to the targeted NPC so that I hit it for 70 pct damage on average.",
                        "...Example: #tune FindAC D 70",
                    ],
                ),
                "FindAccuracy" => (
                    "#Tune - Error must enter the desired hit chance on defender.",
                    &[
                        "...Returns recommended Accuracy adjustment (+/-) on ATTACKER that will result in a specific hit chance pct on DEFENDER. ",
                        "...#tune FindAccuracy  [A/D] [hit chance] [interval][loop_max][Avoidance override][Info Level]",
                        "...Example: Find the amount of Accuracy stat I need to add to the targeted NPC so that it has a 60 pct hit chance against me.",
                        "...Example: #tune FindAccuracy D 60",
                    ],
                ),
                _ => (
                    "#Tune - Error must enter the desired hit chance on defender.",
                    &[
                        "...Returns recommended Avoidance adjustment (+/-) on DEFENDER for in a specific hit chance pct from ATTACKER. ",
                        "...#tune FindAvoidance [A/D] [hit chance] [interval][loop_max][Accuracy override][Info Level] ",
                        "...Example: Find the amount of Avoidance stat I need to add to the targeted NPC so that I have a 30 pct hit chance against it.",
                        "...Example: #tune FindAvoidance D 30",
                    ],
                ),
            };
            let _ = ask;
            self.tm(id, head);
            for l in examples {
                self.tm(id, l);
            }
            return;
        }
        if cat != "A" && cat != "D" {
            self.tm(id, "#Tune - Error no category selcted. [#Tune help]");
            let usage = match what {
                "FindATK" => {
                    "Usage #tune FindATK [A/B] [pct mitigation] [interval][loop_max][AC Overwride][Info Level] "
                }
                "FindAC" => {
                    "Usage #tune FindAC [A/D] [pct mitigation] [interval][loop_max][ATK override][Info Level] "
                }
                "FindAccuracy" => {
                    "...#tune FindAccuracy  [A/D] [hit chance] [interval][loop_max][Avoidance override][Info Level]"
                }
                _ => {
                    "...#tune FindAvoidance [A/D] [hit chance] [interval][loop_max][Accuracy override][Info Level] "
                }
            };
            self.tune_category_usage(id, &[usage]);
            return;
        }
        match what {
            "FindATK" => self.tune_find_atk(id, &def, &att, pct, interval, max_loop, over, info),
            "FindAC" => self.tune_find_ac(id, &def, &att, pct, interval, max_loop, over, info),
            "FindAccuracy" => {
                self.tune_find_accuracy(id, &def, &att, pct, interval, max_loop, over, info);
            }
            _ => self.tune_find_avoidance(id, &def, &att, pct, interval, max_loop, over, info),
        }
    }

    fn tune_stats(&mut self, id: u16, def: &Side, att: &Side) {
        let (max, min) = self.tune_max_min(att, def);
        if max == 0 {
            self.tm(
                id,
                &format!(
                    "#Tune - Processing... Abort! Damage not found! [MaxDMG {max} MinDMG {min}]"
                ),
            );
            return;
        }
        let mean = self.tune_mean(att, def, Over::default());
        let mitigated = 100.0 - (mean as f32 * 100.0 / max as f32);
        let hit = self.tune_hit_chance(att, def, Over::default());
        let mut out = vec![
            "#STATS#############START######################".to_string(),
            "[#Tune] Defender Statistics vs Attacker".to_string(),
            format!("[#Tune] Defender Name: {}", def.name),
            format!("[#Tune] AC Mitigation pct:   {} pct ", rnd(mitigated)),
            format!(
                "[#Tune] Total AC: {} ",
                self.tune_ac_sum(def, Over::default())
            ),
            format!("[#Tune] Mean Damage Taken: {mean} per hit"),
            format!(
                "[#Tune] Chance to be missed:  {} pct",
                rnd(100.0 - hit.round())
            ),
            format!("[#Tune] Avoidance: {} ", self.tune_avoidance(def)),
        ];
        for (name, kind) in [
            ("Riposte", DMG_RIPOSTED),
            ("Block", DMG_BLOCKED),
            ("Parry", DMG_PARRIED),
            ("Dodge", DMG_DODGED),
        ] {
            let c = self.tune_avoid_chance(att, def, kind);
            out.push(format!("[#Tune] {name} Chance: {} pct ", rnd(c)));
        }
        if def.is_npc {
            out.push(format!("[#Tune] NPC STAT AC: {} ", def.raw[0]));
            out.push(format!("[#Tune] NPC STAT Avoidance: {} ", def.raw[3]));
        }
        out.push("################################################".to_string());
        out.push("[#Tune] Attacker Statistics vs Defender".to_string());
        out.push(format!("[#Tune] Attacker Name: {}", att.name));
        if max > 0 {
            out.push(format!("[#Tune] Max Damage {max} Min Damage {min}"));
            out.push(format!(
                "[#Tune] Total Offense: {} ",
                self.tune_offense(att, def)
            ));
            out.push(format!("[#Tune] Chance to hit:  {} pct", rnd(hit)));
            out.push(format!(
                "[#Tune] Total Accuracy: {} ",
                self.tune_accuracy(att, def, Over::default())
            ));
            if att.is_npc {
                out.push(format!("[#Tune] NPC STAT ATK: {} ", att.raw[1]));
                out.push(format!("[#Tune] NPC STAT Accuracy: {} ", att.raw[2]));
            }
        } else {
            out.push("[#Tune] Can not melee this target".to_string());
        }
        out.push("#STATS#############COMPLETE###################".to_string());
        for l in out {
            self.tm(id, &l);
        }
    }

    fn tune_checks(&mut self, id: u16, def: &Side, att: &Side, pct: f32, what: &str) -> bool {
        if !(0.0..=100.0).contains(&pct) {
            self.tm(
                id,
                &format!(
                    "[#Tune] - Processing... Abort! {what} value out of range ( {pct:.0} ) pct. Must be between 0-100."
                ),
            );
            return false;
        }
        if def.id == att.id {
            self.tm(
                id,
                "[#Tune] - Processing... Abort! Error Attacker can not be the Defender.",
            );
            return false;
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn tune_find_ac(
        &mut self,
        id: u16,
        def: &Side,
        att: &Side,
        pct: f32,
        mut interval: i32,
        max_loop: i32,
        atk_override: i32,
        msg: i32,
    ) {
        self.tm(id, " ");
        if !self.tune_checks(id, def, att, pct, "Mitigation") {
            return;
        }
        let (max, min) = self.tune_max_min(att, def);
        if max == 0 {
            self.tm(
                id,
                &format!(
                    "#Tune - Processing... Abort! Damage not found! [MaxDMG {max} MinDMG {min}]"
                ),
            );
            return;
        }
        let mean = self.tune_mean(att, def, Over::default());
        let mut mitigated = 100.0 - (mean as f32 * 100.0 / max as f32);
        let base_pct = pct;
        let offense = self.tune_offense(att, def);
        for l in [
            "###################START###################".to_string(),
            format!("[#Tune] DFENDER Name: {}", def.name),
            format!(
                "[#Tune] DEFENDER AC Mitigation pct:   {} pct ",
                rnd(mitigated)
            ),
            format!(
                "[#Tune] DEFENDER Total AC: {} ",
                self.tune_ac_sum(def, Over::default())
            ),
            format!("[#Tune] ATTACKER Name: {}", att.name),
            format!("[#Tune] ATTACKER Max Damage {max} Min Damage {min}"),
            format!("[#Tune] ATTACKER Total Offense: {offense} "),
            "##########################################".to_string(),
            format!("[#Tune] Begin Parse [Interval {interval} Max Loop Iterations {max_loop}]"),
        ] {
            self.tm(id, &l);
        }
        if mitigated > pct {
            interval = -interval;
            self.tm(id, &format!("[#Tune] NOTE: Defenders 'AC' must be LOWERED due to defenders AC Mitigation ( {mitigated:.0} pct ) being greater than the desired ( {pct:.0} pct )"));
        }
        self.tm(id, &format!("[#Tune] Processing... Find AC for defender to have Mitigation of ( {pct:.0} pct ) agianst this attacker."));
        let mut add_ac = 0;
        for j in 0..max_loop {
            let _ = atk_override;
            let mean = self.tune_mean(
                att,
                def,
                Over {
                    add_ac,
                    ..Default::default()
                },
            );
            mitigated = 100.0 - (mean as f32 * 100.0 / max as f32);
            if msg >= 1 {
                self.tm(id, &format!("[#Tune] - Processing... [{j}] [AC {add_ac}] Average Melee Hit  {mean} | Pct Mitigated {mitigated:.2} "));
            }
            let mut end = false;
            let mut shown = base_pct;
            if (interval > 0 && mitigated >= pct) || (interval < 0 && mitigated <= pct) {
                end = true;
            } else if interval < 0 && mean == min {
                self.tm(id, &format!("[#Tune][WARNING] Mitigation can not be further decreased due to minium hit value ({min}). Minium mitigation ( {mitigated:.0} ) pct"));
                shown = mitigated;
                end = true;
            }
            if end {
                self.tm(id, "###################RESULTS###################");
                if atk_override != 0 {
                    self.tm(id, &format!("[#Tune] ATK STAT OVERRRIDE. This is the amount of AC adjustment needed if this attacker had ( {atk_override} ) raw ATK stat"));
                }
                if def.is_npc {
                    self.tm(id, &format!("[#Tune] Recommended NPC RAW AC ADJUSTMENT ( {add_ac} ) on ' {} ' to acheive an average mitigation of ( {shown:.0} pct ) verse ' {} '", def.name, att.name));
                    self.tm(
                        id,
                        &format!(
                            "[#Tune] SET NPC 'AC' stat value = [ {} ]",
                            add_ac + def.raw[0]
                        ),
                    );
                } else {
                    self.tm(id, &format!("[#Tune] Recommended CLIENT AC ADJUSTMENT ( {add_ac} ) on ' {} '  to acheive an average mitigation of ( {shown:.0} pct ) verse ' {} '", def.name, att.name));
                    let sign = if add_ac >= 0 { "+ " } else { "" };
                    self.tm(
                        id,
                        &format!(
                            "[#Tune] MODIFY Client Item AC or Spell Effect AC by [{sign}{add_ac} ]"
                        ),
                    );
                }
                self.tm(id, "###################COMPLETE###################");
                return;
            }
            add_ac += interval;
        }
        self.tm(id, "###################ABORT#######################");
        self.tm(id, &format!("[#Tune] - Error: Unable to find desired result for ( {pct:.0} pct ) - Increase interval ( {interval} ) AND/OR max loop value ( {max_loop} ) and run again."));
        self.tm(id, &format!("[#Tune] - Parse ended at an AC ADJUSTMENT of ( {add_ac} ) on ' {} ' to acheive an average mitigation of ( {mitigated:.0} pct ) verse ' {} '", att.name, def.name));
        self.tm(id, "###################COMPLETE###################");
    }

    #[allow(clippy::too_many_arguments)]
    fn tune_find_atk(
        &mut self,
        id: u16,
        def: &Side,
        att: &Side,
        pct: f32,
        mut interval: i32,
        max_loop: i32,
        ac_override: i32,
        msg: i32,
    ) {
        self.tm(id, " ");
        if !self.tune_checks(id, def, att, pct, "Mitigation") {
            return;
        }
        let (max, min) = self.tune_max_min(att, def);
        if max == 0 {
            self.tm(
                id,
                &format!(
                    "#Tune - Processing... Abort! Damage not found! [MaxDMG {max} MinDMG {min}]"
                ),
            );
            return;
        }
        let over = Over {
            ac_override,
            ..Default::default()
        };
        let mean = self.tune_mean(att, def, over);
        let mut mitigated = 100.0 - (mean as f32 * 100.0 / max as f32);
        let base_pct = pct;
        let offense = self.tune_offense(att, def);
        for l in [
            "###################START###################".to_string(),
            format!("[#Tune] DFENDER Name: {}", def.name),
            format!(
                "[#Tune] DEFENDER AC Mitigation pct:   {} pct ",
                rnd(mitigated)
            ),
            format!(
                "[#Tune] DEFENDER Total AC: {} ",
                self.tune_ac_sum(def, over)
            ),
            format!("[#Tune] ATTACKER Name: {}", att.name),
            format!("[#Tune] ATTACKER Max Damage {max} Min Damage {min}"),
            format!("[#Tune] ATTACKER Total Offense: {offense} "),
            "##########################################".to_string(),
            format!("[#Tune] Begin Parse [Interval {interval} Max Loop Iterations {max_loop}]"),
        ] {
            self.tm(id, &l);
        }
        if mitigated < pct {
            interval = -interval;
            self.tm(id, &format!("[#Tune] NOTE: Attackers 'ATK' must be LOWERED due to defenders AC Mitigation ( {mitigated:.0} pct ) being less than the desired ( {pct:.0} pct )"));
        }
        self.tm(id, &format!("[#Tune] Processing... Find ATK on attacker for defender to have Mitigation of ( {pct:.0} pct ) agianst this attacker."));
        let mut add_atk = 0;
        for j in 0..max_loop {
            // the ATK addition changes nothing (Tuneoffense ignores it)
            let mean = self.tune_mean(att, def, over);
            mitigated = 100.0 - (mean as f32 * 100.0 / max as f32);
            if msg >= 3 {
                self.tm(id, &format!("[#Tune] - Processing... [{j}] [ATK {add_atk}] Average Melee Hit  {mean} | Pct Mitigated {mitigated:.2} "));
            }
            let mut end = false;
            let mut shown = base_pct;
            if (interval > 0 && mitigated <= pct) || (interval < 0 && mitigated >= pct) {
                end = true;
            } else if interval < 0 && mean == min {
                self.tm(id, &format!("[#Tune] [WARNING] Mitigation can not be further decreased due to minium hit value ( {min} ). Minium mitigation ( {mitigated:.0} pct )"));
                shown = mitigated;
                end = true;
            }
            if end {
                self.tm(id, "###################RESULTS###################");
                if ac_override != 0 {
                    self.tm(id, &format!("[#Tune] AC STAT OVERRRIDE. This is the amount of ATK adjustment needed if this defender had ( {ac_override} ) raw AC stat"));
                }
                if att.is_npc {
                    self.tm(id, &format!("[#Tune] Recommended NPC ATK ADJUSTMENT ( {add_atk} ) on ' {} ' so that their hits on average are mitgiated by ( {shown:.0} pct ) verse ' {} '. ", att.name, def.name));
                    self.tm(
                        id,
                        &format!(
                            "[#Tune] SET NPC 'ATK' stat value = [ {} ]",
                            add_atk + att.raw[1]
                        ),
                    );
                } else {
                    self.tm(id, &format!("[#Tune] Recommended CLIENT ATK ADJUSTMENT ( {add_atk} ) on ' {} ' so that their hits on average are mitigated by ( {shown:.0} pct ) verse ' {} '. ", att.name, def.name));
                    let sign = if add_atk >= 0 { "+ " } else { "" };
                    self.tm(id, &format!("[#Tune] MODIFY Client Item ATK or Spell Effect ATK by [{sign}{add_atk} ]"));
                }
                self.tm(id, "###################COMPLETE###################");
                return;
            }
            add_atk += interval;
        }
        self.tm(id, "###################ABORT#######################");
        self.tm(id, &format!("[#Tune] - Error: Unable to find desired result for ( {pct:.0} pct ) - Increase interval ( {interval} ) AND/OR max loop value ( {max_loop} ) and run again."));
        self.tm(id, &format!("[#Tune] - Parse ended at an ATK ADJUSTMENT of ( {add_atk} ) on ' {} ' so that their hits on average are mitigated by ( {mitigated:.0} pct ) verse ' {} '.", att.name, def.name));
        self.tm(id, "###################COMPLETE###################");
    }

    #[allow(clippy::too_many_arguments)]
    fn tune_find_avoidance(
        &mut self,
        id: u16,
        def: &Side,
        att: &Side,
        hit_chance: f32,
        mut interval: i32,
        max_loop: i32,
        accuracy_override: i32,
        msg: i32,
    ) {
        self.tm(id, " ");
        if !self.tune_checks(id, def, att, hit_chance, "Hit Chance") {
            return;
        }
        let over = Over {
            accuracy_override,
            ..Default::default()
        };
        let mut chance = self.tune_hit_chance(att, def, over);
        let acc = self.tune_accuracy(att, def, over);
        for l in [
            "###################START###################".to_string(),
            format!("[#Tune] DEFENDER Name: {}", def.name),
            format!(
                "[#Tune] DEFENDER Chance to be missed:  {} pct",
                rnd(100.0 - chance.round())
            ),
            format!("[#Tune] DEFENDER Avoidance: {} ", self.tune_avoidance(def)),
            format!("[#Tune] ATTACKER Name: {}", att.name),
            format!("[#Tune] ATTACKER Chance to hit:  {} pct", rnd(chance)),
            format!("[#Tune] ATTACKER Accuracy: {acc} "),
            "##########################################".to_string(),
            format!("[#Tune] Begin Parse [Interval {interval} Max Loop Iterations {max_loop}]"),
        ] {
            self.tm(id, &l);
        }
        let base = chance;
        if chance < hit_chance {
            interval = -interval;
            self.tm(id, &format!("[#Tune] NOTE: Defenders 'AVOIDANCE' must be LOWERED due to defenders ( {chance:.0} pct ) chance to be hit being less than the desired ( {hit_chance:.0} pct )"));
        }
        self.tm(id, &format!("[#Tune] - Processing... Find Avoidance needed on defender for a ( {hit_chance:.0} pct ) hit chance from attacker. Base attacker hit chance ( {base:.0} pct ). "));
        let mut add = 0;
        for j in 0..max_loop {
            // the avoidance addition changes nothing (Tunecompute_defense ignores it)
            chance = self.tune_hit_chance(att, def, over);
            if msg >= 3 {
                self.tm(
                    id,
                    &format!(
                        "[#Tune] - Processing... [{j}] AVOIDANCE {add} | Hit Chance {chance:.2} "
                    ),
                );
            }
            if (interval > 0 && chance <= hit_chance) || (interval < 0 && chance >= hit_chance) {
                self.tm(id, "###################RESULTS###################");
                if accuracy_override != 0 {
                    self.tm(id, &format!("[#Tune] ACCURACY STAT OVERRRIDE. This is the amount of AVOIDANCE adjustment needed if this attacker had ( {accuracy_override} ) raw ACCURACY stat"));
                }
                if def.is_npc {
                    self.tm(id, &format!("[#Tune] Recommended NPC AVOIDANCE ADJUSTMENT of ( {add} ) on ' {} ' will result in ' {} ' having a ( {hit_chance:.0} pct) hit chance.", def.name, att.name));
                    self.tm(
                        id,
                        &format!(
                            "[#Tune] SET NPC 'AVOIDANCE' stat value = [ {} ]",
                            add + def.raw[3]
                        ),
                    );
                } else {
                    self.tm(id, &format!("[#Tune] Recommended CLIENT AVOIDANCE ADJUSTMENT of ( {add} ) on ' {} ' will result in ' {} ' having a ( {hit_chance:.0} pct) hit chance.", def.name, att.name));
                    let final_avoid = self.tune_avoidance(def);
                    let evasion =
                        tune_evasion_bonus(final_avoid as i32, self.tune_avoidance(def) as i32);
                    if add >= 0 {
                        self.tm(id, &format!("[#Tune] OPTION1: MODIFY Client Heroic AGI or Avoidance Mod2 stat by [+ {add} ]"));
                        self.tm(id, &format!("[#Tune] OPTION2: Give CLIENT an evasion bonus using SPA 172 Evasion SpellEffect::AvoidMeleeChance from (spells/items/aa) of [+ {evasion} pct ]"));
                    } else {
                        self.tm(id, &format!("[#Tune] OPTION1: MODIFY Client Heroic AGI or Avoidance Mod2 stat by [ {add} ]"));
                        self.tm(id, &format!("[#Tune] OPTION2: Give CLIENT an evasion bonus using SPA 172 Evasion SpellEffect::AvoidMeleeChance from (spells/items/aa) of [ {evasion} pct ]"));
                    }
                }
                self.tm(id, "###################COMPLETE###################");
                return;
            }
            add += interval;
        }
        self.tm(id, "###################ABORT#######################");
        self.tm(id, &format!("[#Tune] Error: Unable to find desired result for ( {hit_chance:.0} pct) - Increase interval ({interval}) AND/OR max loop value ({max_loop}) and run again."));
        // kept C++ quirk: the name and the percent are swapped in this line
        self.tm(id, &format!("[#Tune] Parse ended at AVOIDANCE ADJUSTMENT ( {add} ) on ' {} ' will result in ' {hit_chance:.0} ' having a ( {} pct) hit chance.", def.name, att.name));
        self.tm(id, "###################COMPLETE###################");
    }

    #[allow(clippy::too_many_arguments)]
    fn tune_find_accuracy(
        &mut self,
        id: u16,
        def: &Side,
        att: &Side,
        hit_chance: f32,
        mut interval: i32,
        max_loop: i32,
        avoidance_override: i32,
        msg: i32,
    ) {
        self.tm(id, " ");
        if !self.tune_checks(id, def, att, hit_chance, "Hit Chance") {
            return;
        }
        let mut chance = self.tune_hit_chance(att, def, Over::default());
        let acc = self.tune_accuracy(att, def, Over::default());
        for l in [
            "###################START###################".to_string(),
            format!("[#Tune] DEFENDER Name: {}", def.name),
            format!(
                "[#Tune] DEFENDER Chance to be missed:  {} pct",
                rnd(100.0 - chance.round())
            ),
            format!("[#Tune] DEFENDER Avoidance: {} ", self.tune_avoidance(def)),
            format!("[#Tune] ATTACKER Name: {}", att.name),
            format!("[#Tune] ATTACKER Chance to hit:  {} pct", rnd(chance)),
            format!("[#Tune] ATTACKER Accuracy: {acc} "),
            "##########################################".to_string(),
            format!("[#Tune] Begin Parse [Interval {interval} Max Loop Iterations {max_loop}]"),
        ] {
            self.tm(id, &l);
        }
        let base = chance;
        if chance > hit_chance {
            interval = -interval;
            self.tm(id, &format!("[#Tune] NOTE: Attackers 'ACCURACY' must be LOWERED due to attackers ( {chance:.0} pct ) chance to hit being less than the desired ( {hit_chance:.0} pct )"));
        }
        self.tm(id, &format!("[#Tune] - Processing... Find Accuracy needed on attacker for a ( {hit_chance:.0} pct ) hit chance on defender. Base attacker hit chance ( {base:.0} pct ). "));
        let mut add = 0;
        for j in 0..max_loop {
            chance = self.tune_hit_chance(
                att,
                def,
                Over {
                    add_accuracy: add,
                    ..Default::default()
                },
            );
            if msg >= 3 {
                self.tm(
                    id,
                    &format!(
                        "[#Tune] - Processing... [{j}] ACCURACY {add} | Hit Chance {chance:.2} "
                    ),
                );
            }
            if (interval > 0 && chance >= hit_chance) || (interval < 0 && chance <= hit_chance) {
                self.tm(id, "###################RESULTS###################");
                if avoidance_override != 0 {
                    self.tm(id, &format!("[#Tune] AVOIDANCE STAT OVERRRIDE. This is the amount of ACCURACY adjustment needed if this defender had ( {avoidance_override} ) raw AVOIDANCE stat"));
                }
                if att.is_npc {
                    self.tm(id, &format!("[#Tune] Recommended NPC ACCURACY ADJUSTMENT of ( {add} ) on ' {} ' will result in ( {hit_chance:.0} pct ) chance to hit ' {} '.", att.name, def.name));
                    self.tm(
                        id,
                        &format!(
                            "[#Tune] SET NPC 'ACCURACY' stat value = [ {} ]",
                            add + att.raw[2]
                        ),
                    );
                } else {
                    self.tm(id, &format!("[#Tune] Recommended CLIENT ACCURACY ADJUSTMENT of ( {add} ) on  {} ' will result in ( {hit_chance:.0} pct ) chance to hit ' {} '.", att.name, def.name));
                    if add >= 0 {
                        self.tm(id, &format!("[#Tune] MODIFY Client Accuracy Mod2 stat or SPA 216 Melee Accuracy (spells/items/aa) [+ {add} ]"));
                    } else {
                        self.tm(id, &format!("[#Tune] Give Client Accuracy Mod2 stat or SPA 216 Melee Accuracy (spells/items/aa) of [ {add} ]"));
                    }
                }
                self.tm(id, "###################COMPLETE###################");
                return;
            }
            add += interval;
        }
        self.tm(id, "###################ABORT#######################");
        self.tm(id, &format!("[#Tune] Error: Unable to find desired result for ( {hit_chance:.0} pct) - Increase interval ({interval}) AND/OR max loop value ({max_loop}) and run again."));
        self.tm(id, &format!("[#Tune] Parse ended at ACCURACY ADJUSTMENT of ( {add} ) on ' {} ' will result in ( {hit_chance:.0} pct ) chance to hit ' {} '.", att.name, def.name));
        self.tm(id, "###################COMPLETE###################");
    }
}

/// Mob::TuneCalcEvasionBonus
fn tune_evasion_bonus(final_avoidance: i32, base_avoidance: i32) -> i32 {
    let mut bonus = 10;
    let interval = if base_avoidance > final_avoidance {
        -1
    } else {
        1
    };
    for _ in 0..5000 {
        let current = base_avoidance * (100 + bonus) / 100;
        if (interval > 0 && current >= final_avoidance)
            || (interval < 0 && current <= final_avoidance)
        {
            return bonus;
        }
        bonus += interval;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::tune_evasion_bonus;
    use crate::gmcmd_rest::tests::{gm, run};

    #[test]
    fn evasion_bonus_walks_from_ten_percent() {
        assert_eq!(tune_evasion_bonus(1100, 1000), 10);
        assert_eq!(tune_evasion_bonus(1200, 1000), 20);
        assert_eq!(tune_evasion_bonus(900, 1000), -10);
    }

    #[tokio::test]
    async fn help_and_the_argument_checks() {
        let (mut s, a, _b) = gm();
        let r = run(&mut s, a, "#tune").await;
        assert_eq!(r[0], "Syntax: #tune [subcommand].");
        assert_eq!(r.len(), super::HELP.len());
        assert_eq!(
            run(&mut s, a, "#tune stats").await,
            ["[#Tune] - Error no target selected. [#Tune help]"]
        );
    }

    #[tokio::test]
    async fn stats_and_find_ac_run_the_simulation() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        let (mut s, a, _b) = gm();
        let mut t = NpcType {
            npc_id: 9,
            name: "a_orc".into(),
            level: 20,
            max_hp: 500,
            current_hp: 500,
            ..NpcType::default()
        };
        t.combat.min_damage = 10;
        t.combat.max_damage = 60;
        t.combat.ac = 200;
        let n = s.add_npc(Npc::new(std::sync::Arc::new(t), 0, [0.0; 4], None));
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(n);
        // the NPC attacks the GM (D: the GM is the defender)
        let r = run(&mut s, a, "#tune stats D").await;
        assert_eq!(r[0], "#STATS#############START######################");
        assert!(
            r.iter().any(|l| l.starts_with("[#Tune] Max Damage ")),
            "{r:?}"
        );
        assert!(
            r.iter().any(|l| l == "[#Tune] NPC STAT AC: 200 ")
                || r.iter().any(|l| l.starts_with("[#Tune] NPC STAT ATK")),
            "{r:?}"
        );
        assert_eq!(
            r.last().unwrap(),
            "#STATS#############COMPLETE###################"
        );
        // a mitigation target the AC search can reach
        let r = run(&mut s, a, "#tune FindAC D 90 50 200").await;
        assert!(
            r.iter()
                .any(|l| l == "###################RESULTS###################")
                || r.iter()
                    .any(|l| l == "###################ABORT#######################"),
            "{r:?}"
        );
        assert_eq!(
            run(&mut s, a, "#tune FindAC D").await[0],
            "#Tune - Error must enter the desired percent mitigation on defender."
        );
        assert_eq!(
            run(&mut s, a, "#tune FindAC X 50").await[0],
            "#Tune - Error no category selcted. [#Tune help]"
        );
        assert_eq!(
            run(&mut s, a, "#tune nonsense").await,
            ["#Tune - Error no command [#Tune help]"]
        );
    }
}
