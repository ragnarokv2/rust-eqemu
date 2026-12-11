//! GM commands main's files do not have (zone/gm_commands/*.cpp) - upstream 1d9cb5c. On the dispatcher
//! of gmcmd_cmds.rs, which tries `run_command_gap_b` for a command no other handler knows; each command
//! keeps the upstream usage text and answers.
//!
//! Ported here: fleeinfo, zsave, delacct, suspendmulti, raidloot, npccast, dbspawn2, mysql.

use eq_db_repos::escape;
use eq_db_repos::tables::account::Account;

use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;

/// Chat::Default, Chat::Green, Chat::Red
const CHAT_DEFAULT: u32 = 1;
const CHAT_GREEN: u32 = 2;
const CHAT_RED: u32 = 13;

/// Strings::ToUnsignedInt for a uint32 argument
fn to_u32(s: &str) -> u32 {
    to_int(s) as u32
}

impl Server {
    /// The commands of this file. False = not one of them.
    pub(crate) async fn run_command_gap_b(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_fleeinfo" => self.cmd_fleeinfo(id),
            "command_zsave" => self.cmd_zsave(id).await,
            "command_delacct" => self.cmd_delacct(id, sep).await,
            "command_suspendmulti" => self.cmd_suspendmulti(id, sep).await,
            "command_raidloot" => self.cmd_raidloot(id, sep),
            "command_npccast" => self.cmd_npccast(id, sep).await,
            "command_dbspawn2" => self.cmd_dbspawn2(id, sep).await,
            "command_mysql" => self.cmd_mysql(id, sep).await,
            _ => return false,
        }
        true
    }

    /// Client::Message in a colour other than white
    fn gap_b_msg(&mut self, id: u16, typ: u32, m: &str) {
        if let Some(c) = self.cl(id) {
            c.message(typ, m);
        }
    }

    /// command_fleeinfo (gm_commands/fleeinfo.cpp) and Mob::FleeInfo (fearpath.cpp): whether the targeted
    /// NPC would flee from the caller, and why.
    fn cmd_fleeinfo(&mut self, id: u16) {
        let Some(Tgt::Npc(nid)) = self.gm_npc_target(id) else {
            self.gap_b_msg(id, CHAT_RED, "Please target a NPC to use this command on.");
            return;
        };
        let Some((other_ratio, level)) = self.entity.clients.get(&id).map(|c| {
            let ratio = if c.max_hp == 0 {
                0.0
            } else {
                c.combat_hp() as f32 / c.max_hp as f32 * 100.0
            };
            (ratio, c.level)
        }) else {
            return;
        };
        let allies = self.flee_ally_count(nid);
        let Some(n) = self.entity.npcs.get(&nid) else {
            return;
        };
        let name = eq_db_repos::latin1_decode(&n.name);
        let if_not_alone = self.rules.b("Combat:FleeIfNotAlone");
        // (will not flee, the reason)
        let (wont, why) = if n.ai.flee_mode && n.ai.currently_fleeing {
            (true, "NPC is already fleeing!")
        } else if n.ai.ability(crate::ai::spec::FLEEING_IMMUNITY) != 0 {
            (true, "NPC is immune to fleeing.")
        } else if other_ratio < 20.0 {
            (true, "Player has low health.")
        } else if n.ai.ability(crate::ai::spec::ALWAYS_FLEE) != 0 {
            (false, "NPC has ALWAYS_FLEE set.")
        } else if if_not_alone || allies == 0 {
            (
                false,
                "NPC has no allies nearby or the rule to flee when not alone is enabled.",
            )
        } else {
            (true, "NPC likely has allies nearby.")
        };
        // GetFleeRatio(client): the client stands in for the top of the hate list
        let ratio = crate::ai::flee_ratio(
            n.ai.flee_percent(),
            &crate::ai::FleeRules::from(&self.rules),
            self.rules
                .f()
                .level_con(&self.rules.formula, level, n.level),
            n.level,
        );
        if wont {
            self.gap_b_msg(id, CHAT_RED, &format!("{name} will not flee because {why}"));
        } else {
            self.gap_b_msg(
                id,
                CHAT_GREEN,
                &format!("{name} will flee at {ratio} percent because {why}"),
            );
        }
        self.gap_b_msg(id, CHAT_DEFAULT, &format!("NPC ally count {allies}"));
    }

    /// command_zsave (gm_commands/zsave.cpp), Zone::SaveZoneCFG and ZoneDatabase::SaveZoneCFG: the zone
    /// header (clip planes, the first fog, sky, type, experience multiplier, safe point) is written to
    /// the `zone` row of this zone and version. As upstream, a row that already holds these values counts
    /// as a failure (no row changed).
    async fn cmd_zsave(&mut self, id: u16) {
        use eq_db_repos::tables::zone::Zone as ZoneRow;
        let saved = match self.zone.as_ref() {
            Some(z) => {
                let (zone_id, version, n) = (z.zone_id, z.instance_version, z.newzone_data);
                let r: crate::db::R<bool> = async {
                    let mut c = self.db.conn().await?;
                    let repo = self.db.repo::<ZoneRow>();
                    let l = repo
                        .get_where(
                            &mut c,
                            &format!("`zoneidnumber` = {zone_id} AND `version` = {version}"),
                        )
                        .await?;
                    let Some(mut e) = l.into_iter().next() else {
                        return Ok(false);
                    };
                    e.underworld = n.underworld;
                    e.minclip = n.minclip;
                    e.maxclip = n.maxclip;
                    e.fog_minclip = { n.fog_minclip }[0];
                    e.fog_maxclip = { n.fog_maxclip }[0];
                    e.fog_blue = n.fog_blue[0];
                    e.fog_red = n.fog_red[0];
                    e.fog_green = n.fog_green[0];
                    e.sky = n.sky;
                    e.ztype = n.ztype;
                    e.zone_exp_multiplier = n.zone_exp_multiplier;
                    e.safe_x = n.safe_x;
                    e.safe_y = n.safe_y;
                    e.safe_z = n.safe_z;
                    e.safe_heading = n.safe_heading;
                    Ok(repo.update_one(&mut c, &e).await? > 0)
                }
                .await;
                crate::db::ok(r, "SaveZoneCFG")
            }
            None => false,
        };
        self.gm_msg(
            id,
            &format!(
                "Zone header {}.",
                if saved {
                    "saved successfully"
                } else {
                    "failed to save"
                }
            ),
        );
    }
}

// ---- accounts ---------------------------------------------------------------------------

impl Server {
    /// AccountRepository::FindOne (a row with id 0 when there is none or the query fails)
    pub(crate) async fn gap_b_account(&self, account_id: u32) -> Account {
        let r: crate::db::R<Account> = async {
            let mut c = self.db.conn().await?;
            self.db
                .repo::<Account>()
                .find_one(&mut c, account_id as i32)
                .await
        }
        .await;
        crate::db::ok(r, "AccountRepository::FindOne")
    }

    /// AccountRepository::UpdateOne: the rows changed (0 when the query fails)
    pub(crate) async fn gap_b_update_account(&self, a: &Account) -> u64 {
        let r: crate::db::R<u64> = async {
            let mut c = self.db.conn().await?;
            self.db.repo::<Account>().update_one(&mut c, a).await
        }
        .await;
        crate::db::ok(r, "AccountRepository::UpdateOne")
    }

    /// ServerOP_KickPlayer to the world, from the caller
    fn gap_b_send_kick(&mut self, id: u16, name: &str, account_id: u32) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let p = kick_player_packet(&c.name, c.admin, name, account_id);
        self.world.send(crate::servertalk::OP_KICK_PLAYER, &p);
    }

    /// command_delacct (gm_commands/delacct.cpp): the `account` row is deleted, by id or by name. The
    /// name is escaped here (upstream puts it into the query as typed).
    async fn cmd_delacct(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(id, "Format: #delacct [Account ID|Account Name]");
            return;
        }
        let (account_id, account_name);
        if sep.is_number(1) {
            account_id = to_u32(&sep.a(1));
            let a = self.gap_b_account(account_id).await;
            if a.id == 0 {
                self.gm_msg(
                    id,
                    &format!("Account ID {account_id} does not exist or is invalid."),
                );
                return;
            }
            account_name = a.name;
        } else {
            account_name = sep.a(1);
            let r: crate::db::R<Vec<Account>> = async {
                let mut c = self.db.conn().await?;
                self.db
                    .repo::<Account>()
                    .get_where(&mut c, &format!("`name` = '{}'", escape(&account_name)))
                    .await
            }
            .await;
            let l = crate::db::ok(r, "AccountRepository::GetWhere");
            match l.first() {
                Some(a) if a.id != 0 => account_id = a.id as u32,
                _ => {
                    self.gm_msg(
                        id,
                        &format!("Account {account_name} does not exist or is invalid."),
                    );
                    return;
                }
            }
        }
        let r: crate::db::R<u64> = async {
            let mut c = self.db.conn().await?;
            self.db
                .repo::<Account>()
                .delete_one(&mut c, account_id as i32)
                .await
        }
        .await;
        let deleted = crate::db::ok(r, "AccountRepository::DeleteOne") > 0;
        self.gm_msg(
            id,
            &if deleted {
                format!("Successfully deleted account {account_name} ({account_id}).")
            } else {
                format!("Failed to delete account {account_name} ({account_id}).")
            },
        );
    }

    /// command_suspendmulti (gm_commands/suspendmulti.cpp): the accounts whose `charname` is one of the
    /// names (split on '|') are suspended and kicked. Kept from upstream: 0 days still writes status -1
    /// with an end time of now while the answer says the suspension is lifted, the answer for a
    /// suspension ends in two full stops, and the loop ends at the first account that is kicked in this
    /// zone or that could not be written. The names are escaped here (upstream does not).
    async fn cmd_suspendmulti(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(
                id,
                "Usage: #suspendmulti [Character Name|Character Name Two|etc] [Days] [Reason]",
            );
            self.gm_msg(id, "Note: Specify 0 days to lift a suspension");
            return;
        }
        let names: Vec<String> = sep
            .a(1)
            .split('|')
            .map(|n| format!("'{}'", escape(&n.to_lowercase())))
            .collect();
        let days = to_u32(&sep.a(2));
        let reason = sep.plus(3);
        let r: crate::db::R<Vec<Account>> = async {
            let mut c = self.db.conn().await?;
            self.db
                .repo::<Account>()
                .get_where(
                    &mut c,
                    &format!("LOWER(charname) IN ({})", names.join(", ")),
                )
                .await
        }
        .await;
        let l = crate::db::ok(r, "AccountRepository::GetWhere");
        if l.is_empty() {
            self.gm_msg(id, "No characters found.");
            return;
        }
        for mut a in l {
            a.status = -1;
            a.suspendeduntil = eq_db_repos::now() + i64::from(days.wrapping_mul(86400));
            a.suspend_reason = reason.clone();
            if self.gap_b_update_account(&a).await == 0 {
                self.gm_msg(
                    id,
                    &format!("Failed to suspend Account {} ({}).", a.name, a.id),
                );
                return;
            }
            let what = if days != 0 {
                format!(
                    "has been temporarily suspended for {days} day{}.",
                    if days != 1 { "s" } else { "" }
                )
            } else {
                "is no longer suspended".to_string()
            };
            self.gm_msg(id, &format!("Account {} ({}) {what}.", a.name, a.id));
            if let Some(t) = self.entity.by_account_id(a.id as u32) {
                if let Some(c) = self.cl(t) {
                    c.world_kick();
                }
                return;
            }
            self.gap_b_send_kick(id, "", a.id as u32);
        }
    }
}

/// strn0cpy into a fixed char field of a world packet (the last byte stays 0)
fn put_name(p: &mut [u8], at: usize, len: usize, s: &[u8]) {
    let n = s.len().min(len - 1);
    p[at..at + n].copy_from_slice(&s[..n]);
}

/// ServerKickPlayer_Struct { adminname[64], adminrank i16, name[64], account_id u32 }
fn kick_player_packet(admin: &[u8], rank: i16, name: &str, account_id: u32) -> Vec<u8> {
    let mut p = vec![0u8; 134];
    put_name(&mut p, 0, 64, admin);
    p[64..66].copy_from_slice(&rank.to_le_bytes());
    put_name(&mut p, 66, 64, &eq_db_repos::latin1_encode(name));
    p[130..134].copy_from_slice(&account_id.to_le_bytes());
    p
}

// ---- raids and NPCs ---------------------------------------------------------------------

impl Server {
    /// command_raidloot (gm_commands/raidloot.cpp). As upstream the command only answers: it names the
    /// loot type the raid leader asked for and does not change the raid.
    fn cmd_raidloot(&mut self, id: u16, sep: &Sep) {
        let usage = "Usage: #raidloot [All|GroupLeader|RaidLeader|Selected]";
        if sep.argnum == 0 {
            self.gm_msg(id, usage);
            return;
        }
        let Some(raid) = self
            .raid_of_client(id)
            .and_then(|r| self.raids.raids.get(&r))
        else {
            self.gm_msg(id, "You must be in a Raid to use this command.");
            return;
        };
        if raid.leader != self.gm_name(Tgt::Client(id)) {
            self.gm_msg(id, "You must be the Raid Leader to use this command.");
            return;
        }
        let arg = sep.a(1).to_lowercase();
        // RaidLootTypes: RaidLeader 1, GroupLeader 2, Selected 3, All 4
        let (name, loot_type) = if arg.contains("all") {
            ("All", 4)
        } else if arg.contains("groupleader") {
            ("GroupLeader", 2)
        } else if arg.contains("raidleader") {
            ("RaidLeader", 1)
        } else if arg.contains("selected") {
            ("Selected", 3)
        } else {
            self.gm_msg(id, usage);
            return;
        };
        self.gm_msg(id, &format!("Loot type changed to {name} ({loot_type})."));
    }

    /// EntityList::GetMob(name): the client or NPC of that name (the NPC by its numbered name). Corpses
    /// are not looked up.
    fn gap_b_mob_by_name(&self, name: &str) -> Option<Tgt> {
        let b = eq_db_repos::latin1_encode(name);
        if let Some(c) = self.entity.by_name(&b) {
            return Some(Tgt::Client(c));
        }
        self.entity
            .npcs
            .values()
            .filter(|n| n.name.eq_ignore_ascii_case(&b))
            .map(|n| n.id)
            .min()
            .map(Tgt::Npc)
    }

    /// EntityList::GetMob(id) for clients and NPCs
    fn gap_b_mob_by_id(&self, eid: u16) -> Option<Tgt> {
        if self.entity.clients.contains_key(&eid) {
            Some(Tgt::Client(eid))
        } else if self.entity.npcs.contains_key(&eid) {
            Some(Tgt::Npc(eid))
        } else {
            None
        }
    }

    /// command_npccast (gm_commands/npccast.cpp): the targeted NPC casts a spell on an entity named or
    /// given by entity id (`Mob::CastSpell(spell_id, target_id)`: the spell's own cast time). As
    /// upstream there is no usage text: other arguments answer nothing. Differs from upstream in one
    /// point: a corpse is not found as the spell's target (EntityList::GetMob falls back to corpses).
    async fn cmd_npccast(&mut self, id: u16, sep: &Sep) {
        let Some(Tgt::Npc(npc)) = self.gm_npc_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        if !sep.is_number(2) {
            return;
        }
        let by_id = sep.is_number(1);
        let spell_id = to_u32(&sep.a(2));
        let spell_target = if by_id {
            self.gap_b_mob_by_id(to_u32(&sep.a(1)) as u16)
        } else {
            self.gap_b_mob_by_name(&sep.a(1))
        };
        let spell = u16::try_from(spell_id)
            .ok()
            .and_then(|s| self.spells.get(s))
            .map(|e| e.name.clone());
        match (spell_target, spell) {
            (Some(t), Some(name)) => {
                let caster = self.target_desc(id, Tgt::Npc(npc), false);
                let on = self.target_desc(id, t, false);
                self.gm_msg(
                    id,
                    &format!("{caster} casting {name} ({spell_id}) on {on}."),
                );
                self.quest_cast_spell(npc, t.id(), spell_id, -1).await;
            }
            (None, _) => {
                let m = if by_id {
                    format!("Entity ID {} was not found", to_u32(&sep.a(1)) as u16)
                } else {
                    format!("Entity {} was not found", sep.a(1))
                };
                self.gm_msg(id, &m);
            }
            (Some(_), None) => {
                self.gm_msg(id, &format!("Spell ID {spell_id} was not found"));
            }
        }
    }

    /// command_dbspawn2 (gm_commands/dbspawn2.cpp) and ZoneDatabase::CreateSpawn2: a `spawn2` row for a
    /// spawn group at the caller's place.
    async fn cmd_dbspawn2(&mut self, id: u16, sep: &Sep) {
        use eq_db_repos::tables::spawn2::Spawn2;
        if sep.argnum == 0 || !sep.is_number(1) || !sep.is_number(2) || !sep.is_number(3) {
            self.gm_msg(
                id,
                "Usage: #dbspawn2 [Spawngroup ID] [Respawn] [Variance] [Condition ID] [Condition Minimum]",
            );
            self.gm_msg(id, "Note: Respawn and Variance are in Seconds.");
            return;
        }
        let (Some(p), Some((short, desc))) = (
            self.entity.clients.get(&id).map(|c| c.position),
            self.zone
                .as_ref()
                .map(|z| (z.short_name.clone(), z.description())),
        ) else {
            return;
        };
        let spawngroup_id = to_u32(&sep.a(1));
        let respawn = to_u32(&sep.a(2));
        let variance = to_u32(&sep.a(3));
        let condition_id = if sep.is_number(4) {
            to_u32(&sep.a(4)) as u16
        } else {
            0
        };
        let condition_minimum = if sep.is_number(5) {
            to_u32(&sep.a(5)) as i16
        } else {
            0
        };
        let e = Spawn2 {
            spawngroupID: spawngroup_id as i32,
            zone: short,
            x: p[0],
            y: p[1],
            z: p[2],
            heading: p[3],
            respawntime: respawn as i32,
            variance: variance as i32,
            _condition: u32::from(condition_id),
            cond_value: i32::from(condition_minimum),
            ..Default::default()
        };
        let r: crate::db::R<Spawn2> = async {
            let mut c = self.db.conn().await?;
            self.db.repo::<Spawn2>().insert_one(&mut c, e).await
        }
        .await;
        if crate::db::ok(r, "CreateSpawn2").id == 0 {
            self.gm_msg(
                id,
                &format!(
                    "Failed to add Spawngroup ID {spawngroup_id} to {desc} at {:.2}, {:.2}, {:.2}, {:.2}.",
                    p[0], p[1], p[2], p[3]
                ),
            );
            return;
        }
        let lines = [
            format!("ID: {spawngroup_id}"),
            format!("Zone: {desc}"),
            format!(
                "Position: {:.2}, {:.2}, {:.2}, {:.2}",
                p[0], p[1], p[2], p[3]
            ),
            format!(
                "Respawn: {} ({respawn})",
                crate::strings::seconds_to_time(i64::from(respawn as i32))
            ),
            format!(
                "Variance: {} ({variance})",
                crate::strings::seconds_to_time(i64::from(variance as i32))
            ),
            format!("Condition ID: {condition_id} Condition Minimum: {condition_minimum}"),
        ];
        for l in lines {
            self.gm_msg(id, &format!("Spawngroup Added | {l}"));
        }
    }
}

// ---- the database ----------------------------------------------------------------------

/// One line of #mysql: the field's name and the value as the C++ shows `row[i]`
fn mysql_line(field: &str, value: Option<&[u8]>) -> String {
    let value = match value {
        None => "NULL".to_string(),
        Some([]) => "Empty String".to_string(),
        Some(b) => eq_db_repos::latin1_decode(b),
    };
    format!("{field} | {value} ")
}

impl Server {
    /// command_mysql (gm_commands/mysql.cpp): runs a statement on the database and shows every field of
    /// every row as "name | value". A `#` in the statement stands for `%`. A statement that fails
    /// answers nothing, as upstream. The texts are what the client shows upstream, where they pass
    /// through printf (`%%` is `%`); a `%` in a row's value, which printf would garble there, is shown
    /// as it is.
    async fn cmd_mysql(&mut self, id: u16, sep: &Sep) {
        let is_help = sep.a(1).eq_ignore_ascii_case("help");
        let is_query = sep.a(1).eq_ignore_ascii_case("query");
        if sep.argnum == 0 || (!is_help && !is_query) {
            self.gm_msg(id, "Usage: #mysql [Help|Query] [SQL Query]");
            return;
        }
        if is_help || sep.argnum < 2 {
            for l in [
                "Usage: #mysql query \"Query goes here quoted\"",
                "Note: To use 'LIKE \"%something%\"  replace the % with a #",
                "Example: #mysql query \"SELECT * FROM items WHERE `name` LIKE \"#Apple#\"",
            ] {
                self.gm_msg(id, l);
            }
            return;
        }
        let query = sep.a(2).replace('#', "%");
        let r: crate::db::R<Vec<mysql_async::Row>> = async {
            let mut c = self.db.conn().await?;
            eq_db_repos::repo::query_raw(&mut c, &query).await
        }
        .await;
        let rows = match r {
            Ok(rows) => rows,
            Err(e) => {
                crate::db::note_fail();
                crate::log!(Error, "MySQL query failed ({query}): {e}");
                return;
            }
        };
        self.gm_msg(id, &format!("Running Query: '{query}'"));
        for row in rows {
            let columns = row.columns();
            for (i, value) in row.unwrap().into_iter().enumerate() {
                let field = columns.get(i).map(|c| c.name_str()).unwrap_or_default();
                let line = match value {
                    mysql_async::Value::NULL => mysql_line(&field, None),
                    mysql_async::Value::Bytes(b) => mysql_line(&field, Some(&b)),
                    other => mysql_line(&field, Some(other.as_sql(true).as_bytes())),
                };
                self.gm_msg(id, &line);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use eq_rof2::ops::OP_SpecialMesg;

    /// A server in qeynos2 with a status 255 GM client (id returned) and a second client.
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
            c.max_hp = 1000;
            c.set_hp(1000);
            s.entity.add_client(c)
        };
        let a = mk(&mut s, b"Admin", 255);
        let b = mk(&mut s, b"Other", 0);
        (s, a, b)
    }

    /// The (type, text) of the OP_SpecialMesg lines the client got.
    fn said_typed(s: &mut Server, id: u16) -> Vec<(u32, String)> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .drain(..)
            .filter(|(op, _)| *op == OP_SpecialMesg)
            .map(|(_, d)| {
                let typ = u32::from_le_bytes([d[3], d[4], d[5], d[6]]);
                let text = &d[d.len().min(24)..];
                (
                    typ,
                    String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default())
                        .into_owned(),
                )
            })
            .collect()
    }

    fn said(s: &mut Server, id: u16) -> Vec<String> {
        said_typed(s, id).into_iter().map(|(_, t)| t).collect()
    }

    async fn run(s: &mut Server, id: u16, line: &str) -> Vec<String> {
        s.command_dispatch(id, line.as_bytes(), false).await;
        said(s, id)
    }

    fn target(s: &mut Server, id: u16, t: u16) {
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(t);
    }

    fn npc(s: &mut Server, name: &str, at: [f32; 4]) -> u16 {
        let t = NpcType {
            name: name.into(),
            level: 10,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        s.add_npc(Npc::new(std::sync::Arc::new(t), 0, at, None))
    }

    #[tokio::test]
    async fn fleeinfo_says_whether_the_npc_would_flee() {
        let (mut s, a, _) = gm();
        s.command_dispatch(a, b"#fleeinfo", false).await;
        assert_eq!(
            said_typed(&mut s, a),
            [(
                CHAT_RED,
                "Please target a NPC to use this command on.".to_string()
            )]
        );
        let n = npc(&mut s, "a_rat", [0.0; 4]);
        target(&mut s, a, n);
        s.rules.set("Combat:FleeIfNotAlone", "false");
        s.rules.set("Combat:FleeHPRatio", "25");
        // a level 10 NPC is gray to the level 30 caller: the gray ratio would be used
        s.rules.set("Combat:FleeGray", "false");
        s.command_dispatch(a, b"#fleeinfo", false).await;
        let name = String::from_utf8_lossy(&s.entity.npcs[&n].name).into_owned();
        assert_eq!(
            said_typed(&mut s, a),
            [
                (
                    CHAT_GREEN,
                    format!(
                        "{name} will flee at 25 percent because NPC has no allies nearby or the rule to flee when not alone is enabled."
                    )
                ),
                (CHAT_DEFAULT, "NPC ally count 0".to_string())
            ]
        );
        // a player at low health is not fled from
        s.entity.clients.get_mut(&a).unwrap().set_hp(100);
        assert_eq!(
            run(&mut s, a, "#fleeinfo").await[0],
            format!("{name} will not flee because Player has low health.")
        );
    }

    #[tokio::test]
    async fn zsave_answers_without_a_database() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#zsave").await,
            ["Zone header failed to save."]
        );
    }

    #[tokio::test]
    async fn delacct_and_suspendmulti_check_their_arguments_and_the_account() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#delacct").await,
            ["Format: #delacct [Account ID|Account Name]"]
        );
        assert_eq!(
            run(&mut s, a, "#delacct 12").await,
            ["Account ID 12 does not exist or is invalid."]
        );
        assert_eq!(
            run(&mut s, a, "#delacct some'one").await,
            ["Account some'one does not exist or is invalid."]
        );
        assert_eq!(
            run(&mut s, a, "#suspendmulti A|B").await,
            [
                "Usage: #suspendmulti [Character Name|Character Name Two|etc] [Days] [Reason]",
                "Note: Specify 0 days to lift a suspension"
            ]
        );
        assert_eq!(
            run(&mut s, a, "#suspendmulti A|B 2 bad").await,
            ["No characters found."]
        );
    }

    #[test]
    fn the_kick_packet_has_the_cpp_layout() {
        let k = kick_player_packet(b"Admin", 255, "Other", 9);
        assert_eq!(k.len(), 134);
        assert_eq!((&k[..5], k[5]), (&b"Admin"[..], 0));
        assert_eq!(i16::from_le_bytes([k[64], k[65]]), 255);
        assert_eq!((&k[66..71], k[71]), (&b"Other"[..], 0));
        assert_eq!(u32::from_le_bytes([k[130], k[131], k[132], k[133]]), 9);
        // a name longer than the field is cut, the last byte stays 0
        let long = "x".repeat(80);
        let k = kick_player_packet(b"Admin", 0, &long, 0);
        assert_eq!((k[66 + 62], k[66 + 63]), (b'x', 0));
    }

    #[tokio::test]
    async fn raidloot_names_the_loot_type() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#raidloot").await,
            ["Usage: #raidloot [All|GroupLeader|RaidLeader|Selected]"]
        );
        assert_eq!(
            run(&mut s, a, "#raidloot all").await,
            ["You must be in a Raid to use this command."]
        );
        let mut raid = crate::raids::Raid::new(5, "Other");
        for name in ["Other", "Admin"] {
            raid.members.push(crate::raids::RaidMember {
                name: name.into(),
                ..Default::default()
            });
        }
        s.raids.raids.insert(5, raid);
        assert_eq!(
            run(&mut s, a, "#raidloot all").await,
            ["You must be the Raid Leader to use this command."]
        );
        s.raids.raids.get_mut(&5).unwrap().leader = "Admin".into();
        assert_eq!(
            run(&mut s, a, "#raidloot everyone").await,
            ["Usage: #raidloot [All|GroupLeader|RaidLeader|Selected]"]
        );
        assert_eq!(
            run(&mut s, a, "#raidloot GroupLeader").await,
            ["Loot type changed to GroupLeader (2)."]
        );
        assert_eq!(
            run(&mut s, a, "#raidloot selected").await,
            ["Loot type changed to Selected (3)."]
        );
        // the answer is all the command does
        assert_eq!(
            s.raids.raids[&5].loot_type,
            crate::raids::Raid::new(1, "x").loot_type
        );
    }

    #[tokio::test]
    async fn npccast_starts_the_cast_of_the_targeted_npc() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, a, b) = gm();
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 10);
        sp.name = "Test Bolt".into();
        sp.formula.effect_id = [254; 12];
        sp.formula.target_type = 5;
        sp.range = 200.0;
        sp.formula.cast_time = 2000;
        s.spells.insert_for_test(sp);
        s.spells.records = 11;
        assert_eq!(
            run(&mut s, a, "#npccast Other 10").await,
            ["You must target an NPC to use this command."]
        );
        let n = npc(&mut s, "a_shaman", [0.0; 4]);
        target(&mut s, a, n);
        // no usage text upstream
        assert!(run(&mut s, a, "#npccast").await.is_empty());
        assert_eq!(
            run(&mut s, a, "#npccast Nobody 10").await,
            ["Entity Nobody was not found"]
        );
        assert_eq!(
            run(&mut s, a, "#npccast 9999 10").await,
            ["Entity ID 9999 was not found"]
        );
        assert_eq!(
            run(&mut s, a, "#npccast Other 77").await,
            ["Spell ID 77 was not found"]
        );
        assert_eq!(
            run(&mut s, a, "#npccast other 10").await,
            [format!(
                "a shaman ({n}) casting Test Bolt (10) on Other ({b})."
            )]
        );
        assert!(s.entity.npcs[&n].mob.casting.is_casting());
        s.entity.npcs.get_mut(&n).unwrap().mob.casting.active = None;
        assert_eq!(
            run(&mut s, a, &format!("#npccast {a} 10")).await,
            [format!(
                "a shaman ({n}) casting Test Bolt (10) on yourself."
            )]
        );
        assert!(s.entity.npcs[&n].mob.casting.is_casting());
    }

    #[tokio::test]
    async fn dbspawn2_checks_its_arguments_and_fails_without_a_database() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#dbspawn2 5 60").await,
            [
                "Usage: #dbspawn2 [Spawngroup ID] [Respawn] [Variance] [Condition ID] [Condition Minimum]",
                "Note: Respawn and Variance are in Seconds."
            ]
        );
        s.entity.clients.get_mut(&a).unwrap().position = [1.0, 2.5, 3.0, 64.0];
        let desc = s.zone.as_ref().unwrap().description();
        assert_eq!(
            run(&mut s, a, "#dbspawn2 5 60 10").await,
            [format!(
                "Failed to add Spawngroup ID 5 to {desc} at 1.00, 2.50, 3.00, 64.00."
            )]
        );
    }

    #[tokio::test]
    async fn mysql_usage_help_and_a_failed_statement() {
        let (mut s, a, _) = gm();
        let usage = ["Usage: #mysql [Help|Query] [SQL Query]"];
        assert_eq!(run(&mut s, a, "#mysql").await, usage);
        assert_eq!(run(&mut s, a, "#mysql drop").await, usage);
        let help = [
            "Usage: #mysql query \"Query goes here quoted\"",
            "Note: To use 'LIKE \"%something%\"  replace the % with a #",
            "Example: #mysql query \"SELECT * FROM items WHERE `name` LIKE \"#Apple#\"",
        ];
        assert_eq!(run(&mut s, a, "#mysql help").await, help);
        assert_eq!(run(&mut s, a, "#mysql query").await, help);
        // the statement fails (no database): nothing is said
        assert!(run(&mut s, a, "#mysql query \"SELECT 1\"").await.is_empty());
        assert_eq!(mysql_line("name", Some(b"Apple")), "name | Apple ");
        assert_eq!(mysql_line("lore", Some(b"")), "lore | Empty String ");
        assert_eq!(mysql_line("idfile", None), "idfile | NULL ");
    }
}
