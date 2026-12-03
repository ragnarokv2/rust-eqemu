//! GM commands of the gap list, part C (zone/gm_commands/*.cpp) - upstream 1d9cb5c. On the dispatcher of
//! gmcmd.rs and the helpers of gmcmd_cmds.rs; each command keeps the upstream usage text and answers.
//!
//! `#rules` (rules.cpp with the RuleManager functions of common/rulesys.cpp) and `#worldshutdown`
//! (worldshutdown.cpp).
//!
//! Differences from upstream: the rule table here has no notes, so `#rules store` and `#rules setdb`
//! leave the `notes` column of a row they update alone and insert a new row with empty notes; the
//! values they write are escaped.
//!
//! Not ported: `#zone_shard` (zone sharding is not ported), `#path` (the debug commands of the
//! pathfinder), `#hotfix`, `#load_shared_memory` and `#apply_shared_memory` (there is no shared
//! memory here), `#guild`, `#advnpcspawn`, `#tune`, `#invsnapshot`, `#task`, `#bugs`, `#parcels`,
//! `#door`, `#object` and `#evolvingitems`.

use eq_db_repos::tables::rule_sets::RuleSets;
use eq_db_repos::tables::rule_values::RuleValues;
use eq_db_repos::tables::variables::Variables;
use eq_db_repos::{Repo, escape};

use crate::Server;
use crate::czww::{Msg, What, Who};
use crate::db::ok;
use crate::gmcmd::{Sep, to_int};
use crate::inventory::chat_color;
use crate::servertalk::OP_SHUTDOWN_ALL;

/// Chat::System
const CHAT_SYSTEM: u32 = 335;

/// The expansion rules `_SaveRule` never writes.
fn never_saved(name: &str) -> bool {
    name.eq_ignore_ascii_case("World:UseClientBasedExpansionSettings")
        || name.eq_ignore_ascii_case("World:ExpansionSettings")
}

impl Server {
    /// The commands of this file. False = not one of them.
    pub(crate) async fn run_command_gap_c(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_rules" => self.cmd_rules(id, sep).await,
            "command_worldshutdown" => self.cmd_worldshutdown(id, sep),
            _ => return false,
        }
        true
    }

    /// SendRuleSubCommands
    fn rules_usage(&mut self, id: u16) {
        for l in [
            "Usage: #rules listsets - List available rule sets",
            "Usage: #rules current - gives the name of the ruleset currently running in this zone",
            "Usage: #rules reload - Reload the selected ruleset in this zone",
            "Usage: #rules switch [Ruleset Name] - Change the selected ruleset and load it",
            "Usage: #rules load [Ruleset Name] - Load a ruleset in just this zone without changing the selected set",
            "Usage: #rules store [Ruleset Name] - Store the running ruleset as the specified name",
            "Usage: #rules reset - Reset all rules to their default values",
            "Usage: #rules get [Rule] - Get the specified rule's local value",
            "Usage: #rules set [Rule) [Value] - Set the specified rule to the specified value locally only",
            "Usage: #rules setdb [Rule] [Value] - Set the specified rule to the specified value locally and in the DB",
            "Usage: #rules list [Category Name] - List all rules in the specified category (or all categiries if omitted)",
            "Usage: #rules values [Category Name] - List the value of all rules in the specified category",
        ] {
            self.gm_msg(id, l);
        }
    }

    /// RuleSetsRepository::GetRuleSetID: -1 when there is no such set (or the query failed)
    async fn rule_set_id(&self, name: &str) -> i32 {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            let sets: Repo<RuleSets> = db.repo();
            sets.get_rule_set_id(&mut c, name).await
        }
        .await;
        r.unwrap_or(-1)
    }

    /// RuleManager::_SaveRule for each of `names`, into the active rule set
    async fn save_rules(&self, names: &[&str]) {
        let db = self.db.clone();
        let set = self.rules.active_ruleset;
        let values: Vec<(&str, String)> = names
            .iter()
            .filter(|n| !never_saved(n))
            .filter_map(|n| Some((*n, self.rules.saved_text(n)?)))
            .collect();
        let r = async {
            let mut c = db.conn().await?;
            let repo: Repo<RuleValues> = db.repo();
            for (name, value) in values {
                let filter = format!("ruleset_id = {set} AND rule_name = '{name}' LIMIT 1");
                if repo.get_where(&mut c, &filter).await?.is_empty() {
                    let e = RuleValues {
                        ruleset_id: set as u8,
                        rule_name: name.to_string(),
                        rule_value: value,
                        notes: String::new(),
                    };
                    repo.insert_one(&mut c, e).await?;
                } else {
                    let sql = format!(
                        "UPDATE {} SET rule_value = '{}' WHERE ruleset_id = {set} AND rule_name = '{name}'",
                        db.t("rule_values"),
                        escape(&value)
                    );
                    eq_db_repos::repo::query_affected(&mut c, &sql).await?;
                }
            }
            Ok(())
        }
        .await;
        ok(r, "SaveRule");
    }

    /// RuleManager::SaveRules: into the named set (found or created, and then the active one), or
    /// into the active one for an empty name.
    async fn save_rule_set(&mut self, name: &str) {
        if !name.is_empty() && self.rules.active_name != name {
            let mut set = self.rule_set_id(name).await;
            if set < 0 {
                let db = self.db.clone();
                let r = async {
                    let mut c = db.conn().await?;
                    let sets: Repo<RuleSets> = db.repo();
                    sets.create_new_rule_set(&mut c, name).await
                }
                .await;
                set = r.unwrap_or(-1);
            }
            if set == -1 {
                return;
            }
            self.rules.active_ruleset = set;
            self.rules.active_name = name.to_string();
        }
        let names = self.rules.list("").unwrap_or_default();
        self.save_rules(&names).await;
    }

    /// Database::SetVariable: the variable must exist; its row is updated (a row that already holds
    /// the value is inserted again, which the unique name refuses) and the variables are loaded again.
    async fn set_variable(&mut self, name: &str, value: &str) -> bool {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            let repo: Repo<Variables> = db.repo();
            let l = repo
                .get_where(&mut c, &format!("`varname` = '{}'", escape(name)))
                .await?;
            let Some(mut v) = l.into_iter().next() else {
                return Ok(false);
            };
            v.value = value.to_string();
            if repo.update_one(&mut c, &v).await? > 0 {
                return Ok(true);
            }
            let e = Variables {
                varname: name.to_string(),
                value: value.to_string(),
                ..Default::default()
            };
            Ok(repo.insert_one(&mut c, e).await.is_ok_and(|e| e.id != 0))
        }
        .await;
        if !ok(r, "SetVariable") {
            return false;
        }
        self.vars = self.db.load_variables().await;
        true
    }

    /// command_rules
    async fn cmd_rules(&mut self, id: u16, sep: &Sep) {
        let arguments = sep.argnum;
        if arguments == 0 {
            self.rules_usage(id);
            return;
        }
        let (sub, a2, a3) = (sep.a(1).to_ascii_lowercase(), sep.a(2), sep.a(3));
        let active = |s: &Server| (s.rules.active_name.clone(), s.rules.active_ruleset);
        match sub.as_str() {
            "current" => {
                let (name, set) = active(self);
                self.gm_msg(id, &format!("Currently running Rule Set {name} ({set})."));
            }
            "listsets" => {
                // ListRulesets: "default" as 0, then the table (an empty table is a failure)
                let db = self.db.clone();
                let r = async {
                    let mut c = db.conn().await?;
                    db.repo::<RuleSets>().all(&mut c).await
                }
                .await;
                let l = r.unwrap_or_default();
                if l.is_empty() {
                    self.gm_msg(id, "Failed to list Rule Sets!");
                    return;
                }
                let mut m = std::collections::BTreeMap::from([(0i32, "default".to_string())]);
                for e in l {
                    m.insert(i32::from(e.ruleset_id), e.name);
                }
                self.gm_msg(id, "Available Rule Sets:");
                for (set, name) in &m {
                    self.gm_msg(id, &format!("Rule Set {name} ({set})"));
                }
                // upstream never counts them
                self.gm_msg(id, "There are 0 available Rule Sets.");
            }
            "reload" => {
                let (name, _) = active(self);
                self.load_rules(&name, true).await;
                let (name, set) = active(self);
                self.gm_msg(
                    id,
                    &format!("Active Rule Set {name} ({set}) has been reloaded."),
                );
            }
            "switch" | "load" => {
                let set = self.rule_set_id(&a2).await;
                if set < 0 {
                    self.gm_msg(
                        id,
                        &format!("Rule Set '{a2}' does not exist or is invalid."),
                    );
                    return;
                }
                if sub == "switch" && !self.set_variable("RuleSet", &a2).await {
                    self.gm_msg(
                        id,
                        "Failed to update variables table to change selected Rule Set.",
                    );
                    return;
                }
                self.load_rules(&a2, true).await;
                if sub == "switch" {
                    // upstream hands the fmt placeholders to the printf Message: they stay as they are
                    self.gm_msg(
                        id,
                        "The selected ruleset has been changed to {} ({}) and reloaded locally.",
                    );
                } else {
                    self.gm_msg(id, &format!("Loaded Rule Set {a2} ({set}) locally."));
                }
            }
            "store" => match arguments {
                1 => {
                    self.save_rule_set("").await;
                    self.gm_msg(id, "Rules saved.");
                }
                2 => {
                    self.save_rule_set(&a2).await;
                    // read after the save, as upstream does: the stored set is the active one by now
                    let before = self.rules.active_ruleset;
                    let set = self.rule_set_id(&a2).await;
                    if set < 0 {
                        self.gm_msg(id, "Unable to query Rule Set ID after store.");
                    } else {
                        self.gm_msg(id, &format!("Stored rules as Rule Set {a2} ({set})."));
                        if before != set {
                            self.gm_msg(
                                id,
                                &format!("Rule Set {a2} ({set}) is now active locally."),
                            );
                        }
                    }
                }
                _ => self.rules_usage(id),
            },
            "reset" => {
                self.rules.reset_running();
                let (name, set) = active(self);
                self.gm_msg(
                    id,
                    &format!("Rule Set {name} ({set}) has been set to defaults."),
                );
            }
            "get" => {
                if arguments != 2 {
                    self.rules_usage(id);
                    return;
                }
                let m = match self.rules.text(&a2) {
                    Some(v) => format!("{a2} has a value of {v}."),
                    None => format!("Unable to find rule '{a2}'."),
                };
                self.gm_msg(id, &m);
            }
            "set" | "setdb" => {
                if arguments != 3 {
                    self.rules_usage(id);
                    return;
                }
                if !self.rules.set_running(&a2, &a3) {
                    self.gm_msg(
                        id,
                        &format!("Failed to modify Rule {a2} to a value of {a3}."),
                    );
                    return;
                }
                if sub == "setdb" {
                    self.save_rules(&[a2.as_str()]).await;
                    self.gm_msg(
                        id,
                        &format!("Rule {a2} modified locally and in database to a value of {a3}."),
                    );
                } else {
                    self.gm_msg(
                        id,
                        &format!("Rule {a2} modified locally to a value of {a3}."),
                    );
                }
            }
            "list" if arguments == 1 => {
                let l = self.rules.categories();
                self.gm_msg(id, "Rule Categories:");
                for (i, e) in l.iter().enumerate() {
                    self.gm_msg(id, &format!("Rule Category {} | {e}", i + 1));
                }
                let n = l.len();
                self.gm_msg(
                    id,
                    &format!(
                        "There {} {n} available Rule Categor{}.",
                        if n != 1 { "are" } else { "is" },
                        if n != 1 { "ies" } else { "y" }
                    ),
                );
            }
            "list" | "values" => {
                if arguments != 2 {
                    self.rules_usage(id);
                    return;
                }
                let category = if a2 == "all" { String::new() } else { a2 };
                let Some(l) = self.rules.list(&category) else {
                    self.gm_msg(id, "Failed to list rules!");
                    return;
                };
                let values = sub == "values";
                self.gm_msg(
                    id,
                    &format!(
                        "Rule{} in {category} Category:",
                        if values { " Values" } else { "s" }
                    ),
                );
                let mut n = 0;
                for e in l {
                    let line = if values {
                        let Some(v) = self.rules.text(e) else {
                            continue;
                        };
                        format!("Rule {} | Name: {e} Value: {v}", n + 1)
                    } else {
                        format!("Rule {} | {e}", n + 1)
                    };
                    n += 1;
                    self.gm_msg(id, &line);
                }
                self.gm_msg(
                    id,
                    &format!(
                        "There {} {n} available Rule{} in the {category} Category.",
                        if n != 1 { "are" } else { "is" },
                        if n != 1 { "s" } else { "" }
                    ),
                );
            }
            _ => self.rules_usage(id),
        }
    }

    /// command_worldshutdown: ServerOP_ShutdownAll to the world, with `WorldShutDown_Struct` (time
    /// and interval in milliseconds; both 0 stops a scheduled shutdown) or empty for now.
    fn cmd_worldshutdown(&mut self, id: u16, sep: &Sep) {
        if !self.world.connected() {
            self.gm_msg(id, "Error: World server is disconnected.");
            return;
        }
        // WorldWideMessage: to every status
        let everyone = |typ: u32, text: String| Msg {
            who: Who::Status { min: 0, max: 0 },
            what: What::Message { typ, text },
        };
        let packet = |time: u32, interval: u32| {
            let mut p = time.wrapping_mul(1000).to_le_bytes().to_vec();
            p.extend(interval.wrapping_mul(1000).to_le_bytes());
            p
        };
        let (time, interval) = (to_int(&sep.a(1)) as u32, to_int(&sep.a(2)) as u32);
        let sub = sep.a(1);
        if sep.is_number(1) && sep.is_number(2) && time > 0 && interval > 0 {
            let minutes = time / 60;
            self.send_cz_ww(&everyone(
                CHAT_SYSTEM,
                format!("[SYSTEM] World will be shutting down in {minutes} minutes."),
            ));
            self.gm_msg(
                id,
                &format!(
                    "World will be shutting down in {minutes} minutes, notifying every {interval} seconds"
                ),
            );
            self.world.send(OP_SHUTDOWN_ALL, &packet(time, interval));
        } else if sub.eq_ignore_ascii_case("now") {
            self.send_cz_ww(&everyone(
                chat_color::YELLOW,
                "[SYSTEM] World is shutting down now.".into(),
            ));
            self.gm_msg(id, "World is shutting down now.");
            self.world.send(OP_SHUTDOWN_ALL, &[]);
        } else if sub.eq_ignore_ascii_case("disable") {
            self.gm_msg(id, "World shutdown has been aborted.");
            self.world.send(OP_SHUTDOWN_ALL, &packet(0, 0));
        } else {
            for l in [
                "#worldshutdown - Shuts down the server and all zones.",
                "Usage: #worldshutdown now - Shuts down the server and all zones immediately.",
                "Usage: #worldshutdown disable - Stops the server from a previously scheduled shut down.",
                "Usage: #worldshutdown [timer] [interval] - Shuts down the server and all zones after [timer] seconds and notifies players every [interval] seconds.",
            ] {
                self.gm_msg(id, l);
            }
        }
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

    #[tokio::test(flavor = "current_thread")]
    async fn rules_are_read_listed_set_and_reset_without_a_database() {
        let (mut s, id) = gm();
        s.rules.active_name = "default".into();
        s.command_dispatch(id, b"#rules", false).await;
        let usage = said(&mut s, id);
        assert_eq!(usage.len(), 12);
        assert_eq!(
            usage[0],
            "Usage: #rules listsets - List available rule sets"
        );
        s.command_dispatch(id, b"#rules nothing", false).await;
        assert_eq!(said(&mut s, id).len(), 12);

        s.command_dispatch(id, b"#rules current", false).await;
        assert_eq!(
            said(&mut s, id),
            ["Currently running Rule Set default (0)."]
        );

        s.command_dispatch(id, b"#rules get Character:MaxLevel", false)
            .await;
        s.command_dispatch(id, b"#rules get Nope:Nothing", false)
            .await;
        s.command_dispatch(id, b"#rules get", false).await;
        let l = said(&mut s, id);
        assert_eq!(l[0], "Character:MaxLevel has a value of 65.");
        assert_eq!(l[1], "Unable to find rule 'Nope:Nothing'.");
        assert_eq!(l.len(), 2 + 12, "a missing argument shows the usage");

        s.command_dispatch(id, b"#rules set Character:MaxLevel 70", false)
            .await;
        s.command_dispatch(id, b"#rules set Nope:Nothing 1", false)
            .await;
        s.command_dispatch(id, b"#rules set World:ExpansionSettings 1", false)
            .await;
        assert_eq!(
            said(&mut s, id),
            [
                "Rule Character:MaxLevel modified locally to a value of 70.",
                "Failed to modify Rule Nope:Nothing to a value of 1.",
                "Failed to modify Rule World:ExpansionSettings to a value of 1.",
            ]
        );
        assert_eq!(s.rules.i("Character:MaxLevel"), 70);

        s.command_dispatch(id, b"#rules reset", false).await;
        assert_eq!(
            said(&mut s, id),
            ["Rule Set default (0) has been set to defaults."]
        );
        assert_eq!(s.rules.i("Character:MaxLevel"), 65);

        s.command_dispatch(id, b"#rules list", false).await;
        let l = said(&mut s, id);
        assert_eq!(l[0], "Rule Categories:");
        assert_eq!(l[1], "Rule Category 1 | Character");
        assert_eq!(l.last().unwrap(), "There are 46 available Rule Categories.");

        s.command_dispatch(id, b"#rules list Aggro", false).await;
        let l = said(&mut s, id);
        assert_eq!(l[0], "Rules in Aggro Category:");
        assert!(l[1].starts_with("Rule 1 | Aggro:"));
        let n = l.len() - 2;
        assert_eq!(
            l.last().unwrap(),
            &format!("There are {n} available Rules in the Aggro Category.")
        );
        s.command_dispatch(id, b"#rules values Aggro", false).await;
        let l = said(&mut s, id);
        assert_eq!(l[0], "Rule Values in Aggro Category:");
        assert!(l[1].starts_with("Rule 1 | Name: Aggro:"));
        assert!(l[1].contains(" Value: "));
        assert_eq!(l.len(), n + 2);
        s.command_dispatch(id, b"#rules list NoSuchCategory", false)
            .await;
        assert_eq!(said(&mut s, id), ["Failed to list rules!"]);

        // the sets live in the database: without one there is nothing to list or load
        s.command_dispatch(id, b"#rules listsets", false).await;
        s.command_dispatch(id, b"#rules load other", false).await;
        s.command_dispatch(id, b"#rules switch other", false).await;
        assert_eq!(
            said(&mut s, id),
            [
                "Failed to list Rule Sets!",
                "Rule Set 'other' does not exist or is invalid.",
                "Rule Set 'other' does not exist or is invalid.",
            ]
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn worldshutdown_needs_the_world_and_shows_its_usage() {
        let (mut s, id) = gm();
        s.command_dispatch(id, b"#worldshutdown now", false).await;
        let l = said(&mut s, id);
        if l == ["Error: World server is disconnected."] {
            return;
        }
        // a connected test world: the answer of each form
        assert_eq!(l, ["World is shutting down now."]);
        s.command_dispatch(id, b"#worldshutdown 600 60", false)
            .await;
        assert_eq!(
            said(&mut s, id),
            ["World will be shutting down in 10 minutes, notifying every 60 seconds"]
        );
        s.command_dispatch(id, b"#worldshutdown disable", false)
            .await;
        assert_eq!(said(&mut s, id), ["World shutdown has been aborted."]);
        s.command_dispatch(id, b"#worldshutdown", false).await;
        assert_eq!(said(&mut s, id).len(), 4);
    }
}
