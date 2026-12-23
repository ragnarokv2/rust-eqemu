//! #npcedit (zone/gm_commands/npcedit.cpp): edits the `npc_types` row of the targeted NPC. The
//! sub commands that set one column from one number come from `npcedit_table.rs` (generated);
//! the others are here.
//!
//! `featuresave` writes the gender, texture, helm texture and size of the live NPC; its face, hair, beard and
//! drakkin columns are the type's own (the zone keeps no other copy), so they stay as they are.

use crate::Server;
use crate::gm_names::{BODY_TYPE_NAMES, FLYMODE_NAMES, SKILL_NAMES};
use crate::gmcmd::{Sep, commify, to_int};
use crate::npcedit_table::{Arg, FIELDS, Kind, USAGE};

fn flag_text(v: i64) -> &'static str {
    if v != 0 { "now" } else { "no longer" }
}

/// the number as the C++ cast leaves it
fn cast(kind: Kind, v: i64) -> i64 {
    match kind {
        Kind::U8 => i64::from(v as u8),
        Kind::U16 => i64::from(v as u16),
        Kind::U32 => i64::from(v as u32),
        Kind::I8 => i64::from(v as i8),
        Kind::I16 => i64::from(v as i16),
        Kind::I32 => i64::from(v as i32),
        Kind::I64 | Kind::F32 => v,
    }
}

/// fmt-style `{}` and `{:.Nf}` placeholders filled from `vals`
fn fill(template: &str, vals: &[String]) -> String {
    let mut out = String::new();
    let mut it = vals.iter();
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let Some(end) = rest[i..].find('}') else {
            break;
        };
        let spec = &rest[i + 1..i + end];
        let v = it.next().map_or("", |s| s.as_str());
        match spec
            .strip_prefix(":.")
            .and_then(|p| p.strip_suffix('f'))
            .and_then(|n| n.parse::<usize>().ok())
        {
            Some(n) => out.push_str(&format!("{:.n$}", v.parse::<f64>().unwrap_or(0.0))),
            None => out.push_str(v),
        }
        rest = &rest[i + end + 1..];
    }
    out.push_str(rest);
    out
}

impl Server {
    pub(crate) async fn cmd_npcedit(&mut self, id: u16, sep: &Sep) {
        let Some(nid) = self.target_npc(id) else {
            return;
        };
        let sub = sep.a(1).to_ascii_lowercase();
        if sep.argnum == 0 || sub == "help" {
            for l in USAGE {
                self.gm_msg(id, l);
            }
            return;
        }
        let type_id = self.entity.npcs[&nid].npc_type.npc_id;
        let tag = format!("NPC ID {type_id}");
        let nt = self.db.t("npc_types");
        let exists = self
            .scalar(format!("SELECT COUNT(*) FROM {nt} WHERE id = {type_id}"))
            .await
            > 0;
        if !exists {
            self.gm_msg(id, "You must target a valid NPC to use this command.");
            return;
        }
        let mut sets: Vec<(String, String)> = vec![];
        let d: String;
        if let Some((_, usage, col, kind, msg, args)) =
            FIELDS.iter().find(|f| f.0.eq_ignore_ascii_case(&sub))
        {
            if !sep.is_number(2) {
                self.gm_msg(id, usage);
                return;
            }
            let raw: i64 = if matches!(kind, Kind::F32) {
                0
            } else {
                sep.a(2).trim().parse::<f64>().map_or(0, |f| f as i64)
            };
            let (value, text) = if matches!(kind, Kind::F32) {
                let f = crate::gmcmd::to_float(&sep.a(2));
                (f.to_string(), f.to_string())
            } else {
                let v = cast(*kind, raw);
                (v.to_string(), v.to_string())
            };
            sets.push(((*col).to_string(), value));
            let vals: Vec<String> = args
                .iter()
                .map(|a| match a {
                    Arg::Id => tag.clone(),
                    Arg::Val => text.clone(),
                    Arg::Commify => commify(raw),
                    Arg::RaceName => crate::names::race_name(raw as u16).to_string(),
                    Arg::ClassName => crate::names::class_name(raw as u8).to_string(),
                    Arg::GenderName => ["Male", "Female", "Neuter"]
                        .get(raw as usize)
                        .copied()
                        .unwrap_or("Unknown")
                        .to_string(),
                    Arg::Flag => flag_text(raw).to_string(),
                })
                .collect();
            d = fill(msg, &vals);
        } else {
            match self
                .npcedit_special(id, nid, &sub, sep, &tag, &mut sets)
                .await
            {
                Some(m) => d = m,
                None => return,
            }
        }
        if !sets.is_empty() {
            let assign = sets
                .iter()
                .map(|(c, v)| format!("`{c}` = {v}"))
                .collect::<Vec<_>>()
                .join(", ");
            let ok = self
                .db
                .raw_ok(&format!("UPDATE {nt} SET {assign} WHERE id = {type_id}"))
                .await
                .is_some();
            if !ok {
                self.gm_msg(id, &format!("Failed to update {tag}."));
            }
        }
        self.gm_msg(id, &d);
    }

    /// The sub commands that are not "one column, one number"; None = answered (usage) already
    async fn npcedit_special(
        &mut self,
        id: u16,
        nid: u16,
        sub: &str,
        sep: &Sep,
        tag: &str,
        sets: &mut Vec<(String, String)>,
    ) -> Option<String> {
        let esc = |s: &str| format!("'{}'", eq_db_repos::escape(s));
        let num = |sep: &Sep, i: usize| u32::try_from(to_int(&sep.a(i)).max(0)).unwrap_or(0);
        let plus = sep.plus(2);
        match sub {
            "name" => {
                if plus.is_empty() {
                    self.gm_msg(id, "Usage: #npcedit name [Name] - Sets an NPC's Name");
                    return None;
                }
                sets.push(("name".into(), esc(&plus)));
                Some(format!("{tag} is now named '{plus}'."))
            }
            "lastname" => {
                sets.push(("lastname".into(), esc(&plus)));
                Some(format!("{tag} now has the lastname '{plus}'."))
            }
            "special_attacks" => {
                sets.push(("npcspecialattks".into(), esc(&plus)));
                Some(format!(
                    "{tag} is now using the following Special Attacks '{plus}'."
                ))
            }
            "special_abilities" => {
                sets.push(("special_abilities".into(), esc(&plus)));
                Some(format!(
                    "{tag} is now using the following Special Abilities '{plus}'."
                ))
            }
            "damage" => {
                if !(sep.is_number(2) && sep.is_number(3)) {
                    self.gm_msg(
                        id,
                        "Usage: #npcedit damage [Minimum] [Maximum] - Sets an NPC's Damage",
                    );
                    return None;
                }
                sets.push(("mindmg".into(), num(sep, 2).to_string()));
                sets.push(("maxdmg".into(), num(sep, 3).to_string()));
                Some(format!(
                    "{tag} now hits from {} to {} damage.",
                    commify(i64::from(num(sep, 2))),
                    commify(i64::from(num(sep, 3)))
                ))
            }
            "alt_currency_id" => {
                if !sep.is_number(2) {
                    self.gm_msg(
                        id,
                        "Usage: #npcedit alt_currency_id [Alternate Currency ID] - Sets an NPC's Alternate Currency ID",
                    );
                    return None;
                }
                let currency = num(sep, 2);
                let item = self.currency_item_id(currency).await;
                sets.push(("alt_currency_id".into(), currency.to_string()));
                let what = if item != 0 {
                    let link = crate::inventory::item_link(self.get_item(item).as_deref());
                    format!("{link} ({currency})")
                } else {
                    currency.to_string()
                };
                Some(format!("{tag} is now using Alternate Currency {what}."))
            }
            "featuresave" => {
                // the body and the spawn look of the live NPC; the face, hair and beard of an NPC are the
                // ones of its type, so those columns stay as they are
                let n = &self.entity.npcs[&nid];
                let (gender, texture, helm, size) = (n.gender, n.texture, n.helmtexture, n.size);
                sets.push(("gender".into(), gender.to_string()));
                sets.push(("texture".into(), texture.to_string()));
                sets.push(("helmtexture".into(), helm.to_string()));
                sets.push(("size".into(), size.to_string()));
                // the C++ prints the number without "NPC ID"
                Some(format!(
                    "{} saved with all current body and facial feature settings.",
                    tag.trim_start_matches("NPC ID ")
                ))
            }
            "setanimation" => {
                if !sep.is_number(2) {
                    self.gm_msg(
                        id,
                        "Usage: #npcedit setanimation [Animation ID] - Sets an NPC's Animation on Spawn (Stored in spawn2 table)",
                    );
                    return None;
                }
                const NAMES: [&str; 5] = ["Standing", "Sitting", "Crouching", "Laying", "Looting"];
                let anim = num(sep, 2).min(4);
                let group = self.entity.npcs[&nid].spawn_group_id;
                if !self
                    .gm_write(
                        id,
                        &format!(
                            "UPDATE {} SET animation = {anim} WHERE spawngroupID = {group}",
                            self.db.t("spawn2")
                        ),
                    )
                    .await
                {
                    return None;
                }
                self.quest_set_appearance(nid, anim, true);
                Some(format!(
                    "{tag} is now using Spawn Animation {} ({anim}) on Spawn Group ID {}.",
                    NAMES[anim as usize],
                    commify(i64::from(group))
                ))
            }
            "color" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, "Usage: #npcedit color [Red] [Green] [Blue] - Sets an NPC's Red, Green, and Blue armor tint");
                    return None;
                }
                let red = num(sep, 2) as u8;
                let green = if sep.is_number(3) {
                    num(sep, 3) as u8
                } else {
                    0
                };
                let blue = if sep.is_number(4) {
                    num(sep, 4) as u8
                } else {
                    0
                };
                sets.push(("armortint_red".into(), red.to_string()));
                sets.push(("armortint_green".into(), green.to_string()));
                sets.push(("armortint_blue".into(), blue.to_string()));
                Some(format!(
                    "{tag} now has {red} Red, {green} Green, and {blue} Blue tinting on their armor."
                ))
            }
            "weapon" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, "Usage: #npcedit weapon [Primary Model] [Secondary Model] - Sets an NPC's Primary and Secondary Weapon Model");
                    return None;
                }
                let (p, s) = (num(sep, 2), if sep.is_number(3) { num(sep, 3) } else { 0 });
                sets.push(("d_melee_texture1".into(), p.to_string()));
                sets.push(("d_melee_texture2".into(), s.to_string()));
                Some(format!(
                    "{tag} will have Model {} set to their Primary and Model {} set to their Secondary on repop.",
                    commify(i64::from(p)),
                    commify(i64::from(s))
                ))
            }
            "meleetype" | "rangedtype" => {
                let ranged = sub == "rangedtype";
                if !sep.is_number(2) {
                    self.gm_msg(
                        id,
                        if ranged {
                            "Usage: #npcedit rangedtype [Type] - Sets an NPC's Ranged Skill Type"
                        } else {
                            "Usage: #npcedit meleetype [Primary Type] [Secondary Type] - Sets an NPC's Melee Skill Types"
                        },
                    );
                    return None;
                }
                let name = |v: u32| {
                    SKILL_NAMES
                        .iter()
                        .find(|(i, _)| u32::from(*i) == v)
                        .map_or(v.to_string(), |(_, n)| format!("{n} ({v})"))
                };
                let p = num(sep, 2);
                if ranged {
                    sets.push(("ranged_type".into(), p.to_string()));
                    return Some(format!("{tag} now has a Ranged Type of {}.", name(p)));
                }
                // SkillHandtoHand = 28
                let s = if sep.is_number(3) { num(sep, 3) } else { 28 };
                sets.push(("prim_melee_type".into(), p.to_string()));
                sets.push(("sec_melee_type".into(), s.to_string()));
                Some(format!(
                    "{tag} now has a Primary Melee Type of {} and a Secondary Melee Type of {}.",
                    name(p),
                    name(s)
                ))
            }
            "bodytype" => {
                if !sep.is_number(2) {
                    self.gm_msg(
                        id,
                        "Usage: #npcedit bodytype [Body Type ID] - Sets an NPC's Bodytype",
                    );
                    return None;
                }
                let b = num(sep, 2) as u8;
                let Some((_, n)) = BODY_TYPE_NAMES.iter().find(|(i, _)| *i == u32::from(b)) else {
                    self.gm_msg(id, &format!("Body Type {b} does not exist."));
                    return None;
                };
                sets.push(("bodytype".into(), b.to_string()));
                Some(format!("{tag} is now using Body Type {n} ({b})."))
            }
            "flymode" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, "Usage: #npcedit flymode [Fly Mode] - Sets an NPC's Fly Mode [0 = Ground, 1 = Flying, 2 = Levitating, 3 = Water, 4 = Floating, 5 = Levitating While Running]");
                    return None;
                }
                let f = (to_int(&sep.a(2)) as i8).min(5);
                sets.push(("flymode".into(), f.to_string()));
                let n = usize::try_from(f)
                    .ok()
                    .and_then(|i| FLYMODE_NAMES.get(i))
                    .map_or(f.to_string(), |n| format!("{n} ({f})"));
                Some(format!("{tag} is now using Fly Mode {n}."))
            }
            "stuck_behavior" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, "Usage: #npcedit stuck_behavior [Stuck Behavior] - Sets an NPC's Stuck Behavior [0 = Run to Target, 1 = Warp to Target, 2 = Take No Action, 3 = Evade Combat]");
                    return None;
                }
                let b = (to_int(&sep.a(2)) as i8).min(3);
                sets.push(("stuck_behavior".into(), b.to_string()));
                let n = [
                    "Run To Target",
                    "Warp To Target",
                    "Take No Action",
                    "Evade Combat",
                ]
                .get(usize::try_from(b).unwrap_or(usize::MAX))
                .map_or(b.to_string(), |n| format!("{n} ({b})"));
                Some(format!("{tag} is now using Stuck Behavior {n}."))
            }
            "emoteid" => {
                if !sep.is_number(2) {
                    self.gm_msg(
                        id,
                        "Usage: #npcedit emoteid [Emote ID] - Sets an NPC's Emote ID",
                    );
                    return None;
                }
                sets.push(("emoteid".into(), num(sep, 2).to_string()));
                Some(format!(
                    "{tag} now has an Emote ID of {}.",
                    commify(i64::from(num(sep, 2)))
                ))
            }
            "spellscale" | "healscale" => {
                let label = if sub == "spellscale" { "Spell" } else { "Heal" };
                if !sep.is_number(2) {
                    self.gm_msg(
                        id,
                        &format!("Usage: #npcedit {sub} [Scale Rate] - Sets an NPC's {label} Scaling Rate [50 = 50%, 100 = 100%, 200 = 200%]"),
                    );
                    return None;
                }
                sets.push((sub.to_string(), (num(sep, 2) as f32).to_string()));
                Some(format!(
                    "{tag} now has a {label} Scaling Rate of {}%.",
                    commify(i64::from(num(sep, 2)))
                ))
            }
            "is_parcel_merchant" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, "Usage: #npcedit is_parcel_merchant [Flag] - Sets an NPC's Parcel Merchant Flag [0 = False, 1 = True]");
                    return None;
                }
                let v = num(sep, 2) as u8;
                sets.push(("is_parcel_merchant".into(), u8::from(v != 0).to_string()));
                Some(format!(
                    "{tag} will {} be a Parcel Merchant.",
                    flag_text(i64::from(v))
                ))
            }
            "npc_tint_id" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, "Usage: #npcedit npc_tint_id [id] - Sets an NPC's NPCTintID [0 - 78 for RoF2]");
                    return None;
                }
                sets.push(("npc_tint_id".into(), num(sep, 2).to_string()));
                Some(format!("Set NPCTintID {} for {tag}", num(sep, 2)))
            }
            "respawntime" | "set_grid" => {
                let usage = if sub == "set_grid" {
                    "Usage: #npcedit set_grid [Grid ID] - Sets an NPC's Grid ID"
                } else {
                    "Usage: #npcedit respawntime [Respawn Time] - Sets an NPC's Respawn Timer in Seconds (Stored in spawn2 table)"
                };
                if !sep.is_number(2) {
                    self.gm_msg(id, usage);
                    return None;
                }
                let v = num(sep, 2);
                let (sg, version, short) = {
                    let n = &self.entity.npcs[&nid];
                    let z = self.zone.as_ref()?;
                    (
                        n.spawn_group_id,
                        u32::from(z.instance_version),
                        z.short_name.clone(),
                    )
                };
                let sg_text = commify(i64::from(sg));
                let s2 = self.db.t("spawn2");
                if sub == "respawntime" {
                    if v == 0 {
                        self.gm_msg(id, "Respawn Timer must be greater than 0 seconds.");
                        return None;
                    }
                    if !self.gm_write(id, &format!(
                            "UPDATE {s2} SET respawntime = {v} WHERE spawngroupID = {sg} AND version = {version}"
                        )).await {
                        return None;
                    }
                    return Some(format!(
                        "{tag} now has a Respawn Timer of {} ({v}) on Spawn Group ID {sg_text}.",
                        crate::strings::seconds_to_time(i64::from(v))
                    ));
                }
                if !self.gm_write(id, &format!(
                        "UPDATE {s2} SET pathgrid = {v} WHERE spawngroupID = {sg} AND version = {version} AND zone = '{}'",
                        eq_db_repos::escape(&short)
                    )).await {
                    return None;
                }
                Some(format!(
                    "{tag} now has a Grid ID of {v} on Spawn Group ID {sg_text}."
                ))
            }
            "faction" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, "Usage: #npcedit faction [npc_faction_id] - Sets an NPC's npc Faction ID (not primary faction) but lookup into table.");
                    return None;
                }
                let f = to_int(&sep.a(2));
                let primary = self
                    .scalar(format!(
                        "SELECT primaryfaction FROM {} WHERE id = {f}",
                        self.db.t("npc_faction")
                    ))
                    .await;
                let exists = self
                    .scalar(format!(
                        "SELECT COUNT(*) FROM {} WHERE id = {f}",
                        self.db.t("npc_faction")
                    ))
                    .await
                    > 0;
                if !exists {
                    self.gm_msg(id, "Need to provide a valid, existing, npc_faction_id");
                    return None;
                }
                sets.push(("npc_faction_id".into(), f.to_string()));
                let name = self
                    .combat_data
                    .faction_names
                    .get(&(primary as i32))
                    .filter(|n| !n.is_empty());
                Some(format!(
                    "{tag} is now using Faction {}.",
                    name.map_or(commify(f), |n| format!("{n} ({primary})"))
                ))
            }
            _ => {
                if USAGE.iter().any(|u| {
                    u.strip_prefix("Usage: #npcedit ")
                        .is_some_and(|r| r.split(' ').next() == Some(sub))
                }) {
                    self.gm_msg(
                        id,
                        &format!("The command #npcedit {sub} is not ported yet."),
                    );
                } else {
                    for l in USAGE {
                        self.gm_msg(id, l);
                    }
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};

    fn gm() -> (Server, u16, u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Admin".to_vec();
        c.admin = 255;
        let id = s.entity.add_client(c);
        let nid = s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType::default()),
            0,
            [0.0; 4],
            None,
        ));
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(nid);
        (s, id, nid)
    }

    fn said(s: &mut Server, id: u16) -> Vec<String> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .drain(..)
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg)
            .map(|(_, d)| {
                let text = &d[d.len().min(24)..];
                String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default())
                    .into_owned()
            })
            .collect()
    }

    #[test]
    fn the_table_is_complete_and_its_answers_fill() {
        use crate::npcedit_table::{FIELDS, USAGE};
        assert_eq!(FIELDS.len(), 83);
        assert_eq!(USAGE.len(), 106);
        // every table row's usage is in the help list, and its placeholders match its arguments
        for (sub, usage, _, _, msg, args) in FIELDS {
            assert!(USAGE.contains(usage) || usage.is_empty(), "{sub}");
            assert_eq!(msg.matches('{').count(), args.len(), "{sub}");
        }
        assert_eq!(
            super::fill("{} is {} {}", &["a".into(), "b".into()]),
            "a is b "
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn help_and_usage_lines() {
        let (mut s, id, _) = gm();
        s.command_dispatch(id, b"#npcedit", false).await;
        assert_eq!(said(&mut s, id).len(), 106);
        // a missing number answers the usage line before anything is read from the database
        s.command_dispatch(id, b"#npcedit level", false).await;
        // (the dead test database has no npc_types row: the type check answers first)
        assert_eq!(
            said(&mut s, id),
            ["You must target a valid NPC to use this command."]
        );
        assert_eq!(super::flag_text(1), "now");
        assert_eq!(super::cast(crate::npcedit_table::Kind::U8, 300), 44);
    }
}
