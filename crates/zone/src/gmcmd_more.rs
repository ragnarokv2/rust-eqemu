//! More GM commands (zone/gm_commands/*.cpp), on the dispatcher of gmcmd.rs and the helpers of
//! gmcmd_cmds.rs. Each command keeps the upstream usage text and answers.
//!
//! Under #set: gm_speed, flymode, aa_points, skill_all, skill_all_max, mana, endurance, language,
//! last_name, anon.

use eq_rof2::ops::*;

use crate::Server;
use crate::gm_names::{FLYMODE_NAMES, LANGUAGE_NAMES, SKILL_NAMES};
use crate::gmcmd::{Sep, commify, to_bool, to_int};
use crate::gmcmd_cmds::Tgt;

/// EQ::skills::HIGHEST_SKILL
const HIGHEST_SKILL: usize = 77;
/// MAX_SPECIALIZED_SKILL
const MAX_SPECIALIZED_SKILL: u32 = 50;

impl Server {
    /// The commands of this file. False = not one of them.
    pub(crate) async fn run_command_more(&mut self, _id: u16, _func: &str, _sep: &Sep) -> bool {
        false
    }

    /// The sub commands of #set / #show / #find in this file. False = not one of them.
    pub(crate) async fn run_sub_more(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "SetGMSpeed" => self.set_gm_speed(id, sep).await,
            "SetFlymode" => self.set_flymode(id, sep).await,
            "SetAAPoints" => self.set_aa_points(id, sep),
            "SetSkillAll" => self.set_skill_all(id, sep).await,
            "SetSkillAllMax" => self.set_skill_all_max(id).await,
            "SetMana" => self.set_mana_cmd(id, sep, true),
            "SetEndurance" => self.set_mana_cmd(id, sep, false),
            "SetLanguage" => self.set_language(id, sep).await,
            "SetLastName" => self.set_last_name(id, sep).await,
            "SetAnon" => self.set_anon(id, sep).await,
            _ => return false,
        }
        true
    }

    /// The caller's client target, else the caller (the `GetTarget()->IsClient()` of the C++).
    fn client_target(&self, id: u16) -> u16 {
        match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        }
    }

    /// The caller's target of any kind, else the caller.
    fn any_target(&self, id: u16) -> Tgt {
        self.gm_target(id).unwrap_or(Tgt::Client(id))
    }

    async fn set_gm_speed(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set gmspeed [on|off]");
            return;
        }
        let t = self.client_target(id);
        let on = to_bool(&sep.a(2));
        let account = self.entity.clients.get(&t).map_or(0, |c| c.account_id);
        // Database::SetGMSpeed
        let sql = format!(
            "UPDATE `{}` SET `gmspeed` = {} WHERE `id` = {account}",
            self.db.t("account"),
            u8::from(on)
        );
        self.db.raw(&sql).await;
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!(
                "Turning GM Speed {} for {d}.",
                if on { "on" } else { "off" }
            ),
        );
        let you = self.target_desc(id, Tgt::Client(t), true);
        self.gm_msg(id, &format!("Note: {you} must zone for it to take effect."));
    }

    fn flymode_usage(&mut self, id: u16) {
        self.gm_msg(id, "Usage: #set flymode [Flymode ID]");
        for (i, n) in FLYMODE_NAMES.iter().enumerate() {
            self.gm_msg(id, &format!("Flymode {i} | {n}"));
        }
    }

    async fn set_flymode(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.flymode_usage(id);
            return;
        }
        let t = self.any_target(id);
        let mode = to_int(&sep.a(2));
        if !(0..FLYMODE_NAMES.len() as i64).contains(&mode) {
            self.flymode_usage(id);
            return;
        }
        match t {
            Tgt::Client(i) => {
                if let Some(c) = self.entity.clients.get_mut(&i) {
                    c.flymode = mode as u8;
                }
            }
            Tgt::Npc(i) => {
                if let Some(n) = self.entity.npcs.get_mut(&i) {
                    n.flymode = mode as i8;
                }
            }
        }
        // AppearanceType::FlyMode = 19
        self.send_appearance(t.id(), 19, mode as u32, true);
        // Database::SetGMFlymode: the caller's account remembers it
        let account = self.entity.clients.get(&id).map_or(0, |c| c.account_id);
        let sql = format!(
            "UPDATE `{}` SET `flymode` = {mode} WHERE `id` = {account}",
            self.db.t("account")
        );
        self.db.raw(&sql).await;
        let d = self.target_desc(id, t, false);
        self.gm_msg(
            id,
            &format!(
                "Fly Mode for {d} is now {} ({mode}).",
                FLYMODE_NAMES[mode as usize]
            ),
        );
    }

    fn set_aa_points(&mut self, id: u16, sep: &Sep) {
        let usage = "Usage: #set aa_points [aa|group|raid] [Amount]";
        if sep.argnum < 3 || !sep.is_number(3) {
            self.gm_msg(id, usage);
            return;
        }
        let t = self.client_target(id);
        let kind = sep.a(2).to_lowercase();
        let points = to_int(&sep.a(3)).max(0) as u32;
        let label = match kind.as_str() {
            "aa" => "",
            "group" => "Group ",
            "raid" => "Raid ",
            _ => {
                self.gm_msg(id, usage);
                return;
            }
        };
        if let Some(c) = self.entity.clients.get_mut(&t) {
            match kind.as_str() {
                "aa" => {
                    c.pp.aapoints = points;
                    c.pp.expAA = 0;
                }
                "group" => {
                    c.pp.group_leadership_points = points;
                    c.pp.group_leadership_exp = 0;
                }
                _ => {
                    c.pp.raid_leadership_points = points;
                    c.pp.raid_leadership_exp = 0;
                }
            }
        }
        if kind == "aa" {
            self.send_aa_stats(t);
        }
        let d = self.target_desc(id, Tgt::Client(t), true);
        self.gm_msg(
            id,
            &format!(
                "{d} now {} {} {label}AA Point{}.",
                if t == id { "have" } else { "has" },
                commify(i64::from(points)),
                if points != 1 { "s" } else { "" }
            ),
        );
    }

    /// Client::CanHaveSkill and MaxSkill(skill) for the level the client is at.
    fn skill_caps_of(&self, t: u16, skill: usize) -> (bool, u32) {
        let Some(c) = self.entity.clients.get(&t) else {
            return (false, 0);
        };
        let max_level = self.rules.i("Character:MaxLevel") as u8;
        let can = self.combat_data.cap(c.class_, max_level, skill) > 0;
        (
            can,
            u32::from(self.combat_data.cap(c.class_, c.level, skill)),
        )
    }

    async fn set_skill_all(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set skill_all [Skill Level]");
            return;
        }
        let t = self.client_target(id);
        let level = to_int(&sep.a(2)).max(0) as u32;
        for (skill, name) in SKILL_NAMES {
            let skill = usize::from(*skill);
            let (can, max) = self.skill_caps_of(t, skill);
            if can && max != 0 {
                let value = level.min(max);
                if t != id {
                    let d = self.target_desc(id, Tgt::Client(t), false);
                    self.gm_msg(id, &format!("Setting {name} ({skill}) to {value} for {d}."));
                }
                self.set_skill(t, skill, value as u16).await;
            }
        }
    }

    async fn set_skill_all_max(&mut self, id: u16) {
        let t = self.client_target(id);
        // Client::MaxSkills: raised, never lowered; specializations top out at 50
        for (skill, _) in SKILL_NAMES {
            let skill = usize::from(*skill);
            let (_, cap) = self.skill_caps_of(t, skill);
            let want = if (43..=47).contains(&skill) {
                MAX_SPECIALIZED_SKILL
            } else {
                cap
            };
            let have = self
                .entity
                .clients
                .get(&t)
                .map_or(0, |c| c.pp.skills[skill]);
            if have < want && skill <= HIGHEST_SKILL {
                self.set_skill(t, skill, want as u16).await;
            }
        }
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(id, &format!("Maxed skills for {d}."));
    }

    /// #set mana / #set endurance
    fn set_mana_cmd(&mut self, id: u16, sep: &Sep, mana: bool) {
        let what = if mana { "mana" } else { "endurance" };
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(
                id,
                &if mana {
                    "Usage: #set mana [Amount]".to_string()
                } else {
                    "Usage: #set endurance [Endurance]".to_string()
                },
            );
            return;
        }
        let t = self.any_target(id);
        let value = to_int(&sep.a(2));
        let shown = match t {
            Tgt::Client(i) => self.entity.clients.get_mut(&i).map(|c| {
                let v = value.min(if mana { c.max_mana } else { c.max_end });
                if mana {
                    c.set_mana(v);
                } else {
                    c.set_endurance(v);
                }
                v
            }),
            Tgt::Npc(i) => self.entity.npcs.get_mut(&i).map(|n| {
                let v = value.min(if mana { n.max_mana } else { n.max_end });
                if mana {
                    n.mana = v;
                } else {
                    n.endurance = v;
                }
                v
            }),
        };
        let Some(v) = shown else { return };
        let d = self.target_desc(id, t, false);
        self.gm_msg(
            id,
            &format!(
                "Set {d} to {} {}.",
                commify(v),
                if mana { "Mana" } else { "Endurance" }
            ),
        );
        let _ = what;
    }

    async fn set_language(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Self| {
            s.gm_msg(id, "Usage: #set language [Language ID] [Language Skill]");
            s.gm_msg(id, "Language ID = 0 to 27");
            s.gm_msg(id, "Language Skill = 0 to 100");
        };
        if sep.argnum < 3 || !sep.is_number(2) || !sep.is_number(3) {
            usage(self);
            return;
        }
        let t = self.client_target(id);
        let (lang, skill) = (to_int(&sep.a(2)), to_int(&sep.a(3)));
        if !(0..=27).contains(&lang) || !(0..=100).contains(&skill) {
            usage(self);
            return;
        }
        // Client::SetLanguageSkill: the value, the save and OP_SkillUpdate (100 + language)
        let Some(c) = self.entity.clients.get_mut(&t) else {
            return;
        };
        c.pp.languages[lang as usize] = skill as u8;
        let cid = c.character_id;
        let mut b = (100 + lang as u32).to_le_bytes().to_vec();
        b.extend((skill as u32).to_le_bytes());
        c.queue(OP_SkillUpdate, b);
        let sql = format!(
            "REPLACE INTO `{}` (id, lang_id, value) VALUES ({cid}, {lang}, {skill})",
            self.db.t("character_languages")
        );
        self.queue_sql(cid, sql).await;
        if t != id {
            let d = self.target_desc(id, Tgt::Client(t), false);
            self.gm_msg(
                id,
                &format!(
                    "Set {} ({lang}) to {skill} for {d}.",
                    LANGUAGE_NAMES[lang as usize]
                ),
            );
        }
    }

    async fn set_last_name(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set lastname [Last Name]");
            self.gm_msg(id, "Note: Use \"-1\" to remove last name.");
            return;
        }
        let t = self.client_target(id);
        let text = sep.plus(2);
        let remove = text.eq_ignore_ascii_case("-1");
        let last = if remove { String::new() } else { text };
        if last.len() > 64 {
            self.gm_msg(id, "Last name must be 64 characters or less.");
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&t) else {
            return;
        };
        // Client::ChangeLastName: OP_GMLastName {name[64], gmname[64], lastname[64], unknown[4]} to all
        let (name, cid) = (c.name.clone(), c.character_id);
        c.lastname = last.clone().into_bytes();
        let mut b = Vec::new();
        for field in [name.as_slice(), name.as_slice(), last.as_bytes()] {
            let mut f = [0u8; 64];
            let n = field.len().min(63);
            f[..n].copy_from_slice(&field[..n]);
            b.extend(f);
        }
        b.extend([1, 1, 1, 1]);
        self.entity.queue_clients(None, false, OP_GMLastName, &b);
        // the profile's last name is saved with the character
        let sql = format!(
            "UPDATE `{}` SET `last_name` = '{}' WHERE `id` = {cid}",
            self.db.t("character_data"),
            eq_db_repos::escape(&last)
        );
        self.queue_sql(cid, sql).await;
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!(
                "Last name has been {}{} for {d}{}",
                if remove { "removed" } else { "changed" },
                if remove { "" } else { " and saved" },
                if remove {
                    ".".to_string()
                } else {
                    format!(" to '{last}'.")
                }
            ),
        );
    }

    async fn set_anon(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Self| {
            s.gm_msg(id, "Usage: #set anon [Anonymous Flag]");
            s.gm_msg(id, "Usage: #set anon [Character ID] [Anonymous Flag]");
            s.gm_msg(
                id,
                "Note: 0 = Not Anonymous, 1 = Anonymous, 2 = Roleplaying",
            );
        };
        if sep.argnum < 2 || !sep.is_number(2) {
            usage(self);
            return;
        }
        let setting = |flag: i64| match flag {
            0 => Some("no longer Anonymous or Roleplaying"),
            1 => Some("now Anonymous"),
            2 => Some("now Roleplaying"),
            _ => None,
        };
        if sep.argnum == 2 {
            let flag = to_int(&sep.a(2)) as u8;
            let t = match self.gm_target(id) {
                Some(Tgt::Client(t))
                    if self.entity.clients.get(&id).is_some_and(|c| c.pp.gm != 0) =>
                {
                    t
                }
                _ => id,
            };
            let Some(text) = setting(i64::from(flag)) else {
                usage(self);
                return;
            };
            // c->SetAnon: the caller's own flag (as upstream), and the appearance to everybody
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.pp.anon = flag;
            }
            // AppearanceType::Anonymous = 1
            self.send_appearance(id, 1, u32::from(flag), true);
            let d = self.target_desc(id, Tgt::Client(t), true);
            self.gm_msg(
                id,
                &format!("{d} {} {text}.", if t == id { "are" } else { "is" }),
            );
        } else if sep.argnum == 3 {
            let (cid, flag) = (to_int(&sep.a(2)), to_int(&sep.a(3)) as u8);
            let Some(text) = setting(i64::from(flag)) else {
                usage(self);
                return;
            };
            // CharacterDataRepository::FindOne, then UpdateOne
            let find = format!(
                "SELECT `id` FROM `{}` WHERE `id` = {cid}",
                self.db.t("character_data")
            );
            let exists = self
                .db
                .raw_ok(&find)
                .await
                .is_some_and(|rows| !rows.is_empty());
            if exists {
                let sql = format!(
                    "UPDATE `{}` SET `anon` = {flag} WHERE `id` = {cid}",
                    self.db.t("character_data")
                );
                self.db.raw(&sql).await;
            }
            if !exists {
                self.gm_msg(
                    id,
                    &format!("Character ID {cid} does not exist or is invalid."),
                );
                return;
            }
            self.gm_msg(id, &format!("Character ID {cid} is {text}."));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};

    /// A server with a status 255 GM client (id returned) and a second client.
    fn gm() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mk = |s: &mut Server, name: &[u8], admin: i16| {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = name.to_vec();
            c.admin = admin;
            c.class_ = 1;
            c.level = 30;
            c.max_mana = 500;
            c.max_end = 300;
            s.entity.add_client(c)
        };
        let a = mk(&mut s, b"Admin", 255);
        let b = mk(&mut s, b"Other", 0);
        (s, a, b)
    }

    /// The text of the OP_SpecialMesg lines the client got.
    fn said(s: &mut Server, id: u16) -> Vec<String> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .drain(..)
            .filter(|(op, _)| *op == OP_SpecialMesg)
            .map(|(_, d)| {
                let text = &d[d.len().min(24)..];
                String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default())
                    .into_owned()
            })
            .collect()
    }

    async fn run(s: &mut Server, id: u16, line: &str) -> Vec<String> {
        s.command_dispatch(id, line.as_bytes(), false).await;
        said(s, id)
    }

    fn target(s: &mut Server, id: u16, t: u16) {
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(t);
    }

    #[tokio::test]
    async fn gm_speed_flymode_and_aa_points() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#set gm_speed").await,
            ["Usage: #set gmspeed [on|off]"]
        );
        let out = run(&mut s, a, "#set gm_speed on").await;
        assert_eq!(
            out,
            [
                "Turning GM Speed on for yourself.",
                "Note: You must zone for it to take effect."
            ]
        );
        let out = run(&mut s, a, "#set flymode 9").await;
        assert_eq!(out[0], "Usage: #set flymode [Flymode ID]");
        assert_eq!(out.len(), 7, "the usage and the six modes");
        s.command_dispatch(a, b"#set flymode 2", false).await;
        assert_eq!(s.entity.clients[&a].flymode, 2);
        // the appearance goes to the caller too
        assert!(
            s.entity.clients[&a]
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_SpawnAppearance)
        );
        assert_eq!(
            said(&mut s, a),
            ["Fly Mode for yourself is now Levitating (2)."]
        );
        target(&mut s, a, b);
        let out = run(&mut s, a, "#set aa_points aa 12").await;
        assert_eq!(out, ["Other (2) now has 12 AA Points."]);
        assert_eq!({ s.entity.clients[&b].pp.aapoints }, 12);
        run(&mut s, a, "#set aa_points group 3").await;
        assert_eq!({ s.entity.clients[&b].pp.group_leadership_points }, 3);
        assert_eq!(
            run(&mut s, a, "#set aa_points x 1").await,
            ["Usage: #set aa_points [aa|group|raid] [Amount]"]
        );
    }

    #[tokio::test]
    async fn skills_mana_endurance_and_language() {
        let (mut s, a, _) = gm();
        s.combat_data.caps.insert((1, 65, 33), 200);
        s.combat_data.caps.insert((1, 30, 33), 120);
        s.combat_data.caps.insert((1, 65, 8), 0);
        run(&mut s, a, "#set skill_all 150").await;
        assert_eq!(
            { s.entity.clients[&a].pp.skills[33] },
            120,
            "the cap of the level"
        );
        assert_eq!(
            { s.entity.clients[&a].pp.skills[8] },
            0,
            "a skill the class cannot have"
        );
        s.entity.clients.get_mut(&a).unwrap().pp.skills[33] = 5;
        let out = run(&mut s, a, "#set skill_all_max").await;
        assert_eq!(out, ["Maxed skills for yourself."]);
        assert_eq!({ s.entity.clients[&a].pp.skills[33] }, 120);
        let out = run(&mut s, a, "#set mana 9999").await;
        assert_eq!(out, ["Set yourself to 500 Mana."]);
        assert_eq!(s.entity.clients[&a].mana, 500);
        assert_eq!(
            run(&mut s, a, "#set endurance 40").await,
            ["Set yourself to 40 Endurance."]
        );
        assert_eq!(s.entity.clients[&a].endurance, 40);
        assert_eq!(
            run(&mut s, a, "#set mana x").await,
            ["Usage: #set mana [Amount]"]
        );
        let out = run(&mut s, a, "#set language 3 77").await;
        assert!(out.is_empty(), "no message for yourself");
        assert_eq!(s.entity.clients[&a].pp.languages[3], 77);
        assert_eq!(
            run(&mut s, a, "#set language 30 1").await[0],
            "Usage: #set language [Language ID] [Language Skill]"
        );
    }

    #[tokio::test]
    async fn last_name_and_anon() {
        let (mut s, a, b) = gm();
        let out = run(&mut s, a, "#set last_name the Bold").await;
        assert_eq!(
            out,
            ["Last name has been changed and saved for yourself to 'the Bold'."]
        );
        assert_eq!(s.entity.clients[&a].lastname, b"the Bold".to_vec());
        assert!(
            s.entity.clients[&b]
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_GMLastName)
        );
        let out = run(&mut s, a, "#set last_name -1").await;
        assert_eq!(out, ["Last name has been removed for yourself."]);
        assert!(s.entity.clients[&a].lastname.is_empty());
        let out = run(&mut s, a, "#set anon 1").await;
        assert_eq!(out, ["You are now Anonymous."]);
        assert_eq!(s.entity.clients[&a].pp.anon, 1);
        assert_eq!(
            run(&mut s, a, "#set anon 7").await[0],
            "Usage: #set anon [Anonymous Flag]"
        );
        // a character id that is not in the database
        let out = run(&mut s, a, "#set anon 999 2").await;
        assert_eq!(out, ["Character ID 999 does not exist or is invalid."]);
    }
}
