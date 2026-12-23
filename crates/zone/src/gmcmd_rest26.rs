//! #show npc_type and the full NPC form of #show stats / #show npc_stats (`Mob::ShowStats` of a NPC,
//! zone/mob.cpp, upstream 1d9cb5c; the print order and formats are the C++ ones).
//! Not ported (the line prints the C++ default): the charmed stats
//! block (skipped), proximity (skipped), quest globals (Disabled), the ammo model name (IT10), the NPC's own pet.
//! Kept C++ quirk: the `Spawn | Raid` line passes a third argument that fmt ignores.

use std::sync::Arc;

use crate::Server;
use crate::gm_names::{BODY_TYPE_NAMES, SKILL_NAMES};
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;
use crate::item_instance::ItemInstance;
use crate::npc::Npc;
use crate::npc_types::NpcType;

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
            "ShowZonePoints" => self.show_zone_points(id).await,
            "ShowProximity" => self.show_proximity(id).await,
            "SetName" => self.set_name(id, sep).await,
            "SetChecksum" => self.set_checksum(id).await,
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
        let (t, level_roll) = self.npc_roll_level(Arc::clone(&t));
        let npc = Npc::new(t, 0, pos, level_roll);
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
            "Health: {}/{} ({:.2}%) Regen: {}",
            n.current_hp,
            n.max_hp,
            pct(n.current_hp, n.max_hp),
            c.hp_regen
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
            c.agility, c.charisma, c.dexterity, c.intelligence
        ));
        o.push(format!(
            "Stats | Stamina: {} Strength: {} Wisdom: {}",
            c.stamina, c.strength, c.wisdom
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
        o.push(format!(
            "Scaling | Heal: {} Spell: {}",
            c.heal_scale, c.spell_scale
        ));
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

pub(crate) fn faction_value_name(v: i32) -> &'static str {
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
    pub(crate) fn npc_desc(&self, nid: u16) -> String {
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
    /// Not ported: the owner-is-victim line.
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
                let entry = self
                    .combat_data
                    .npc_faction_entries
                    .get(&n.npc_type.combat.faction)
                    .and_then(|l| l.iter().find(|e| e.faction_id as i32 == mf));
                out.push(match entry {
                    Some(e) => format!(
                        "{desc} has {} standing with Faction {fname} ({}) with their Faction Level of {}",
                        match e.npc_value.cmp(&0) {
                            std::cmp::Ordering::Equal => "neutral",
                            std::cmp::Ordering::Greater => "positive",
                            std::cmp::Ordering::Less => "negative",
                        },
                        e.faction_id,
                        e.npc_value
                    ),
                    None => format!(
                        "{desc} is on Faction {fname} ({mf}), for which I do not have an entry."
                    ),
                });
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
    pub(crate) async fn run_command_rest26(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_randomfeatures" => self.cmd_randomfeatures(id),
            "command_augmentitem" => self.cmd_augmentitem(id).await,
            "command_scale" => self.cmd_scale(id, sep).await,
            "command_tune" => self.cmd_tune(id, sep),
            "command_door" => self.cmd_door(id, sep).await,
            "command_object" => self.cmd_object(id, sep).await,
            "command_devtools" => self.cmd_devtools(id, sep).await,
            "command_profanity" => self.cmd_profanity(id, sep).await,
            "command_lootsim" => self.cmd_lootsim(id, sep).await,
            "command_bugs" => self.cmd_bugs(id, sep).await,
            "command_invsnapshot" => self.cmd_invsnapshot(id, sep).await,
            "command_advnpcspawn" => self.cmd_advnpcspawn(id, sep).await,
            "command_interrogateinv" => self.cmd_interrogateinv(id, sep),
            "command_evolvingitems" => self.cmd_evolvingitems(id, sep),
            "command_copycharacter" => self.cmd_copycharacter(id, sep).await,
            "command_parcels" => self.cmd_parcels(id, sep).await,
            "command_editmassrespawn" => self.cmd_editmassrespawn(id, sep).await,
            "command_spawneditmass" => self.cmd_spawneditmass(id, sep).await,
            "command_npceditmass" => self.cmd_npceditmass(id, sep).await,
            "command_appearanceeffects" => self.cmd_appearanceeffects(id, sep),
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
        let Some(a) = self.roll_features(race, gender) else {
            return false;
        };
        self.send_illusion(t, &a);
        true
    }

    /// The draws of `Mob::RandomizeFeatures` for a mob of `race` and `gender`, without applying them
    /// (`set_variables` and `send_illusion` are the caller's): None for a race that is no player race.
    pub(crate) fn roll_features(
        &mut self,
        race: u16,
        gender: u8,
    ) -> Option<crate::illusion::Appearance> {
        if !crate::npc::is_player_race(race) {
            return None;
        }
        let z = self.zone.as_mut()?;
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
        Some(crate::illusion::Appearance {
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
        })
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

impl Server {
    /// NPC::SpawnNodeNPC / NPC::SpawnZonePointNodeNPC: a level 200 marker NPC that the GM commands drop on
    /// a point (race 127 `Node` with a last name, or race 2254 for a zone point corner).
    pub(crate) fn spawn_node_npc(
        &mut self,
        name: &str,
        last_name: &str,
        pos: [f32; 4],
        zone_point: bool,
    ) -> u16 {
        let t = NpcType {
            name: name.chars().take(59).collect(),
            lastname: last_name.to_string(),
            current_hp: 4_000_000,
            max_hp: 4_000_000,
            race: if zone_point { 2254 } else { 127 },
            gender: if zone_point { 2 } else { 0 },
            class_: 9,
            level: 200,
            texture: 1,
            light: 1,
            size: if zone_point { 5.0 } else { 3.0 },
            runspeed: if zone_point { 0.0 } else { 1.25 },
            d_melee_texture1: u32::from(!zone_point),
            d_melee_texture2: u32::from(!zone_point),
            merchanttype: 1,
            bodytype: 1,
            show_name: true,
            findable: true,
            special_abilities:
                "12,1^13,1^14,1^15,1^16,1^17,1^19,1^22,1^24,1^25,1^28,1^31,1^35,1^39,1^42,1"
                    .to_string(),
            ..NpcType::default()
        };
        let mut npc = Npc::new(Arc::new(t), 0, pos, None);
        npc.flymode = 1;
        self.add_npc(npc)
    }

    /// #show zone_points: the virtual and client side zone points of the zone, with a marker NPC on each corner
    /// (the "Goto" saylinks are plain text `#goto x y z`).
    pub(crate) async fn show_zone_points(&mut self, id: u16) {
        let ids: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| n.race == 127 || n.race == 2254)
            .map(|(i, _)| *i)
            .collect();
        for i in ids {
            self.npc_depop(i, false).await;
        }
        let Some(z) = self.zone.as_ref() else { return };
        let virt = z.virtual_zone_point_list.clone();
        let cs = z.zone_point_list.clone();
        let mut found = 0;
        self.gm_msg(id, "Listing zone points...");
        self.gm_msg(id, "------------------------------------------------");
        for p in &virt {
            let long = self
                .store
                .zone_long_name(p.target_zone_id)
                .unwrap_or("")
                .to_string();
            self.gm_msg(
                id,
                &format!(
                    "Virtual Zone Point [#goto {:.0} {:.0} {:.0}] x [{}] y [{}] z [{}] h [{}] width [{}] height [{}] | To [{long}] ({}) x [{}] y [{}] z [{}] h [{}]",
                    p.x, p.y, p.z, p.x, p.y, p.z, p.heading, p.width, p.height, p.target_zone_id,
                    p.target_x, p.target_y, p.target_z, p.target_heading
                ),
            );
            let name = format!("ZonePoint To [{long}]");
            let hw = p.width as f32 / 2.0;
            for dz in [0.0, p.height as f32] {
                for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, -1.0), (-1.0, 1.0)] {
                    self.spawn_node_npc(
                        &name,
                        "",
                        [p.x + sx * hw, p.y + sy * hw, p.z + dz, p.heading],
                        true,
                    );
                }
            }
            found += 1;
        }
        for p in &cs {
            let long = self
                .store
                .zone_long_name(u32::from(p.target_zone_id))
                .unwrap_or("")
                .to_string();
            self.spawn_node_npc(
                &format!("ZonePoint To [{long}]"),
                "",
                [p.x, p.y, p.z, p.heading],
                true,
            );
            self.gm_msg(
                id,
                &format!(
                    "Client Side Zone Point [#goto {:.0} {:.0} {:.0}] x [{}] y [{}] z [{}] h [{}] number [{}] | To [{long}] ({}) x [{}] y [{}] z [{}] h [{}]",
                    p.x, p.y, p.z, p.x, p.y, p.z, p.heading, p.number, p.target_zone_id,
                    p.target_x, p.target_y, p.target_z, p.target_heading
                ),
            );
            found += 1;
        }
        if found == 0 {
            self.gm_msg(id, "There were no zone points found.");
        }
        self.gm_msg(id, "------------------------------------------------");
    }

    /// #show proximity: clears the old marker NPCs, drops a marker on each corner of the target's proximity box
    /// (`set_proximity` of the quest layer) and draws the box as a path
    pub(crate) async fn show_proximity(&mut self, id: u16) {
        let Some(Tgt::Npc(t)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let ids: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| n.name.windows(9).any(|w| w == b"Proximity"))
            .map(|(i, _)| *i)
            .collect();
        for i in ids {
            self.npc_depop(i, false).await;
        }
        let (Some(p), Some(pos)) = (
            self.quest_prox.npcs.get(&t).copied(),
            self.entity.npcs.get(&t).map(|n| n.position),
        ) else {
            return;
        };
        let (lo, hi) = (p.min, p.max);
        // the C++ order of the markers: (min, min), (min, max), (max, min), (max, max)
        for (x, y) in [
            (lo[0], lo[1]),
            (lo[0], hi[1]),
            (hi[0], lo[1]),
            (hi[0], hi[1]),
        ] {
            self.spawn_node_npc("Proximity", "", [x, y, pos[2], pos[3]], false);
        }
        // the path: (min, min), (min, max), (max, max), (max, min), (min, min)
        let z = pos[2];
        let path = vec![
            [lo[0], lo[1], z],
            [lo[0], hi[1], z],
            [hi[0], hi[1], z],
            [hi[0], lo[1], z],
            [lo[0], lo[1], z],
        ];
        self.send_path_packet(id, path);
    }

    /// #set name: Client::ChangeFirstName(name, gm name). Not ported: SendRename (the world's character list keeps
    /// the old name until the next login).
    pub(crate) async fn set_name(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set name [Name]");
            return;
        }
        let Some(Tgt::Client(t)) = self.gm_target(id) else {
            return;
        };
        let new = sep.a(2);
        let old = self
            .entity
            .clients
            .get(&t)
            .map(|c| eq_db_repos::latin1_decode(&c.name))
            .unwrap_or_default();
        if self.change_first_name(id, t, &new).await {
            self.gm_msg(id, &format!("Successfully renamed {old} to {new}"));
        } else {
            self.gm_msg(
                id,
                &format!(
                    "Unable to rename {old}. Check that the new name '{new}' isn't already taken (Including Pet Names), or isn't invalid"
                ),
            );
        }
    }

    /// Client::ChangeFirstName(name, gm name); `gm` 0 is the one argument overload (no OP_GMNameChange)
    pub(crate) async fn change_first_name(&mut self, gm: u16, t: u16, new: &str) -> bool {
        // Database::CheckNameFilter(name, false): 4 to 15 letters, no letter three times in a row, none of the
        // `name_filter` words inside
        let b = new.as_bytes();
        if b.len() < 4
            || b.len() > 15
            || !b.iter().all(u8::is_ascii_alphabetic)
            || b.windows(3).any(|w| w[0] == w[1] && w[1] == w[2])
        {
            return false;
        }
        let esc = eq_db_repos::escape(new);
        if self.is_name_used(new).await
            || !self
                .db
                .raw(&format!(
                    "SELECT 1 FROM `{}` WHERE `name` = '{esc}' LIMIT 1",
                    self.db.t("character_pet_name")
                ))
                .await
                .is_empty()
            || !self
                .db
                .raw(&format!(
                    "SELECT 1 FROM `{}` WHERE '{}' LIKE CONCAT('%', `name`, '%') AND `name` <> '' LIMIT 1",
                    self.db.t("name_filter"),
                    new.to_lowercase()
                ))
                .await
                .is_empty()
        {
            return false;
        }
        let Some(c) = self.entity.clients.get(&t) else {
            return false;
        };
        let (cid, aid, old) = (c.character_id, c.account_id, c.name.clone());
        if self
            .db
            .raw_ok(&format!(
                // Database::UpdateNameByID
                "UPDATE `{}` SET `name` = '{esc}' WHERE `id` = {cid}",
                self.db.t("character_data")
            ))
            .await
            .is_none()
        {
            return false;
        }
        if let Some(c) = self.entity.clients.get_mut(&t) {
            c.name = new.as_bytes().to_vec();
            crate::pod::strn0cpy(&mut c.pp.name, new.as_bytes());
        }
        Box::pin(self.client_save(t, 0)).await;
        let _ = self
            .db
            .raw_ok(&format!(
                "UPDATE `{}` SET `charname` = '{esc}' WHERE `id` = {aid}",
                self.db.t("account")
            ))
            .await;
        self.client_update_who(t, 0);
        let gm_name = self
            .entity
            .clients
            .get(&gm)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        if gm == 0 {
            return true;
        }
        let mut out = vec![0u8; 196];
        for (at, v) in [(0, &old[..]), (64, &gm_name[..]), (128, new.as_bytes())] {
            let n = v.len().min(63);
            out[at..at + n].copy_from_slice(&v[..n]);
        }
        out[193..196].fill(1);
        self.entity
            .queue_clients(Some(t), false, eq_rof2::ops::OP_GMNameChange, &out);
        true
    }

    /// #set checksum: copies the CRCs of the GM's account into the `variables` and reloads rules and variables
    pub(crate) async fn set_checksum(&mut self, id: u16) {
        let aid = self.entity.clients.get(&id).map_or(0, |c| c.account_id);
        let rows = self
            .db
            .raw(&format!(
                "SELECT `crc_eqgame`, `crc_skillcaps`, `crc_basedata` FROM `{}` WHERE `id` = {aid}",
                self.db.t("account")
            ))
            .await;
        let Some(r) = rows.first() else {
            self.gm_msg(id, "Your account was not found!");
            return;
        };
        for (i, var) in ["crc_eqgame", "crc_skillcaps", "crc_basedata"]
            .iter()
            .enumerate()
        {
            let v = eq_db_repos::latin1_decode(r[i].as_deref().unwrap_or_default());
            if !self.gm_write(id, &format!(
                    "REPLACE INTO `{}` (`varname`, `value`, `information`) VALUES ('{var}', '{}', '')",
                    self.db.t("variables"),
                    eq_db_repos::escape(&v)
                )).await {
                return;
            }
        }
        self.gm_msg(id, "Attempting to reload Rules globally.");
        self.send_reload(crate::hot_reload::kind::RULES, true);
        self.gm_msg(id, "Attempting to reload Variables globally.");
        self.send_reload(30, true);
    }
}

pub(crate) const EXPANSION_NAMES: [&str; 27] = [
    "Classic",
    "The Ruins of Kunark",
    "The Scars of Velious",
    "The Shadows of Luclin",
    "The Planes of Power",
    "The Legacy of Ykesha",
    "Lost Dungeons of Norrath",
    "Gates of Discord",
    "Omens of War",
    "Dragons of Norrath",
    "Depths of Darkhollow",
    "Prophecy of Ro",
    "The Serpent's Spine",
    "The Buried Sea",
    "Secrets of Faydwer",
    "Seeds of Destruction",
    "Underfoot",
    "House of Thule",
    "Veil of Alaris",
    "Rain of Fear",
    "Call of the Forsaken",
    "The Darkened Sea",
    "The Broken Mirror",
    "Empires of Kunark",
    "Ring of Scale",
    "The Burning Lands",
    "Torment of Velious",
];

/// a Saylink::Silent rendered as plain text
fn link(cmd: &str, label: &str) -> String {
    format!("{label} ({cmd})")
}

impl Server {
    /// #devtools [menu|window] [on|off]: the saylinks of the menu are plain text. The menu switch is
    /// Client::SetDevToolsEnabled (kept in the account's `<account>-dev-tools-disabled` data bucket).
    pub(crate) async fn cmd_devtools(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 2 {
            let toggle = crate::gmcmd::to_bool(&sep.a(2));
            let kind = sep.a(1);
            if kind.eq_ignore_ascii_case("menu") {
                self.set_dev_tools_enabled(id, toggle).await;
            } else if kind.eq_ignore_ascii_case("window")
                && let Some(c) = self.entity.clients.get_mut(&id)
            {
                c.display_mob_info_window = toggle;
            }
        }
        self.show_dev_tools_menu(id);
    }

    /// The `<account>-dev-tools-disabled` global data bucket of Client::SetDevToolsEnabled
    fn dev_tools_key(accid: u32) -> String {
        format!("{accid}-dev-tools-disabled")
    }

    /// Client::SetDevToolsEnabled: off writes the account's bucket ("true"), on deletes it
    pub(crate) async fn set_dev_tools_enabled(&mut self, id: u16, on: bool) {
        use eq_quest_lua::{BucketScope, DataCall};
        let Some(accid) = self.entity.clients.get(&id).map(|c| c.account_id) else {
            return;
        };
        let (scope, key) = (BucketScope::default(), Self::dev_tools_key(accid));
        let call = if on {
            DataCall::BucketDelete { scope, key }
        } else {
            DataCall::BucketSet {
                scope,
                key,
                value: "true".into(),
                expires: String::new(),
            }
        };
        crate::data_bucket::run(&self.db, call).await;
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.dev_tools_enabled = on;
        }
    }

    /// The zone entry's DevTools Load Settings: the account's bucket says "true"
    pub(crate) async fn dev_tools_disabled(&self, accid: u32) -> bool {
        let key = Self::dev_tools_key(accid);
        let call = eq_quest_lua::DataCall::BucketGet {
            scope: eq_quest_lua::BucketScope::default(),
            key,
        };
        crate::data_bucket::run(&self.db, call).await.as_deref() == Some("true")
    }

    fn show_dev_tools_menu(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let enabled = c.dev_tools_enabled && c.get_gm() && self.rules.b("World:EnableDevTools");
        let window = c.display_mob_info_window;
        let toggle = |on: bool, kind: &str| {
            if on {
                link(&format!("#devtools {kind} disable"), "Disable")
            } else {
                link(&format!("#devtools {kind} enable"), "Enable")
            }
        };
        let search = [
            ("#list corpses", "Corpses"),
            ("#list doors", "Doors"),
            ("#finditem", "Items"),
            ("#list npcs", "NPC"),
            ("#list objects", "Objects"),
            ("#list players", "Players"),
            ("#findzone", "Zones"),
        ]
        .map(|(c, l)| link(c, l))
        .join(" | ");
        let show = [
            ("#showzonepoints", "Zone Points"),
            ("#showzonegloballoot", "Zone Global Loot"),
            ("#show content_flags", "Content Flags"),
        ]
        .map(|(c, l)| link(c, l))
        .join(" | ");
        let line = "------------------------------------------------";
        let mut out = vec![
            line.to_string(),
            "Developer Tools Menu".to_string(),
            format!("Show Menu | {}", link("#dev", "#dev")),
            format!("Toggle Menu | {}", toggle(enabled, "menu")),
            format!("Toggle Window | {}", toggle(window, "window")),
            format!("Search | {search}"),
            format!("Show | {show}"),
            format!("Reload | {}", link("#reload", "Reload Menu (#reload)")),
            format!(
                "Note: You can search for commands with {} [Search String]",
                link("#help", "#help")
            ),
            line.to_string(),
        ];
        let e = self.content.current_expansion;
        let name = if e == -1 {
            "All Expansions"
        } else {
            EXPANSION_NAMES
                .get(e as usize)
                .copied()
                .unwrap_or("Unknown Expansion")
        };
        out.push(format!("Current Expansion | {name} ({e})"));
        if let Some(z) = self.zone.as_ref()
            && let Some(r) =
                self.store
                    .zone_with_fallback(&self.rules, z.zone_id, i32::from(z.instance_version))
        {
            out.push(format!(
                "Current Zone | [{}] ({}) version [{}] instance_id [{}] min/max expansion ({}/{}) content_flags [{}]",
                r.short_name,
                r.long_name,
                r.version,
                z.instance_id,
                r.min_expansion,
                r.max_expansion,
                r.content_flags
            ));
        }
        out.push(line.to_string());
        for l in out {
            self.gm_msg(id, &l);
        }
    }

    /// #appearanceeffects [help|set|remove|view]: Mob::SendAppearanceEffect (OP_LevelAppearance), the saved
    /// effect list of the mob (Mob::SetAppearanceEffects, ListAppearanceEffects, ClearAppearanceEffects).
    /// Not ported: sending the saved effects to a client that zones in later (SendSavedAppearanceEffects).
    pub(crate) fn cmd_appearanceeffects(&mut self, id: u16, sep: &Sep) {
        let usage = [
            "Usage: #appearanceeffects help - Display appearance effects help menu",
            "Usage: #appearanceeffects remove - Remove all appearance effects saved to your target",
            "Usage: #appearanceeffects set [Effect ID] [Slot ID] - Set an appearance effect saved to your target",
            "Usage: #appearanceeffects view - Display all appearance effects saved to your target",
        ];
        let arg = sep.a(1);
        if sep.argnum == 0 || arg.eq_ignore_ascii_case("help") {
            for u in usage {
                self.gm_msg(id, u);
            }
            return;
        }
        let t = self.gm_target(id).map_or(id, |t| t.id());
        let desc = if t == id {
            "yourself".to_string()
        } else {
            self.mob_desc(t)
        };
        if arg.eq_ignore_ascii_case("set") {
            if sep.argnum != 3 || !sep.is_number(2) || !sep.is_number(3) {
                self.gm_msg(id, usage[2]);
                return;
            }
            let effect = to_int(&sep.a(2)) as u32;
            let slot = to_int(&sep.a(3)) as u32;
            self.send_appearance_effect(t, effect, slot);
            self.gm_msg(
                id,
                &format!(
                    "Appearance Effect ID {effect} in slot ID {slot} has been set for {desc}."
                ),
            );
        } else if arg.eq_ignore_ascii_case("remove") {
            if let (Some(cur), Some(b)) = (self.illusion_cur(t), self.entity.mob_ref(t)) {
                let a = crate::illusion::Appearance {
                    beard: cur.beard,
                    beard_color: cur.beard_color,
                    drakkin_details: cur.details,
                    drakkin_heritage: cur.heritage,
                    drakkin_tattoo: cur.tattoo,
                    eye_color_one: cur.eye1,
                    eye_color_two: cur.eye2,
                    face: cur.face,
                    gender_id: b.gender,
                    hair: cur.hair,
                    hair_color: cur.hair_color,
                    helmet_texture: cur.helm,
                    race_id: b.race,
                    size: b.size,
                    texture: cur.texture,
                    ..Default::default()
                };
                self.send_illusion(t, &a);
            }
            if let Some(m) = self.entity.mob_mut(t) {
                // Mob::ClearAppearanceEffects
                m.appearance_effects = [(0, 0); 20];
            }
            self.gm_msg(
                id,
                &format!("Appearance Effects have been removed for {desc}."),
            );
        } else if arg.eq_ignore_ascii_case("view") {
            // Mob::ListAppearanceEffects
            let list = self.entity.mob_ref(t).map(|m| m.appearance_effects);
            let Some(list) = list else { return };
            if list[0].0 == 0 {
                let who = if t == id { "You".to_string() } else { desc };
                let m = format!(
                    "{who} {} no appearance effects.",
                    if t == id { "have" } else { "has" }
                );
                self.gm_msg(id, &m);
                return;
            }
            for (i, (eid, slot)) in list.iter().enumerate() {
                if let Some(c) = self.cl(id) {
                    c.message(
                        crate::inventory::chat_color::RED,
                        &format!("Effect {i} | ID: {eid} Slot: {slot}"),
                    );
                }
            }
        }
    }

    /// Mob::SendAppearanceEffect(effect, 0, 0, 0, 0, nullptr, slot, 0 ...): one effect in one slot, kept in the
    /// mob's saved list and sent to everyone
    pub(crate) fn send_appearance_effect(&mut self, t: u16, effect: u32, slot: u32) {
        let z = [0; 5];
        self.send_appearance_effects(t, [effect, 0, 0, 0, 0], [slot, 0, 0, 0, 0], z, None);
    }

    /// Mob::SendAppearanceEffect(parm1..5, specific_target, value#slot, value#ground): each effect not on the
    /// ground is kept in the mob's saved list; sent to everyone, or to `to` alone
    pub(crate) fn send_appearance_effects(
        &mut self,
        t: u16,
        parms: [u32; 5],
        slots: [u32; 5],
        grounds: [u32; 5],
        to: Option<u16>,
    ) {
        // higher slots can crash the client
        let slots = slots.map(|s| if s > 9 { 1 } else { s });
        if let Some(m) = self.entity.mob_mut(t) {
            for i in 0..5 {
                if grounds[i] == 0
                    && parms[i] != 0
                    && let Some(e) = m.appearance_effects.iter_mut().find(|e| e.0 == 0)
                {
                    *e = (parms[i] as i32, slots[i] as i32);
                }
            }
        }
        // LevelAppearance_Struct: spawn_id, then (parm, a = slot, b = ground) five times
        let mut p = [0u32; 16];
        p[0] = u32::from(t);
        for i in 0..5 {
            p[1 + 3 * i] = parms[i];
            p[2 + 3 * i] = slots[i];
            p[3 + 3 * i] = grounds[i];
        }
        let bytes: Vec<u8> = p.iter().flat_map(|v| v.to_le_bytes()).collect();
        match to {
            None => {
                self.entity
                    .queue_clients(Some(t), false, eq_rof2::ops::OP_LevelAppearance, &bytes)
            }
            Some(c) => {
                if let Some(c) = self.entity.clients.get_mut(&c) {
                    c.queue(eq_rof2::ops::OP_LevelAppearance, bytes);
                }
            }
        }
    }
}

use crate::servertalk::OP_REFRESH_CENSORSHIP;

impl Server {
    /// #profanity add|clear|delete|list|reload (EQ::ProfanityManager over the `profanity_list` table; the zone
    /// keeps no list of its own, the world refreshes the censorship). Fixed vs C++: the word is escaped in the
    /// SQL (upstream pastes it in as typed).
    pub(crate) async fn cmd_profanity(&mut self, id: u16, sep: &Sep) {
        let usage = [
            "Usage: #profanity add [Word] - Adds a word to the profanity list",
            "Usage: #profanity clear - Deletes all profanity list",
            "Usage: #profanity delete [Word] - Deletes a word from the profanity list",
            "Usage: #profanity list - Shows the profanity list",
            "Usage: #profanity reload - Reloads the profanity list",
        ];
        let sub = sep.a(1).to_ascii_lowercase();
        if sep.argnum == 0 || !["add", "clear", "delete", "list", "reload"].contains(&sub.as_str())
        {
            for u in usage {
                self.gm_msg(id, u);
            }
            return;
        }
        let table = self.db.t("profanity_list");
        let word = sep.a(2);
        let lower = word.to_lowercase();
        let ok = match sub.as_str() {
            "add" | "delete" if sep.argnum < 2 => {
                self.gm_msg(id, usage[if sub == "add" { 0 } else { 2 }]);
                return;
            }
            "add" => {
                let exists = !self
                    .db
                    .raw(&format!(
                        "SELECT 1 FROM `{table}` WHERE LOWER(`word`) = '{}' LIMIT 1",
                        eq_db_repos::escape(&lower)
                    ))
                    .await
                    .is_empty();
                // AddProfanity: an entry that exists is a success; words under 3 letters are refused
                if exists {
                    true
                } else if lower.len() < 3 {
                    false
                } else {
                    self.db
                        .raw_ok(&format!(
                            "REPLACE INTO `{table}` (`word`) VALUES ('{}')",
                            eq_db_repos::escape(&word)
                        ))
                        .await
                        .is_some()
                }
            }
            "delete" => self
                .db
                .raw_ok(&format!(
                    "DELETE FROM `{table}` WHERE LOWER(`word`) = '{}'",
                    eq_db_repos::escape(&lower)
                ))
                .await
                .is_some(),
            "clear" => self
                .db
                .raw_ok(&format!("DELETE FROM `{table}`"))
                .await
                .is_some(),
            "list" => {
                let rows = self
                    .db
                    .raw(&format!("SELECT `word` FROM `{table}` ORDER BY `word`"))
                    .await;
                let words: Vec<String> = rows
                    .iter()
                    .map(|r| eq_db_repos::latin1_decode(r[0].as_deref().unwrap_or_default()))
                    .collect();
                let (title, text) = if words.is_empty() {
                    (
                        "Profanity List [Empty]".to_string(),
                        "The profanity list is empty.".to_string(),
                    )
                } else {
                    (
                        format!(
                            "Profanity List [{} Entr{}]",
                            words.len(),
                            if words.len() != 1 { "ies" } else { "y" }
                        ),
                        words
                            .iter()
                            .enumerate()
                            .map(|(i, w)| format!("{}. {w}<br>", i + 1))
                            .collect(),
                    )
                };
                self.send_popup(id, &title, &text);
                return;
            }
            _ => true,
        };
        let msg = match (sub.as_str(), ok) {
            ("add", true) => format!("Added '{word}' to the profanity list."),
            ("add", false) => format!("Could not add '{word}' to the profanity list."),
            ("clear", true) => "Cleared the profanity list.".to_string(),
            ("clear", false) => "Could not clear the profanity list.".to_string(),
            ("delete", true) => format!("Deleted '{word}' from the profanity list."),
            ("delete", false) => format!("Could not delete '{word}' from the profanity list."),
            (_, true) => "Reloaded the profanity list.".to_string(),
            (_, false) => "Could not reload the profanity list.".to_string(),
        };
        self.gm_msg(id, &msg);
        if ok {
            // the zone that ran the command reloads at once (the C++ keeps its list in step)
            self.load_profanity().await;
            self.world.send(OP_REFRESH_CENSORSHIP, &[]);
        }
    }
}

fn cell_str(c: &Option<Vec<u8>>) -> String {
    eq_db_repos::latin1_decode(c.as_deref().unwrap_or_default())
}

impl Server {
    fn gm_msg_red26(&mut self, id: u16, m: &str) {
        if let Some(c) = self.cl(id) {
            c.message(crate::inventory::chat_color::RED, m);
        }
    }

    fn zone_short_and_version(&self) -> Option<(String, u16)> {
        self.zone
            .as_ref()
            .map(|z| (z.short_name.clone(), z.instance_version))
    }

    /// #editmassrespawn [=]npc_type_name new_respawn_seconds (apply)
    pub(crate) async fn cmd_editmassrespawn(&mut self, id: u16, sep: &Sep) {
        if sep.a(1).eq_ignore_ascii_case("usage") {
            self.gm_msg(
                id,
                "#editmassrespawn [exact_match: =]npc_type_name new_respawn_seconds (apply)",
            );
            return;
        }
        let Some((short, version)) = self.zone_short_and_version() else {
            return;
        };
        let mut search = sep.a(1);
        let seconds = if sep.is_number(2) {
            to_int(&sep.a(2))
        } else {
            0
        };
        let apply = sep.a(3).eq_ignore_ascii_case("apply");
        let mut wrap = "%";
        if search.starts_with('=') {
            search.remove(0);
            wrap = "";
        }
        let like = format!(
            "npc_types.name LIKE '{wrap}{}{wrap}'",
            eq_db_repos::escape(&search)
        );
        let from = format!(
            "FROM {s2} spawn2 INNER JOIN {se} spawnentry ON spawn2.spawngroupID = spawnentry.spawngroupID \
             INNER JOIN {nt} npc_types ON spawnentry.npcID = npc_types.id \
             WHERE spawn2.zone LIKE '{}' AND spawn2.version = '{version}' AND {like}",
            eq_db_repos::escape(&short),
            s2 = self.db.t("spawn2"),
            se = self.db.t("spawnentry"),
            nt = self.db.t("npc_types"),
        );
        let rows = self
            .db
            .raw(&format!(
                "SELECT npc_types.id, spawn2.spawngroupID, spawn2.id, npc_types.name, spawn2.respawntime {from} \
                 ORDER BY npc_types.id, spawn2.spawngroupID, spawn2.id"
            ))
            .await;
        if rows.is_empty() {
            self.gm_msg_yellow(id, "Found (0) NPC's that match this search...");
            return;
        }
        let status = if apply { "(Applying)" } else { "(Searching)" };
        for r in &rows {
            self.gm_msg_yellow(
                id,
                &format!(
                    "NPC (npcid:{}) (sgid:{}) (s2id:{}) [{}] Respawn: Current [{}] New [{seconds}] {status}",
                    cell_str(&r[0]),
                    cell_str(&r[1]),
                    cell_str(&r[2]),
                    cell_str(&r[3]),
                    cell_str(&r[4])
                ),
            );
        }
        self.gm_msg_yellow(
            id,
            &format!("Found ({}) NPC's that match this search...", rows.len()),
        );
        if seconds <= 0 {
            return;
        }
        if apply {
            let ok = self
                .db
                .raw_ok(&format!(
                    "UPDATE {s2} SET respawntime = '{seconds}' WHERE id IN (SELECT id FROM (SELECT spawn2.id {from}) t)",
                    s2 = self.db.t("spawn2"),
                ))
                .await
                .is_some();
            if ok {
                self.gm_msg_yellow(
                    id,
                    &format!("Changes applied to ({}) NPC 'Spawn2' entries", rows.len()),
                );
                Box::pin(self.zone_repop(false)).await;
            } else {
                self.gm_msg_yellow(id, "Found (0) NPC's that match this search...");
            }
        } else {
            let link = format!(
                "#editmassrespawn {}{search} {seconds} apply",
                if wrap.is_empty() { "=" } else { "" }
            );
            self.gm_msg_yellow(
                id,
                &format!("To apply these changes, click <Apply ({link})> or type [{link}]"),
            );
        }
    }

    /// #spawneditmass [Search Criteria] respawn_time [Value] [apply]
    pub(crate) async fn cmd_spawneditmass(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 3 {
            self.gm_msg_yellow(
                id,
                "Usage: #spawneditmass [Search Criteria] [Edit Option] [Edit Value] [Apply]",
            );
            return;
        }
        let (search, option, value) = (sep.a(1), sep.a(2), sep.a(3));
        let apply = sep.a(4).eq_ignore_ascii_case("apply");
        if option != "respawn_time" {
            self.gm_msg_yellow(
                id,
                "The only edit option currently implemented is \"respawn_time\", more will be added in the future.",
            );
            return;
        }
        let Some((short, version)) = self.zone_short_and_version() else {
            return;
        };
        // kept C++ quirk: GROUP BY npc_types.id keeps one spawn2 row per NPC type
        let rows = self
            .db
            .raw(&format!(
                "SELECT npc_types.id, npc_types.name, spawn2.respawntime, spawn2.id FROM {nt} npc_types \
                 JOIN {se} spawnentry ON spawnentry.npcID = npc_types.id \
                 JOIN {s2} spawn2 ON spawn2.spawngroupID = spawnentry.spawngroupID \
                 WHERE spawn2.zone = '{}' AND spawn2.version = {version} GROUP BY npc_types.id",
                eq_db_repos::escape(&short),
                nt = self.db.t("npc_types"),
                se = self.db.t("spawnentry"),
                s2 = self.db.t("spawn2"),
            ))
            .await;
        self.gm_msg_yellow(
            id,
            &format!(
                "Spawn Edit Mass ({})",
                if apply { "Applying" } else { "Searching" }
            ),
        );
        let mut ids = vec![];
        for r in &rows {
            let (npc_id, name, respawn, s2) = (
                cell_str(&r[0]),
                cell_str(&r[1]),
                cell_str(&r[2]),
                cell_str(&r[3]),
            );
            if !name.contains(&search) {
                continue;
            }
            self.gm_msg_yellow(
                id,
                &format!(
                    "Spawn2 ID: {s2} NPC ID: {npc_id} Name: {name} Respawn Time: {} ({})",
                    crate::strings::seconds_to_time(to_int(&respawn)),
                    crate::gmcmd::commify(to_int(&respawn))
                ),
            );
            ids.push(s2);
        }
        if ids.is_empty() {
            self.gm_msg_yellow(
                id,
                &format!("No NPC Spawn2 entries were found matching '{search}' in this zone."),
            );
            return;
        }
        let plural = if ids.len() != 1 { "ies" } else { "y" };
        self.gm_msg_yellow(
            id,
            &format!(
                "Found {} NPC Spawn2 entr{plural} matching '{search}' in this zone",
                ids.len()
            ),
        );
        if !apply {
            let link = format!("#spawneditmass {search} {option} {value} apply");
            self.gm_msg_yellow(
                id,
                &format!("To apply these changes, click apply ({link}) or type \"{link}\"."),
            );
            return;
        }
        if !self
            .gm_write(
                id,
                &format!(
                    "UPDATE {} SET respawntime = {} WHERE id IN ({})",
                    self.db.t("spawn2"),
                    to_int(&value),
                    ids.iter()
                        .map(|i| to_int(i).to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
            .await
        {
            return;
        }
        self.gm_msg_yellow(
            id,
            &format!(
                "Updated {} NPC spawn{} in this zone.",
                ids.len(),
                if ids.len() != 1 { "s" } else { "" }
            ),
        );
    }

    /// #npceditmass search_column [=]search_value change_column change_value (apply)
    pub(crate) async fn cmd_npceditmass(&mut self, id: u16, sep: &Sep) {
        if sep.a(1).eq_ignore_ascii_case("usage") {
            self.gm_msg(
                id,
                "#npceditmass search_column [exact_match: =]search_value change_column change_value (apply)",
            );
            return;
        }
        let (search_col, mut search_val, change_col, change_val) =
            (sep.a(1), sep.a(2), sep.a(3), sep.a(4));
        let columns: Vec<String> = self
            .db
            .raw(&format!(
                "SELECT COLUMN_NAME FROM INFORMATION_SCHEMA.COLUMNS WHERE table_name = '{}' \
                 AND table_schema = {} AND COLUMN_NAME != 'id'",
                self.db.bare("npc_types"),
                self.db.schema_sql("npc_types")
            ))
            .await
            .iter()
            .map(|r| cell_str(&r[0]))
            .collect();
        for (what, col) in [("search", &search_col), ("change", &change_col)] {
            if !columns.contains(col) {
                self.gm_msg_red26(
                    id,
                    &format!("You must specify a valid {what} column. [{col}] is not valid"),
                );
                self.gm_msg_yellow(id, &format!("Possible columns [{}]", columns.join(", ")));
                return;
            }
        }
        let Some((short, version)) = self.zone_short_and_version() else {
            return;
        };
        let apply = sep.a(5).eq_ignore_ascii_case("apply");
        let status = if apply { "(Applying)" } else { "(Searching)" };
        let exact = search_val.starts_with('=');
        if exact {
            search_val.remove(0);
        }
        let rows = self
            .db
            .raw(&format!(
                "SELECT id, name, `{search_col}`, `{change_col}` FROM {nt} WHERE id IN (\
                 SELECT spawnentry.npcID FROM {se} spawnentry JOIN {s2} spawn2 \
                 ON spawn2.spawngroupID = spawnentry.spawngroupID \
                 WHERE spawn2.zone = '{}' AND spawn2.version = {version})",
                eq_db_repos::escape(&short),
                nt = self.db.t("npc_types"),
                se = self.db.t("spawnentry"),
                s2 = self.db.t("spawn2"),
            ))
            .await;
        let mut ids = vec![];
        for r in &rows {
            let (npc_id, name) = (cell_str(&r[0]), cell_str(&r[1]));
            let found = cell_str(&r[2]).to_lowercase();
            let current = cell_str(&r[3]);
            let hit = if exact {
                found == search_val
            } else {
                found.contains(&search_val)
            };
            if !hit {
                continue;
            }
            self.gm_msg_yellow(
                id,
                &format!(
                    "NPC ({npc_id}) [{name}] ({search_col}) [{found}] Current ({change_col}) [{current}] New [{change_val}] {status}"
                ),
            );
            ids.push(npc_id);
        }
        let n = ids.len();
        let plural = if n != 1 { "s" } else { "" };
        let link = format!(
            "#npceditmass {search_col} {}{search_val} {change_col} {change_val} apply",
            if exact { "=" } else { "" }
        );
        if apply {
            if ids.is_empty() {
                self.gm_msg_red26(id, "Error: Ran into an unknown error compiling NPC IDs");
                return;
            }
            if !self
                .gm_write(
                    id,
                    &format!(
                        "UPDATE {} SET `{change_col}` = '{}' WHERE id IN ({})",
                        self.db.t("npc_types"),
                        eq_db_repos::escape(&change_val),
                        ids.iter()
                            .map(|i| to_int(i).to_string())
                            .collect::<Vec<_>>()
                            .join(",")
                    ),
                )
                .await
            {
                return;
            }
            self.gm_msg_yellow(id, &format!("Changes applied to {n} NPC{plural}."));
            Box::pin(self.zone_repop(false)).await;
        } else if n > 0 {
            self.gm_msg_yellow(id, &format!("{n} NPC{plural} match your search."));
            self.gm_msg_yellow(
                id,
                &format!("Would you like to apply ({link}) these changes?"),
            );
            self.gm_msg_yellow(id, &format!("You can also use '{link}'."));
        } else {
            self.gm_msg_yellow(id, "No NPCs match your search.");
        }
    }
}

impl Server {
    /// #lootsim [npc_type_id] [loottable_id] [iterations] [loot_log_enabled]: rolls the loot table (and the zone's
    /// global tables) `iterations` times (at most 1000) on a NPC of the type, then lists what dropped per lootdrop
    /// entry. The rolled count of an item is the number of loot entries it got (`NPC::GetRolledItemCount`).
    /// Not ported: the loot log switch (the argument is read and ignored).
    pub(crate) async fn cmd_lootsim(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 3 || !sep.is_number(1) || !sep.is_number(2) || !sep.is_number(3) {
            self.gm_msg(
                id,
                "Usage: #lootsim [npc_type_id] [loottable_id] [iterations] [loot_log_enabled=0]",
            );
            return;
        }
        let npc_id = to_int(&sep.a(1)) as u32;
        let table_id = to_int(&sep.a(2)) as u32;
        let iterations = (to_int(&sep.a(3)) as u32).min(1000);
        let pos = self.gm_position(Tgt::Client(id));
        let started = std::time::Instant::now();
        let Some((npc, globals, counts)) =
            self.loot_simulate(npc_id, table_id, iterations, pos).await
        else {
            self.gm_msg(id, &format!("Failed to spawn NPC ID {npc_id}."));
            return;
        };
        let name = eq_db_repos::latin1_decode(&crate::chat::clean_mob_name(&npc.name));
        // NPC::GetRolledItems().size(): every entry the simulator rolled
        let rolled: usize = counts.values().sum();
        let line = "------------------------------------------------";
        self.add_npc(npc);
        self.gm_msg(id, line);
        self.gm_msg(
            id,
            &format!(
                "# [Loot Simulator] NPC [{name}] ({npc_id}) Loot Table ID [{table_id}] Dropped Items [{rolled}] iterations [{iterations}]"
            ),
        );
        self.gm_msg(id, line);
        let mut tables = vec![(table_id, false)];
        tables.extend(globals.iter().map(|g| (*g, true)));
        for (n, (tid, global)) in tables.into_iter().enumerate() {
            if global {
                if n == 1 {
                    self.gm_msg(id, line);
                    self.gm_msg(id, "# [Loot Simulator] Global Loot");
                }
                self.gm_msg(id, line);
                self.gm_msg(id, &format!("# Global Loot Table ID [{tid}]"));
                self.gm_msg(id, line);
            }
            let Some(z) = self.zone.as_ref() else { return };
            let cache = &z.spawns.loot;
            if cache.table(tid).is_none() {
                if global {
                    self.gm_red(id, &format!("Global Loot table not found [{tid}]"));
                    continue;
                }
                self.gm_red(id, "Loot table not found");
                return;
            }
            let mut out: Vec<String> = vec![];
            for e in cache.table_entries(tid) {
                out.push(format!(
                    "# Lootdrop ID [{}] drop_limit [{}] min_drop [{}] mult [{}] probability [{}]",
                    e.lootdrop_id, e.droplimit, e.mindrop, e.multiplier, e.probability
                ));
                if cache.drop(e.lootdrop_id).is_none() {
                    continue;
                }
                for f in cache.drop_entries(e.lootdrop_id) {
                    let count = counts.get(&(f.item_id as u32)).copied().unwrap_or(0);
                    let link =
                        crate::inventory::item_link(self.get_item(f.item_id as u32).as_deref());
                    out.push(format!(
                        "-- lootdrop_id [{}] item_id [{}] chance [{}] rolled_count [{count}] ({:.2}%) name [{link}]",
                        f.lootdrop_id,
                        f.item_id,
                        f.chance,
                        count as f32 / iterations as f32 * 100.0
                    ));
                }
            }
            for l in out {
                self.gm_msg(id, &l);
            }
        }
        self.gm_msg(id, line);
        self.gm_msg(
            id,
            &format!(
                "# Global Loot Benchmark End [{iterations}] iterations took [{}](s)",
                started.elapsed().as_secs_f64()
            ),
        );
        self.gm_msg(id, line);
    }

    /// The loot simulator's rolls (`#lootsim`, the sidecar's loot-simulate): an NPC of `npc_id` with
    /// `iterations` rolls of `table_id` and of its global loot tables, those global table ids and the
    /// rolled count of each item (None: no such NPC).
    pub(crate) async fn loot_simulate(
        &mut self,
        npc_id: u32,
        table_id: u32,
        iterations: u32,
        pos: [f32; 4],
    ) -> Option<(Npc, Vec<u32>, std::collections::HashMap<u32, usize>)> {
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let z = self.zone.as_mut()?;
        let mut table = std::mem::take(&mut z.spawns.npctable);
        let t = self
            .db
            .load_npc_types_data(&mut table, npc_id, None, disable_last)
            .await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.npctable = table;
        }
        let t = t?;
        let (t, level_roll) = self.npc_roll_level(t);
        let mut npc = Npc::new(Arc::clone(&t), 0, pos, level_roll);
        let mob = crate::loot::GlobalLootMob {
            level: npc.level,
            raid: t.raid_target,
            rare: t.rare_spawn,
            race: npc.race,
            class: npc.class_,
            body_type: t.bodytype,
            hotzone: self.zone.as_ref().is_some_and(|z| z.is_hotzone),
        };
        let globals = self
            .zone
            .as_ref()
            .map(|z| crate::loot::global_loot_tables(&z.spawns.global_loot, &mob))
            .unwrap_or_default();
        for _ in 0..iterations {
            self.roll_loot_table(&mut npc, table_id, false).await;
            for g in &globals {
                self.roll_loot_table(&mut npc, *g, true).await;
            }
        }
        let mut counts: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
        for i in &npc.loot_items {
            *counts.entry(i.item_id).or_default() += 1;
        }
        Some((npc, globals, counts))
    }

    fn gm_red(&mut self, id: u16, m: &str) {
        self.gm_msg_red26(id, m);
    }
}

impl Server {
    /// #bugs close|delete|review|search|view over `bug_reports`. The saylinks are plain text.
    pub(crate) async fn cmd_bugs(&mut self, id: u16, sep: &Sep) {
        let usage = [
            "Usage: #bugs close [Bug ID] - Close a Bug Report by ID",
            "Usage: #bugs delete [Bug ID] - Delete a Bug Report by ID",
            "Usage: #bugs review [Bug ID] [Review] - Review a Bug Report by ID",
            "Usage: #bugs search [Search Criteria] - Search for Bug Reports",
            "Usage: #bugs view [Bug ID] - View a Bug Report by ID",
        ];
        let sub = sep.a(1).to_ascii_lowercase();
        let Some(si) = ["close", "delete", "review", "search", "view"]
            .iter()
            .position(|s| *s == sub)
        else {
            for u in usage {
                self.gm_msg(id, u);
            }
            return;
        };
        let table = self.db.t("bug_reports");
        if si == 3 {
            if sep.argnum < 2 {
                self.gm_msg(id, usage[3]);
                return;
            }
            let crit = sep.plus(2);
            let e = eq_db_repos::escape(&crit);
            let rows = self
                .db
                .raw(&format!(
                    "SELECT id, character_name, bug_report FROM `{table}` WHERE bug_status = 0 AND \
                     (character_name LIKE '%{e}%' OR bug_report LIKE '%{e}%')"
                ))
                .await;
            if rows.is_empty() {
                self.gm_msg(id, &format!("No Bug Reports were found matching '{crit}'."));
                return;
            }
            for r in &rows {
                let bid = cell_str(&r[0]);
                self.gm_msg(
                    id,
                    &format!(
                        "Bug ID {bid} | Character: {} Report: {} | View (#bugs view {bid}) | Close (#bugs close {bid})",
                        cell_str(&r[1]),
                        cell_str(&r[2])
                    ),
                );
            }
            return;
        }
        if !sep.is_number(2) || (si == 2 && sep.argnum < 3) {
            self.gm_msg(id, usage[si]);
            return;
        }
        let bug_id = to_int(&sep.a(2)) as u32;
        let missing = format!("Bug ID {bug_id} does not exist or is invalid.");
        let exists = !self
            .db
            .raw(&format!("SELECT id FROM `{table}` WHERE id = {bug_id}"))
            .await
            .is_empty();
        if !exists {
            self.gm_msg(id, &missing);
            return;
        }
        match si {
            0 => {
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "UPDATE `{table}` SET bug_status = 1 WHERE id = {bug_id}"
                    ))
                    .await
                    .is_some();
                self.gm_msg(
                    id,
                    &if ok {
                        format!("Successfully closed Bug ID {bug_id}.")
                    } else {
                        format!("Failed to close Bug ID {bug_id}.")
                    },
                );
            }
            1 => {
                if !self
                    .gm_write(id, &format!("DELETE FROM `{table}` WHERE id = {bug_id}"))
                    .await
                {
                    return;
                }
                self.gm_msg(id, &format!("Bug ID {bug_id} successfully deleted."));
            }
            2 => {
                let who = self
                    .entity
                    .clients
                    .get(&id)
                    .map(|c| eq_db_repos::latin1_decode(&crate::chat::clean_mob_name(&c.name)))
                    .unwrap_or_default();
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "UPDATE `{table}` SET last_review = UNIX_TIMESTAMP(), last_reviewer = '{}', \
                         reviewer_notes = '{}' WHERE id = {bug_id}",
                        eq_db_repos::escape(&who),
                        eq_db_repos::escape(&sep.plus(3))
                    ))
                    .await
                    .is_some();
                self.gm_msg(
                    id,
                    &if ok {
                        format!("Successfully added a review on Bug ID {bug_id}.")
                    } else {
                        format!("Failed to add a review on Bug ID {bug_id}.")
                    },
                );
            }
            _ => self.bug_view(id, bug_id).await,
        }
    }

    async fn bug_view(&mut self, id: u16, bug_id: u32) {
        let rows = self
            .db
            .raw(&format!(
                "SELECT character_name, character_id, category_name, category_id, zone, pos_x, pos_y, pos_z, \
                 heading, target_name, target_id, _target_info, _can_duplicate, _crash_bug, _character_flags, \
                 _unknown_value, bug_report, report_datetime, client_version_name, client_version_id, ui_path, \
                 system_info, last_reviewer, last_review, reviewer_notes FROM `{}` WHERE id = {bug_id}",
                self.db.t("bug_reports")
            ))
            .await;
        let Some(r) = rows.first() else { return };
        let v: Vec<String> = r.iter().map(cell_str).collect();
        let yn = |s: &str| if to_int(s) != 0 { "Yes" } else { "No" };
        let zone_id = self.store.zone_id(&v[4]);
        let long = self.store.zone_long_name(zone_id).unwrap_or("").to_string();
        let f = |s: &str| format!("{:.2}", s.parse::<f32>().unwrap_or(0.0));
        let mut out = vec![
            format!(
                "Bug ID {bug_id} | Character: {} ({}) Category: {} ({})",
                v[0], v[1], v[2], v[3]
            ),
            format!("Bug ID {bug_id} | Zone: {long} ({zone_id})"),
            format!(
                "Bug ID {bug_id} | Position: {}, {}, {}, {}",
                f(&v[5]),
                f(&v[6]),
                f(&v[7]),
                v[8]
            ),
        ];
        if to_int(&v[11]) != 0 {
            out.push(format!("Bug ID {bug_id} | Target: {} ({})", v[9], v[10]));
        }
        out.push(format!(
            "Bug ID {bug_id} | Can Duplicate: {} Crash Bug: {}",
            yn(&v[12]),
            yn(&v[13])
        ));
        out.push(format!(
            "Bug ID {bug_id} | Character Flags: {} Unknown Value: {}",
            yn(&v[14]),
            yn(&v[15])
        ));
        out.push(format!(
            "Bug ID {bug_id} | Report: {} Reported: {}",
            v[16], v[17]
        ));
        out.push(format!(
            "Bug ID {bug_id} | Client: {} ({}) UI Path: {}",
            v[18], v[19], v[20]
        ));
        out.push(format!("Bug ID {bug_id} | System Info: {}", v[21]));
        if v[22] != "None" {
            out.push(format!(
                "Bug ID {bug_id} | Last Reviewer: {} Last Reviewed: {} Reviewer Notes: {}",
                v[22], v[23], v[24]
            ));
        }
        out.push(format!(
            "Would you like to close (#bugs close {bug_id}) this bug?"
        ));
        for l in out {
            self.gm_msg(id, &l);
        }
    }
}

const CANT_FIND_PLAYER: u32 = 1276;
const PARCEL_DELIVERY_STRING: u32 = 6466;

impl Server {
    /// #parcels listdb|listmemory|add (the `details` sub command is listed in the usage and does nothing upstream).
    /// Not ported: nothing; Fixed vs C++: the "quantity too large" answer printed `{}` placeholders upstream.
    pub(crate) async fn cmd_parcels(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Self| {
            for l in [
                "#parcels listdb [Character Name]",
                "#parcels listmemory [Character Name] (Must be in the same zone)",
                "#parcels add [Character Name] [item id] [quantity] [note].  To send money use item id of 99990. Quantity is valid for stackable items, charges on an item, or amount of copper.",
                "#parcels details [Character Name]",
            ] {
                s.gm_msg(id, l);
            }
        };
        let sub = sep.a(1).to_ascii_lowercase();
        if !["listdb", "listmemory", "details", "add"].contains(&sub.as_str()) {
            usage(self);
            return;
        }
        let name = sep.a(2);
        match sub.as_str() {
            "listdb" => {
                if sep.argnum < 2 {
                    self.gm_msg(id, "Usage: #parcels listdb [Character Name]");
                }
                if name.is_empty() {
                    self.gm_msg(id, "You must provide a player name.");
                    return;
                }
                let Some(to) = self.parcel_target(&name).await else {
                    if let Some(c) = self.cl(id) {
                        c.message_string_args(
                            crate::inventory::chat_color::YELLOW,
                            CANT_FIND_PLAYER,
                            &[name.as_bytes()],
                        );
                    }
                    return;
                };
                let rows = self
                    .db
                    .raw(&format!(
                        "SELECT slot_id, item_id, quantity FROM `{}` WHERE char_id = '{}' ORDER BY slot_id ASC",
                        self.db.t("character_parcels"),
                        to.2
                    ))
                    .await;
                if rows.is_empty() {
                    self.gm_msg(id, &format!("No parcels could be found for {name}"));
                    return;
                }
                self.gm_msg_yellow(id, &format!("Found {} parcels for {name}.", rows.len()));
                for r in &rows {
                    self.gm_msg_yellow(
                        id,
                        &format!(
                            "Slot [{:02}] has item id [{:10}] with quantity [{}].",
                            to_int(&cell_str(&r[0])),
                            to_int(&cell_str(&r[1])),
                            cell_str(&r[2])
                        ),
                    );
                }
            }
            "listmemory" => {
                if sep.argnum < 2 {
                    self.gm_msg(
                        id,
                        "Usage: #parcels listmemory [Character Name] (Must be in the same zone)",
                    );
                }
                let Some(t) = self.entity.by_name(name.as_bytes()) else {
                    self.gm_msg(
                        id,
                        &format!(
                            "Player {name} could not be found in this zone.  Ensure you are in the same zone as the player."
                        ),
                    );
                    return;
                };
                let list: Vec<(u32, u32, u32)> = self
                    .entity
                    .clients
                    .get(&t)
                    .map(|c| {
                        c.parcel
                            .parcels
                            .values()
                            .map(|p| (p.slot_id, p.item_id, p.quantity))
                            .collect()
                    })
                    .unwrap_or_default();
                if list.is_empty() {
                    self.gm_msg(id, &format!("No parcels could be found for {name}"));
                    return;
                }
                self.gm_msg_yellow(id, &format!("Found {} parcels for {name}.", list.len()));
                for (slot, item, qty) in list {
                    self.gm_msg_yellow(
                        id,
                        &format!("Slot [{slot:02}] has item id [{item:10}] with quantity [{qty}]."),
                    );
                }
            }
            "add" => self.parcels_add(id, sep, &name, usage).await,
            _ => {}
        }
    }

    /// (name, parcel count, char id) of a character
    async fn parcel_target(&self, name: &str) -> Option<(String, u32, u32)> {
        let rows = self
            .db
            .raw(&format!(
                "SELECT c.name, COUNT(p.id), c.id FROM `{}` c LEFT JOIN `{}` p ON p.char_id = c.id \
                 WHERE c.name = '{}' LIMIT 1",
                self.db.t("character_data"),
                self.db.t("character_parcels"),
                eq_db_repos::escape(name)
            ))
            .await;
        let r = rows.first()?;
        let n = cell_str(&r[0]);
        (!n.is_empty()).then(|| {
            (
                n,
                to_int(&cell_str(&r[1])) as u32,
                to_int(&cell_str(&r[2])) as u32,
            )
        })
    }

    async fn parcels_add(&mut self, id: u16, sep: &Sep, to_name: &str, usage: impl Fn(&mut Self)) {
        if sep.argnum < 4 || !sep.is_number(3) || !sep.is_number(4) {
            usage(self);
            return;
        }
        let item_id = to_int(&sep.a(3)) as u32;
        let mut quantity = to_int(&sep.a(4)) as u32;
        let note = sep.plus(5);
        let Some(to) = self.parcel_target(to_name).await else {
            if let Some(c) = self.cl(id) {
                c.message_string_args(
                    crate::inventory::chat_color::YELLOW,
                    CANT_FIND_PLAYER,
                    &[to_name.as_bytes()],
                );
            }
            return;
        };
        let slot = self.find_next_free_parcel_slot(to.2).await;
        if slot < 0 {
            self.gm_msg_yellow(
                id,
                &format!(
                    "Unfortunately, {} cannot accept any more parcels at this time. Please try again later.",
                    to.0
                ),
            );
            return;
        }
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            self.gm_msg_yellow(id, &format!("Could not find an item with id {item_id}"));
            return;
        };
        let money = item_id == 99990;
        let shown = if money {
            "Money".to_string()
        } else {
            eq_db_repos::latin1_decode(&crate::pod::cstr(&item.Name))
        };
        if money {
            if quantity > i32::MAX as u32 {
                self.gm_msg_yellow(
                    id,
                    &format!(
                        "Your quantity of {quantity} copper pieces was too large.  Set to max quantity of {}.",
                        i32::MAX
                    ),
                );
                quantity = i32::MAX as u32;
            }
            if quantity == 0 {
                quantity = 1;
            }
        } else if item.Stackable != 0 {
            quantity = quantity.min(item.StackSize as u32);
        } else if item.MaxCharges > 0 {
            quantity = quantity.min(item.MaxCharges as u32);
        }
        let from = self
            .entity
            .clients
            .get(&id)
            .map(|c| eq_db_repos::latin1_decode(&c.name))
            .unwrap_or_default();
        let sent = crate::trader::unix_now();
        let out = eq_db_repos::tables::character_parcels::CharacterParcels {
            from_name: from.clone(),
            note,
            sent_date: sent,
            quantity,
            item_id,
            char_id: to.2,
            slot_id: slot as u32,
            id: 0,
            ..Default::default()
        };
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<eq_db_repos::tables::character_parcels::CharacterParcels>()
                .insert_one(&mut c, out.clone())
                .await
        }
        .await;
        if r.as_ref().map_or(0, |r| r.id) == 0 {
            crate::log!(
                Error,
                "Failed to add parcel to database.  From {} to {} item {} quantity {}",
                out.from_name,
                to.0,
                out.item_id,
                out.quantity
            );
            self.gm_msg_yellow(
                id,
                "Unable to save parcel to the database. Please contact an administrator.",
            );
            return;
        }
        let clean = self
            .entity
            .clients
            .get(&id)
            .map(|c| crate::chat::clean_mob_name(&c.name))
            .unwrap_or_default();
        if let Some(c) = self.cl(id) {
            c.message_string_args(
                crate::inventory::chat_color::YELLOW,
                PARCEL_DELIVERY_STRING,
                &[&clean, shown.as_bytes(), to.0.as_bytes()],
            );
        }
        self.pe_parcel(id, Some(&to.0), &from, sent, &[(item_id, [0; 6], quantity)]);
        self.send_parcel_delivery_to_world(slot as u32, &to.0);
    }
}

#[cfg(test)]
pub(crate) use eq_db_repos::copy_character::CHARACTER_TABLES;

impl Server {
    /// #copycharacter [source] [destination] [destination account]. Fixed vs C++: a NULL column is copied as NULL
    /// (upstream writes the text 'null', which a strict SQL mode refuses for every live character's `deleted_at`).
    pub(crate) async fn cmd_copycharacter(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 3 || sep.is_number(1) || sep.is_number(2) || sep.is_number(3) {
            self.gm_msg(
                id,
                "Usage: #copycharacter [source_character_name] [destination_character_name] [destination_account_name]",
            );
            return;
        }
        let (src, dst, acct) = (sep.a(1), sep.a(2), sep.a(3));
        // the copy reads the rows: the saves still queued for a character of this zone come first
        if let Some(cid) = self
            .entity
            .by_name(src.as_bytes())
            .and_then(|e| self.cl(e))
            .map(|c| c.character_id)
            && self.writer.flush(cid).await.is_err()
        {
            self.gm_msg(id, "Not done: the character's saves are not written yet.");
            return;
        }
        let ok = self.copy_character(&src, &dst, &acct).await;
        self.gm_msg(
            id,
            &format!(
                "Character Copy [{src}] to [{dst}] via account [{acct}] [{}]",
                if ok { "Success" } else { "Failed" }
            ),
        );
    }

    /// Database::CopyCharacter (eq_db_repos::copy_character)
    async fn copy_character(&self, src: &str, dst: &str, acct: &str) -> bool {
        let Ok(mut c) = self.db.conn().await else {
            return false;
        };
        match eq_db_repos::copy_character::copy_character(&mut c, &self.db.t(""), src, dst, acct)
            .await
        {
            Ok(done) => {
                let mut total = 0;
                for (table, rows) in done {
                    total += rows;
                    crate::log!(
                        Info,
                        "Copying table [{table}] rows [{}]",
                        crate::gmcmd::commify(rows as i64)
                    );
                }
                crate::log!(
                    Info,
                    "Character [{src}] copied to [{dst}] total rows [{}]",
                    crate::gmcmd::commify(total as i64)
                );
                true
            }
            Err(m) => {
                crate::log!(Error, "{m}");
                false
            }
        }
    }
}

impl Server {
    /// #evolvingitems item [item id] | target. Fixed vs C++: `GetTimers().at("evolve")` throws for an item that
    /// has no evolve timer (an item id that is not an evolving item); it prints `false` and 0 here.
    pub(crate) fn cmd_evolvingitems(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Self| {
            s.gm_msg(
                id,
                "#evolve item item_id (Shows evolve values within the iteminstance)",
            );
            s.gm_msg(
                id,
                "#evolve target (Shows evolve values within the target's cache - Must have a player target selected.)",
            );
        };
        let sub = sep.a(1).to_ascii_lowercase();
        if sep.argnum == 0 || (sub != "item" && sub != "target") {
            usage(self);
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let yes = |b: bool| if b { "Yes" } else { "No" };
        let timer_lines = |inst: &crate::item_instance::ItemInstance| {
            let (on, left) = inst
                .evolve_timer
                .as_ref()
                .map_or((false, 0), |t| (t.enabled(), t.remaining()));
            [format!("Timer | {on}"), format!("Timer Remaining | {left}")]
        };
        let yellow = crate::inventory::chat_color::YELLOW;
        let mut out: Vec<(u32, String)> = vec![];
        if sub == "target" {
            if sep.argnum > 1 {
                self.gm_msg(id, "Usage: #evolve target");
                return;
            }
            let Some(c) = self.entity.clients.get(&t) else {
                return;
            };
            for (title, map) in [
                ("Worn Items", &c.items.inv.worn),
                ("Personal Items", &c.items.inv.inv),
            ] {
                out.push((crate::inventory::chat_color::RED, title.to_string()));
                for inst in map.values().filter(|i| i.item.EvolvingItem != 0) {
                    let detail = crate::evolving_items::with_cache(|c| {
                        c.get(&inst.id())
                            .map(|d| (d.required_amount, d.r#type, d.sub_type.clone()))
                    })
                    .unwrap_or_default();
                    let e = &inst.evolving;
                    let mut lines = vec![
                        format!("Evolving Items | {}", inst.id()),
                        format!("Unique ID | {}", e.id),
                        format!("Final Item ID | {}", e.final_item_id),
                        format!("Activated | {}", yes(e.activated)),
                        format!("Equipped | {}", yes(e.equipped)),
                        format!("Current Amount | {}", e.current_amount),
                        format!("Required Amount | {}", detail.0),
                        format!("Progression (%) | {:.2}", e.progression),
                        format!("Type | {}", detail.1),
                        format!("Subtype | {}", detail.2),
                    ];
                    lines.extend(timer_lines(inst));
                    out.extend(lines.into_iter().map(|l| (yellow, l)));
                }
            }
        } else if sep.argnum > 2 {
            self.gm_msg(id, "Usage: #evolve item item_id");
            return;
        } else if sep.is_number(2) {
            let item_id = to_int(&sep.a(2)) as u32;
            let Some(c) = self.entity.clients.get(&id) else {
                return;
            };
            let slot = c.items.inv.has_item(item_id, 0, 0xFF);
            match c.items.inv.get(slot) {
                Some(inst) => {
                    let e = &inst.evolving;
                    let mut lines = vec![
                        format!("Evolving Items | {}", inst.id()),
                        format!("Slot | {slot}"),
                        format!("Activated | {}", yes(e.activated)),
                        format!("Equipped | {}", yes(e.equipped)),
                        format!("Unique ID | {}", e.id),
                        format!("Progression (%) | {:.2}", e.progression),
                    ];
                    lines.extend(timer_lines(inst));
                    out.extend(lines.into_iter().map(|l| (yellow, l)));
                }
                None => out.push((
                    crate::inventory::chat_color::RED,
                    format!("Item {item_id} could not be found in your inventory."),
                )),
            }
        } else {
            usage(self);
            return;
        }
        if let Some(c) = self.cl(id) {
            for (color, l) in out {
                c.message(color, &l);
            }
        }
    }
}

/// Client::InterrogateInventory_error: the shape rules of the in-memory item tree, by the head slot and depth
fn interrogate_error(
    head: i16,
    index: i16,
    inst: Option<&crate::item_instance::ItemInstance>,
    parent: Option<&crate::item_instance::ItemInstance>,
    depth: u32,
) -> bool {
    use crate::inventory_profile::{invbag, invslot};
    use crate::item_data::ItemDataExt;
    let within = |v: i16, a: i16, b: i16| v >= a && v <= b;
    let is_aug = |i: &crate::item_instance::ItemInstance| { i.item.AugType } > 0;
    if within(head, invslot::EQUIPMENT_BEGIN, invslot::EQUIPMENT_END)
        || within(head, invslot::TRIBUTE_BEGIN, invslot::TRIBUTE_END)
        || within(
            head,
            invslot::GUILD_TRIBUTE_BEGIN,
            invslot::GUILD_TRIBUTE_END,
        )
        || within(head, invslot::WORLD_BEGIN, invslot::WORLD_END)
        || within(head, invbag::CURSOR_BAG_BEGIN, invbag::CURSOR_BAG_END)
    {
        match depth {
            0 => inst.is_none(),
            1 => match (parent, inst) {
                (Some(p), Some(_)) => {
                    !p.is_class_common() || index > crate::inventory_profile::invaug::SOCKET_END
                }
                _ => true,
            },
            _ => true,
        }
    } else if within(head, invslot::GENERAL_BEGIN, invslot::GENERAL_END)
        || head == invslot::slotCursor
        || within(head, invslot::BANK_BEGIN, invslot::BANK_END)
        || within(head, invslot::SHARED_BANK_BEGIN, invslot::SHARED_BANK_END)
        || within(head, invslot::TRADE_BEGIN, invslot::TRADE_END)
    {
        match depth {
            0 => inst.is_none(),
            1 => {
                let (Some(p), Some(i)) = (parent, inst) else {
                    return true;
                };
                if p.is_class_bag() {
                    return false;
                }
                // EQ::ItemInstance::IsClassBook
                if p.item.is_class_book() {
                    return true;
                }
                p.is_class_common()
                    && (!is_aug(i) || index > crate::inventory_profile::invaug::SOCKET_END)
            }
            2 => {
                let (Some(p), Some(i)) = (parent, inst) else {
                    return true;
                };
                if p.is_class_bag() || p.item.is_class_book() {
                    return true;
                }
                p.is_class_common()
                    && (!is_aug(i) || index > crate::inventory_profile::invaug::SOCKET_END)
            }
            _ => true,
        }
    } else {
        true
    }
}

impl Server {
    /// #interrogateinv [log] [silent]: Client::InterrogateInventory over the in-memory item tree of the GM or the
    /// targeted player. Not ported: the world-container items of an open tradeskill object, the tribute and guild
    /// tribute slots (not kept in the inventory map), the per-client interrogation flag (always FALSE; the command
    /// never trips it), the log file lines (the error log gets one line).
    pub(crate) fn cmd_interrogateinv(&mut self, id: u16, sep: &Sep) {
        use crate::inventory_profile::{invbag, invslot};
        if sep.a(1).eq_ignore_ascii_case("help") {
            self.gm_msg(id, "Usage: #interrogateinv [log] [silent]");
            self.gm_msg(
                id,
                "  Displays your or your Player target inventory's current in-memory nested storage references",
            );
            self.gm_msg(id, "  [log] - Logs interrogation to file");
            self.gm_msg(
                id,
                "  [silent] - Omits the in-game message portion of the interrogation",
            );
        }
        let t = match self.gm_target(id) {
            None => id,
            Some(Tgt::Client(t)) => t,
            Some(_) => {
                self.gm_msg(id, "Use of this command is limited to Client entities");
                return;
            }
        };
        let log = sep.a(1).eq_ignore_ascii_case("log");
        let silent = sep.a(2).eq_ignore_ascii_case("silent");
        let Some(c) = self.entity.clients.get(&t) else {
            return;
        };
        let inv = &c.items.inv;
        let mut map: std::collections::BTreeMap<i16, &crate::item_instance::ItemInstance> =
            Default::default();
        for (a, b) in [
            (invslot::POSSESSIONS_BEGIN, invslot::POSSESSIONS_END),
            (invslot::BANK_BEGIN, invslot::BANK_END),
            (invslot::SHARED_BANK_BEGIN, invslot::SHARED_BANK_END),
            (invslot::TRADE_BEGIN, invslot::TRADE_END),
        ] {
            for s in a..=b {
                if let Some(i) = inv.get(s) {
                    map.insert(s, i);
                }
            }
        }
        for (limbo, i) in inv.cursor.iter().enumerate().skip(1) {
            map.insert(invbag::CURSOR_BAG_BEGIN + limbo as i16, i);
        }
        #[allow(clippy::too_many_arguments)]
        fn walk<'a>(
            report: bool,
            out: &mut Vec<String>,
            error: &mut bool,
            head: i16,
            index: i16,
            inst: &'a crate::item_instance::ItemInstance,
            parent: Option<&'a crate::item_instance::ItemInstance>,
            depth: u32,
        ) {
            if depth >= 10 {
                return;
            }
            let bad = interrogate_error(head, index, Some(inst), parent, depth);
            if !report {
                if bad {
                    *error = true;
                    return;
                }
            } else {
                let name = |i: &crate::item_instance::ItemInstance| {
                    format!(
                        "{} (id: {}, cls: {}, aug_t: {})",
                        eq_db_repos::latin1_decode(&crate::pod::cstr(&i.item.Name)),
                        { i.item.ID },
                        { i.item.ItemClass },
                        { i.item.AugType }
                    )
                };
                let p = parent.map_or("NONE".to_string(), |p| {
                    format!("{}, index: {index}", name(p))
                });
                out.push(format!(
                    "{head}:{depth} - inst: {} - parent: {p}{}",
                    name(inst),
                    if bad { " [ERROR]" } else { "" }
                ));
            }
            for (sub, it) in &inst.contents {
                walk(
                    report,
                    out,
                    error,
                    head,
                    i16::from(*sub),
                    it,
                    Some(inst),
                    depth + 1,
                );
                if !report && *error {
                    return;
                }
            }
        }
        let mut error = false;
        let mut sink = vec![];
        for (head, inst) in &map {
            walk(false, &mut sink, &mut error, *head, -1, inst, None, 0);
            if error {
                break;
            }
        }
        let mut report = vec![];
        for (head, inst) in &map {
            walk(true, &mut report, &mut error, *head, -1, inst, None, 0);
        }
        let me = eq_db_repos::latin1_decode(&self.entity.clients[&id].name);
        let target = eq_db_repos::latin1_decode(&self.entity.clients[&t].name);
        let flag = if error { "TRUE" } else { "FALSE" };
        if log {
            crate::log!(
                Error,
                "Client::InterrogateInventory() called for [{target}] by [{me}] with an error state of [{flag}]"
            );
        }
        // Client::InterrogateInventory: the headers are Chat::Default (1), each item line Chat::Gray (6)
        let say = |s: &mut Self, color: u32, m: &str| {
            if let Some(c) = s.cl(id) {
                c.message(color, m);
            }
        };
        if !silent {
            say(
                self,
                1,
                &format!(
                    "--- Inventory Interrogation Report for {target} (requested by: {me}, error state: {flag}) ---"
                ),
            );
            for l in &report {
                say(self, 6, l);
            }
        }
        if error && let Some(c) = self.cl(t) {
            c.message(
                crate::inventory::chat_color::RED,
                "An error has been discovered in your inventory!",
            );
            c.message(
                crate::inventory::chat_color::RED,
                "Do not log out, zone or re-arrange items until this",
            );
            c.message(
                crate::inventory::chat_color::RED,
                "issue has been resolved or item loss may occur!",
            );
        }
        if !silent {
            say(self, 1, "Target interrogation flag: FALSE");
            say(self, 1, "--- End of Interrogation Report ---");
        }
    }
}

impl Server {
    /// #advnpcspawn addentry|addspawn|clearbox|deletespawn|editbox|editrespawn|makegroup|makenpc|movespawn|setversion.
    /// Kept C++ quirks: the sub command is matched by `find` (any text that contains the word), and the box edit
    /// answers to `editgroup` while the usage says `editbox`. Fixed vs C++: the spawngroup name of `makegroup` is
    /// escaped (upstream pastes it into the SQL); the new spawngroup id is read back by name (the pool has no
    /// per-connection last insert id).
    pub(crate) async fn cmd_advnpcspawn(&mut self, id: u16, sep: &Sep) {
        let usage = [
            "Usage: #advnpcspawn addentry [Spawngroup ID] [NPC ID] [Spawn Chance] - Adds a new Spawngroup Entry",
            "Usage: #advnpcspawn addspawn [Spawngroup ID] - Adds a new Spawngroup Entry from an existing Spawngroup",
            "Usage: #advnpcspawn clearbox [Spawngroup ID] - Clears the roambox of a Spawngroup",
            "Usage: #advnpcspawn deletespawn - Deletes a Spawngroup",
            "Usage: #advnpcspawn editbox [Spawngroup ID] [Distance] [Minimum X] [Maximum X] [Minimum Y] [Maximum Y] [Delay]  - Edit the roambox of a Spawngroup",
            "Usage: #advnpcspawn editrespawn [Respawn Timer] [Variance] - Edit the Respawn Timer of a Spawngroup",
            "Usage: #advnpcspawn makegroup [Spawn Group Name] [Spawn Limit] [Distance] [Minimum X] [Maximum X] [Minimum Y] [Maximum Y] [Delay] - Makes a new Spawngroup",
            "Usage: #advnpcspawn makenpc - Makes a new NPC",
            "Usage: #advnpcspawn movespawn - Moves a Spawngroup to your current location",
            "Usage: #advnpcspawn setversion [Version] - Sets a Spawngroup's Version",
        ];
        let words = [
            "addentry",
            "addspawn",
            "clearbox",
            "deletespawn",
            "editgroup",
            "editrespawn",
            "makegroup",
            "makenpc",
            "movespawn",
            "setversion",
        ];
        let cmd = sep.a(1).to_lowercase();
        let Some(which) = words.iter().position(|w| cmd.contains(w)) else {
            for u in usage {
                self.gm_msg(id, u);
            }
            return;
        };
        let args = sep.argnum;
        let n1 = |i: usize| to_int(&sep.a(i)) as u32;
        let f = |i: usize| sep.a(i).parse::<f32>().unwrap_or(0.0);
        let (sg_t, s2_t, se_t) = (
            self.db.t("spawngroup"),
            self.db.t("spawn2"),
            self.db.t("spawnentry"),
        );
        let Some((short, version)) = self
            .zone
            .as_ref()
            .map(|z| (z.short_name.clone(), z.instance_version))
        else {
            return;
        };
        let me = self
            .entity
            .clients
            .get(&id)
            .map_or([0.0; 4], |c| c.position);
        match which {
            0 => {
                if args < 4 {
                    self.gm_msg(
                        id,
                        "Usage: #advnpcspawn addentry [Spawngroup ID] [NPC ID] [Spawn Chance]",
                    );
                    return;
                }
                let (sg, npc, chance) = (n1(2), n1(3), n1(4));
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "INSERT INTO {se_t} (spawngroupID, npcID, chance) VALUES ({sg}, {npc}, {chance})"
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to add entry to Spawngroup.");
                    return;
                }
                let name = self
                    .db
                    .raw(&format!(
                        "SELECT name FROM {} WHERE id = {npc}",
                        self.db.t("npc_types")
                    ))
                    .await
                    .first()
                    .map(|r| {
                        eq_db_repos::latin1_decode(&crate::chat::clean_mob_name(
                            r[0].as_deref().unwrap_or_default(),
                        ))
                    })
                    .unwrap_or_default();
                self.gm_msg(
                    id,
                    &format!(
                        "{name} ({npc}) added to Spawngroup {sg}, its spawn chance is {chance}%."
                    ),
                );
            }
            1 => {
                // ZoneDatabase::AddSpawnFromSpawnGroup at the GM's position. Fixed vs C++: upstream passes a null NPC
                // and reads its spawngroup id (a crash); the group of argument 2 is used, 1200 s respawn
                let group = n1(2);
                let respawn = 1200;
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "INSERT INTO {s2_t} (zone, version, x, y, z, respawntime, heading, spawngroupID) \
                         VALUES ('{}', {version}, {}, {}, {}, {respawn}, {}, {group})",
                        eq_db_repos::escape(&short),
                        me[0],
                        me[1],
                        me[2],
                        me[3]
                    ))
                    .await
                    .is_some();
                if ok {
                    self.gm_msg(
                        id,
                        &format!("Spawn Added | Added spawn from Spawngroup ID {group}."),
                    );
                }
            }
            2 => {
                if args != 2 || !sep.is_number(2) {
                    self.gm_msg(id, "Usage: #advnpcspawn clearbox [Spawngroup ID]");
                    return;
                }
                let sg = n1(2);
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "UPDATE {sg_t} SET dist = 0, min_x = 0, max_x = 0, min_y = 0, max_y = 0, delay = 0 WHERE id = {sg}"
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to clear Spawngroup box.");
                    return;
                }
                for l in [
                    "Delay: 0 Distance: 0.00",
                    "Minimum X: 0.00 Maximum X: 0.00",
                    "Minimum Y: 0.00 Maximum Y: 0.00",
                ] {
                    self.gm_msg(id, &format!("Spawngroup {sg} Roambox Cleared | {l}"));
                }
            }
            3 => {
                let Some(nid) = self.target_npc(id) else {
                    return;
                };
                let s2 = self.entity.npcs.get(&nid).map_or(0, |n| n.spawn2_id);
                if s2 == 0 {
                    self.gm_msg(id, "Failed to delete spawn because NPC has no Spawn2.");
                    return;
                }
                let ok = self
                    .db
                    .raw_ok(&format!("DELETE FROM {s2_t} WHERE id = {s2}"))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to delete spawn.");
                    return;
                }
                let d = self.npc_desc(nid);
                self.gm_msg(id, &format!("Spawn2 {s2} Deleted | Name: {d}"));
                self.npc_depop(nid, false).await;
            }
            4 => {
                if args != 8 || !(3..=8).all(|i| sep.is_number(i)) {
                    self.gm_msg(
                        id,
                        "Usage: #advnpcspawn editbox [Spawngroup ID] [Distance] [Minimum X] [Maximum X] [Minimum Y] [Maximum Y] [Delay]",
                    );
                    return;
                }
                let sg = n1(2);
                let (dist, minx, maxx, miny, maxy) = (f(3), f(4), f(5), f(6), f(7));
                let delay = to_int(&sep.a(8));
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "UPDATE {sg_t} SET dist = {dist:.2}, min_x = {minx:.2}, max_x = {maxx:.2}, max_y = {maxy:.2}, \
                         min_y = {miny:.2}, delay = {delay} WHERE id = {sg}"
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to edit Spawngroup box.");
                    return;
                }
                for l in [
                    format!("Delay: {delay} Distance: {dist:.2}"),
                    format!("Minimum X: {minx:.2} Maximum X: {maxx:.2}"),
                    format!("Minimum Y: {miny:.2} Maximum Y: {maxy:.2}"),
                ] {
                    self.gm_msg(id, &format!("Spawngroup {sg} Roambox Edited | {l}"));
                }
            }
            5 => {
                if args < 2 || !sep.is_number(2) {
                    self.gm_msg(
                        id,
                        "Usage: #advnpcspawn editrespawn [Respawn Timer] [Variance]",
                    );
                    return;
                }
                let Some(nid) = self.target_npc(id) else {
                    return;
                };
                let s2 = self.entity.npcs.get(&nid).map_or(0, |n| n.spawn2_id);
                let live = self.zone.as_ref().and_then(|z| {
                    z.spawns
                        .spawn2_list
                        .iter()
                        .find(|s| s.spawn2_id == s2)
                        .map(|s| s.variance)
                });
                let (true, Some(old_variance)) = (s2 != 0, live) else {
                    self.gm_msg(id, "Failed to edit respawn because NPC has no Spawn2.");
                    return;
                };
                let timer = n1(2);
                let variance = if sep.is_number(3) {
                    n1(3)
                } else {
                    old_variance
                };
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "UPDATE {s2_t} SET respawntime = {timer}, variance = {variance} WHERE id = {s2}"
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to edit respawn.");
                    return;
                }
                let d = self.npc_desc(nid);
                self.gm_msg(
                    id,
                    &format!(
                        "Spawn2 {s2} Respawn Modified | Name: {d} Respawn Timer: {timer} Variance: {variance}"
                    ),
                );
                if let Some(z) = self.zone.as_mut()
                    && let Some(s) = z.spawns.spawn2_list.iter_mut().find(|s| s.spawn2_id == s2)
                {
                    s.respawn_time = timer;
                    s.variance = variance;
                }
            }
            6 => {
                if args < 2 {
                    self.gm_msg(
                        id,
                        "Usage: #advncspawn makegroup [Spawn Group Name] [Spawn Limit] [Distance] [Minimum X] [Maximum X] [Minimum Y] [Maximum Y] [Delay]",
                    );
                    return;
                }
                let name = sep.a(2);
                let opt = |i: usize| if sep.is_number(i) { f(i) } else { 0.0 };
                let limit = if sep.is_number(3) {
                    to_int(&sep.a(3))
                } else {
                    0
                };
                let (dist, minx, maxx, miny, maxy) = (opt(4), opt(5), opt(6), opt(7), opt(8));
                let delay = if sep.is_number(9) {
                    to_int(&sep.a(9))
                } else {
                    0
                };
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "INSERT INTO {sg_t} (name, spawn_limit, dist, min_x, max_x, min_y, max_y, delay) \
                         VALUES ('{}', {limit}, {dist:.2}, {minx:.2}, {maxx:.2}, {miny:.2}, {maxy:.2}, {delay})",
                        eq_db_repos::escape(&name)
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to make Spawngroup.");
                    return;
                }
                let sg = self
                    .scalar(format!(
                        "SELECT id FROM {sg_t} WHERE `name` = '{}' ORDER BY id DESC LIMIT 1",
                        eq_db_repos::escape(&name)
                    ))
                    .await;
                for l in [
                    format!("Name: {name} Spawn Limit: {limit}"),
                    format!("Delay: {delay} Distance: {dist:.2}"),
                    format!("Minimum X: {minx:.2} Maximum X: {maxx:.2}"),
                    format!("Minimum Y: {miny:.2} Maximum Y: {maxy:.2}"),
                ] {
                    self.gm_msg(id, &format!("Spawngroup {sg} Created | {l}"));
                }
            }
            7 => {
                let Some(nid) = self.target_npc(id) else {
                    return;
                };
                let Some(n) = self.entity.npcs.get(&nid) else {
                    return;
                };
                let name =
                    String::from_utf8_lossy(&crate::npc::remove_numbers(&n.name)).into_owned();
                // ZoneDatabase::AddNPCTypes: an npc_types row from the target NPC
                let row = eq_db_repos::tables::npc_types::NpcTypes {
                    name: name.clone(),
                    level: n.level,
                    race: n.race,
                    class_: n.class_,
                    hp: n.max_hp,
                    gender: n.gender,
                    texture: n.texture,
                    helmtexture: n.helmtexture,
                    size: n.size,
                    loottable_id: n.npc_type.loottable_id,
                    merchant_id: n.npc_type.merchanttype,
                    face: u32::from(n.npc_type.luclinface),
                    runspeed: n.npc_type.runspeed,
                    prim_melee_type: 28,
                    sec_melee_type: 28,
                    npc_tint_id: n.npc_type.m_npc_tint_id as u16,
                    ..Default::default()
                };
                let db = self.db.clone();
                let r = async {
                    let mut c = db.conn().await?;
                    db.repo::<eq_db_repos::tables::npc_types::NpcTypes>()
                        .insert_one(&mut c, row)
                        .await
                }
                .await;
                match r {
                    Ok(e) if e.id != 0 => {
                        self.gm_msg(id, &format!("NPC Created | ID: {} Name: {name}", e.id));
                        self.gm_msg(id, "Created a new NPC.");
                    }
                    _ => {}
                }
            }
            8 => {
                let Some(nid) = self.target_npc(id) else {
                    return;
                };
                let s2 = self.entity.npcs.get(&nid).map_or(0, |n| n.spawn2_id);
                if s2 == 0 {
                    self.gm_msg(id, "Failed to move spawn because NPC has no Spawn2.");
                    return;
                }
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "UPDATE {s2_t} SET x = {:.2}, y = {:.2}, z = {:.2}, heading = {:.2} WHERE id = {s2}",
                        me[0], me[1], me[2], me[3]
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to move spawn.");
                    return;
                }
                let d = self.npc_desc(nid);
                self.gm_msg(id, &format!("Spawn2 {s2} Moved | Name: {d}"));
                self.gm_msg(
                    id,
                    &format!(
                        "Spawn2 {s2} Moved | XYZ: {}, {}, {} Heading: {}",
                        me[0], me[1], me[2], me[3]
                    ),
                );
                self.gm_move_npc(nid, me);
            }
            _ => {
                if args != 2 || !sep.is_number(2) {
                    self.gm_msg(id, "Usage: #advnpcspawn setversion [Version]");
                    return;
                }
                let Some(nid) = self.target_npc(id) else {
                    return;
                };
                let sg = self.entity.npcs.get(&nid).map_or(0, |n| n.spawn_group_id);
                let v = n1(2);
                let ok = self
                    .db
                    .raw_ok(&format!(
                        "UPDATE {s2_t} SET version = {v} WHERE spawngroupID = {sg}"
                    ))
                    .await
                    .is_some();
                if !ok {
                    self.gm_msg(id, "Failed to set version.");
                    return;
                }
                let d = self.npc_desc(nid);
                self.gm_msg(
                    id,
                    &format!("Spawngroup {sg} Version Modified | Name: {d} Version: {v}"),
                );
                self.npc_depop(nid, false).await;
            }
        }
    }
}

impl Server {
    /// #invsnapshot help|gcount|gclear|capture|count|clear|list|parse|compare|restore over `inventory_snapshots`.
    /// Kept C++ quirk: the two `compare` queries join on columns that do not exist (`slot_id` on the snapshot table,
    /// `slotid` on the inventory), so the SQL fails, is logged, and the comparison lists nothing.
    pub(crate) async fn cmd_invsnapshot(&mut self, id: u16, sep: &Sep) {
        let sub = sep.a(1);
        if sep.argnum == 0 || sub == "help" {
            let rows: [(&str, &str, &str); 9] = [
                ("#FFFF00", "help", "this menu"),
                (
                    "#00FF00",
                    "capture",
                    "takes snapshot of character inventory",
                ),
                ("#00FF00", "gcount", "returns global snapshot count"),
                (
                    "#00FF00",
                    "gclear",
                    "delete all snapshots - rule<br>delete all snapshots - now",
                ),
                ("#00FF00", "count", "returns character snapshot count"),
                (
                    "#00FF00",
                    "clear",
                    "delete character snapshots - rule<br>delete character snapshots - now",
                ),
                (
                    "#00FF00",
                    "list",
                    "lists entry ids for current character<br>limits to count",
                ),
                ("#00FF00", "parse", "displays slots and items in snapshot"),
                ("#00FF00", "compare", "compares inventory against snapshot"),
            ];
            let mut text = String::from(
                "<table><tr><td><c \"#FFFFFF\">Usage:</td><td></td>\
                 <td>#invsnapshot arguments<br>(<c \"#00FF00\">required <c \"#FFFF00\">optional<c \"#FFFFFF\">)</td></tr>",
            );
            for (color, word, what) in rows {
                let arg = match word {
                    "gclear" | "clear" => "<c \"#FFFF00\"><br>now",
                    "list" => "<br><c \"#FFFF00\">count",
                    "parse" | "compare" => "<c \"#00FF00\">tstmp",
                    _ => "",
                };
                text.push_str(&format!(
                    "<tr><td><c \"{color}\">{word}</td><td>{arg}</td><td><c \"#AAAAAA\">{what}</td></tr>"
                ));
            }
            text.push_str(
                "<tr><td><c \"#00FF00\">restore</td><td><c \"#00FF00\">tstmp</td>\
                 <td><c \"#AAAAAA\">restores slots and items in snapshot</td></tr></table>",
            );
            self.send_popup(id, "Inventory Snapshot Argument Help Menu", &text);
            return;
        }
        let table = self.db.t("inventory_snapshots");
        let now = crate::unix_now();
        let days = i64::from(self.rules.i("Character:InvSnapshotHistoryD"));
        if sub == "gcount" {
            let n = self.scalar(format!("SELECT COUNT(*) FROM {table}")).await;
            self.gm_msg(
                id,
                &format!(
                    "There {} {n} inventory snapshot{}.",
                    if n == 1 { "is" } else { "are" },
                    if n == 1 { "" } else { "s" }
                ),
            );
            return;
        }
        if sub == "gclear" {
            let now_flag = sep.a(2) == "now";
            let cut = if now_flag { now } else { now - days * 86400 };
            if !self
                .gm_write(
                    id,
                    &format!("DELETE FROM {table} WHERE `time_index` <= {cut}"),
                )
                .await
            {
                return;
            }
            self.gm_msg(
                id,
                &if now_flag {
                    "Inventory snapshots cleared using current time.".to_string()
                } else {
                    format!(
                        "Inventory snapshots cleared using RuleI(Character, InvSnapshotHistoryD) ({days} day{}).",
                        if days == 1 { "" } else { "s" }
                    )
                },
            );
            return;
        }
        let Some(Tgt::Client(t)) = self.gm_target(id) else {
            self.gm_msg(id, "Target must be a client.");
            return;
        };
        let (cid, tname) = {
            let Some(c) = self.entity.clients.get(&t) else {
                return;
            };
            (c.character_id, eq_db_repos::latin1_decode(&c.name))
        };
        let interval = self.rules.i("Character:InvSnapshotMinIntervalM");
        let retry = self.rules.i("Character:InvSnapshotMinRetryM");
        let plural = |n: i64| if n == 1 { "" } else { "s" };
        match sub.as_str() {
            "capture" => {
                if !self.gm_saves_written(id).await {
                    return;
                }
                let db = self.db.clone();
                let ok = match db.conn().await {
                    Ok(mut c) => db.save_character_inv_snapshot(&mut c, cid).await.is_ok(),
                    Err(_) => false,
                };
                let m = if ok { interval } else { retry };
                if let Some(c) = self.cl(t) {
                    c.epp.next_invsnapshot_time = (now as u32).wrapping_add(m as u32 * 60);
                }
                self.gm_msg(
                    id,
                    &if ok {
                        format!(
                            "Successful inventory snapshot taken of {tname} - setting next interval for {m} minute{}.",
                            plural(i64::from(m))
                        )
                    } else {
                        format!(
                            "Failed to take inventory snapshot of {tname} - retrying in {m} minute{}.",
                            plural(i64::from(m))
                        )
                    },
                );
            }
            "count" => {
                let n = self
                    .scalar(format!(
                        "SELECT COUNT(*) FROM (SELECT * FROM {table} a WHERE `charid` = {cid} GROUP BY `time_index`) b"
                    ))
                    .await;
                self.gm_msg(
                    id,
                    &format!(
                        "{tname} (id: {cid}) has {n} inventory snapshot{}.",
                        plural(n)
                    ),
                );
            }
            "clear" => {
                let now_flag = sep.a(2) == "now";
                let cut = if now_flag { now } else { now - days * 86400 };
                if !self
                    .gm_write(
                        id,
                        &format!(
                            "DELETE FROM {table} WHERE `charid` = {cid} AND `time_index` <= {cut}"
                        ),
                    )
                    .await
                {
                    return;
                }
                self.gm_msg(
                    id,
                    &if now_flag {
                        format!("{tname}'s (id: {cid}) inventory snapshots cleared using current time.")
                    } else {
                        format!(
                            "{tname}'s (id: {cid}) inventory snapshots cleared using RuleI(Character, InvSnapshotHistoryD) ({days} day{}).",
                            plural(days)
                        )
                    },
                );
            }
            "list" => {
                let rows = self
                    .db
                    .raw(&format!(
                        "SELECT `time_index`, COUNT(*) FROM {table} WHERE `charid` = {cid} GROUP BY `time_index` ORDER BY `time_index` DESC"
                    ))
                    .await;
                if rows.is_empty() {
                    self.gm_msg(
                        id,
                        &format!("No inventory snapshots for {tname} (id: {cid})"),
                    );
                    return;
                }
                let mut n: i64 = if sep.is_number(2) {
                    to_int(&sep.a(2))
                } else {
                    0
                };
                if n < 1 || n as usize > rows.len() {
                    n = rows.len() as i64;
                }
                let mut text =
                    String::from("<table><tr><td>Timestamp</td><td>Entry Count</td></tr>");
                for r in rows.iter().take(n as usize) {
                    text.push_str(&format!(
                        "<tr><td>{}</td><td>{}</td></tr>",
                        cell_str(&r[0]),
                        cell_str(&r[1])
                    ));
                }
                text.push_str("</table>");
                self.send_popup(id, &format!("Snapshots for {tname}"), &text);
            }
            "parse" | "compare" | "restore" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, "A timestamp is required to use this option.");
                    return;
                }
                let ts = to_int(&sep.a(2)) as u32;
                let valid = ts != 0
                    && !self
                        .db
                        .raw(&format!(
                            "SELECT * FROM {table} WHERE `charid` = {cid} AND `time_index` = {ts} LIMIT 1"
                        ))
                        .await
                        .is_empty();
                if !valid {
                    self.gm_msg(
                        id,
                        &format!("No inventory snapshots for {tname} (id: {cid}) exist at {ts}."),
                    );
                    return;
                }
                match sub.as_str() {
                    "parse" => self.invsnapshot_parse(id, cid, &tname, ts).await,
                    "compare" => self.invsnapshot_compare(id, cid, &tname, ts).await,
                    _ => {
                        self.invsnapshot_restore(id, t, cid, &tname, ts, interval)
                            .await
                    }
                }
            }
            _ => {}
        }
    }

    async fn invsnapshot_parse(&mut self, id: u16, cid: u32, tname: &str, ts: u32) {
        let rows = self
            .db
            .raw(&format!(
                "SELECT `slotid`, `itemid` FROM {} WHERE `charid` = {cid} AND `time_index` = {ts} ORDER BY `slotid`",
                self.db.t("inventory_snapshots")
            ))
            .await;
        let mut text = String::from("Slot: ItemID - Description<br>");
        for r in &rows {
            let item = to_int(&cell_str(&r[1])) as u32;
            self.load_items(vec![item]).await;
            let name = self.get_item(item).map_or("[error]".to_string(), |i| {
                eq_db_repos::latin1_decode(&crate::pod::cstr(&i.Name))
            });
            let line = format!("{}: {item} - {name}<br>", cell_str(&r[0]));
            if text.len() + line.len() < 4095 {
                text.push_str(&line);
            } else {
                self.gm_msg(id, "Too many snapshot entries to list...");
                break;
            }
        }
        self.send_popup(id, &format!("Snapshot Parse for {tname} @ {ts}"), &text);
    }

    async fn invsnapshot_compare(&mut self, id: u16, cid: u32, tname: &str, ts: u32) {
        let (snap, inv) = (self.db.t("inventory_snapshots"), self.db.t("inventory"));
        let list = |rows: Vec<Vec<Option<Vec<u8>>>>| -> Vec<(i64, u32)> {
            rows.iter()
                .map(|r| (to_int(&cell_str(&r[0])), to_int(&cell_str(&r[1])) as u32))
                .collect()
        };
        // DivergeCharacterInventoryFromInvSnapshot and DivergeCharacterInvSnapshotFromInventory, the SQL as upstream
        let inv_list = list(
            self.db
                .raw(&format!(
                    "SELECT `slotid`, `itemid` FROM `{inv}` WHERE `character_id` = {cid} AND `slotid` NOT IN \
                     (SELECT a.`slotid` FROM `{inv}` a JOIN `{snap}` b USING (`slotid`, `itemid`) \
                      WHERE b.`time_index` = {ts} AND b.`charid` = {cid} AND a.`character_id` = {cid})"
                ))
                .await,
        );
        let snap_list = list(
            self.db
                .raw(&format!(
                    "SELECT slotid, itemid FROM `{snap}` WHERE `time_index` = {ts} AND `charid` = {cid} AND `slotid` NOT IN \
                     (SELECT a.`slotid` FROM `{snap}` a JOIN `{inv}` b USING (`slot_id`, `item_id`) \
                      WHERE a.`time_index` = {ts} AND a.`charid` = {cid} AND b.`character_id` = {cid})"
                ))
                .await,
        );
        let mut text = String::from("Slot: (action) Snapshot -&gt; Inventory<br>");
        let (mut i, mut s) = (0, 0);
        loop {
            let line = match (inv_list.get(i), snap_list.get(s)) {
                (None, None) => break,
                (Some(a), None) => {
                    i += 1;
                    format!("{}: (delete) [empty] -&gt; {}<br>", a.0, a.1)
                }
                (None, Some(b)) => {
                    s += 1;
                    format!("{}: (insert) {} -&gt; [empty]<br>", b.0, b.1)
                }
                (Some(a), Some(b)) if a.0 < b.0 => {
                    i += 1;
                    format!("{}: (delete) [empty] -&gt; {}<br>", a.0, a.1)
                }
                (Some(a), Some(b)) if a.0 > b.0 => {
                    s += 1;
                    format!("{}: (insert) {} -&gt; [empty]<br>", b.0, b.1)
                }
                (Some(a), Some(b)) => {
                    i += 1;
                    s += 1;
                    format!("{}: (replace) {} -&gt; {}<br>", b.0, b.1, a.1)
                }
            };
            if text.len() + line.len() < 4095 {
                text.push_str(&line);
            } else {
                self.gm_msg(id, "Too many comparison entries to list...");
                break;
            }
        }
        self.send_popup(
            id,
            &format!("Snapshot Comparison for {tname} @ {ts}"),
            &text,
        );
    }

    async fn invsnapshot_restore(
        &mut self,
        id: u16,
        t: u16,
        cid: u32,
        tname: &str,
        ts: u32,
        interval: i32,
    ) {
        if !self.gm_saves_written(id).await {
            return;
        }
        let db = self.db.clone();
        let saved = match db.conn().await {
            Ok(mut c) => db.save_character_inv_snapshot(&mut c, cid).await.is_ok(),
            Err(_) => false,
        };
        if !saved {
            self.gm_msg_red26(
                id,
                &format!("Failed to take pre-restore inventory snapshot of {tname} (id: {cid})."),
            );
            return;
        }
        if let Some(c) = self.cl(t) {
            c.epp.next_invsnapshot_time =
                (crate::unix_now() as u32).wrapping_add(interval as u32 * 60);
        }
        let (snap, inv) = (self.db.t("inventory_snapshots"), self.db.t("inventory"));
        let ok = self
            .db
            .raw_ok(&format!("DELETE FROM `{inv}` WHERE `character_id` = {cid}"))
            .await
            .is_some()
            && self
                .db
                .raw_ok(&format!(
                    "INSERT INTO `{inv}` (`character_id`, `slot_id`, `item_id`, `charges`, `color`, `augment_one`, \
                     `augment_two`, `augment_three`, `augment_four`, `augment_five`, `augment_six`, `instnodrop`, \
                     `custom_data`, `ornament_icon`, `ornament_idfile`, `ornament_hero_model`, `guid`) \
                     SELECT `charid`, `slotid`, `itemid`, `charges`, `color`, `augslot1`, `augslot2`, `augslot3`, \
                     `augslot4`, `augslot5`, `augslot6`, `instnodrop`, `custom_data`, `ornamenticon`, \
                     `ornamentidfile`, `ornament_hero_model`, `guid` FROM `{snap}` \
                     WHERE `charid` = {cid} AND `time_index` = {ts}"
                ))
                .await
                .is_some();
        if ok {
            // cannot delete all valid item slots from the client, so it is kicked
            if let Some(c) = self.cl(t) {
                c.world_kick();
            }
            self.gm_msg(
                id,
                &format!("Successfully applied snapshot {ts} to {tname}'s (id: {cid}) inventory."),
            );
        } else {
            self.gm_msg_red26(
                id,
                &format!("Failed to apply snapshot {ts} to {tname}'s (id: {cid}) inventory."),
            );
        }
    }
}

const ITEM_TYPE_AUG_SOLVENT: u8 = 55;
const BAG_TYPE_AUG_SEALER: i32 = 53;
const AUGMENT_RESTRICTED_STRING: u32 = 5480;

impl Server {
    /// `Object::HandleAugmentation(user, AugmentItem_Struct, worldo)`: the augmentation sealer (a world container, or a
    /// sealer bag of the inventory) with the item to augment and the augment or solvent in it. Raises the item
    /// quest events (`EVENT_AUGMENT_ITEM`, `EVENT_AUGMENT_INSERT`, `EVENT_UNAUGMENT_ITEM`, `EVENT_AUGMENT_REMOVE`) and
    /// `EVENT_AUGMENT_INSERT_CLIENT` (item slot -1); a removal has no player event there and its slot is the C++ `slot`
    /// that stays -1.
    pub(crate) async fn handle_augmentation(
        &mut self,
        id: u16,
        container_slot: i32,
        augment_slot: i32,
        world: bool,
    ) {
        use crate::inventory::chat_color::RED;
        let red = |s: &mut Self, m: &str| {
            if let Some(c) = s.cl(id) {
                c.message(RED, m);
            }
        };
        let container = if world {
            self.world_inst(id).cloned()
        } else {
            let alt = self.rules.i("Inventory:AlternateAugmentationSealer");
            let inst = self
                .entity
                .clients
                .get(&id)
                .and_then(|c| c.items.inv.get(container_slot as i16).cloned());
            match inst {
                Some(i)
                    if i.is_class_bag()
                        && (i32::from(i.item.BagType) == BAG_TYPE_AUG_SEALER
                            || i32::from(i.item.BagType) == alt) =>
                {
                    let found = (0..10u8).filter(|s| i.contents.contains_key(s)).count();
                    if found < 2 {
                        red(self, "Error: Too few items in augmentation container.");
                        return;
                    }
                    if found > 2 {
                        red(self, "Error: Too many items in augmentation container.");
                        return;
                    }
                    Some(i)
                }
                _ => None,
            }
        };
        let Some(container) = container else {
            crate::log!(
                Error,
                "Player tried to augment an item without a container set"
            );
            red(self, "Error: This item is not a container!");
            return;
        };
        let (Some(c0), Some(c1)) = (container.contents.get(&0), container.contents.get(&1)) else {
            if !container.contents.contains_key(&0) {
                red(self, "Error: No item in the first slot of sealer.");
            }
            if !container.contents.contains_key(&1) {
                red(self, "Error: No item in the second slot of sealer.");
            }
            return;
        };
        let (mut tobe, with) = match (c0.is_augmentable(), c1.is_augmentable()) {
            (true, false) => (c0.clone(), c1.clone()),
            (false, true) => (c1.clone(), c0.clone()),
            _ => {
                red(
                    self,
                    "Error: There must be 1 augmentable item in the sealer.",
                );
                return;
            }
        };
        if self.rules.b("Inventory:EnforceAugmentRestriction")
            && crate::inventory::is_augment_restricted(tobe.item.ItemType, with.item.AugRestrict)
        {
            if let Some(c) = self.cl(id) {
                c.message_string(RED, AUGMENT_RESTRICTED_STRING);
            }
            return;
        }
        if !self.rules.b("Inventory:AllowMultipleOfSameAugment")
            && tobe.contains_augment_by_id(with.item.ID)
        {
            red(
                self,
                "Error: Cannot put multiple of the same augment in an item.",
            );
            return;
        }
        let mut push: Vec<ItemInstance> = vec![];
        if augment_slot == -1 {
            let allow_invisible = self.rules.b("Items:AugmentItemAllowInvisibleAugments");
            let slot = tobe.available_augment_slot(with.item.AugType as i32, allow_invisible);
            if slot != -1 && tobe.available_wear_slot(with.item.Slots) {
                tobe.put_augment(slot as u8, with.clone());
                if let Some(aug) = tobe.augment(slot as u8).cloned() {
                    self.quest_augment_insert(id, &tobe, &aug, slot as u32, -1);
                }
                push.push(tobe.clone());
            } else {
                red(self, "Error: No available slot for augment.");
                return;
            }
        } else {
            let is_solvent = with.item.ItemType == ITEM_TYPE_AUG_SOLVENT;
            if !is_solvent && with.item.ItemType != 56 {
                crate::log!(
                    Error,
                    "Player tried to remove an augment without a solvent or distiller"
                );
                red(
                    self,
                    "Error: Missing an augmentation solvent or distiller for removing this augment.",
                );
                return;
            }
            let idx = augment_slot as u8;
            if let Some(aug) = tobe.augment(idx)
                && !is_solvent
                && with.item.ID != aug.item.AugDistiller
            {
                crate::log!(
                    Error,
                    "Player tried to safely remove an augment with the wrong distiller"
                );
                red(
                    self,
                    "Error: Wrong augmentation distiller for safely removing this augment.",
                );
                return;
            }
            if let Some(aug) = tobe.augment(idx).cloned() {
                self.quest_augment_remove(id, &tobe, &aug, u32::MAX, -1, is_solvent, false);
            }
            let old = tobe.remove_augment(idx);
            push.push(tobe.clone());
            if !is_solvent && let Some(o) = old {
                push.push(o);
            }
        }
        // the sealer is emptied: the world container clears, an inventory sealer loses its two items
        if world {
            let obj = self.tradeskills.objects.get(&id).map_or(0, |w| w.id);
            self.clear_world_container(id, obj).await;
        } else {
            self.delete_container_items(id, container_slot as i16, &(0..10u8).collect::<Vec<_>>())
                .await;
        }
        // pushed after the deletes, because of lore items
        for i in push {
            self.push_item_on_cursor(id, i, true).await;
        }
    }

    /// #augmentitem: the C++ passes `container_slot` 1000 and `augment_slot` -1, and only acts on an open tradeskill object
    pub(crate) async fn cmd_augmentitem(&mut self, id: u16) {
        if self.tradeskills.objects.contains_key(&id) {
            self.handle_augmentation(id, 1000, -1, true).await;
        }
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

    #[tokio::test]
    async fn small_show_and_set_commands() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#set name").await,
            ["Usage: #set name [Name]"]
        );
        // no target: the C++ answers nothing
        assert!(run(&mut s, a, "#set name Fluffy").await.is_empty());
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(b);
        let r = run(&mut s, a, "#set name abc").await;
        assert!(r[0].starts_with("Unable to rename "), "{r:?}");
        let r = run(&mut s, a, "#set name Aaabbb").await;
        assert!(r[0].starts_with("Unable to rename "), "{r:?}");
        assert_eq!(
            run(&mut s, a, "#show proximity").await,
            ["You must target an NPC to use this command."]
        );
        let r = run(&mut s, a, "#show zone_points").await;
        assert_eq!(r[0], "Listing zone points...");
        let n = s.spawn_node_npc("ZonePoint To [x]", "", [1.0, 2.0, 3.0, 0.0], true);
        assert_eq!(s.entity.npcs[&n].race, 2254);
        run(&mut s, a, "#show zone_points").await;
        assert!(s.entity.npcs[&n].p_depop);
    }

    /// #show proximity marks the four corners of the target's box with node NPCs, and a second run replaces them
    #[tokio::test]
    async fn show_proximity_marks_the_box_corners() {
        let (mut s, a, _b) = gm();
        let n = s.spawn_node_npc("Guard", "", [10.0, 20.0, 3.0, 64.0], false);
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(n);
        // no box set: nothing is drawn
        run(&mut s, a, "#show proximity").await;
        let markers = |s: &crate::Server| {
            s.entity
                .npcs
                .values()
                .filter(|m| m.name.starts_with(b"Proximity") && !m.p_depop)
                .map(|m| (m.position[0], m.position[1], m.position[2]))
                .collect::<Vec<_>>()
        };
        assert!(markers(&s).is_empty());
        s.quest_prox.npcs.insert(
            n,
            crate::quest_prox::Prox {
                min: [0.0, 5.0, -1.0],
                max: [30.0, 40.0, 9.0],
                say: false,
            },
        );
        for _ in 0..2 {
            run(&mut s, a, "#show proximity").await;
            let mut m = markers(&s);
            m.sort_by(|p, q| p.partial_cmp(q).unwrap());
            assert_eq!(
                m,
                [
                    (0.0, 5.0, 3.0),
                    (0.0, 40.0, 3.0),
                    (30.0, 5.0, 3.0),
                    (30.0, 40.0, 3.0)
                ]
            );
        }
    }

    #[tokio::test]
    async fn devtools_and_appearance_effects() {
        let (mut s, a, _b) = gm();
        let r = run(&mut s, a, "#devtools").await;
        assert_eq!(r[1], "Developer Tools Menu");
        assert!(
            r.iter().any(|l| l.starts_with("Current Expansion | ")),
            "{r:?}"
        );
        let r = run(&mut s, a, "#devtools window disable").await;
        assert!(
            r.iter()
                .any(|l| l == "Toggle Window | Enable (#devtools window enable)")
        );
        assert!(!s.entity.clients[&a].display_mob_info_window);
        assert_eq!(run(&mut s, a, "#appearanceeffects").await.len(), 4);
        assert_eq!(
            run(&mut s, a, "#appearanceeffects view").await,
            ["You have no appearance effects."]
        );
        let r = run(&mut s, a, "#appearanceeffects set 5 2").await;
        assert_eq!(
            r,
            ["Appearance Effect ID 5 in slot ID 2 has been set for yourself."]
        );
        assert_eq!(s.entity.clients[&a].appearance_effects[0], (5, 2));
        let r = run(&mut s, a, "#appearanceeffects view").await;
        assert_eq!(r[0], "Effect 0 | ID: 5 Slot: 2");
        run(&mut s, a, "#appearanceeffects remove").await;
        assert_eq!(s.entity.clients[&a].appearance_effects[0], (0, 0));
    }

    #[tokio::test]
    async fn profanity_usage_and_short_words() {
        let (mut s, a, _b) = gm();
        assert_eq!(run(&mut s, a, "#profanity").await.len(), 5);
        assert_eq!(run(&mut s, a, "#profanity add").await.len(), 1);
        // the test database has no profanity_list rows to write: a two letter word is refused before SQL
        assert_eq!(
            run(&mut s, a, "#profanity add ab").await,
            ["Could not add 'ab' to the profanity list."]
        );
    }

    #[tokio::test]
    async fn mass_edit_commands_without_matches() {
        let (mut s, a, _b) = gm();
        assert_eq!(
            run(&mut s, a, "#editmassrespawn usage").await,
            ["#editmassrespawn [exact_match: =]npc_type_name new_respawn_seconds (apply)"]
        );
        assert_eq!(
            run(&mut s, a, "#editmassrespawn bat 600").await,
            ["Found (0) NPC's that match this search..."]
        );
        assert_eq!(
            run(&mut s, a, "#spawneditmass bat").await,
            ["Usage: #spawneditmass [Search Criteria] [Edit Option] [Edit Value] [Apply]"]
        );
        assert_eq!(
            run(&mut s, a, "#spawneditmass bat name x").await,
            [
                "The only edit option currently implemented is \"respawn_time\", more will be added in the future."
            ]
        );
        let r = run(&mut s, a, "#spawneditmass bat respawn_time 60").await;
        assert_eq!(r[0], "Spawn Edit Mass (Searching)");
        assert_eq!(
            r[1],
            "No NPC Spawn2 entries were found matching 'bat' in this zone."
        );
        let r = run(&mut s, a, "#npceditmass nosuch x level 5").await;
        assert!(
            r[0].starts_with("You must specify a valid search column. [nosuch] is not valid"),
            "{r:?}"
        );
    }

    #[tokio::test]
    async fn lootsim_usage_and_unknown_npc() {
        let (mut s, a, _b) = gm();
        assert_eq!(
            run(&mut s, a, "#lootsim 1 2").await,
            ["Usage: #lootsim [npc_type_id] [loottable_id] [iterations] [loot_log_enabled=0]"]
        );
        assert_eq!(
            run(&mut s, a, "#lootsim 99999999 2 5").await,
            ["Failed to spawn NPC ID 99999999."]
        );
    }

    #[tokio::test]
    async fn bugs_and_parcels_usage() {
        let (mut s, a, _b) = gm();
        assert_eq!(run(&mut s, a, "#bugs").await.len(), 5);
        assert_eq!(
            run(&mut s, a, "#bugs close x").await,
            ["Usage: #bugs close [Bug ID] - Close a Bug Report by ID"]
        );
        assert_eq!(
            run(&mut s, a, "#bugs view 7").await,
            ["Bug ID 7 does not exist or is invalid."]
        );
        assert_eq!(
            run(&mut s, a, "#bugs search").await,
            ["Usage: #bugs search [Search Criteria] - Search for Bug Reports"]
        );
        assert_eq!(
            run(&mut s, a, "#bugs search crash").await,
            ["No Bug Reports were found matching 'crash'."]
        );
        assert_eq!(run(&mut s, a, "#parcels").await.len(), 4);
        assert_eq!(run(&mut s, a, "#parcels add Bob 1").await.len(), 4);
        let r = run(&mut s, a, "#parcels listmemory Nobody").await;
        assert!(
            r[0].starts_with("Player Nobody could not be found in this zone."),
            "{r:?}"
        );
        assert_eq!(
            run(&mut s, a, "#parcels listdb").await,
            [
                "Usage: #parcels listdb [Character Name]",
                "You must provide a player name."
            ]
        );
    }

    /// `Client::InterrogateInventory`: the header and the closing lines are `Chat::Default` (1), the item lines `Chat::Gray` (6);
    /// the Rust zone sent all of them white (0).
    #[tokio::test]
    async fn the_interrogation_report_uses_the_default_and_gray_colours() {
        let (mut s, a, _b) = gm();
        s.command_dispatch(a, b"#interrogateinv", false).await;
        let out: Vec<Vec<u8>> = s
            .entity
            .clients
            .get_mut(&a)
            .unwrap()
            .outbox
            .drain(..)
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg)
            .map(|(_, d)| d)
            .collect();
        // SpecialMesg: three bytes, then the message type
        let color = |d: &[u8]| u32::from_le_bytes([d[3], d[4], d[5], d[6]]);
        assert!(out.len() >= 3);
        assert_eq!(color(&out[0]), 1);
        assert_eq!(color(&out[out.len() - 1]), 1);
        assert_eq!(color(&out[out.len() - 2]), 1);
        assert!(
            out[1..out.len() - 2].iter().all(|d| color(d) == 6),
            "item lines are gray"
        );
    }

    #[tokio::test]
    async fn evolving_items_interrogate_and_copy() {
        let (mut s, a, _b) = gm();
        assert_eq!(run(&mut s, a, "#evolve").await.len(), 2);
        assert_eq!(
            run(&mut s, a, "#evolve item 5").await,
            ["Item 5 could not be found in your inventory."]
        );
        let r = run(&mut s, a, "#evolve target").await;
        assert_eq!(r, ["Worn Items", "Personal Items"]);
        let r = run(&mut s, a, "#interrogateinv").await;
        assert!(r[0].contains("error state: FALSE"), "{r:?}");
        assert_eq!(r.last().unwrap(), "--- End of Interrogation Report ---");
        assert!(
            run(&mut s, a, "#interrogateinv log silent")
                .await
                .is_empty()
        );
        assert_eq!(
            run(&mut s, a, "#copycharacter a b").await,
            [
                "Usage: #copycharacter [source_character_name] [destination_character_name] [destination_account_name]"
            ]
        );
        assert_eq!(
            run(&mut s, a, "#copycharacter Nobody Newone acct").await,
            ["Character Copy [Nobody] to [Newone] via account [acct] [Failed]"]
        );
    }

    #[tokio::test]
    async fn advnpcspawn_and_invsnapshot() {
        let (mut s, a, b) = gm();
        assert_eq!(run(&mut s, a, "#advnpcspawn").await.len(), 10);
        // editbox is the usage word, the C++ matches editgroup: editbox is an unknown word
        assert_eq!(
            run(&mut s, a, "#advnpcspawn editbox 1 2 3 4 5 6 7")
                .await
                .len(),
            10
        );
        assert_eq!(
            run(&mut s, a, "#advnpcspawn editgroup 1 2").await,
            [
                "Usage: #advnpcspawn editbox [Spawngroup ID] [Distance] [Minimum X] [Maximum X] [Minimum Y] [Maximum Y] [Delay]"
            ]
        );
        assert_eq!(
            run(&mut s, a, "#advnpcspawn clearbox").await,
            ["Usage: #advnpcspawn clearbox [Spawngroup ID]"]
        );
        assert_eq!(
            run(&mut s, a, "#advnpcspawn deletespawn").await,
            ["You must target an NPC to use this command."]
        );
        let n = s.add_npc(npc(1));
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(n);
        assert_eq!(
            run(&mut s, a, "#advnpcspawn deletespawn").await,
            ["Failed to delete spawn because NPC has no Spawn2."]
        );
        assert_eq!(
            run(&mut s, a, "#advnpcspawn setversion x").await,
            ["Usage: #advnpcspawn setversion [Version]"]
        );
        // the help menu is a popup, a gcount needs the database
        assert!(run(&mut s, a, "#invsnapshot").await.is_empty());
        s.entity.clients.get_mut(&a).unwrap().combat.target = None;
        assert_eq!(
            run(&mut s, a, "#invsnapshot count").await,
            ["Target must be a client."]
        );
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(b);
        assert_eq!(
            run(&mut s, a, "#invsnapshot parse").await,
            ["A timestamp is required to use this option."]
        );
        let r = run(&mut s, a, "#invsnapshot restore 5").await;
        assert!(r[0].contains("exist at 5."), "{r:?}");
    }
}

#[cfg(test)]
mod dev_tools_tests {
    /// Client::SetDevToolsEnabled: off writes `<account>-dev-tools-disabled` = "true", which the zone entry reads
    /// back; on deletes it. Before, the menu switch lasted only for the session.
    #[tokio::test]
    async fn dev_tools_switch_is_kept_in_the_account_bucket() {
        use crate::itest::*;
        with_scratch(&[("data_buckets", "id = 0")], |db| async move {
            let (mut s, _rx) = server(0, db.clone(), vec![]);
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.account_id = 900_123;
            let id = s.entity.add_client(c);
            s.set_dev_tools_enabled(id, false).await;
            assert!(!s.entity.clients[&id].dev_tools_enabled);
            assert!(s.dev_tools_disabled(900_123).await);
            s.set_dev_tools_enabled(id, true).await;
            assert!(!s.dev_tools_disabled(900_123).await);
        })
        .await;
    }
}

#[cfg(test)]
mod failed_write_tests {
    use crate::gmcmd_rest::tests::{gm, run};
    use mysql_async::prelude::Queryable;

    /// A command whose write failed does not say it worked.
    #[tokio::test]
    async fn a_bug_delete_that_fails_is_not_reported_as_done() {
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        crate::itest::with_scratch(&[("bug_reports", "")], |db| async move {
            let (mut s, a, _) = gm();
            s.db = db.clone();
            let t = db.t("bug_reports");
            let mut c = db.conn().await.unwrap();
            for q in [
                format!("INSERT INTO {t} (id) VALUES (1)"),
                format!(
                    "CREATE TRIGGER zz_bug BEFORE DELETE ON {t} FOR EACH ROW SIGNAL SQLSTATE '45000'"
                ),
            ] {
                c.query_drop(q).await.unwrap();
            }
            assert_eq!(
                run(&mut s, a, "#bugs delete 1").await,
                ["That failed: the database could not be written. See the server log."]
            );
        })
        .await;
    }
}
