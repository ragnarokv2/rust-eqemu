//! #show npc_type and the full NPC form of #show stats / #show npc_stats (`Mob::ShowStats` of a NPC,
//! zone/mob.cpp, upstream 1d9cb5c; the print order and formats are the C++ ones).
//! Not ported (the line prints the C++ default): hp/mana regen of a NPC (`Regen: 0`), the charmed stats
//! block (skipped), heal/spell scale (1), proximity (skipped), quest globals (Disabled), the ammo model
//! name (IT10), charisma and stamina of a NPC (0), the NPC's own pet.
//! Kept C++ quirk: the `Spawn | Raid` line passes a third argument that fmt ignores.

use std::sync::Arc;

use crate::Server;
use crate::gm_names::{BODY_TYPE_NAMES, SKILL_NAMES};
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;
use crate::npc::Npc;

fn yn(b: bool) -> &'static str {
    if b { "Yes" } else { "No" }
}

fn skill_name(s: usize) -> &'static str {
    SKILL_NAMES
        .iter()
        .find(|(k, _)| usize::from(*k) == s)
        .map_or("", |(_, n)| *n)
}

impl Server {
    pub(crate) async fn run_sub_rest26(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "ShowNPCType" => self.show_npc_type(id, sep).await,
            "ShowAggro" => self.show_aggro(id, sep),
            "ShowZoneGlobalLoot" => self.show_zone_global_loot(id),
            "ShowNPCGlobalLoot" => self.show_npc_global_loot(id),
            _ => return false,
        }
        true
    }

    async fn show_npc_type(&mut self, id: u16, sep: &Sep) {
        if !sep.is_number(2) {
            self.gm_msg(id, "Usage: #show npc_type [NPC ID]");
            return;
        }
        let npc_id = to_int(&sep.a(2)) as u32;
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let Some(z) = self.zone.as_mut() else { return };
        let mut table = std::mem::take(&mut z.spawns.npctable);
        let t = self
            .db
            .load_npc_types_data(&mut table, npc_id, None, disable_last)
            .await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.npctable = table;
        }
        let Some(t) = t else {
            self.gm_msg(id, &format!("NPC ID {npc_id} was not found."));
            return;
        };
        let pos = self.gm_position(Tgt::Client(id));
        let npc = Npc::new(Arc::clone(&t), 0, pos, None);
        for l in self.npc_stats_lines(&npc, 0) {
            self.gm_msg(id, &l);
        }
    }

    /// NPC::ShowStats for a spawned NPC
    pub(crate) fn npc_show_stats(&mut self, id: u16, nid: u16) {
        let Some(n) = self.entity.npcs.get(&nid) else {
            return;
        };
        let lines = self.npc_stats_lines(n, nid);
        for l in lines {
            self.gm_msg(id, &l);
        }
    }

    fn npc_stats_lines(&self, n: &Npc, nid: u16) -> Vec<String> {
        let t = &n.npc_type;
        let c = &t.combat;
        let mut o: Vec<String> = Vec::new();
        let name = eq_db_repos::latin1_decode(&crate::chat::clean_mob_name(&n.name));
        let last = eq_db_repos::latin1_decode(&n.lastname);
        if c.faction != 0 {
            let faction = self.combat_data.primary_faction(c.faction);
            let fname = self
                .combat_data
                .faction_names
                .get(&faction)
                .cloned()
                .unwrap_or_default();
            o.push(format!("Faction: {fname} ({faction})"));
        }
        if t.adventure_template != 0 {
            o.push(format!("Adventure Template: {}", t.adventure_template));
        }
        let bt = BODY_TYPE_NAMES
            .iter()
            .find(|(k, _)| *k == u32::from(n.bodytype))
            .map_or("", |(_, s)| *s);
        let bts = if bt.is_empty() {
            n.bodytype.to_string()
        } else {
            format!("{bt} ({})", n.bodytype)
        };
        o.push(format!("Body | Size: {:.2} Type: {bts}", n.size));
        o.push(format!(
            "Features | Face: {} Eye One: {} Eye Two: {}",
            t.luclinface, t.eyecolor1, t.eyecolor2
        ));
        o.push(format!(
            "Features | Hair: {} Hair Color: {}",
            t.hairstyle, t.haircolor
        ));
        o.push(format!(
            "Features | Beard: {} Beard Color: {}",
            t.beard, t.beardcolor
        ));
        if n.race == 522 {
            o.push(format!(
                "Drakkin Features | Heritage: {} Tattoo: {} Details: {}",
                t.drakkin_heritage, t.drakkin_tattoo, t.drakkin_details
            ));
        }
        o.push(format!(
            "Textures | Armor: {} Helmet: {}",
            n.texture, n.helmtexture
        ));
        if n.armtexture != 0 || n.bracertexture != 0 || n.handtexture != 0 {
            o.push(format!(
                "Textures | Arms: {} Bracers: {} Hands: {}",
                n.armtexture, n.bracertexture, n.handtexture
            ));
        }
        if n.feettexture != 0 || n.legtexture != 0 {
            o.push(format!(
                "Textures | Legs: {} Feet: {}",
                n.legtexture, n.feettexture
            ));
        }
        if n.herosforgemodel != 0 {
            o.push(format!("Hero's Forge: {}", n.herosforgemodel));
        }
        if let Some(p) = &n.pet {
            let (oname, otype) = self.entity.clients.get(&p.owner).map_or_else(
                || (String::new(), "Other"),
                |c| (eq_db_repos::latin1_decode(&c.name), "Client"),
            );
            o.push(format!("Owner | Name: {oname} ({}) Type: {otype}", p.owner));
        }
        if t.merchanttype != 0 {
            o.push(format!(
                "Merchant | ID: {} Currency Type: {}",
                t.merchanttype, t.alt_currency_type
            ));
        }
        if n.spell_ai.is_some() || !n.spell_effects.is_empty() || t.npc_spells_id != 0 {
            o.push(format!(
                "Spells | ID: {} Effects ID: {}",
                t.npc_spells_id, t.npc_spells_effects_id
            ));
        }
        let pct = |a: i64, b: i64| a as f32 * 100.0 / b.max(1) as f32;
        o.push(format!(
            "Health: {}/{} ({:.2}%) Regen: 0",
            n.current_hp,
            n.max_hp,
            pct(n.current_hp, n.max_hp)
        ));
        if n.max_mana > 0 {
            o.push(format!(
                "Mana: {}/{} ({:.2}%) Regen: {}",
                n.mana,
                n.max_mana,
                pct(n.mana, n.max_mana),
                c.mana_regen
            ));
        }
        o.push(format!(
            "Damage | Min: {} Max: {}",
            c.min_damage, c.max_damage
        ));
        let m = crate::combat::npc_mob(n, &self.combat_data, &self.rules);
        let (f, r) = (self.rules.f(), &self.rules.formula);
        o.push(format!(
            "Attack | Count: {} Delay: {}",
            c.attack_count, c.attack_delay
        ));
        o.push(format!(
            "Weapon Textures | Primary: {} Secondary: {} Ammo: IT10",
            n.d_melee_texture1, n.d_melee_texture2
        ));
        o.push(format!(
            "Weapon Types | Primary: {} ({}) Secondary: {} ({})",
            skill_name(c.skill),
            c.skill,
            skill_name(c.secondary_skill),
            c.secondary_skill
        ));
        o.push(format!("Weapon Types | Ranged: {} ({})", skill_name(7), 7));
        o.push(format!(
            "Combat Stats | Accuracy: {} Armor Class: {} Attack: {}",
            c.accuracy, c.ac, c.atk
        ));
        o.push(format!(
            "Combat Stats | Avoidance: {} Slow Mitigation: {}",
            c.avoidance, c.slow_mitigation
        ));
        // skill 28 = hand to hand
        o.push(format!(
            "Combat Stats | To Hit: {} Total To Hit: {}",
            f.compute_tohit(&m, r, 28),
            f.total_to_hit(&m, r, 28, 0)
        ));
        o.push(format!(
            "Combat Stats | Defense: {} Total Defense: {}",
            f.compute_defense(&m, r),
            f.total_defense(&m, r)
        ));
        o.push(format!(
            "Combat Stats | Offense: {} Mitigation Armor Class: {}",
            f.offense(&m, r, 28),
            m.mitigation_ac
        ));
        o.push(format!("Combat Stats | Haste: {}", f.haste(&m, r, None)));
        o.push(format!(
            "Stats | Agility: {} Charisma: {} Dexterity: {} Intelligence: {}",
            c.agility, 0, c.dexterity, c.intelligence
        ));
        o.push(format!(
            "Stats | Stamina: {} Strength: {} Wisdom: {}",
            0, c.strength, c.wisdom
        ));
        let rs = c.resists;
        o.push(format!(
            "Resists | Cold: {} Disease: {} Fire: {} Magic: {}",
            rs[2], rs[4], rs[1], rs[0]
        ));
        o.push(format!(
            "Resists | Poison: {} Corruption: {} Physical: {}",
            rs[3], rs[5], rs[6]
        ));
        o.push("Scaling | Heal: 1 Spell: 1".to_string());
        o.push(format!(
            "Can See | Invisible: {} Invisible vs. Undead: {}",
            yn(t.see_invis != 0),
            yn(t.see_invis_undead != 0)
        ));
        o.push(format!(
            "Can See | Hide: {} Improved Hide: {}",
            yn(t.see_hide != 0),
            yn(t.see_improved_hide != 0)
        ));
        o.push(format!(
            "Radius | Aggro: {} Assist: {}",
            n.aggro_range(),
            n.assist_range()
        ));
        if t.emoteid != 0 {
            o.push(format!("Emote: {}", t.emoteid));
        }
        o.push(format!(
            "Speed | Run: {} Walk: {}",
            n.base_runspeed, n.base_walkspeed
        ));
        o.push(format!(
            "Position | {}, {}, {}, {}",
            n.position[0], n.position[1], n.position[2], n.position[3]
        ));
        o.push(format!("Experience Modifier: {}", c.kill_exp_mod));
        o.push("Quest Globals: Disabled".to_string());
        if n.wp.grid != 0 || n.spawn_group_id != 0 || n.spawn2_id != 0 {
            o.push(format!(
                "Spawn | Group: {} Point: {} Grid: {}",
                n.spawn_group_id, n.spawn2_id, n.wp.grid
            ));
        }
        o.push(format!(
            "Spawn | Raid: {} Rare: {}",
            yn(t.raid_target),
            yn(t.rare_spawn)
        ));
        o.push(format!(
            "Spawn | Skip Global Loot: {} Ignore Despawn: {}",
            yn(t.skip_global_loot),
            yn(n.ignore_despawn)
        ));
        o.push(format!(
            "Spawn | Findable: {} Trackable: {} Underwater: {}",
            yn(n.findable),
            yn(t.trackable),
            yn(t.underwater)
        ));
        o.push(format!(
            "Spawn | Stuck Behavior: {} Fly Mode: {}",
            t.stuck_behavior, n.flymode
        ));
        o.push(format!(
            "Spawn | Aggro NPCs: {} Always Aggro: {}",
            yn(n.npc_aggro),
            yn(c.always_aggro)
        ));
        let gender = match n.gender {
            0 => "Male",
            1 => "Female",
            2 => "Neuter",
            _ => "Unknown",
        };
        o.push(format!(
            "Race: {} ({}) Class: {} ({}) Gender: {gender} ({})",
            crate::names::race_name(n.race),
            n.race,
            crate::names::class_name(n.class_),
            n.class_,
            n.gender
        ));
        let ln = if last.is_empty() {
            String::new()
        } else {
            format!(" ({last})")
        };
        o.push(format!(
            "NPC | ID: {} Entity ID: {nid} Name: {name}{ln} Level: {}",
            t.npc_id, n.level
        ));
        o
    }
}

fn faction_value_name(v: i32) -> &'static str {
    match v {
        1 => "Ally",
        2 => "Warmly",
        3 => "Kindly",
        4 => "Amiably",
        5 => "Indifferently",
        6 => "Apprehensively",
        7 => "Dubiously",
        8 => "Threateningly",
        9 => "Scowls",
        _ => "Unknown",
    }
}

impl Server {
    fn npc_desc(&self, nid: u16) -> String {
        let n = self.entity.npcs.get(&nid).map_or_else(String::new, |n| {
            eq_db_repos::latin1_decode(&crate::chat::clean_mob_name(&n.name))
        });
        format!("{n} ({nid})")
    }

    fn mob_desc(&self, t: u16) -> String {
        if self.entity.npcs.contains_key(&t) {
            return self.npc_desc(t);
        }
        let n = self
            .entity
            .clients
            .get(&t)
            .map_or_else(String::new, |c| eq_db_repos::latin1_decode(&c.name));
        format!("{n} ({t})")
    }

    /// #show aggro [Distance] [-v]: EntityList::DescribeAggro (zone/aggro.cpp). Only NPCs are scanned, like the C++.
    /// Not ported: the verbose per-faction standing line of the scanned NPC (its faction list is not kept; the
    /// "for which I do not have an entry" line prints), the owner-is-victim line.
    pub(crate) fn show_aggro(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(
                id,
                "Usage: #show aggro [Distance] [-v] (-v is verbose Faction Information)",
            );
            return;
        }
        let Some(Tgt::Npc(from)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let d = sep.a(2).parse::<f32>().unwrap_or(0.0);
        let verbose = sep.a(3).eq_ignore_ascii_case("-v");
        let mut out: Vec<String> = Vec::new();
        out.push(format!("Describing aggro for {}.", self.npc_desc(from)));
        let Some(n) = self.entity.npcs.get(&from) else {
            return;
        };
        let engaged = n.is_engaged();
        let will_aggro_npcs = n.npc_aggro;
        if engaged {
            let top = n.combat.hate.target();
            out.push(format!(
                "I am currently engaged with {}.",
                top.map_or_else(|| "nothing".to_string(), |t| self.mob_desc(t))
            ));
        }
        if verbose {
            let fid = self.primary_faction_of(from);
            let fname = if fid > 0 {
                self.combat_data
                    .faction_names
                    .get(&fid)
                    .cloned()
                    .unwrap_or_default()
            } else if fid == 0 {
                "None".to_string()
            } else {
                format!("Special Faction {fid}")
            };
            out.push(format!(
                "{} is on Faction {fname} ({fid}).",
                self.npc_desc(from)
            ));
        }
        let pos = n.position;
        let mut ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
        ids.sort_unstable();
        for v in ids {
            if v == from {
                continue;
            }
            let Some(m) = self.entity.npcs.get(&v) else {
                continue;
            };
            let d2 = (m.position[0] - pos[0]).powi(2)
                + (m.position[1] - pos[1]).powi(2)
                + (m.position[2] - pos[2]).powi(2);
            if d2 > d * d {
                continue;
            }
            if engaged {
                let hate = self
                    .entity
                    .npcs
                    .get(&from)
                    .map_or(0, |n| n.combat.hate.hate_of(v));
                out.push(format!(
                    "{} is {}on my hate list{}.",
                    self.npc_desc(v),
                    if hate == 0 { "not " } else { "" },
                    if hate == 0 {
                        String::new()
                    } else {
                        format!(" with a hate amount of {hate}.")
                    }
                ));
            } else if !will_aggro_npcs {
                out.push(format!(
                    "{} is an NPC and I cannot aggro NPCs.",
                    self.npc_desc(v)
                ));
            } else {
                self.npc_describe_aggro(from, v, verbose, &mut out);
            }
        }
        for l in out {
            self.gm_msg(id, &l);
        }
    }

    /// NPC::DescribeAggro(to_who, mob, verbose) with the victim a NPC
    fn npc_describe_aggro(&self, from: u16, v: u16, verbose: bool, out: &mut Vec<String>) {
        let (Some(n), Some(m)) = (self.entity.npcs.get(&from), self.entity.npcs.get(&v)) else {
            return;
        };
        let desc = self.npc_desc(v);
        let range = n.aggro_range();
        let ax = (m.position[0] - n.position[0]).abs();
        let ay = (m.position[1] - n.position[1]).abs();
        let az = (m.position[2] - n.position[2]).abs();
        if ax > range || ay > range || az > range {
            out.push(format!(
                "{desc} is out of range. X Range: {ax} Y Range: {ay} Z Range: {az} Aggro Range: {range}"
            ));
            return;
        }
        if self.is_invisible_to(v, from) {
            out.push(format!("{desc} is invisible to me."));
            return;
        }
        let d2 = ax * ax + ay * ay + az * az;
        let r2 = range * range;
        if d2 > r2 {
            out.push(format!(
                "{desc} is out of range. Distance: {d2:.2} Aggro Range: {r2:.2}"
            ));
            return;
        }
        let con = self
            .rules
            .f()
            .level_con(&self.rules.formula, m.level, n.level);
        let gray = con == eq_formulas::exp::con::GRAY;
        let always = n.npc_type.combat.always_aggro;
        let red = if self.rules.b("Aggro:UseLevelAggro") {
            i32::from(n.level) < self.rules.i("Aggro:MinAggroLevel")
                && gray
                && n.bodytype != 3
                && !always
        } else {
            n.npc_type.combat.intelligence > self.rules.i("Aggro:IntAggroThreshold")
                && gray
                && !always
        };
        if red {
            out.push(format!("{desc} considers Red to me."));
            return;
        }
        if verbose {
            let mf = self.primary_faction_of(v);
            if mf == 0 {
                out.push(format!("{desc} has no primary Faction."));
            } else if mf < 0 {
                out.push(format!("{desc} is on special Faction {mf}."));
            } else {
                let fname = self
                    .combat_data
                    .faction_names
                    .get(&mf)
                    .cloned()
                    .unwrap_or_default();
                out.push(format!(
                    "{desc} is on Faction {fname} ({mf}), for which I do not have an entry."
                ));
            }
        }
        let fv = self.reverse_faction_con(v, from);
        let mf = self.primary_faction_of(v);
        let nf = self.primary_faction_of(from);
        if !(fv == 8 || fv == 9 || (mf != nf && mf == -4 && n.pet.is_none())) {
            out.push(format!(
                "{desc} does not have low enough faction, their Faction Level is {} ({fv}).",
                faction_value_name(fv)
            ));
            return;
        }
        if !self.npc_los_to(n, crate::combat::Body::from(m)) {
            out.push(format!("{desc} is out of sight."));
        }
        out.push(format!(
            "{desc} meets all conditions, I should be attacking them."
        ));
    }
}

impl Server {
    pub(crate) async fn run_command_rest26(&mut self, id: u16, func: &str, _sep: &Sep) -> bool {
        match func {
            "command_randomfeatures" => self.cmd_randomfeatures(id),
            // Object::HandleAugmentation of the open tradeskill object (the world object sealer) is not ported:
            // with no object open the C++ does nothing either
            "command_augmentitem" => {}
            _ => {
                return false;
            }
        }
        true
    }

    fn cmd_randomfeatures(&mut self, id: u16) {
        let Some(t) = self.gm_target(id) else {
            self.gm_msg(id, "You must have a target to use this command.");
            return;
        };
        let t = t.id();
        let desc = if t == id {
            "You".to_string()
        } else {
            self.mob_desc(t)
        };
        if self.randomize_features(t) {
            let m = format!(
                "{desc} {} had {} features randomized.",
                if t == id { "have" } else { "had" },
                if t == id { "your" } else { "their" }
            );
            self.gm_msg(id, &m);
        } else {
            let race = self
                .entity
                .npcs
                .get(&t)
                .map(|n| n.race)
                .or_else(|| self.entity.clients.get(&t).map(|c| c.race))
                .unwrap_or(0);
            let m = format!(
                "{desc} {} not a player race, {} race is {} ({race}).",
                if t == id { "are" } else { "is" },
                if t == id { "your" } else { "their" },
                crate::names::race_name(race)
            );
            self.gm_msg(id, &m);
        }
    }

    /// Mob::RandomizeFeatures(send_illusion = true, set_variables = true): the per race ranges and the order of
    /// the random draws are the C++ ones (the mob keeps the new look through the illusion packet).
    pub(crate) fn randomize_features(&mut self, t: u16) -> bool {
        let (race, gender) = if let Some(n) = self.entity.npcs.get(&t) {
            (n.race, n.gender)
        } else if let Some(c) = self.entity.clients.get(&t) {
            (c.race, c.gender)
        } else {
            return false;
        };
        if !crate::npc::is_player_race(race) {
            return false;
        }
        let Some(z) = self.zone.as_mut() else {
            return false;
        };
        let rng = z.spawns.random.as_mut();
        let mut r = |lo: i32, hi: i32| rng.int(lo, hi);
        let max = u8::MAX;
        let male = gender == 0;
        let female = gender == 1;
        let mut eye1 = r(0, 9) as u8;
        let mut eye2 = r(0, 9) as u8;
        let mut face = r(0, 7) as u8;
        let (mut hc, mut bc, mut hs, mut beard) = (max, max, max, max);
        let (mut heritage, mut tattoo, mut details) = (u32::MAX, u32::MAX, u32::MAX);
        // the common "hair colour, then beard colour follows it, hair style, beard" shape of a male
        match race {
            1 | 2 | 11 | 12 | 8 => {
                // Human, Barbarian, Halfling, Gnome, Dwarf
                hc = r(0, if race == 12 { 24 } else { 19 }) as u8;
                if race == 2 {
                    face = r(0, 87) as u8;
                }
                if race == 8 {
                    bc = hc;
                }
                if male {
                    if race != 8 {
                        bc = hc;
                    }
                    hs = r(0, 3) as u8;
                    beard = r(0, 5) as u8;
                } else if female {
                    hs = r(0, 2) as u8;
                    if race == 8 {
                        face = r(0, 17) as u8;
                    }
                }
            }
            3 => {
                // Erudite
                if male {
                    bc = r(0, 19) as u8;
                    beard = r(0, 5) as u8;
                    face = r(0, 57) as u8;
                } else if female {
                    face = r(0, 87) as u8;
                }
            }
            4 => {
                // Wood Elf
                hc = r(0, 19) as u8;
                if male {
                    hs = r(0, 3) as u8;
                } else if female {
                    hs = r(0, 2) as u8;
                }
            }
            5..=7 => {
                // High Elf (0-14), Dark Elf (13-18), Half Elf (0-19)
                hc = match race {
                    5 => r(0, 14),
                    6 => r(13, 18),
                    _ => r(0, 19),
                } as u8;
                if male {
                    hs = r(0, 3) as u8;
                    face = r(0, 37) as u8;
                    bc = hc;
                } else if female {
                    hs = r(0, 2) as u8;
                }
            }
            9 => {
                // Troll
                eye1 = r(0, 10) as u8;
                eye2 = r(0, 10) as u8;
                if female {
                    hs = r(0, 3) as u8;
                    hc = r(0, 23) as u8;
                }
            }
            10 => {
                // Ogre
                if female {
                    hs = r(0, 3) as u8;
                    hc = r(0, 23) as u8;
                }
            }
            128 | 130 => face = r(0, 7) as u8,
            330 => face = r(0, 9) as u8,
            522 => {
                hc = r(0, 3) as u8;
                bc = hc;
                eye1 = r(0, 11) as u8;
                eye2 = r(0, 11) as u8;
                face = r(0, 6) as u8;
                heritage = r(0, 6) as u32;
                tattoo = r(0, 7) as u32;
                details = r(0, 7) as u32;
                if male {
                    beard = r(0, 12) as u8;
                    hs = r(0, 8) as u8;
                } else if female {
                    beard = r(0, 3) as u8;
                    hs = r(0, 7) as u8;
                }
            }
            _ => {}
        }
        self.send_illusion(
            t,
            &crate::illusion::Appearance {
                beard,
                beard_color: bc,
                drakkin_details: details,
                drakkin_heritage: heritage,
                drakkin_tattoo: tattoo,
                eye_color_one: eye1,
                eye_color_two: eye2,
                face,
                gender_id: gender,
                hair: hs,
                hair_color: hc,
                race_id: race,
                ..Default::default()
            },
        );
        true
    }
}

impl Server {
    /// #show zone_global_loot: GlobalLootManager::ShowZoneGlobalLoot
    pub(crate) fn show_zone_global_loot(&mut self, id: u16) {
        let Some(z) = self.zone.as_ref() else { return };
        let mut rows = vec![vec![
            "ID".to_string(),
            "Table Name".to_string(),
            "Loottable ID".to_string(),
        ]];
        for e in &z.spawns.global_loot {
            rows.push(vec![
                e.id.to_string(),
                e.description.clone(),
                e.loottable_id.to_string(),
            ]);
        }
        let zone_id = z.zone_id;
        let long = self.store.zone_long_name(zone_id).unwrap_or("").to_string();
        self.send_popup(
            id,
            &format!("Global Loot for {long} ({zone_id})"),
            &Self::table(&rows),
        );
    }

    /// #show npc_global_loot: GlobalLootManager::ShowNPCGlobalLoot
    pub(crate) fn show_npc_global_loot(&mut self, id: u16) {
        let Some(Tgt::Npc(t)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let Some(n) = self.entity.npcs.get(&t) else {
            return;
        };
        let mob = crate::loot::GlobalLootMob {
            level: n.level,
            raid: n.npc_type.raid_target,
            rare: n.npc_type.rare_spawn,
            race: n.race,
            class: n.class_,
            body_type: n.npc_type.bodytype,
            hotzone: self.zone.as_ref().is_some_and(|z| z.is_hotzone),
        };
        let mut rows = vec![vec![
            "ID".to_string(),
            "Table Name".to_string(),
            "Loottable ID".to_string(),
        ]];
        if let Some(z) = self.zone.as_ref() {
            for e in z.spawns.global_loot.iter().filter(|e| e.passes(&mob)) {
                rows.push(vec![
                    e.id.to_string(),
                    e.description.clone(),
                    e.loottable_id.to_string(),
                ]);
            }
        }
        let title = format!("Global Loot for {}", self.npc_desc(t));
        self.send_popup(id, &title, &Self::table(&rows));
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn npc(race: u16) -> Npc {
        Npc::new(
            std::sync::Arc::new(NpcType {
                npc_id: 77,
                name: "a_bat".into(),
                level: 5,
                race,
                max_hp: 100,
                current_hp: 100,
                ..NpcType::default()
            }),
            0,
            [1.0, 2.0, 3.0, 4.0],
            None,
        )
    }

    #[tokio::test]
    async fn npc_stats_print_in_the_cpp_order() {
        let (mut s, a, _b) = gm();
        assert_eq!(
            run(&mut s, a, "#show npc_stats").await,
            ["You must target an NPC to use this command."]
        );
        let n = s.add_npc(npc(1));
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(n);
        let r = run(&mut s, a, "#show npc_stats").await;
        assert!(r[0].starts_with("Body | Size:"), "{r:?}");
        assert!(r.iter().any(|l| l.starts_with("Health: 100/100 (100.00%)")));
        assert_eq!(
            r.last().unwrap(),
            &format!("NPC | ID: 77 Entity ID: {n} Name: a bat Level: 5")
        );
        assert_eq!(
            run(&mut s, a, "#show npc_type").await,
            ["Usage: #show npc_type [NPC ID]"]
        );
    }

    #[tokio::test]
    async fn aggro_and_random_features() {
        let (mut s, a, _b) = gm();
        assert_eq!(
            run(&mut s, a, "#show aggro").await,
            ["Usage: #show aggro [Distance] [-v] (-v is verbose Faction Information)"]
        );
        assert_eq!(
            run(&mut s, a, "#show aggro 50").await,
            ["You must target an NPC to use this command."]
        );
        assert_eq!(
            run(&mut s, a, "#randomfeatures").await,
            ["You must have a target to use this command."]
        );
        let n = s.add_npc(npc(1));
        let m = s.add_npc(npc(1));
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(n);
        let r = run(&mut s, a, "#show aggro 50").await;
        assert!(r[0].starts_with("Describing aggro for a bat"), "{r:?}");
        assert!(
            r[1].ends_with("is an NPC and I cannot aggro NPCs."),
            "{r:?}"
        );
        let r = run(&mut s, a, "#randomfeatures").await;
        assert!(r[0].ends_with("had their features randomized."), "{r:?}");
        let o = s.add_npc(npc(63));
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(o);
        let r = run(&mut s, a, "#randomfeatures").await;
        assert!(
            r[0].contains("is not a player race, their race is"),
            "{r:?}"
        );
        let _ = m;
    }
}
