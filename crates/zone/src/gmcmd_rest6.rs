//! #list (zone/gm_commands/list.cpp, upstream 1d9cb5c): npcs, players, corpses, doors and objects (bots are
//! not ported). The Goto and Kill saylinks are plain text.

use crate::Server;
use crate::gmcmd::{Sep, to_float, to_int};
use crate::gmcmd_cmds::Tgt;

struct Entry {
    entity_id: u16,
    name: String,
    unique_id: u32,
    pos: [f32; 3],
}

impl Server {
    pub(crate) async fn run_command_rest6(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_list" => self.cmd_list(id, sep),
            "command_feature" => self.cmd_feature(id, sep),
            "command_modifynpcstat" => self.cmd_modifynpcstat(id, sep),
            "command_npcloot" => self.cmd_npcloot(id, sep),
            _ => return false,
        }
        true
    }

    fn cmd_list(&mut self, id: u16, sep: &Sep) {
        const USAGE: [&str; 2] = [
            "Usage: #list [bots|corpses|doors|npcs|objects|players] [search]",
            "Example: #list npcs (Blank for all)",
        ];
        if sep.argnum == 0 {
            for m in USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        let kill = self.gm_commands.status_of("kill").unwrap_or(i16::MAX);
        let can_kill = self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.admin >= kill);
        let kind = sep.a(1).to_lowercase();
        let (search_type, unique_type) = match kind.as_str() {
            "bots" => ("bot", "Bot ID"),
            "corpses" => ("corpse", "Corpse ID"),
            "doors" => ("door", "Door ID"),
            "npcs" => ("NPC", "NPC ID"),
            "objects" => ("object", "Object ID"),
            "players" => ("player", "Character ID"),
            _ => {
                for m in USAGE {
                    self.gm_msg(id, m);
                }
                return;
            }
        };
        let search = sep.a(2).to_lowercase();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        let mut all: Vec<Entry> = vec![];
        match kind.as_str() {
            "corpses" => {
                for (&i, c) in &self.entity.corpses {
                    all.push(Entry {
                        entity_id: i,
                        name: text(&crate::pod::cstr(&c.spawn.spawn.name)),
                        unique_id: c.player.as_ref().map_or(0, |p| p.db_id),
                        pos: [c.position[0], c.position[1], c.position[2]],
                    });
                }
            }
            "doors" => {
                for (&i, d) in &self.entity.doors {
                    all.push(Entry {
                        entity_id: i,
                        name: d.row.name.clone(),
                        unique_id: d.row.doorid as u32,
                        pos: [d.row.pos_x, d.row.pos_y, d.row.pos_z],
                    });
                }
            }
            "npcs" => {
                // `if (!entity->IsNPC()) continue;`: no bot (list.cpp:169)
                for (&i, n) in self.entity.npcs.iter().filter(|(_, n)| n.bot.is_none()) {
                    all.push(Entry {
                        entity_id: i,
                        name: text(&n.name),
                        unique_id: n.npc_type.npc_id,
                        pos: [n.position[0], n.position[1], n.position[2]],
                    });
                }
            }
            "objects" => {
                for (&i, o) in &self.entity.objects {
                    let data = o.data;
                    all.push(Entry {
                        entity_id: i,
                        name: text(&crate::pod::cstr(&data.object_name)),
                        unique_id: o.db_id,
                        pos: [data.x, data.y, data.z],
                    });
                }
            }
            "players" => {
                for (&i, c) in &self.entity.clients {
                    all.push(Entry {
                        entity_id: i,
                        name: text(&c.name),
                        unique_id: c.character_id,
                        pos: [c.position[0], c.position[1], c.position[2]],
                    });
                }
            }
            _ => {}
        }
        let entity_count = all.len();
        let mut found: Vec<Entry> = all
            .into_iter()
            .filter(|e| search.is_empty() || e.name.to_lowercase().contains(&search))
            .collect();
        if found.is_empty() {
            let m = if search.is_empty() {
                String::new()
            } else {
                format!(" matching '{search}'")
            };
            self.gm_msg(id, &format!("Could not find any {search_type}{m}."));
            return;
        }
        // upstream's comparator: by entity id when both have one, else by unique id
        found.sort_by(|a, b| {
            if a.entity_id != 0 && b.entity_id != 0 {
                a.entity_id.cmp(&b.entity_id)
            } else {
                a.unique_id.cmp(&b.unique_id)
            }
        });
        let killable = can_kill && matches!(kind.as_str(), "bots" | "npcs" | "players");
        for e in &found {
            let ent = if e.entity_id != 0 {
                format!(" | ID {}", e.entity_id)
            } else {
                String::new()
            };
            let uni = if e.unique_id != 0 {
                format!(" | {unique_type} {}", e.unique_id)
            } else {
                String::new()
            };
            let k = if killable {
                format!(" [#kill {}] |", e.entity_id)
            } else {
                String::new()
            };
            self.gm_msg(
                id,
                &format!(
                    "| [#goto {:.2} {:.2} {:.2}]{ent}{uni} | {} |{k}",
                    e.pos[0], e.pos[1], e.pos[2], e.name
                ),
            );
        }
        let n = found.len();
        let m = if search.is_empty() {
            String::new()
        } else {
            format!(" matching '{search}'")
        };
        self.gm_msg(
            id,
            &format!(
                "Found {n} {search_type}{}{m}, {entity_count} total.",
                if n != 1 { "s" } else { "" }
            ),
        );
    }

    /// #feature (and its #size alias): the changed field goes out with SendIllusionPacket (upstream uses
    /// SetFaceAppearance for the face-only changes: the packet differs, the effect is the same here)
    fn cmd_feature(&mut self, id: u16, sep: &Sep) {
        use crate::illusion::Appearance;
        const LINES: [&str; 14] = [
            "Usage: #feature beard [Beard] - Change your or your target's Beard",
            "Usage: #feature beardcolor [Beard Color] - Change your or your target's Beard Color",
            "Usage: #feature details [Details] - Change your or your target's Drakkin Details",
            "Usage: #feature eyes [Eye Color] - Change your or your target's Eyes",
            "Usage: #feature face [Face] - Change your or your target's Face",
            "Usage: #feature gender [Gender] - Change your or your target's Gender",
            "Usage: #feature hair [Hair] - Change your or your target's Hair",
            "Usage: #feature haircolor [Hair Color] - Change your or your target's Hair Color",
            "Usage: #feature helm [Helmet Texture] - Change your or your target's Helmet Texture",
            "Usage: #feature heritage [Heritage] - Change your or your target's Drakkin Heritage",
            "Usage: #feature race [Race ID] - Change your or your target's Race",
            "Usage: #feature size [Size] - Change your or your target's Size (Valid values are 0 to 255, decimal increments are allowed.)",
            "Usage: #feature tattoo [Tattoo] - Change your or your target's Drakkin Tattoos",
            "Usage: #feature texture [Texture] - Change your or your target's Texture",
        ];
        let usage = |s: &mut Self| {
            for m in LINES {
                s.gm_msg(id, m);
            }
            s.gm_msg(
                id,
                "Note: All features are temporary. If your target is an NPC, you can save these features to the database using #npcedit featuresave.",
            );
        };
        let size_alias = sep.a(0).contains("#size");
        let arguments = sep.argnum;
        if (arguments < 2 || !sep.is_number(2)) && !size_alias {
            usage(self);
            return;
        }
        let t = self.gm_target(id).unwrap_or(Tgt::Client(id));
        let sub = if size_alias {
            "size".to_string()
        } else {
            sep.a(1).to_lowercase()
        };
        let known = [
            "beard",
            "beardcolor",
            "details",
            "eyes",
            "face",
            "gender",
            "hair",
            "haircolor",
            "helm",
            "heritage",
            "race",
            "size",
            "tattoo",
            "texture",
        ];
        if !known.contains(&sub.as_str()) {
            usage(self);
            return;
        }
        let race = match t {
            Tgt::Client(i) => self.entity.clients.get(&i).map_or(0, |c| c.race),
            Tgt::Npc(i) => self.entity.npcs.get(&i).map_or(0, |n| n.race),
        };
        let u8v = |i: usize| to_int(&sep.a(i)) as u8;
        let mut a = Appearance::default();
        let (name, shown): (&str, String);
        match sub.as_str() {
            "beard" => {
                a.beard = u8v(2);
                (name, shown) = ("Beard", a.beard.to_string());
            }
            "beardcolor" => {
                a.beard_color = u8v(2);
                (name, shown) = ("Beard Color", a.beard_color.to_string());
            }
            "eyes" => {
                a.eye_color_one = u8v(2);
                (name, shown) = ("Eyes", a.eye_color_one.to_string());
            }
            "face" => {
                a.face = u8v(2);
                (name, shown) = ("Face", a.face.to_string());
            }
            "gender" => {
                a.gender_id = u8v(2);
                (name, shown) = ("Gender", a.gender_id.to_string());
            }
            "hair" => {
                a.hair = u8v(2);
                (name, shown) = ("Hair", a.hair.to_string());
            }
            "haircolor" => {
                a.hair_color = u8v(2);
                (name, shown) = ("Hair Color", a.hair_color.to_string());
            }
            "helm" => {
                a.helmet_texture = u8v(2);
                (name, shown) = ("Helmet Texture", a.helmet_texture.to_string());
            }
            "race" => {
                a.race_id = to_int(&sep.a(2)) as u16;
                (name, shown) = ("Race", (a.race_id as u8).to_string());
            }
            "texture" => {
                a.texture = u8v(2);
                (name, shown) = ("Texture", a.texture.to_string());
            }
            "size" => {
                let arg = if size_alias { 1 } else { 2 };
                // command_feature: the `#size` alias always says the usage line first. Before, it did not.
                // shortcut: a `#size` argument that is not a float sets 0 here, upstream keeps the target's size
                // (Strings::IsFloat gate); upgrade when a scenario needs it
                if size_alias {
                    self.gm_msg(
                        id,
                        "Usage: #feature size [Size] - Change your or your target's Size temporarily (Valid values are 0 to 255, decimal increments are allowed.)",
                    );
                }
                let size = to_float(&sep.a(arg));
                if !(0.0..=255.0).contains(&size) {
                    self.gm_msg(
                        id,
                        "Usage: #feature size [Size] - Change your or your target's Size temporarily (Valid values are 0 to 255, decimal increments are allowed.)",
                    );
                    return;
                }
                a.size = size;
                (name, shown) = ("Size", format!("{size:.2}"));
            }
            // the Drakkin features
            _ => {
                if race != 522 {
                    self.gm_msg(id, "You must target a Drakkin to use this command.");
                    return;
                }
                let v = u32::from(u8v(2));
                match sub.as_str() {
                    "details" => {
                        a.drakkin_details = v;
                        (name, shown) = ("Drakkin Details", v.to_string());
                    }
                    "heritage" => {
                        a.drakkin_heritage = v;
                        (name, shown) = ("Drakkin Heritage", v.to_string());
                    }
                    _ => {
                        a.drakkin_tattoo = v;
                        (name, shown) = ("Drakkin Tattoos", v.to_string());
                    }
                }
            }
        }
        self.send_illusion(t.id(), &a);
        let d = self.target_desc(id, t, false);
        self.gm_msg(id, &format!("{name} set for {d} to {shown}."));
    }

    fn cmd_modifynpcstat(&mut self, id: u16, sep: &Sep) {
        let list = |s: &mut Self| {
            for (k, d) in MODIFY_NPC_STATS {
                s.gm_msg(
                    id,
                    &format!("Usage: #modifynpcstat {k} [Value] - Modifies an NPC's {d}"),
                );
            }
        };
        if sep.argnum == 0 {
            self.gm_msg(id, "Usage: #modifynpcstat [Stat] [Value]");
            list(self);
            return;
        }
        let Some(Tgt::Npc(n)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let (stat, value) = (sep.a(1), sep.a(2));
        if stat.is_empty() || value.is_empty() {
            self.gm_msg(id, "Usage: #modifynpcstat [Stat] [Value]");
            list(self);
            return;
        }
        let Some((_, desc)) = MODIFY_NPC_STATS.iter().find(|(k, _)| *k == stat) else {
            self.gm_msg(id, &format!("Stat '{stat}' does not exist."));
            return;
        };
        // NPC::ModifyNPCStat: the entity variable, then the stat itself
        if let Some(x) = self.entity.npcs.get_mut(&n) {
            x.modify_stat(&stat, &value);
            // stored below
            x.modified_stats.clear();
        }
        self.quest_prox.npc_vars.insert(
            (n, format!("modify_stat_{}", stat.to_lowercase())),
            value.clone(),
        );
        let d = self.target_desc(id, Tgt::Npc(n), false);
        self.gm_msg(id, &format!("Stat Modified | Target: {d}"));
        self.gm_msg(
            id,
            &format!("Stat Modified | Stat: {desc} ({stat}) Value: {value}"),
        );
    }

    /// #npcloot money and remove (add and show are not ported: they need the item link and the loot text)
    fn cmd_npcloot(&mut self, id: u16, sep: &Sep) {
        const USAGE: [&str; 4] = [
            "Usage: #npcloot add [Item ID] [Charges] [Equip] [Augment 1 ID] [Augment 2 ID] [Augment 3 ID] [Augment 4 ID] [Augment 5 ID] [Augment 6 ID] - Adds the specified item to an NPC's loot",
            "Usage: #npcloot money [Platinum] [Gold] [Silver] [Copper] - Set an NPC's current money",
            "Usage: #npcloot remove [All|Item ID] - Remove loot from an NPC by ID or remove all loot",
            "Usage: #npcloot show - Shows target NPC's or Corpse's current loot",
        ];
        let target = self.gm_target(id);
        let corpse = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.combat.target)
            .is_some_and(|t| self.entity.corpses.contains_key(&t));
        if !matches!(target, Some(Tgt::Npc(_))) && !corpse {
            self.gm_msg(
                id,
                "You must target an NPC or a Corpse to use this command.",
            );
            return;
        }
        let sub = sep.a(1).to_lowercase();
        if sep.argnum == 0 || !["add", "money", "remove", "show"].contains(&sub.as_str()) {
            for m in USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        if sub == "show" {
            if let Some(Tgt::Npc(n)) = target {
                self.query_loot_npc(id, n);
            } else if let Some(t) = self.entity.clients.get(&id).and_then(|c| c.combat.target) {
                self.query_loot_corpse(id, t);
            }
            return;
        }
        let Some(Tgt::Npc(n)) = target else {
            if sub == "add" {
                self.gm_msg(id, USAGE[0]);
            } else {
                self.gm_msg(id, "You must target an NPC to use this command.");
            }
            return;
        };
        let d = self.target_desc(id, Tgt::Npc(n), false);
        match sub.as_str() {
            "money" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, USAGE[1]);
                    return;
                }
                let clamp = |i: usize| -> u32 {
                    if sep.is_number(i) {
                        to_int(&sep.a(i)).clamp(0, 65535) as u32
                    } else {
                        0
                    }
                };
                let (p, g, s, c) = (clamp(2), clamp(3), clamp(4), clamp(5));
                if let Some(x) = self.entity.npcs.get_mut(&n) {
                    x.loot_coin.platinum = p;
                    x.loot_coin.gold = g;
                    x.loot_coin.silver = s;
                    x.loot_coin.copper = c;
                }
                let text = if p | g | s | c != 0 {
                    Self::money_text(p.into(), g.into(), s.into(), c.into())
                } else {
                    "no money".to_string()
                };
                self.gm_msg(id, &format!("{d} now has {text}."));
            }
            "remove" => {
                let all = sep.a(2).eq_ignore_ascii_case("all");
                // NPC::GetLootList: each item id of the loot once, in list order
                let ids: Vec<u32> = if all {
                    let mut v: Vec<u32> = vec![];
                    if let Some(x) = self.entity.npcs.get(&n) {
                        for i in &x.loot_items {
                            if !v.contains(&i.item_id) {
                                v.push(i.item_id);
                            }
                        }
                    }
                    v
                } else if sep.is_number(2) {
                    vec![to_int(&sep.a(2)) as u32]
                } else {
                    self.gm_msg(id, USAGE[2]);
                    return;
                };
                let mut total = 0usize;
                for item_id in ids {
                    let Some(x) = self.entity.npcs.get_mut(&n) else {
                        return;
                    };
                    let count = x.loot_items.iter().filter(|i| i.item_id == item_id).count();
                    if count > 0 {
                        // NPC::RemoveItem(item_id): the first entry goes
                        if let Some(p) = x.loot_items.iter().position(|i| i.item_id == item_id) {
                            x.loot_items.remove(p);
                        }
                        self.gm_msg(id, &format!("Removed {count} item {item_id} from {d}."));
                        total += count;
                    } else if !all {
                        self.gm_msg(id, &format!("{d} does not have any item {item_id}."));
                    }
                }
                if all {
                    if total == 0 {
                        self.gm_msg(id, &format!("{d} has no items to remove."));
                    } else {
                        self.gm_msg(
                            id,
                            &format!(
                                "{total} Item{} removed from {d}.",
                                if total != 1 { "s" } else { "" }
                            ),
                        );
                    }
                }
            }
            _ => self.gm_msg(
                id,
                &format!("The sub command #npcloot {sub} is not ported yet."),
            ),
        }
    }
}

/// GetModifyNPCStatMap (zone/gm_commands/modifynpcstat.cpp), in std::map (sorted by key) order
pub const MODIFY_NPC_STATS: &[(&str, &str)] = &[
    ("_int", "Intelligence"),
    ("ac", "Armor Class"),
    ("accuracy", "Accuracy"),
    ("aggro", "Aggro"),
    ("agi", "Agility"),
    ("assist", "Assist"),
    ("atk", "Attack"),
    ("attack_count", "Attack Count"),
    ("attack_delay", "Attack Delay"),
    ("attack_speed", "Attack Speed"),
    ("avoidance", "Avoidance"),
    ("cha", "Charisma"),
    ("cr", "Cold Resist"),
    ("dex", "Dexterity"),
    ("dr", "Disease Resist"),
    ("fr", "Fire Resist"),
    ("healscale", "Heal Scale"),
    ("heroic_strikethrough", "Heroic Strikethrough"),
    ("hp_regen", "HP Regen"),
    ("hp_regen_per_second", "HP Regen Per Second"),
    ("int", "Intelligence"),
    ("keeps_sold_items", "Keeps Sold Items"),
    ("level", "Level"),
    ("loottable_id", "Loottable ID"),
    ("mana_regen", "Mana Regen"),
    ("max_hit", "Maximum Damage"),
    ("max_hp", "Maximum Hit Points"),
    ("min_hit", "Minimum Damage"),
    ("mr", "Magic Resist"),
    ("npc_spells_effects_id", "NPC Spells Effects ID"),
    ("npc_spells_id", "NPC Spells ID"),
    ("phr", "Physical Resist"),
    ("pr", "Poison Resist"),
    ("runspeed", "Run Speed"),
    ("see_hide", "See Hide"),
    ("see_improved_hide", "See Improved Hide"),
    ("see_invis", "See Invisible"),
    ("see_invis_undead", "See Invisible vs. Undead"),
    ("slow_mitigation", "Slow Mitigation"),
    ("special_abilities", "Special Abilities"),
    ("special_attacks", "Special Attacks"),
    ("spellscale", "Spell Scale"),
    ("sta", "Stamina"),
    ("str", "Strength"),
    ("trackable", "Trackable"),
    ("wis", "Wisdom"),
];

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn list_players_and_usage() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#list").await.len(), 2);
        assert_eq!(run(&mut s, a, "#feature").await.len(), 15);
        assert_eq!(
            run(&mut s, a, "#feature size 300 x").await,
            [
                "Usage: #feature size [Size] - Change your or your target's Size temporarily (Valid values are 0 to 255, decimal increments are allowed.)"
            ]
        );
        let m = run(&mut s, a, "#modifynpcstat").await;
        assert_eq!(m[0], "Usage: #modifynpcstat [Stat] [Value]");
        assert!(m.len() > 40, "{}", m.len());
        assert_eq!(
            run(&mut s, a, "#npcloot show").await,
            ["You must target an NPC or a Corpse to use this command."]
        );
        assert_eq!(run(&mut s, a, "#list bogus").await.len(), 2);
        assert_eq!(
            run(&mut s, a, "#list npcs").await,
            ["Could not find any NPC."]
        );
        let l = run(&mut s, a, "#list players oth").await;
        assert_eq!(l.len(), 2, "{l:?}");
        assert!(l[0].contains("| Other |"), "{l:?}");
        assert_eq!(l[1], "Found 1 player matching 'oth', 2 total.");
    }
}
