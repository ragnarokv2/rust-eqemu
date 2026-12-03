//! GM commands of the gap list, part B (zone/gm_commands/*.cpp) - upstream 1d9cb5c. On the dispatcher of
//! gmcmd.rs and the helpers of gmcmd_cmds.rs; each command keeps the upstream usage text and answers.
//!
//! Ported here: aggrozone, fleeinfo, zsave, delpetition, shutdown, disarmtrap, sensetrap, picklock,
//! disablerecipe, enablerecipe, ipban, ban, delacct, suspend, suspendmulti, revoke, zonebootup,
//! zoneshutdown, worldwide, merchantshop, raidloot, npccast, roambox, dbspawn2, modifynpcstat, npcloot,
//! dzkickplayers, mysql, list.

use eq_db_repos::escape;
use eq_db_repos::repo::query_affected;
use eq_db_repos::tables::account::Account;

use crate::Server;
use crate::czww::{Msg, What, Who};
use crate::gmcmd::{Sep, to_bool, to_float, to_int};
use crate::gmcmd_cmds::Tgt;
use crate::worldserver::Deferred;

/// Chat::Default, Chat::Green, Chat::Red
const CHAT_DEFAULT: u32 = 1;
const CHAT_GREEN: u32 = 2;
const CHAT_RED: u32 = 13;

/// EQ::skills::SkillSenseTraps, SkillDisarmTraps, SkillPickLock
const SKILL_SENSE_TRAPS: usize = 62;
const SKILL_DISARM_TRAPS: usize = 63;
const SKILL_PICK_LOCK: usize = 71;

/// Strings::ToUnsignedInt for a uint32 argument
fn to_u32(s: &str) -> u32 {
    to_int(s) as u32
}

impl Server {
    /// The commands of this file. False = not one of them.
    pub(crate) async fn run_command_gap_b(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_aggrozone" => self.cmd_aggrozone(id, sep),
            "command_fleeinfo" => self.cmd_fleeinfo(id),
            "command_zsave" => self.cmd_zsave(id).await,
            "command_delpetition" => self.cmd_delpetition(id, sep).await,
            "command_shutdown" => self.cmd_shutdown(id, sep),
            "command_disarmtrap" => self.cmd_ldon_skill(id, SKILL_DISARM_TRAPS).await,
            "command_sensetrap" => self.cmd_ldon_skill(id, SKILL_SENSE_TRAPS).await,
            "command_picklock" => self.cmd_ldon_skill(id, SKILL_PICK_LOCK).await,
            "command_disablerecipe" => self.cmd_recipe_enabled(id, sep, false).await,
            "command_enablerecipe" => self.cmd_recipe_enabled(id, sep, true).await,
            "command_ipban" => self.cmd_ipban(id, sep).await,
            "command_ban" => self.cmd_ban(id, sep).await,
            "command_delacct" => self.cmd_delacct(id, sep).await,
            "command_suspend" => self.cmd_suspend(id, sep).await,
            "command_suspendmulti" => self.cmd_suspendmulti(id, sep).await,
            "command_revoke" => self.cmd_revoke(id, sep).await,
            "command_zonebootup" => self.cmd_zonebootup(id, sep),
            "command_zoneshutdown" => self.cmd_zoneshutdown(id, sep).await,
            "command_worldwide" => self.cmd_worldwide(id, sep),
            "command_merchantshop" => self.cmd_merchantshop(id, sep),
            "command_raidloot" => self.cmd_raidloot(id, sep),
            "command_npccast" => self.cmd_npccast(id, sep).await,
            "command_roambox" => self.cmd_roambox(id, sep).await,
            "command_dbspawn2" => self.cmd_dbspawn2(id, sep).await,
            "command_modifynpcstat" => self.cmd_modifynpcstat(id, sep),
            "command_npcloot" => self.cmd_npcloot(id, sep).await,
            "command_dzkickplayers" => self.cmd_dzkickplayers(id).await,
            "command_mysql" => self.cmd_mysql(id, sep).await,
            "command_list" => self.cmd_list(id, sep),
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

    /// `Mob *t = c; if (c->GetTarget()) t = c->GetTarget();` for the mobs this port has (clients, NPCs)
    fn gap_b_target_or_self(&self, id: u16) -> Tgt {
        self.gm_target(id).unwrap_or(Tgt::Client(id))
    }

    /// One statement; the rows it changed, None when the query failed (`!results.Success()`)
    async fn gap_b_exec(&self, sql: &str) -> Option<u64> {
        let r: crate::db::R<u64> = async {
            let mut c = self.db.conn().await?;
            query_affected(&mut c, sql).await
        }
        .await;
        match r {
            Ok(n) => Some(n),
            Err(e) => {
                crate::db::note_fail();
                crate::log!(Error, "MySQL query failed ({sql}): {e}");
                None
            }
        }
    }

    /// command_aggrozone (gm_commands/aggrozone.cpp): EntityList::AggroZone, every NPC of the zone gets
    /// the caller (or the target) on its hate list with the given hate.
    fn cmd_aggrozone(&mut self, id: u16, sep: &Sep) {
        let t = self.gap_b_target_or_self(id);
        let hate = if sep.is_number(1) {
            to_int(&sep.a(1))
        } else {
            0
        };
        let npcs: Vec<u16> = self.entity.npcs.keys().copied().collect();
        for n in npcs {
            // AddToHateList(who, hate): iYellForHelp is true by default
            self.npc_add_to_hate_list(n, t.id(), hate, true);
        }
        let d = self.target_desc(id, t, false);
        self.gm_msg(id, &format!("Aggroing zone on {d}."));
    }

    /// command_fleeinfo (gm_commands/fleeinfo.cpp) and Mob::FleeInfo (fearpath.cpp): whether the targeted
    /// NPC would flee from the caller, and why.
    fn cmd_fleeinfo(&mut self, id: u16) {
        let Some(Tgt::Npc(nid)) = self.gm_target(id) else {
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

    /// command_delpetition (gm_commands/delpetition.cpp): the petition row is deleted.
    async fn cmd_delpetition(&mut self, id: u16, sep: &Sep) {
        if sep.a(1).is_empty() || sep.a(1) == "*" {
            self.gm_msg(
                id,
                "Usage: #delpetition (petition number) Type #listpetition for a list",
            );
            return;
        }
        let petid = to_int(&sep.plus(1)) as i32;
        self.gap_b_msg(
            id,
            CHAT_RED,
            &format!("Attempting to delete petition number: {petid}"),
        );
        let t = self.db.t("petitions");
        if self
            .gap_b_exec(&format!("DELETE FROM `{t}` WHERE petid = {petid}"))
            .await
            .is_none()
        {
            return;
        }
        let name = self.gm_name(Tgt::Client(id));
        // as upstream: its format string has no place for the number
        crate::log!(
            Info,
            "Delete petition request from [{name}], petition number:"
        );
    }

    /// command_shutdown (gm_commands/shutdown.cpp): `#shutdown confirm` ends this zone process
    /// (CatchSignal(2) is Shutdown()). The shutdown runs once the command has returned, on the path of
    /// ServerOP_ShutdownAll.
    fn cmd_shutdown(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(
                id,
                "Using this command will shut down your current zone. Please confirm this is what you want to do.",
            );
            return;
        }
        if sep.a(1).eq_ignore_ascii_case("confirm") {
            self.gm_msg(id, "Shutting down your current zone.");
            self.defer(Deferred::ShutdownAll);
        }
    }

    /// Client::HasSkill: a skill value and a cap for the class
    fn gap_b_has_skill(&self, id: u16, skill: usize) -> bool {
        self.entity
            .clients
            .get(&id)
            .is_some_and(|c| c.pp.skills[skill] > 0)
            && self.skill_caps_of(id, skill).0
    }

    /// command_disarmtrap, command_sensetrap and command_picklock (gm_commands/disarmtrap.cpp,
    /// sensetrap.cpp, picklock.cpp): the LDoN chest skills on the targeted NPC, with the caller's own
    /// skill. As upstream, #sensetrap goes on after "is too far away" (it has no return there) and
    /// #disarmtrap names the chest by its clean name where the other two use the target description.
    /// The skill value is the one of the profile (item skill modifiers are not ported).
    async fn cmd_ldon_skill(&mut self, id: u16, skill: usize) {
        let Some(Tgt::Npc(nid)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        if !self.gap_b_has_skill(id, skill) {
            self.gm_msg(
                id,
                match skill {
                    SKILL_DISARM_TRAPS => "You do not have the Disarm Trap skill.",
                    SKILL_SENSE_TRAPS => "You do not have the Sense Traps skill.",
                    _ => "You do not have the Pick Lock skill.",
                },
            );
            return;
        }
        let (Some(c), Some(n)) = (self.entity.clients.get(&id), self.entity.npcs.get(&nid)) else {
            return;
        };
        let value = { c.pp.skills }[skill] as i32;
        let (dx, dy) = (c.position[0] - n.position[0], c.position[1] - n.position[1]);
        if dx * dx + dy * dy > self.rules.i("Adventure:LDoNTrapDistanceUse") as f32 {
            let who = if skill == SKILL_DISARM_TRAPS {
                self.gm_name(Tgt::Npc(nid))
            } else {
                self.target_desc(id, Tgt::Npc(nid), false)
            };
            self.gm_msg(id, &format!("{who} is too far away."));
            if skill != SKILL_SENSE_TRAPS {
                return;
            }
        }
        match skill {
            SKILL_DISARM_TRAPS => self.ldon_disarm(id, nid, value).await,
            SKILL_SENSE_TRAPS => self.ldon_sense_traps(id, nid, value),
            _ => self.ldon_pick_lock(id, nid, value).await,
        }
    }

    /// command_disablerecipe and command_enablerecipe (gm_commands/disablerecipe.cpp, enablerecipe.cpp)
    /// with ZoneDatabase::DisableRecipe / EnableRecipe (tradeskills.cpp): the recipe's `enabled` column
    /// is written. Upstream's two functions return false on every path (`if (!results.Success())` guards
    /// the `return results.RowsAffected() > 0;` line, so a query that worked falls to `return false;`),
    /// which makes the answer "failed to be" even when the row changed. Kept as upstream.
    async fn cmd_recipe_enabled(&mut self, id: u16, sep: &Sep, enable: bool) {
        let usage = if enable {
            "Usage: #enablerecipe [Recipe ID]"
        } else {
            "Usage: #disablerecipe [Recipe ID]"
        };
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, usage);
            return;
        }
        let recipe_id = to_u32(&sep.a(1));
        if recipe_id == 0 {
            self.gm_msg(id, usage);
            return;
        }
        let t = self.db.t("tradeskill_recipe");
        let _ = self
            .gap_b_exec(&format!(
                "UPDATE `{t}` SET enabled = {} WHERE id = {recipe_id}",
                u8::from(enable)
            ))
            .await;
        // EnableRecipe / DisableRecipe: false whether the query worked or not (see above), so the
        // "successfully" of the command is never said
        self.gm_msg(
            id,
            &format!(
                "Recipe ID {recipe_id} failed to be {}.",
                if enable { "enabled" } else { "disabled" }
            ),
        );
    }
}

// ---- accounts ---------------------------------------------------------------------------

impl Server {
    /// Database::GetAccountIDByChar(name): the account of the first character of that name, 0 = none
    async fn gap_b_account_id_by_char(&self, name: &str) -> u32 {
        let t = self.db.t("character_data");
        let rows = self
            .db
            .raw(&format!(
                "SELECT `account_id` FROM `{t}` WHERE `name` = '{}'",
                escape(name)
            ))
            .await;
        rows.first()
            .and_then(|r| crate::db::cell(r, 0))
            .map_or(0, |v| to_u32(&v))
    }

    /// AccountRepository::FindOne (a row with id 0 when there is none or the query fails)
    async fn gap_b_account(&self, account_id: u32) -> Account {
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
    async fn gap_b_update_account(&self, a: &Account) -> u64 {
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

    /// command_ipban (gm_commands/ipban.cpp) and Database::AddBannedIP: a row in `banned_ips` with the
    /// caller's name as the note.
    async fn cmd_ipban(&mut self, id: u16, sep: &Sep) {
        let ip = sep.a(1);
        if sep.argnum == 0 || ip.is_empty() {
            self.gm_msg(id, "Usage: #ipban [IP]");
            return;
        }
        let notes = self.gm_name(Tgt::Client(id));
        let t = self.db.t("banned_ips");
        let ok = self
            .gap_b_exec(&format!(
                "INSERT INTO `{t}` SET `ip_address` = '{}', `notes` = '{}'",
                escape(&ip),
                escape(&notes)
            ))
            .await
            .is_some();
        self.gm_msg(
            id,
            &if ok {
                format!("IP '{ip}' has been successfully banned.")
            } else {
                format!(
                    "IP '{ip}' has failed to be banned, the IP address may already be in the table."
                )
            },
        );
    }

    /// command_ban (gm_commands/ban.cpp): the account of the character gets status -2 and the reason,
    /// the world is told the new status (ServerOP_FlagUpdate) and the character is kicked: here when it
    /// is in this zone, else through the world (ServerOP_KickPlayer).
    async fn cmd_ban(&mut self, id: u16, sep: &Sep) {
        let (name, reason) = (sep.a(1), sep.plus(2));
        if sep.argnum < 2 || name.is_empty() || reason.is_empty() {
            self.gm_msg(id, "Usage: #ban [Character Name] [Reason]");
            return;
        }
        let account_id = self.gap_b_account_id_by_char(&name).await;
        if account_id == 0 {
            self.gm_msg(id, &format!("Character {name} does not exist."));
            return;
        }
        let t = self.db.t("account");
        let _ = self
            .gap_b_exec(&format!(
                "UPDATE `{t}` SET status = -2, ban_reason = '{}' WHERE id = {account_id}",
                escape(&reason)
            ))
            .await;
        self.gm_msg(
            id,
            &format!(
                "Account ID {account_id} with the character {name} has been banned for the following reason: \"{reason}\""
            ),
        );
        self.world.send(
            crate::worldops::OP_FLAG_UPDATE,
            &flag_update_packet(account_id, -2),
        );
        if let Some(t) = self.entity.by_name(&eq_db_repos::latin1_encode(&name)) {
            if let Some(c) = self.cl(t) {
                c.world_kick();
            }
            return;
        }
        self.gap_b_send_kick(id, &name, 0);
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

    /// command_suspend (gm_commands/suspend.cpp): the account of the character is suspended for a
    /// number of days (status -1, the end time, the reason) and the character is kicked, or with 0 days
    /// the suspension is lifted. As upstream, an account row that did not change counts as a failure.
    async fn cmd_suspend(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #suspend [Character Name] [Days] [Reason]");
            self.gm_msg(
                id,
                "Note: Specify 0 days to lift a suspension, reason is not required when removing a suspension",
            );
            return;
        }
        let name = sep.a(1);
        // CharacterDataRepository::FindByName
        let t = self.db.t("character_data");
        let rows = self
            .db
            .raw(&format!(
                "SELECT `id`, `account_id` FROM `{t}` WHERE `name` = '{}' LIMIT 1",
                escape(&name)
            ))
            .await;
        let found = rows.first().map(|r| {
            let n = |i| crate::db::cell(r, i).map_or(0, |v| to_u32(&v));
            (n(0), n(1))
        });
        let Some((_, char_account)) = found.filter(|f| f.0 != 0) else {
            self.gm_msg(id, &format!("Character '{name}' does not exist."));
            return;
        };
        let mut a = self.gap_b_account(char_account).await;
        if a.id == 0 {
            self.gm_msg(
                id,
                &format!("Character '{name}' is not attached to an account."),
            );
            return;
        }
        let days = to_u32(&sep.a(2));
        let is_suspend = days != 0;
        a.status = if is_suspend { -1 } else { 0 };
        a.suspendeduntil = if is_suspend {
            eq_db_repos::now() + i64::from(days.wrapping_mul(86400))
        } else {
            0
        };
        a.suspend_reason = if is_suspend {
            sep.plus(3)
        } else {
            String::new()
        };
        if self.gap_b_update_account(&a).await == 0 {
            self.gm_msg(
                id,
                &format!(
                    "Failed to {}suspend {name}.",
                    if is_suspend { "" } else { "un" }
                ),
            );
            return;
        }
        let what = if is_suspend {
            format!(
                "has been suspended for {days} day{}",
                if days != 1 { "s" } else { "" }
            )
        } else {
            "is no longer suspended".to_string()
        };
        self.gm_msg(
            id,
            &format!(
                "Account {} ({}) with the character {name} {what}.",
                a.name, a.id
            ),
        );
        // only a new suspension kicks
        if is_suspend {
            if let Some(t) = self.entity.by_name(&eq_db_repos::latin1_encode(&name)) {
                if let Some(c) = self.cl(t) {
                    c.world_kick();
                }
                return;
            }
            self.gap_b_send_kick(id, &name, 0);
        }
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

    /// command_revoke (gm_commands/revoke.cpp): the `revoked` flag of the character's account (no
    /// public chat channels), set on the client when the account is in this zone, else sent to the
    /// world (ServerOP_Revoke).
    async fn cmd_revoke(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #revoke [Character Name] [0|1]");
            return;
        }
        let name = sep.a(1);
        let account_id = self.gap_b_account_id_by_char(&name).await;
        if account_id == 0 {
            self.gm_msg(id, &format!("Character {name} does not exist."));
            return;
        }
        let revoked = to_int(&sep.a(2)) as i32 != 0;
        let t = self.db.t("account");
        let _ = self
            .gap_b_exec(&format!(
                "UPDATE `{t}` SET revoked = {} WHERE id = {account_id}",
                u8::from(revoked)
            ))
            .await;
        self.gm_msg(
            id,
            &format!(
                "{} character {name} on account ID {account_id}.",
                if revoked { "Revoking" } else { "Unrevoking" }
            ),
        );
        if let Some(t) = self.entity.by_account_id(account_id) {
            let d = self.target_desc(id, Tgt::Client(t), false);
            self.gm_msg(id, &format!("Found {d} in this zone."));
            if let Some(c) = self.cl(t) {
                c.revoked = revoked;
            }
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "Attempting to {} {name}.",
                if revoked { "revoked" } else { "unrevoke" }
            ),
        );
        let admin = self
            .entity
            .clients
            .get(&id)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        self.world.send(
            crate::worldops::OP_REVOKE,
            &revoke_packet(&admin, &name, revoked),
        );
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

/// ServerFlagUpdate_Struct { account_id u32, admin i16 }
fn flag_update_packet(account_id: u32, admin: i16) -> Vec<u8> {
    let mut p = account_id.to_le_bytes().to_vec();
    p.extend(admin.to_le_bytes());
    p
}

/// RevokeStruct { adminname[64], name[64], toggle bool }
fn revoke_packet(admin: &[u8], name: &str, toggle: bool) -> Vec<u8> {
    let mut p = vec![0u8; 129];
    put_name(&mut p, 0, 64, admin);
    put_name(&mut p, 64, 64, &eq_db_repos::latin1_encode(name));
    p[128] = u8::from(toggle);
    p
}

// ---- zone servers and the world ---------------------------------------------------------

/// The usage of #worldwide, by sub command
const WORLDWIDE_USAGE: [(&str, &str); 5] = [
    (
        "cast",
        "Usage: #worldwide cast [Spell ID] [Disable Message] - Cast a spell worldwide, use 1 for Disable Message to not send a global message",
    ),
    (
        "message",
        "Usage: #worldwide message [Message] - Send a message worldwide",
    ),
    (
        "move",
        "Usage: #worldwide move [Zone ID|Zone Short Name] - Move all players worldwide to specified zone",
    ),
    (
        "moveinstance",
        "Usage: #worldwide moveinstance [Instance ID] - Move all players worldwide to specified instance",
    ),
    (
        "remove",
        "Usage: #worldwide remove [Spell ID] - Remove a spell worldwide",
    ),
];

/// ServerZoneStateChange_Struct { zone_server_id u32, zone_id u32, instance_id u16, is_static bool,
/// admin_name[64] }
fn zone_state_change_packet(
    zone_server_id: u32,
    zone_id: u32,
    instance_id: u16,
    is_static: bool,
    admin: &[u8],
) -> Vec<u8> {
    let mut p = vec![0u8; 75];
    p[0..4].copy_from_slice(&zone_server_id.to_le_bytes());
    p[4..8].copy_from_slice(&zone_id.to_le_bytes());
    p[8..10].copy_from_slice(&instance_id.to_le_bytes());
    p[10] = u8::from(is_static);
    put_name(&mut p, 11, 64, admin);
    p
}

impl Server {
    /// `Strings::IsNumber(arg) ? Strings::ToUnsignedInt(arg) : ZoneID(arg)`
    fn gap_b_zone_id(&self, sep: &Sep, i: usize) -> u32 {
        if sep.is_number(i) {
            to_u32(&sep.a(i))
        } else {
            self.store.zone_id(&sep.a(i))
        }
    }

    fn gap_b_caller_name(&self, id: u16) -> Vec<u8> {
        self.entity
            .clients
            .get(&id)
            .map(|c| c.name.clone())
            .unwrap_or_default()
    }

    /// command_zonebootup (gm_commands/zonebootup.cpp): ServerOP_ZoneBootup to the world, which boots the
    /// zone on the named zone server. As upstream: the third argument is read as the word "static" and
    /// the fourth as the instance id, and the "does not exist" answer names the first argument.
    fn cmd_zonebootup(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(1) {
            self.gm_msg(
                id,
                "Usage: #zonebootup [Zone Server ID] [Zone ID|Zone Short Name] [Instance ID]",
            );
            return;
        }
        if !self.world.connected() {
            self.gm_msg(id, "World server disconnected.");
            return;
        }
        let zone_server_id = to_u32(&sep.a(1));
        let zone_id = self.gap_b_zone_id(sep, 2);
        let is_static = sep.argnum > 2 && sep.a(3).eq_ignore_ascii_case("static");
        let instance_id = if sep.argnum > 3 {
            to_u32(&sep.a(4)) as u16
        } else {
            0
        };
        if zone_id == 0 {
            self.gm_msg(id, &format!("Zone '{}' does not exist.", sep.a(1)));
            return;
        }
        let admin = self.gap_b_caller_name(id);
        self.world.send(
            crate::servertalk::OP_ZONE_BOOTUP,
            &zone_state_change_packet(zone_server_id, zone_id, instance_id, is_static, &admin),
        );
    }

    /// command_zoneshutdown (gm_commands/zoneshutdown.cpp): ServerOP_ZoneShutdown to the world for a
    /// zone or an instance. As upstream the "does not exist" answer for a zone names the first argument.
    /// A zone id that no zone has gets an empty long name here (upstream formats a null pointer).
    async fn cmd_zoneshutdown(&mut self, id: u16, sep: &Sep) {
        let usage = [
            "Usage: #zoneshutdown instance [Instance ID]",
            "Usage: #zoneshutdown zone [Zone ID|Zone Short Name]",
        ];
        let is_instance = sep.a(1).eq_ignore_ascii_case("instance");
        let is_zone = sep.a(1).eq_ignore_ascii_case("zone");
        if sep.argnum < 2 || (!is_instance && !is_zone) {
            for u in usage {
                self.gm_msg(id, u);
            }
            return;
        }
        if !self.world.connected() {
            self.gm_msg(id, "World server disconnected.");
            return;
        }
        let (mut zone_id, mut instance_id) = (0u32, 0u16);
        let message = if is_instance {
            instance_id = if sep.is_number(2) {
                to_u32(&sep.a(2)) as u16
            } else {
                0
            };
            if !self.db.check_instance_exists(instance_id).await {
                self.gm_msg(id, &format!("Instance ID '{instance_id}' does not exist."));
                return;
            }
            format!("Instance ID {instance_id}")
        } else {
            zone_id = self.gap_b_zone_id(sep, 2);
            if zone_id == 0 {
                self.gm_msg(id, &format!("Zone '{}' does not exist.", sep.a(1)));
                return;
            }
            format!(
                "{} (ID {zone_id})",
                self.store.zone_long_name(zone_id).unwrap_or_default()
            )
        };
        self.gm_msg(id, &format!("Attempting to shut down {message}."));
        let admin = self.gap_b_caller_name(id);
        self.world.send(
            crate::servertalk::OP_ZONE_SHUTDOWN,
            &zone_state_change_packet(0, zone_id, instance_id, false, &admin),
        );
    }

    /// QuestManager::WorldWideSpell / WorldWideMessage / WorldWideMove with the default status range
    /// (AccountStatus::Player to AccountStatus::Player: everybody)
    fn gap_b_world_wide(&mut self, what: What) {
        self.send_cz_ww(&Msg {
            who: Who::Status { min: 0, max: 0 },
            what,
        });
    }

    /// command_worldwide (gm_commands/worldwide.cpp): a spell cast on or removed from everybody, a
    /// message to everybody, or everybody moved to a zone or an instance, through the world
    /// (ServerOP_WWSpell, ServerOP_WWMessage, ServerOP_WWMove).
    fn cmd_worldwide(&mut self, id: u16, sep: &Sep) {
        let sub = sep.a(1).to_lowercase();
        let Some(usage) = WORLDWIDE_USAGE
            .iter()
            .find(|u| sep.argnum > 0 && u.0 == sub)
            .map(|u| u.1)
        else {
            for u in WORLDWIDE_USAGE {
                self.gm_msg(id, u.1);
            }
            return;
        };
        match sub.as_str() {
            "cast" | "remove" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, usage);
                    return;
                }
                let cast = sub == "cast";
                let spell_id = to_u32(&sep.a(2));
                let disable_message = sep.is_number(3) && to_int(&sep.a(3)) as i32 != 0;
                let Some(name) = u16::try_from(spell_id)
                    .ok()
                    .and_then(|s| self.spells.get(s))
                    .map(|e| e.name.clone())
                else {
                    self.gm_msg(id, &format!("Spell ID {spell_id} could not be found."));
                    return;
                };
                self.gm_msg(
                    id,
                    &format!(
                        "World Wide {} Spell | Spell: {name} ({spell_id})",
                        if cast { "Cast" } else { "Remove" }
                    ),
                );
                self.gap_b_world_wide(What::Spell { cast, spell_id });
                if cast && !disable_message {
                    self.gap_b_world_wide(What::Message {
                        typ: crate::worldserver::chat::YELLOW,
                        text: format!("[SYSTEM] A GM has cast [{name}] world-wide!"),
                    });
                }
            }
            "message" => {
                let text = sep.plus(2);
                if text.is_empty() {
                    self.gm_msg(id, usage);
                    return;
                }
                self.gap_b_world_wide(What::Message {
                    typ: crate::worldserver::chat::WHITE,
                    text,
                });
            }
            "move" => {
                let zone_id = u32::from(self.gap_b_zone_id(sep, 2) as u16);
                let Some(short) = self
                    .store
                    .zone_name(zone_id)
                    .filter(|_| zone_id != 0)
                    .map(str::to_string)
                else {
                    self.gm_msg(id, &format!("Zone ID {zone_id} could not be found."));
                    return;
                };
                let long = self
                    .store
                    .zone_long_name(zone_id)
                    .unwrap_or_default()
                    .to_string();
                self.gm_msg(
                    id,
                    &format!("World Wide Zone | Zone: {long} ({short}) ID: {zone_id}"),
                );
                self.gap_b_world_wide(What::MoveZone {
                    zone: short,
                    pos: [0.0; 4],
                });
            }
            _ => {
                if !sep.is_number(2) {
                    self.gm_msg(id, usage);
                    return;
                }
                let instance_id = to_u32(&sep.a(2)) as u16;
                self.gm_msg(
                    id,
                    &format!("World Wide Zone Instance | Instance ID: {instance_id}"),
                );
                self.gap_b_world_wide(What::MoveInstance {
                    instance_id,
                    pos: [0.0; 4],
                });
            }
        }
    }

    /// command_merchantshop (gm_commands/merchantshop.cpp): NPC::MerchantOpenShop / MerchantCloseShop on
    /// the targeted merchant.
    fn cmd_merchantshop(&mut self, id: u16, sep: &Sep) {
        // Class::Merchant, DiscordMerchant, AdventureMerchant, NorrathsKeepersMerchant,
        // DarkReignMerchant, AlternateCurrencyMerchant
        let merchant = match self.gm_target(id) {
            Some(Tgt::Npc(n)) => self
                .entity
                .npcs
                .get(&n)
                .filter(|x| matches!(x.class_, 41 | 59 | 61 | 67 | 68 | 70))
                .map(|_| n),
            _ => None,
        };
        let Some(n) = merchant else {
            self.gm_msg(id, "You must target a merchant.");
            return;
        };
        let is_close = sep.a(1).eq_ignore_ascii_case("close");
        let is_open = sep.a(1).eq_ignore_ascii_case("open");
        if sep.argnum == 0 || (!is_close && !is_open) {
            self.gm_msg(
                id,
                "#merchantshop close - Close your targeted merchant's shop",
            );
            self.gm_msg(
                id,
                "#merchantshop open - Open your targeted merchant's shop",
            );
            return;
        }
        if let Some(x) = self.entity.npcs.get_mut(&n) {
            x.merchant_open = is_open;
        }
        let d = self.target_desc(id, Tgt::Npc(n), false);
        self.gm_msg(
            id,
            &format!(
                "{} shop for {d}.",
                if is_close { "Closed" } else { "Opened" }
            ),
        );
    }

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
        let Some(Tgt::Npc(npc)) = self.gm_target(id) else {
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

    /// command_roambox (gm_commands/roambox.cpp): the roam box of the targeted NPC's spawn group is
    /// written to `spawngroup` (a square of the given size around the NPC), or cleared.
    async fn cmd_roambox(&mut self, id: u16, sep: &Sep) {
        let Some(Tgt::Npc(npc)) = self.gm_target(id) else {
            self.gm_msg(id, "You need a valid NPC target for this command");
            return;
        };
        let usage = [
            "#roambox remove - Remove a roambox from an NPC",
            "#roambox set [Box Size] [Delay] - Set a roambox for an NPC",
        ];
        if sep.argnum == 0 {
            for u in usage {
                self.gm_msg(id, u);
            }
            return;
        }
        let Some((spawn_group_id, x, y)) = self
            .entity
            .npcs
            .get(&npc)
            .map(|n| (n.spawn_group_id as i32, n.position[0], n.position[1]))
        else {
            return;
        };
        if spawn_group_id <= 0 {
            self.gap_b_msg(id, CHAT_RED, "NPC needs a valid SpawnGroup!");
            return;
        }
        let is_remove = sep.a(1).eq_ignore_ascii_case("remove");
        let is_set = sep.a(1).eq_ignore_ascii_case("set");
        if !is_remove && !is_set {
            for u in usage {
                self.gm_msg(id, u);
            }
            return;
        }
        let t = self.db.t("spawngroup");
        if is_remove {
            let _ = self
                .gap_b_exec(&format!(
                    "UPDATE `{t}` SET dist = 0, min_x = 0, max_x = 0, min_y = 0, max_y = 0, delay = 0 WHERE id = {spawn_group_id}"
                ))
                .await;
            let name = self.gm_name(Tgt::Npc(npc));
            self.gm_msg(
                id,
                &format!(
                    "Roambox has been removed from {name} ({npc}) on spawn group ID {spawn_group_id}."
                ),
            );
            return;
        }
        let (mut box_size, mut delay) = (0.0f32, 15000i32);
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
        let half = box_size / 2.0;
        let changed = self
            .gap_b_exec(&format!(
                "UPDATE `{t}` SET dist = {:.6}, min_x = {:.6}, max_x = {:.2}, min_y = {:.6}, max_y = {:.6}, delay = {delay} WHERE id = {spawn_group_id}",
                half,
                x - half,
                x + half,
                y - half,
                y + half
            ))
            .await
            .unwrap_or(0);
        let d = self.target_desc(id, Tgt::Npc(npc), false);
        if changed == 0 {
            self.gm_msg(id, &format!("Failed to set roambox for {d}."));
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "Roambox set to box size of {box_size} for {d} on spawn group ID {spawn_group_id} with a delay of {} ({delay}).",
                crate::worldserver::milliseconds_to_time(delay as u32)
            ),
        );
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

// ---- NPCs -------------------------------------------------------------------------------

/// GetModifyNPCStatMap (gm_commands/modifynpcstat.cpp), in the order of the std::map
const MODIFY_NPC_STATS: [(&str, &str); 46] = [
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

impl Server {
    /// command_modifynpcstat (gm_commands/modifynpcstat.cpp): NPC::ModifyNPCStat on the targeted NPC.
    /// Differs from upstream for the stats `Npc::modify_stat` (npc_stats.rs) has no field for (sta, wis,
    /// cha, the see_* flags, the regens, healscale, spellscale, the spell list ids, slow_mitigation,
    /// special_attacks): the command says that the stat is not ported and changes nothing, where
    /// upstream answers "Stat Modified".
    fn cmd_modifynpcstat(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Server| {
            s.gm_msg(id, "Usage: #modifynpcstat [Stat] [Value]");
            for (stat, what) in MODIFY_NPC_STATS {
                s.gm_msg(
                    id,
                    &format!("Usage: #modifynpcstat {stat} [Value] - Modifies an NPC's {what}"),
                );
            }
        };
        if sep.argnum == 0 {
            usage(self);
            return;
        }
        let Some(Tgt::Npc(npc)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let (stat, value) = (sep.a(1), sep.a(2));
        if stat.is_empty() || value.is_empty() {
            usage(self);
            return;
        }
        let Some(what) = MODIFY_NPC_STATS.iter().find(|s| s.0 == stat).map(|s| s.1) else {
            self.gm_msg(id, &format!("Stat '{stat}' does not exist."));
            return;
        };
        let applied = self
            .entity
            .npcs
            .get_mut(&npc)
            .is_some_and(|n| n.modify_stat(&stat, &value));
        if !applied {
            self.gm_msg(
                id,
                &format!("Stat {what} ({stat}) is not ported: nothing was changed."),
            );
            return;
        }
        // ModifyNPCStat: SetEntityVariable("modify_stat_<stat>", value)
        self.quest_prox
            .npc_vars
            .insert((npc, format!("modify_stat_{stat}")), value.clone());
        let d = self.target_desc(id, Tgt::Npc(npc), false);
        self.gm_msg(id, &format!("Stat Modified | Target: {d}"));
        self.gm_msg(
            id,
            &format!("Stat Modified | Stat: {what} ({stat}) Value: {value}"),
        );
    }
}

// ---- loot, expeditions, the database ----------------------------------------------------

/// The usage of #npcloot, by sub command
const NPCLOOT_USAGE: [(&str, &str); 4] = [
    (
        "add",
        "Usage: #npcloot add [Item ID] [Charges] [Equip] [Augment 1 ID] [Augment 2 ID] [Augment 3 ID] [Augment 4 ID] [Augment 5 ID] [Augment 6 ID] - Adds the specified item to an NPC's loot",
    ),
    (
        "money",
        "Usage: #npcloot money [Platinum] [Gold] [Silver] [Copper] - Set an NPC's current money",
    ),
    (
        "remove",
        "Usage: #npcloot remove [All|Item ID] - Remove loot from an NPC by ID or remove all loot",
    ),
    (
        "show",
        "Usage: #npcloot show - Shows target NPC's or Corpse's current loot",
    ),
];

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
    /// NPC::CountItem: the charges of the loot items of that id (an item without charges counts once); 0
    /// for an item the database does not have
    fn gap_b_npc_count_item(&self, npc: u16, item_id: u32) -> u32 {
        if self.get_item(item_id).is_none() {
            return 0;
        }
        self.entity.npcs.get(&npc).map_or(0, |n| {
            n.loot_items
                .iter()
                .filter(|l| l.item_id == item_id)
                .map(|l| u32::from(l.charges).max(1))
                .sum()
        })
    }

    /// The item lines of NPC::QueryLoot / Corpse::QueryLoot (`name` is the corpse's "Name: ") and the
    /// money line. Items the database does not have are left out, as upstream.
    fn gap_b_query_loot(
        &mut self,
        id: u16,
        items: &[crate::loot::LootItem],
        coin: crate::loot::Coin,
        name: &str,
    ) {
        let mut number = 0;
        for l in items {
            let Some(item) = self.get_item(l.item_id) else {
                continue;
            };
            number += 1;
            let link = crate::inventory::item_link_augmented(&item, l.augs, false);
            let amount = if l.charges > 1 {
                format!(" Amount: {}", l.charges)
            } else {
                String::new()
            };
            self.gm_msg(
                id,
                &format!("Item {number} | {name}{link} ({}){amount}", l.item_id),
            );
        }
        if !coin.is_empty() {
            self.gm_msg(id, &format!("Money | {}", crate::corpse::money(coin)));
        }
    }

    /// command_npcloot (gm_commands/npcloot.cpp) with NPC::AddItem, AddLootCash, CountItem, RemoveItem,
    /// NPC::QueryLoot and Corpse::QueryLoot: the loot of the targeted NPC is shown or changed, the loot
    /// of a targeted corpse is shown. Kept from upstream: `remove` takes the first loot entry of an item
    /// and reports the count of all of them. Limits of this port: an item added with Equip is worn but
    /// no wear change packet is sent (loot.rs npc_add_item), and a client cannot target a corpse yet
    /// (handle_melee_target keeps clients and NPCs), so the corpse part is only reached once it can.
    async fn cmd_npcloot(&mut self, id: u16, sep: &Sep) {
        use crate::item_data::ItemDataExt;
        let raw = self.entity.clients.get(&id).and_then(|c| c.combat.target);
        let npc = raw.filter(|t| self.entity.npcs.contains_key(t));
        let corpse = raw.filter(|t| npc.is_none() && self.entity.corpses.contains_key(t));
        if npc.is_none() && corpse.is_none() {
            self.gm_msg(
                id,
                "You must target an NPC or a Corpse to use this command.",
            );
            return;
        }
        let sub = sep.a(1).to_lowercase();
        let Some(usage) = NPCLOOT_USAGE
            .iter()
            .find(|u| sep.argnum > 0 && u.0 == sub)
            .map(|u| u.1)
        else {
            for u in NPCLOOT_USAGE {
                self.gm_msg(id, u.1);
            }
            return;
        };
        if sub == "show" {
            if let Some(n) = npc.and_then(|n| self.entity.npcs.get(&n)) {
                let (items, coin) = (n.loot_items.clone(), n.loot_coin);
                let head = format!(
                    "Loot | {} ({}) ID: {} Loottable ID: {}",
                    eq_db_repos::latin1_decode(&n.name),
                    n.id,
                    n.npc_type.npc_id,
                    n.npc_type.loottable_id
                );
                self.load_items(items.iter().map(|l| l.item_id).collect())
                    .await;
                if !items.is_empty() {
                    self.gm_msg(id, &head);
                }
                self.gap_b_query_loot(id, &items, coin, "");
            } else if let Some(c) = corpse.and_then(|c| self.entity.corpses.get(&c)) {
                let (items, coin) = (c.loot.items.clone(), c.loot.coin);
                let head = format!(
                    "Loot | Name: {} ID: {}",
                    eq_db_repos::latin1_decode(&crate::pod::cstr(&c.spawn.spawn.name)),
                    c.loot.npc_type_id
                );
                self.load_items(items.iter().map(|l| l.item_id).collect())
                    .await;
                if !items.is_empty() {
                    self.gm_msg(id, &head);
                }
                self.gap_b_query_loot(id, &items, coin, "Name: ");
            }
            return;
        }
        if sub == "add" {
            let Some(npc) = npc.filter(|_| sep.is_number(2)) else {
                self.gm_msg(id, usage);
                return;
            };
            let item_id = to_u32(&sep.a(2));
            let charges = if sep.is_number(3) {
                to_u32(&sep.a(3)) as u16
            } else {
                1
            };
            let equip = sep.argnum >= 4 && to_bool(&sep.a(4));
            let augs: [u32; 6] = std::array::from_fn(|i| {
                if sep.is_number(5 + i) {
                    to_u32(&sep.a(5 + i))
                } else {
                    0
                }
            });
            self.load_items(std::iter::once(item_id).chain(augs).collect())
                .await;
            let Some(item) = self.get_item(item_id) else {
                self.gm_msg(id, &format!("Item ID {item_id} could not be found"));
                return;
            };
            if let Some(n) = self.entity.npcs.get_mut(&npc) {
                crate::loot::npc_add_item(n, &item, charges, equip, augs);
            }
            // the link is the one of SharedDatabase::CreateItem's instance: it holds the augments
            // that exist, when the item takes augments at all
            let held: [u32; 6] = std::array::from_fn(|i| {
                if item.is_class_common() && self.get_item(augs[i]).is_some() {
                    augs[i]
                } else {
                    0
                }
            });
            let link = crate::inventory::item_link_augmented(&item, held, item.EvolvingItem != 0);
            let d = self.target_desc(id, Tgt::Npc(npc), false);
            self.gm_msg(id, &format!("Added {link} ({item_id}) to {d}."));
            return;
        }
        // money and remove are for NPCs
        let Some(npc) = npc else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let d = self.target_desc(id, Tgt::Npc(npc), false);
        if sub == "money" {
            if !sep.is_number(2) {
                self.gm_msg(id, usage);
                return;
            }
            let coin_arg = |i: usize| {
                if i == 2 || sep.is_number(i) {
                    to_int(&sep.a(i)).clamp(0, 65535) as u32
                } else {
                    0
                }
            };
            let coin = crate::loot::Coin {
                platinum: coin_arg(2),
                gold: coin_arg(3),
                silver: coin_arg(4),
                copper: coin_arg(5),
            };
            if let Some(n) = self.entity.npcs.get_mut(&npc) {
                n.loot_coin = coin;
            }
            let money = if coin.is_empty() {
                "no money".to_string()
            } else {
                crate::corpse::money(coin)
            };
            self.gm_msg(id, &format!("{d} now has {money}."));
            return;
        }
        // remove
        if sep.a(2).eq_ignore_ascii_case("all") {
            // NPC::GetLootList: the item ids, each once, in the order of the loot list
            let mut ids: Vec<u32> = Vec::new();
            for l in self
                .entity
                .npcs
                .get(&npc)
                .map_or(&[][..], |n| &n.loot_items)
            {
                if !ids.contains(&l.item_id) {
                    ids.push(l.item_id);
                }
            }
            self.load_items(ids.clone()).await;
            let mut total = 0;
            for item_id in ids {
                let count = self.gap_b_npc_count_item(npc, item_id);
                if let Some(n) = self.entity.npcs.get_mut(&npc) {
                    crate::loot::npc_remove_item(n, item_id, 0, 0);
                }
                let link = crate::inventory::item_link(self.get_item(item_id).as_deref());
                self.gm_msg(id, &format!("Removed {count} {link} ({item_id}) from {d}."));
                total += count;
            }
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
            return;
        }
        if !sep.is_number(2) {
            self.gm_msg(id, usage);
            return;
        }
        let item_id = to_u32(&sep.a(2));
        self.load_items(vec![item_id]).await;
        let count = self.gap_b_npc_count_item(npc, item_id);
        let link = crate::inventory::item_link(self.get_item(item_id).as_deref());
        if count == 0 {
            self.gm_msg(id, &format!("{d} does not have any {link} ({item_id})."));
            return;
        }
        if let Some(n) = self.entity.npcs.get_mut(&npc) {
            crate::loot::npc_remove_item(n, item_id, 0, 0);
        }
        self.gm_msg(id, &format!("Removed {count} {link} ({item_id}) from {d}."));
    }

    /// command_dzkickplayers (gm_commands/dzkickplayers.cpp): DynamicZone::DzKickPlayers on the
    /// caller's expedition (the leader removes everybody). Without an expedition nothing is said.
    async fn cmd_dzkickplayers(&mut self, id: u16) {
        self.dz_kick_players(id).await;
    }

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

impl Server {
    /// command_list (gm_commands/list.cpp): the corpses, doors, NPCs, objects or players of the zone,
    /// all or those whose name holds the search text, ordered by entity id. The Goto and Kill saylinks
    /// are plain text, like the other saylinks of this port. There are no bots here: "#list bots"
    /// finds none.
    fn cmd_list(&mut self, id: u16, sep: &Sep) {
        // (the sub command, search_type, unique_type)
        const KINDS: [(&str, &str, &str); 6] = [
            ("bots", "bot", "Bot ID"),
            ("corpses", "corpse", "Corpse ID"),
            ("doors", "door", "Door ID"),
            ("npcs", "NPC", "NPC ID"),
            ("objects", "object", "Object ID"),
            ("players", "player", "Character ID"),
        ];
        let sub = sep.a(1).to_lowercase();
        let Some(&(kind, search_type, unique_type)) =
            KINDS.iter().find(|k| sep.argnum > 0 && k.0 == sub)
        else {
            self.gm_msg(
                id,
                "Usage: #list [bots|corpses|doors|npcs|objects|players] [search]",
            );
            self.gm_msg(id, "Example: #list npcs (Blank for all)");
            return;
        };
        let can_kill = self.gm_can(id, "kill");
        let search = sep.a(2).to_lowercase();
        // (entity id, unique id, name) of every entity of the kind
        let text = |b: &[u8]| eq_db_repos::latin1_decode(b);
        let all: Vec<(u16, u32, String)> = match kind {
            "corpses" => self
                .entity
                .corpses
                .iter()
                .map(|(eid, c)| {
                    (
                        *eid,
                        c.player.as_ref().map_or(0, |p| p.db_id),
                        text(&crate::pod::cstr(&c.spawn.spawn.name)),
                    )
                })
                .collect(),
            "doors" => self
                .entity
                .doors
                .iter()
                .map(|(eid, d)| (*eid, u32::from(d.door_id), d.row.name.clone()))
                .collect(),
            "npcs" => self
                .entity
                .npcs
                .values()
                .map(|n| (n.id, n.npc_type.npc_id, text(&n.name)))
                .collect(),
            "objects" => self
                .entity
                .objects
                .iter()
                .map(|(eid, o)| (*eid, o.db_id, text(&crate::pod::cstr(&o.data.object_name))))
                .collect(),
            "players" => self
                .entity
                .clients
                .iter()
                .map(|(eid, c)| (*eid, c.character_id, text(&c.name)))
                .collect(),
            _ => Vec::new(),
        };
        let total = all.len();
        let mut found: Vec<(u16, u32, String)> = all
            .into_iter()
            .filter(|e| search.is_empty() || e.2.to_lowercase().contains(&search))
            .collect();
        let matching = if search.is_empty() {
            String::new()
        } else {
            format!(" matching '{search}'")
        };
        if found.is_empty() {
            self.gm_msg(id, &format!("Could not find any {search_type}{matching}."));
            return;
        }
        found.sort_by(|a, b| {
            if a.0 != 0 && b.0 != 0 {
                a.0.cmp(&b.0)
            } else {
                a.1.cmp(&b.1)
            }
        });
        let kill = can_kill && matches!(kind, "bots" | "npcs" | "players");
        for (entity_id, unique_id, name) in &found {
            let mut line = "| Goto".to_string();
            if *entity_id != 0 {
                line += &format!(" | ID {entity_id}");
            }
            if *unique_id != 0 {
                line += &format!(" | {unique_type} {unique_id}");
            }
            line += &format!(" | {name} |");
            if kill {
                line += " Kill |";
            }
            self.gm_msg(id, &line);
        }
        self.gm_msg(
            id,
            &format!(
                "Found {} {search_type}{}{matching}, {total} total.",
                found.len(),
                if found.len() != 1 { "s" } else { "" }
            ),
        );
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
    async fn aggrozone_puts_the_target_on_every_hate_list() {
        let (mut s, a, b) = gm();
        let n = npc(&mut s, "a_rat", [0.0; 4]);
        let m = npc(&mut s, "a_bat", [5.0, 0.0, 0.0, 0.0]);
        assert_eq!(
            run(&mut s, a, "#aggrozone 50").await,
            ["Aggroing zone on yourself."]
        );
        assert!(s.entity.npcs[&n].combat.hate.contains(a));
        assert!(s.entity.npcs[&m].combat.hate.contains(a));
        target(&mut s, a, b);
        assert_eq!(
            run(&mut s, a, "#aggrozone").await,
            [format!("Aggroing zone on Other ({b}).")]
        );
        assert!(s.entity.npcs[&n].combat.hate.contains(b));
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
    async fn zsave_and_the_recipe_switches_answer_without_a_database() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#zsave").await,
            ["Zone header failed to save."]
        );
        assert_eq!(
            run(&mut s, a, "#disablerecipe").await,
            ["Usage: #disablerecipe [Recipe ID]"]
        );
        assert_eq!(
            run(&mut s, a, "#enablerecipe 0").await,
            ["Usage: #enablerecipe [Recipe ID]"]
        );
        assert_eq!(
            run(&mut s, a, "#disablerecipe 12").await,
            ["Recipe ID 12 failed to be disabled."]
        );
        assert_eq!(
            run(&mut s, a, "#enablerecipe 12").await,
            ["Recipe ID 12 failed to be enabled."]
        );
    }

    #[tokio::test]
    async fn delpetition_and_shutdown() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#delpetition").await,
            ["Usage: #delpetition (petition number) Type #listpetition for a list"]
        );
        assert_eq!(
            run(&mut s, a, "#delpetition *").await,
            ["Usage: #delpetition (petition number) Type #listpetition for a list"]
        );
        s.command_dispatch(a, b"#delpetition 7", false).await;
        assert_eq!(
            said_typed(&mut s, a),
            [(
                CHAT_RED,
                "Attempting to delete petition number: 7".to_string()
            )]
        );
        assert_eq!(
            run(&mut s, a, "#shutdown").await,
            [
                "Using this command will shut down your current zone. Please confirm this is what you want to do."
            ]
        );
        assert!(run(&mut s, a, "#shutdown no").await.is_empty());
        assert!(s.deferred.is_empty());
        assert_eq!(
            run(&mut s, a, "#shutdown CONFIRM").await,
            ["Shutting down your current zone."]
        );
        assert!(matches!(s.deferred[..], [Deferred::ShutdownAll]));
    }

    #[tokio::test]
    async fn the_ldon_skill_commands_check_target_skill_and_range() {
        let (mut s, a, _) = gm();
        for cmd in ["#disarmtrap", "#sensetrap", "#picklock"] {
            assert_eq!(
                run(&mut s, a, cmd).await,
                ["You must target an NPC to use this command."]
            );
        }
        let n = npc(&mut s, "a_chest", [0.0; 4]);
        target(&mut s, a, n);
        assert_eq!(
            run(&mut s, a, "#disarmtrap").await,
            ["You do not have the Disarm Trap skill."]
        );
        assert_eq!(
            run(&mut s, a, "#sensetrap").await,
            ["You do not have the Sense Traps skill."]
        );
        assert_eq!(
            run(&mut s, a, "#picklock").await,
            ["You do not have the Pick Lock skill."]
        );
        // a class that can have the skills, with a value in each
        let max = s.rules.i("Character:MaxLevel").clamp(1, 255) as u8;
        let data = std::sync::Arc::make_mut(&mut s.combat_data);
        for skill in [SKILL_SENSE_TRAPS, SKILL_DISARM_TRAPS, SKILL_PICK_LOCK] {
            data.caps.insert((1, max, skill as u8), 200);
        }
        let c = s.entity.clients.get_mut(&a).unwrap();
        for skill in [SKILL_SENSE_TRAPS, SKILL_DISARM_TRAPS, SKILL_PICK_LOCK] {
            c.pp.skills[skill] = 200;
        }
        s.entity.npcs.get_mut(&n).unwrap().position = [900.0, 0.0, 0.0, 0.0];
        assert_eq!(
            run(&mut s, a, "#disarmtrap").await,
            ["a chest is too far away."]
        );
        assert_eq!(
            run(&mut s, a, "#picklock").await,
            [format!("a chest ({n}) is too far away.")]
        );
        // in range: a locked mechanical chest is picked (no base difficulty: the check cannot fail)
        s.rules.set("Adventure:LDoNBaseTrapDifficulty", "0");
        let x = s.entity.npcs.get_mut(&n).unwrap();
        x.position = [0.0; 4];
        x.class_ = crate::ldon::CLASS_LDON_TREASURE;
        x.ldon.locked = true;
        x.ldon.locked_skill = 1;
        x.ldon.trap_type = crate::ldon::LDON_TYPE_MECHANICAL;
        s.command_dispatch(a, b"#picklock", false).await;
        assert!(!s.entity.npcs[&n].ldon.locked);
        // #sensetrap out of range still senses (upstream has no return after the message)
        let x = s.entity.npcs.get_mut(&n).unwrap();
        x.position = [900.0, 0.0, 0.0, 0.0];
        x.ldon.trapped = true;
        x.ldon.detected = false;
        assert_eq!(
            run(&mut s, a, "#sensetrap").await,
            [format!("a chest ({n}) is too far away.")]
        );
        assert!(s.entity.npcs[&n].ldon.detected);
    }

    #[tokio::test]
    async fn the_account_commands_check_their_arguments_and_the_character() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#ipban").await, ["Usage: #ipban [IP]"]);
        // no database: the insert fails
        assert_eq!(
            run(&mut s, a, "#ipban 10.0.0.1").await,
            ["IP '10.0.0.1' has failed to be banned, the IP address may already be in the table."]
        );
        assert_eq!(
            run(&mut s, a, "#ban Other").await,
            ["Usage: #ban [Character Name] [Reason]"]
        );
        assert_eq!(
            run(&mut s, a, "#ban Nobody for a reason").await,
            ["Character Nobody does not exist."]
        );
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
            run(&mut s, a, "#suspend Other x").await,
            [
                "Usage: #suspend [Character Name] [Days] [Reason]",
                "Note: Specify 0 days to lift a suspension, reason is not required when removing a suspension"
            ]
        );
        assert_eq!(
            run(&mut s, a, "#suspend Nobody 3 bad").await,
            ["Character 'Nobody' does not exist."]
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
        assert_eq!(
            run(&mut s, a, "#revoke Other").await,
            ["Usage: #revoke [Character Name] [0|1]"]
        );
        assert_eq!(
            run(&mut s, a, "#revoke Nobody 1").await,
            ["Character Nobody does not exist."]
        );
    }

    #[test]
    fn the_world_packets_of_the_account_commands_have_the_cpp_layout() {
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
        assert_eq!(flag_update_packet(7, -2), [7, 0, 0, 0, 0xFE, 0xFF]);
        let r = revoke_packet(b"Admin", "Other", true);
        assert_eq!((r.len(), &r[64..69], r[128]), (129, &b"Other"[..], 1));
    }

    /// The (opcode, body) of the packets sent to the world.
    fn world_sent(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) -> Vec<(u16, Vec<u8>)> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|f| eq_servertalk::parse_message(&f[5..]).map(|(op, d)| (op, d.to_vec())))
            .collect()
    }

    #[tokio::test]
    async fn zonebootup_and_zoneshutdown_send_the_state_change_to_the_world() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#zonebootup 3").await,
            ["Usage: #zonebootup [Zone Server ID] [Zone ID|Zone Short Name] [Instance ID]"]
        );
        // no world link
        assert_eq!(
            run(&mut s, a, "#zonebootup 3 qeynos2").await,
            ["World server disconnected."]
        );
        assert_eq!(
            run(&mut s, a, "#zoneshutdown zone qeynos2").await,
            ["World server disconnected."]
        );
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        assert_eq!(
            run(&mut s, a, "#zonebootup 3 nosuchzone").await,
            ["Zone '3' does not exist."]
        );
        assert!(
            run(&mut s, a, "#zonebootup 3 qeynos2 static 9")
                .await
                .is_empty()
        );
        let sent = world_sent(&mut rx);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, crate::servertalk::OP_ZONE_BOOTUP);
        let p = &sent[0].1;
        assert_eq!(p.len(), 75);
        assert_eq!(&p[..11], [3, 0, 0, 0, 2, 0, 0, 0, 9, 0, 1]);
        assert_eq!(&p[11..17], b"Admin\0");
        // #zoneshutdown
        assert_eq!(
            run(&mut s, a, "#zoneshutdown").await,
            [
                "Usage: #zoneshutdown instance [Instance ID]",
                "Usage: #zoneshutdown zone [Zone ID|Zone Short Name]"
            ]
        );
        assert_eq!(run(&mut s, a, "#zoneshutdown both 1").await.len(), 2);
        assert_eq!(
            run(&mut s, a, "#zoneshutdown zone nosuchzone").await,
            ["Zone 'zone' does not exist."]
        );
        // no database: no instance exists
        assert_eq!(
            run(&mut s, a, "#zoneshutdown instance 12").await,
            ["Instance ID '12' does not exist."]
        );
        assert_eq!(
            run(&mut s, a, "#zoneshutdown zone 2").await,
            ["Attempting to shut down North Qeynos (ID 2)."]
        );
        let sent = world_sent(&mut rx);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, crate::servertalk::OP_ZONE_SHUTDOWN);
        assert_eq!(&sent[0].1[..11], [0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&sent[0].1[11..17], b"Admin\0");
    }

    #[tokio::test]
    async fn worldwide_sends_spells_messages_and_moves_to_the_world() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, a, _) = gm();
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 10);
        sp.name = "Test Bolt".into();
        sp.formula.effect_id = [254; 12];
        s.spells.insert_for_test(sp);
        s.spells.records = 11;
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        assert_eq!(run(&mut s, a, "#worldwide").await.len(), 5);
        assert_eq!(run(&mut s, a, "#worldwide dance").await.len(), 5);
        assert_eq!(
            run(&mut s, a, "#worldwide cast").await,
            [WORLDWIDE_USAGE[0].1]
        );
        assert_eq!(
            run(&mut s, a, "#worldwide remove 999").await,
            ["Spell ID 999 could not be found."]
        );
        assert_eq!(
            run(&mut s, a, "#worldwide message").await,
            [WORLDWIDE_USAGE[1].1]
        );
        assert_eq!(
            run(&mut s, a, "#worldwide move nosuchzone").await,
            ["Zone ID 0 could not be found."]
        );
        assert_eq!(
            run(&mut s, a, "#worldwide moveinstance x").await,
            [WORLDWIDE_USAGE[3].1]
        );
        assert!(world_sent(&mut rx).is_empty());
        // a cast tells everybody unless the message is disabled
        assert_eq!(
            run(&mut s, a, "#worldwide cast 10").await,
            ["World Wide Cast Spell | Spell: Test Bolt (10)"]
        );
        let sent = world_sent(&mut rx);
        let ops: Vec<u16> = sent.iter().map(|p| p.0).collect();
        assert_eq!(ops, [crate::czww::OP_WW_SPELL, crate::czww::OP_WW_MESSAGE]);
        let m = crate::czww::parse(sent[1].0, &sent[1].1).unwrap();
        assert_eq!(
            m.what,
            What::Message {
                typ: 15,
                text: "[SYSTEM] A GM has cast [Test Bolt] world-wide!".into()
            }
        );
        assert_eq!(m.who, Who::Status { min: 0, max: 0 });
        run(&mut s, a, "#worldwide cast 10 1").await;
        let sent = world_sent(&mut rx);
        assert_eq!(sent.len(), 1);
        assert_eq!(
            crate::czww::parse(sent[0].0, &sent[0].1).unwrap().what,
            What::Spell {
                cast: true,
                spell_id: 10
            }
        );
        assert_eq!(
            run(&mut s, a, "#worldwide remove 10").await,
            ["World Wide Remove Spell | Spell: Test Bolt (10)"]
        );
        assert_eq!(
            crate::czww::parse(crate::czww::OP_WW_SPELL, &world_sent(&mut rx)[0].1)
                .unwrap()
                .what,
            What::Spell {
                cast: false,
                spell_id: 10
            }
        );
        assert!(
            run(&mut s, a, "#worldwide message hello all")
                .await
                .is_empty()
        );
        assert_eq!(
            crate::czww::parse(crate::czww::OP_WW_MESSAGE, &world_sent(&mut rx)[0].1)
                .unwrap()
                .what,
            What::Message {
                typ: 0,
                text: "hello all".into()
            }
        );
        assert_eq!(
            run(&mut s, a, "#worldwide move qeynos2").await,
            ["World Wide Zone | Zone: North Qeynos (qeynos2) ID: 2"]
        );
        assert_eq!(
            run(&mut s, a, "#worldwide moveinstance 7").await,
            ["World Wide Zone Instance | Instance ID: 7"]
        );
        let sent = world_sent(&mut rx);
        assert_eq!(
            sent.iter().map(|p| p.0).collect::<Vec<_>>(),
            [crate::czww::OP_WW_MOVE, crate::czww::OP_WW_MOVE]
        );
        assert!(matches!(
            crate::czww::parse(sent[0].0, &sent[0].1).unwrap().what,
            What::MoveZone { zone, .. } if zone == "qeynos2"
        ));
        assert!(matches!(
            crate::czww::parse(sent[1].0, &sent[1].1).unwrap().what,
            What::MoveInstance { instance_id: 7, .. }
        ));
    }

    #[tokio::test]
    async fn merchantshop_and_raidloot() {
        let (mut s, a, _) = gm();
        let n = npc(&mut s, "a_guard", [0.0; 4]);
        assert_eq!(
            run(&mut s, a, "#merchantshop open").await,
            ["You must target a merchant."]
        );
        target(&mut s, a, n);
        assert_eq!(
            run(&mut s, a, "#merchantshop open").await,
            ["You must target a merchant."]
        );
        s.entity.npcs.get_mut(&n).unwrap().class_ = 41;
        assert_eq!(
            run(&mut s, a, "#merchantshop").await,
            [
                "#merchantshop close - Close your targeted merchant's shop",
                "#merchantshop open - Open your targeted merchant's shop"
            ]
        );
        assert_eq!(run(&mut s, a, "#merchantshop shut").await.len(), 2);
        assert_eq!(
            run(&mut s, a, "#merchantshop close").await,
            [format!("Closed shop for a guard ({n}).")]
        );
        assert!(!s.entity.npcs[&n].merchant_open);
        assert_eq!(
            run(&mut s, a, "#merchantshop OPEN").await,
            [format!("Opened shop for a guard ({n}).")]
        );
        assert!(s.entity.npcs[&n].merchant_open);
        // #raidloot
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
    async fn roambox_dbspawn2_and_modifynpcstat() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#roambox set 100").await,
            ["You need a valid NPC target for this command"]
        );
        let n = npc(&mut s, "a_rat", [10.0, 20.0, 0.0, 0.0]);
        target(&mut s, a, n);
        assert_eq!(
            run(&mut s, a, "#roambox").await,
            [
                "#roambox remove - Remove a roambox from an NPC",
                "#roambox set [Box Size] [Delay] - Set a roambox for an NPC"
            ]
        );
        s.command_dispatch(a, b"#roambox set 100", false).await;
        assert_eq!(
            said_typed(&mut s, a),
            [(CHAT_RED, "NPC needs a valid SpawnGroup!".to_string())]
        );
        s.entity.npcs.get_mut(&n).unwrap().spawn_group_id = 44;
        assert_eq!(run(&mut s, a, "#roambox move").await.len(), 2);
        assert_eq!(
            run(&mut s, a, "#roambox set").await,
            ["Box size must be greater than 0."]
        );
        // no database: no row changed
        assert_eq!(
            run(&mut s, a, "#roambox set 100 5000").await,
            [format!("Failed to set roambox for a rat ({n}).")]
        );
        assert_eq!(
            run(&mut s, a, "#roambox remove").await,
            [format!(
                "Roambox has been removed from a rat ({n}) on spawn group ID 44."
            )]
        );
        // #dbspawn2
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
        // #modifynpcstat
        let out = run(&mut s, a, "#modifynpcstat").await;
        assert_eq!(out.len(), 47);
        assert_eq!(out[0], "Usage: #modifynpcstat [Stat] [Value]");
        assert_eq!(
            out[1],
            "Usage: #modifynpcstat _int [Value] - Modifies an NPC's Intelligence"
        );
        assert_eq!(
            out[46],
            "Usage: #modifynpcstat wis [Value] - Modifies an NPC's Wisdom"
        );
        assert!(MODIFY_NPC_STATS.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(run(&mut s, a, "#modifynpcstat ac").await.len(), 47);
        assert_eq!(
            run(&mut s, a, "#modifynpcstat luck 5").await,
            ["Stat 'luck' does not exist."]
        );
        assert_eq!(
            run(&mut s, a, "#modifynpcstat ac 250").await,
            [
                format!("Stat Modified | Target: a rat ({n})"),
                "Stat Modified | Stat: Armor Class (ac) Value: 250".to_string()
            ]
        );
        assert_eq!(s.entity.npcs[&n].npc_type.combat.ac, 250);
        assert_eq!(
            s.quest_prox.npc_vars[&(n, "modify_stat_ac".to_string())],
            "250"
        );
        // a stat this port's NPCs do not have
        assert_eq!(
            run(&mut s, a, "#modifynpcstat wis 90").await,
            ["Stat Wisdom (wis) is not ported: nothing was changed."]
        );
        target(&mut s, a, a);
        assert_eq!(
            run(&mut s, a, "#modifynpcstat ac 1").await,
            ["You must target an NPC to use this command."]
        );
    }

    fn known_items(s: &mut Server, items: &[(u32, &str)]) {
        use eq_rof2::structs::emu::ItemData;
        let mut src = crate::item_data::DbItems::default();
        for (item_id, name) in items {
            let mut d: ItemData = eq_rof2::pod::zeroed();
            d.ID = *item_id;
            crate::pod::strcpy(&mut d.Name, name.as_bytes());
            src.insert(d);
        }
        s.items.source = Box::new(src);
    }

    #[tokio::test]
    async fn npcloot_changes_and_shows_the_loot_of_an_npc() {
        let (mut s, a, b) = gm();
        known_items(&mut s, &[(500, "Rusty Sword"), (501, "Shiny Gem")]);
        let none = ["You must target an NPC or a Corpse to use this command."];
        assert_eq!(run(&mut s, a, "#npcloot show").await, none);
        target(&mut s, a, b);
        assert_eq!(run(&mut s, a, "#npcloot show").await, none);
        let n = npc(&mut s, "a_rat", [0.0; 4]);
        target(&mut s, a, n);
        let usage: Vec<&str> = NPCLOOT_USAGE.iter().map(|u| u.1).collect();
        assert_eq!(run(&mut s, a, "#npcloot").await, usage);
        assert_eq!(run(&mut s, a, "#npcloot steal 500").await, usage);
        // nothing to show yet
        assert!(run(&mut s, a, "#npcloot show").await.is_empty());
        // add
        assert_eq!(run(&mut s, a, "#npcloot add sword").await, [usage[0]]);
        assert_eq!(
            run(&mut s, a, "#npcloot add 999").await,
            ["Item ID 999 could not be found"]
        );
        let sword = crate::inventory::item_link(s.get_item(500).as_deref());
        let gem = crate::inventory::item_link(s.get_item(501).as_deref());
        assert!(sword.contains("Rusty Sword"));
        assert_eq!(
            run(&mut s, a, "#npcloot add 500 3").await,
            [format!("Added {sword} (500) to a rat ({n}).")]
        );
        // an augment that exists is on the link, one that does not is not
        let out = run(&mut s, a, "#npcloot add 500 1 0 501 999").await;
        let item = s.get_item(500).unwrap();
        let with_gem = crate::inventory::item_link_augmented(&item, [501, 0, 0, 0, 0, 0], false);
        assert_ne!(with_gem, sword);
        assert_eq!(out, [format!("Added {with_gem} (500) to a rat ({n}).")]);
        let loot = &s.entity.npcs[&n].loot_items;
        assert_eq!(
            loot.iter()
                .map(|l| (l.item_id, l.charges))
                .collect::<Vec<_>>(),
            [(500, 3), (500, 1)]
        );
        assert_eq!(loot[1].augs, [501, 999, 0, 0, 0, 0]);
        // money
        assert_eq!(run(&mut s, a, "#npcloot money lots").await, [usage[1]]);
        assert_eq!(
            run(&mut s, a, "#npcloot money 1 2 0 70000").await,
            [format!(
                "a rat ({n}) now has 1 platinum, 2 gold, and 65,535 copper."
            )]
        );
        let name = String::from_utf8_lossy(&s.entity.npcs[&n].name).into_owned();
        let loot_aug = crate::inventory::item_link_augmented(&item, [501, 999, 0, 0, 0, 0], false);
        assert_eq!(
            run(&mut s, a, "#npcloot show").await,
            [
                format!("Loot | {name} ({n}) ID: 0 Loottable ID: 0"),
                format!("Item 1 | {sword} (500) Amount: 3"),
                format!("Item 2 | {loot_aug} (500)"),
                "Money | 1 platinum, 2 gold, and 65,535 copper".to_string()
            ]
        );
        assert_eq!(
            run(&mut s, a, "#npcloot money 0").await,
            [format!("a rat ({n}) now has no money.")]
        );
        assert!(s.entity.npcs[&n].loot_coin.is_empty());
        // remove: the first entry goes, the count is the one of all entries (as upstream)
        assert_eq!(run(&mut s, a, "#npcloot remove").await, [usage[2]]);
        assert_eq!(
            run(&mut s, a, "#npcloot remove 501").await,
            [format!("a rat ({n}) does not have any {gem} (501).")]
        );
        assert_eq!(
            run(&mut s, a, "#npcloot remove 500").await,
            [format!("Removed 4 {sword} (500) from a rat ({n}).")]
        );
        assert_eq!(s.entity.npcs[&n].loot_items.len(), 1);
        assert_eq!(
            run(&mut s, a, "#npcloot remove ALL").await,
            [
                format!("Removed 1 {sword} (500) from a rat ({n})."),
                format!("1 Item removed from a rat ({n}).")
            ]
        );
        assert_eq!(
            run(&mut s, a, "#npcloot remove all").await,
            [format!("a rat ({n}) has no items to remove.")]
        );
    }

    #[tokio::test]
    async fn npcloot_shows_the_loot_of_a_corpse() {
        let (mut s, a, _) = gm();
        known_items(&mut s, &[(500, "Rusty Sword")]);
        let mut loot = crate::corpse::CorpseLoot::empty(20, 0);
        loot.npc_type_id = 77;
        loot.items.push(crate::loot::LootItem {
            charges: 2,
            ..crate::loot::LootItem::new(500)
        });
        // an item the database does not have is not listed
        loot.items.push(crate::loot::LootItem::new(999));
        loot.coin.gold = 3;
        let mut spawn: crate::structs::emu::NewSpawn_Struct = crate::pod::zeroed();
        crate::pod::strcpy(&mut spawn.spawn.name, b"a_rat's_corpse900");
        s.entity.corpses.insert(
            900,
            crate::death::Corpse {
                position: [0.0; 4],
                spawn,
                decay: crate::timer::Timer::new(600_000),
                loot,
                player: None,
            },
        );
        target(&mut s, a, 900);
        let sword = crate::inventory::item_link(s.get_item(500).as_deref());
        assert_eq!(
            run(&mut s, a, "#npcloot show").await,
            [
                "Loot | Name: a_rat's_corpse900 ID: 77".to_string(),
                format!("Item 1 | Name: {sword} (500) Amount: 2"),
                "Money | 3 gold".to_string()
            ]
        );
        // a corpse's loot is only shown
        assert_eq!(
            run(&mut s, a, "#npcloot add 500").await,
            [NPCLOOT_USAGE[0].1]
        );
        for line in ["#npcloot money 1", "#npcloot remove all"] {
            assert_eq!(
                run(&mut s, a, line).await,
                ["You must target an NPC to use this command."]
            );
        }
    }

    #[tokio::test]
    async fn dzkickplayers_and_mysql() {
        let (mut s, a, _) = gm();
        // no expedition: nothing happens
        assert!(run(&mut s, a, "#dzkickplayers").await.is_empty());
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

    #[tokio::test]
    async fn list_shows_the_entities_of_the_zone() {
        let (mut s, a, b) = gm();
        let usage = [
            "Usage: #list [bots|corpses|doors|npcs|objects|players] [search]",
            "Example: #list npcs (Blank for all)",
        ];
        assert_eq!(run(&mut s, a, "#list").await, usage);
        assert_eq!(run(&mut s, a, "#list pets").await, usage);
        for (line, what) in [
            ("#list bots", "bot"),
            ("#list corpses", "corpse"),
            ("#list doors", "door"),
            ("#list npcs", "NPC"),
            ("#list objects", "object"),
        ] {
            assert_eq!(
                run(&mut s, a, line).await,
                [format!("Could not find any {what}.")]
            );
        }
        assert_eq!(
            run(&mut s, a, "#list npcs Rat").await,
            ["Could not find any NPC matching 'rat'."]
        );
        let rat = npc(&mut s, "a_rat", [0.0; 4]);
        let bat = npc(&mut s, "a_bat", [0.0; 4]);
        let name =
            |s: &Server, n: u16| String::from_utf8_lossy(&s.entity.npcs[&n].name).into_owned();
        let kill = if s.gm_can(a, "kill") { " Kill |" } else { "" };
        assert_eq!(
            run(&mut s, a, "#list npcs").await,
            [
                format!("| Goto | ID {rat} | {} |{kill}", name(&s, rat)),
                format!("| Goto | ID {bat} | {} |{kill}", name(&s, bat)),
                "Found 2 NPCs, 2 total.".to_string()
            ]
        );
        assert_eq!(
            run(&mut s, a, "#list NPCS Bat").await,
            [
                format!("| Goto | ID {bat} | {} |{kill}", name(&s, bat)),
                "Found 1 NPC matching 'bat', 2 total.".to_string()
            ]
        );
        // players carry their character id
        s.cl(b).unwrap().character_id = 42;
        assert_eq!(
            run(&mut s, a, "#list players oth").await,
            [
                format!("| Goto | ID {b} | Character ID 42 | Other |{kill}"),
                "Found 1 player matching 'oth', 2 total.".to_string()
            ]
        );
        // a corpse has no Kill link; a NPC's corpse has no corpse id
        let mut spawn: crate::structs::emu::NewSpawn_Struct = crate::pod::zeroed();
        crate::pod::strcpy(&mut spawn.spawn.name, b"a_rat's_corpse900");
        s.entity.corpses.insert(
            900,
            crate::death::Corpse {
                position: [0.0; 4],
                spawn,
                decay: crate::timer::Timer::new(600_000),
                loot: crate::corpse::CorpseLoot::empty(20, 0),
                player: None,
            },
        );
        assert_eq!(
            run(&mut s, a, "#list corpses").await,
            [
                "| Goto | ID 900 | a_rat's_corpse900 |",
                "Found 1 corpse, 1 total."
            ]
        );
    }
}
