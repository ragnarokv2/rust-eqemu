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

/// `MAX_DISCIPLINE_TIMERS` (common/eq_packet_structs.h), `pTimerDisciplineReuseStart`
const MAX_DISCIPLINE_TIMERS: u32 = 20;
const DISCIPLINE_REUSE_START: u32 = 14;

impl Server {
    /// The GM commands of the gmcmd_rest*.rs files: each handler answers whether the command was its own.
    /// A flat loop, not a chain: nested dispatchers piled their poll frames on the stack and a debug
    /// test thread overflowed.
    pub(crate) async fn run_command_rest(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        if Box::pin(self.run_command_rest1(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest2(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest3(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest4(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest5(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest6(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest7(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest9(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest10(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest11(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest12(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest13(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest14(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest15(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest16(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest18(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest19(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest20(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_command_rest21(id, func, sep)).await {
            return true;
        }
        Box::pin(self.run_command_rest26(id, func, sep)).await
    }

    /// The `#set`, `#show` and `#find` sub commands of the gmcmd_rest*.rs files (a flat loop, like the commands).
    pub(crate) async fn run_sub_rest(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        if Box::pin(self.run_sub_rest3(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest7(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest8(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest10(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest15(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest17(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest19(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest20(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest21(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest22(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest23(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest24(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest25(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest26(id, func, sep)).await {
            return true;
        }
        if Box::pin(self.run_sub_rest27(id, func, sep)).await {
            return true;
        }
        Box::pin(self.run_sub_rest31(id, func, sep)).await
    }

    async fn run_command_rest1(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_emote" => self.cmd_emote(id, sep),
            "command_interrupt" => self.cmd_interrupt(id, sep),
            "command_aggrozone" => self.cmd_aggrozone(id, sep),
            "command_doanim" => self.cmd_doanim(id, sep),
            "command_dye" => self.cmd_dye(id, sep).await,
            "command_undye" => self.cmd_undye(id).await,
            "command_traindisc" => self.cmd_traindisc(id, sep).await,
            "command_untraindisc" => self.cmd_untraindisc(id, sep).await,
            "command_untraindiscs" => self.cmd_untraindiscs(id).await,
            "command_resetdisc_timer" => self.cmd_resetdisc_timer(id, sep),
            "command_exptoggle" => self.cmd_exptoggle(id, sep).await,
            "command_grantaa" => self.cmd_grantaa(id, sep).await,
            "command_resetaa_timer" => self.cmd_resetaa_timer(id, sep),
            "command_clearxtargets" => self.cmd_clearxtargets(id, sep),
            "command_illusion_block" => self.cmd_illusion_block(id, sep),
            "command_petname" => self.cmd_petname(id, sep),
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
                let to = (!is_world).then_some(to.as_bytes());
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

    // ---- disciplines ------------------------------------------------------------------------

    /// Client::GetLearnableDisciplines up to the `Spells:EnableSpellGlobals` / `EnableSpellBuckets` checks
    /// (`client_learn_disciplines` applies them)
    pub(crate) fn learnable_disciplines(&self, t: u16, min_level: u8, max_level: u8) -> Vec<u16> {
        let Some(c) = self.entity.clients.get(&t) else {
            return vec![];
        };
        let class = usize::from(c.class_).saturating_sub(1).min(15);
        let cha_hack = self.rules.b("Spells:UseCHAScribeHack");
        let known = c.pp.disciplines.values;
        let mut out = vec![];
        for sid in 0..self.spells.records.min(u32::from(u16::MAX)) as u16 {
            let Some(sp) = self.spells.get(sid) else {
                continue;
            };
            let f = &sp.formula;
            let lvl = f.classes[class];
            if !self.rules.f().is_discipline(sid, f)
                || f.classes[0] == 0
                || (max_level != 0 && lvl > max_level)
                || (min_level > 1 && lvl < min_level)
                || f.skill == crate::gmcmd_cmds::SKILL_TIGER_CLAW
                || (cha_hack && f.effect_id[11] == eq_formulas::spells::se::CHA)
                || known.contains(&u32::from(sid))
            {
                continue;
            }
            out.push(sid);
        }
        out
    }

    /// Client::SendDisciplineUpdate
    pub(crate) fn send_discipline_update(&mut self, id: u16) {
        if let Some(c) = self.cl(id) {
            let d = c.pp.disciplines;
            c.queue(eq_rof2::ops::OP_DisciplineUpdate, crate::pod::to_vec(&d));
        }
    }

    /// Client::SaveDisciplines: the valid slots are replaced, the others deleted
    pub(crate) async fn save_disciplines(&mut self, id: u16) {
        use eq_db_repos::tables::character_disciplines::CharacterDisciplines;
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let cid = c.character_id;
        let (mut rows, mut gone) = (vec![], vec![]);
        let values = c.pp.disciplines.values;
        for (slot, &d) in values.iter().enumerate() {
            if self.spells.is_valid(d) {
                rows.push(CharacterDisciplines {
                    id: cid,
                    slot_id: slot as _,
                    disc_id: d as _,
                });
            } else {
                gone.push(slot.to_string());
            }
        }
        let Ok(mut conn) = self.db.conn().await else {
            return;
        };
        let repo = self.db.repo::<CharacterDisciplines>();
        if !gone.is_empty() {
            crate::db::ok(
                repo.delete_where(
                    &mut conn,
                    &format!("`id` = {cid} AND `slot_id` IN ({})", gone.join(", ")),
                )
                .await,
                "SaveDisciplines",
            );
        }
        if !rows.is_empty() {
            crate::db::ok(repo.replace_many(&mut conn, &rows).await, "SaveDisciplines");
        }
    }

    /// Client::LearnDisciplines
    pub(crate) async fn client_learn_disciplines(
        &mut self,
        t: u16,
        min_level: u8,
        max_level: u8,
    ) -> u16 {
        let mut ids = self.learnable_disciplines(t, min_level, max_level);
        // Spells:EnableSpellGlobals / EnableSpellBuckets
        let cid = self.entity.clients.get(&t).map_or(0, |c| c.character_id);
        let mut allowed = Vec::with_capacity(ids.len());
        for sid in ids {
            if self.spell_learnable(sid, cid).await {
                allowed.push(sid);
            }
        }
        ids = allowed;
        let mut learned = 0u16;
        for sid in ids {
            let Some(c) = self.entity.clients.get(&t) else {
                return 0;
            };
            let mut d = c.pp.disciplines;
            let vals = d.values;
            let Some(slot) = vals.iter().position(|&v| !self.spells.is_valid(v)) else {
                let name = self
                    .spells
                    .get(sid)
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
                if let Some(c) = self.cl(t) {
                    c.message(
                        crate::inventory::chat_color::RED,
                        &format!(
                            "Unable to learn {name} ({sid}) because your Discipline slots are full."
                        ),
                    );
                }
                break;
            };
            d.values[slot] = u32::from(sid);
            if let Some(c) = self.cl(t) {
                c.pp.disciplines = d;
            }
            learned += 1;
        }
        if learned > 0 {
            let m = if learned == 1 {
                "a new discipline".to_string()
            } else {
                format!("{learned} new disciplines")
            };
            self.gm_msg(t, &format!("You have learned {m}!"));
            self.send_discipline_update(t);
            self.save_disciplines(t).await;
        }
        learned
    }

    async fn cmd_traindisc(&mut self, id: u16, sep: &Sep) {
        let target = self.gm_client_target(id);
        if sep.argnum < 1 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #traindisc [Max Level] [Min Level]");
            return;
        }
        let rule_max = self.rules.i("Character:MaxLevel") as u8;
        let mut max_level = to_int(&sep.a(1)) as u8;
        let mut min_level = if sep.is_number(2) {
            to_int(&sep.a(2)) as u8
        } else {
            1
        };
        if !self.entity.clients.get(&id).is_some_and(|c| c.get_gm()) {
            max_level = max_level.min(rule_max);
            min_level = min_level.min(rule_max);
        }
        if max_level < 1 || min_level < 1 {
            self.gm_msg(id, "Level must be greater than or equal to 1.");
            return;
        }
        if min_level > max_level {
            self.gm_msg(
                id,
                "Minimum Level must be less than or equal to Maximum Level.",
            );
            return;
        }
        let n = self
            .client_learn_disciplines(target, min_level, max_level)
            .await;
        if id != target {
            let what = match n {
                0 => "No new disciplines".to_string(),
                1 => "A new discipline".to_string(),
                n => format!("{n} New disciplines"),
            };
            let d = self.target_desc(id, Tgt::Client(target), false);
            self.gm_msg(id, &format!("{what} learned for {d}."));
        }
    }

    async fn cmd_untraindisc(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(
                id,
                "Usage: #untraindisc [Spell ID] - Untrain your or your target's discipline by Spell ID",
            );
            return;
        }
        let target = self.gm_client_target(id);
        let spell_id = to_int(&sep.a(1)).clamp(0, 65535) as u16;
        let Some(name) = self.spells.get(spell_id).map(|s| s.name.clone()) else {
            self.gm_msg(id, &format!("Spell ID {spell_id} could not be found."));
            return;
        };
        let d = self.target_desc(id, Tgt::Client(target), false);
        let slot = self.entity.clients.get(&target).and_then(|c| {
            let v = c.pp.disciplines.values;
            v.iter().position(|&v| v == u32::from(spell_id))
        });
        match slot {
            Some(slot) => {
                self.untrain_disc(target, slot).await;
                self.gm_msg(id, &format!("Untraining {name} ({spell_id}) for {d}."));
            }
            None => self.gm_msg(
                id,
                &format!(
                    "{d} {} not have {name} ({spell_id}) trained.",
                    if id == target { "do" } else { "does" }
                ),
            ),
        }
    }

    /// Client::UntrainDisc(slot, update_client = true, defer_save = false)
    pub(crate) async fn untrain_disc(&mut self, id: u16, slot: usize) {
        use eq_db_repos::tables::character_disciplines::CharacterDisciplines;
        let Some(c) = self.cl(id) else { return };
        let cid = c.character_id;
        let mut d = c.pp.disciplines;
        d.values[slot] = 0;
        c.pp.disciplines = d;
        if let Ok(mut conn) = self.db.conn().await {
            crate::db::ok(
                self.db
                    .repo::<CharacterDisciplines>()
                    .delete_where(&mut conn, &format!("`id` = {cid} AND `slot_id` = {slot}"))
                    .await,
                "DeleteCharacterDiscipline",
            );
        }
        self.send_discipline_update(id);
    }

    async fn cmd_untraindiscs(&mut self, id: u16) {
        let t = self.gm_client_target(id);
        if let Some(c) = self.cl(t) {
            let mut d = c.pp.disciplines;
            d.values = [0; 100];
            c.pp.disciplines = d;
        }
        self.send_discipline_update(t);
        self.save_disciplines(t).await;
        if let Some(c) = self.cl(t) {
            c.message(
                crate::inventory::chat_color::YELLOW,
                "All disciplines removed.",
            );
        }
    }

    /// `Client::SendDisciplineTimers` (the end of the zone-in): every discipline reuse timer that still
    /// runs, so the client greys the disciplines out again. As in the C++ the loop reads
    /// `MAX_DISCIPLINE_TIMERS` (20) timers from `pTimerDisciplineReuseStart` (14), ten more than there
    /// are discipline timers.
    pub(crate) fn send_discipline_timers(&mut self, id: u16) {
        let now = crate::unix_now() as u32;
        let running: Vec<(u32, u32)> = self.entity.clients.get(&id).map_or(vec![], |c| {
            (0..MAX_DISCIPLINE_TIMERS)
                .map(|i| (i, c.ptimers.remaining(DISCIPLINE_REUSE_START + i, now)))
                .filter(|&(_, left)| left > 0)
                .collect()
        });
        for (timer, left) in running {
            self.send_discipline_timer(id, timer, left);
        }
    }

    /// `Client::SendDisciplineTimer` (effects.cpp:1015-1027): `DisciplineTimer_Struct` is `TimerID`, `Duration` and
    /// `Unknown08`, which stays 0
    pub(crate) fn send_discipline_timer(&mut self, id: u16, timer_id: u32, duration: u32) {
        if timer_id >= MAX_DISCIPLINE_TIMERS {
            return;
        }
        if let Some(c) = self.cl(id) {
            let mut p = timer_id.to_le_bytes().to_vec();
            p.extend(duration.to_le_bytes());
            p.extend(0u32.to_le_bytes());
            c.queue(eq_rof2::ops::OP_DisciplineTimer, p);
        }
    }

    fn cmd_resetdisc_timer(&mut self, id: u16, sep: &Sep) {
        // pTimerDisciplineReuseStart..End
        const START: u32 = 14;
        const END: u32 = 24;
        if sep.argnum == 0 {
            self.gm_msg(
                id,
                "Usage: #resetdisc_timer all - Reset all Discipline timers",
            );
            self.gm_msg(
                id,
                "Usage: #resetdisc_timer [Timer ID] - Reset Discipline timer by ID",
            );
            return;
        }
        let t = self.gm_client_target(id);
        let d = self.target_desc(id, Tgt::Client(t), false);
        if sep.a(1).eq_ignore_ascii_case("all") {
            self.gm_msg(id, &format!("Reset all Discipline timers for {d}."));
            for ty in START..=END {
                if let Some(c) = self.cl(t) {
                    c.ptimers.clear(ty);
                }
                self.send_discipline_timer(t, ty - START, 0);
            }
            return;
        }
        if sep.is_number(1) {
            let timer_id = to_int(&sep.a(1)) as u32;
            self.gm_msg(id, &format!("Reset Discipline timer {timer_id} for {d}."));
            if let Some(c) = self.cl(t) {
                c.ptimers.clear(START.wrapping_add(timer_id));
            }
            self.send_discipline_timer(t, timer_id, 0);
        }
    }

    // ---- experience and AA ------------------------------------------------------------------

    async fn cmd_exptoggle(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || sep.argnum > 1 {
            self.gm_msg(
                id,
                "Usage: #exptoggle [Toggle] - Toggle your or your target's experience gain.",
            );
            return;
        }
        let t = self.gm_client_target(id);
        let on = crate::gmcmd::to_bool(&sep.a(1));
        // Client::SetEXPEnabled: the character_data row, then the flag
        if let Some(cid) = self.entity.clients.get(&t).map(|c| c.character_id) {
            let sql = format!(
                "UPDATE `{}` SET `exp_enabled` = {} WHERE `id` = {cid}",
                self.db.t("character_data"),
                u8::from(on)
            );
            if self.db.raw_ok(&sql).await.is_some()
                && let Some(c) = self.cl(t)
            {
                c.exp_enabled = on;
            }
        }
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!(
                "Experience gain for {d} is now {}abled.",
                if on { "en" } else { "dis" }
            ),
        );
    }

    async fn cmd_grantaa(&mut self, id: u16, sep: &Sep) {
        let Some(Tgt::Client(t)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target a player to use this command.");
            return;
        };
        let unlock_level = if sep.is_number(1) {
            to_int(&sep.a(1)) as u8
        } else {
            0
        };
        let skip = sep.is_number(2) && crate::gmcmd::to_bool(&sep.a(2));
        self.grant_all_aa_points(t, unlock_level, skip).await;
        let d = self.target_desc(id, Tgt::Client(t), false);
        let up_to = if unlock_level != 0 {
            format!(" up to level {unlock_level}")
        } else {
            String::new()
        };
        self.gm_msg(
            id,
            &format!(
                "Successfully granted all Alternate Advancements for {d}{up_to}{}.",
                if skip {
                    "except for grant only AAs"
                } else {
                    ""
                }
            ),
        );
    }

    fn cmd_resetaa_timer(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(
                id,
                "Usage: #resetaa_timer all - Reset all Alternate Advancement timers",
            );
            self.gm_msg(
                id,
                "Usage: #resetaa_timer [Timer ID] - Reset Alternate Advancement timer by ID",
            );
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let d = self.target_desc(id, Tgt::Client(t), false);
        if sep.a(1).eq_ignore_ascii_case("all") {
            self.gm_msg(
                id,
                &format!("Reset all Alternate Advancement timers for {d}."),
            );
            self.reset_aa_timers(t);
        } else if sep.is_number(1) {
            let timer_id = to_int(&sep.a(1)) as i32;
            self.gm_msg(
                id,
                &format!("Reset Alternate Advancement timer {timer_id} for {d}."),
            );
            self.reset_aa_timer(t, timer_id);
        }
    }

    // ---- small client commands --------------------------------------------------------------

    fn cmd_clearxtargets(&mut self, id: u16, sep: &Sep) {
        const P_TIMER_CLEAR_X_TARGET: u32 = 50;
        let reuse = self.rules.i("Character:ClearXTargetDelay");
        if sep.argnum > 0 && sep.a(1).eq_ignore_ascii_case("help") {
            self.gm_msg(id, "Usage: #clearxtargets");
            self.gm_msg(
                id,
                "Note: Use this if your Extended Target window is bugged or has lingering targets that are invalid.",
            );
            if reuse != 0 {
                self.gm_msg(
                    id,
                    &format!(
                        "Note: This can only be used every {}.",
                        crate::strings::seconds_to_time(i64::from(reuse))
                    ),
                );
            }
            return;
        }
        let now = crate::unix_now() as u32;
        if reuse != 0 {
            let Some(c) = self.cl(id) else { return };
            let left = c.ptimers.remaining(P_TIMER_CLEAR_X_TARGET, now);
            if !c.ptimers.expired(P_TIMER_CLEAR_X_TARGET, false, now) {
                self.gm_msg(
                    id,
                    &format!(
                        "You must wait {} before using this command again.",
                        crate::strings::seconds_to_time(i64::from(left))
                    ),
                );
                return;
            }
        }
        let held: Vec<(usize, u16)> = self
            .entity
            .clients
            .get(&id)
            .map(|c| {
                c.xt.slots
                    .iter()
                    .enumerate()
                    .take(usize::from(c.xt.max))
                    .filter(|(_, s)| s.id != 0)
                    .map(|(i, s)| (i, s.id))
                    .collect()
            })
            .unwrap_or_default();
        for (i, mob) in held {
            self.client_remove_xtarget(id, mob);
            if let Some(c) = self.cl(id) {
                c.xt.slots[i].id = 0;
                c.xt.slots[i].name.clear();
            }
            self.send_xtarget_slot(id, i);
        }
        self.gm_msg(id, "Extended Target window has been cleared.");
        if reuse != 0
            && let Some(c) = self.cl(id)
        {
            c.ptimers.start(P_TIMER_CLEAR_X_TARGET, reuse as u32, now);
        }
    }

    /// Client::SendBotCommandHelpWindow: the sections of a command's help as table rows
    /// (Client::GetCommandHelpHeader for each heading, Client::SplitCommandHelpText for the
    /// lines), wrapped in a table.
    pub(crate) fn command_help_window(&self, p: &CommandHelp) -> String {
        let max = self.rules.i("Command:MaxHelpLineLength").max(1) as usize;
        let header = |m: &str| format!("<tr><td>{}</td></tr>", help_color("indian_red", m));
        let filler = format!(
            "<tr><td>{}</td></tr>",
            help_color(
                "dark_grey",
                "--------------------------------------------------------------------"
            )
        );
        let br = "<br><br>";
        let mut t = String::new();
        if !p.description.is_empty() {
            t += &header("[Description]");
            t += &split_help_text(&p.description, "light_grey", max, "");
        }
        if !p.notes.is_empty() {
            t += br;
            t += &header("[Notes]");
            t += &split_help_text(&p.notes, "dark_orange", max, "");
        }
        if !p.example_format.is_empty() {
            t += &filler;
            t += &header("[Examples]");
            t += &split_help_text(&p.example_format, "goldenrod", max, "");
        }
        if !p.examples_one.is_empty() {
            t += br;
            t += &split_help_text(&p.examples_one, "goldenrod", max, "slate_blue");
        }
        for e in [&p.examples_two, &p.examples_three] {
            if !e.is_empty() {
                t += &split_help_text(e, "goldenrod", max, "slate_blue");
            }
        }
        if !p.options.is_empty() {
            t += &filler;
            t += &header("[Options]");
            t += &split_help_text(&p.options, "light_grey", max, "");
        }
        if !p.options_one.is_empty() {
            t += br;
            t += &split_help_text(&p.options_one, "slate_blue", max, "");
        }
        for o in [&p.options_two, &p.options_three] {
            if !o.is_empty() {
                t += &split_help_text(o, "slate_blue", max, "");
            }
        }
        if !p.actionables.is_empty() {
            t += &filler;
            t += &header("[Actionables]");
            t += &split_help_text(&p.actionables, "light_grey", max, "");
        }
        if t.is_empty() {
            t
        } else {
            format!("<table>{t}</table>")
        }
    }

    fn cmd_illusion_block(&mut self, id: u16, sep: &Sep) {
        use crate::inventory::chat_color::YELLOW;
        // Chat::Green
        const GREEN: u32 = 2;
        if sep.argnum == 0 || sep.a(1).eq_ignore_ascii_case("help") {
            let cmd = sep.a(0);
            let p = CommandHelp {
                description: vec!["Toggles whether or not you will block the illusion effects of spells cast by players or bots.".into()],
                notes: vec![
                    "- This will still allow other portions of a spell to land on you.".into(),
                    "- Spells cast by NPCs will ignore this setting and land as normal.".into(),
                ],
                example_format: vec![format!("{cmd} [value]")],
                examples_one: vec!["To enable illusion block:".into(), format!("{cmd} 1")],
                examples_two: vec!["To disable illusion block:".into(), format!("{cmd} 0")],
                ..Default::default()
            };
            let text = format!("<table>{}</table>", self.command_help_window(&p));
            self.send_popup(id, &cmd, &text);
            return;
        }
        let Some(c) = self.cl(id) else { return };
        if sep.is_number(1) {
            let v = to_int(&sep.a(1));
            if (0..=1).contains(&v) {
                c.illusion_block = v != 0;
                c.message(
                    GREEN,
                    &format!(
                        "Your Illusion Block has been {}.",
                        if v != 0 { "enabled" } else { "disabled" }
                    ),
                );
            } else {
                c.message(YELLOW, "You must enter 0 for disabled or 1 for enabled.");
            }
        } else if sep.a(1).eq_ignore_ascii_case("current") {
            let m = format!(
                "You're currently {} illusions.",
                if c.illusion_block {
                    "blocking"
                } else {
                    "allowing"
                }
            );
            c.message(GREEN, &m);
        } else {
            let m = format!(
                "Incorrect argument, use {} help for a list of options.",
                sep.a(0)
            );
            c.message(YELLOW, &m);
        }
    }

    fn cmd_petname(&mut self, id: u16, sep: &Sep) {
        let own = self.gm_target(id).and_then(|t| match t {
            Tgt::Npc(n) => self
                .entity
                .npcs
                .get(&n)
                .and_then(|x| x.pet.as_ref())
                .filter(|p| p.owner == id)
                .map(|_| n),
            Tgt::Client(_) => None,
        });
        let Some(pet) = own else {
            self.gm_msg(id, "You must target your pet to use this command.");
            return;
        };
        // sep->arg[1] is never null upstream, so the "restore" branch cannot be reached
        let old = self.mob_clean_name(pet);
        let new = sep.a(1);
        self.quest_temp_name(pet, Some(new.clone()));
        self.gm_msg(id, &format!("Renamed your pet from {old} to {new}."));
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

/// BotCommandHelpParams: the sections of a command's help window.
#[derive(Default)]
pub(crate) struct CommandHelp {
    pub description: Vec<String>,
    pub notes: Vec<String>,
    pub example_format: Vec<String>,
    pub examples_one: Vec<String>,
    pub examples_two: Vec<String>,
    pub examples_three: Vec<String>,
    pub options: Vec<String>,
    pub options_one: Vec<String>,
    pub options_two: Vec<String>,
    pub options_three: Vec<String>,
    pub actionables: Vec<String>,
}

/// DialogueWindow::ColorMessage
pub(crate) fn help_color(name: &str, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    match crate::dialogue_tables::HTML_COLORS
        .iter()
        .find(|(n, _)| *n == name)
    {
        Some((_, hex)) => format!("<c \"{hex}\">{text}</c>"),
        None => text.to_string(),
    }
}

/// Client::SplitCommandHelpText: each line cut at the last space before `max` characters (or
/// at `max` without one), a table row per piece; the first line takes `secondary` when given.
fn split_help_text(msg: &[String], color: &str, max: usize, secondary: &str) -> String {
    let mut out = String::new();
    for (i, line) in msg.iter().enumerate() {
        let b = line.as_bytes();
        let mut pieces: Vec<&[u8]> = vec![];
        let mut x = 0;
        while x < b.len() {
            if b.len() - x > max {
                // the last space within [x, x + max]
                match (x..=(x + max).min(b.len() - 1))
                    .rev()
                    .find(|&y| b[y] == b' ')
                {
                    Some(y) if y > x => {
                        pieces.push(&b[x..y]);
                        x = y + 1;
                    }
                    _ => {
                        pieces.push(&b[x..x + max]);
                        x += max;
                    }
                }
            } else {
                pieces.push(&b[x..]);
                break;
            }
        }
        let c = if !secondary.is_empty() && i == 0 {
            secondary
        } else {
            color
        };
        for p in pieces {
            out += &format!(
                "<tr><td>{}</td></tr>",
                help_color(c, &String::from_utf8_lossy(p))
            );
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {

    /// Client::SplitCommandHelpText: a long line is cut at the last space within the line
    /// length, the first line takes the secondary colour.
    #[test]
    fn help_text_splits_at_spaces() {
        let t =
            super::split_help_text(&["aaa bbb ccc".to_string(), "dd".to_string()], "", 7, "red");
        assert_eq!(
            t,
            "<tr><td><c \"#FF0000\">aaa bbb</c></td></tr><tr><td><c \"#FF0000\">ccc</c></td></tr><tr><td>dd</td></tr>"
        );
    }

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

    /// The zone-in tells the client which discipline reuse timers still run and for how long
    /// (before: only the use of a discipline sent its timer, so after zoning every discipline looked
    /// ready), and a timer id of 10 to 19 is sent like the C++ does.
    #[test]
    fn the_zone_in_sends_the_discipline_timers_that_still_run() {
        use eq_rof2::ops::OP_DisciplineTimer;
        let (mut s, id, _) = gm();
        let now = crate::unix_now() as u32;
        let c = s.cl(id).unwrap();
        c.ptimers.start(super::DISCIPLINE_REUSE_START + 2, 300, now);
        c.ptimers
            .start(super::DISCIPLINE_REUSE_START + 5, 60, now - 100);
        c.outbox.clear();
        s.send_discipline_timers(id);
        let sent: Vec<(u32, u32)> = s
            .cl(id)
            .unwrap()
            .outbox
            .drain(..)
            .filter(|(op, _)| *op == OP_DisciplineTimer)
            .map(|(_, d)| {
                (
                    u32::from_le_bytes(d[0..4].try_into().unwrap()),
                    u32::from_le_bytes(d[4..8].try_into().unwrap()),
                )
            })
            .collect();
        assert_eq!(sent.len(), 1, "the expired timer is not sent: {sent:?}");
        assert_eq!(sent[0].0, 2);
        assert!((298..=300).contains(&sent[0].1), "{sent:?}");
        s.send_discipline_timer(id, 19, 5);
        s.send_discipline_timer(id, 20, 5);
        let out = &s.cl(id).unwrap().outbox;
        assert_eq!(out.len(), 1);
        // DisciplineTimer_Struct: TimerID, Duration, Unknown08
        assert_eq!(
            out[0].1.to_vec(),
            [19u32.to_le_bytes(), 5u32.to_le_bytes(), [0; 4]].concat()
        );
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

    #[tokio::test]
    async fn discipline_commands_usage_and_errors() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#traindisc").await,
            ["Usage: #traindisc [Max Level] [Min Level]"]
        );
        assert_eq!(
            run(&mut s, a, "#traindisc 0").await,
            ["Level must be greater than or equal to 1."]
        );
        assert_eq!(
            run(&mut s, a, "#traindisc 5 10").await,
            ["Minimum Level must be less than or equal to Maximum Level."]
        );
        assert_eq!(
            run(&mut s, a, "#untraindisc 99999").await,
            ["Spell ID 65535 could not be found."]
        );
        // a GM target is trained: the caller is told when it is somebody else
        s.entity.clients.get_mut(&a).unwrap().pp.gm = 1;
        s.entity.clients.get_mut(&b).unwrap().class_ = 1;
        target(&mut s, a, b);
        assert_eq!(
            run(&mut s, a, "#traindisc 60").await,
            ["No new disciplines learned for Other (2)."]
        );
        let mut d = s.entity.clients[&b].pp.disciplines;
        d.values[3] = 7;
        s.entity.clients.get_mut(&b).unwrap().pp.disciplines = d;
        run(&mut s, a, "#untraindiscs").await;
        let v = s.entity.clients[&b].pp.disciplines.values;
        assert!(v.iter().all(|&x| x == 0));
        assert_eq!(said(&mut s, b), ["All disciplines removed."]);
    }

    /// eq.train_discs: the count Client::LearnDisciplines will learn, then the learning. Before,
    /// eq.train_discs did not exist.
    #[tokio::test]
    async fn train_discs_counts_and_learns_the_disciplines() {
        use crate::spell_data::SpellData;
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, _, b) = gm();
        s.entity.clients.get_mut(&b).unwrap().class_ = 1;
        for (id, lvl) in [(500u16, 10u8), (501, 20), (502, 60)] {
            let mut sp = SpellData::from_row(SpellsNew::default(), id);
            sp.formula.classes[0] = lvl;
            sp.formula.endurance_cost = 10;
            s.spells.insert_for_test(sp);
        }
        s.spells.records = 1000;
        let count = |s: &Server, min: f64, max: f64| {
            s.quest_mob_get(b, "LearnDisciplinesCount", [min, max])
        };
        assert_eq!(count(&s, 1.0, 30.0), Some(2.0));
        assert_eq!(count(&s, 15.0, 0.0), Some(2.0));
        s.quest_mob_set_async(b, "LearnDisciplines", [1.0, 30.0, 0.0, 0.0])
            .await;
        let v = s.entity.clients[&b].pp.disciplines.values;
        assert_eq!(&v[..3], &[500, 501, 0]);
        assert_eq!(count(&s, 1.0, 30.0), Some(0.0));
    }

    fn target(s: &mut Server, id: u16, t: u16) {
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(t);
    }

    #[tokio::test]
    async fn exptoggle_resetaa_timer_and_illusion_block() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#exptoggle").await,
            ["Usage: #exptoggle [Toggle] - Toggle your or your target's experience gain."]
        );
        assert_eq!(
            run(&mut s, a, "#exptoggle off").await,
            ["Experience gain for yourself is now disabled."]
        );
        assert_eq!(
            run(&mut s, a, "#resetaa_timer all").await,
            ["Reset all Alternate Advancement timers for yourself."]
        );
        assert_eq!(run(&mut s, a, "#resetaa_timer").await.len(), 2);
        assert_eq!(
            run(&mut s, a, "#grantaa").await,
            ["You must target a player to use this command."]
        );
        // illusion block help: Client::SendBotCommandHelpWindow's popup. Before, six text lines
        s.entity.clients.get_mut(&a).unwrap().outbox.clear();
        s.command_dispatch(a, b"#illusionblock", false).await;
        let popup = s.entity.clients[&a]
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage)
            .map(|(_, d)| String::from_utf8_lossy(d).to_string())
            .expect("a popup");
        assert!(popup.contains("[Description]") && popup.contains("[Examples]"));
        // illusion block: 1 enables, 2 is refused, current reports
        run(&mut s, a, "#illusionblock 1").await;
        assert!(s.entity.clients[&a].illusion_block);
        assert_eq!(
            run(&mut s, a, "#illusionblock 2").await,
            ["You must enter 0 for disabled or 1 for enabled."]
        );
        assert_eq!(
            run(&mut s, a, "#illusionblock current").await,
            ["You're currently blocking illusions."]
        );
        assert_eq!(
            run(&mut s, a, "#petname bob").await,
            ["You must target your pet to use this command."]
        );
    }

    #[tokio::test]
    async fn clearxtargets_help_and_reuse_timer() {
        let (mut s, a, _) = gm();
        let h = run(&mut s, a, "#clearxtargets help").await;
        assert_eq!(h[0], "Usage: #clearxtargets");
        assert_eq!(
            run(&mut s, a, "#clearxtargets").await,
            ["Extended Target window has been cleared."]
        );
        // ClearXTargetDelay is 10 seconds: the second use waits
        let r = run(&mut s, a, "#clearxtargets").await;
        assert!(r[0].starts_with("You must wait "), "{r:?}");
    }
}
