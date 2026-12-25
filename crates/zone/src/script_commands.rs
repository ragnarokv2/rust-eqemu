//! `#commands` a Lua script registered (`eq.register_command`, ADR 0006): who may use one, running it, and
//! its line in `#help`.

use eq_quest_lua::ScriptCommand;

use crate::Server;
use crate::gmcmd::Sep;
use crate::worldserver::chat::WHITE;

impl Server {
    /// The script command typed as `typed`, and the status it needs: a `command_settings` row for it
    /// replaces the script's status and may give it aliases. A command or alias of the server wins.
    fn script_command(&self, typed: &str) -> Option<(ScriptCommand, i16)> {
        let q = self.quests.as_ref()?;
        let rows = &self.gm_commands.other_rows;
        let commands = q.script_commands();
        let command = commands.iter().find(|c| c.name == typed).or_else(|| {
            commands.iter().find(|c| {
                rows.get(&c.name)
                    .is_some_and(|(_, aliases)| aliases.iter().any(|a| a == typed))
            })
        })?;
        let status = rows.get(&command.name).map_or(command.status, |r| r.0);
        Some((command.clone(), status))
    }

    /// Every name `#help` lists for script commands: (name, help, status).
    pub(crate) fn script_command_help(&self) -> Vec<(String, String, i16)> {
        let Some(q) = &self.quests else { return vec![] };
        let mut list = vec![];
        for c in q.script_commands() {
            let row = self.gm_commands.other_rows.get(&c.name);
            let status = row.map_or(c.status, |r| r.0);
            for name in std::iter::once(&c.name).chain(row.into_iter().flat_map(|r| &r.1)) {
                if self.gm_commands.status_of(name).is_none() {
                    list.push((name.clone(), c.help.clone(), status));
                }
            }
        }
        list
    }

    /// command_realdispatch for a script command: 0 = ran, -1 = refused, -2 = no script has it.
    pub(crate) fn script_command_dispatch(
        &mut self,
        id: u16,
        message: &[u8],
        ignore_status: bool,
    ) -> i32 {
        let typed: String = Sep::new(message).a(0).chars().skip(1).collect();
        let Some((command, admin)) = self.script_command(&typed) else {
            return -2;
        };
        let Some(c) = self.cl(id) else { return -1 };
        if !ignore_status && c.admin < admin {
            c.message(WHITE, "Your status is not high enough to use this command.");
            return -1;
        }
        self.command_used(id, &typed, admin, message);
        // the script knows the command by its name, whatever alias was typed
        let text = eq_db_repos::latin1_decode(message);
        let rest = text.find(char::is_whitespace).map_or("", |i| &text[i..]);
        let data = format!("#{}{rest}", command.name);
        self.quest_event_player(crate::quest::Event::Command, id, &data);
        0
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};
    use crate::quest::Quests;

    const MOD: &str = r#"eq.register_command("frob", "frobs things", function(e)
  e.self:Message(15, "frobbed " .. e.command .. " " .. table.concat(e.args, ","))
end)
local ok, err = pcall(eq.register_command, "zone", "", function() end)
assert(not ok and tostring(err):find("the server has"), tostring(err))"#;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn setup(status: i16) -> (Server, u16, Dir) {
        setup_with(status, MOD)
    }

    fn setup_with(status: i16, lua: &str) -> (Server, u16, Dir) {
        let dir = Dir(std::env::temp_dir().join(format!(
            "zone-script-commands-{}-{status}",
            std::process::id()
        )));
        std::fs::create_dir_all(dir.0.join("mods")).unwrap();
        std::fs::write(dir.0.join("mods/load_order.txt"), "a.lua\n").unwrap();
        std::fs::write(dir.0.join("mods/a.lua"), lua).unwrap();
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.cfg.dir = dir.0.clone();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Admin".to_vec();
        c.admin = status;
        let id = s.entity.add_client(c);
        let quests = Quests::start(
            vec![dir.0.join("quests")],
            vec![],
            "testzone",
            0,
            vec![],
            HashMap::new(),
            (1, 0, "Test".into()),
            None,
        );
        quests.set_mods_dir(Some(dir.0.join("mods")));
        assert_eq!(quests.reload(false), Vec::<String>::new());
        s.quests = Some(quests);
        (s, id, dir)
    }

    /// Everything the client got since the last call, as text.
    fn got(s: &mut Server, id: u16) -> String {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .drain(..)
            .map(|(_, d)| String::from_utf8_lossy(&d).into_owned())
            .collect::<Vec<_>>()
            .join("|")
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_command_without_a_status_is_closed_to_players() {
        let (mut s, id, _dir) = setup(0);
        assert_eq!(s.command_dispatch(id, b"#frob a b", false).await, -1);
        let text = got(&mut s, id);
        assert!(text.contains("status is not high enough"), "{text}");
        assert!(!text.contains("frobbed"), "{text}");
        s.command_dispatch(id, b"#help frob", false).await;
        assert!(!got(&mut s, id).contains("frobs things"));
        // a command_settings row decides instead of the script, and may give an alias
        s.gm_commands
            .other_rows
            .insert("frob".into(), (0, vec!["fr".into()]));
        assert_eq!(s.command_dispatch(id, b"#fr a b", false).await, 0);
        assert!(got(&mut s, id).contains("frobbed frob a,b"));
        s.command_dispatch(id, b"#help fr", false).await;
        let text = got(&mut s, id);
        assert_eq!(text.matches("frobs things").count(), 2, "{text}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_gm_runs_it_and_it_goes_with_its_script() {
        let (mut s, id, dir) = setup(80);
        s.command_not_found(id, b"#frob x", false).await;
        let text = got(&mut s, id);
        assert!(text.contains("frobbed frob x"), "{text}");
        assert!(!text.contains("not recognized"), "{text}");
        s.command_dispatch(id, b"#help frobs", false).await;
        assert!(got(&mut s, id).contains("frobs things"));
        assert!(
            s.quests
                .as_ref()
                .unwrap()
                .registers_commands(&dir.0.join("mods"))
        );

        std::fs::write(dir.0.join("mods/load_order.txt"), "").unwrap();
        s.quests_load(false);
        s.command_not_found(id, b"#frob x", false).await;
        let text = got(&mut s, id);
        assert!(text.contains("not recognized"), "{text}");
        assert!(!text.contains("frobbed"), "{text}");
        // the file is still there: its command_settings row is kept
        assert!(
            s.quests
                .as_ref()
                .unwrap()
                .registers_commands(&dir.0.join("mods"))
        );
    }

    /// command_used is what logs a command: a script's goes through it with what was typed.
    #[tokio::test(flavor = "current_thread")]
    async fn a_script_command_is_recorded_with_its_arguments() {
        let (mut s, id, dir) = setup(200);
        std::fs::create_dir_all(dir.0.join("quests/global")).unwrap();
        std::fs::write(
            dir.0.join("quests/global/global_player.lua"),
            "function event_gm_command(e) e.self:Message(15, 'used ' .. e.message) end",
        )
        .unwrap();
        s.quests_load(false);
        s.command_dispatch(id, b"#frob a b", false).await;
        let text = got(&mut s, id);
        assert!(text.contains("used #frob a b"), "{text}");
    }

    const SETTING: &str = r#"eq.register_setting("Mod:test:Rate", "int", 5, "a rate")
eq.register_command("rate", "shows the rate", 0, function(e)
  e.self:Message(15, "rate is " .. eq.get_setting("Mod:test:Rate"))
end)"#;

    #[tokio::test(flavor = "current_thread")]
    async fn rules_commands_read_and_change_a_scripts_setting() {
        let (mut s, id, _dir) = setup_with(255, SETTING);
        async fn run(s: &mut Server, id: u16, command: &str) -> String {
            s.command_dispatch(id, command.as_bytes(), false).await;
            got(s, id)
        }
        let get = "#rules get Mod:test:Rate";
        assert!(run(&mut s, id, get).await.contains("has a value of 5."));
        assert!(run(&mut s, id, "#rate").await.contains("rate is 5"));
        let list = run(&mut s, id, "#rules list").await;
        assert!(list.contains("| Mod"), "{list}");

        run(&mut s, id, "#rules set Mod:test:Rate 9").await;
        assert!(run(&mut s, id, get).await.contains("has a value of 9."));
        assert!(run(&mut s, id, "#rate").await.contains("rate is 9"));
        let values = run(&mut s, id, "#rules values Mod").await;
        assert!(values.contains("Mod:test:Rate Value: 9"), "{values}");
        // a value the type cannot read, and a name no script declared, change nothing
        run(&mut s, id, "#rules set Mod:test:Rate nine").await;
        run(&mut s, id, "#rules set Mod:test:Rat 1").await;
        assert!(run(&mut s, id, "#rate").await.contains("rate is 9"));
        assert!(!s.rules.mod_values().contains_key("Mod:test:Rat"));

        run(&mut s, id, "#rules reset").await;
        assert!(run(&mut s, id, "#rate").await.contains("rate is 5"));
        // a row the type cannot read: the default
        s.rules.set("Mod:test:Rate", "nine");
        s.quests
            .as_ref()
            .unwrap()
            .set_mod_values(s.rules.mod_values().clone());
        assert!(run(&mut s, id, "#rate").await.contains("rate is 5"));
    }
}
