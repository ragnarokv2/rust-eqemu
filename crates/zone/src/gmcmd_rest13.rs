//! #rules (zone/gm_commands/rules.cpp, upstream 1d9cb5c): the rule sets, one rule's value, the rules of a
//! category, setting a rule here or in the database. The rule table listed is the stock one
//! (`rule_defaults.rs`), in ruletypes.h order.

use crate::Server;
use crate::gmcmd::Sep;

const USAGE: [&str; 12] = [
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
];

impl Server {
    pub(crate) async fn run_command_rest13(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_rules" => self.cmd_rules(id, sep).await,
            _ => return false,
        }
        true
    }

    async fn rule_set_id(&self, name: &str) -> i64 {
        let sql = format!(
            "SELECT ruleset_id FROM {} WHERE name = '{}' LIMIT 1",
            self.db.t("rule_sets"),
            eq_db_repos::escape(name)
        );
        self.db
            .raw(&sql)
            .await
            .first()
            .and_then(|r| r[0].clone())
            .map_or(-1, |v| {
                crate::strings::to_int(&String::from_utf8_lossy(&v)).into()
            })
    }

    /// The settings the loaded scripts declared (`Mod:<mod>:<setting>`, ADR 0006): rules of category `Mod`.
    fn script_settings(&self) -> Vec<eq_quest_lua::ScriptSetting> {
        self.quests
            .as_ref()
            .map(|q| q.script_settings())
            .unwrap_or_default()
    }

    /// The script thread reads its own copy of the values.
    fn push_mod_values(&self) {
        if let Some(q) = &self.quests
            && q.has_settings()
        {
            q.set_mod_values(self.rules.mod_values().clone());
        }
    }

    /// The rule names of a category (all of them for an empty name), stock order
    fn rules_in(category: &str) -> Vec<&'static str> {
        crate::rule_defaults::DEFAULTS
            .iter()
            .map(|(n, _, _)| *n)
            .filter(|n| category.is_empty() || n.split(':').next() == Some(category))
            .collect()
    }

    async fn cmd_rules(&mut self, id: u16, sep: &Sep) {
        let arguments = sep.argnum;
        let sub = sep.a(1).to_lowercase();
        let known = [
            "current", "get", "list", "listsets", "load", "reload", "reset", "set", "setdb",
            "store", "switch", "values",
        ];
        if arguments == 0 || sub == "help" || !known.contains(&sub.as_str()) {
            for m in USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        let (active, active_id) = (self.rules.active_name.clone(), self.rules.active_ruleset);
        match sub.as_str() {
            "current" => self.gm_msg(
                id,
                &format!("Currently running Rule Set {active} ({active_id})."),
            ),
            "listsets" => {
                let rows = self
                    .db
                    .raw(&format!(
                        "SELECT ruleset_id, name FROM {} ORDER BY ruleset_id",
                        self.db.t("rule_sets")
                    ))
                    .await;
                if rows.is_empty() {
                    self.gm_msg(id, "There are no available Rule Sets!");
                    return;
                }
                self.gm_msg(id, "Available Rule Sets:");
                for r in &rows {
                    let t = |i: usize| {
                        String::from_utf8_lossy(r[i].as_deref().unwrap_or(b"")).into_owned()
                    };
                    self.gm_msg(id, &format!("Rule Set {} ({})", t(1), t(0)));
                }
                // upstream never counts the sets it lists
                self.gm_msg(id, "There are 0 available Rule Sets.");
            }
            "reload" => {
                self.load_rules(&active, true).await;
                let (name, rid) = (self.rules.active_name.clone(), self.rules.active_ruleset);
                self.gm_msg(
                    id,
                    &format!("Active Rule Set {name} ({rid}) has been reloaded."),
                );
            }
            "switch" | "load" => {
                let name = sep.a(2);
                let rsid = self.rule_set_id(&name).await;
                if rsid < 0 {
                    self.gm_msg(
                        id,
                        &format!("Rule Set '{name}' does not exist or is invalid."),
                    );
                    return;
                }
                if sub == "switch" {
                    let sql = format!(
                        // Database::SetVariable
                        "REPLACE INTO {} (`varname`, `value`, `information`) VALUES ('RuleSet', '{}', '')",
                        self.db.t("variables"),
                        eq_db_repos::escape(&name)
                    );
                    if self.db.raw_ok(&sql).await.is_none() {
                        self.gm_msg(
                            id,
                            "Failed to update variables table to change selected Rule Set.",
                        );
                        return;
                    }
                }
                self.load_rules(&name, true).await;
                if sub == "switch" {
                    // kept C++ quirk: the {} of this answer are never filled in
                    self.gm_msg(
                        id,
                        "The selected ruleset has been changed to {} ({}) and reloaded locally.",
                    );
                } else {
                    self.gm_msg(id, &format!("Loaded Rule Set {name} ({rsid}) locally."));
                }
            }
            "store" => {
                if arguments == 1 {
                    if self.store_rules(id, "").await {
                        self.gm_msg(id, "Rules saved.");
                    }
                } else if arguments == 2 {
                    let name = sep.a(2);
                    let before = self.rules.active_ruleset;
                    if !self.store_rules(id, &name).await {
                        return;
                    }
                    let rsid = self.rule_set_id(&name).await;
                    if rsid < 0 {
                        self.gm_msg(id, "Unable to query Rule Set ID after store.");
                    } else {
                        self.gm_msg(id, &format!("Stored rules as Rule Set {name} ({rsid})."));
                        if before != rsid as i32 {
                            self.gm_msg(
                                id,
                                &format!("Rule Set {name} ({rsid}) is now active locally."),
                            );
                        }
                    }
                } else {
                    for m in USAGE {
                        self.gm_msg(id, m);
                    }
                }
            }
            "reset" => {
                self.rules.reset();
                self.push_mod_values();
                self.gm_msg(
                    id,
                    &format!("Rule Set {active} ({active_id}) has been set to defaults."),
                );
            }
            "get" if arguments == 2 => {
                let name = sep.a(2);
                // a script's setting with no row has its default
                let value = self.rules.texts().remove(&name).or_else(|| {
                    let mut all = self.script_settings().into_iter();
                    all.find(|s| s.name == name).map(|s| s.default.to_string())
                });
                match value {
                    Some(v) => self.gm_msg(id, &format!("{name} has a value of {v}.")),
                    None => self.gm_msg(id, &format!("Unable to find rule '{name}'.")),
                }
            }
            "set" | "setdb" if arguments == 3 => {
                let (name, value) = (sep.a(2), sep.a(3));
                let db = sub == "setdb";
                // a script's setting takes only what its declared type reads
                let script = name.starts_with("Mod:");
                let valid = !script
                    || self
                        .script_settings()
                        .iter()
                        .any(|s| s.name == name && s.default.parse(&value).is_some());
                let mut ok = valid && self.rules.set(&name, &value);
                if ok && script {
                    self.push_mod_values();
                }
                if ok && db {
                    let sql = format!(
                        "REPLACE INTO {} (`ruleset_id`, `rule_name`, `rule_value`, `notes`) VALUES ({active_id}, '{}', '{}', '')",
                        self.db.t("rule_values"),
                        eq_db_repos::escape(&name),
                        eq_db_repos::escape(&value)
                    );
                    ok = self.db.raw_ok(&sql).await.is_some();
                }
                if ok {
                    self.gm_msg(
                        id,
                        &format!(
                            "Rule {name} modified locally{} to a value of {value}.",
                            if db { " and in database" } else { "" }
                        ),
                    );
                } else {
                    self.gm_msg(
                        id,
                        &format!("Failed to modify Rule {name} to a value of {value}."),
                    );
                }
            }
            "list" if arguments == 1 => {
                let mut cats: Vec<&str> = vec![];
                for (n, _, _) in crate::rule_defaults::DEFAULTS {
                    let c = n.split(':').next().unwrap_or("");
                    if !cats.contains(&c) {
                        cats.push(c);
                    }
                }
                if !self.script_settings().is_empty() {
                    cats.push("Mod");
                }
                self.gm_msg(id, "Rule Categories:");
                for (i, c) in cats.iter().enumerate() {
                    self.gm_msg(id, &format!("Rule Category {} | {c}", i + 1));
                }
                let n = cats.len();
                self.gm_msg(
                    id,
                    &format!(
                        "There {} {n} available Rule Categor{}.",
                        if n != 1 { "are" } else { "is" },
                        if n != 1 { "ies" } else { "y" }
                    ),
                );
            }
            "list" | "values" if arguments == 2 => {
                let category = if sep.a(2) == "all" {
                    String::new()
                } else {
                    sep.a(2)
                };
                let mut names: Vec<String> = Self::rules_in(&category)
                    .into_iter()
                    .map(str::to_string)
                    .collect();
                let mut values = self.rules.texts();
                if category.is_empty() || category == "Mod" {
                    for s in self.script_settings() {
                        values
                            .entry(s.name.clone())
                            .or_insert_with(|| s.default.to_string());
                        names.push(s.name);
                    }
                }
                let show_values = sub == "values";
                self.gm_msg(
                    id,
                    &format!(
                        "{} in {category} Category:",
                        if show_values { "Rule Values" } else { "Rules" }
                    ),
                );
                let mut n = 0;
                for name in names {
                    if show_values {
                        let Some(v) = values.get(&name) else { continue };
                        n += 1;
                        self.gm_msg(id, &format!("Rule {n} | Name: {name} Value: {v}"));
                    } else {
                        n += 1;
                        self.gm_msg(id, &format!("Rule {n} | {name}"));
                    }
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
            _ => {
                for m in USAGE {
                    self.gm_msg(id, m);
                }
            }
        }
    }

    /// RuleManager::SaveRules: a named set is created when it does not exist and becomes the active one;
    /// every rule of the running set is written to it.
    async fn store_rules(&mut self, id: u16, name: &str) -> bool {
        let (mut set_id, mut set_name) =
            (self.rules.active_ruleset, self.rules.active_name.clone());
        if !name.is_empty() {
            let mut rsid = self.rule_set_id(name).await;
            if rsid < 0 {
                let sql = format!(
                    "INSERT INTO {} (`name`) VALUES ('{}')",
                    self.db.t("rule_sets"),
                    eq_db_repos::escape(name)
                );
                if !self.gm_write(id, &sql).await {
                    return false;
                }
                rsid = self.rule_set_id(name).await;
            }
            if rsid >= 0 {
                set_id = rsid as i32;
                set_name = name.to_string();
                self.rules.active_ruleset = set_id;
                self.rules.active_name = set_name.clone();
            }
        }
        let _ = set_name;
        let table = self.db.t("rule_values");
        let values = self.rules.texts();
        let stock = crate::rule_defaults::DEFAULTS
            .iter()
            .map(|r| r.0.to_string());
        let mods = self.rules.mod_values().keys().cloned();
        for n in &stock.chain(mods).collect::<Vec<_>>() {
            let Some(v) = values.get(n) else { continue };
            if !self.gm_write(id, &format!(
                    "REPLACE INTO {table} (`ruleset_id`, `rule_name`, `rule_value`, `notes`) VALUES ({set_id}, '{}', '{}', '')",
                    eq_db_repos::escape(n),
                    eq_db_repos::escape(v)
                )).await {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn rules_usage_get_set_and_lists() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#rules").await.len(), 12);
        assert_eq!(
            run(&mut s, a, "#rules get Character:MaxLevel").await,
            ["Character:MaxLevel has a value of 65."]
        );
        assert_eq!(
            run(&mut s, a, "#rules get No:Such").await,
            ["Unable to find rule 'No:Such'."]
        );
        assert_eq!(
            run(&mut s, a, "#rules set Character:MaxLevel 70").await,
            ["Rule Character:MaxLevel modified locally to a value of 70."]
        );
        assert_eq!(s.rules.i("Character:MaxLevel"), 70);
        run(&mut s, a, "#rules reset").await;
        assert_eq!(s.rules.i("Character:MaxLevel"), 65);
        let l = run(&mut s, a, "#rules list").await;
        assert!(l[0] == "Rule Categories:" && l.len() > 5, "{l:?}");
        let v = run(&mut s, a, "#rules values Character").await;
        assert_eq!(v[0], "Rule Values in Character Category:");
        assert!(v.last().unwrap().ends_with("in the Character Category."));
    }
}
