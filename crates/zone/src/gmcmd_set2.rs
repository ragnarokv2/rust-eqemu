//! More #set and #show sub commands (zone/gm_commands/set, show): gender, race, texture, frozen;
//! line_of_sight, field_of_view, buried_corpse_count.
//!
//! Not ported: #set texture for a player race (it sends wear changes). #set hero_model is gmcmd_rest25.rs, the
//! permanent variants (the character's base race and gender saved) are gmcmd_sub_gap.rs.

use crate::Server;
use crate::gmcmd::{Sep, to_bool, to_int};
use crate::gmcmd_cmds::Tgt;
use crate::illusion::Appearance;

pub(crate) fn gender_name(g: u8) -> &'static str {
    match g {
        0 => "Male",
        1 => "Female",
        2 => "Neuter",
        _ => "Unknown",
    }
}

impl Server {
    pub(crate) async fn run_sub_set2(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "SetGender" => self.set_gender(id, sep),
            "SetRace" => self.set_race(id, sep),
            "SetTexture" => self.set_texture(id, sep),
            "SetFrozen" => self.set_frozen(id, sep),
            "ShowLineOfSight" => self.show_line_of_sight(id),
            "ShowFieldOfView" => self.show_field_of_view(id),
            "ShowBuriedCorpseCount" => self.show_buried_corpse_count(id).await,
            _ => return self.run_show2(id, func),
        }
        true
    }

    /// The target (a client or an NPC), else the caller
    fn target_or_self(&self, id: u16) -> Tgt {
        self.gm_target(id).unwrap_or(Tgt::Client(id))
    }

    fn tgt_id(t: Tgt) -> u16 {
        match t {
            Tgt::Client(i) | Tgt::Npc(i) => i,
        }
    }

    fn set_gender(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Server| {
            s.gm_msg(id, "Usage: #set gender [Gender ID]");
            s.gm_msg(id, "Genders: 0 = Male, 1 = Female, 2 = Neuter");
        };
        if sep.argnum < 2 || !sep.is_number(2) {
            usage(self);
            return;
        }
        let t = self.target_or_self(id);
        let gender = to_int(&sep.a(2)) as u8;
        if gender > 2 {
            usage(self);
            return;
        }
        let tid = Self::tgt_id(t);
        let size = self.gm_size(t);
        let race = self.gm_race(t);
        let _ = race;
        self.send_illusion(
            tid,
            &Appearance {
                gender_id: gender,
                race_id: self.gm_race(t),
                size,
                ..Default::default()
            },
        );
        let d = self.target_desc(id, t, false);
        self.gm_msg(
            id,
            &format!(
                "Gender changed for {d} to {} ({gender}).",
                gender_name(gender)
            ),
        );
    }

    fn gm_size(&self, t: Tgt) -> f32 {
        match t {
            Tgt::Client(i) => self.entity.clients.get(&i).map_or(0.0, |c| c.size),
            Tgt::Npc(i) => self.entity.npcs.get(&i).map_or(0.0, |n| n.size),
        }
    }

    fn gm_race(&self, t: Tgt) -> u16 {
        match t {
            Tgt::Client(i) => self.entity.clients.get(&i).map_or(0, |c| c.race),
            Tgt::Npc(i) => self.entity.npcs.get(&i).map_or(0, |n| n.race),
        }
    }

    fn set_race(&mut self, id: u16, sep: &Sep) {
        let max = self.rules.i("NPC:MaxRaceID");
        let usage = format!("Usage: #set race [0-{max}, 2253-2259] (0 for back to normal)");
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, &usage);
            return;
        }
        let t = self.target_or_self(id);
        let race = u32::try_from(to_int(&sep.a(2)).max(0)).unwrap_or(0);
        if i64::from(race) > i64::from(max) && !(2253..=2259).contains(&race) {
            self.gm_msg(
                id,
                &format!("Usage: #race [0-{max}, 2253-2259] (0 for back to normal)"),
            );
            return;
        }
        let size = self.gm_size(t);
        self.send_illusion(
            Self::tgt_id(t),
            &Appearance {
                race_id: race as u16,
                size,
                ..Default::default()
            },
        );
        let d = self.target_desc(id, t, true);
        let me = t == Tgt::Client(id);
        if race == 0 {
            self.gm_msg(
                id,
                &format!(
                    "{d} {} been returned to {} base race.",
                    if me { "have" } else { "has" },
                    if me { "your" } else { "their" }
                ),
            );
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "{d} {} now temporarily a(n) {} ({race}).",
                if me { "are" } else { "is" },
                crate::names::race_name(race as u16)
            ),
        );
    }

    fn set_texture(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set texture [Texture] [Helmet Texture]");
            return;
        }
        let texture = to_int(&sep.a(2)) as u8;
        let helmet = if sep.is_number(3) {
            to_int(&sep.a(3)) as u8
        } else {
            0
        };
        let t = self.target_or_self(id);
        let race = self.gm_race(t);
        let player = crate::npc::is_player_race(race);
        if !player {
            let gender = match t {
                Tgt::Client(i) => self.entity.clients.get(&i).map_or(0, |c| c.gender),
                Tgt::Npc(i) => self.entity.npcs.get(&i).map_or(0, |n| n.gender),
            };
            self.send_illusion(
                Self::tgt_id(t),
                &Appearance {
                    gender_id: gender,
                    helmet_texture: helmet,
                    race_id: race,
                    texture,
                    ..Default::default()
                },
            );
        }
        // GetTargetDescription(t, TargetDescriptionType::UCSelf)
        let d = self.sg_desc_uc_self(id, t);
        let tail = if player {
            String::new()
        } else {
            format!(" Helmet Texture: {helmet}")
        };
        self.gm_msg(
            id,
            &format!("Texture Changed for {d} | Texture: {texture}{tail}"),
        );
    }

    fn set_frozen(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set frozen [on|off]");
            return;
        }
        let Some(t) = self.gm_target(id) else {
            self.gm_msg(id, "You must have a target to use this command.");
            return;
        };
        if t == Tgt::Client(id) {
            self.gm_msg(id, "You cannot use this command on yourself.");
            return;
        }
        let frozen = to_bool(&sep.a(2));
        // AppearanceType::Animation; Animation::Freeze = 102, Standing = 100
        self.send_appearance(Self::tgt_id(t), 14, if frozen { 102 } else { 100 }, true);
        let d = self.target_desc(id, t, false);
        self.gm_msg(
            id,
            &format!("You have {}frozen {d}.", if frozen { "" } else { "un" }),
        );
    }

    fn show_line_of_sight(&mut self, id: u16) {
        let Some(t) = self.gm_target(id).filter(|t| *t != Tgt::Client(id)) else {
            self.gm_msg(id, "You must have a target to use this command.");
            return;
        };
        let me = self.gm_position(Tgt::Client(id));
        let (them, tsize) = (self.gm_position(t), self.gm_size(t));
        let msize = self.gm_size(Tgt::Client(id));
        // Client::CheckLosFN(target): no map = can see
        let los = self
            .zone
            .as_ref()
            .and_then(|z| z.spawns.map.as_ref())
            .is_none_or(|m| {
                eq_map::map::check_los_fn(
                    m,
                    eq_map::Vec3::new(me[0], me[1], me[2]),
                    msize,
                    eq_map::Vec3::new(them[0], them[1], them[2]),
                    tsize,
                )
            });
        let d = self.target_desc(id, t, false);
        self.gm_msg(
            id,
            &format!(
                "You {}have line of sight to {d}.",
                if los { "" } else { "do not " }
            ),
        );
    }

    fn show_field_of_view(&mut self, id: u16) {
        let Some(t) = self.gm_target(id).filter(|t| *t != Tgt::Client(id)) else {
            self.gm_msg(id, "You must have a target to use this command.");
            return;
        };
        let (Some(me), tbody) = (
            self.entity.clients.get(&id).map(crate::combat::Body::from),
            match t {
                Tgt::Client(i) => self.entity.clients.get(&i).map(crate::combat::Body::from),
                Tgt::Npc(i) => self.entity.npcs.get(&i).map(crate::combat::Body::from),
            },
        ) else {
            return;
        };
        let Some(tbody) = tbody else { return };
        let is_behind = crate::combat::behind(me, tbody);
        let d = self.target_desc(id, t, false);
        let heading = self.gm_position(t)[3];
        self.gm_msg(
            id,
            &format!(
                "You are {}behind {d}, they have a heading of {heading}.",
                if is_behind { "" } else { "not " }
            ),
        );
    }

    async fn show_buried_corpse_count(&mut self, id: u16) {
        let mut t = id;
        if let Some(Tgt::Client(c)) = self.gm_target(id)
            && self.entity.clients.get(&id).is_some_and(|c| c.get_gm())
        {
            t = c;
        }
        let Some(cid) = self.entity.clients.get(&t).map(|c| c.character_id) else {
            return;
        };
        if !self.gm_saves_written(id).await {
            return;
        }
        let rows = self
            .db
            .raw(&format!(
                "SELECT COUNT(*) FROM {} WHERE charid = {cid} AND is_buried = 1",
                self.db.t("character_corpses")
            ))
            .await;
        let count: i64 = rows
            .first()
            .and_then(|r| crate::db::cell(r, 0))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let d = self.target_desc(id, Tgt::Client(t), true);
        self.gm_msg(
            id,
            &format!(
                "{d} {} {count} buried corpse{}.",
                if t == id { "have" } else { "has" },
                if count != 1 { "s" } else { "" }
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};

    fn gm() -> (Server, u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Admin".to_vec();
        c.admin = 255;
        c.race = 1;
        let id = s.entity.add_client(c);
        (s, id)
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

    async fn run(s: &mut Server, id: u16, cmd: &str) -> Vec<String> {
        s.command_dispatch(id, cmd.as_bytes(), false).await;
        said(s, id)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn gender_and_race_illusions_change_the_caller() {
        let (mut s, id) = gm();
        assert_eq!(
            run(&mut s, id, "#set gender").await[0],
            "Usage: #set gender [Gender ID]"
        );
        assert_eq!(run(&mut s, id, "#set gender 7").await.len(), 2);
        assert_eq!(
            run(&mut s, id, "#set gender 1").await,
            ["Gender changed for yourself to Female (1)."]
        );
        assert_eq!(s.entity.clients[&id].gender, 1);
        assert_eq!(
            run(&mut s, id, "#set race 128").await,
            ["You are now temporarily a(n) Iksar (128)."]
        );
        assert_eq!(s.entity.clients[&id].race, 128);
        assert_eq!(
            run(&mut s, id, "#set race 0").await,
            ["You have been returned to your base race."]
        );
        assert!(run(&mut s, id, "#set frozen on").await[0].starts_with("You must have a target"));
    }

    /// `#set texture` describes the caller with `TargetDescriptionType::UCSelf`: "Yourself", not "You"
    #[tokio::test(flavor = "current_thread")]
    async fn texture_names_the_caller_yourself() {
        let (mut s, id) = gm();
        let out = run(&mut s, id, "#set texture 2").await;
        assert!(
            out[0].starts_with("Texture Changed for Yourself | Texture: 2"),
            "{out:?}"
        );
    }
}
