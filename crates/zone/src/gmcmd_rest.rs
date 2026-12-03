//! More GM commands (zone/gm_commands/*.cpp, upstream 1d9cb5c): #emote, #interrupt, #aggrozone, #doanim,
//! #dye, #undye. Dispatched from `run_command_rest`, which gmcmd_more.rs calls for what it does not know.

use eq_db_repos::tables::character_material::CharacterMaterial;

use crate::Server;
use crate::dialogue_tables::{ANIMATION_NAMES, ANIMATIONS};
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;
use crate::inventory::Save;
use crate::inventory_profile::InventoryProfile;
use crate::item_data::ItemDataExt;

impl Server {
    pub(crate) async fn run_command_rest(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_emote" => self.cmd_emote(id, sep),
            "command_interrupt" => self.cmd_interrupt(id, sep),
            "command_aggrozone" => self.cmd_aggrozone(id, sep),
            "command_doanim" => self.cmd_doanim(id, sep),
            "command_dye" => self.cmd_dye(id, sep).await,
            "command_undye" => self.cmd_undye(id).await,
            _ => return false,
        }
        true
    }

    /// The caller's target of any kind, else the caller (`Mob* t = c; if (c->GetTarget()) t = c->GetTarget();`).
    fn rest_target(&self, id: u16) -> Tgt {
        self.gm_target(id).unwrap_or(Tgt::Client(id))
    }

    fn cmd_emote(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 3 || !sep.is_number(2) {
            for m in [
                "Usage: #emote [Name] [Type] [Message]",
                "Usage: #emote world [Type] [Message]",
                "Usage: #emote zone [Type] [Message]",
            ] {
                self.gm_msg(id, m);
            }
            return;
        }
        if !self.world.connected() {
            self.gm_msg(id, "Error: World server disconnected!");
            return;
        }
        let is_world = sep.a(1).eq_ignore_ascii_case("world");
        let is_zone = sep.a(1).eq_ignore_ascii_case("zone");
        let message = sep.plus(3);
        let typ = to_int(&sep.a(2)) as u32;
        let to = sep.a(1);
        // Strings::Split on "^": a message without one is a single piece
        for m in message.split('^') {
            if is_zone {
                self.message_status(0, 0, typ, &eq_db_repos::latin1_encode(m));
            } else {
                let to = (!is_world).then(|| to.as_bytes());
                self.send_emote_message(to, 0, typ, m);
            }
        }
    }

    fn cmd_interrupt(&mut self, id: u16, sep: &Sep) {
        let mut message = 0x01b7u32;
        if sep.argnum >= 1 && sep.is_number(1) {
            message = to_int(&sep.a(1)) as u16 as u32;
        }
        // the color argument is parsed upstream but "not used right now"
        self.interrupt_active_spell_msg(id, message);
    }

    fn cmd_aggrozone(&mut self, id: u16, sep: &Sep) {
        let target = self.rest_target(id);
        let hate = if sep.is_number(1) {
            to_int(&sep.a(1))
        } else {
            0
        };
        let npcs: Vec<u16> = self.entity.npcs.keys().copied().collect();
        for n in npcs {
            self.npc_add_to_hate_list(n, target.id(), hate, true);
        }
        let d = self.target_desc(id, target, false);
        self.gm_msg(id, &format!("Aggroing zone on {d}."));
    }

    fn cmd_doanim(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(id, "Usage: #doanim [Name|Number] [Speed]");
            return;
        }
        let t = self.rest_target(id);
        let name_of = |i: i32| {
            ANIMATION_NAMES
                .iter()
                .find(|(k, _)| *k == i)
                .map(|(_, n)| *n)
        };
        let (animation_id, animation_name);
        if sep.is_number(1) {
            animation_id = to_int(&sep.a(1)) as i32;
            match name_of(animation_id) {
                Some(n) => animation_name = n,
                None => {
                    self.gm_msg(
                        id,
                        &format!("Animation ID {animation_id} does not exist or is invalid."),
                    );
                    return;
                }
            }
        } else {
            let crit = sep.a(1).to_lowercase();
            if let Some((_, i)) = ANIMATIONS.iter().find(|(n, _)| *n == crit) {
                animation_id = *i;
                animation_name = name_of(*i).unwrap_or("");
            } else if let Some((i, n)) = ANIMATION_NAMES
                .iter()
                .find(|(_, n)| n.to_lowercase().contains(&crit))
            {
                animation_id = *i;
                animation_name = n;
            } else {
                self.gm_msg(
                    id,
                    &format!("No Animation could be found matching '{}'.", sep.a(1)),
                );
                return;
            }
        }
        let speed = if sep.is_number(2) {
            to_int(&sep.a(2)) as i32
        } else {
            0
        };
        let speed_message = if speed != 0 {
            format!(" at speed {speed}")
        } else {
            String::new()
        };
        let who = self.target_desc(id, t, true);
        self.gm_msg(
            id,
            &format!(
                "{who} {} now performing the {animation_name} ({animation_id}) animation{speed_message}.",
                if t == Tgt::Client(id) { "are" } else { "is" },
            ),
        );
        self.do_anim_speed(t.id(), animation_id as u8, speed as u8);
    }

    async fn cmd_dye(&mut self, id: u16, sep: &Sep) {
        const USAGE: &str =
            "Command Syntax: #dye help | #dye [slot] [red] [green] [blue] [use_tint]";
        let n = sep.argnum;
        if n == 0 {
            self.gm_msg(id, USAGE);
            return;
        }
        if n == 1 && sep.a(1).eq_ignore_ascii_case("help") {
            let slots = ["Helmet", "Chest", "Arms", "Wrist", "Hands", "Legs", "Feet"];
            self.gm_msg(id, USAGE);
            self.gm_msg(id, "Red, Green, and Blue go from 0 to 255.");
            let list: Vec<String> = slots
                .iter()
                .enumerate()
                .map(|(i, s)| format!("({i}) {s}"))
                .collect();
            self.gm_msg(id, &format!("Slots are as follows: {}", list.join(", ")));
            return;
        }
        let arg = |i: usize, d: u8| {
            if n >= i && sep.is_number(i) {
                to_int(&sep.a(i)) as u8
            } else {
                d
            }
        };
        let (slot, red, green, blue, use_tint) = (
            arg(1, 0),
            arg(2, 255),
            arg(3, 255),
            arg(4, 255),
            arg(5, 255),
        );
        if self.rules.b("Command:DyeCommandRequiresDyes") {
            const DYE: u32 = 32557;
            if self.count_item(id, DYE) >= 1 {
                let at = self.entity.clients.get(&id).map(|c| {
                    c.items
                        .inv
                        .has_item(DYE, 1, crate::inventory_profile::INV_WHERE_PERSONAL)
                });
                if let Some(s) = at.filter(|s| *s != crate::inventory_profile::INVALID_INDEX) {
                    self.delete_item_in_inventory(id, s, 1, true, true).await;
                }
            } else {
                self.load_items(vec![DYE]).await;
                let name = self
                    .get_item(DYE)
                    .map(|i| ItemDataExt::name(&*i))
                    .unwrap_or_default();
                // the saylink of the item is plain text here
                self.gm_msg(id, &format!("This command requires a {name} to use."));
                return;
            }
        }
        self.dye_armor_by_slot(id, slot, red, green, blue, use_tint)
            .await;
    }

    /// Client::DyeArmorBySlot
    pub(crate) async fn dye_armor_by_slot(
        &mut self,
        id: u16,
        slot: u8,
        red: u8,
        green: u8,
        blue: u8,
        use_tint: u8,
    ) {
        // the C++ indexes item_tint.Slot[slot] unchecked: 9 textures, anything above is refused here
        if slot as usize >= 9 {
            return;
        }
        let item_slot = InventoryProfile::calc_slot_from_material(slot);
        let color = (u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue);
        let Some(c) = self.cl(id) else { return };
        let cid = c.character_id;
        let worn = c
            .items
            .inv
            .get_mut(item_slot)
            .map(|i| i.color = color)
            .is_some();
        let mut t = c.pp.item_tint.Slot[slot as usize].Color;
        let use_bits = if worn {
            if use_tint != 0 { 0xFF } else { 0 }
        } else {
            t >> 24
        };
        t = (use_bits << 24) | color;
        c.pp.item_tint.Slot[slot as usize].Color = t;
        if worn {
            if let Ok(mut conn) = self.db.conn().await {
                let repo = self.db.repo::<CharacterMaterial>();
                crate::db::ok(
                    repo.delete_where(&mut conn, &format!("id = {cid} AND slot = {slot}"))
                        .await,
                    "SaveCharacterMaterialColor",
                );
                crate::db::ok(
                    repo.insert_many(
                        &mut conn,
                        &[CharacterMaterial {
                            id: cid,
                            slot,
                            blue,
                            green,
                            red,
                            use_tint: 0xFF,
                            color,
                        }],
                    )
                    .await,
                    "SaveCharacterMaterialColor",
                );
            }
            self.inv_save(id, Save::Slot(item_slot)).await;
        }
        self.send_wear_change(id, slot as usize);
    }

    async fn cmd_undye(&mut self, id: u16) {
        let target = match self.gm_target(id) {
            Some(Tgt::Client(t)) if self.entity.clients.get(&id).is_some_and(|c| c.pp.gm != 0) => t,
            _ => id,
        };
        self.client_undye(target).await;
        let d = self.target_desc(id, Tgt::Client(target), false);
        self.gm_msg(id, &format!("Undyed armor for {d}."));
    }

    /// Client::Undye
    async fn client_undye(&mut self, id: u16) {
        for slot in 0..=8u8 {
            let item_slot = InventoryProfile::calc_slot_from_material(slot);
            let Some(c) = self.cl(id) else { return };
            let had = c
                .items
                .inv
                .get_mut(item_slot)
                .map(|i| i.color = i.item.Color)
                .is_some();
            c.pp.item_tint.Slot[slot as usize].Color = 0;
            if had {
                self.inv_save(id, Save::Slot(item_slot)).await;
            }
            self.send_wear_change(id, slot as usize);
        }
        let Some(c) = self.cl(id) else { return };
        let cid = c.character_id;
        if let Ok(mut conn) = self.db.conn().await {
            crate::db::ok(
                self.db
                    .repo::<CharacterMaterial>()
                    .delete_where(&mut conn, &format!("id = {cid}"))
                    .await,
                "DeleteCharacterMaterialColor",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};
    use eq_rof2::ops::OP_SpecialMesg;

    /// A server with a status 255 GM client and a second client.
    pub(crate) fn gm() -> (Server, u16, u16) {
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
            s.entity.add_client(c)
        };
        let a = mk(&mut s, b"Admin", 255);
        let b = mk(&mut s, b"Other", 0);
        (s, a, b)
    }

    pub(crate) fn said(s: &mut Server, id: u16) -> Vec<String> {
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

    pub(crate) async fn run(s: &mut Server, id: u16, line: &str) -> Vec<String> {
        s.command_dispatch(id, line.as_bytes(), false).await;
        said(s, id)
    }

    #[tokio::test]
    async fn emote_usage_and_world_down() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#emote zone 15").await.len(), 3);
        // no world link in the test server
        assert_eq!(
            run(&mut s, a, "#emote zone 15 hello").await,
            ["Error: World server disconnected!"]
        );
    }

    #[tokio::test]
    async fn doanim_names_ids_and_errors() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#doanim").await,
            ["Usage: #doanim [Name|Number] [Speed]"]
        );
        assert_eq!(
            run(&mut s, a, "#doanim 9999").await,
            ["Animation ID 9999 does not exist or is invalid."]
        );
        assert_eq!(
            run(&mut s, a, "#doanim zzzzz").await,
            ["No Animation could be found matching 'zzzzz'."]
        );
        assert_eq!(
            run(&mut s, a, "#doanim salute 5").await,
            ["You are now performing the Salute (67) animation at speed 5."]
        );
        // a part of the display name finds the first by id
        assert_eq!(
            run(&mut s, a, "#doanim 2h").await,
            ["You are now performing the 2H Slashing (3) animation."]
        );
    }

    #[tokio::test]
    async fn dye_help_and_undye() {
        let (mut s, a, _) = gm();
        let h = run(&mut s, a, "#dye help").await;
        assert_eq!(h.len(), 3);
        assert_eq!(
            h[2],
            "Slots are as follows: (0) Helmet, (1) Chest, (2) Arms, (3) Wrist, (4) Hands, (5) Legs, (6) Feet"
        );
        // no worn item: only the tint is set
        run(&mut s, a, "#dye 1 10 20 30 1").await;
        let t = s.entity.clients[&a].pp.item_tint.Slot[1].Color;
        assert_eq!(t & 0x00FF_FFFF, (10 << 16) | (20 << 8) | 30);
        assert_eq!(
            run(&mut s, a, "#undye").await,
            ["Undyed armor for yourself."]
        );
        let c = s.entity.clients[&a].pp.item_tint.Slot[1].Color;
        assert_eq!(c, 0);
    }

    #[tokio::test]
    async fn aggrozone_reports() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#aggrozone 100").await,
            ["Aggroing zone on yourself."]
        );
    }
}
