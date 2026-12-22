//! #peqzone (zone/gm_commands/peqzone.cpp, upstream 1d9cb5c).

use crate::Server;
use crate::client::ZoneMode;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;

impl Server {
    pub(crate) async fn run_command_rest5(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_peqzone" => self.cmd_peqzone(id, sep).await,
            "command_task" => self.cmd_task(id, sep).await,
            "command_nudge" => self.cmd_nudge(id, sep),
            "command_enablerecipe" => self.cmd_recipe_enabled(id, sep, true).await,
            "command_disablerecipe" => self.cmd_recipe_enabled(id, sep, false).await,
            "command_acceptrules" => self.cmd_acceptrules(id).await,
            _ => return false,
        }
        true
    }

    /// Client::LoadPEQZoneFlags / HasPEQZoneFlag, read when asked
    async fn has_peq_zone_flag(&self, id: u16, zone_id: u32) -> bool {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return false;
        };
        let sql = format!(
            "SELECT zone_id FROM `{}` WHERE id = {cid} AND zone_id = {zone_id} LIMIT 1",
            self.db.t("character_peqzone_flags")
        );
        !self.db.raw(&sql).await.is_empty()
    }

    async fn cmd_peqzone(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(
                id,
                "Usage: #peqzone [Zone ID] or #peqzone [Zone Short Name]",
            );
            return;
        }
        const P_TIMER_PEQZONE_REUSE: u32 = 900;
        let now = crate::unix_now() as u32;
        let reuse = self.rules.i("Zone:PEQZoneReuseTime");
        if reuse != 0 {
            let Some(c) = self.cl(id) else { return };
            let left = c.ptimers.remaining(P_TIMER_PEQZONE_REUSE, now);
            if !c.ptimers.expired(P_TIMER_PEQZONE_REUSE, false, now) {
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
        let hp_ratio = self.rules.i("Zone:PEQZoneHPRatio");
        let (hp, max) = (
            self.entity.clients.get(&id).map_or(0, |c| c.combat_hp()),
            self.gm_max_hp(Tgt::Client(id)),
        );
        if (hp as f32) * 100.0 / (max.max(1) as f32) < hp_ratio as f32 {
            self.gm_msg(
                id,
                &format!("You cannot use this command with less than {hp_ratio}% health."),
            );
            return;
        }
        // IsInvisible(c) is not checked: the port keeps no invisibility state of its own
        let busy = self.entity.clients.get_mut(&id).is_some_and(|c| {
            c.buffs.rooted
                || c.combat.stun.active()
                || c.buffs.mezzed
                || c.combat.auto_attack
                || c.gminvul
        });
        if busy {
            self.gm_msg(
                id,
                "You cannot use this command in your current state. Settle down and wait.",
            );
            return;
        }
        let zone_id = if sep.is_number(1) {
            to_int(&sep.a(1)) as u16 as u32
        } else {
            self.store.zone_id(&sep.a(1)) as u16 as u32
        };
        let short = self.store.zone_name(zone_id).map(str::to_string);
        let long = self
            .store
            .zone_long_name(zone_id)
            .unwrap_or_default()
            .to_string();
        let Some(short) = short.filter(|_| zone_id != 0) else {
            self.gm_msg(id, &format!("No zones were found matching '{}'.", sep.a(1)));
            return;
        };
        let flag = self
            .store
            // Database::GetPEQZone
            .zone_with_fallback(&self.rules, zone_id, 0)
            .map_or(0, |z| z.peqzone);
        if flag == 0 {
            self.gm_msg(
                id,
                &format!("You cannot use this command to enter {long} ({short})."),
            );
            return;
        } else if flag == 2 && !self.has_peq_zone_flag(id, zone_id).await {
            self.gm_msg(
                id,
                &format!(
                    "You do not have the required PEQZone flag to use this command to enter {long} ({short})."
                ),
            );
            return;
        }
        let here = self.zone.as_ref().map_or(0, |z| z.zone_id);
        if zone_id == here {
            let d = self
                .zone
                .as_ref()
                .map(|z| z.description())
                .unwrap_or_default();
            self.gm_msg(id, &format!("You are already in {d}."));
            return;
        }
        if self.rules.b("Zone:UsePEQZoneDebuffs") {
            for rule in ["Zone:PEQZoneDebuff1", "Zone:PEQZoneDebuff2"] {
                let spell = self.rules.i(rule) as u16;
                self.spell_on_target(id, id, spell).await;
            }
        }
        if reuse != 0
            && let Some(c) = self.cl(id)
        {
            c.ptimers.start(P_TIMER_PEQZONE_REUSE, reuse as u32, now);
        }
        // Client::MoveZone(short name): ProcessMovePC with ignore_restrictions 3, the safe coordinates
        self.zone_pc(id, zone_id, 0, [0.0; 4], 3, ZoneMode::ZoneToSafeCoords);
    }

    /// #task: assign, complete, update, show, reload and reloadall. uncomplete, purgetimers and sharedpurge
    /// are `task_sub_rest` (gmcmd_rest30.rs). The saylinks of the usage are
    /// plain text. A failed completion cannot be told here, so the "Failed to complete" answer is not sent.
    async fn cmd_task(&mut self, id: u16, sep: &Sep) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            self.gm_msg(
                id,
                "This command cannot be used while the Task system is disabled.",
            );
            return;
        }
        const USAGE: [&str; 17] = [
            "Syntax: #task [subcommand]",
            "------------------------------------------------",
            "# Task System Commands",
            "------------------------------------------------",
            "--- [#task show] List active tasks for a client",
            "--- update <task_id> <activity_id> [count] | Updates task",
            "--- assign <task_id> | Assigns task to client",
            "--- complete <task_id> | Completes a task if a client has it assigned to them",
            "--- uncomplete <task_id> | Uncompletes a task if a client has completed it",
            "--- [#task reloadall] Reload all Task information from the database",
            "--- [#task reload task] <task_id> Reload Task and Activity information for a single task",
            "--- [#task reload lists] Reload goal/reward list information",
            "--- [#task reload sets] Reload task set information",
            "--- [#task purgetimers] Purges targeted characters task timers",
            "------------------------------------------------",
            "# Shared Task System Commands",
            "--- [#task sharedpurge] Purges all active Shared Tasks in memory and database ",
        ];
        let arguments = sep.argnum;
        let sub = sep.a(1).to_lowercase();
        let known = [
            "assign",
            "complete",
            "purgetimers",
            "reload",
            "reloadall",
            "sharedpurge",
            "show",
            "uncomplete",
            "update",
        ];
        if arguments == 0 || !known.contains(&sub.as_str()) {
            for m in USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let d = self.target_desc(id, Tgt::Client(t), false);
        let num = |i: usize| to_int(&sep.a(i)) as u32;
        match sub.as_str() {
            "assign" => {
                let task_id = num(2);
                if task_id != 0 {
                    self.handle_assign_task(t, 0, task_id, false).await;
                    let name = self.tasks.get_task_name(task_id);
                    self.gm_msg(id, &format!("Assigned {name} (ID {task_id}) to {d}."));
                }
            }
            "complete" if sep.is_number(2) => {
                let task_id = num(2);
                if task_id == 0 {
                    self.gm_msg(id, "Invalid task ID specified.");
                    return;
                }
                let name = self.tasks.get_task_name(task_id);
                if self
                    .entity
                    .clients
                    .get(&t)
                    .is_some_and(|c| c.tasks.is_task_active(task_id))
                {
                    // Client::CompleteTask: every activity to its goal, which completes the task
                    Box::pin(self.client_complete_task(t, task_id)).await;
                    self.gm_msg(
                        id,
                        &format!("Successfully completed {name} (ID {task_id}) for {d}."),
                    );
                } else {
                    let you = self.target_desc(id, Tgt::Client(t), true);
                    self.gm_msg(
                        id,
                        &format!(
                            "{you} {} not have not {name} (ID {task_id}) assigned to them.",
                            if id == t { "do" } else { "does" }
                        ),
                    );
                }
            }
            "update" if arguments >= 3 && sep.is_number(2) && sep.is_number(3) => {
                let (task_id, activity_id) = (num(2), num(3));
                let mut count = 1;
                if arguments == 4 && sep.is_number(4) {
                    count = to_int(&sep.a(4)) as i32;
                    if count <= 0 {
                        count = 1;
                    }
                }
                let name = self.tasks.get_task_name(task_id);
                self.gm_msg(
                    id,
                    &format!(
                        "Updating {name} (ID {task_id}), activity {activity_id} with a count of {count} for {d}."
                    ),
                );
                // the C++ updates the caller's own tasks (`c->UpdateTaskActivity`), not the target's
                self.update_task_activity(id, task_id, activity_id as usize, count)
                    .await;
            }
            "reloadall" => {
                self.gm_msg(id, "Attempting to reload tasks.");
                let _ = self.load_tasks().await;
                self.gm_msg(id, "Successfully reloaded tasks.");
            }
            "reload" if arguments >= 2 => {
                let what = sep.a(2).to_lowercase();
                if what == "sets" {
                    self.gm_msg(id, "Attempting to reload task sets.");
                    let _ = self.load_tasks().await;
                    self.gm_msg(id, "Successfully reloaded task sets.");
                } else if what == "task" && arguments == 3 && sep.is_number(3) {
                    let task_id = num(3);
                    if task_id != 0 {
                        let name = self.tasks.get_task_name(task_id);
                        self.gm_msg(id, &format!("Attempting to reload {name} (ID {task_id})."));
                        let _ = self.load_tasks().await;
                        let name = self.tasks.get_task_name(task_id);
                        self.gm_msg(id, &format!("Successfully reloaded {name} (ID {task_id})."));
                    }
                }
            }
            "show" => self.task_show(id, t),
            "uncomplete" | "purgetimers" | "sharedpurge" => {
                self.task_sub_rest(id, t, &sub, sep).await
            }
            _ => {}
        }
    }

    /// #nudge x=1 y=2 z=3 h=4: the target, an NPC or a client, moves by the offsets (GMMove).
    fn cmd_nudge(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(id, "Usage: #nudge [x=float] [y=float] [z=float] [h=float]");
            self.gm_msg(
                id,
                "Note: Partial or mixed arguments allowed, example #nudge x=5.0.",
            );
            return;
        }
        let Some(target) = self.gm_target(id) else {
            self.gm_msg(id, "You must have a target to use this command.");
            return;
        };
        let moving = match target {
            Tgt::Npc(n) => self.entity.npcs.get(&n).is_some_and(|x| x.moving),
            Tgt::Client(c) => self.entity.clients.get(&c).is_some_and(|x| x.moving),
        };
        if moving {
            self.gm_msg(id, "This command requires a stationary target.");
            return;
        }
        let mut off = [0.0f32; 4];
        for i in 1..=4usize {
            let a = sep.a(i);
            let Some((key, val)) = a.split_once('=') else {
                continue;
            };
            if val.is_empty() {
                continue;
            }
            let slot = match key.as_bytes().first() {
                Some(b'x') => 0,
                Some(b'y') => 1,
                Some(b'z') => 2,
                Some(b'h') => 3,
                _ => continue,
            };
            off[slot] = crate::gmcmd::to_float(val);
        }
        let cur = self.gm_position(target);
        let new = [
            cur[0] + off[0],
            cur[1] + off[1],
            cur[2] + off[2],
            cur[3] + off[3],
        ];
        match target {
            Tgt::Npc(n) => self.gm_move_npc(n, new),
            Tgt::Client(c) => self.gm_move_client(c, new),
        }
        let d = self.target_desc(id, target, false);
        self.gm_msg(
            id,
            &format!(
                "Nudging {d} to {:.2}, {:.2}, {:.2}, {:.2} with offsets of {:.2}, {:.2}, {:.2}, {:.2}.",
                new[0], new[1], new[2], new[3], off[0], off[1], off[2], off[3]
            ),
        );
    }

    /// #enablerecipe / #disablerecipe. Kept C++ bug: ZoneDatabase::EnableRecipe and DisableRecipe return
    /// `false` after a successful UPDATE (the `return RowsAffected() > 0` sits under `if (!Success())`), so
    /// the answer always says "failed to be".
    async fn cmd_recipe_enabled(&mut self, id: u16, sep: &Sep, enable: bool) {
        let word = if enable {
            "enablerecipe"
        } else {
            "disablerecipe"
        };
        let recipe_id = if sep.argnum > 0 && sep.is_number(1) {
            to_int(&sep.a(1)) as u32
        } else {
            0
        };
        if recipe_id == 0 {
            self.gm_msg(id, &format!("Usage: #{word} [Recipe ID]"));
            return;
        }
        let sql = format!(
            "UPDATE {} SET enabled = {} WHERE id = {recipe_id}",
            self.db.t("tradeskill_recipe"),
            u8::from(enable)
        );
        if !self.gm_write(id, &sql).await {
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "Recipe ID {recipe_id} failed to be {}.",
                if enable { "enabled" } else { "disabled" }
            ),
        );
    }

    async fn cmd_acceptrules(&mut self, id: u16) {
        let Some(account) = self.entity.clients.get(&id).map(|c| c.account_id) else {
            return;
        };
        let t = self.db.t("account");
        let flag = self
            .db
            .raw(&format!("SELECT rulesflag FROM {t} WHERE id = {account}"))
            .await
            .first()
            .and_then(|r| r[0].clone())
            .is_some_and(|v| v != b"0");
        if flag {
            self.gm_msg(id, "You have already agreed to the rules.");
            return;
        }
        if !self
            .gm_write(
                id,
                &format!("UPDATE {t} SET rulesflag = 1 WHERE id = {account}"),
            )
            .await
        {
            return;
        }
        // AppearanceType::Animation, Animation::Standing
        self.send_appearance(id, 14, 100, true);
        self.gm_msg(id, "It is recorded you have agreed to the rules.");
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn peqzone_usage_and_unknown_zone() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#peqzone").await,
            ["Usage: #peqzone [Zone ID] or #peqzone [Zone Short Name]"]
        );
        assert!(!run(&mut s, a, "#task").await.is_empty());
        assert_eq!(run(&mut s, a, "#nudge").await.len(), 2);
        assert_eq!(
            run(&mut s, a, "#nudge x=1").await,
            ["You must have a target to use this command."]
        );
        assert_eq!(
            run(&mut s, a, "#enablerecipe").await,
            ["Usage: #enablerecipe [Recipe ID]"]
        );
        assert_eq!(
            run(&mut s, a, "#disablerecipe 5").await,
            ["Recipe ID 5 failed to be disabled."]
        );
        // the test GM has no health, so the health rule answers first
        assert_eq!(
            run(&mut s, a, "#peqzone qeynos").await,
            ["You cannot use this command with less than 75% health."]
        );
    }
}
