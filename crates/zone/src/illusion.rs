//! Mob::SendIllusionPacket (zone/mob.cpp): an illusion changes the race, gender, size, textures and
//! face of a mob and tells the clients with OP_Illusion.
//!
//! Not ported: the appearance of a client is not kept apart from its profile (hair, beard and
//! eye changes go to the packet and the clients only) and
//! the saved appearance effects.

use eq_rof2::structs::emu::Illusion_Struct;

use crate::Server;

/// `AppearanceStruct`: 255 / u32::MAX = keep what the mob has, `size` <= 0 = the race's default
#[derive(Clone, Debug)]
pub struct Appearance {
    pub gender_id: u8,
    pub race_id: u16,
    pub size: f32,
    pub texture: u8,
    pub helmet_texture: u8,
    pub hair: u8,
    pub hair_color: u8,
    pub beard: u8,
    pub beard_color: u8,
    pub eye_color_one: u8,
    pub eye_color_two: u8,
    pub face: u8,
    pub drakkin_details: u32,
    pub drakkin_heritage: u32,
    pub drakkin_tattoo: u32,
    /// only this client gets the packet
    pub target: Option<u16>,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            gender_id: u8::MAX,
            race_id: 0,
            size: 0.0,
            texture: u8::MAX,
            helmet_texture: u8::MAX,
            hair: u8::MAX,
            hair_color: u8::MAX,
            beard: u8::MAX,
            beard_color: u8::MAX,
            eye_color_one: u8::MAX,
            eye_color_two: u8::MAX,
            face: u8::MAX,
            drakkin_details: u32::MAX,
            drakkin_heritage: u32::MAX,
            drakkin_tattoo: u32::MAX,
            target: None,
        }
    }
}

/// What the mob wears now (the values a 255 keeps)
pub(crate) struct Cur {
    pub(crate) texture: u8,
    pub(crate) helm: u8,
    pub(crate) hair: u8,
    pub(crate) hair_color: u8,
    pub(crate) beard: u8,
    pub(crate) beard_color: u8,
    pub(crate) eye1: u8,
    pub(crate) eye2: u8,
    pub(crate) face: u8,
    pub(crate) details: u32,
    pub(crate) heritage: u32,
    pub(crate) tattoo: u32,
    pub(crate) base_race: u16,
    pub(crate) base_gender: u8,
    /// `GetBaseRace()`: the race of the type or the profile (`base_race` above is what `Race::Doug` becomes: the model first)
    pub(crate) raw_race: u16,
}

impl Server {
    pub(crate) fn illusion_cur(&self, id: u16) -> Option<Cur> {
        if let Some(n) = self.entity.npcs.get(&id) {
            let t = &n.npc_type;
            return Some(Cur {
                texture: n.texture,
                helm: n.helmtexture,
                hair: t.hairstyle,
                hair_color: t.haircolor,
                beard: t.beard,
                beard_color: t.beardcolor,
                eye1: t.eyecolor1,
                eye2: t.eyecolor2,
                face: t.luclinface,
                details: t.drakkin_details,
                heritage: t.drakkin_heritage,
                tattoo: t.drakkin_tattoo,
                base_race: if n.use_model != 0 {
                    n.use_model
                } else {
                    t.race
                },
                base_gender: t.gender,
                raw_race: t.race,
            });
        }
        let c = self.entity.clients.get(&id)?;
        let p = &c.pp;
        Some(Cur {
            texture: c.texture,
            helm: c.helmtexture,
            hair: p.hairstyle,
            hair_color: p.haircolor,
            beard: p.beard,
            beard_color: p.beardcolor,
            eye1: p.eyecolor1,
            eye2: p.eyecolor2,
            face: p.face,
            details: p.drakkin_details,
            heritage: p.drakkin_heritage,
            tattoo: p.drakkin_tattoo,
            base_race: p.race as u16,
            base_gender: p.gender as u8,
            raw_race: p.race as u16,
        })
    }

    /// Mob::SendIllusionPacket
    pub(crate) fn send_illusion(&mut self, id: u16, a: &Appearance) {
        let Some(cur) = self.illusion_cur(id) else {
            return;
        };
        let is_client = self.entity.clients.contains_key(&id);
        let (race, gender, name) = if let Some(n) = self.entity.npcs.get(&id) {
            (n.race, n.gender, n.name.clone())
        } else if let Some(c) = self.entity.clients.get(&id) {
            (c.race, c.gender, c.name.clone())
        } else {
            return;
        };
        let max8 = u8::MAX;
        let mut new_race = if a.race_id != 0 {
            a.race_id
        } else {
            cur.base_race
        };
        let mut new_gender = if a.gender_id != max8 {
            a.gender_id
        } else if a.race_id != 0 {
            crate::default_gender::default_gender(a.race_id, a.gender_id)
        } else {
            cur.base_gender
        };
        let mut new_size = if a.size <= 0.0 {
            crate::npc::race_gender_default_height(i32::from(race), i32::from(gender))
        } else {
            a.size
        };
        let keep = |v: u8, c: u8| if v == max8 { c } else { v };
        let mut texture = if a.texture == max8 && !crate::npc::is_player_race(a.race_id) {
            cur.texture
        } else {
            a.texture
        };
        let mut helm = if a.helmet_texture == max8 && !crate::npc::is_player_race(race) {
            cur.helm
        } else {
            a.helmet_texture
        };
        let (mut hair, mut hair_color) =
            (keep(a.hair, cur.hair), keep(a.hair_color, cur.hair_color));
        let (mut beard, mut beard_color) = (
            keep(a.beard, cur.beard),
            keep(a.beard_color, cur.beard_color),
        );
        let (mut eye1, mut eye2) = (
            keep(a.eye_color_one, cur.eye1),
            keep(a.eye_color_two, cur.eye2),
        );
        let mut face = keep(a.face, cur.face);
        let kept = |v: u32, c: u32| if v == u32::MAX { c } else { v };
        let (mut details, mut heritage, mut tattoo) = (
            kept(a.drakkin_details, cur.details),
            kept(a.drakkin_heritage, cur.heritage),
            kept(a.drakkin_tattoo, cur.tattoo),
        );
        // back to the base race: a client returns to the features of its profile
        if is_client
            && a.race_id == 0
            && let Some(c) = self.entity.clients.get(&id)
        {
            let p = &c.pp;
            beard = p.beard;
            beard_color = p.beardcolor;
            details = p.drakkin_details;
            heritage = p.drakkin_heritage;
            tattoo = p.drakkin_tattoo;
            eye1 = p.eyecolor1;
            eye2 = p.eyecolor1;
            face = p.face;
            new_gender = p.gender as u8;
            helm = max8;
            hair = p.hairstyle;
            hair_color = p.haircolor;
            new_race = p.race as u16;
            new_size = c.size;
            texture = max8;
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.race = new_race;
            n.gender = new_gender;
            n.size = new_size;
            if helm != max8 {
                n.helmtexture = helm;
            }
            if texture != max8 {
                n.texture = texture;
            }
        } else if let Some(c) = self.entity.clients.get_mut(&id) {
            c.race = new_race;
            c.gender = new_gender;
            c.size = new_size;
            if helm != max8 {
                c.helmtexture = helm;
            }
            if texture != max8 {
                c.texture = texture;
            }
        }
        let mut p: Illusion_Struct = eq_rof2::pod::zeroed();
        p.spawnid = u32::from(id);
        let clean = crate::quest::clean_mob_name(&String::from_utf8_lossy(&name));
        crate::pod::strcpy(&mut p.charname, clean.as_bytes());
        p.beardcolor = beard_color;
        p.beard = beard;
        p.drakkin_heritage = heritage;
        p.drakkin_tattoo = tattoo;
        p.drakkin_details = details;
        p.eyecolor1 = eye1;
        p.eyecolor2 = eye2;
        p.face = u32::from(face);
        p.gender = new_gender;
        p.hairstyle = hair;
        p.haircolor = hair_color;
        p.helmtexture = helm;
        p.race = new_race;
        p.size = new_size;
        p.texture = texture;
        let bytes = eq_rof2::pod::bytes(&p);
        match a.target {
            Some(t) => {
                if let Some(c) = self.entity.clients.get_mut(&t) {
                    c.queue_connected(eq_rof2::ops::OP_Illusion, bytes.to_vec());
                }
            }
            None => self
                .entity
                .queue_clients(Some(id), false, eq_rof2::ops::OP_Illusion, bytes),
        }
        // refresh armor and tints after the illusion packet
        self.send_armor_appearance(id, None);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    #[test]
    fn default_genders_follow_the_race_tables() {
        use crate::default_gender::default_gender;
        // a player race keeps the gender given, male for neuter or more
        assert_eq!(default_gender(1, 1), 1);
        assert_eq!(default_gender(1, 2), 0);
        // single-gender and neutral races
        assert_eq!(default_gender(25, 1), 1, "pixie is female only");
        assert_eq!(default_gender(21, 1), 2, "skeletons are neuter");
    }

    #[test]
    fn an_illusion_changes_the_mob_and_goes_to_the_clients() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let t = NpcType {
            race: 1,
            gender: 0,
            size: 6.0,
            ..Default::default()
        };
        let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        n.race = 1;
        let nid = s.add_npc(n);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        s.send_illusion(
            nid,
            &Appearance {
                race_id: 128,
                texture: 3,
                size: 7.5,
                ..Default::default()
            },
        );
        let n = &s.entity.npcs[&nid];
        assert_eq!((n.race, n.gender, n.size, n.texture), (128, 0, 7.5, 3));
        let out = &s.entity.clients[&cid].outbox;
        let (_, d) = out
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_Illusion)
            .expect("an OP_Illusion");
        assert_eq!(u16::from_le_bytes([d[68], d[69]]), 128);
        // race 0: back to the type's race
        s.send_illusion(nid, &Appearance::default());
        assert_eq!(s.entity.npcs[&nid].race, 1);
    }

    /// Mob::SendIllusionPacket keeps the texture on a player too (mob.cpp): a fade sends texture 0, the next
    /// illusion that names none sends it again, and Mob::FillSpawnStruct shows it. Before, 0xFF both times.
    #[test]
    fn a_player_keeps_the_texture_an_illusion_left() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        c.race = 1;
        let cid = s.entity.add_client(c);
        let fade = Appearance {
            race_id: 1,
            texture: 0,
            ..Default::default()
        };
        s.send_illusion(cid, &fade);
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        let wolf = Appearance {
            race_id: 42,
            ..Default::default()
        };
        s.send_illusion(cid, &wolf);
        let c = &s.entity.clients[&cid];
        let (_, d) = c
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_Illusion)
            .expect("an OP_Illusion");
        assert_eq!(d[73], 0);
        let spawn = c.fill_spawn_struct(false).spawn;
        assert_eq!({ spawn.mount_color }, 0);
        assert_eq!(
            (
                spawn.equipment.Slot[0].Material,
                spawn.equipment.Slot[1].Material
            ),
            (0xFF, 0)
        );
    }
}
