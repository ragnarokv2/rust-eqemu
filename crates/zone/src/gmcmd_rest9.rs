//! #wc (zone/gm_commands/wc.cpp, upstream 1d9cb5c): a wear change sent to everybody.

use eq_rof2::ops::OP_WearChange;
use eq_rof2::structs::emu::WearChange_Struct;

use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;

impl Server {
    pub(crate) async fn run_command_rest9(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_wc" => self.cmd_wc(id, sep),
            "command_fixmob" => self.cmd_fixmob(id, sep),
            "command_summonburiedplayercorpse" => self.cmd_summonburied(id).await,
            "command_delpetition" => self.cmd_delpetition(id, sep).await,
            _ => return false,
        }
        true
    }

    /// Mob::SendTextureWC, the texture kept in the mob's texture profile. Fixed vs C++: a slot above the nine armor slots is refused (the C++ indexes the
    /// tint array unchecked).
    fn cmd_wc(&mut self, id: u16, sep: &Sep) {
        let n = sep.argnum;
        if n < 2 || !sep.is_number(1) || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #wc [Slot ID] [Material]");
            self.gm_msg(
                id,
                "Usage: #wc [Slot ID] [Material] [Hero Forge Model] [Elite Material]",
            );
            return;
        }
        let t = self.gm_target(id).unwrap_or(Tgt::Client(id));
        let slot = to_int(&sep.a(1)) as u8;
        let texture = to_int(&sep.a(2)) as u32;
        let mut hero = 0u32;
        let mut elite = 0u32;
        if n >= 3 && sep.is_number(3) {
            hero = to_int(&sep.a(3)) as u32;
            // the shorthand Hero Forge id
            if (1..=999).contains(&hero) {
                hero = hero * 100 + u32::from(slot);
            }
        }
        if n >= 4 && sep.is_number(4) {
            elite = to_int(&sep.a(4)) as u32;
        }
        if slot >= 9 {
            return;
        }
        let color = match t {
            Tgt::Client(i) => self
                .entity
                .clients
                .get(&i)
                .map_or(0, |c| c.pp.item_tint.Slot[usize::from(slot)].Color),
            Tgt::Npc(i) => self
                .entity
                .npcs
                .get(&i)
                .map_or(0, |x| x.armor_tint[usize::from(slot)]),
        };
        let mut w: WearChange_Struct = eq_rof2::pod::zeroed();
        w.spawn_id = t.id();
        w.material = texture;
        w.elite_material = elite;
        w.hero_forge_model = hero;
        w.color.Color = color;
        w.wear_slot_id = slot;
        // Mob::SendTextureWC: the mob keeps the texture (SetMobTextureProfile)
        if let Some(m) = self.entity.mob_mut(t.id()) {
            m.set_texture_profile(slot, texture);
        }
        self.entity
            .queue_clients(None, false, OP_WearChange, eq_rof2::pod::bytes(&w));
    }
    async fn cmd_summonburied(&mut self, id: u16) {
        let t = self.gm_client_target(id);
        let Some(c) = self.entity.clients.get(&t) else {
            return;
        };
        let (cid, pos) = (c.character_id, c.position);
        let sql = format!(
            "SELECT id FROM `{}` WHERE charid = {cid} AND is_buried = 1 LIMIT 1",
            self.db.t("character_corpses")
        );
        if self.db.raw(&sql).await.is_empty() {
            let you = self.target_desc(id, Tgt::Client(t), true);
            self.gm_msg(
                id,
                &format!(
                    "{you} {} not have any buried corpses.",
                    if id == t { "do" } else { "does" }
                ),
            );
            return;
        }
        self.quest_summon_buried_corpse(cid, pos).await;
    }

    async fn cmd_delpetition(&mut self, id: u16, sep: &Sep) {
        let arg = sep.a(1);
        if arg.is_empty() || arg == "*" {
            self.gm_msg(
                id,
                "Usage: #delpetition (petition number) Type #listpetition for a list",
            );
            return;
        }
        let num = to_int(&sep.plus(1)) as i32;
        if let Some(c) = self.cl(id) {
            c.message(
                crate::inventory::chat_color::RED,
                &format!("Attempting to delete petition number: {num}"),
            );
        }
        let sql = format!("DELETE FROM {} WHERE petid = {num}", self.db.t("petitions"));
        if !self.gm_write(id, &sql).await {
            return;
        }
    }

    /// #fixmob [type] [next|previous]: steps one look value and sends the whole look. The kept C++ quirks:
    /// the Barbarian, Erudite and elf face fixes use the tattoo, hair and beard values as they are.
    fn cmd_fixmob(&mut self, id: u16, sep: &Sep) {
        use crate::illusion::Appearance;
        const TYPES: [&str; 12] = [
            "beard",
            "beard_color",
            "drakkin_details",
            "drakkin_heritage",
            "drakkin_tattoo",
            "face",
            "gender",
            "hair",
            "hair_color",
            "helm",
            "race",
            "texture",
        ];
        if sep.argnum < 2 {
            for t in TYPES {
                self.gm_msg(id, &format!("Usage: #fixmob {t} [Next|Previous]"));
            }
            return;
        }
        let t = self.gm_target(id).unwrap_or(Tgt::Client(id));
        let kind = sep.a(1).to_lowercase();
        let mv = sep.a(2).to_lowercase();
        let is_next = mv.starts_with('n');
        let is_previous = mv.starts_with('p');
        let adjustment: u32 = if is_next { 1 } else { u32::MAX };
        if !TYPES.contains(&kind.as_str()) {
            for ty in TYPES {
                self.gm_msg(id, &format!("Usage: #fixmob {ty} [Next|Previous]"));
            }
            return;
        }
        let Some(cur) = self.illusion_cur(t.id()) else {
            return;
        };
        let (mut race, mut gender) = match t {
            Tgt::Client(i) => self
                .entity
                .clients
                .get(&i)
                .map_or((0, 0), |c| (c.race, c.gender)),
            Tgt::Npc(i) => self
                .entity
                .npcs
                .get(&i)
                .map_or((0, 0), |n| (n.race, n.gender)),
        };
        let (mut texture, mut helm) = (u8::MAX, u8::MAX);
        let (mut hair_color, mut beard_color) = (cur.hair_color, cur.beard_color);
        let (mut hair_style, mut face, mut beard) = (cur.hair, cur.face, cur.beard);
        let (mut heritage, mut tattoo, mut details) =
            (cur.heritage as u8, cur.tattoo as u8, cur.details as u8);
        // the wrap of one value: 0 and "previous" go to the top, the top and "next" go to 0
        let step = |v: u8, top: u8| -> u8 {
            if v == 0 && is_previous {
                top
            } else if v >= top && is_next {
                0
            } else {
                (u32::from(v).wrapping_add(adjustment)) as u8
            }
        };
        let (name, value): (&str, String);
        match kind.as_str() {
            "race" => {
                let max = self.rules.i("NPC:MaxRaceID") as u16;
                race = if race == 1 && is_previous {
                    max
                } else if race >= max && is_next {
                    1
                } else {
                    (u32::from(race).wrapping_add(adjustment)) as u16
                };
                (name, value) = ("Race", race.to_string());
            }
            "gender" => {
                gender = step(gender, 2);
                (name, value) = ("Gender", gender.to_string());
            }
            "texture" => {
                texture = step(cur.texture, 25);
                (name, value) = ("Texture", texture.to_string());
            }
            "helm" => {
                helm = step(cur.helm, 25);
                (name, value) = ("Helm Texture", helm.to_string());
            }
            "face" => {
                face = step(face, 87);
                (name, value) = ("Face", face.to_string());
            }
            "hair" => {
                hair_style = step(hair_style, 8);
                (name, value) = ("Hair Style", hair_style.to_string());
            }
            "hair_color" => {
                hair_color = step(hair_color, 24);
                (name, value) = ("Hair Color", hair_color.to_string());
            }
            "beard" => {
                beard = step(beard, 11);
                (name, value) = ("Beard Style", beard.to_string());
            }
            "beard_color" => {
                beard_color = step(beard_color, 24);
                (name, value) = ("Beard Color", beard_color.to_string());
            }
            "drakkin_heritage" => {
                heritage = step(heritage, 6);
                (name, value) = ("Drakkin Heritage", heritage.to_string());
            }
            "drakkin_tattoo" => {
                tattoo = step(tattoo, 8);
                (name, value) = ("Drakkin Tattoo", tattoo.to_string());
            }
            _ => {
                details = step(details, 7);
                (name, value) = ("Drakkin Details", details.to_string());
            }
        }
        match race {
            // Barbarian
            2 => {
                if face > 10 {
                    face = face.wrapping_sub((tattoo.wrapping_sub(1)).wrapping_mul(10));
                }
                face = face.wrapping_add(tattoo.wrapping_mul(10));
            }
            // Erudite
            3 => {
                if face > 10 {
                    face = face.wrapping_sub((hair_style.wrapping_sub(1)).wrapping_mul(10));
                }
                face = face.wrapping_add(hair_style.wrapping_mul(10));
            }
            // High Elf, Dark Elf, Half Elf
            5..=7 => {
                if face > 10 {
                    face = face.wrapping_sub((beard.wrapping_sub(1)).wrapping_mul(10));
                }
                face = face.wrapping_add(beard.wrapping_mul(10));
            }
            _ => {}
        }
        let a = Appearance {
            beard,
            beard_color,
            drakkin_details: u32::from(details),
            drakkin_heritage: u32::from(heritage),
            drakkin_tattoo: u32::from(tattoo),
            eye_color_one: cur.eye1,
            eye_color_two: cur.eye2,
            face,
            gender_id: gender,
            hair: hair_style,
            hair_color,
            helmet_texture: helm,
            race_id: race,
            texture,
            ..Appearance::default()
        };
        self.send_illusion(t.id(), &a);
        let who = if t == Tgt::Client(id) {
            "Yourself".to_string()
        } else {
            self.target_desc(id, t, false)
        };
        self.gm_msg(
            id,
            &format!("Appearance for {who} | Type: {name} Value: {value}"),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn wc_usage_and_a_change() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#wc 1").await.len(), 2);
        assert_eq!(
            run(&mut s, a, "#delpetition").await,
            ["Usage: #delpetition (petition number) Type #listpetition for a list"]
        );
        assert_eq!(run(&mut s, a, "#fixmob").await.len(), 12);
        s.command_dispatch(a, b"#wc 1 5", false).await;
        let sent = s.entity.clients[&a]
            .outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_WearChange);
        assert!(sent);
    }
}
