//! GM commands of the gap list, part B (zone/gm_commands/*.cpp) - upstream 1d9cb5c. On the dispatcher of
//! gmcmd.rs and the helpers of gmcmd_cmds.rs; each command keeps the upstream usage text and answers.
//!
//! Ported here: aggrozone, fleeinfo, zsave, delpetition, shutdown, disarmtrap, sensetrap, picklock,
//! disablerecipe, enablerecipe, ipban, ban, delacct, suspend, suspendmulti, revoke.

use eq_db_repos::escape;
use eq_db_repos::repo::query_affected;
use eq_db_repos::tables::account::Account;

use crate::Server;
use crate::gmcmd::{Sep, to_int};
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
}
