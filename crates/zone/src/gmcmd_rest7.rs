//! #entityvariable, #zonevariable, #show zone_variables and #show variable (upstream 1d9cb5c).
//! Entity variables live in `quest_prox.npc_vars` (the store the cross zone and world wide messages
//! write); the zone variables in `quest_prox.zone_vars`. Saylinks are plain text.

use crate::Server;
use crate::gmcmd::Sep;
use crate::gmcmd_cmds::Tgt;

const ENTITY_USAGE: [&str; 7] = [
    "Usage: #entityvariable clear - Clear all entity variables on yourself or your target",
    "Usage: #entityvariable delete [Variable Name] - Delete an entity variable from yourself or your target",
    "Usage: #entityvariable set [Variable Name] [Variable Value] - Set an entity variable for yourself or your target",
    "Usage: #entityvariable view [Variable Name] - View an entity variable on yourself or your target",
    "Note: You can have spaces in variable names and values by wrapping in double quotes like this",
    "Example: #entityvariable set \"Test Variable\" \"Test Value\"",
    "Note: Variable Value is optional and can be set to empty by not providing a value",
];

const ZONE_USAGE: [&str; 7] = [
    "Usage: #zonevariable clear - Clear all zone variables",
    "Usage: #zonevariable delete [Variable Name] - Delete a zone variable",
    "Usage: #zonevariable set [Variable Name] [Variable Value] - Set a zone variable",
    "Usage: #zonevariable view [Variable Name] - View a zone variable",
    "Note: You can have spaces in variable names and values by wrapping in double quotes like this",
    "Example: #zonevariable set \"Test Variable\" \"Test Value\"",
    "Note: Variable Value is optional and can be set to empty by not providing a value",
];

impl Server {
    pub(crate) async fn run_command_rest7(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_entityvariable" => self.cmd_entityvariable(id, sep),
            "command_zonevariable" => self.cmd_zonevariable(id, sep),
            _ => return false,
        }
        true
    }

    pub(crate) async fn run_sub_rest7(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "ShowZoneVariables" => {
                if self.quest_prox.zone_vars.is_empty() {
                    self.gm_msg(id, "No zone variables set.");
                } else {
                    self.gm_msg(id, "Zone Variables:");
                    let l: Vec<String> = self
                        .quest_prox
                        .zone_vars
                        .iter()
                        .map(|(k, v)| format!("{k}: {v}"))
                        .collect();
                    for m in l {
                        self.gm_msg(id, &m);
                    }
                }
            }
            "ShowVariable" => self.show_variable(id, sep).await,
            _ => return false,
        }
        true
    }

    /// Mob::GetEntityVariables: the names, sorted (a std::map upstream)
    fn entity_var_names(&self, mob: u16) -> Vec<String> {
        let mut v: Vec<String> = self
            .quest_prox
            .npc_vars
            .keys()
            .filter(|(m, _)| *m == mob)
            .map(|(_, n)| n.clone())
            .collect();
        v.sort();
        v
    }

    fn cmd_entityvariable(&mut self, id: u16, sep: &Sep) {
        let sub = sep.a(1).to_lowercase();
        if sep.argnum == 0 || !["clear", "delete", "set", "view"].contains(&sub.as_str()) {
            for m in ENTITY_USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        let t = self.gm_target(id).unwrap_or(Tgt::Client(id));
        let m = t.id();
        let you = self.target_desc(id, t, true);
        let d = self.target_desc(id, t, false);
        let me = id == m;
        match sub.as_str() {
            "clear" => {
                let before = self.quest_prox.npc_vars.len();
                self.quest_prox.npc_vars.retain(|(i, _), _| *i != m);
                if self.quest_prox.npc_vars.len() == before {
                    self.gm_msg(
                        id,
                        &format!(
                            "{you} {} not have any entity variables to clear.",
                            if me { "do" } else { "does" }
                        ),
                    );
                    return;
                }
                self.gm_msg(id, &format!("Cleared all entity variables for {d}."));
            }
            "delete" => {
                let name = sep.plus(2);
                if self
                    .quest_prox
                    .npc_vars
                    .remove(&(m, name.clone()))
                    .is_none()
                {
                    self.gm_msg(
                        id,
                        &format!(
                            "{you} {} not have an entity variable named '{name}'.",
                            if me { "do" } else { "does" }
                        ),
                    );
                    return;
                }
                self.gm_msg(
                    id,
                    &format!("Deleted an entity variable named '{name}' from {d}."),
                );
            }
            "set" => {
                let (name, value) = (sep.a(2), sep.a(3));
                self.quest_prox
                    .npc_vars
                    .insert((m, name.clone()), value.clone());
                self.gm_msg(
                    id,
                    &format!(
                        "Set an entity variable named '{name}' to a value of '{value}' for {d}."
                    ),
                );
            }
            _ => {
                let crit = if sep.argnum > 0 {
                    sep.plus(2)
                } else {
                    String::new()
                };
                let mut count = 0;
                for name in self.entity_var_names(m) {
                    if crit.is_empty() || name.to_lowercase().contains(&crit.to_lowercase()) {
                        count += 1;
                        let value = self
                            .quest_prox
                            .npc_vars
                            .get(&(m, name.clone()))
                            .cloned()
                            .unwrap_or_default();
                        self.gm_msg(
                            id,
                            &format!(
                                "Variable {count} | Name: {name} Value: {value} | [#entityvariable delete {name}]"
                            ),
                        );
                    }
                }
                let matching = if crit.is_empty() {
                    String::new()
                } else {
                    format!(" matching '{crit}'")
                };
                if count == 0 {
                    self.gm_msg(
                        id,
                        &format!(
                            "{you} {} no entity variables{matching}.",
                            if me { "have" } else { "has" }
                        ),
                    );
                    return;
                }
                self.gm_msg(
                    id,
                    &format!(
                        "{you} {} {count} entity variable{}{matching}, would you like to [#entityvariable clear] all of {} entity variables?",
                        if me { "have" } else { "has" },
                        if count != 1 { "s" } else { "" },
                        if me { "your" } else { "their" }
                    ),
                );
            }
        }
    }

    fn cmd_zonevariable(&mut self, id: u16, sep: &Sep) {
        let arguments = sep.argnum;
        let sub = sep.a(1).to_lowercase();
        if arguments == 0 || !["clear", "delete", "set", "view"].contains(&sub.as_str()) {
            for m in ZONE_USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        match sub.as_str() {
            "clear" => {
                let had = !self.quest_prox.zone_vars.is_empty();
                self.quest_prox.zone_vars.clear();
                self.gm_msg(
                    id,
                    if had {
                        "Cleared all zone variables."
                    } else {
                        "There are no zone variables to clear."
                    },
                );
            }
            "delete" => {
                let name = if arguments >= 2 {
                    sep.plus(2)
                } else {
                    String::new()
                };
                if name.is_empty() || self.quest_prox.zone_vars.remove(&name).is_none() {
                    self.gm_msg(
                        id,
                        &format!("A zone variable named '{name}' does not exist."),
                    );
                    return;
                }
                self.gm_msg(id, &format!("Deleted a zone variable named '{name}'."));
            }
            "set" => {
                let name = if arguments >= 2 {
                    sep.a(2)
                } else {
                    String::new()
                };
                let value = if arguments >= 3 {
                    sep.a(3)
                } else {
                    String::new()
                };
                self.quest_prox
                    .zone_vars
                    .insert(name.clone(), value.clone());
                self.gm_msg(
                    id,
                    &format!("Set a zone variable named '{name}' to a value of '{value}'."),
                );
            }
            _ => {
                let crit = if arguments >= 2 {
                    sep.plus(2)
                } else {
                    String::new()
                };
                let lc = crit.to_lowercase();
                let rows: Vec<(String, String)> = self
                    .quest_prox
                    .zone_vars
                    .iter()
                    .filter(|(k, _)| lc.is_empty() || k.to_lowercase().contains(&lc))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                let matching = if crit.is_empty() {
                    String::new()
                } else {
                    format!(" matching '{crit}'")
                };
                for (n, (k, v)) in rows.iter().enumerate() {
                    self.gm_msg(
                        id,
                        &format!(
                            "Variable {} | Name: {k} Value: {v} | [#zonevariable delete {k}]",
                            n + 1
                        ),
                    );
                }
                let count = rows.len();
                if count == 0 {
                    self.gm_msg(id, &format!("There are no zone variables{matching}."));
                    return;
                }
                self.gm_msg(
                    id,
                    &format!(
                        "There {} {count} zone variable{}{matching}, would you like to [#zonevariable clear] zone variables?",
                        if count != 1 { "are" } else { "is" },
                        if count != 1 { "s" } else { "" }
                    ),
                );
            }
        }
    }

    /// #show variable: a row of the `variables` table (Database::GetVariable)
    async fn show_variable(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #show variable [Variable Name]");
            return;
        }
        let name = sep.plus(2);
        let sql = format!(
            "SELECT `value` FROM `{}` WHERE `varname` = '{}'",
            self.db.t("variables"),
            crate::gmcmd_cmds::escape(&name)
        );
        let Some(v) = self
            .db
            .raw(&sql)
            .await
            .first()
            .and_then(|r| r[0].clone())
            .map(|v| String::from_utf8_lossy(&v).into_owned())
        else {
            self.gm_msg(id, &format!("Variable '{name}' was not found."));
            return;
        };
        self.gm_msg(id, &format!("Variable {name} | {v}"));
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn entity_and_zone_variables() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#entityvariable").await.len(), 7);
        assert_eq!(
            run(&mut s, a, "#entityvariable set foo bar").await,
            ["Set an entity variable named 'foo' to a value of 'bar' for yourself."]
        );
        let v = run(&mut s, a, "#entityvariable view").await;
        assert_eq!(
            v[0],
            "Variable 1 | Name: foo Value: bar | [#entityvariable delete foo]"
        );
        assert!(v[1].starts_with("You have 1 entity variable,"), "{v:?}");
        assert_eq!(
            run(&mut s, a, "#entityvariable delete nope").await,
            ["You do not have an entity variable named 'nope'."]
        );
        assert_eq!(
            run(&mut s, a, "#entityvariable clear").await,
            ["Cleared all entity variables for yourself."]
        );
        assert_eq!(
            run(&mut s, a, "#entityvariable clear").await,
            ["You do not have any entity variables to clear."]
        );
        assert_eq!(
            run(
                &mut s,
                a,
                "#zonevariable set \"Test Variable\" \"Test Value\""
            )
            .await,
            ["Set a zone variable named 'Test Variable' to a value of 'Test Value'."]
        );
        assert_eq!(
            run(&mut s, a, "#show zone_variables").await,
            ["Zone Variables:", "Test Variable: Test Value"]
        );
        assert_eq!(
            run(&mut s, a, "#zonevariable delete Test Variable").await,
            ["Deleted a zone variable named 'Test Variable'."]
        );
        assert_eq!(
            run(&mut s, a, "#zonevariable clear").await,
            ["There are no zone variables to clear."]
        );
    }

    /// The last handlers of the dispatch are reached with a small stack: the dispatchers are a flat loop,
    /// not a chain of nested ones (a chain overflowed a debug test thread).
    #[test]
    fn the_last_dispatcher_runs_on_a_one_megabyte_stack() {
        let t = std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                rt.block_on(async {
                    let (mut s, a, _) = gm();
                    for line in [
                        "#worldwide",
                        "#zonevariable view",
                        "#set start_zone",
                        "#show spells",
                    ] {
                        assert!(!run(&mut s, a, line).await.is_empty(), "{line}");
                    }
                });
            })
            .unwrap();
        t.join().unwrap();
    }
}
