//! More GM commands (zone/gm_commands/*.cpp, upstream 1d9cb5c): #corpse, #roambox, #merchantshop, #makepet.
//! Saylinks are plain text.

use crate::Server;
use crate::gmcmd::{Sep, to_float, to_int};
use crate::gmcmd_cmds::Tgt;
use crate::inventory::chat_color::RED;

const CORPSE_USAGE: [&str; 14] = [
    "Usage: #corpse delete - Delete targeted corpse",
    "Usage: #corpse deletenpccorpses - Deletes all NPC corpses",
    "Usage: #corpse inspectloot - Inspects the loot on a corpse",
    "Usage: #corpse listnpc - Lists all NPC corpses",
    "Usage: #corpse lock - Locks the corpse, only GMs can loot the corpse when it is locked",
    "Usage: #corpse removecash - Removes the cash from a corpse",
    "Usage: #corpse unlock - Unlocks the corpses, allowing non-GMs to loot the corpse",
    "Usage: #corpse charid [Character ID] - Change player corpse's owner",
    "Usage: #corpse deleteplayercorpses - Deletes all player corpses",
    "Usage: #corpse depop [Bury] - Depops single target corpse.",
    "Usage: #corpse depopall [Bury] - Depops all target player's corpses.",
    "Usage: #corpse listplayer - Lists all player corpses",
    "Usage: #corpse moveallgraveyard - Moves all player corpses to the current zone's graveyard or non-instance",
    "Note: Set bury to 0 to skip burying the corpses.",
];

impl Server {
    pub(crate) async fn run_command_rest4(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_corpse" => self.cmd_corpse(id, sep).await,
            "command_roambox" => self.cmd_roambox(id, sep).await,
            "command_merchantshop" => self.cmd_merchantshop(id, sep),
            "command_makepet" => self.cmd_makepet(id, sep).await,
            "command_ai" => self.cmd_ai(id, sep).await,
            _ => return false,
        }
        true
    }

    /// The target as a corpse entity id
    fn corpse_target(&self, id: u16) -> Option<u16> {
        let t = self.entity.clients.get(&id)?.combat.target?;
        self.entity.corpses.contains_key(&t).then_some(t)
    }

    fn corpse_desc(&self, id: u16, corpse: u16) -> String {
        let name = self
            .entity
            .corpses
            .get(&corpse)
            .map(|c| String::from_utf8_lossy(&crate::pod::cstr(&c.spawn.spawn.name)).into_owned())
            .unwrap_or_default();
        let _ = id;
        format!("{name} ({corpse})")
    }

    fn corpse_kind(&self, corpse: u16) -> &'static str {
        if self
            .entity
            .corpses
            .get(&corpse)
            .is_some_and(|c| c.is_player())
        {
            "player"
        } else {
            "NPC"
        }
    }

    async fn cmd_corpse(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            for m in CORPSE_USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        let sub = sep.a(1).to_lowercase();
        let known = [
            "charid",
            "delete",
            "deletenpccorpses",
            "deleteplayercorpses",
            "depop",
            "depopall",
            "inspectloot",
            "listnpc",
            "listplayer",
            "lock",
            "moveallgraveyard",
            "removecash",
            "resetlooter",
            "unlock",
        ];
        if !known.contains(&sub.as_str()) {
            for m in CORPSE_USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        let need_corpse = "You must target a corpse to use this command.";
        match sub.as_str() {
            "deleteplayercorpses" => {
                let ids: Vec<u16> = self
                    .entity
                    .corpses
                    .iter()
                    .filter(|(_, c)| c.is_player())
                    .map(|(&i, _)| i)
                    .collect();
                let n = ids.len();
                for i in ids {
                    self.delete_player_corpse(i).await;
                }
                let m = if n > 0 {
                    format!(
                        "{n} Player corpse{} deleted.",
                        if n != 1 { "s" } else { "" }
                    )
                } else {
                    "There are no player corpses to delete.".to_string()
                };
                self.gm_msg(id, &m);
            }
            "deletenpccorpses" => {
                let mut n = 0;
                for c in self.entity.corpses.values_mut().filter(|c| !c.is_player()) {
                    c.loot.depop = true;
                    n += 1;
                }
                let m = if n > 0 {
                    format!("{n} NPC corpse{} deleted.", if n != 1 { "s" } else { "" })
                } else {
                    "There are no NPC corpses to delete.".to_string()
                };
                self.gm_msg(id, &m);
            }
            "delete" => {
                let Some(t) = self.corpse_target(id) else {
                    self.gm_msg(id, need_corpse);
                    return;
                };
                let (k, d) = (self.corpse_kind(t), self.corpse_desc(id, t));
                self.gm_msg(id, &format!("Deleting {k} corpse {d}."));
                self.delete_player_corpse(t).await;
            }
            "listnpc" | "listplayer" => {
                let player = sub == "listplayer";
                let lines: Vec<String> = self
                    .entity
                    .corpses
                    .iter()
                    .filter(|(_, c)| c.is_player() == player)
                    .enumerate()
                    .map(|(n, (&i, _))| {
                        format!("Corpse {} | Name: {}", n + 1, self.corpse_desc(id, i))
                    })
                    .collect();
                let n = lines.len();
                for l in lines {
                    self.gm_msg(id, &l);
                }
                if n > 0 {
                    self.gm_msg(
                        id,
                        &format!(
                            "{n} {} corpses listed.",
                            if player { "Player" } else { "NPC" }
                        ),
                    );
                }
            }
            "charid" => {
                let Some(t) = self
                    .corpse_target(id)
                    .filter(|t| self.corpse_kind(*t) == "player")
                else {
                    self.gm_msg(id, "You must target a player corpse to use this command.");
                    return;
                };
                if !sep.is_number(2) {
                    self.gm_msg(
                        id,
                        "Usage: #corpse charid [Character ID] - Change player corpse's owner",
                    );
                    return;
                }
                let new_id = to_int(&sep.a(2)) as u32;
                let name = self.char_name_by_id(new_id).await;
                if let Some(p) = self
                    .entity
                    .corpses
                    .get_mut(&t)
                    .and_then(|c| c.player.as_mut())
                {
                    p.character_id = new_id;
                    p.changed = true;
                }
                let d = self.corpse_desc(id, t);
                self.gm_msg(
                    id,
                    &format!("Setting the owner to {name} ({new_id}) for the player corpse {d}."),
                );
            }
            "resetlooter" | "removecash" | "lock" | "unlock" => {
                let Some(t) = self.corpse_target(id) else {
                    self.gm_msg(id, need_corpse);
                    return;
                };
                let (k, d) = (self.corpse_kind(t), self.corpse_desc(id, t));
                let Some(c) = self.entity.corpses.get_mut(&t) else {
                    return;
                };
                let text = match sub.as_str() {
                    "resetlooter" => {
                        c.loot.being_looted_by = None;
                        format!("Reset looter for {k} corpse {d}.")
                    }
                    "removecash" => {
                        c.loot.coin = Default::default();
                        if let Some(p) = c.player.as_mut() {
                            p.changed = true;
                        }
                        format!("Removed cash from {k} corpse {d}.")
                    }
                    "lock" => {
                        if let Some(p) = c.player.as_mut() {
                            p.locked = true;
                        }
                        format!("Locking {k} corpse {d}.")
                    }
                    _ => {
                        if let Some(p) = c.player.as_mut() {
                            p.locked = false;
                        }
                        format!("Unlocking {k} corpse {d}.")
                    }
                };
                self.gm_msg(id, &text);
            }
            "depop" => {
                let Some(t) = self
                    .corpse_target(id)
                    .filter(|t| self.corpse_kind(*t) == "player")
                else {
                    self.gm_msg(id, "You must target a player corpse to use this command.");
                    return;
                };
                let bury = sep.is_number(2) && crate::gmcmd::to_bool(&sep.a(2));
                let d = self.corpse_desc(id, t);
                self.gm_msg(id, &format!("Depopping player corpse {d}."));
                if !self.depop_player_corpse_cmd(t, bury).await {
                    self.gm_msg(id, "The corpse could not be buried.");
                }
            }
            "depopall" => {
                let Some(Tgt::Client(t)) = self.gm_target(id) else {
                    self.gm_msg(id, "You must target a player to use this command.");
                    return;
                };
                let bury = sep.is_number(2) && crate::gmcmd::to_bool(&sep.a(2));
                let d = self.target_desc(id, Tgt::Client(t), false);
                self.gm_msg(id, &format!("Depopping all player corpses for {d}."));
                if !self.client_depop_all_corpses(t, bury).await {
                    self.gm_msg(id, "The corpses could not be buried.");
                }
            }
            "inspectloot" => {
                let Some(t) = self.corpse_target(id) else {
                    self.gm_msg(id, need_corpse);
                    return;
                };
                self.query_loot_corpse(id, t);
            }
            "moveallgraveyard" => self.corpse_move_all_graveyard(id, sep).await,
            _ => self.gm_msg(
                id,
                &format!("The sub command #corpse {sub} is not ported yet."),
            ),
        }
    }

    /// Corpse::DepopPlayerCorpse, then Corpse::Bury (the row is buried: `is_buried` is set)
    /// Client::DepopAllCorpses (world tells the other zones, ServerDepopAllPlayersCorpses_Struct,
    /// and the corpses here go), then with `bury` Client::BuryPlayerCorpses
    /// (ZoneDatabase::BuryAllCharacterCorpses: every corpse of the character, in any zone).
    /// False where the bury failed: the corpses here then stay.
    pub(crate) async fn client_depop_all_corpses(&mut self, client: u16, bury: bool) -> bool {
        let cid = self
            .entity
            .clients
            .get(&client)
            .map_or(0, |c| c.character_id);
        let (zone, inst) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id as u16));
        let mut b = cid.to_le_bytes().to_vec();
        b.extend(zone.to_le_bytes());
        b.extend(inst.to_le_bytes());
        b.extend([0u8; 2]);
        self.world
            .send(crate::servertalk::OP_DEPOP_ALL_PLAYERS_CORPSES, &b);
        // before the corpses go: one gone with its row unburied would lose what it had not saved
        if bury {
            let sql = format!(
                "UPDATE `{}` SET `is_buried` = 1 WHERE `charid` = {cid}",
                self.db.t("character_corpses")
            );
            if !self.db.wrote(&sql).await {
                return false;
            }
        }
        for c in self.entity.corpses.values_mut() {
            if let Some(p) = c.player.as_mut()
                && p.character_id == cid
            {
                if bury {
                    // buried above: the depop must not save it back unburied
                    p.db_id = 0;
                }
                c.loot.depop = true;
            }
        }
        true
    }

    /// False where the bury failed: the corpse then stays.
    pub(crate) async fn depop_player_corpse_cmd(&mut self, corpse: u16, bury: bool) -> bool {
        let db_id = self
            .entity
            .corpses
            .get(&corpse)
            .and_then(|c| c.player.as_ref())
            .map_or(0, |p| p.db_id);
        if bury && db_id != 0 {
            let sql = format!(
                "UPDATE `{}` SET `is_buried` = 1 WHERE `id` = {db_id}",
                self.db.t("character_corpses")
            );
            if !self.db.wrote(&sql).await {
                return false;
            }
            if let Some(p) = self
                .entity
                .corpses
                .get_mut(&corpse)
                .and_then(|c| c.player.as_mut())
            {
                p.db_id = 0;
            }
        }
        if let Some(c) = self.entity.corpses.get_mut(&corpse) {
            c.loot.depop = true;
        }
        true
    }

    /// Database::GetCharNameByID
    pub(crate) async fn char_name_by_id(&self, cid: u32) -> String {
        let sql = format!(
            "SELECT `name` FROM `{}` WHERE id = {cid}",
            self.db.t("character_data")
        );
        self.db
            .raw(&sql)
            .await
            .first()
            .and_then(|r| r[0].as_deref())
            .map(|v| String::from_utf8_lossy(v).into_owned())
            .unwrap_or_default()
    }

    async fn cmd_roambox(&mut self, id: u16, sep: &Sep) {
        let Some(Tgt::Npc(n)) = self.gm_target(id) else {
            self.gm_msg(id, "You need a valid NPC target for this command");
            return;
        };
        const USAGE: [&str; 2] = [
            "#roambox remove - Remove a roambox from an NPC",
            "#roambox set [Box Size] [Delay] - Set a roambox for an NPC",
        ];
        if sep.argnum == 0 {
            for m in USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        let (group, pos) = self
            .entity
            .npcs
            .get(&n)
            .map_or((0, [0.0; 4]), |x| (x.spawn_group_id, x.position));
        if group == 0 {
            if let Some(c) = self.cl(id) {
                c.message(RED, "NPC needs a valid SpawnGroup!");
            }
            return;
        }
        let sg = self.db.t("spawngroup");
        let remove = sep.a(1).eq_ignore_ascii_case("remove");
        let set = sep.a(1).eq_ignore_ascii_case("set");
        if !remove && !set {
            for m in USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        if remove {
            if !self.gm_write(id, &format!(
                    "UPDATE {sg} SET dist = 0, min_x = 0, max_x = 0, min_y = 0, max_y = 0, delay = 0 WHERE id = {group}"
                )).await {
                return;
            }
            let name = self.mob_clean_name(n);
            self.gm_msg(
                id,
                &format!("Roambox has been removed from {name} ({n}) on spawn group ID {group}."),
            );
            return;
        }
        let mut box_size = 0.0f32;
        let mut delay = 15000;
        if sep.argnum >= 2 {
            box_size = to_float(&sep.a(2));
            if sep.argnum == 3 {
                delay = to_int(&sep.a(3)) as i32;
            }
        }
        if box_size == 0.0 {
            self.gm_msg(id, "Box size must be greater than 0.");
            return;
        }
        let h = box_size / 2.0;
        // `{:2f}` upstream is a width of 2 with the default precision of 6
        let sql = format!(
            "UPDATE {sg} SET dist = {h:.6}, min_x = {:.6}, max_x = {:.2}, min_y = {:.6}, max_y = {:.6}, delay = {delay} WHERE id = {group}",
            pos[0] - h,
            pos[0] + h,
            pos[1] - h,
            pos[1] + h
        );
        let d = self.target_desc(id, Tgt::Npc(n), false);
        if self.db.raw_ok(&sql).await.is_none() {
            self.gm_msg(id, &format!("Failed to set roambox for {d}."));
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "Roambox set to box size of {box_size} for {d} on spawn group ID {group} with a delay of {} ({delay}).",
                crate::worldserver::milliseconds_to_time(delay.max(0) as u32)
            ),
        );
    }

    fn cmd_merchantshop(&mut self, id: u16, sep: &Sep) {
        let m = match self.gm_target(id) {
            Some(Tgt::Npc(n))
                if self
                    .entity
                    .npcs
                    .get(&n)
                    .is_some_and(|x| matches!(x.mob.class_, 41 | 59 | 61 | 67 | 68 | 70)) =>
            {
                n
            }
            _ => {
                self.gm_msg(id, "You must target a merchant.");
                return;
            }
        };
        let usage = |s: &mut Self| {
            s.gm_msg(
                id,
                "#merchantshop close - Close your targeted merchant's shop",
            );
            s.gm_msg(
                id,
                "#merchantshop open - Open your targeted merchant's shop",
            );
        };
        if sep.argnum == 0 {
            usage(self);
            return;
        }
        let close = sep.a(1).eq_ignore_ascii_case("close");
        let open = sep.a(1).eq_ignore_ascii_case("open");
        if !close && !open {
            usage(self);
            return;
        }
        if let Some(n) = self.entity.npcs.get_mut(&m) {
            n.merchant_open = open;
        }
        let d = self.target_desc(id, Tgt::Npc(m), false);
        self.gm_msg(
            id,
            &format!("{} shop for {d}.", if close { "Closed" } else { "Opened" }),
        );
    }

    /// #ai guard and #ai roambox; consider, faction and spells are in gmcmd_rest30.rs
    async fn cmd_ai(&mut self, id: u16, sep: &Sep) {
        const USAGE: [&str; 6] = [
            "Usage: #ai consider [Mob Name] - Show how an NPC considers to a mob",
            "Usage: #ai faction [Faction ID] - Set an NPC's Faction ID",
            "Usage: #ai guard - Save an NPC's guard spot to their current location",
            "Usage: #ai roambox [Distance] [Min X] [Max X] [Min Y] [Max Y] [Delay] [Minimum Delay] - Set an NPC's roambox using X and Y coordinates",
            "Usage: #ai roambox [Distance] [Roam Distance] [Delay] [Minimum Delay] - Set an NPC's roambox using roam distance",
            "Usage: #ai spells [Spell List ID] - Set an NPC's Spell List ID",
        ];
        let arguments = sep.argnum;
        if arguments == 0 {
            for m in USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        let Some(Tgt::Npc(n)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let sub = sep.a(1).to_lowercase();
        if !["consider", "faction", "guard", "roambox", "spells"].contains(&sub.as_str()) {
            for m in USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        let d = self.target_desc(id, Tgt::Npc(n), false);
        match sub.as_str() {
            "guard" => {
                let p = self.gm_position(Tgt::Npc(n));
                if let Some(x) = self.entity.npcs.get_mut(&n) {
                    x.save_guard_spot(p);
                }
                self.gm_msg(
                    id,
                    &format!(
                        "{d} now has a guard spot of {:.2}, {:.2}, {:.2} with a heading of {:.2}.",
                        p[0], p[1], p[2], p[3]
                    ),
                );
            }
            "consider" => self.ai_consider(id, n, sep),
            "faction" => self.ai_faction(id, n, sep),
            "spells" => self.ai_spells(id, n, sep).await,
            "roambox" => {
                let fnum = |i: usize| to_float(&sep.a(i));
                let ms = |ms: u32| crate::worldserver::milliseconds_to_time(ms);
                if (6..=8).contains(&arguments) && (2..=6).all(|i| sep.is_number(i)) {
                    let (distance, min_x, max_x, min_y, max_y) =
                        (fnum(2), fnum(3), fnum(4), fnum(5), fnum(6));
                    let delay = if sep.is_number(7) {
                        to_int(&sep.a(7)) as u32
                    } else {
                        2500
                    };
                    let min_delay = if sep.is_number(8) {
                        to_int(&sep.a(8)) as u32
                    } else {
                        2500
                    };
                    self.set_npc_roambox(n, distance, max_x, min_x, max_y, min_y, delay, min_delay);
                    let dl = if delay != 0 {
                        format!("a delay of {} ({delay})", ms(delay))
                    } else {
                        "no delay".to_string()
                    };
                    let mdl = if min_delay != 0 {
                        format!("a minimum delay of {} ({min_delay})", ms(min_delay))
                    } else {
                        "no minimum delay".to_string()
                    };
                    self.gm_msg(
                        id,
                        &format!(
                            "{d} now has a roambox from {min_x}, {min_y} to {max_x}, {max_y} with {dl} and {mdl} and a distance of {distance}."
                        ),
                    );
                } else if (3..=4).contains(&arguments) && sep.is_number(2) && sep.is_number(3) {
                    let (max_distance, var) = (fnum(2), fnum(3));
                    let delay = if sep.is_number(4) {
                        to_int(&sep.a(4)) as u32
                    } else {
                        2500
                    };
                    let min_delay = if sep.is_number(5) {
                        to_int(&sep.a(5)) as u32
                    } else {
                        2500
                    };
                    let p = self.gm_position(Tgt::Npc(n));
                    self.set_npc_roambox(
                        n,
                        max_distance,
                        p[0] + var,
                        p[0] - var,
                        p[1] + var,
                        p[1] - var,
                        delay,
                        min_delay,
                    );
                    // upstream prints the delay and the minimum delay in swapped forms, as here
                    let dl = if delay != 0 {
                        format!("a delay of {delay} ({})", ms(delay))
                    } else {
                        "no delay".to_string()
                    };
                    let mdl = if min_delay != 0 {
                        format!("a minimum delay of {min_delay} ({})", ms(delay))
                    } else {
                        "no minimum delay".to_string()
                    };
                    self.gm_msg(
                        id,
                        &format!(
                            "{d} now has a roambox with a max distance of {max_distance} and a roam distance variance of {var} with {dl} and {mdl}."
                        ),
                    );
                } else {
                    self.gm_msg(id, USAGE[3]);
                    self.gm_msg(id, USAGE[4]);
                }
            }
            _ => {}
        }
    }

    /// NPC::AI_SetRoambox (the same as the quest API's)
    #[allow(clippy::too_many_arguments)]
    fn set_npc_roambox(
        &mut self,
        n: u16,
        distance: f32,
        max_x: f32,
        min_x: f32,
        max_y: f32,
        min_y: f32,
        delay: u32,
        min_delay: u32,
    ) {
        if let Some(x) = self.entity.npcs.get_mut(&n) {
            let r = &mut x.roambox;
            r.distance = distance;
            r.max_x = max_x;
            r.min_x = min_x;
            r.max_y = max_y;
            r.min_y = min_y;
            r.dest_x = max_x + 1.0;
            r.delay = delay as _;
            r.min_delay = min_delay as _;
        }
    }

    async fn cmd_makepet(&mut self, id: u16, sep: &Sep) {
        let name = sep.a(1);
        if sep.argnum == 0 || name.is_empty() {
            self.gm_msg(id, "Usage: #makepet [Pet Name]");
            return;
        }
        self.make_powered_pet(id, 0, &name, -1, None, 0.0).await;
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn corpse_roambox_merchantshop_and_makepet_answers() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#corpse").await.len(), 14);
        assert_eq!(run(&mut s, a, "#corpse nonsense").await.len(), 14);
        assert_eq!(
            run(&mut s, a, "#corpse deletenpccorpses").await,
            ["There are no NPC corpses to delete."]
        );
        assert_eq!(
            run(&mut s, a, "#corpse deleteplayercorpses").await,
            ["There are no player corpses to delete."]
        );
        assert_eq!(
            run(&mut s, a, "#corpse delete").await,
            ["You must target a corpse to use this command."]
        );
        assert_eq!(
            run(&mut s, a, "#corpse depopall").await,
            ["You must target a player to use this command."]
        );
        // Client::DepopAllCorpses: world is told, the corpses here go. Before, other zones
        // kept their copies
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        let other = s.entity.clients.keys().copied().find(|&i| i != a).unwrap();
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(other);
        assert_eq!(run(&mut s, a, "#corpse depopall").await.len(), 1);
        let ops: Vec<u16> = std::iter::from_fn(|| rx.try_recv().ok())
            .map(|f| u16::from_le_bytes([f[9], f[10]]))
            .collect();
        assert!(ops.contains(&crate::servertalk::OP_DEPOP_ALL_PLAYERS_CORPSES));
        s.entity.clients.get_mut(&a).unwrap().combat.target = None;
        assert_eq!(
            run(&mut s, a, "#roambox").await,
            ["You need a valid NPC target for this command"]
        );
        assert_eq!(
            run(&mut s, a, "#merchantshop").await,
            ["You must target a merchant."]
        );
        assert_eq!(
            run(&mut s, a, "#makepet").await,
            ["Usage: #makepet [Pet Name]"]
        );
    }
}
