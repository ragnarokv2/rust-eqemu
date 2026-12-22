//! The #find sub commands that read the database or the zone's tables (zone/gm_commands/find/):
//! faction, task, aa, currency, emote, recipe, account, character. Saylinks are plain text here
//! ("X" stands for an item link, as in #find item).

use crate::Server;
use crate::db::cell;
use crate::gmcmd::{Sep, commify, to_int};
use crate::item_data::ItemDataExt;

impl Server {
    /// `c->Admin() >= GetCommandStatus(command)`
    pub(crate) fn gm_can(&self, id: u16, command: &str) -> bool {
        self.gm_commands
            .status_of(command)
            .is_some_and(|s| self.entity.clients.get(&id).is_some_and(|c| c.admin >= s))
    }

    pub(crate) async fn run_find_data(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "FindFaction" => self.find_faction(id, sep),
            "FindTask" => self.find_task(id, sep),
            "FindAA" => self.find_aa(id, sep),
            "FindCurrency" => self.find_currency(id, sep).await,
            "FindEmote" => self.find_emote(id, sep).await,
            "FindRecipe" => self.find_recipe(id, sep).await,
            "FindAccount" => self.find_account(id, sep).await,
            "FindCharacter" => self.find_character(id, sep).await,
            "FindBot" => self.find_bot(id, sep).await,
            _ => return false,
        }
        true
    }

    /// The ending of the searches that stop at 50: the max line or the count
    fn find_end(&mut self, id: u16, found: u32, sep: &Sep, one: &str, many: &str, max: &str) {
        if found == 50 {
            self.gm_msg(
                id,
                &format!("50 {max} found matching '{}', max reached.", sep.plus(2)),
            );
        } else {
            self.gm_msg(
                id,
                &format!(
                    "{found} {one}{} found matching '{}'.",
                    if found != 1 { many } else { "" },
                    sep.plus(2)
                ),
            );
        }
    }

    fn find_faction(&mut self, id: u16, sep: &Sep) {
        let names = self.combat_data.faction_names.clone();
        // GetFactionName: ids 1..=max_faction; the search stops below the highest id
        let name = |i: i32| names.get(&i).filter(|n| !n.is_empty()).cloned();
        if sep.is_number(2) {
            let fid = to_int(&sep.a(2));
            match (fid > 0).then(|| name(fid as i32)).flatten() {
                Some(n) => self.gm_msg(id, &format!("Faction {fid} | {n}")),
                None => self.gm_msg(id, &format!("Faction ID {fid} was not found.")),
            }
            return;
        }
        let needle = sep.plus(2).to_lowercase();
        let max = names.keys().copied().max().unwrap_or(0);
        let mut found = 0;
        for fid in 1..max {
            let Some(n) = name(fid) else { continue };
            if !n.to_lowercase().contains(&needle) {
                continue;
            }
            self.gm_msg(id, &format!("Faction {fid} | {n}"));
            found += 1;
            if found == 50 {
                break;
            }
        }
        self.find_end(id, found, sep, "Faction", "s", "Factions");
    }

    fn find_task(&mut self, id: u16, sep: &Sep) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            self.gm_msg(
                id,
                "This command cannot be used while the Task system is disabled.",
            );
            return;
        }
        let can_assign = self.gm_can(id, "task");
        if sep.is_number(2) {
            let tid = u32::try_from(to_int(&sep.a(2)).max(0)).unwrap_or(0);
            let n = self.tasks.get_task_name(tid);
            if n.is_empty() {
                self.gm_msg(id, &format!("Task ID {tid} was not found."));
            } else {
                self.gm_msg(id, &format!("Task {tid} | {n}"));
            }
            return;
        }
        let needle = sep.plus(2).to_lowercase();
        let mut tasks: Vec<(u32, String)> = self
            .tasks
            .tasks
            .iter()
            .map(|(i, t)| (*i, t.title.clone()))
            .collect();
        tasks.sort();
        let mut found = 0;
        for (tid, title) in tasks {
            if !title.to_lowercase().contains(&needle) {
                continue;
            }
            let links = if can_assign {
                " | Assign | Complete | Uncomplete"
            } else {
                ""
            };
            self.gm_msg(id, &format!("Task {tid} | {title}{links}"));
            found += 1;
            if found == 50 {
                break;
            }
        }
        if found == 50 {
            self.gm_msg(
                id,
                &format!(
                    "50 Tasks were found matching '{}', max reached.",
                    sep.plus(2)
                ),
            );
        } else {
            self.find_end(id, found, sep, "Task", "s", "Tasks");
        }
    }

    /// Zone::GetAAName
    pub(crate) fn aa_name(&self, aa_id: i32) -> String {
        let Some(aa) = self.zone.as_ref().map(|z| z.aa.clone()) else {
            return String::new();
        };
        if aa_id == 0 {
            return String::new();
        }
        let Some(a) = aa.ranks.get(&aa_id).and_then(|r| r.ability) else {
            return String::new();
        };
        if let Some(ab) = aa.abilities.get(&a) {
            return ab.name.clone();
        }
        aa.abilities
            .values()
            .find(|b| b.first_rank_id == aa_id)
            .map(|b| b.name.clone())
            .unwrap_or_default()
    }

    fn find_aa(&mut self, id: u16, sep: &Sep) {
        if sep.is_number(2) {
            let aid = to_int(&sep.a(2)) as i32;
            let n = self.aa_name(aid);
            if n.is_empty() {
                self.gm_msg(id, &format!("AA ID {aid} was not found."));
            } else {
                self.gm_msg(id, &format!("AA {aid} | {n}"));
            }
            return;
        }
        let needle = sep.plus(2).to_lowercase();
        let ordered: std::collections::BTreeSet<i32> = self
            .zone
            .as_ref()
            .map(|z| z.aa.abilities.values().map(|a| a.first_rank_id).collect())
            .unwrap_or_default();
        let mut found = 0;
        for aid in ordered {
            let n = self.aa_name(aid);
            if n.is_empty() || !n.to_lowercase().contains(&needle) {
                continue;
            }
            self.gm_msg(id, &format!("AA {aid} | {n}"));
            found += 1;
            if found == 50 {
                break;
            }
        }
        if found == 50 {
            self.gm_msg(
                id,
                &format!("50 AAs were found matching '{}', max reached.", sep.plus(2)),
            );
        } else {
            self.find_end(id, found, sep, "AA", "s", "AAs");
        }
    }

    async fn find_currency(&mut self, id: u16, sep: &Sep) {
        let can_summon = self.gm_can(id, "summonitem");
        let rows = self
            .db
            .raw(&format!(
                "SELECT id, item_id FROM {} ORDER BY id",
                self.db.t("alternate_currency")
            ))
            .await;
        let cur: Vec<(u32, u32)> = rows
            .iter()
            .filter_map(|r| Some((cell(r, 0)?.parse().ok()?, cell(r, 1)?.parse().ok()?)))
            .collect();
        self.load_items(cur.iter().map(|c| c.1).collect()).await;
        let line = |s: &Server, cid: u32, item: u32| {
            let (name, stack) = s
                .get_item(item)
                .map_or((String::new(), 1), |i| (i.name(), i.StackSize));
            let summon = if can_summon {
                format!(" | Summon (#summonitem {item} {stack})")
            } else {
                String::new()
            };
            format!("Currency {cid} | X {name}{summon}")
        };
        if sep.is_number(2) {
            let item = u32::try_from(to_int(&sep.a(2)).max(0)).unwrap_or(0);
            let Some((cid, _)) = cur.iter().find(|c| c.1 == item) else {
                self.gm_msg(
                    id,
                    &format!("There is no currency with an item ID of {item}."),
                );
                return;
            };
            if self.get_item(item).is_none() {
                self.gm_msg(id, &format!("Item ID {item} does not exist."));
                return;
            }
            let l = line(self, *cid, item);
            self.gm_msg(id, &l);
            return;
        }
        let needle = sep.plus(2).to_lowercase();
        let mut found = 0;
        for (cid, item) in cur {
            let Some(name) = self.get_item(item).map(|i| i.name()) else {
                continue;
            };
            if !name.to_lowercase().contains(&needle) {
                continue;
            }
            let l = line(self, cid, item);
            self.gm_msg(id, &l);
            found += 1;
            if found == 50 {
                break;
            }
        }
        if found == 50 {
            self.gm_msg(
                id,
                &format!(
                    "50 Currencies found matching '{}', max reached.",
                    sep.plus(2)
                ),
            );
        } else {
            self.find_end(id, found, sep, "Currenc", "ies", "Currencies");
        }
    }

    async fn find_emote(&mut self, id: u16, sep: &Sep) {
        let rows = self
            .db
            .raw(&format!(
                "SELECT emoteid, event_, type, `text` FROM {} ORDER BY emoteid, event_",
                self.db.t("npc_emotes")
            ))
            .await;
        let num =
            |r: &[Option<Vec<u8>>], i| cell(r, i).and_then(|v| v.parse().ok()).unwrap_or(0u32);
        // GetEmoteEventTypeName / GetEmoteTypeName: empty outside their ranges
        let event_name = |e: u32| {
            [
                "Leave Combat",
                "Enter Combat",
                "On Death",
                "After Death",
                "Hailed",
                "Killed PC",
                "Killed NPC",
                "On Spawn",
                "On Despawn",
            ]
            .get((e as usize).wrapping_sub(1))
            .copied()
            .unwrap_or("")
        };
        let type_name = |t: u32| {
            ["Say", "Emote", "Shout", "Proximity"]
                .get((t as usize).wrapping_sub(1))
                .copied()
                .unwrap_or("")
        };
        let by_id = sep.is_number(2);
        let want = u32::try_from(to_int(&sep.a(2)).max(0)).unwrap_or(0);
        let needle = sep.plus(2);
        let needle_lc = needle.to_lowercase();
        let mut found = 0;
        for r in &rows {
            let (eid, ev, ty) = (num(r, 0), num(r, 1), num(r, 2));
            let text = cell(r, 3).unwrap_or_default();
            let hit = if by_id {
                eid == want
            } else {
                text.to_lowercase().contains(&needle_lc)
            };
            if !hit {
                continue;
            }
            self.gm_msg(
                id,
                &format!(
                    "Emote {eid} | Event: {} ({ev}) Type: {} ({ty})",
                    event_name(ev),
                    type_name(ty)
                ),
            );
            self.gm_msg(id, &format!("Emote {eid} | Text: {text}"));
            found += 1;
            if found == 50 {
                break;
            }
        }
        let what = if by_id { "matching ID" } else { "matching" };
        let shown = if by_id { want.to_string() } else { needle };
        if found == 50 {
            self.gm_msg(
                id,
                &format!("50 Emotes shown {what} '{shown}', max reached."),
            );
        } else {
            self.gm_msg(
                id,
                &format!(
                    "{found} Emote{} found {what} '{shown}'.",
                    if found != 1 { "s" } else { "" }
                ),
            );
        }
    }

    async fn find_recipe(&mut self, id: u16, sep: &Sep) {
        let t = self.db.t("tradeskill_recipe");
        let can_view = self.gm_can(id, "viewrecipe");
        let view = |rid: &str| {
            if can_view {
                format!(" | View (#viewrecipe {rid})")
            } else {
                String::new()
            }
        };
        if sep.is_number(2) {
            let rid = u32::from(to_int(&sep.a(2)) as u16);
            let rows = self
                .db
                .raw(&format!("SELECT id, `name` FROM {t} WHERE id = {rid}"))
                .await;
            let Some(r) = rows
                .first()
                .filter(|r| cell(r, 0).is_some_and(|v| v != "0"))
            else {
                self.gm_msg(id, &format!("Recipe ID {rid} could not be found."));
                return;
            };
            let name = cell(r, 1).unwrap_or_default();
            self.gm_msg(
                id,
                &format!("Recipe {rid} | {name}{}", view(&rid.to_string())),
            );
            return;
        }
        let needle = sep.plus(2).to_lowercase();
        let rows = self
            .db
            .raw(&format!(
                "SELECT id, `name` FROM {t} WHERE LOWER(`name`) LIKE '%{}%' ORDER BY `id` ASC",
                eq_db_repos::escape(&needle)
            ))
            .await;
        if rows.is_empty() {
            self.gm_msg(
                id,
                &format!("No recipes were found matching '{}'.", sep.plus(2)),
            );
            return;
        }
        let mut found = 0;
        for r in &rows {
            let rid = cell(r, 0).unwrap_or_default();
            let shown = commify(rid.parse::<i64>().unwrap_or(0));
            self.gm_msg(
                id,
                &format!(
                    "Recipe {shown} | {}{}",
                    cell(r, 1).unwrap_or_default(),
                    view(&rid)
                ),
            );
            // the C++ checks the count before it counts: a 51st line comes out
            if found == 50 {
                break;
            }
            found += 1;
        }
        self.find_end(id, found, sep, "Recipe", "s", "Recipes");
    }

    async fn find_account(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #find account [Character Name]");
            self.gm_msg(
                id,
                "Note: Used to print the account ID and name of the account a character belongs to.",
            );
            return;
        }
        let name = sep.a(2);
        if !self.gm_saves_written(id).await {
            return;
        }
        let rows = self
            .db
            .raw(&format!(
                "SELECT id, account_id FROM {} WHERE `name` = '{}' LIMIT 1",
                self.db.t("character_data"),
                eq_db_repos::escape(&name)
            ))
            .await;
        let Some(r) = rows.first() else {
            self.gm_msg(id, &format!("Character '{name}' does not exist."));
            return;
        };
        let aid = cell(r, 1).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        let acct = self
            .db
            .raw(&format!(
                "SELECT id, `name` FROM {} WHERE id = {aid}",
                self.db.t("account"),
            ))
            .await;
        match acct.first() {
            Some(a) => self.gm_msg(
                id,
                &format!(
                    "Account {} ({}) owns the character {name}.",
                    cell(a, 1).unwrap_or_default(),
                    cell(a, 0).unwrap_or_default()
                ),
            ),
            None => self.gm_msg(
                id,
                &format!("Character '{name}' is not attached to an account."),
            ),
        }
    }

    /// `FindBot` (gm_commands/find/find_bot.cpp). As upstream, an empty answer prints "No bots found" and
    /// still goes on to the "0 Bots found" line.
    async fn find_bot(&mut self, id: u16, sep: &Sep) {
        let t = self.db.t("bot_data");
        if !self.gm_saves_written(id).await {
            return;
        }
        if sep.is_number(2) {
            let bid = u32::try_from(to_int(&sep.a(2)).max(0)).unwrap_or(0);
            let rows = self
                .db
                .raw(&format!(
                    "SELECT bot_id, `name` FROM {t} WHERE bot_id = {bid}"
                ))
                .await;
            match rows.first() {
                Some(r) => self.gm_msg(
                    id,
                    &format!("Bot ID {bid} | {}", cell(r, 1).unwrap_or_default()),
                ),
                None => self.gm_msg(id, &format!("Bot ID {bid} does not exist or is invalid.")),
            }
            return;
        }
        let needle = sep.plus(2).to_lowercase();
        let rows = self
            .db
            .raw(&format!(
                "SELECT bot_id, `name` FROM {t} WHERE LOWER(`name`) LIKE '%{}%' AND `name` NOT LIKE '%-deleted-%' ORDER BY `bot_id` ASC LIMIT 50",
                eq_db_repos::escape(&needle)
            ))
            .await;
        if rows.is_empty() {
            self.gm_msg(id, &format!("No bots found matching '{}'.", sep.plus(2)));
        }
        let mut found = 0;
        for r in &rows {
            let shown = commify(cell(r, 0).and_then(|v| v.parse().ok()).unwrap_or(0));
            self.gm_msg(
                id,
                &format!("Bot ID {shown} | {}", cell(r, 1).unwrap_or_default()),
            );
            found += 1;
            if found == 50 {
                break;
            }
        }
        if found == 50 {
            self.gm_msg(
                id,
                &format!("50 Bots found matching '{}', max reached.", sep.plus(2)),
            );
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "{found} Bot{} found matching '{}'.",
                if found != 1 { "s" } else { "" },
                sep.plus(2)
            ),
        );
    }

    async fn find_character(&mut self, id: u16, sep: &Sep) {
        let t = self.db.t("character_data");
        if !self.gm_saves_written(id).await {
            return;
        }
        if sep.is_number(2) {
            let cid = u32::try_from(to_int(&sep.a(2)).max(0)).unwrap_or(0);
            let rows = self
                .db
                .raw(&format!("SELECT id, `name` FROM {t} WHERE id = {cid}"))
                .await;
            match rows.first() {
                Some(r) => self.gm_msg(
                    id,
                    &format!("Character ID {cid} | {}", cell(r, 1).unwrap_or_default()),
                ),
                None => self.gm_msg(
                    id,
                    &format!("Character ID {cid} does not exist or is invalid."),
                ),
            }
            return;
        }
        let needle = sep.plus(2).to_lowercase();
        let rows = self
            .db
            .raw(&format!(
                "SELECT id, `name` FROM {t} WHERE LOWER(`name`) LIKE '%{}%' AND `name` NOT LIKE '%-deleted-%' ORDER BY `id` ASC LIMIT 50",
                eq_db_repos::escape(&needle)
            ))
            .await;
        if rows.is_empty() {
            self.gm_msg(
                id,
                &format!("No characters found matching '{}'.", sep.plus(2)),
            );
            return;
        }
        let mut found = 0;
        for r in &rows {
            let shown = commify(cell(r, 0).and_then(|v| v.parse().ok()).unwrap_or(0));
            self.gm_msg(
                id,
                &format!("Character ID {shown} | {}", cell(r, 1).unwrap_or_default()),
            );
            found += 1;
            if found == 50 {
                break;
            }
        }
        self.find_end(id, found, sep, "Character", "s", "Characters");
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
    async fn faction_task_and_aa_finds() {
        let (mut s, id) = gm();
        std::sync::Arc::make_mut(&mut s.combat_data)
            .faction_names
            .insert(1, "Guards of Qeynos".into());
        std::sync::Arc::make_mut(&mut s.combat_data)
            .faction_names
            .insert(2, "Guards of Freeport".into());
        std::sync::Arc::make_mut(&mut s.combat_data)
            .faction_names
            .insert(3, "Last One".into());
        assert_eq!(
            run(&mut s, id, "#find faction 2").await,
            ["Faction 2 | Guards of Freeport"]
        );
        assert_eq!(
            run(&mut s, id, "#find faction 9").await,
            ["Faction ID 9 was not found."]
        );
        // the highest id is not searched (the C++ loop stops below it)
        assert_eq!(
            run(&mut s, id, "#find faction guards").await,
            [
                "Faction 1 | Guards of Qeynos",
                "Faction 2 | Guards of Freeport",
                "2 Factions found matching 'guards'."
            ]
        );
        assert_eq!(
            run(&mut s, id, "#find faction last").await,
            ["0 Factions found matching 'last'."]
        );
        s.rules.set("TaskSystem:EnableTaskSystem", "false");
        assert_eq!(
            run(&mut s, id, "#find task rats").await,
            ["This command cannot be used while the Task system is disabled."]
        );
        s.rules.set("TaskSystem:EnableTaskSystem", "true");
        assert_eq!(
            run(&mut s, id, "#find task 5").await,
            ["Task ID 5 was not found."]
        );
        assert_eq!(
            run(&mut s, id, "#find task rats").await,
            ["0 Tasks found matching 'rats'."]
        );
        assert_eq!(
            run(&mut s, id, "#find aa 5").await,
            ["AA ID 5 was not found."]
        );
        assert_eq!(run(&mut s, id, "#find account").await.len(), 2);
    }
}
